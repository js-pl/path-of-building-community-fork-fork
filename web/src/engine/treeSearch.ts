// The tree's search, as upstream's (PassiveTreeView: prepSearch and
// DoesNodeMatchSearchParams): every word must be in the node's name, one of
// its stats or its kind, and "a phrase in quotes" counts as one word.
// Upstream takes Lua patterns too; here words are plain text.

import type { TreeNode } from "./types";

export function searchWords(search: string): string[] {
  const words: string[] = [];
  const rest = search.toLowerCase().replace(/"([^"]*)"/g, (_, phrase: string) => {
    if (phrase.trim()) words.push(phrase);
    return " ";
  });
  // A quote still open is being typed
  words.push(...rest.replace(/"/g, " ").split(/\s+/).filter(Boolean));
  return words;
}

const order = ["Keystone", "Notable", "Mastery", "Socket", "ClusterSocket"];
const rank = (n: TreeNode) => (order.indexOf(n.kind) + order.length + 1) % (order.length + 1);

// The nodes that match, keystones and notables first; null without a search
export function searchNodes(nodes: TreeNode[], search: string): TreeNode[] | null {
  const words = searchWords(search);
  if (!words.length) return null;
  const found = nodes.filter((n) => {
    // An old tree's masteries are decoration: they have no effects
    if (n.kind === "ClassStart" || (n.kind === "Mastery" && !n.mastery)) return false;
    const texts = [n.name ?? "", ...n.stats, n.kind].map((t) => t.toLowerCase());
    return words.every((w) => texts.some((t) => t.includes(w)));
  });
  return found.sort((a, b) => rank(a) - rank(b) || (a.name ?? "").localeCompare(b.name ?? "") || a.id - b.id);
}
