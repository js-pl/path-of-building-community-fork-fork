// End to end on the browser-only app: Playwright drives the built bundle,
// its engine in the wasm workers, on a corpus build. Checks what a person
// would notice at once: every tab opens at desktop and phone width with
// nothing running out of the page or its box, and the keyboard reaches them.
//
//   npm run build:wasm && npm run build:data && npm run build
//   node tests/app-smoke.mjs
//
// Needs Playwright with Chromium; not part of `npm test`.
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { dirname, extname, join, normalize } from "node:path";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { gunzipSync } from "node:zlib";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright");

const web = join(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(web, "dist");
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm" };
const server = createServer(async (req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, "http://x").pathname));
  try {
    const body = await readFile(join(dist, path.endsWith("/") ? path + "index.html" : path));
    res.writeHead(200, { "content-type": types[extname(path) || ".html"] ?? "application/octet-stream" }).end(body);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}/`;

const xml = await readFile(join(web, "../corpus/generated/gen-0004.xml"), "utf8");
const other = await readFile(join(web, "../corpus/generated/gen-0013.xml"), "utf8");
const tabs = ["Import/Export", "Tree", "Skills", "Items", "Calcs", "Config", "Notes", "Party", "Compare"];
const ready = { Skills: ".group-editor", Items: ".slots", Calcs: ".calc-section", Config: ".config-section", Notes: ".notes-tab", Party: ".party-tab", Compare: ".compare-tab", Tree: ".tree-stage" };

// A page on the corpus build, imported as a user does
async function open(browser, options) {
  const page = await browser.newPage(options);
  page.on("pageerror", (e) => {
    throw e;
  });
  await page.goto(url);
  await page.locator(".sidebar").waitFor({ timeout: 120_000 });
  await load(page, xml, "new", "Tree");
  return page;
}

// Imports a build in one of the import tab's modes, which opens a tab
async function load(page, xml, mode, opens) {
  await page.getByRole("tab", { name: "Import/Export" }).click();
  await page.locator(".import-tab textarea").first().fill(xml);
  await page.getByText("XML is valid").waitFor();
  await page.getByLabel("Import mode").selectOption(mode);
  await page.getByRole("button", { name: "Import", exact: true }).click();
  await page.locator('.tabs [role="tab"][aria-selected="true"]', { hasText: opens }).waitFor({ timeout: 60_000 });
}

async function layout(page, width) {
  for (const t of tabs) {
    await page.getByRole("tab", { name: t }).click();
    await page.locator(ready[t] ?? ".import-tab").first().waitFor({ timeout: 60_000 });
    const out = await page.evaluate(() => {
      const wider = (sel) => [...document.querySelectorAll(sel)].filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => e.className);
      return [...wider("html, .content"), ...wider(".calc-section, .config-section")];
    });
    assert.deepEqual(out, [], `${t} at ${width}px: wider than its box`);
  }
}

// The keyboard alone: tabs, lists, breakdowns, dialogs, search
async function keyboard(page) {
  const active = () => page.evaluate(() => document.activeElement.textContent);
  const tab = (t) => page.locator('[role="tab"][aria-selected="true"]', { hasText: t }).waitFor();
  await page.keyboard.press("Alt+3");
  await tab("Items");
  await page.getByRole("tab", { name: "Items" }).focus();
  await page.keyboard.press("ArrowRight");
  await tab("Calcs");
  assert.equal(await active(), "Calcs");

  const cell = page.locator("td.has-breakdown").first();
  await cell.waitFor();
  await cell.focus();
  await page.keyboard.press("Enter");
  await page.locator(".breakdown").waitFor();
  await page.keyboard.press("Escape");
  await page.locator(".breakdown").waitFor({ state: "detached" });

  await page.keyboard.press("Alt+2");
  const rows = page.locator(".group-list .row");
  await rows.first().focus();
  await page.keyboard.press("ArrowDown");
  assert.equal(await active(), await rows.nth(1).innerText());
  await page.keyboard.press("Enter");
  await page.locator(".group-list li.selected", { hasText: await active() }).waitFor();

  // Crafting opens one of the engine's popups; Escape closes it
  await page.keyboard.press("Alt+3");
  const craft = page.getByRole("button", { name: "Craft item..." });
  await craft.focus();
  await page.keyboard.press("Enter");
  const popup = page.getByRole("dialog");
  await popup.waitFor();
  await page.keyboard.press("Escape");
  await popup.waitFor({ state: "detached" });
  assert.equal(await active(), "Craft item...");

  await page.keyboard.press("Control+i");
  await tab("Import/Export");
  await page.keyboard.press("Alt+5");
  await page.getByLabel("Search options").waitFor();
  await page.keyboard.press("Control+f");
  assert.equal(await page.evaluate(() => document.activeElement.getAttribute("aria-label")), "Search options");
}

// The tree: Enter in the search shows one match after another with its
// tooltip, and a node shown is allocated from the keyboard, or with the sheet a tap opens
async function tree(page, touch) {
  await page.getByRole("tab", { name: "Tree" }).click();
  const search = page.getByLabel("Search nodes");
  await search.fill('keystone "of"');
  const count = page.locator(".search-count");
  await page.waitForFunction(() => /^[1-9]\d* found$/.test(document.querySelector(".search-count").textContent.trim()));
  await search.press("Enter");
  assert.match(await count.innerText(), /^1 of \d+$/);
  const tip = page.locator(touch ? ".node-sheet" : ".floating");
  await tip.locator(".tooltip").waitFor();
  assert.ok(!(await tip.innerText()).includes("Tip:"));
  const box = await tip.boundingBox();
  const size = page.viewportSize();
  assert.ok(box.x >= 0 && box.y >= 0 && box.x + box.width <= size.width && box.y + box.height <= size.height, JSON.stringify(box));
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, `tree-${touch ? "phone" : "desk"}.png`) });
  const points = page.locator(".points");
  const before = await points.textContent();
  const canvas = page.locator(".tree-canvas");
  if (touch) {
    // Closed, a tap on the node shows it again and allocates nothing
    const b = await canvas.boundingBox();
    const [x, y] = [b.x + b.width / 2, b.y + b.height / 4];
    await tip.getByRole("button", { name: "Close" }).tap();
    await tip.waitFor({ state: "detached" });
    await page.touchscreen.tap(x, y);
    await tip.waitFor();
    assert.equal(await points.textContent(), before);
    await tip.getByRole("button", { name: "Allocate" }).tap();
  } else {
    await canvas.focus();
    await page.keyboard.press("Enter");
  }
  await page.waitForFunction((t) => document.querySelector(".points").textContent !== t, before, { timeout: 30_000 });
}

// What the app says when there is nothing to show, while the engine works
// and when it fails
async function states(page) {
  await page.getByRole("tab", { name: "Config" }).click();
  const search = page.getByLabel("Search options");
  await search.fill("no such option");
  await page.getByText("No option matches").waitFor();
  await search.fill("");

  // A pick stays picked while the engine calculates: every value the
  // drop-down shows from the change on is the new one
  const seen = await page.evaluate(async () => {
    const label = [...document.querySelectorAll(".config-section label")].find((l) => l.textContent.startsWith("Bandit quest"));
    const select = label.querySelector("select");
    const to = [...select.options].find((o) => o.value !== select.value).value;
    select.value = to;
    select.dispatchEvent(new Event("change", { bubbles: true }));
    const seen = new Set();
    for (const end = performance.now() + 1500; performance.now() < end; ) {
      seen.add(select.value === to);
      await new Promise(requestAnimationFrame);
    }
    return [...seen];
  });
  assert.deepEqual(seen, [true]);

  // Several edits in a row end on the last one
  const level = page.getByLabel("Level", { exact: true }).first();
  for (const l of ["70", "71", "72"]) {
    await level.fill(l);
    await level.press("Enter");
  }
  await page.waitForFunction(() => !document.querySelector(".busy-bar.shown"));
  await page.waitForTimeout(1000);
  assert.equal(await level.inputValue(), "72");

  // ... and none of them shows an older one again, however the answers to
  // the edits before fall between them; slower messages to the engine leave
  // room for that
  const older = await level.evaluate(async (input) => {
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (...args) {
      setTimeout(() => post.apply(this, args), 40);
    };
    const older = [];
    for (let i = 0; i < 40; i++) {
      const to = String(40 + i);
      input.value = to;
      input.dispatchEvent(new Event("input", { bubbles: true }));
      input.dispatchEvent(new Event("change", { bubbles: true }));
      for (const end = performance.now() + 5 + i * 8; performance.now() < end; ) {
        await new Promise(requestAnimationFrame);
        if (input.value !== to) older.push(`${input.value} after ${to}`);
      }
    }
    Worker.prototype.postMessage = post;
    return [...new Set(older)];
  });
  assert.deepEqual(older, []);
}

// Tooltips under the mouse and the keyboard, whole on screen
async function tooltips(page) {
  const tip = page.locator(".floating");
  const inside = async (what) => {
    await tip.waitFor();
    await page.waitForFunction(() => document.querySelector(".floating")?.style.visibility === "visible");
    const b = await tip.boundingBox();
    const v = page.viewportSize();
    assert.ok(b.x >= 0 && b.y >= 0 && b.x + b.width <= v.width && b.y + b.height <= v.height, `${what}: tooltip off screen ${JSON.stringify(b)}`);
  };
  const gone = () => tip.waitFor({ state: "detached" });
  await page.getByRole("tab", { name: "Items" }).click();
  const row = page.locator('.item-list .row[aria-pressed="false"]').last();
  await row.hover();
  await inside("item");
  const name = (await row.textContent()).split(",")[0];
  assert.ok((await tip.textContent()).includes(name), "the item's own tooltip");
  await page.keyboard.press("Escape");
  await gone();
  await page.locator(".slots tr", { has: page.locator('option:checked:not([value="0"])') }).last().hover();
  await inside("slot");
  await page.getByRole("button", { name: "Uniques..." }).click();
  await page.locator(".item-db input:focus").waitFor();
  await gone();
  await page.keyboard.press("Tab");
  await inside("unique, by keyboard");
  await page.getByRole("tab", { name: "Config" }).click();
  await gone();
  await page.locator(".config-section .control:has([aria-description])").last().hover();
  await inside("option");
  await page.mouse.move(0, 0);
  await gone();
}

// The trade dialog: a link to the official trade site that opens in a tab of
// its own, with the league typed and remembered. The page itself asks
// nothing but this server, and the link is not opened
async function trade(page, name) {
  const asked = [];
  page.on("request", (r) => r.url().startsWith(url) || r.url().startsWith("blob:") || asked.push(r.url()));
  await page.getByRole("tab", { name: "Items" }).click();
  await page.getByRole("button", { name: "Trade for these items" }).click();
  const dialog = page.getByRole("dialog");
  assert.equal(await dialog.getByLabel("League:").inputValue(), "Standard");
  await dialog.getByLabel("Slot:").selectOption("Helmet");
  await dialog.getByLabel("League:").fill("Some League");
  await dialog.getByLabel("Max price").fill("5");
  await dialog.getByRole("button", { name: "Make the link" }).click();
  const link = dialog.getByRole("link");
  await link.waitFor({ timeout: 120_000 });
  const href = await link.getAttribute("href");
  const id = href.match(/^https:\/\/www\.pathofexile\.com\/trade\/search\/Some%20League\/([\w=-]+)$/)[1];
  const query = JSON.parse(gunzipSync(Buffer.from(id, "base64url")));
  assert.equal(query.filters.type_filters.filters.category.option, "armour.helmet");
  assert.deepEqual(query.filters.trade_filters.filters.price, { max: 5 });
  assert.ok(query.stats[0].filters.length > 0);
  assert.equal(await link.getAttribute("target"), "_blank");
  assert.equal(await link.getAttribute("rel"), "noopener noreferrer");
  await link.scrollIntoViewIfNeeded();
  const wide = await dialog.evaluate((d) => d.scrollWidth > d.clientWidth + 1);
  assert.ok(!wide, "the trade dialog is wider than its box");
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, `trade-link-${name}.png`) });
  // Another option makes it an old link
  await dialog.getByLabel("Max level:").fill("60");
  await link.waitFor({ state: "detached" });
  await dialog.getByLabel("Slot:").scrollIntoViewIfNeeded();
  if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, `trade-${name}.png`) });
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "detached" });
  await page.getByRole("button", { name: "Trade for these items" }).click();
  assert.equal(await dialog.getByLabel("League:").inputValue(), "Some League");
  await page.keyboard.press("Escape");
  assert.deepEqual(asked, []);
}

// A second build beside this one: every view fits, the differences show, and
// the build itself stays as it was until something is copied to it
async function compare(page, width) {
  const points = await page.locator(".points").textContent();
  await page.keyboard.press("Alt+8");
  await page.getByText("No build to compare with yet").waitFor();
  await load(page, other, "compare", "Compare");
  const views = { Summary: ".compare-stats tbody tr", Tree: ".compare-legend", Skills: ".pair li", Items: ".pair .buttons", Calcs: ".calc-section", Config: ".option.differs" };
  for (const [name, sel] of Object.entries(views)) {
    await page.locator(".subtabs").getByRole("tab", { name }).click();
    await page.locator(sel).first().waitFor({ timeout: 30_000 });
    const out = await page.evaluate(() =>
      [...document.querySelectorAll("html, .content, .compare-view, .calc-section")].filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => e.className),
    );
    assert.deepEqual(out, [], `Compare ${name} at ${width}px: wider than its box`);
  }
  // The keyboard: from view to view, and a calculation's breakdown
  await page.locator(".subtabs").getByRole("tab", { name: "Config" }).focus();
  await page.keyboard.press("ArrowLeft");
  await page.locator(".compare-calcs .has-breakdown").first().focus();
  await page.keyboard.press("Enter");
  await page.locator(".breakdown").waitFor();
  await page.keyboard.press("Escape");
  await page.locator(".breakdown").waitFor({ state: "detached" });
  // The report is calculated once a metric is picked
  await page.locator(".subtabs").getByRole("tab", { name: "Summary" }).click();
  await page.getByText("Select a metric above").waitFor();
  await page.getByLabel("Metric").selectOption({ label: "Life" });
  await page.locator(".power-report tbody tr").first().waitFor({ timeout: 60_000 });
  assert.equal(await page.locator(".points").textContent(), points);
  // Side by side, then the other's tree taken over
  await page.locator(".subtabs").getByRole("tab", { name: "Tree" }).click();
  await page.getByLabel("Overlay comparison").click();
  await page.getByLabel("Search nodes of Imported comparison").waitFor();
  assert.equal(await page.locator(".tree-canvas").count(), 2);
  await page.getByRole("button", { name: "Copy and use" }).click();
  await page.waitForFunction((t) => document.querySelector(".points").textContent !== t, points, { timeout: 30_000 });
  // The Tree tab compares this build's own trees too
  await page.getByRole("tab", { name: "Tree" }).first().click();
  await page.getByLabel("Compare with tree").selectOption("1");
  await page.locator(".compare-legend").waitFor();
  await page.getByRole("tab", { name: "Compare" }).click();
  await page.getByRole("button", { name: "Remove" }).click();
  await page.getByText("No build to compare with yet").waitFor();
}

// Another loadout of the build beside the open one: every view fits, its
// differences follow the build's edits, and its item is worn here
async function compareLoadouts(page, width) {
  await page.getByRole("tab", { name: "Compare" }).click();
  await page.getByLabel("Compare with loadout").selectOption("Bossing copy");
  await page.locator(".compare-stats .theirs", { hasText: "Bossing copy" }).waitFor({ timeout: 30_000 });
  await page.locator(".compare-stats .mine", { hasText: /^Bossing$/ }).waitFor();
  const views = { Tree: ".tree-stage", Skills: ".pair", Items: ".pair", Calcs: ".pair", Config: ".compare-pairs", Summary: ".compare-stats" };
  for (const [name, sel] of Object.entries(views)) {
    await page.locator(".subtabs").getByRole("tab", { name }).click();
    await page.locator(sel).first().waitFor({ timeout: 30_000 });
    assert.equal(await page.getByRole("button", { name: /^Copy/ }).count(), 0, `${name}: copies of the build's own`);
    const out = await page.evaluate(() => [...document.querySelectorAll("html, .content, .compare-view")].filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => e.className));
    assert.deepEqual(out, [], `Compare ${name} with a loadout at ${width}px: wider than its box`);
  }
  // The gems differ since the spectre was added here
  const drop = page.locator(".compare-build select").first();
  assert.equal(await drop.evaluate((e) => e.selectedOptions[0].textContent), "Loadout: Bossing copy");
  await page.locator(".subtabs").getByRole("tab", { name: "Skills" }).click();
  const here = page.locator(".pair:not(.heads) > :first-child", { hasText: "Raise Spectre" });
  await here.first().waitFor();
  // Its gems brought over are the open loadout's, and one undo takes them back
  await page.getByRole("button", { name: "Bring over..." }).click();
  const dialog = page.getByRole("dialog", { name: "Bring over" });
  await dialog.getByText("Replaces 'Bossing'.").first().waitFor();
  await whole(page, "Bring over");
  await dialog.getByRole("button", { name: "Bring over the gems" }).click();
  await page.getByText("Gems brought over.").waitFor();
  await here.first().waitFor({ state: "detached" });
  await page.getByRole("button", { name: "Undo", exact: true }).click();
  await here.first().waitFor();
  await page.getByText("Gems brought over.").waitFor({ state: "detached" });
  await page.getByRole("button", { name: "Remove" }).click();
  await page.getByText("No build to compare with yet").waitFor();
}

