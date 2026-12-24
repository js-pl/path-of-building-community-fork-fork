// Upstream's own controls (dropdowns, edit boxes, check boxes), rendered as
// native inputs; changing one calls its upstream handler through the engine.

import type { Control, TooltipLine } from "../engine/types";
import { ColorText, stripColors } from "./ColorText";
import { Check, Select, Text } from "./Field";
import { listKeys, rowTab } from "./keys";
import { textLines, useTips } from "./Tooltip";

export type SetControl = (path: string, change: { sel?: number; text?: string; state?: boolean; click?: boolean; doubleClick?: boolean; moveTo?: number; val?: number }) => void;

// The lists whose rows cannot be dragged into another order
const FIXED_LISTS = ["MinionSearchListControl", "SpawnListControl"];

// A list's rows: a click or Enter selects one, a double click or Enter on
// the selected one acts on it. Dragging a row onto another moves it there,
// and so do the buttons below, for keyboards and touch screens
function ListView({ path, c, set, label }: { path: string; c: Control; set: SetControl; label?: string }) {
  const drag = "application/x-pob-row";
  const rows = c.list ?? [];
  const sel = c.sel ?? 0;
  const movable = !FIXED_LISTS.includes(c.class);
  // Before the row dropped on, or after it when it comes from above
  const move = (from: number, to: number) => set(path, { sel: from, moveTo: from < to ? to + 1 : to });
  // The row moved stays the selected one
  const step = (to: number) => {
    move(sel, to);
    set(path, { sel: to, click: true });
  };
  const act = (i: number) => set(path, { sel: i, click: true, doubleClick: true });
  return (
    <>
      <ul class="list-rows" role="listbox" aria-label={label} onKeyDown={listKeys}>
        {rows.map((l, i) => (
          <li
            key={i}
            class="row"
            role="option"
            aria-selected={sel === i + 1}
            tabIndex={rowTab(i, sel - 1)}
            draggable={movable}
            onClick={() => set(path, { sel: i + 1, click: true })}
            onDblClick={() => act(i + 1)}
            onKeyDown={(e) => {
              if (e.key !== "Enter" && e.key !== " ") return;
              e.preventDefault();
              if (sel === i + 1 && e.key === "Enter") act(i + 1);
              else set(path, { sel: i + 1, click: true });
            }}
            onDragStart={(e) => e.dataTransfer?.setData(drag, `${path}\n${i + 1}`)}
            onDragOver={(e) => e.preventDefault()}
            onDrop={(e) => {
              e.preventDefault();
              const [from, row] = (e.dataTransfer?.getData(drag) ?? "").split("\n");
              if (from === path && Number(row) !== i + 1) move(Number(row), i + 1);
            }}
          >
            <ColorText text={l} />
          </li>
        ))}
      </ul>
      {movable && rows.length > 1 ? (
        <div class="buttons">
          <button class="small" disabled={sel < 2} onClick={() => step(sel - 1)}>
            Move up
          </button>
          <button class="small" disabled={!sel || sel >= rows.length} onClick={() => step(sel + 1)}>
            Move down
          </button>
        </div>
      ) : null}
    </>
  );
}

type Props = {
  path: string;
  c?: Control;
  set: SetControl;
  label?: string;
  // Of an edit box: see `Text`
  live?: boolean;
  onEnter?: (path: string, text: string) => void;
  // Loads its tooltip where the engine makes it for the option chosen, of
  // the build as of `rev`
  tip?: () => Promise<TooltipLine[]>;
  rev?: number;
};

export function ControlView({ path, c, set, label, live, onEnter, tip, rev }: Props) {
  const tips = useTips(tip ? rev : c?.tooltip);
  if (!c || !c.shown) return null;
  const about = c.tooltip ? stripColors(c.tooltip) : undefined;
  const disabled = !c.enabled;
  let input;
  if (c.class === "DropDownControl") {
    input = (
      <Select disabled={disabled} aria-description={about} value={String(c.sel ?? 1)} onPick={(v) => set(path, { sel: Number(v) })}>
        {(c.list ?? []).map((l, i) => (
          <option key={i} value={String(i + 1)}>
            {stripColors(l).replace(/\s{2,}/g, " - ")}
          </option>
        ))}
      </Select>
    );
  } else if ((c.class === "EditControl" || c.class === "ResizableEditControl") && c.multiline) {
    input = (
      <textarea
        rows={6}
        disabled={disabled}
        aria-description={about}
        value={c.text ?? ""}
        placeholder={c.placeholder ?? ""}
        onChange={(e) => set(path, { text: (e.target as HTMLTextAreaElement).value })}
      />
    );
  } else if (c.class === "EditControl" || c.class === "ResizableEditControl") {
    input = (
      <Text
        disabled={disabled}
        aria-label={path.endsWith(".searchText") ? "Search" : undefined}
        aria-description={about}
        value={c.text ?? ""}
        placeholder={c.placeholder ?? (path.endsWith(".searchText") ? "Search" : "")}
        onPick={(v) => set(path, { text: v })}
        live={live}
        onEnter={path.endsWith(".edit") && onEnter ? (v) => onEnter(path, v) : undefined}
      />
    );
  } else if (c.class === "CheckBoxControl") {
    input = <Check disabled={disabled} aria-description={about} value={!!c.state} onPick={(v) => set(path, { state: v })} />;
  } else if (c.class === "SliderControl") {
    input = (
      <input
        type="range"
        min={0}
        max={1}
        step={0.01}
        disabled={disabled}
        aria-description={about}
        value={String(c.val ?? 0)}
        onChange={(e) => set(path, { val: Number((e.target as HTMLInputElement).value) })}
      />
    );
  } else if (c.class === "LabelControl") {
    input = <ColorText text={c.label} />;
    return <div class="control">{input}</div>;
  } else if (c.class === "ButtonControl") {
    input = (
      <button disabled={disabled} aria-description={about} onClick={() => set(path, { click: true })}>
        {stripColors(c.label ?? "")}
      </button>
    );
  } else if (c.class.endsWith("ListControl") && c.list) {
    return (
      <div class="control list-control">
        {c.label ? <span class="control-label">{stripColors(c.label)}</span> : null}
        <ListView path={path} c={c} set={set} label={c.label ? stripColors(c.label) : undefined} />
      </div>
    );
  } else {
    return null;
  }
  // A check box upstream draws an icon in has its name as its tooltip only
  const named = c.label || (c.class === "CheckBoxControl" ? about?.replace(/\s*\n\s*/g, " ") : undefined);
  const text = label ?? (c.class !== "ButtonControl" ? named : undefined);
  // A button names itself
  const Box = c.class === "ButtonControl" && !text ? "div" : "label";
  return (
    <>
      <Box class="control" {...(tip ? tips.on(`${c.sel}`, tip) : c.tooltip ? tips.on("", () => textLines(c.tooltip!)) : {})}>
        {text ? <span class="control-label">{stripColors(text)}</span> : null}
        {input}
      </Box>
      {tips.view}
    </>
  );
}
