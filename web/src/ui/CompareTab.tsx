// Compare tab: another build, or another loadout of this one, beside this
// one, as upstream's: both builds'
// stats with a report of what each difference is worth, trees, skills,
// items, calculations and options. Its controls are the engine's, under
// `compare.`; the other build is calculated only when one of them changes it.

import type { ComponentChildren } from "preact";
import { useEffect, useMemo, useState } from "preact/hooks";
import type { TabProps } from "../app";
import { engine } from "../app";
import type {
  Compare,
  CompareCalcs,
  CompareConfig,
  CompareGroup,
  CompareItem,
  CompareItems,
  CompareOption,
  CompareSkills,
  CompareSummary,
  Control,
  PowerRow,
  TooltipLine,
} from "../engine/types";
import { BringOver } from "./BringOver";
import { ColorText, stripColors } from "./ColorText";
import { ControlView } from "./Control";
import { Answer } from "./Field";
import { pressable } from "./keys";
import { loadoutsOf } from "./loadouts";
import { Empty, Loading, useLoad } from "./load";
import { TooltipView, useTips } from "./Tooltip";
import { TreeTab } from "./TreeTab";

const views = ["Summary", "Tree", "Skills", "Items", "Calcs", "Config"] as const;
type View = (typeof views)[number];

// The view and its switches stay when the tab is left
const kept = { view: "Summary" as View, overlay: true, expanded: false, onlyDifferences: false, showAll: false };

function useKept<K extends keyof typeof kept>(key: K): [(typeof kept)[K], (v: (typeof kept)[K]) => void] {
  const [value, set] = useState(kept[key]);
  return [
    value,
    (v) => {
      kept[key] = v;
      set(v);
    },
  ];
}

type Names = { mine: string; theirs: string };
// `loadout`: `theirs` is another loadout of this build
type ViewProps = TabProps & { names: Names; loadout: boolean };

const sets: [string, string][] = [
  ["compareSpecSelect", "Tree set"],
  ["compareSkillSetSelect", "Skill set"],
  ["compareItemSetSelect", "Item set"],
  ["compareConfigSetSelect", "Config set"],
];
const skill: [string, string][] = [
  ["cmpSocketGroup", "Skill"],
  ["cmpMainSkill", "Active skill"],
  ["cmpSkillPart", "Part"],
  ["cmpStageCount", "Stages"],
  ["cmpMineCount", "Active mines"],
  ["cmpMinion", "Minion"],
  ["cmpMinionSkill", "Minion skill"],
];

// Puts another loadout of the build beside it
function LoadoutChoice({ state, act }: TabProps) {
  const others = loadoutsOf(state).filter((l) => !l.open);
  if (!others.length) return null;
  return (
    <select aria-label="Compare with loadout" value="" onChange={(e) => void act("compareLoadout", { name: e.currentTarget.value })}>
      <option value="" disabled>
        Compare with loadout...
      </option>
      {others.map((l) => (
        <option key={l.name} value={l.name}>
          {l.label}
        </option>
      ))}
    </select>
  );
}

