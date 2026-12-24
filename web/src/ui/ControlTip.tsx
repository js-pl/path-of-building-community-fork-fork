// The tooltip upstream shows on a control, with what changing it does, on
// what stands for the control here
import type { ComponentChildren } from "preact";
import { engine } from "../app";
import type { TooltipLine } from "../engine/types";
import { useTips } from "./Tooltip";

export const controlTip = (path: string, index?: number) => () => engine.call<{ lines: TooltipLine[] }>("controlTooltip", { path, index }).then((t) => t.lines);

export function ControlTip({ path, index, rev, children }: { path: string; index?: number; rev: number; children: ComponentChildren }) {
  const tips = useTips(rev);
  return (
    <div {...tips.on(`${path} ${index}`, controlTip(path, index))}>
      {children}
      {tips.view}
    </div>
  );
}
