// End to end on the browser-only app: Playwright drives the built bundle,
// its engine in the wasm workers, on a corpus build. Checks what a person
// would notice at once: every tab opens at desktop and phone width with
// nothing running out of the page or its box.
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
const tabs = ["Import/Export", "Tree", "Skills", "Items", "Calcs", "Config", "Notes", "Party"];
const ready = { Skills: ".group-editor", Items: ".slots", Calcs: ".calc-section", Config: ".config-section", Notes: ".notes-tab", Party: ".party-tab", Tree: ".tree-stage" };

// A page on the corpus build, imported as a user does
async function open(browser, options) {
  const page = await browser.newPage(options);
  page.on("pageerror", (e) => {
    throw e;
  });
  await page.goto(url);
  await page.locator(".sidebar").waitFor({ timeout: 120_000 });
  await page.getByRole("tab", { name: "Import/Export" }).click();
  await page.locator(".import-tab textarea").first().fill(xml);
  await page.getByText("XML is valid").waitFor();
  await page.getByLabel("Import mode").selectOption("new");
  await page.getByRole("button", { name: "Import", exact: true }).click();
  await page.locator('[role="tab"][aria-selected="true"]', { hasText: "Tree" }).waitFor({ timeout: 60_000 });
  return page;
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

const browser = await chromium.launch();
try {
  await Promise.all([
    (async () => {
      const page = await open(browser, { viewport: { width: 1440, height: 900 } });
      await layout(page, 1440);
    })(),
    (async () => {
      const page = await open(browser, { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
      await layout(page, 390);
      // The sidebar is one line until it is opened
      const level = page.getByLabel("Level", { exact: true }).first();
      assert.equal(await level.isVisible(), false);
      await page.getByRole("button", { name: /Life/ }).click();
      await level.waitFor();
    })(),
  ]);
  console.log("ok: every tab fits at desktop and phone width");
} finally {
  await browser.close();
  server.close();
}
