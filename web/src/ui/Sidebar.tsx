import type { TabProps } from "../app";
import { useState } from "preact/hooks";
import type { Control, StatRow } from "../engine/types";
import { ColorText, stripColors } from "./ColorText";
import { ControlView, type SetControl } from "./Control";
import { Answer, Select } from "./Field";

const order: [string, string?][] = [
  ["build.characterLevel", "Level"],
  ["build.classDrop", "Class"],
  ["build.ascendDrop", "Ascendancy"],
  ["build.secondaryAscendDrop", "Bloodline"],
  ["build.buildLoadouts"],
  ["build.mainSocketGroup", "Main skill"],
  ["build.mainSkill"],
  ["build.mainSkillPart", "Skill part"],
  ["build.mainSkillStageCount", "Stages"],
  ["build.mainSkillMineCount", "Active mines"],
  ["build.mainSkillMinion", "Minion"],
  ["build.mainSkillMinionLibrary"],
  ["build.mainSkillMinionSkill", "Minion skill"],
];

// The stats of the one-line summary on small screens: the first of each
// group the build has
const summary = [["Full DPS", "Combined DPS", "Total DPS", "Total DPS inc. Bleed", "Hit DPS", "Average Damage"], ["Effective Hit Pool"], ["Total Life"], ["Total Energy Shield", "Energy Shield"]];

function summaryOf(stats: StatRow[]): [string, string][] {
  const byLabel = new Map(stats.map((r) => [stripColors(r[0] ?? "").replace(/:$/, ""), r[1]]));
  return summary.flatMap((names) => {
    const label = names.find((n) => byLabel.get(n));
    return label ? [[label.replace("Effective Hit Pool", "EHP").replace("Total ", ""), byLabel.get(label)!] as [string, string]] : [];
  });
}

const LOADOUTS = "build.buildLoadouts";
const DUPLICATE = "build.duplicateLoadout";

// Upstream's loadouts drop-down lists its heading first, and a line, Manage,
// Sync and Help last. Its heading is chosen while the open sets are of no
// loadout. Duplicate, of the open loadout, is ours
function LoadoutPicker({ c, duplicate, set }: { c?: Control; duplicate?: Control; set: SetControl }) {
  if (!c?.shown) return null;
  const names = (c.list ?? []).map((l) => stripColors(l).trim());
  const line = names.length - 4;
  const option = (label: string, i: number) => (
    <option key={i} value={String(i + 1)}>
      {label}
    </option>
  );
  const entries = names.map((l, i) => option(l, i));
  return (
    <div class="loadout-picker">
      <label class="control">
        <span class="control-label">Loadout</span>
        <Select value={String(c.sel ?? 1)} onPick={(v) => (v === DUPLICATE ? set(DUPLICATE, { click: true }) : set(LOADOUTS, { sel: Number(v) }))}>
          <option value="1" disabled>
            None
          </option>
          {entries.slice(1, line)}
          <optgroup label="More">
            <option value={DUPLICATE} disabled={!duplicate?.enabled}>
              Duplicate...
            </option>
            {entries.slice(line + 1)}
          </optgroup>
        </Select>
      </label>
      <button title="Make, copy, rename, delete and order loadouts" onClick={() => set(LOADOUTS, { sel: line + 2 })}>
        Manage...
      </button>
    </div>
  );
}

export function Sidebar({ state, setControl }: TabProps) {
  // Small screens show one line until it is opened
  const [open, setOpen] = useState(false);
  return (
    <aside class={"sidebar" + (open ? " open" : "")}>
      <button class="stats-toggle" aria-expanded={open} title={open ? "Hide the stats" : "Show the stats"} onClick={() => setOpen(!open)}>
        <span class="stats-line">
          {summaryOf(state.stats).map(([label, value]) => (
            <span key={label}>
              <span class="muted">{label}</span> <ColorText text={value} />
            </span>
          ))}
        </span>
        <span class="chevron" />
      </button>
      <div class="sidebar-body">
        <div class="points">
          <ColorText text={state.pointsText ?? `${state.points.used} points`} />
        </div>
        <div class="sidebar-controls">
          <Answer.Provider value={state}>
            {order.map(([path, label]) =>
              path === LOADOUTS ? (
                <LoadoutPicker key={path} c={state.controls[path]} duplicate={state.controls[DUPLICATE]} set={setControl} />
              ) : (
                <ControlView key={path} path={path} c={state.controls[path]} set={setControl} label={label} />
              ),
            )}
          </Answer.Provider>
        </div>
        <table class="stats">
          <tbody>
            {state.stats.map((row, i) =>
              row.gap ? (
                <tr key={i} class="gap">
                  <td colSpan={2} />
                </tr>
              ) : row.center || row[1] === undefined ? (
                <tr key={i}>
                  <td colSpan={2} class="center">
                    <ColorText text={row[0]} />
                  </td>
                </tr>
              ) : (
                <tr key={i}>
                  <td class="stat-label">
                    <ColorText text={row[0]} />
                  </td>
                  <td class="stat-value">
                    <ColorText text={row[1]} />
                  </td>
                </tr>
              ),
            )}
          </tbody>
        </table>
        {state.warnings.length ? (
          <ul class="warnings">
            {state.warnings.map((w, i) => (
              <li key={i}>
                <ColorText text={w} />
              </li>
            ))}
          </ul>
        ) : null}
      </div>
    </aside>
  );
}
