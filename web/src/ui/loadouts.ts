import type { State } from "../engine/types";
import { stripColors } from "./ColorText";

export const LOADOUTS = "build.buildLoadouts";

export type Loadout = { name: string; label: string; open: boolean };

// The build's loadouts, from upstream's drop-down: its heading comes first,
// and a line, Manage, Sync and Help last
export function loadoutsOf(state: State): Loadout[] {
  const c = state.controls[LOADOUTS];
  const list = c?.list ?? [];
  return list.map((name, i) => ({ name, label: stripColors(name).trim(), open: c.sel === i + 1 })).slice(1, -4);
}
