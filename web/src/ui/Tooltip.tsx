import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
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

export type Box = { left: number; right: number; top: number; bottom: number };

// A tooltip beside a box of the viewport: to its right where it fits, else
// to its left, and moved up as far as needed to stay on screen; where
// neither side fits, below or above. It is measured before it shows, so it
// never jumps. What it says is hidden from screen readers: the element it
// belongs to describes itself.
export function FloatingTooltip({ lines, at }: { lines: TooltipLine[]; at: Box }) {
  const el = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const e = el.current;
    if (!e) return;
    const w = e.offsetWidth;
    const h = e.offsetHeight;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let left = at.right + 4;
    if (left + w > vw - 8) left = at.left - 4 - w;
    let top = (at.top + at.bottom) / 2 - 24;
    if (left < 8) {
      left = Math.max(8, Math.min(vw - w - 8, (at.left + at.right - w) / 2));
      top = at.bottom + 8 + h <= vh - 8 ? at.bottom + 8 : at.top - 8 - h;
    }
    top = Math.max(8, Math.min(top, vh - h - 8));
    e.style.left = `${left}px`;
    e.style.top = `${top}px`;
    e.style.visibility = "visible";
  });
  return (
    <div ref={el} class="floating" aria-hidden="true" style={{ visibility: "hidden", left: "0px", top: "0px" }}>
      <TooltipView lines={lines} />
    </div>
  );
}

// How long the mouse rests on an element before its tooltip shows, so that
// moving across a list does not ask the engine about every row
const REST_MS = 120;

type Lines = TooltipLine[] | null | undefined;

// Tooltips of a component's elements: `on(key, load)` gives an element the
// handlers that show its tooltip while the mouse rests on it or the keyboard
// is on it, and `view` is the one showing. Loaded lines are kept until `rev`
// changes. Escape, a click or scrolling hides it.
export function useTips(rev?: unknown) {
  const [shown, setShown] = useState<{ lines: TooltipLine[]; at: Box } | null>(null);
  const kept = useRef(new Map<string, Lines>());
  const timer = useRef<number>();
  const wanted = useRef<object | null>(null);

  const hide = () => {
    clearTimeout(timer.current);
    wanted.current = null;
    setShown(null);
  };
  useEffect(() => {
    kept.current.clear();
    hide();
  }, [rev]);
  useEffect(() => hide, []);
  useEffect(() => {
    if (!shown) return;
    const key = (e: KeyboardEvent) => e.key === "Escape" && hide();
    window.addEventListener("scroll", hide, true);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("scroll", hide, true);
      window.removeEventListener("keydown", key);
    };
  }, [shown]);

  const show = (el: Element, key: string, load: () => Lines | Promise<Lines>) => {
    clearTimeout(timer.current);
    const me = (wanted.current = {});
    timer.current = window.setTimeout(async () => {
      const of = kept.current;
      if (!of.has(key)) {
        // No tooltip where the engine has none
        const lines = await Promise.resolve(load()).catch(() => null);
        if (wanted.current !== me) return;
        of.set(key, lines);
      }
      const lines = of.get(key);
      if (el.isConnected) setShown(lines?.length ? { lines, at: el.getBoundingClientRect() } : null);
    }, REST_MS);
  };
  const on = (key: string, load: () => Lines | Promise<Lines>) => ({
    onPointerEnter: (e: PointerEvent) => e.pointerType === "mouse" && show(e.currentTarget as Element, key, load),
    onPointerLeave: hide,
    onPointerDown: hide,
    onFocusCapture: (e: FocusEvent) => (e.target as Element).matches(":focus-visible") && show(e.currentTarget as Element, key, load),
    onBlurCapture: hide,
  });
  return { on, view: shown ? <FloatingTooltip lines={shown.lines} at={shown.at} /> : null };
}

// An upstream control's tooltip text as lines
export const textLines = (text: string): TooltipLine[] => text.trimEnd().split("\n").map((t) => ({ text: t }));
