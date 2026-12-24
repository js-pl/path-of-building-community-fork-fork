// The tree's search: upstream's words and quoted phrases
import { test } from "node:test";
import assert from "node:assert/strict";
import { searchNodes, searchWords } from "../src/engine/treeSearch.ts";

const node = (id, kind, name, ...stats) => ({ id, kind, name, stats, x: 0, y: 0 });
const nodes = [
  node(1, "Normal", "Life", "4% increased maximum Life"),
  node(2, "Notable", "Heart and Soul", "8% increased maximum Life", "+20 to maximum Mana"),
  node(3, "Keystone", "Blood Magic", "Skills Cost Life instead of Mana"),
  node(4, "ClassStart", "Life"),
  node(5, "Mastery", "Life Mastery"),
  { ...node(6, "Mastery", "Life Mastery"), mastery: true },
];
const ids = (s) => searchNodes(nodes, s)?.map((n) => n.id) ?? null;

test("words and phrases", () => {
  assert.deepEqual(searchWords('Life "Max Mana" x'), ["max mana", "life", "x"]);
  assert.deepEqual(searchWords('"open'), ["open"]);
  assert.deepEqual(searchWords('  "" '), []);
});

test("every word matches the name, a stat or the kind", () => {
  assert.equal(ids(" "), null);
  assert.deepEqual(ids("life mana"), [3, 2]);
  assert.deepEqual(ids('"maximum life"'), [2, 1]);
  assert.deepEqual(ids("keystone life"), [3]);
  assert.deepEqual(ids("nothing"), []);
});

test("keystones first, no class starts or decoration", () => {
  assert.deepEqual(ids("life"), [3, 2, 6, 1]);
});
