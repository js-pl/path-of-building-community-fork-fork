// Keyboard helpers: lists walked with the arrow keys, and elements that act
// as buttons.

// On a list whose rows are `.row` buttons: the arrow keys, Home and End move
// between them, so the list is one stop for Tab (with `rowTab`)
export function listKeys(e: KeyboardEvent) {
  const rows = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>(".row")];
  const at = rows.indexOf(document.activeElement as HTMLElement);
  if (at < 0) return;
  const to = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: rows.length - 1 }[e.key];
  if (to === undefined) return;
  e.preventDefault();
  rows[Math.max(0, Math.min(rows.length - 1, to))]?.focus();
}

// The row Tab stops at: the selected one, else the first
export const rowTab = (index: number, selected: number) => (index === Math.max(0, selected) ? 0 : -1);

// Attributes of an element that acts as a button but can't be one (a table
// cell, a heading)
export const pressable = (run: () => void) => ({
  role: "button" as const,
  tabIndex: 0,
  onClick: run,
  onKeyDown: (e: KeyboardEvent) => {
    if (e.key !== "Enter" && e.key !== " ") return;
    e.preventDefault();
    run();
  },
});

// Whether keys go to a text the user is editing
export function typing(e: KeyboardEvent): boolean {
  const t = e.target as HTMLElement;
  return t.isContentEditable || t.matches?.('textarea, select, input:not([type="checkbox"]):not([type="radio"]):not([type="range"])');
}
