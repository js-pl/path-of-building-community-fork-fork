// A modal dialog on the browser's own <dialog>, which keeps the focus
// inside, gives it back when it closes, and closes on Escape.

import type { ComponentChildren } from "preact";
import { useEffect, useRef } from "preact/hooks";

// `heading` shows in place of the title; `keep` leaves the dialog open on a
// click beside it, where closing loses what was entered
type Props = { title: string; heading?: ComponentChildren; keep?: boolean; onClose: () => void; children: ComponentChildren; class?: string };

export function Dialog({ title, heading, keep, onClose, children, class: cls }: Props) {
  const el = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = el.current!;
    const from = document.activeElement;
    d.showModal();
    return () => {
      d.close();
      if (from instanceof HTMLElement) from.focus();
    };
  }, []);
  return (
    <dialog
      ref={el}
      class={"modal" + (cls ? " " + cls : "")}
      aria-label={title}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onMouseDown={(e) => !keep && e.target === e.currentTarget && onClose()}
    >
      <div class="modal-body">
        <h3>{heading ?? title}</h3>
        {children}
      </div>
    </dialog>
  );
}

export type Choice = { label: string; run: () => void; danger?: boolean };

// Asks before something is lost; Cancel is always there
export function ConfirmDialog({ title, text, choices, onClose }: { title: string; text: ComponentChildren; choices: Choice[]; onClose: () => void }) {
  return (
    <Dialog title={title} onClose={onClose}>
      <p>{text}</p>
      <div class="buttons">
        {choices.map((c) => (
          <button
            key={c.label}
            class={c.danger ? "danger" : ""}
            onClick={() => {
              onClose();
              c.run();
            }}
          >
            {c.label}
          </button>
        ))}
        <button onClick={onClose}>Cancel</button>
      </div>
    </Dialog>
  );
}
