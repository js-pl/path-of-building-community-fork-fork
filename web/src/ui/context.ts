// On the host only: what the user is looking at (the tab and the node,
// item, socket group, calcs cell or config option last selected, or on the
// tree hovered) and the item, gem or socket group the pointer is over now,
// reported to the host for the agents' `ui_context` (docs/agent.md, "Live
// sync"). Reports are ids only and debounced, so hovering across the tree
// or a list sends one message.

import { engine } from "../app";

export type Hovered = { item: number } | { slot: string } | { group: number; gem?: number };
export type Selection = { node: number } | { calc: number[] } | { option: string } | Hovered | null;

const state: { tab: string | null; selection: Selection; hovered: Hovered | null } = { tab: null, selection: null, hovered: null };
let timer: ReturnType<typeof setTimeout> | undefined;
let sent = "";
// The build the state is of, and the hovered element's attribute
let build: string | null = null;
let over: string | null = null;

export function reportContext(c: { tab?: string; selection?: Selection }) {
  if (!engine.hosted) return;
  watchPointer();
  sameBuild();
  if (c.tab !== undefined && c.tab !== state.tab) {
    state.tab = c.tab;
    state.selection = null;
    hover(null);
  }
  if (c.selection !== undefined) state.selection = c.selection;
  report();
}

// Marks an element as an item, gem or socket group the pointer can be over
export function hoverable(h: Hovered): { "data-hover"?: string } {
  return engine.hosted ? { "data-hover": JSON.stringify(h) } : {};
}

// The host forgets the selection when it shows another build, whose ids
// mean something else
function sameBuild() {
  const was = build;
  build = engine.hosted!.build;
  if (was === build || was === null) return;
  state.selection = null;
  hover(null);
  sent = "";
}

function hover(attribute: string | null) {
  over = attribute;
  state.hovered = attribute === null ? null : JSON.parse(attribute);
}

function report() {
  clearTimeout(timer);
  timer = setTimeout(() => {
    sameBuild();
    const msg = JSON.stringify(state);
    if (msg === sent) return;
    sent = msg;
    engine.hosted!.host("context", { ...state }).catch(() => (sent = ""));
  }, 300);
}

// One listener for the page, which hears of every element the pointer
// comes over, also when the one under it is removed: nothing renders for
// it, and moving within a marked element does nothing. A finger can't hover.
let watching = false;
function watchPointer() {
  if (watching) return;
  watching = true;
  const at = (attribute: string | null) => {
    if (attribute === over) return;
    sameBuild();
    hover(attribute);
    report();
  };
  document.addEventListener("pointerover", (e) => {
    const marked = e.pointerType === "touch" ? null : (e.target as Element).closest("[data-hover]");
    at(marked?.getAttribute("data-hover") ?? null);
  });
  document.documentElement.addEventListener("pointerleave", () => at(null));
}
