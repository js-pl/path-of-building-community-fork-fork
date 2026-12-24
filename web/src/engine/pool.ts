// Node power spread over several workers, each with a copy of the build.
//
// The engine lists the search's calculations, the same list on every
// worker (`nodePowerStart`); the workers make them in short slices
// (`nodePowerPart`), whoever is free taking the next; the first worker
// makes the answer from all the numbers (`nodePowerFinish`), which is
// `nodePower`'s to the bit however the slices fell. Between slices a
// search can be cancelled, so an edit never waits for an old one.
//
// Workers start with the first search. One that doesn't start, or fails,
// leaves its slices to the others; when the first fails, it runs the
// search in one piece, whose answer or error is the engine's own.

import type { Transport } from "./client";

export interface PoolWorker extends Transport {
  stop(): void;
}

// How long a slice should take, about: the wait of a cancelled search
const sliceMs = 80;
// Helpers not used this long are stopped, an engine takes up to 200 MB
const defaultIdleMs = 60_000;
// Helpers that failed to start before no more are tried
const maxFailures = 2;

// How many workers search: one for each core but the one of the page and
// the main worker, at most four, two on devices with up to 4 GB and one
// with up to 2 GB. Only Chromium tells the memory; without it, a touch
// device is taken for a small one.
export function poolSize(nav: { hardwareConcurrency?: number; deviceMemory?: number; maxTouchPoints?: number }): number {
  const memory = nav.deviceMemory ?? (nav.maxTouchPoints ? 4 : 8);
  const most = memory <= 2 ? 1 : memory <= 4 ? 2 : 4;
  return Math.max(1, Math.min(most, (nav.hardwareConcurrency ?? 2) - 1));
}

type Args = Record<string, unknown>;
type Slice = { from: number; to: number };

// One search's calculations, taken in slices by its workers
class Split {
  private jobs = 0;
  private next = 0;
  private values = new Map<number, string>();
  // Slices a helper failed at, and those the helpers are at
  private left: Slice[] = [];
  private flying = new Set<Promise<void>>();
  private over = false;
  private signal: AbortSignal | undefined;
  private begun: Promise<void>;
  private open!: () => void;

  constructor(signal?: AbortSignal) {
    this.signal = signal;
    this.begun = new Promise((r) => (this.open = r));
  }

  // Whether there is nothing more to do
  get ended(): boolean {
    return this.over || !!this.signal?.aborted;
  }

  // The first worker listed the calculations
  begin(jobs: number) {
    this.jobs = jobs;
    this.open();
  }

  end() {
    this.over = true;
    this.open();
  }

  private take(size: number): Slice | undefined {
    const slice = this.left.pop();
    if (slice || this.next >= this.jobs) return slice;
    const from = this.next;
    this.next = Math.min(this.jobs, from + size);
    return { from, to: this.next };
  }

  // A worker's slices until none is left; how many each takes follows
  // from how long its last one took
  private async work(worker: PoolWorker) {
    let size = 4;
    for (let slice; !this.ended && (slice = this.take(size)); ) {
      const t = performance.now();
      try {
        const { values } = await worker.call<{ values: string }>("nodePowerPart", slice);
        this.values.set(slice.from, values);
      } catch (e) {
        this.left.push(slice);
        throw e;
      }
      const n = slice.to - slice.from;
      size = Math.max(1, Math.min(n * 4, Math.round((n * sliceMs) / Math.max(1, performance.now() - t))));
    }
  }

  // A helper's work, with as many calculations listed as it has
  async help(worker: PoolWorker, jobs: number) {
    await this.begun;
    if (this.ended || jobs !== this.jobs) return;
    const work: Promise<void> = this.work(worker)
      // The first worker takes the slice, and tells whether the engine
      // can't calculate it
      .catch(() => {})
      .finally(() => this.flying.delete(work));
    this.flying.add(work);
    await work;
  }

  // The first worker's work: every calculation's numbers, in order
  async finish(worker: PoolWorker): Promise<string> {
    await this.work(worker);
    while (this.flying.size) {
      await Promise.race(this.flying);
      await this.work(worker);
    }
    this.signal?.throwIfAborted();
    return [...this.values.entries()]
      .sort((a, b) => a[0] - b[0])
      .map((v) => v[1])
      .join("");
  }
}

// A worker and the build it holds
class Member {
  readonly worker: PoolWorker;
  private xml: string | null = null;
  // Its part of the last search, which the next one waits for
  task: Promise<void> = Promise.resolve();

  constructor(worker: PoolWorker) {
    this.worker = worker;
  }

  async load(xml: string) {
    if (xml === this.xml) return;
    this.xml = null;
    await this.worker.call("loadXml", { xml });
    this.xml = xml;
  }

  // Lists the search's calculations; how many there are
  async start(args: Args): Promise<number> {
    return (await this.worker.call<{ jobs: number }>("nodePowerStart", args)).jobs;
  }
}

export class PowerPool {
  private make: () => PoolWorker;
  private size: number;
  private idleMs: number;
  private first: Member | null = null;
  private helpers: Member[] = [];
  private failures = 0;
  private last: Promise<unknown> = Promise.resolve();
  private idle: ReturnType<typeof setTimeout> | undefined;

  constructor(make: () => PoolWorker, size: number, idleMs = defaultIdleMs) {
    this.make = make;
    this.size = size;
    this.idleMs = idleMs;
  }

  // `nodePower` of a build. One search runs at a time: cancel the last one
  // rather than wait for it
  run<T>(xml: string, args: Args, signal?: AbortSignal): Promise<T> {
    const r = this.last.then(() => this.search<T>(xml, args, signal));
    this.last = r.catch(() => {});
    return r;
  }

  private async search<T>(xml: string, args: Args, signal?: AbortSignal): Promise<T> {
    signal?.throwIfAborted();
    clearTimeout(this.idle);
    const first = (this.first ??= new Member(this.make()));
    const split = new Split(signal);
    this.help(split, xml, args);
    try {
      await first.load(xml);
      signal?.throwIfAborted();
      try {
        split.begin(await first.start(args));
        const values = await split.finish(first.worker);
        return await first.worker.call<T>("nodePowerFinish", { values });
      } catch {
        signal?.throwIfAborted();
        return await first.worker.call<T>("nodePower", args);
      }
    } catch (e) {
      if (!signal?.aborted) {
        // The next search gets a worker of its own
        first.worker.stop();
        this.first = null;
      }
      throw e;
    } finally {
      split.end();
      this.idle = setTimeout(() => this.stopHelpers(), this.idleMs);
    }
  }

  // Sets the helpers to work on a search, each once it is ready
  private help(split: Split, xml: string, args: Args) {
    while (this.helpers.length < this.size - 1 && this.failures < maxFailures) {
      this.helpers.push(new Member(this.make()));
    }
    for (const h of this.helpers) {
      h.task = h.task.then(async () => {
        if (split.ended) return;
        let jobs;
        try {
          await h.load(xml);
          if (split.ended) return;
          jobs = await h.start(args);
        } catch {
          this.failures++;
          h.worker.stop();
          this.helpers = this.helpers.filter((x) => x !== h);
          return;
        }
        await split.help(h.worker, jobs);
      });
    }
  }

  private stopHelpers() {
    for (const h of this.helpers) h.worker.stop();
    this.helpers = [];
  }
}
