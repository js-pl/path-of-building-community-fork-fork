// End to end on `pob host`: Playwright drives the web app the host serves
// while `pob ctl` edits the same build as an agent would; the agent's
// change shows in the sidebar without a reload, and the UI's own edit is
// committed to the build's history as the user's.
//
//   npm run build && cargo build --release -p cli
//   node tests/host-smoke.mjs            (POB=<pob binary> picks another)
//
// Needs Playwright with Chromium and git; not part of `npm test`.
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, copyFileSync, rmSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright");

const web = join(dirname(fileURLToPath(import.meta.url)), "..");
const root = join(web, "..");
const pob = process.env.POB ?? join(root, "target/release/pob");
const dir = mkdtempSync(join(tmpdir(), "pob-smoke-"));
const builds = join(dir, "builds");
const socket = join(dir, "run/control.sock");
mkdirSync(join(builds, "RF"), { recursive: true });
copyFileSync(join(root, "corpus/generated/gen-0003.xml"), join(builds, "RF/build.xml"));

// Made-up currency prices, as the host keeps them, with the next request
// hours away; and no way out, so that GGG is never asked from here
const data = join(dir, "data");
const prices = join(data, "path-of-building-fork-fork/prices");
const now = Math.floor(Date.now() / 1000);
const hour = Math.floor(now / 3600) * 3600 - 3600;
const [chaos, divine, vaal] = ["RerollRare", "ModValues", "Corrupt"].map((c) => `Metadata/Items/Currency/Currency${c}`);
mkdirSync(prices, { recursive: true });
writeFileSync(join(prices, "state.json"), JSON.stringify({ next: now + 12 * 3600 }));
writeFileSync(
  join(prices, `${hour}.json`),
  JSON.stringify({
    hour,
    leagues: {
      "Made Up": [
        { item: divine, divine: false, items: 100, orbs: 15000, range: [140, 160] },
        { item: vaal, divine: false, items: 4, orbs: 2, range: null },
      ],
      Other: [{ item: divine, divine: false, items: 100, orbs: 9000, range: null }],
    },
  }),
);

const host = spawn(pob, ["host", "--builds", builds, "--socket", socket, "--listen", "none", "--web", "127.0.0.1:0", "--app", join(web, "dist"), "--build", "RF", "--no-open"], {
  stdio: ["ignore", "ignore", "pipe"],
  env: { ...process.env, POB_SETTINGS: join(dir, "settings.json"), XDG_DATA_HOME: data, HTTPS_PROXY: "http://127.0.0.1:9", ALL_PROXY: "http://127.0.0.1:9", NO_PROXY: "" },
});
let log = "";
const url = await new Promise((resolve, reject) => {
  host.stderr.on("data", (d) => {
    log += d;
    const m = log.match(/the web app on (\S+)/);
    if (m) resolve(m[1]);
  });
  host.on("exit", (c) => reject(new Error(`pob host exited (${c}): ${log}`)));
});

const ctl = (...args) => JSON.parse(execFileSync(pob, ["ctl", "--socket", socket, "--build", "RF", "--agent", "smoke", "--json", ...args], { encoding: "utf8" })).ok;

