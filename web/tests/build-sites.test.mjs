// Links to builds on other sites, and downloading their codes
import { test } from "node:test";
import assert from "node:assert/strict";
import { buildLink, CannotDownload, downloadBuild } from "../src/engine/buildSites.ts";

test("each site's links and where their codes are", () => {
  for (const [text, label, raw] of [
    ["https://maxroll.gg/poe/pob/abc", "Maxroll", "https://maxroll.gg/poe/api/pob/abc"],
    ["https://pob.codes/b/abc?x=1", "pob.codes", "https://api.pob.codes/abc/raw"],
    [" https://pobb.in/abc-1_2\n", "pobb.in", "https://pobb.in/pob/abc-1_2"],
    ["https://pobb.in/u/me/abc", "pobb.in", "https://pobb.in/pob/u/me/abc"],
    ["https://poe.ninja/pob/abc", "PoeNinja", "https://poe.ninja/poe1/pob/raw/abc"],
    ["https://poe.ninja/poe1/pob/abc", "PoeNinja", "https://poe.ninja/poe1/pob/raw/abc"],
    ["https://pastebin.com/abc", "Pastebin.com", "https://pastebin.com/raw/abc"],
    ["https://pastebinp.com/abc", "PastebinP.com", "https://pastebinp.com/raw/abc"],
    ["https://rentry.co/abc", "Rentry.co", "https://rentry.co/paste/abc/raw"],
    ["https://poedb.tw/pob/abc", "poedb.tw", "https://poedb.tw/pob/abc/raw"],
    ["https://www.youtube.com/redirect?event=x&q=https%3A%2F%2Fpobb.in%2Fabc", "pobb.in", "https://pobb.in/pob/abc"],
    ["https://www.google.com/url?q=https%3A%2F%2Fpobb.in%2Fabc&sa=D", "pobb.in", "https://pobb.in/pob/abc"],
  ])
    assert.deepEqual(buildLink(text), { label, raw }, text);
});

test("other text is no link", () => {
  for (const t of ["", "eNrtfQ", "http://pobb.in/abc", "https://pobb.in/", "https://example.org/pobb.in/abc", "https://pobb.in/a b", "https://poedb.tw/us/x"]) assert.equal(buildLink(t), null, t);
});

test("downloading", async () => {
  const link = buildLink("https://rentry.co/abc");
  assert.equal(await downloadBuild(link, false, async (url) => new Response(`code of ${url}\n`)), "code of https://rentry.co/paste/abc/raw");
  await assert.rejects(downloadBuild(link, false, async () => new Response("", { status: 404 })), /no build at this link \(404\)/);
  // How fetch fails when the site does not allow it
  await assert.rejects(downloadBuild(link, false, async () => Promise.reject(new TypeError("Failed to fetch"))), CannotDownload);
});

test("downloading through the host", async () => {
  const link = buildLink("https://pobb.in/abc");
  assert.equal(await downloadBuild(link, true, async (url) => new Response(`code of ${url}\n`)), "code of /download?https://pobb.in/pob/abc");
  await assert.rejects(downloadBuild(link, true, async () => new Response("", { status: 404 })), /no build at this link \(404\)/);
  // The site refused the host too, or can't be reached
  await assert.rejects(downloadBuild(link, true, async () => new Response("", { status: 502 })), CannotDownload);
});
