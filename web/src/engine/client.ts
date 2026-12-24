// Engine client: promise-based requests to the engine, over one of two
// transports behind the same `call(cmd, args)`:
//
// - browser-only: wasm workers, a main worker holding the build being
//   edited and a pool for slow calculations (node power, pool.ts), which
//   work on copies of the build so edits never wait for them;
// - served by `pob host` (the page has `<meta name="pob-host">`): a
//   WebSocket to the host, whose native session of the build is the only
//   copy. The host tells every client of each change to the build (the
//   UI's or an agent's) with a change event (docs/agent.md, "Live sync").

import { PowerPool, type PoolWorker, poolSize } from "./pool.ts";
import type { NodePower } from "./types";
import type { Init, WorkerRequest, WorkerResponse } from "./worker";

export class EngineError extends Error {}

// A command the typed engine does not have yet, in an engine built
// without the translation: the answer is "not ported: <cmd>" or names
// what is not ported
export function isNotPorted(e: unknown): boolean {
  return e instanceof EngineError && /\bnot ported\b/.test(e.message);
}

type Res = { ok?: unknown; error?: string };

export interface Transport {
  call<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
}

async function get(url: string): Promise<Response> {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${url}: ${r.status}`);
  return r;
}

// Compiles the engine while it downloads, where the server sends it as
// application/wasm
async function compile(url: string): Promise<WebAssembly.Module> {
  const r = await get(url);
  try {
    return await WebAssembly.compileStreaming(r.clone());
  } catch {
    return WebAssembly.compile(await r.arrayBuffer());
  }
}

// What every worker starts from, loaded once: workers that each fetch it
// compile it again, and Chromium can fail one of two requests writing the
// same large file to its cache (ERR_CACHE_WRITE_FAILURE)
let loaded: Promise<Init> | null = null;

async function load(): Promise<Init> {
  const base = new URL(".", document.baseURI).href;
  const bundle = get(base + "data/core.bin").then((r) => r.arrayBuffer());
  const [module, data] = await Promise.all([compile(base + "engine.wasm"), bundle]);
  return { base, module, bundle: data };
}

class EngineWorker implements PoolWorker {
  private worker: Worker;
  private next = 1;
  private pending = new Map<number, (r: WorkerResponse["res"]) => void>();
  // The engine sent to the worker
  private started: Promise<void>;
  // Set when the worker is gone
  private stopped: string | null = null;

  constructor() {
    this.worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
    this.worker.onmessage = (e: MessageEvent<WorkerResponse>) => {
      const cb = this.pending.get(e.data.id);
      this.pending.delete(e.data.id);
      cb?.(e.data.res);
    };
    // Its script did not load, or failed outside a request
    this.worker.onerror = (e) => this.stop(e.message || "the engine's worker failed");
    loaded ??= load();
    this.started = loaded.then((init) => this.worker.postMessage({ init } satisfies WorkerRequest));
    // Not loaded, every call says so
    this.started.catch(() => {});
  }

  stop(why = "the engine's worker was stopped") {
    this.worker.terminate();
    this.stopped = why;
    for (const cb of this.pending.values()) cb({ error: why });
    this.pending.clear();
  }

  call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    if (this.stopped) return Promise.reject(new EngineError(this.stopped));
    const id = this.next++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, (res) => {
        if (res.error !== undefined) reject(new EngineError(res.error));
        else resolve(res.ok as T);
      });
      this.started.then(
        () => this.worker.postMessage({ id, req: { cmd, ...args } } satisfies WorkerRequest),
        (e) => {
          this.pending.delete(id);
          reject(new EngineError(String(e instanceof Error ? e.message : e)));
        },
      );
    });
  }
}

// A change to the build, from the host: its new version, counted and by
// name (the last commit, the changes after it and the run's word,
// `1a2b3c4d5e+2.4k2p9x`), the undo step's label and who made it (`user`, `agent <name>`, `outside` for another
// program that wrote the build's file)
export type Change = { build: string; version: number; name?: string; label: string; source: string; commit?: string | null };

// What the host says on its own: the build a client shows, a change
export type HostEvent =
  | ({ event: "change" } & Change)
  | { event: "hello"; build?: string; version?: number; name?: string; history?: boolean; historyError?: string | null; error?: string }
  | { event: "open"; build: string; version: number; name?: string; historyError?: string | null }
  // Edits made before were committed: the version has another name
  | { event: "commit"; build: string; version: number; name: string }
  // A build's history began to fail, with git's message, or works again
  | { event: "history"; build: string; error: string | null }
  // A build was backed up, or why not
  | { event: "backup"; build: string; error: string | null }
  // How `tryBackup` went
  | { event: "backupTry"; error: string | null }
  // Newer currency prices came, or a request for them failed
  | { event: "prices" }
  // The login with GGG began, ended or failed
  | { event: "login" }
  // The connection is gone, from this end
  | { event: "closed" };

// The WebSocket to the host. Answers carry the request's id; events come
// in the order the host made the changes, after the answer to the
// request that made one
export class HostTransport implements Transport {
  private ws: WebSocket;
  private next = 1;
  private pending = new Map<number, (r: Res & { version?: number }) => void>();
  private opened: Promise<void>;
  private listeners: ((e: HostEvent) => void)[] = [];
  // The build shown and its version as this client knows it
  build: string | null = null;
  version = 0;
  versionName = "";
  history = false;
  // Why the history of the build shown fails, if it does
  historyError: string | null = null;
  // Set when the connection is gone
  closed: string | null = null;

  constructor(url: string) {
    this.ws = new WebSocket(url);
    this.opened = new Promise((resolve, reject) => {
      this.ws.onopen = () => resolve();
      this.ws.onerror = () => reject(new EngineError("the host can't be reached"));
    });
    this.ws.onclose = () => {
      this.closed = "the connection to the host closed";
      for (const cb of this.pending.values()) cb({ error: this.closed });
      this.pending.clear();
      for (const l of this.listeners) l({ event: "closed" });
    };
    this.ws.onmessage = (e: MessageEvent<string>) => this.receive(JSON.parse(e.data));
  }

  private at(version: number, name?: string) {
    if (version < this.version) return;
    this.version = version;
    if (name) this.versionName = name;
  }

  private receive(m: Record<string, unknown>) {
    if (typeof m.id === "number") {
      const cb = this.pending.get(m.id);
      this.pending.delete(m.id);
      if (typeof m.version === "number") this.at(m.version, m.name as string | undefined);
      cb?.(m as Res);
      return;
    }
    const e = m as HostEvent;
    if (e.event === "hello" || e.event === "open") {
      this.build = e.build ?? null;
      this.version = e.version ?? 0;
      this.versionName = e.name ?? "";
      this.historyError = e.historyError ?? null;
      if (e.event === "hello") this.history = !!e.history;
    } else if (e.event === "history") {
      if (e.build === this.build) this.historyError = e.error;
    } else if (e.event === "change" && e.build === this.build) {
      // A change this client made itself was answered first, with its
      // version. One made outside PoB is found while a request is
      // answered, so it may come before that version and is told anyway
      if (e.version <= this.version && e.source !== "outside") return;
      this.at(e.version, e.name);
    } else if (e.event === "commit" && e.build === this.build) {
      this.at(e.version, e.name);
    }
    for (const l of this.listeners) l(e);
  }

  // Calls `cb` on the host's events: a change to the build shown that the
  // client didn't make itself, another build opened, changes elsewhere. The
  // function it gives ends that
  onEvent(cb: (e: HostEvent) => void): () => void {
    this.listeners.push(cb);
    return () => {
      this.listeners = this.listeners.filter((l) => l !== cb);
    };
  }

  private send<T>(msg: Record<string, unknown>): Promise<T> {
    if (this.closed) return Promise.reject(new EngineError(this.closed));
    const id = this.next++;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, (res) => {
        if (res.error !== undefined) reject(new EngineError(res.error));
        else resolve(res.ok as T);
      });
      this.opened.then(
        () => this.ws.send(JSON.stringify({ id, ...msg })),
        (e) => {
          this.pending.delete(id);
          reject(e);
        },
      );
    });
  }

  call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    return this.send<T>({ req: { cmd, ...args } });
  }

  // One of the host's own requests (builds, history, ...)
  host<T>(what: string, args: Record<string, unknown> = {}): Promise<T> {
    return this.send<T>({ host: what, args });
  }
}

// Whether the page was served by `pob host`
export function servedByHost(doc: Pick<Document, "querySelector"> = document): boolean {
  return doc.querySelector('meta[name="pob-host"]') !== null;
}

// The host's WebSocket for a page it served
export function hostUrl(loc: Pick<Location, "protocol" | "host"> = location): string {
  return `${loc.protocol === "https:" ? "wss:" : "ws:"}//${loc.host}/ws`;
}