// Opens the sidebar's controls where a phone hides them
async function sidebar(page, touch) {
  if (touch && !(await page.locator(".sidebar.open").count())) await page.locator(".stats-toggle").click();
}

// A character's JSON: broken it says why, whole it is imported into the
// build, and one undo takes it back
async function character(page, width) {
  await page.getByRole("tab", { name: "Import/Export" }).click();
  const form = page.locator(".character-import");
  const go = form.getByRole("button", { name: "Import character" });
  assert.ok(await go.isDisabled());
  await form.locator("textarea").fill('{"class": ');
  await form.getByText("This is not JSON.").waitFor();
  assert.ok(await go.isDisabled());
  const ring = { id: "a", inventoryId: "Ring", frameType: 2, name: "Made Up Loop", typeLine: "Ruby Ring", ilvl: 5, explicitMods: ["+20 to maximum Life"] };
  const c = { name: "MadeUp_Exile", class: "Witch", level: 12, equipment: [ring], passives: { hashes: [] } };
  const points = await page.locator(".points").textContent();
  await form.locator("textarea").fill(JSON.stringify({ ...c, equipment: 7 }));
  await go.click();
  await form.getByText("no items").waitFor({ timeout: 60_000 });
  assert.equal(await page.locator(".points").textContent(), points);
  await form.locator("textarea").fill(JSON.stringify(c));
  if (process.env.SHOTS) {
    await form.scrollIntoViewIfNeeded();
    await page.screenshot({ path: join(process.env.SHOTS, `character-${width}.png`) });
  }
  await go.click();
  await form.getByText("Imported MadeUp_Exile, level 12, Witch.").waitFor({ timeout: 60_000 });
  await page.waitForFunction((t) => document.querySelector(".points").textContent !== t, points, { timeout: 30_000 });
  await page.getByRole("tab", { name: "Items" }).click();
  await page.locator(".item-list .row", { hasText: "Made Up Loop" }).waitFor();
  await page.getByRole("tab", { name: "Tree" }).click();
  await page.getByRole("button", { name: "Undo", exact: true }).click();
  await page.waitForFunction((t) => document.querySelector(".points").textContent === t, points, { timeout: 30_000 });
}

