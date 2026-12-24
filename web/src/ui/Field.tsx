// Native inputs for values the engine holds. A change shows at once and
// stays until the engine's next answer arrives, whatever renders in between,
// and an answer never replaces what is being typed. `Answer` gives that
// answer to the fields below it.

import type { ComponentChildren, JSX } from "preact";
import { createContext } from "preact";
import { useContext, useRef, useState } from "preact/hooks";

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

type TextAttrs = Attrs<HTMLInputElement> & { type?: "text" | "number"; min?: number; max?: number; placeholder?: string; list?: string; value: string | number; onPick: (v: string) => void };

export function Text({ value, onPick, type = "text", ...rest }: TextAttrs) {
  const [shown, set] = useDraft(String(value));
  // Being typed: no answer replaces it before it is committed
  const [typed, setTyped] = useState<string | null>(null);
  return (
    <input
      {...rest}
      type={type}
      value={typed ?? shown}
      onInput={(e) => setTyped(e.currentTarget.value)}
      onChange={(e) => {
        const v = e.currentTarget.value;
        setTyped(null);
        set(v);
        onPick(v);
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
