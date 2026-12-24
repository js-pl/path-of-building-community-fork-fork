// The tooltip upstream shows on a control, with what changing it does,
// while the mouse rests on it
import type { ComponentChildren } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { engine } from "../app";
import type { TooltipLine } from "../engine/types";
import { FloatingTooltip } from "./Tooltip";

const REST = 300; // ms

export function ControlTip({ path, index, rev, children }: { path: string; index?: number; rev: number; children: ComponentChildren }) {
  const [tip, setTip] = useState<{ x: number; y: number; lines: TooltipLine[] } | null>(null);
  const timer = useRef(0);
  const hide = () => {
    clearTimeout(timer.current);
    timer.current = 0;
    setTip(null);
  };
  // It compares with the build as it was
  useEffect(() => hide, [rev, path, index]);
  const rest = (e: PointerEvent) => {
    if (e.pointerType !== "mouse" || tip) return;
    clearTimeout(timer.current);
    const { clientX: x, clientY: y } = e;
    const mine = window.setTimeout(async () => {
      const r = await engine.call<{ lines: TooltipLine[] }>("controlTooltip", { path, index }).catch(() => null);
      if (timer.current === mine && r?.lines.length) setTip({ x, y, lines: r.lines });
    }, REST);
    timer.current = mine;
  };
  return (
    <div class="control-tip" onPointerMove={rest} onPointerLeave={hide} onPointerDown={hide}>
      {children}
      {tip ? <FloatingTooltip lines={tip.lines} x={tip.x} y={tip.y} /> : null}
    </div>
  );
}