// Whether the popup shows whole
async function whole(page, what) {
  const box = await page.locator("dialog .modal-body").boundingBox();
  const cut = await page.locator("dialog .modal-body").evaluate((e) => e.scrollWidth > e.clientWidth + 1);
  const v = page.viewportSize();
  assert.ok(!cut && box.x >= 0 && box.x + box.width <= v.width, `${what}: wider than the screen`);
}

// The loadout chosen in the sidebar, once the engine answered
const loadout = (page, name) =>
  page.waitForFunction((l) => document.querySelector(".loadout-picker select")?.selectedOptions[0]?.textContent.trim() === l && !document.querySelector(".busy-bar.shown"), name);

// The sidebar's loadouts: Manage makes a new one by name and moves it up,
// and the drop-down switches between them
async function loadouts(page, touch) {
  await sidebar(page, touch);
  const drop = page.locator(".loadout-picker select");
  const points = () => page.locator(".points").textContent();
  const [own, used] = [await drop.evaluate((e) => e.selectedOptions[0].textContent.trim()), await points()];
  const open = page.getByRole("button", { name: "Manage..." }).and(page.locator(".loadout-picker button"));
  await (touch ? open.tap() : open.press("Enter"));
  const manage = page.getByRole("dialog", { name: "Manage Loadouts" });
  const rows = manage.getByRole("option");
  await rows.first().waitFor();
  await whole(page, "Manage Loadouts");
  const before = await rows.count();
  const press = (b) => (touch ? b.tap() : b.press("Enter"));
  await press(manage.getByRole("button", { name: "New", exact: true }));
  const name = page.getByRole("dialog", { name: "New Loadout" });
  // Save follows what is typed; a name taken can't be saved
  const save = name.getByRole("button", { name: "Save" });
  assert.ok(await save.isDisabled());
  await page.waitForFunction(() => document.activeElement?.tagName === "INPUT");
  await page.keyboard.press("Control+A");
  await page.keyboard.type("Bossing");
  await page.waitForFunction(() => [...document.querySelectorAll("dialog button")].some((b) => b.textContent === "Save" && !b.disabled));
  if (touch) await save.tap();
  else await page.keyboard.press("Enter");
  const made = rows.filter({ hasText: "Bossing" });
  await made.waitFor();
  assert.equal(await rows.count(), before + 1);
  if (touch) await made.tap();
  else {
    await rows.first().focus();
    await page.keyboard.press("End");
    await page.keyboard.press("Enter");
  }
  await manage.locator('[aria-selected="true"]', { hasText: "Bossing" }).waitFor();
  await press(manage.getByRole("button", { name: "Move up" }));
  await manage.locator(`li:nth-child(${before})[aria-selected="true"]`, { hasText: "Bossing" }).waitFor();
  await page.keyboard.press("Escape");
  await manage.waitFor({ state: "detached" });
  // The drop-down has it, and switches to it, back and again: each its own
  // tree
  for (const name of ["Bossing", own, "Bossing"]) {
    await drop.selectOption({ label: name });
    await loadout(page, name);
    await page.waitForFunction(([t, same]) => (document.querySelector(".points").textContent === t) === same, [used, name === own]);
  }
  // A copy of it, which says what it copies
  await drop.selectOption({ label: "Duplicate..." });
  const copy = page.getByRole("dialog", { name: "Duplicate Loadout" });
  await copy.getByText("Copies the tree, gear, gems, config of 'Bossing'.").waitFor();
  await whole(page, "Duplicate Loadout");
  await press(copy.getByRole("button", { name: "Save" }));
  await copy.waitFor({ state: "detached" });
  await loadout(page, "Bossing copy");
  await drop.selectOption({ label: "Bossing" });
  await loadout(page, "Bossing");
}

