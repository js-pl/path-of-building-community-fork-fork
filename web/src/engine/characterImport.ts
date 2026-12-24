// A character as JSON in the form of GGG's documented API (its
// `Character`), and the engine's import of it. Nothing here downloads one.

import type { Engine } from "./client.ts";

// What to import and what of the build it replaces: upstream's check boxes
export type CharacterOptions = {
  tree: boolean;
  items: boolean;
  deleteJewels: boolean;
  clearItems: boolean;
  clearSkills: boolean;
  ignoreWeaponSwap: boolean;
};

export const characterDefaults: CharacterOptions = {
  tree: true,
  items: true,
  deleteJewels: true,
  clearItems: true,
  clearSkills: true,
  ignoreWeaponSwap: false,
};

// The most the engine takes (`MAX_JSON`)
const MAX_BYTES = 4 << 20;
export const tooLarge = (bytes: number): string | null => (bytes > MAX_BYTES ? `A character's JSON is at most ${MAX_BYTES >> 20} MB.` : null);

export type CharacterRead = { valid: boolean; detail: string };

// A first look at a text, for the user: the engine reads it
export function readCharacter(text: string): CharacterRead | null {
  if (!text.trim()) return null;
  const large = tooLarge(new TextEncoder().encode(text).length);
  if (large) return { valid: false, detail: large };
  let json;
  try {
    json = JSON.parse(text);
  } catch {
    return { valid: false, detail: "This is not JSON." };
  }
  const c = json?.character ?? json;
  if (typeof c?.class !== "string") return { valid: false, detail: "This JSON is not a character's: it has no class." };
  const name = typeof c.name === "string" && c.name ? c.name.slice(0, 40) : "Character";
  const level = typeof c.level === "number" ? `, level ${c.level}` : "";
  return { valid: true, detail: `${name}${level}, ${c.class.slice(0, 40)}` };
}

// Imports a character into the open build, one step `undo` takes back, or
// into a new one; the names of what was left out, as PoB does not know it
export async function importCharacter(engine: Engine, character: string, options: CharacterOptions, target: "this" | "new"): Promise<string[]> {
  const r = await engine.call<{ skipped?: string[] }>("importCharacter", { character, ...options, new: target === "new" });
  return r.skipped ?? [];
}
