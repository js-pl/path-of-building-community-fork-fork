import { useLayoutEffect, useRef } from "preact/hooks";
import type { TooltipLine } from "../engine/types";
import { ColorText, stripColors } from "./ColorText";

// Without upstream's tips ("Tip: Hold Ctrl to hide this tooltip."), which
// name keys and clicks of its own window, and the separators left over
function withoutTips(lines: TooltipLine[]): TooltipLine[] {
  const out: TooltipLine[] = [];
  for (const l of lines) {
    if (l.separator ? !out.length || out[out.length - 1].separator : stripColors(l.text ?? "").startsWith("Tip:")) continue;
    out.push(l);
  }
  while (out[out.length - 1]?.separator) out.pop();
  return out;
}

export function TooltipView({ lines }: { lines: TooltipLine[] }) {
  return (
    <div class="tooltip">
      {withoutTips(lines).map((l, i) =>
        l.separator ? (
          <hr key={i} />
        ) : (
          <div key={i} class="tooltip-line" style={{ fontSize: `${Math.max(11, (l.size ?? 16) - 2)}px` }}>
            <ColorText text={l.text || " "} />
          </div>
        ),
      )}
    </div>
  );
}

// A tooltip beside a point (x, y in the viewport), `gap` pixels away: to
// its right where it fits, else to its left, and moved up as far as needed
// to stay on screen; where neither side fits, below or above. It is measured before it shows, so it never jumps.
export function FloatingTooltip({ lines, x, y, gap = 12 }: { lines: TooltipLine[]; x: number; y: number; gap?: number }) {
  const el = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const e = el.current;
    if (!e) return;
    const w = e.offsetWidth;
    const h = e.offsetHeight;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let left = x + gap + 4;
    if (left + w > vw - 8) left = x - gap - 4 - w;
    let top = y - 24;
    if (left < 8) {
      // No room at either side (a phone): below the point, or above it
      left = Math.max(8, Math.min(vw - w - 8, x - w / 2));
      top = y + gap + 8 + h <= vh - 8 ? y + gap + 8 : y - gap - 8 - h;
    }
    top = Math.max(8, Math.min(top, vh - h - 8));
    e.style.left = `${left}px`;
    e.style.top = `${top}px`;
    e.style.visibility = "visible";
  });
  return (
    <div ref={el} class="floating" style={{ visibility: "hidden", left: "0px", top: "0px" }}>
      <TooltipView lines={lines} />
    </div>
  );
}