// Manage Spectres at the minion's choice: one searched, added and chosen
async function spectres(page, touch) {
  await page.getByRole("tab", { name: "Skills" }).click();
  await page.locator(".skills-tab textarea").first().fill("Raise Spectre 20/0 Default 1\n");
  await page.getByRole("button", { name: "Paste", exact: true }).click();
  await page.locator(".group-list li", { hasText: "Raise Spectre" }).locator('input[type="radio"]').check();
  await sidebar(page, touch);
  const open = page.locator(".sidebar").getByRole("button", { name: "Manage Spectres..." });
  await open.waitFor();
  if (touch) await open.tap();
  else await open.press("Enter");
  const library = page.getByRole("dialog", { name: "Spectre Library" });
  const found = library.getByRole("listbox", { name: "Available Spectres:" }).getByRole("option");
  await found.first().waitFor();
  await whole(page, "Spectre Library");
  const all = await found.count();
  const spectre = (await found.nth(2).textContent()).trim();
  await library.getByLabel("Search").pressSequentially(spectre);
  await page.waitForFunction((n) => document.querySelectorAll('dialog [aria-label="Available Spectres:"] li').length < n, all);
  if (touch) await found.first().tap();
  else {
    await found.first().focus();
    await page.keyboard.press("Enter");
  }
  await library.locator(".minion-stats").waitFor();
  const add = library.getByRole("button", { name: "Add", exact: true });
  if (touch) await add.tap();
  else await add.press("Enter");
  await library.getByRole("listbox", { name: "Spectres in Build:" }).getByRole("option", { name: spectre }).waitFor();
  await whole(page, "Spectre Library with a spectre");
  await library.getByRole("button", { name: "Save" }).click();
  await library.waitFor({ state: "detached" });
  await page.waitForFunction((n) => [...document.querySelectorAll(".sidebar label")].some((e) => e.textContent.startsWith("Minion") && [...e.querySelectorAll("option")].some((o) => o.textContent.includes(n))), spectre);
}