const browser = await chromium.launch();
try {
  const context = await browser.newContext();
  const page = await context.newPage();
  page.on("pageerror", (e) => console.error("page:", e.message));
  // What the page tells of the tab, the selection and the pointer
  const reports = [];
  page.on("websocket", (ws) =>
    ws.on("framesent", ({ payload }) => {
      const m = JSON.parse(payload);
      if (m.host === "context") reports.push(m.args);
    }),
  );
  await page.goto(url);
  const sidebar = page.locator("aside.sidebar");
  await sidebar.waitFor({ timeout: 120_000 });
  await page.waitForFunction(() => document.querySelector("aside.sidebar")?.textContent?.length, null, { timeout: 120_000 });
  const before = await sidebar.innerText();

  // An agent's edit shows at once
  const opened = ctl("summary").version;
  const r = ctl("allocate", "nodes=[36634]");
  assert.match(r.version, /^[0-9a-f]{10}$/, JSON.stringify(r));
  await page.waitForFunction((b) => document.querySelector("aside.sidebar")?.innerText !== b, before, { timeout: 30_000 });
  console.log(`agent's step shown: ${r.label}`);
  // The version shown is the commit
  const versionName = page.locator(".topbar .version-name");
  await page.waitForFunction((v) => document.querySelector(".topbar .version-name")?.textContent === v, r.version, { timeout: 30_000 });

  // The UI's undo undoes it, as the user
  await page.getByRole("tab", { name: "Tree" }).click();
  await page.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction((b) => document.querySelector("aside.sidebar")?.innerText === b, before, { timeout: 30_000 });
  const changes = ctl("changes_since", `version=${opened}`).changes;
  assert.deepEqual(
    changes.map((c) => c.source),
    ["agent ctl", "user"],
    JSON.stringify(changes),
  );

  // The history tab: the changes with who made them, and a restore
  await page.getByRole("tab", { name: "History" }).click();
  const steps = page.locator(".history-tab .steps li");
  await steps.first().waitFor();
  assert.deepEqual(await page.locator(".history-tab .steps .source").allInnerTexts(), ["you", "ctl"]);
  const changesShown = (n) =>
    page.waitForFunction((n) => document.querySelectorAll(".history-tab .steps li").length === n, n, { timeout: 30_000 });

  // Redo the agent's step the undo took back, then undo it again
  await page.getByRole("button", { name: /^Redo/ }).click();
  await changesShown(3);
  const redone = ctl("changes_since").changes[2];
  assert.ok(redone.label.startsWith("redo allocate"), JSON.stringify(redone));
  await page.getByRole("button", { name: /^Undo/ }).click();
  await changesShown(4);

  // A version named, found again, and put beside the build
  const versions = page.locator(".history-tab .versions tr");
  await versions.last().getByRole("button", { name: "Name" }).click();
  await page.getByRole("textbox", { name: "Name" }).fill("Before it all");
  await page.getByRole("button", { name: "Save" }).click();
  await page.locator(".given-name", { hasText: "Before it all" }).waitFor();
  await page.getByLabel("Only named versions").check();
  await page.waitForFunction(() => document.querySelectorAll(".history-tab .versions tr").length === 1, null, { timeout: 30_000 });
  await versions.last().getByRole("button", { name: "Compare" }).click();
  await page.getByRole("tab", { name: "Compare", selected: true }).waitFor();
  await page.locator("main").getByText("Before it all").first().waitFor({ state: "attached" });
  await page.getByRole("tab", { name: "History" }).click();
  console.log("the history: a version named, and compared with now");

  const restoreButtons = page.getByRole("button", { name: "Restore" });
  await restoreButtons.first().waitFor();
  // The newest commit, the redone step, which the undo (still waiting to
  // be committed) took back: a new change, so nothing is left to redo
  await restoreButtons.first().click();
  await page.getByRole("dialog", { name: "Restore" }).getByRole("button", { name: "Restore" }).click();
  await changesShown(5);
  const last = ctl("changes_since").changes[4];
  assert.ok(last.label.startsWith("restore "), JSON.stringify(last));
  assert.equal(await page.getByRole("button", { name: /^Redo/ }).count(), 0);

  // The agents tab: an agent's copy, kept among the user's builds
  ctl("copy", "name=try");
  ctl("copy", "name=other");
  await page.getByRole("tab", { name: "Agents" }).click();
  // On a phone too, nothing of the host's tabs and dialogs is cut off
  const desktop = page.viewportSize();
  await page.setViewportSize({ width: 390, height: 844 });
  const cut = () =>
    page.evaluate(() =>
      ["html", ".content", "dialog .modal-body"].flatMap((s) => [...document.querySelectorAll(s)]).filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => e.className || e.tagName),
    );
  await page.locator(".agent-dir").waitFor();
  assert.deepEqual(await cut(), [], "Agents on a phone");
  await page.getByRole("tab", { name: "History" }).click();
  await page.locator(".versions tr").first().waitFor();
  assert.deepEqual(await cut(), [], "History on a phone");
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "history-phone.png") });
  await page.getByRole("button", { name: "Options" }).click();
  await page.getByText("The host keeps a history now.").waitFor();
  assert.deepEqual(await cut(), [], "Options on a phone");
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "options-phone.png") });
  await page.keyboard.press("Escape");
  await page.getByRole("tab", { name: "Agents" }).click();
  await page.locator(".agent-dir").waitFor();
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "agents-phone.png") });
  await page.setViewportSize(desktop);
  await page.locator(".agent-dir tr", { hasText: "try" }).getByRole("button", { name: "Keep" }).click();
  await page.getByText("Kept as try.").waitFor({ timeout: 30_000 });
  // Cleaning up asks first, then moves the directory to the trash
  await page.getByRole("button", { name: "Clean up", exact: true }).click();
  const cleanUp = page.getByRole("dialog", { name: "Clean up" });
  await cleanUp.getByRole("button", { name: "Cancel" }).click();
  await cleanUp.waitFor({ state: "detached" });
  assert.equal(await page.locator(".agent-dir").count(), 1);
  await page.getByRole("button", { name: "Clean up", exact: true }).click();
  await cleanUp.getByRole("button", { name: "Move to the trash" }).click();
  await page.getByText("No agent directories.").waitFor({ timeout: 30_000 });
  // ... from where it comes back, and is cleaned up again
  await page.locator(".trash").getByRole("button", { name: "Put back" }).click();
  await page.locator(".agent-dir").waitFor({ timeout: 30_000 });
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "agents-back.png") });
  await page.getByRole("button", { name: "Clean up all" }).click();
  await cleanUp.getByRole("button", { name: "Move to the trash" }).click();
  await page.locator(".trash").waitFor({ timeout: 30_000 });
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "trash.png") });

  // ... and a harness started with `pob agent --no-container`, marked
  const mcp = spawn(pob, ["mcp", "--socket", socket, "--build", "RF", "--agent", "free", "--unsandboxed"], { stdio: ["pipe", "ignore", "inherit"] });
  const rpc = (id, method, params) => mcp.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
  rpc(1, "initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "claude-code", version: "1" } });
  rpc(2, "tools/call", { name: "builds", arguments: {} });
  await page.locator(".agents-tab .mark-unsandboxed").waitFor({ timeout: 30_000 });
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "agents.png") });
  mcp.stdin.end();

  // ... a search an agent began: its progress, and cancelled here
  const started = ctl("front", "seconds=300", "wait=0", "candidates=200", "combine=6", "beam=60").job;
  assert.equal(started.status, "running", JSON.stringify(started));
  const search = page.locator(".agents-tab .jobs tr").first();
  await search.getByText("front on RF").waitFor({ timeout: 30_000 });
  await search.getByText("Best so far:").waitFor({ timeout: 60_000 });
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "jobs.png") });
  await page.setViewportSize({ width: 390, height: 844 });
  assert.deepEqual(await cut(), [], "Searches on a phone");
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "jobs-phone.png") });
  await page.setViewportSize(desktop);
  await search.getByRole("button", { name: "Cancel" }).click();
  await search.getByText("cancelled").waitFor({ timeout: 60_000 });
  assert.equal(ctl("job", `job=${started.id}`, "wait=0").job.status, "cancelled");
  console.log("the agents tab: a build kept, an unsandboxed connection marked, a search cancelled");

  // Several builds: the picker shows another build in this page, and a
  // second page shows one of its own; an edit names its build
  const picker = page.getByLabel("Build");
  await page.waitForFunction(() => [...document.querySelectorAll(".build-picker option")].some((o) => o.textContent === "try"), null, { timeout: 30_000 });
  await picker.selectOption("try");
  await page.waitForFunction(() => document.querySelector(".build-picker select")?.value === "try", null, { timeout: 30_000 });
  const second = await context.newPage();
  await second.goto(new URL("/?build=RF", url).href);
  await second.waitForFunction(() => document.querySelector(".build-picker select")?.value === "RF", null, { timeout: 120_000 });
  const tryEdit = JSON.parse(execFileSync(pob, ["ctl", "--socket", socket, "--build", "try", "--json", "set_level", "level=42"], { encoding: "utf8" })).ok;
  assert.match(tryEdit.version, /^[0-9a-f]{10}$/, JSON.stringify(tryEdit));
  assert.equal(await second.locator(".build-picker select").inputValue(), "RF");
  await second.close();
  await picker.selectOption("RF");
  await page.waitForFunction(() => document.querySelector(".build-picker select")?.value === "RF", null, { timeout: 30_000 });
  console.log("several builds: the picker and a second page");

  // Importing over the build shown asks first and keeps the old build in
  // the history; importing to a new build leaves this one alone
  const importTab = page.getByRole("tab", { name: "Import/Export" });
  const shown = () => page.locator(".build-picker select").inputValue();
  const xml = readFileSync(join(root, "corpus/generated/gen-0004.xml"), "utf8");
  await picker.selectOption("try");
  await page.waitForFunction(() => document.querySelector(".build-picker select")?.value === "try", null, { timeout: 30_000 });
  await importTab.click();
  const importMode = page.getByLabel("Import mode");
  const go = page.getByRole("button", { name: "Import", exact: true });
  const input = page.locator(".import-tab textarea").first();
  await input.fill("not a code");
  await page.getByText("Invalid input").waitFor();
  assert.ok(await go.isDisabled());
  await input.fill(xml);
  await page.getByText("XML is valid").waitFor();
  assert.equal(await importMode.inputValue(), "this");
  await go.click();
  const ask = page.getByRole("dialog", { name: "Build Import" });
  await ask.getByText("kept in its history").waitFor();
  await page.keyboard.press("Escape");
  await ask.waitFor({ state: "detached" });
  const tryBuild = join(builds, "try/build.xml");
  const old = readFileSync(tryBuild, "utf8");
  await go.click();
  await ask.getByRole("button", { name: "Import" }).click();
  await page.locator('[role="tab"][aria-selected="true"]', { hasText: "Tree" }).waitFor({ timeout: 30_000 });
  assert.equal(await shown(), "try");
  assert.notEqual(readFileSync(tryBuild, "utf8"), old);
  assert.equal(execFileSync("git", ["-C", join(builds, "try"), "show", "HEAD~1:build.xml"], { encoding: "utf8" }), old);
  await importTab.click();
  await input.fill(xml);
  await page.getByText("XML is valid").waitFor();
  await importMode.selectOption("new");
  await go.click();
  await page.waitForFunction(() => document.querySelector(".build-picker select")?.value === "Imported build", null, { timeout: 30_000 });
  // A link's code is downloaded by the host, here with the site's answer
  // put in its place; what the site refuses is left to paste
  const asked = [];
  await page.route(/\/download\?/, (r) => {
    asked.push(new URL(r.request().url()).search);
    return r.fulfill(asked.length === 1 ? { status: 502, body: "the site answered 403" } : { body: xml });
  });
  await importTab.click();
  await input.fill("https://pobb.in/abc");
  await importMode.selectOption("new");
  await go.click();
  await page.getByRole("link", { name: "Open its code" }).waitFor();
  await go.click();
  await page.waitForFunction(() => document.querySelector(".build-picker select")?.value === "Imported build (2)", null, { timeout: 30_000 });
  assert.deepEqual(asked, Array(2).fill("?https://pobb.in/pob/abc"));
  await page.unroute(/\/download\?/);
  // A character's JSON, from a file: into this build as one version, then
  // into a new one
  const character = {
    name: "MadeUp_Exile",
    class: "Witch",
    level: 12,
    equipment: [
      { id: "a", inventoryId: "Ring", frameType: 2, name: "Made Up Loop", typeLine: "Ruby Ring", ilvl: 5, explicitMods: ["+20 to maximum Life"] },
      { id: "b", inventoryId: "Helm", frameType: 0, name: "", typeLine: "No Such Hat", ilvl: 5 },
    ],
    passives: { hashes: [] },
  };
  await importTab.click();
  const characters = page.locator(".character-import");
  for (const into of ["this", "new"]) {
    await characters.locator('input[type="file"]').setInputFiles({ name: "character.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(character)) });
    await characters.getByText("MadeUp_Exile, level 12, Witch").waitFor();
    await characters.getByLabel("Character goes into").selectOption(into);
    await characters.getByRole("button", { name: "Import character" }).click();
    await characters.getByText("Left out, as PoB does not know them: No Such Hat.").waitFor({ timeout: 30_000 });
    const name = into === "this" ? "Imported build (2)" : "MadeUp_Exile";
    await page.waitForFunction((n) => document.querySelector(".build-picker select")?.value === n, name, { timeout: 30_000 });
    assert.match(execFileSync("git", ["-C", join(builds, name), "log", "-1", "--format=%s"], { encoding: "utf8" }), /^import character MadeUp_Exile/);
    assert.match(readFileSync(join(builds, name, "build.xml"), "utf8"), /Made Up Loop/);
  }
  await page.getByRole("tab", { name: "Tree" }).click();
  await picker.selectOption("RF");
  await page.waitForFunction(() => document.querySelector(".build-picker select")?.value === "RF", null, { timeout: 30_000 });
  console.log("import: a character, into this build, kept in the history, and to a new one");

  // ui_context: the tab and the socket group the page shows
  await page.getByRole("tab", { name: "Skills" }).click();
  let ui;
  const uiContext = async (what, done) => {
    for (let i = 0; i < 50; i++) {
      ui = ctl("ui_context");
      if (done(ui)) return;
      await page.waitForTimeout(200);
    }
    assert.fail(`ui_context: no ${what}: ${JSON.stringify(ui)}`);
  };
  await uiContext("Skills tab", (u) => u.tab === "Skills");
  assert.equal(ui.build, "RF", JSON.stringify(ui));
  assert.equal(ui.tab, "Skills", JSON.stringify(ui));
  assert.equal(ui.selection?.group, 1, JSON.stringify(ui));
  // ... the gem under the pointer, one report for a sweep over the rows,
  // none while it moves within one, and gone once it leaves
  const away = async () => {
    await page.mouse.move(0, 0);
    await uiContext("pointer away", (u) => u.hovered === null);
  };
  const quiet = () => page.waitForTimeout(700);
  assert.equal(ui.hovered, null, JSON.stringify(ui));
  const gemRows = page.locator(".gems tbody tr[data-hover]");
  assert.ok((await gemRows.count()) > 1);
  await quiet();
  let told = reports.length;
  for (const r of await gemRows.all()) await r.hover();
  for (let i = 0; i < 5; i++) await gemRows.first().hover({ position: { x: 5 + 20 * i, y: 5 } });
  await uiContext("hovered gem", (u) => u.hovered);
  assert.equal(ui.hovered.hovered_gem, ui.selection.gems[0], JSON.stringify(ui));
  assert.equal(ui.hovered.gem, 1);
  await gemRows.first().hover({ position: { x: 200, y: 8 } });
  await quiet();
  assert.equal(reports.length, told + 1, JSON.stringify(reports.slice(told)));
  await away();
  // Over it and away again at once: nothing to tell
  await quiet();
  told = reports.length;
  await gemRows.first().hover();
  await page.mouse.move(0, 0);
  await quiet();
  assert.equal(reports.length, told, JSON.stringify(reports.slice(told)));
  // ... an item in the list, and one worn; its name is the author's text
  await page.getByRole("tab", { name: "Items" }).click();
  const itemRow = page.locator(".item-list li").first();
  await itemRow.hover();
  await uiContext("hovered item", (u) => u.tab === "Items" && u.hovered?.item);
  const itemName = (await itemRow.innerText()).trim();
  assert.equal(ui.untrusted.hovered.item_name, itemName, JSON.stringify(ui));
  assert.ok(!JSON.stringify(ui.hovered).includes(itemName.split(",")[0]), JSON.stringify(ui));
  await page.locator('.slots tr[data-hover*="Weapon 1"]').first().hover();
  await uiContext("hovered slot", (u) => u.hovered?.slot?.startsWith("Weapon 1"));
  assert.equal(ui.hovered.equipped, true, JSON.stringify(ui));
  // Another build shown: its first report has no id of the old one's
  await itemRow.locator("button").click();
  await uiContext("selected item", (u) => u.selection?.item && u.hovered?.item);
  told = reports.length;
  await picker.selectOption("try");
  await page.waitForFunction(() => document.querySelector(".build-picker select")?.value === "try", null, { timeout: 30_000 });
  await page.locator(".slots tr[data-hover]").first().hover();
  await quiet();
  const [first] = reports.slice(told);
  assert.ok(first?.hovered?.slot && first.selection === null, JSON.stringify(reports.slice(told)));
  await picker.selectOption("RF");
  await page.waitForFunction(() => document.querySelector(".build-picker select")?.value === "RF", null, { timeout: 30_000 });
  await itemRow.hover();
  await uiContext("hovered item", (u) => u.tab === "Items" && u.hovered?.item);
  // Another tab by its key: the pointer is over nothing of the old one
  await page.keyboard.press("Alt+6");
  await uiContext("tab changed under the pointer", (u) => u.tab === "Notes" && u.hovered === null);
  // ... a calcs cell with its breakdown open, and a config option used
  await page.getByRole("tab", { name: "Calcs" }).click();
  const cell = page.locator(".calcs-tab td.has-breakdown").first();
  await cell.waitFor({ timeout: 60_000 });
  const value = (await cell.innerText()).trim();
  await cell.click();
  await uiContext("calcs cell", (u) => u.tab === "Calcs" && u.selection?.calc !== undefined);
  assert.equal(ui.selection.value, value, JSON.stringify(ui));
  await page.keyboard.press("Escape");
  await uiContext("closed breakdown", (u) => u.selection === null);
  await page.getByRole("tab", { name: "Config" }).click();
  await page.locator(".config-tab .config-option select").first().focus();
  await uiContext("config option", (u) => u.tab === "Config" && u.selection?.option);
  assert.ok(ui.selection.choices.includes(ui.selection.value), JSON.stringify(ui));
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "config.png") });
  console.log("ui_context: the page's tab, group, hovered gem and item, calcs cell and config option");

  // Another program changes the build's file: shown at once, with a notice
  const rfBuild = join(builds, "RF/build.xml");
  const level = () => page.locator("aside.sidebar").innerText();
  const levelBefore = await level();
  writeFileSync(rfBuild, readFileSync(rfBuild, "utf8").replace(/(<Build [^>]*?)level="\d+"/, '$1level="33"'));
  await page.getByText("This build was changed outside PoB.").waitFor({ timeout: 30_000 });
  await page.waitForFunction((b) => document.querySelector("aside.sidebar")?.innerText !== b, levelBefore, { timeout: 30_000 });
  assert.equal(ctl("summary").level, 33);
  // Its history fails: said at once, and a new one started on a click
  writeFileSync(join(builds, "RF/.git/refs/heads/main"), "");
  assert.throws(() => execFileSync(pob, ["ctl", "--socket", socket, "--build", "RF", "set_level", "level=34"], { stdio: "pipe" }));
  await page.getByRole("button", { name: "Details" }).click();
  const fails = page.locator(".history-fails");
  await fails.locator("pre").waitFor({ timeout: 30_000 });
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "history-fails.png") });
  await fails.getByRole("button", { name: "Start a new history" }).click();
  await page.getByRole("dialog", { name: "Start a new history" }).getByRole("button", { name: "Start a new history" }).click();
  await page.getByText("old-history-1.git").waitFor({ timeout: 30_000 });
  await fails.waitFor({ state: "detached" });
  assert.ok(ctl("set_level", "level=34").commit);
  console.log("a change outside PoB, and a failing history set aside");

  // Two loadouts: the versions of one, and that one restored alone
  const pick = page.locator(".loadout-picker select");
  const settled = () => page.waitForFunction(() => !document.querySelector(".busy-bar.shown"));
  await page.getByRole("button", { name: "Manage..." }).and(page.locator(".loadout-picker button")).click();
  const manage = page.getByRole("dialog", { name: "Manage Loadouts" });
  await manage.getByRole("button", { name: "New", exact: true }).click();
  await page.getByRole("dialog", { name: "New Loadout" }).getByRole("textbox").fill("Bossing");
  await page.getByRole("dialog", { name: "New Loadout" }).getByRole("button", { name: "Save" }).click();
  await manage.getByRole("option").filter({ hasText: "Bossing" }).waitFor();
  await page.keyboard.press("Escape");
  await manage.waitFor({ state: "detached" });
  await pick.selectOption({ label: "Bossing" });
  await settled();
  const wear = (text) => ctl("add_item", `text=${text}`, "slot=Helmet").commit;
  assert.ok(wear("Rarity: RARE\nDoom Crown\nHubris Circlet\n+80 to maximum Life\n"));
  assert.ok(wear("Rarity: RARE\nDoom Veil\nHubris Circlet\n+90 to maximum Life\n"));
  await page.getByRole("tab", { name: "History" }).click();
  const filter = page.getByLabel("Changes to");
  await filter.selectOption("Bossing");
  const rowsAre = (n) => page.waitForFunction((n) => document.querySelectorAll(".history-tab .versions tr").length === n, n, { timeout: 30_000 });
  // Made, and changed twice
  await rowsAre(3);
  assert.ok((await versions.allInnerTexts()).every((t) => t.includes("Bossing")));
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "history-loadout.png") });
  await versions.nth(1).getByRole("button", { name: "Restore" }).click();
  await page.getByRole("dialog", { name: "Restore" }).getByRole("button", { name: "Only “Bossing”" }).click();
  await rowsAre(4);
  const now = readFileSync(rfBuild, "utf8");
  const set = now.split("<ItemSet ").find((p) => p.split(">")[0].includes('title="Bossing"'));
  const helmet = set.match(/itemId="(\d+)"[^>]*name="Helmet"/)[1];
  const worn = now.split("<Item ").find((p) => p.startsWith(`id="${helmet}"`));
  assert.ok(worn.includes("Doom Crown"), worn.slice(0, 200));
  await filter.selectOption("");
  console.log("the history of one loadout, and that one restored");

  // Options: the history's git settings, saved to the settings file
  await page.getByRole("button", { name: "Options" }).click();
  const dialog = page.getByRole("dialog", { name: "Options" });
  await dialog.getByText("The host keeps a history now.").waitFor();
  await page.waitForTimeout(300);
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "options.png") });
  // The backup: tried where nothing is, then where a repository is
  const backup = join(dir, "backup.git");
  const test = dialog.getByRole("button", { name: "Test the backup" });
  assert.ok(await test.isDisabled());
  await dialog.getByLabel("Back up to:").fill(backup);
  await test.click();
  await dialog.locator(".backup-error", { hasText: "not appear to be a git repository" }).waitFor({ timeout: 30_000 });
  execFileSync("git", ["init", "--quiet", "--bare", backup]);
  await test.click();
  await dialog.getByText("It works").waitFor({ timeout: 30_000 });
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "backup.png") });
  await dialog.getByLabel("Git config file:").fill("/tmp/pob-gitconfig");
  await dialog.getByRole("button", { name: "Save" }).click();
  await dialog.waitFor({ state: "detached" });
  const saved = JSON.parse(readFileSync(join(dir, "settings.json"), "utf8"));
  assert.equal(saved.history.gitConfig, "/tmp/pob-gitconfig");
  assert.equal(saved.history.backup, backup);
  await page.getByRole("tab", { name: "History" }).click();
  await page.getByText("Not backed up yet.").waitFor({ timeout: 30_000 });
  if (process.env.SHOTS) {
    await page.getByRole("tab", { name: "History" }).click();
    await page.locator(".history-tab .versions tr").first().waitFor();
    await page.screenshot({ path: join(process.env.SHOTS, "history.png") });
  }

  // Currency prices: off until turned on, which wants a contact; then the
  // same for an agent
  await page.getByRole("button", { name: "Prices" }).click();
  const pricesDialog = page.getByRole("dialog", { name: "Currency prices" });
  await pricesDialog.getByText("nothing is asked for until you turn them on").waitFor();
  await pricesDialog.getByRole("button", { name: "Open the Options" }).click();
  await dialog.getByLabel("Currency prices:").check();
  await dialog.getByRole("button", { name: "Save" }).click();
  await dialog.locator(".error", { hasText: "contact" }).waitFor();
  await dialog.getByLabel("Your contact for GGG:").fill("me@example.org");
  await dialog.getByRole("button", { name: "Save" }).click();
  await dialog.waitFor({ state: "detached" });
  await page.getByRole("button", { name: "Prices" }).click();
  const row = pricesDialog.locator("tbody tr", { hasText: "Divine Orb" });
  await row.waitFor();
  assert.match(await row.innerText(), /150\s+1\s+100/);
  assert.match(await pricesDialog.locator("tbody tr.thin").innerText(), /Vaal Orb\s+0\.5\s+0\.003333\s+few: 4/);
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "prices.png") });
  await page.setViewportSize({ width: 390, height: 844 });
  assert.deepEqual((await cut()).filter((c) => c === "modal-body"), [], "Prices on a phone");
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "prices-phone.png") });
  await page.setViewportSize(desktop);
  await pricesDialog.getByLabel("League").selectOption("Other");
  await pricesDialog.locator("tbody tr", { hasText: "90" }).waitFor();
  await page.keyboard.press("Escape");
  const rates = ctl("prices", 'names=["divine"]');
  assert.equal(rates.chaos_per_divine, 150, JSON.stringify(rates));
  assert.equal(rates.fetching, false);

  // Importing a character: not without a client id; with one, the way to
  // GGG, which nobody follows here, and only its own way back counts
  const section = page.locator(".account-import");
  await page.getByRole("tab", { name: "Import/Export" }).click();
  await section.getByText("GGG isn't taking new ones now").waitFor();
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "character-off.png") });
  await page.getByRole("button", { name: "Options" }).click();
  await dialog.getByLabel("Client id for logging in:").fill("made-up");
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, "options-online.png") });
  await dialog.getByRole("button", { name: "Save" }).click();
  await dialog.waitFor({ state: "detached" });
  await section.getByRole("button", { name: "Log in" }).click();
  const way = section.getByRole("link", { name: "Continue at pathofexile.com" });
  const to = new URL(await way.getAttribute("href"));
  assert.equal(to.origin + to.pathname, "https://www.pathofexile.com/oauth/authorize");
  assert.equal(to.searchParams.get("scope"), "account:profile account:characters");
  assert.equal(to.searchParams.get("redirect_uri"), "http://127.0.0.1:8732/callback");
  assert.equal((await fetch(`${to.searchParams.get("redirect_uri")}?code=x&state=guess`)).status, 400);
  await section.getByText("Waiting for you to log in").waitFor();
  if (process.env.SHOTS) await section.screenshot({ path: join(process.env.SHOTS, "character-login.png") });
  await section.getByRole("button", { name: "Cancel" }).click();
  await section.getByRole("button", { name: "Log in" }).waitFor();

  // The host gone: the page says so
  host.kill();
  await page.getByText("The connection to pob host closed.").waitFor({ timeout: 30_000 });
  await page.getByRole("button", { name: "Reconnect" }).waitFor();
  console.log("ok: the UI and an agent on one build on the host");
} finally {
  await browser.close();
  host.kill();
  rmSync(dir, { recursive: true, force: true });
}