export function CompareTab(props: TabProps) {
  const { rev, setControl, openTab } = props;
  const loaded = useLoad(() => engine.call<Compare>("compare"), [rev]);
  const [view, setView] = useKept("view");
  const compare = loaded.data;
  if (!compare) return <Loading what="the comparison" from={loaded} />;
  if (!compare.builds.length)
    return (
      <div class="compare-tab">
        <Empty>No build to compare with yet. Pick another loadout of this build, or import a build by its code, XML or file and choose “Import as comparison”.</Empty>
        <div class="toolbar">
          <LoadoutChoice {...props} />
          <button onClick={() => openTab("Import/Export")}>Import a build</button>
        </div>
      </div>
    );
  const controls = compare.controls ?? {};
  const at = (compare.active ?? 1) - 1;
  const names = compare.loadout ?? { mine: compare.name, theirs: compare.builds[at] };
  const control = (name: string, label: string) => {
    const c = controls[`compare.${name}`];
    return c ? <ControlView key={name} path={`compare.${name}`} c={c} set={setControl} label={label} /> : null;
  };
  // A set is only a choice where there is more than one
  const choices = sets.filter(([name]) => (controls[`compare.${name}`]?.list?.length ?? 0) > 1);
  const v = { ...props, names, loadout: !!compare.loadout };
  return (
    <div class={"compare-tab" + (view === "Tree" ? " fills" : "")}>
      <Answer.Provider value={compare}>
        <div class="toolbar compare-build">
          {control("compareBuildSelect", "Compare with")}
          <button onClick={() => setControl("compare.removeBtn", { click: true })}>Remove</button>
          <LoadoutChoice {...props} />
          {compare.loadout ? <BringOver key={compare.loadout.theirs} {...props} from={compare.loadout.theirs} /> : null}
          {choices.map(([name, label]) => control(name, label))}
        </div>
        <div class="toolbar compare-build">{skill.map(([name, label]) => control(name, label))}</div>
      </Answer.Provider>
      <div
        class="subtabs"
        role="tablist"
        aria-label="Compare"
        onKeyDown={(e) => {
          const i = views.indexOf(view);
          const to = { ArrowRight: (i + 1) % views.length, ArrowLeft: (i + views.length - 1) % views.length, Home: 0, End: views.length - 1 }[e.key];
          if (to === undefined) return;
          e.preventDefault();
          setView(views[to]);
          (e.currentTarget.children[to] as HTMLElement).focus();
        }}
      >
        {views.map((t) => (
          <button key={t} role="tab" aria-selected={t === view} tabIndex={t === view ? 0 : -1} class={t === view ? "active" : ""} onClick={() => setView(t)}>
            {t}
          </button>
        ))}
      </div>
      <div class="compare-view" role="tabpanel" aria-label={`Compare ${view}`}>
        {view === "Summary" ? <Summary {...v} /> : null}
        {view === "Tree" ? <Trees {...v} /> : null}
        {view === "Skills" ? <Skills {...v} /> : null}
        {view === "Items" ? <Items {...v} /> : null}
        {view === "Calcs" ? <Calcs {...v} /> : null}
        {view === "Config" ? <Config {...v} /> : null}
      </div>
    </div>
  );
}

const Switch = ({ label, value, set }: { label: string; value: boolean; set: (v: boolean) => void }) => (
  <label class="inline">
    <input type="checkbox" checked={value} onChange={(e) => set(e.currentTarget.checked)} /> {label}
  </label>
);

// The two builds' names over their columns, in upstream's colours
const Mine = ({ names }: { names: Names }) => <span class="mine">{names.mine}</span>;
const Theirs = ({ names }: { names: Names }) => <span class="theirs">{names.theirs}</span>;

function Summary(props: ViewProps) {
  const { rev, names } = props;
  const loaded = useLoad(() => engine.call<CompareSummary>("compareSummary"), [rev]);
  if (!loaded.data) return <Loading what="the summary" from={loaded} />;
  return (
    <>
      <table class="compare-stats">
        <thead>
          <tr>
            <th>Stat</th>
            <th>
              <Mine names={names} />
            </th>
            <th>
              <Theirs names={names} />
            </th>
            <th>Difference</th>
          </tr>
        </thead>
        <tbody>
          {loaded.data.stats.map((row, i) =>
            Array.isArray(row) ? (
              <tr key={i}>
                <th scope="row">
                  <ColorText text={row[0]} />
                </th>
                {[1, 2, 3].map((j) => (
                  <td key={j}>
                    <ColorText text={row[j]} />
                  </td>
                ))}
              </tr>
            ) : (
              <tr key={i} class="gap">
                <td colSpan={4} />
              </tr>
            ),
          )}
        </tbody>
      </table>
      <PowerReport {...props} />
    </>
  );
}

const categories = [
  ["tree", "Tree"],
  ["items", "Items"],
  ["skillGems", "Skill gems"],
  ["supportGems", "Support gems"],
  ["config", "Config"],
] as const;