export class Engine {
  readonly main: Transport;
  // The host's connection, when the page is served by the host
  readonly hosted: HostTransport | null;
  private pool: PowerPool | null = null;
  // Commands the engine answered with "not ported: <cmd>"
  private unported = new Set<string>();

  constructor(transport: "auto" | "worker" | HostTransport = "auto") {
    if (transport === "auto") transport = servedByHost() ? new HostTransport(hostUrl()) : "worker";
    if (transport instanceof HostTransport) {
      this.hosted = transport;
      this.main = transport;
    } else {
      this.hosted = null;
      this.main = new EngineWorker();
      this.pool = new PowerPool(() => new EngineWorker(), poolSize(navigator));
    }
  }

  call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    return this.main.call<T>(cmd, args).catch((e) => {
      if (e instanceof EngineError && e.message === `not ported: ${cmd}`) this.unported.add(cmd);
      throw e;
    });
  }

  // False once the engine said it does not have the command
  ported(cmd: string): boolean {
    return !this.unported.has(cmd);
  }

  // Node power of the build as it is now, on the pool's copies of it; on
  // the host, on its session (native, on threads, it needs no copy). An
  // aborted search rejects with the signal's reason
  async nodePower(args: { index: number; cluster?: number[] }, signal?: AbortSignal): Promise<NodePower> {
    if (!this.pool) return this.main.call("nodePower", args);
    const { xml } = await this.main.call<{ xml: string }>("saveXml");
    return this.pool.run(xml, args, signal);
  }
}
