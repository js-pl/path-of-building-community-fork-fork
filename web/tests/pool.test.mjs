// Node power spread over workers (src/engine/pool.ts), with stand-ins for
// the engines: the slices' numbers join in order whichever worker made
// them, helpers start with the first search and may fail or never come
// up, and a cancelled search makes way for the next. That the engine's
// answer is `nodePower`'s: engine.test.mjs and the session's
// node_power_parts test.
import { test } from "node:test";
import assert from "node:assert/strict";

const { PowerPool, poolSize } = await import("../src/engine/pool.ts");

const jobs = 300;
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
// The numbers of calculations `from` to `to` of a build
const numbers = (xml, from, to) => Array.from({ length: to - from }, (_, i) => `${xml}${from + i};`).join("");

// Engines answering in the order asked; `behave` may fail or hold up the
// command of the n-th engine made
function engines(behave = () => {}) {
  const made = [];
  const make = () => {
    const w = { n: made.length, log: [], slices: 0, stopped: false, xml: null, started: null };
    let queue = Promise.resolve();
    const run = async (cmd, args) => {
      w.log.push(cmd);
      await behave(w, cmd, args);
      if (w.stopped) throw new Error("stopped");
      if (cmd === "loadXml") return void (w.xml = args.xml);
      if (cmd === "nodePower") return { whole: w.xml };
      if (cmd === "nodePowerStart") return (w.started = w.xml), { jobs };
      if (cmd === "nodePowerFinish") return { from: args.values };
      assert.equal(cmd, "nodePowerPart");
      assert.ok(args.from < args.to && args.to <= jobs);
      w.slices++;
      await wait(1);
      return { values: numbers(w.started, args.from, args.to) };
    };
    w.call = (cmd, args) => {
      const r = queue.then(() => run(cmd, args));
      queue = r.catch(() => {});
      return r;
    };
    w.stop = () => (w.stopped = true);
    made.push(w);
    return w;
  };
  return { made, make };
}

test("the slices of all workers join in order", async () => {
  const { made, make } = engines();
  const pool = new PowerPool(make, 3, 50);
  assert.equal(made.length, 0);
  assert.deepEqual(await pool.run("a", { index: 1 }), { from: numbers("a", 0, jobs) });
  assert.equal(made.length, 3);
  assert.ok(made.every((w) => w.slices > 0), "every worker helped");
  // The same build isn't loaded again, another is
  await pool.run("a", { index: 2 });
  assert.deepEqual(await pool.run("b", { index: 2 }), { from: numbers("b", 0, jobs) });
  assert.equal(made.length, 3);
  assert.equal(made[0].log.filter((c) => c === "loadXml").length, 2);
});

test("one worker searches in slices too", async () => {
  const { made, make } = engines();
  assert.deepEqual(await new PowerPool(make, 1, 50).run("a", {}), { from: numbers("a", 0, jobs) });
  assert.equal(made.length, 1);
  assert.ok(made[0].slices > 1);
});

test("a cancelled search makes way for the next", async () => {
  const { made, make } = engines((w, cmd) => (cmd === "nodePowerPart" ? wait(20) : undefined));
  const pool = new PowerPool(make, 3, 50);
  const c = new AbortController();
  const old = pool.run("a", {}, c.signal);
  while (!made[0]?.slices) await wait(1);
  c.abort();
  const next = pool.run("b", {});
  await assert.rejects(old, { name: "AbortError" });
  const slices = made.reduce((n, w) => n + w.slices, 0);
  assert.ok(slices < 10, `${slices} slices of the old search`);
  assert.deepEqual(await next, { from: numbers("b", 0, jobs) });
  assert.ok(made.every((w) => !w.stopped));
  // One cancelled before it began does nothing
  const log = made[0].log.length;
  await assert.rejects(pool.run("c", {}, c.signal), { name: "AbortError" });
  assert.equal(made[0].log.length, log);
});

test("helpers that don't start are given up", async () => {
  const { made, make } = engines((w) => {
    if (w.n > 0) throw new Error("out of memory");
  });
  const pool = new PowerPool(make, 3, 50);
  for (const xml of ["a", "b", "c"]) {
    assert.deepEqual(await pool.run(xml, {}), { from: numbers(xml, 0, jobs) });
  }
  assert.equal(made.length, 3);
  assert.ok(made[1].stopped && made[2].stopped);
});

test("a helper that never starts doesn't hold up the search", async () => {
  const { make } = engines((w) => (w.n > 0 ? new Promise(() => {}) : undefined));
  const pool = new PowerPool(make, 2, 50);
  assert.deepEqual(await pool.run("a", {}), { from: numbers("a", 0, jobs) });
  assert.deepEqual(await pool.run("b", {}), { from: numbers("b", 0, jobs) });
});

test("a slice a helper fails at goes to the first worker", async () => {
  const { made, make } = engines((w, cmd) => {
    if (w.n > 0 && cmd === "nodePowerPart") throw new Error("trap");
  });
  assert.deepEqual(await new PowerPool(make, 3, 50).run("a", {}), { from: numbers("a", 0, jobs) });
  assert.equal(made[1].slices + made[2].slices, 0);
  assert.ok(made[1].log.includes("nodePowerPart"));
});

test("a search that can't be split runs whole, with the engine's own answer", async () => {
  const { make } = engines((w, cmd, args) => {
    if (cmd === "nodePowerPart" && args.to > 100) throw new Error("not ported");
  });
  assert.deepEqual(await new PowerPool(make, 3, 50).run("a", {}), { whole: "a" });

  const bad = engines((w, cmd) => {
    if (cmd.startsWith("nodePower") && w.n === 0) throw new Error(`no ${cmd}`);
  });
  const pool = new PowerPool(bad.make, 1, 50);
  await assert.rejects(pool.run("a", {}), /no nodePower$/);
  // The next search has a new first worker
  assert.ok(bad.made[0].stopped);
  assert.deepEqual(await pool.run("a", {}), { from: numbers("a", 0, jobs) });
});

test("helpers left idle are stopped, the first worker stays", async () => {
  const { made, make } = engines();
  const pool = new PowerPool(make, 3, 50);
  await pool.run("a", {});
  await wait(100);
  assert.deepEqual(made.map((w) => w.stopped), [false, true, true]);
  assert.deepEqual(await pool.run("a", {}), { from: numbers("a", 0, jobs) });
  assert.equal(made.length, 5);
});

test("the number of workers", () => {
  assert.equal(poolSize({}), 1);
  assert.equal(poolSize({ hardwareConcurrency: 1 }), 1);
  assert.equal(poolSize({ hardwareConcurrency: 4, deviceMemory: 8 }), 3);
  assert.equal(poolSize({ hardwareConcurrency: 16, maxTouchPoints: 0 }), 4);
  assert.equal(poolSize({ hardwareConcurrency: 8, deviceMemory: 4 }), 2);
  assert.equal(poolSize({ hardwareConcurrency: 8, deviceMemory: 2 }), 1);
  // A phone that doesn't tell its memory
  assert.equal(poolSize({ hardwareConcurrency: 6, maxTouchPoints: 5 }), 2);
});
