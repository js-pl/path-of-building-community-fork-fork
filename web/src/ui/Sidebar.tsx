import type { TabProps } from "../app";
import { useState } from "preact/hooks";
import type { StatRow } from "../engine/types";
import { ColorText, stripColors } from "./ColorText";
import { ControlView } from "./Control";
import { Answer } from "./Field";

const order: [string, string?][] = [
  ["build.characterLevel", "Level"],
  ["build.classDrop", "Class"],
  ["build.ascendDrop", "Ascendancy"],
  ["build.secondaryAscendDrop", "Bloodline"],
  ["build.buildLoadouts", "Loadout"],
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
            {order.map(([path, label]) => (
              <ControlView key={path} path={path} c={state.controls[path]} set={setControl} label={label} />
            ))}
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
