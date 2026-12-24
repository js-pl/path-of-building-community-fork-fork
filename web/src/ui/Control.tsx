// Upstream's own controls (dropdowns, edit boxes, check boxes), rendered as
// native inputs; changing one calls its upstream handler through the engine.

import type { Control, TooltipLine } from "../engine/types";
import { ColorText, stripColors } from "./ColorText";
import { Check, Select, Text } from "./Field";
import { textLines, useTips } from "./Tooltip";

export type SetControl = (path: string, change: { sel?: number; text?: string; state?: boolean; click?: boolean; doubleClick?: boolean; moveTo?: number; val?: number }) => void;

// The lists whose rows cannot be dragged into another order
const FIXED_LISTS = ["MinionSearchListControl", "SpawnListControl"];

// A list's rows: a click selects one, a double click acts on it, and
// dragging it onto another moves it there
function ListView({ path, c, set }: { path: string; c: Control; set: SetControl }) {
  const drag = "application/x-pob-row";
  const move = (e: DragEvent, to: number) => {
    const [from, row] = (e.dataTransfer?.getData(drag) ?? "").split("\n");
    if (from !== path || Number(row) === to) return;
    // Before the row dropped on, or after it when it comes from above
    set(path, { sel: Number(row), moveTo: Number(row) < to ? to + 1 : to });
  };
  return (
    <ul class="list-rows" role="listbox">
      {(c.list ?? []).map((l, i) => (
        <li
          key={i}
          role="option"
          aria-selected={c.sel === i + 1}
          tabIndex={0}
          draggable={!FIXED_LISTS.includes(c.class)}
          onClick={() => set(path, { sel: i + 1, click: true })}
          onDblClick={() => set(path, { sel: i + 1, click: true, doubleClick: true })}
          onKeyDown={(e) => {
            if (e.key === "Enter") set(path, { sel: i + 1, click: true });
          }}
          onDragStart={(e) => e.dataTransfer?.setData(drag, `${path}\n${i + 1}`)}
          onDragOver={(e) => e.preventDefault()}
          onDrop={(e) => {
            e.preventDefault();
            move(e, i + 1);
          }}
        >
          <ColorText text={l} />
        </li>
      ))}
    </ul>
  );
}

// `tip` loads its tooltip where the engine makes it for the option chosen,
// of the build as of `rev`
type ViewProps = { path: string; c?: Control; set: SetControl; label?: string; tip?: () => Promise<TooltipLine[]>; rev?: number };

export function ControlView({ path, c, set, label, tip, rev }: ViewProps) {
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
      <Text disabled={disabled} aria-description={about} value={c.text ?? ""} placeholder={c.placeholder ?? ""} onPick={(v) => set(path, { text: v })} />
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
        <ListView path={path} c={c} set={set} />
      </div>
    );
  } else {
    return null;
  }
  // A check box upstream draws an icon in has its name as its tooltip only
  const named = c.label || (c.class === "CheckBoxControl" ? about?.split("\n")[0] : undefined);
  const text = label ?? (c.class !== "ButtonControl" ? named : undefined);
  return (
    <>
      <label class="control" {...(tip ? tips.on(`${c.sel}`, tip) : c.tooltip ? tips.on("", () => textLines(c.tooltip!)) : {})}>
        {text ? <span class="control-label">{stripColors(text)}</span> : null}
        {input}
      </label>
      {tips.view}
    </>
  );
}