type Sort = "category" | "impact" | "points" | "perPoint";

// Upstream's orders: the largest change first within a category, the fewest
// points first, rows without points last
const orders: Record<Sort, (a: PowerRow, b: PowerRow) => number> = {
  category: (a, b) => (a.category < b.category ? -1 : a.category > b.category ? 1 : Math.abs(b.impact) - Math.abs(a.impact)),
  impact: (a, b) => b.impact - a.impact,
  points: (a, b) => (a.points ?? Infinity) - (b.points ?? Infinity) || Math.abs(b.impact) - Math.abs(a.impact) || 0,
  perPoint: (a, b) => (b.perPoint ?? -Infinity) - (a.perPoint ?? -Infinity) || 0,
};

// What each difference would change of a stat, were it taken over: calculated
// only once a metric is picked
function PowerReport({ rev }: ViewProps) {
  const [stats, setStats] = useState<string[]>([]);
  const [index, setIndex] = useState(0);
  const [on, setOn] = useState<Record<string, boolean>>({});
  const [sort, setSort] = useState<Sort>("impact");
  const tips = useTips(rev);
  useEffect(() => {
    engine.call<{ stats: string[] }>("comparePower").then((r) => setStats(r.stats), () => undefined);
  }, []);
  const loaded = useLoad(async () => (index ? { index, rows: (await engine.call<{ rows: PowerRow[] }>("comparePower", { index, ...on })).rows } : null), [rev, index, on]);
  const rows = loaded.data?.rows;
  const sorted = useMemo(() => [...(rows ?? [])].sort(orders[sort]), [rows, sort]);
  const tip = (r: PowerRow) =>
    r.node !== undefined
      ? tips.on(`node ${r.node}`, () => lines("nodeTooltip", { id: r.node, against: "build" }))
      : r.slot
        ? tips.on(`slot ${r.slot}`, () => lines("comparePowerTooltip", { slot: r.slot }))
        : {};
  const head = (key: Sort, label: string) => (
    <th aria-sort={sort === key ? (key === "category" || key === "points" ? "ascending" : "descending") : undefined}>
      <button class="ghost small" onClick={() => setSort(key)}>
        {label}
      </button>
    </th>
  );
  return (
    <section class="power-report">
      <h3>Compare Power Report</h3>
      <div class="toolbar">
        <label class="inline">
          Metric{" "}
          <select value={String(index)} onChange={(e) => setIndex(Number(e.currentTarget.value))}>
            <option value="0">-- Select Metric --</option>
            {stats.map((s, i) => (
              <option key={i} value={String(i + 1)}>
                {s}
              </option>
            ))}
          </select>
        </label>
        {categories.map(([key, label]) => (
          <Switch key={key} label={label} value={on[key] ?? true} set={(v) => setOn({ ...on, [key]: v })} />
        ))}
      </div>
      {!index ? (
        <Empty>Select a metric above to generate the power report.</Empty>
      ) : loaded.error || !rows || loaded.data?.index !== index ? (
        <Loading what="the power report" from={loaded} />
      ) : !rows.length ? (
        <Empty>No differences found.</Empty>
      ) : (
        <div class="table-scroll">
          <table>
            <thead>
              <tr>
                {head("category", "Category")}
                <th>Name</th>
                {head("impact", stats[index - 1])}
                {head("points", "Points")}
                {head("perPoint", "Per Point")}
              </tr>
            </thead>
            <tbody>
              {sorted.map((r, i) => (
                <tr key={i} {...tip(r)} tabIndex={r.node !== undefined || r.slot ? 0 : undefined}>
                  <td>
                    <ColorText text={r.color + r.category} />
                  </td>
                  <td>
                    <ColorText text={r.name} />
                  </td>
                  <td>
                    <ColorText text={r.text} />
                  </td>
                  <td>{r.points}</td>
                  <td>
                    <ColorText text={r.perPointText} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {tips.view}
    </section>
  );
}

const lines = async (cmd: string, args: Record<string, unknown>) => (await engine.call<{ lines: TooltipLine[] }>(cmd, args)).lines;

function Trees(props: ViewProps) {
  const { names, loadout, setControl } = props;
  const [overlay, setOverlay] = useKept("overlay");
  return (
    <>
      <div class="toolbar">
        <Switch label="Overlay comparison" value={overlay} set={setOverlay} />
        <span class="spacer" />
        {/* Another loadout's tree is one of this build's already */}
        {loadout ? null : (
          <>
            <button title={`Adds the tree of ${names.theirs} to this build's trees`} onClick={() => setControl("compare.copySpecBtn", { click: true })}>
              Copy tree
            </button>
            <button title={`Adds the tree of ${names.theirs} to this build's trees and changes to it`} onClick={() => setControl("compare.copySpecUseBtn", { click: true })}>
              Copy and use
            </button>
          </>
        )}
      </div>
      {overlay ? (
        <div class="compare-trees" key="overlay">
          <TreeTab {...props} against="build" name={names.theirs} />
        </div>
      ) : (
        <div class="compare-trees two" key="two">
          <TreeTab {...props} beside />
          <TreeTab {...props} beside other name={names.theirs} />
        </div>
      )}
    </>
  );
}

function Skills({ rev, names }: ViewProps) {
  const loaded = useLoad(() => engine.call<CompareSkills>("compareSkills"), [rev]);
  // The gem under the mouse lights up with the ones it is linked to
  const [hover, setHover] = useState<{ group: CompareGroup; gem: number } | null>(null);
  if (!loaded.data) return <Loading what="skills" from={loaded} />;
  const group = (g?: CompareGroup) => {
    if (!g) return <div />;
    const links = hover?.group === g ? g.gems[hover.gem].links : undefined;
    return (
      <div>
        <h4>
          <ColorText text={g.label} />
        </h4>
        <ul>
          {g.gems.map((gem, i) => (
            <li
              key={i}
              class={links?.length && (hover!.gem === i || links.includes(i + 1)) ? "linked" : ""}
              onPointerEnter={() => setHover({ group: g, gem: i })}
              onPointerLeave={() => setHover(null)}
            >
              <ColorText text={gem.text} />
            </li>
          ))}
        </ul>
      </div>
    );
  };
  return (
    <div class="compare-pairs">
      <Heads names={names} />
      {loaded.data.pairs.map((pair, i) => (
        <div key={i} class="pair">
          {group(pair.p)}
          {group(pair.c)}
        </div>
      ))}
    </div>
  );
}

const Heads = ({ names }: { names: Names }) => (
  <div class="pair heads">
    <Mine names={names} />
    <Theirs names={names} />
  </div>
);

function Items({ rev, names, loadout, act }: ViewProps) {
  const loaded = useLoad(() => engine.call<CompareItems>("compareItems"), [rev]);
  const [expanded, setExpanded] = useKept("expanded");
  const tips = useTips(loaded.data);
  if (!loaded.data) return <Loading what="items" from={loaded} />;
  const item = (slot: string, it: CompareItem | undefined, compare: boolean) => (
    <div>
      {it ? (
        <span {...tips.on(`${slot} ${compare}`, () => lines("compareItemTooltip", { slot, compare }))} tabIndex={0}>
          <ColorText text={it.name} />
        </span>
      ) : (
        <span class="muted">(empty)</span>
      )}
      {it?.unallocated ? <span class="warn"> (tree missing allocated node)</span> : null}
      {it && expanded ? (
        <ul>
          {it.lines.map((l, i) => (
            <li key={i}>
              <ColorText text={l} />
            </li>
          ))}
        </ul>
      ) : null}
      {it && compare ? (
        <div class="buttons">
          {loadout ? null : (
            <button class="small" title="Copies this item to this build" onClick={() => act("compareCopyItem", { slot })}>
              Copy
            </button>
          )}
          <button
            class="small"
            title={loadout ? `Equips this item in ${names.mine}` : "Copies this item to this build and equips it"}
            {...tips.on(`${slot} equip`, () => lines("compareEquipTooltip", { slot }))}
            onClick={() => act("compareCopyItem", { slot, use: true })}
          >
            {loadout ? "Equip here" : "Copy and use"}
          </button>
        </div>
      ) : null}
    </div>
  );
  return (
    <>
      <div class="toolbar">
        <Switch label="Expanded mode" value={expanded} set={setExpanded} />
      </div>
      <div class="compare-pairs">
        <Heads names={names} />
        {loaded.data.slots.map((s) => (
          <section key={s.slot}>
            <h4>
              {s.label} <ColorText text={s.diff} />
            </h4>
            {s.p || s.c ? (
              <div class="pair">
                {item(s.slot, s.p, false)}
                {item(s.slot, s.c, true)}
              </div>
            ) : null}
          </section>
        ))}
      </div>
      {tips.view}
    </>
  );
}

const calcsControls: [string, string][] = [
  ["CalcsSocketGroup", "Socket group"],
  ["CalcsMainSkill", "Active skill"],
  ["CalcsSkillPart", "Skill part"],
  ["CalcsStageCount", "Skill stages"],
  ["CalcsMineCount", "Active mines"],
  ["CalcsShowMinion", "Show minion stats"],
  ["CalcsMinion", "Minion"],
  ["CalcsMinionSkill", "Minion skill"],
  ["CalcsMode", "Calculation mode"],
];

function Calcs({ rev, names, setControl }: ViewProps) {
  const [only, setOnly] = useKept("onlyDifferences");
  const loaded = useLoad(() => engine.call<CompareCalcs>("compareCalcs", { onlyDifferences: only }), [rev, only]);
  const [open, setOpen] = useState<{ label: string; lines: TooltipLine[] } | null>(null);
  const tips = useTips(loaded.data);
  useEffect(() => setOpen(null), [loaded.data]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(null);
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const calcs = loaded.data;
  if (!calcs) return <Loading what="calculations" from={loaded} />;
  const side = (prefix: string) => (
    <div>
      {calcsControls.map(([name, label]) => {
        const path = `compare.${prefix}${name}`;
        return calcs.controls[path] ? <ControlView key={path} path={path} c={calcs.controls[path]} set={setControl} label={label} /> : null;
      })}
    </div>
  );
  const buffs = async (key: string, compare: boolean): Promise<TooltipLine[]> => {
    const { rows } = await engine.call<{ rows: string[][] }>("compareBuffs", { key, compare });
    return rows.map((r) => ({ text: r.filter(Boolean).join("  ") }));
  };
  const info = (i: CompareCalcs["info"][number], compare: boolean) => {
    const text = compare ? i.c : i.p;
    const key = i.breakdown;
    return (
      <div {...(text && key ? { ...tips.on(`${key} ${compare}`, () => buffs(key, compare)), tabIndex: 0 } : {})}>
        {text ? `${i.label}: ${text}` : ""}
      </div>
    );
  };
  // Pressing a row keeps its breakdown open, where nothing hovers
  const show = async (label: string, cell: number[]) => {
    const l = await lines("compareCalcsTooltip", { cell }).catch(() => []);
    setOpen({ label, lines: l });
  };
  return (
    <Answer.Provider value={calcs}>
      <div class="toolbar">
        <Switch label="Show only differences" value={only} set={setOnly} />
      </div>
      <div class="compare-pairs">
        <Heads names={names} />
        <div class="pair">
          {side("prim")}
          {side("cmp")}
        </div>
        {calcs.info.map((i) => (
          <div key={i.label} class="pair">
            {info(i, false)}
            {info(i, true)}
          </div>
        ))}
      </div>
      {calcs.sections.length ? null : <Empty>No differences found.</Empty>}
      <div class="compare-calcs">
        {calcs.sections.map((sec) => (
          <section key={sec.id} class="calc-section" style={{ borderColor: sec.color.startsWith("^x") ? "#" + sec.color.slice(2) : undefined }}>
            {sec.subs.map((sub, ui) => (
              <div key={ui} class="calc-sub">
                <h4>
                  {sub.label}
                  {sub.extra ? (
                    <span class="extra">
                      <ColorText text={sub.extra[0]} /> | <ColorText text={sub.extra[1]} />
                    </span>
                  ) : null}
                </h4>
                <table>
                  <tbody>
                    {sub.rows.map((r) => (
                      <tr key={r.cell.join()} class="has-breakdown" {...tips.on(r.cell.join(), () => lines("compareCalcsTooltip", { cell: r.cell }))} {...pressable(() => void show(r.label, r.cell))}>
                        <th>
                          <ColorText text={(r.color ?? "") + r.label} />
                        </th>
                        <td>
                          <ColorText text={r.p} />
                        </td>
                        <td>
                          <ColorText text={r.c} />
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ))}
          </section>
        ))}
      </div>
      {open ? (
        <aside class="breakdown">
          <h3>
            <ColorText text={open.label} />
            <button class="ghost" title="Close" onClick={() => setOpen(null)}>
              ✕
            </button>
          </h3>
          {open.lines.length ? <TooltipView lines={open.lines} /> : <p>No breakdown.</p>}
        </aside>
      ) : null}
      {tips.view}
    </Answer.Provider>
  );
}

// An option's value as the control it is
const asControl = (o: CompareOption, fixed: boolean): Control => ({
  class: o.list ? "DropDownControl" : o.state !== undefined ? "CheckBoxControl" : "EditControl",
  shown: true,
  enabled: !fixed,
  ...o,
});

function Config({ rev, names, loadout, setControl }: ViewProps) {
  const [search, setSearch] = useState("");
  const [showAll, setShowAll] = useKept("showAll");
  const loaded = useLoad(() => engine.call<CompareConfig>("compareConfig", { search, showAll }), [rev, search, showAll]);
  if (!loaded.data) return <Loading what="options" from={loaded} />;
  const { sections } = loaded.data;
  return (
    <Answer.Provider value={loaded.data}>
      <div class="toolbar">
        <input type="search" data-search aria-label="Search options" placeholder="Search options" value={search} onInput={(e) => setSearch(e.currentTarget.value)} />
        <Switch label="Show all options" value={showAll} set={setShowAll} />
        <span class="spacer" />
        {loadout ? null : (
          <button title={`Sets this build's options to those of ${names.theirs}`} onClick={() => setControl("compare.copyConfigBtn", { click: true })}>
            Copy Config from Compare Build
          </button>
        )}
      </div>
      {sections.length ? null : <Empty>{search.trim() ? `No option matches “${search.trim()}”.` : "No differences found."}</Empty>}
      <div class="compare-pairs">
        <div class="option heads">
          <span />
          <Heads names={names} />
        </div>
        {sections.map((s) => (
          <section key={s.label}>
            <h4>
              {s.label} {s.diffs ? <span class="warn">({s.diffs} different)</span> : null}
            </h4>
            {s.rows.map((r) => (
              <div key={r.var} class={"option" + (r.diff ? " differs" : "")}>
                <ColorText text={r.label} />
                <div class="pair">
                  {(["p", "c"] as const).map((side) => (
                    <Option key={side} path={`compare.cfg_${side}_${r.var}`} o={r[side]} fixed={loadout && side === "c"} set={setControl} about={`${stripColors(r.label)} ${side === "p" ? names.mine : names.theirs}`} />
                  ))}
                </div>
              </div>
            ))}
          </section>
        ))}
      </div>
    </Answer.Provider>
  );
}

// `fixed`: of another loadout, which is changed by switching to it
const Option = ({ path, o, fixed, set, about }: { path: string; o: CompareOption; fixed: boolean; set: TabProps["setControl"]; about: string }): ComponentChildren => (
  <div role="group" aria-label={about}>
    <ControlView path={path} c={asControl(o, fixed)} set={set} label="" />
  </div>
);