async function noEngine(browser) {
  const page = await browser.newPage();
  await page.route("**/engine.wasm", (r) => r.abort());
  await page.goto(url);
  await page.getByText("The engine did not start.").waitFor({ timeout: 60_000 });
  await page.getByRole("button", { name: "Try again" }).waitFor();
}

const browser = await chromium.launch();
try {
  await Promise.all([
    noEngine(browser),
    (async () => {
      const page = await open(browser, { viewport: { width: 1440, height: 900 } });
      await layout(page, 1440);
      await keyboard(page);
      await tree(page, false);
      await tooltips(page);
      await trade(page, "desk");
      await states(page);
      await loadouts(page, false);
      await spectres(page, false);
      await compareLoadouts(page, 1440);
      await compare(page, 1440);
      await character(page, 1440);
    })(),
    (async () => {
      const page = await open(browser, { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
      await layout(page, 390);
      // The sidebar is one line until it is opened
      const level = page.getByLabel("Level", { exact: true }).first();
      assert.equal(await level.isVisible(), false);
      await page.getByRole("button", { name: /Life/ }).click();
      await level.waitFor();
      await page.getByRole("button", { name: /Life/ }).click();
      await trade(page, "phone");
      await tree(page, true);
      await loadouts(page, true);
      await spectres(page, true);
      await compareLoadouts(page, 390);
      await compare(page, 390);
      await character(page, 390);
    })(),
  ]);
  console.log("ok: every tab fits at desktop and phone width, the keyboard works them, failures show, and loadouts and spectres are managed");
} finally {
  await browser.close();
  server.close();
}
