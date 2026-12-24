// What the import tab takes: build codes, XML and this app's links
import { test } from "node:test";
import assert from "node:assert/strict";
import { deflateSync } from "node:zlib";
import { characterDefaults, importCharacter, readCharacter } from "../src/engine/characterImport.ts";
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

test("a character's JSON, or why it is none", () => {
  const c = { name: "MadeUp_Exile", class: "Witch", level: 71 };
  const good = { valid: true, detail: "MadeUp_Exile, level 71, Witch" };
  assert.equal(readCharacter(" "), null);
  assert.deepEqual(readCharacter(JSON.stringify(c)), good);
  assert.deepEqual(readCharacter(JSON.stringify({ character: c })), good);
  assert.match(readCharacter("{").detail, /not JSON/);
  for (const t of ["null", "[]", "3", '{"error":{"message":"Forbidden"}}']) assert.match(readCharacter(t).detail, /no class/, t);
  assert.match(readCharacter(`"${"x".repeat(5 << 20)}"`).detail, /at most 4 MB/);
});

test("a character's import is one command with the options", async () => {
  const calls = [];
  const engine = { call: async (...a) => (calls.push(a), { skipped: ["Hat"] }) };
  assert.deepEqual(await importCharacter(engine, "{}", characterDefaults, "new"), ["Hat"]);
  assert.deepEqual(calls, [["importCharacter", { character: "{}", ...characterDefaults, new: true }]]);
});
