// The engine client's transports, under Node with stand-ins for the
// browser: a page with `<meta name="pob-host">` talks to the host over
// its WebSocket, any other page to its wasm workers. On the host, answers
// match their requests, and the client hears of changes it didn't make.
import { test } from "node:test";
import assert from "node:assert/strict";

class FakeWorker {
  static made = 0;
  static sent = [];
  static all = [];
  constructor() {
    FakeWorker.made++;
    FakeWorker.all.push(this);
  }
  postMessage(m) {
    FakeWorker.sent.push(m);
  }
}

// The engine's files: an empty wasm module, a bundle of three bytes
const fetched = [];
globalThis.fetch = async (url) => {
  fetched.push(url);
  return new Response(url.endsWith(".wasm") ? new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]) : new Uint8Array(3));
};

class FakeSocket {
  static last = null;
  constructor(url) {
    this.url = url;
    this.sent = [];
    FakeSocket.last = this;
    queueMicrotask(() => this.onopen?.());
  }
  send(text) {
    this.sent.push(JSON.parse(text));
  }
  // A message from the host
  push(m) {
    this.onmessage?.({ data: JSON.stringify(m) });
  }
}

function page(hosted) {
  globalThis.document = {
    baseURI: "http://127.0.0.1:8730/",
    querySelector: (sel) => (hosted && sel === 'meta[name="pob-host"]' ? {} : null),
  };
  globalThis.location = { protocol: "http:", host: "127.0.0.1:8730" };
  // Two cores: a pool of one worker
  Object.defineProperty(globalThis, "navigator", { value: { hardwareConcurrency: 2 }, configurable: true });
  globalThis.Worker = FakeWorker;
  globalThis.WebSocket = FakeSocket;
}

const { Engine, EngineError } = await import("../src/engine/client.ts");

const until = async (done) => {
  while (!done()) await tick();
};
const tick = () => new Promise((r) => setTimeout(r, 0));

test("a page of its own uses the workers", async () => {
  page(false);
  FakeWorker.made = 0;
  FakeSocket.last = null;
  const e = new Engine();
  assert.equal(e.hosted, null);
  assert.equal(FakeWorker.made, 1);
  assert.equal(FakeSocket.last, null);
  // The pool's workers start with the first search
  const search = new AbortController();
  e.nodePower({ index: 1 }, search.signal);
  await until(() => FakeWorker.sent.length === 2);
  const [a, save] = FakeWorker.sent;
  assert.deepEqual(save, { id: 1, req: { cmd: "saveXml" } });
  FakeWorker.all[0].onmessage({ data: { id: 1, res: { ok: { xml: "<x/>" } } } });
  await until(() => FakeWorker.sent.length === 4);
  assert.equal(FakeWorker.made, 2);
  const [, , b, c] = FakeWorker.sent;
  // The engine is loaded once for all, and sent before the first request
  assert.deepEqual(fetched.sort(), ["http://127.0.0.1:8730/data/core.bin", "http://127.0.0.1:8730/engine.wasm"]);
  assert.ok(a.init.module instanceof WebAssembly.Module);
  assert.equal(a.init, b.init);
  assert.equal(a.init.bundle.byteLength, 3);
  assert.deepEqual(c, { id: 1, req: { cmd: "loadXml", xml: "<x/>" } });
});

test("a page the host served uses its WebSocket", async () => {
  page(true);
  FakeWorker.made = 0;
  const e = new Engine();
  assert.ok(e.hosted);
  assert.equal(FakeWorker.made, 0);
  const ws = FakeSocket.last;
  assert.equal(ws.url, "ws://127.0.0.1:8730/ws");
  ws.push({ event: "hello", build: "RF", version: 0, history: true });
  assert.equal(e.hosted.build, "RF");
  assert.equal(e.hosted.history, true);

  const events = [];
  e.hosted.onEvent((ev) => events.push(ev));

  // A command's own `id` stays the command's
  const click = e.call("clickNode", { id: 36634 });
  await tick();
  assert.deepEqual(ws.sent[0], { id: 1, req: { cmd: "clickNode", id: 36634 } });
  ws.push({ id: 1, ok: { done: true }, version: 1 });
  assert.deepEqual(await click, { done: true });
  // Its change event is the client's own: not passed on
  ws.push({ event: "change", build: "RF", version: 1, label: "allocate", source: "user" });
  assert.equal(events.length, 0);
  // An agent's is
  ws.push({ event: "change", build: "RF", version: 2, label: "level 90", source: "agent claude" });
  assert.equal(events.length, 1);
  assert.equal(events[0].source, "agent claude");
  assert.equal(e.hosted.version, 2);

  // One made outside PoB is found while a request is answered, so it can
  // be older than the answer, and is passed on all the same
  const level = e.call("setLevel");
  await tick();
  ws.push({ id: 2, ok: {}, version: 4 });
  await level;
  ws.push({ event: "change", build: "RF", version: 3, label: "changed outside PoB", source: "outside" });
  ws.push({ event: "change", build: "RF", version: 4, label: "level 91", source: "user" });
  assert.equal(events.length, 2);
  assert.equal(events[1].source, "outside");
  assert.equal(e.hosted.version, 4);
  // Edits committed later: the same version by another name
  ws.push({ event: "commit", build: "RF", version: 4, name: "1a2b3c4d5e" });
  assert.equal(e.hosted.versionName, "1a2b3c4d5e");
  // Late news of an older version changes nothing
  ws.push({ event: "commit", build: "RF", version: 3, name: "0000000000" });
  ws.push({ event: "commit", build: "Other", version: 9, name: "0000000000" });
  assert.equal(e.hosted.versionName, "1a2b3c4d5e");
  events.length = 2;

  // Errors are the engine's
  const bad = e.call("nope");
  await tick();
  ws.push({ id: 3, error: "not ported: nope" });
  await assert.rejects(bad, (err) => err instanceof EngineError && err.message === "not ported: nope");
  assert.equal(e.ported("nope"), false);

  // The host's own requests, and node power goes to the host too
  const b = e.hosted.host("builds");
  const p = e.nodePower({ index: 1 });
  await tick();
  assert.deepEqual(ws.sent[3], { id: 4, host: "builds", args: {} });
  assert.deepEqual(ws.sent[4], { id: 5, req: { cmd: "nodePower", index: 1 } });
  ws.push({ id: 5, ok: [1] });
  ws.push({ id: 4, ok: { builds: ["RF"] } });
  assert.deepEqual(await b, { builds: ["RF"] });
  assert.deepEqual(await p, [1]);

  // A closed connection fails what waits, and what comes after
  const waiting = e.call("state");
  await tick();
  ws.onclose();
  assert.deepEqual(events.at(-1), { event: "closed" });
  await assert.rejects(waiting, EngineError);
  await assert.rejects(e.call("state"), EngineError);
});
