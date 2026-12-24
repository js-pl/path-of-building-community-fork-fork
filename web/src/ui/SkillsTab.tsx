// Skills tab: socket groups and their gems, edited the way upstream's skills
// tab edits them

import { useEffect, useMemo, useState } from "preact/hooks";
import { hoverable, reportContext } from "./context";
import type { TabProps } from "../app";
import { engine } from "../app";
import type { Control, Gem, Skills, TooltipLine } from "../engine/types";
import { ColorText, stripColors } from "./ColorText";
import { ControlTip } from "./ControlTip";
import { TooltipView } from "./Tooltip";
import { listKeys, rowTab } from "./keys";
import { Answer, Check, Select, Text } from "./Field";
import { CopyButton, Empty, Loading, useLoad } from "./load";

type Controls = Record<string, Control | undefined>;
type GemInfo = { name: string; support: boolean; color?: number; tags?: string };

let gemListCache: Promise<GemInfo[]> | null = null;

export function SkillsTab({ act, rev }: TabProps) {
  const loaded = useLoad(() => engine.call<Skills>("skills"), [rev]);
  const skills = loaded.data;
  const [sel, setSel] = useState(1);
  useEffect(() => reportContext({ selection: { group: sel } }), [sel]);
  const [gems, setGems] = useState<GemInfo[]>([]);
  const [tip, setTip] = useState<TooltipLine[] | null>(null);
  const [paste, setPaste] = useState("");

  useEffect(() => {
    gemListCache ??= engine.call<GemInfo[]>("gemList");
    gemListCache.then(setGems);
  }, []);
  useEffect(() => {
    if (!skills?.groups[sel - 1]) return setTip(null);
    engine
      .call<{ lines: TooltipLine[] }>("socketGroupTooltip", { index: sel })
      .then((t) => setTip(t.lines))
      .catch(() => setTip(null));
  }, [skills, sel]);

  // The engine's shown group, whose gem slots its tooltips and the imbued
  // support are of
  useEffect(() => {
    engine
      .call<Controls>("controls", { paths: ["skills.groupList"] })
      .then((c) => setSel(c["skills.groupList"]?.sel ?? 1))
      .catch(() => undefined);
  }, []);
  const pick = (index: number) => {
    setSel(index);
    return act("control", { path: "skills.groupList", sel: index });
  };

  const gemNames = useMemo(() => gems.map((g) => g.name), [gems]);
  const supportNames = useMemo(() => gems.filter((g) => g.support).map((g) => g.name), [gems]);

  if (!skills) return <Loading what="skills" from={loaded} />;
  const group = skills.groups[sel - 1];
  const setGem = (gem: number, change: Partial<Gem>) => act("setGem", { group: sel, gem, ...change });

  return (
    <Answer.Provider value={skills}>
      <div class="skills-tab">
        <div class="group-list">
          <div class="toolbar">
            {skills.skillSets.length > 1 ? (
              <Select value={String(skills.activeSkillSet)} onPick={(v) => act("selectSkillSet", { id: Number(v) })}>
                {skills.skillSets.map((s) => (
                  <option key={s.id} value={String(s.id)}>
                    {s.title}
                  </option>
                ))}
              </Select>
            ) : null}
            <button
              onClick={async () => {
                const r = await act<{ index: number }>("addSocketGroup");
                if (r) await pick(r.index);
              }}
            >
              New group
            </button>
          </div>
          <ul onKeyDown={listKeys}>
            {skills.groups.map((g, i) => (
              <li key={i} class={(i + 1 === sel ? "selected " : "") + (g.enabled ? "" : "disabled")} {...hoverable({ group: i + 1 })}>
                <input
                  type="radio"
                  name="main"
                  title="Main skill"
                  checked={skills.mainSocketGroup === i + 1}
                  onChange={() => act("setMainSocketGroup", { index: i + 1 })}
                />
                <button class="row" aria-pressed={i + 1 === sel} tabIndex={rowTab(i, sel - 1)} onClick={() => pick(i + 1)}>
                  <ColorText text={g.displayLabel || g.label || "<No active skills>"} />
                  {g.slot ? <span class="slot"> ({g.slot})</span> : null}
                  {g.includeInFullDPS ? <span class="fulldps" title="Included in Full DPS"> FD</span> : null}
                </button>
              </li>
            ))}
          </ul>
          <h4>Paste a socket group</h4>
          <textarea rows={4} value={paste} onInput={(e) => setPaste((e.target as HTMLTextAreaElement).value)} placeholder="Label: ...&#10;Fireball 20/0 Default  1" />
          <button
            disabled={!paste.trim()}
            onClick={async () => {
              await act("pasteSocketGroup", { text: paste });
              setPaste("");
            }}
          >
            Paste
          </button>
        </div>
        {group ? (
          <div class="group-editor">
            <div class="fields">
              <label>
                Label{" "}
                <Text value={group.label ?? ""} onPick={(v) => act("setSocketGroup", { index: sel, label: v })} />
              </label>
              <label>
                Socketed in{" "}
                <Select value={group.slot ?? ""} onPick={(v) => act("setSocketGroup", { index: sel, slot: v })}>
                  <option value="">None</option>
                  {skills.slots.map((s) => (
                    <option key={s} value={s}>
                      {s}
                    </option>
                  ))}
                </Select>
              </label>
              <label>
                <Check value={group.enabled} onPick={(v) => act("setSocketGroup", { index: sel, enabled: v })} /> Enabled
              </label>
              <label>
                <Check value={group.includeInFullDPS} onPick={(v) => act("setSocketGroup", { index: sel, includeInFullDPS: v })} />
                Include in Full DPS
              </label>
              <label title={group.slot ? undefined : "Socket the group in an item first"}>
                Imbued support{" "}
                <Text
                  list="support-names"
                  disabled={!group.slot}
                  value={group.imbuedSupport ?? ""}
                  onPick={async (v) => {
                    await pick(sel);
                    await act("control", v.trim() ? { path: "skills.imbuedSupport", text: v } : { path: "skills.imbuedSupportClear", click: true });
                  }}
                />
              </label>
              <CopyButton label="Copy" text={async () => (await engine.call<{ text: string }>("copySocketGroup", { index: sel })).text} />
              <button
                onClick={async () => {
                  await act("removeSocketGroup", { index: sel });
                  await pick(Math.max(1, sel - 1));
                }}
              >
                Delete group
              </button>
            </div>
            {group.source ? (
              <p class="source">
                Granted by <ColorText text={group.source} />
              </p>
            ) : null}
            <datalist id="gem-names">
              {gemNames.map((n) => (
                <option key={n} value={n} />
              ))}
            </datalist>
            <datalist id="support-names">
              {supportNames.map((n) => (
                <option key={n} value={n} />
              ))}
            </datalist>
            <table class="gems">
              <thead>
                <tr>
                  <th>Gem</th>
                  <th>Level</th>
                  <th>Quality</th>
                  <th>Enabled</th>
                  <th>Count</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {group.gems.map((g, i) => (
                  <tr key={`${sel}.${i}.${g.name}`} {...hoverable({ group: sel, gem: i + 1 })}>
                    <td>
                      <Text
                        aria-label="Gem"
                        list="gem-names"
                        value={g.name}
                        style={g.color ? { color: parseColor(g.color) } : undefined}
                        onPick={(v) => setGem(i + 1, { name: v })}
                      />
                      {g.error ? <div class="error">{stripColors(g.error)}</div> : null}
                    </td>
                    <td data-label="Level">
                      <Text type="number" aria-label="Level" min={1} max={40} value={g.level} onPick={(v) => setGem(i + 1, { level: Number(v) })} />
                    </td>
                    <td data-label="Quality">
                      <ControlTip path={`skills.gemSlot${i + 1}Quality`} rev={rev}>
                        <Text type="number" aria-label="Quality" min={0} max={23} value={g.quality} onPick={(v) => setGem(i + 1, { quality: Number(v) })} />
                      </ControlTip>
                    </td>
                    <td data-label="Enabled">
                      <ControlTip path={`skills.gemSlot${i + 1}Enable`} rev={rev}>
                        <Check aria-label="Enabled" value={g.enabled} onPick={(v) => setGem(i + 1, { enabled: v })} />
                      </ControlTip>
                    </td>
                    <td data-label="Count">
                      <Text type="number" aria-label="Count" min={1} value={g.count ?? 1} onPick={(v) => setGem(i + 1, { count: Number(v) })} />
                    </td>
                    <td>
                      <button class="small" onClick={() => act("removeGem", { group: sel, gem: i + 1 })}>
                        remove
                      </button>
                    </td>
                  </tr>
                ))}
                <tr>
                  <td colSpan={6}>
                    <input
                      type="text"
                      list="gem-names"
                      placeholder="Add a gem"
                      onChange={(e) => {
                        const v = (e.target as HTMLInputElement).value;
                        (e.target as HTMLInputElement).value = "";
                        if (v.trim()) setGem(group.gems.length + 1, { name: v });
                      }}
                    />
                  </td>
                </tr>
              </tbody>
            </table>
            {tip?.length ? <TooltipView lines={tip} /> : null}
          </div>
        ) : (
          <Empty>No socket groups. Add one, or import a build.</Empty>
        )}
      </div>
    </Answer.Provider>
  );
}

function parseColor(code: string): string | undefined {
  if (code.startsWith("^x")) return "#" + code.slice(2);
  return undefined;
}
