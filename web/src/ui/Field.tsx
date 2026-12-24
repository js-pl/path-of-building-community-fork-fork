// Native inputs for values the engine holds. A change shows at once and
// stays until the engine's next answer arrives, whatever renders in between,
// and an answer never replaces what is being typed. `Answer` gives that
// answer to the fields below it.

import type { ComponentChildren, JSX } from "preact";
import { createContext } from "preact";
import { useContext, useEffect, useRef, useState } from "preact/hooks";

export const Answer = createContext<unknown>(null);

function useDraft<T>(value: T): [T, (v: T) => void] {
  const answer = useContext(Answer);
  const draft = useRef<{ value: T; answer: unknown } | null>(null);
  const [, render] = useState(0);
  if (draft.current && draft.current.answer !== answer) draft.current = null;
  const set = (v: T) => {
    draft.current = { value: v, answer };
    render((n) => n + 1);
  };
  return [draft.current ? draft.current.value : value, set];
}

type Attrs<E extends HTMLElement> = Omit<JSX.HTMLAttributes<E>, "value" | "onChange" | "type"> & { disabled?: boolean };

export function Select({ value, onPick, children, ...rest }: Attrs<HTMLSelectElement> & { value: string; onPick: (v: string) => void; children: ComponentChildren }) {
  const [shown, set] = useDraft(value);
  return (
    <select
      {...rest}
      value={shown}
      onChange={(e) => {
        const v = e.currentTarget.value;
        set(v);
        onPick(v);
      }}
    >
      {children}
    </select>
  );
}

type TextAttrs = Attrs<HTMLInputElement> & {
  type?: "text" | "number";
  min?: number;
  max?: number;
  placeholder?: string;
  list?: string;
  value: string | number;
  onPick: (v: string) => void;
  // Picks while typing too, a moment after the last letter
  live?: boolean;
  onEnter?: (v: string) => void;
};

const LIVE_MS = 200;

export function Text({ value, onPick, type = "text", live, onEnter, ...rest }: TextAttrs) {
  const [shown, set] = useDraft(String(value));
  // Being typed: no answer replaces it before it is committed
  const [typed, setTyped] = useState<string | null>(null);
  const timer = useRef<number>();
  const picked = useRef<string | null>(null);
  const pick = (v: string) => {
    clearTimeout(timer.current);
    if (live && picked.current === v) return;
    picked.current = v;
    onPick(v);
  };
  useEffect(() => () => clearTimeout(timer.current), []);
  return (
    <input
      {...rest}
      type={type}
      value={typed ?? shown}
      onInput={(e) => {
        const v = e.currentTarget.value;
        setTyped(v);
        if (!live) return;
        clearTimeout(timer.current);
        timer.current = window.setTimeout(() => pick(v), LIVE_MS);
      }}
      onChange={(e) => {
        const v = e.currentTarget.value;
        setTyped(null);
        if (picked.current !== v || !live) set(v);
        pick(v);
      }}
      onKeyDown={(e) => {
        if (e.key !== "Enter" || !onEnter) return;
        e.preventDefault();
        clearTimeout(timer.current);
        picked.current = e.currentTarget.value;
        onEnter(e.currentTarget.value);
      }}
      onBlur={() => setTyped(null)}
    />
  );
}

export function Check({ value, onPick, ...rest }: Attrs<HTMLInputElement> & { value: boolean; onPick: (v: boolean) => void }) {
  const [shown, set] = useDraft(value);
  return (
    <input
      {...rest}
      type="checkbox"
      checked={shown}
      onChange={(e) => {
        const v = e.currentTarget.checked;
        set(v);
        onPick(v);
      }}
    />
  );
}
