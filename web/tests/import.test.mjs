// What the import tab takes: build codes, XML and this app's links
import { test } from "node:test";
import assert from "node:assert/strict";
import { deflateSync } from "node:zlib";
import { readImport } from "../src/engine/importCode.ts";

const xml = "<PathOfBuilding>\n<Build level='90'/>\n</PathOfBuilding>";
const code = deflateSync(xml).toString("base64").replace(/\+/g, "-").replace(/\//g, "_");

test("a build code, as upstream writes it", async () => {
  assert.deepEqual(await readImport(` ${code}\n`), { valid: true, detail: "Code is valid", args: { code } });
});

test("XML", async () => {
  assert.deepEqual(await readImport(xml), { valid: true, detail: "XML is valid", args: { xml } });
});

test("a link of this app", async () => {
  const r = await readImport(`https://example.org/pob/#build=${encodeURIComponent(code)}`);
  assert.deepEqual(r?.valid && r.args, { code });
});

test("a link to a build on another site", async () => {
  const link = { label: "pobb.in", raw: "https://pobb.in/pob/abc" };
  assert.deepEqual(await readImport("https://pobb.in/abc"), { valid: true, detail: "URL is valid (pobb.in)", args: { link } });
});

test("anything else is invalid; nothing is neither", async () => {
  assert.equal(await readImport("  \n"), null);
  const other = deflateSync("hello").toString("base64");
  for (const t of ["hello", "not a code!", "<html></html>", code.slice(0, 20), other, "x#build=%zz"]) {
    assert.deepEqual(await readImport(t), { valid: false, detail: "Invalid input" }, t);
  }
});
