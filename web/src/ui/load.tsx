// What a tab shows of the engine: loaded again after every change, with the
// last answer kept on screen until the next one is there.

import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { isNotPorted } from "../engine/client";
import { sinceNow } from "../engine/edits";
import { NotPorted } from "./NotPorted";

export type Load<T> = { data: T | null; error: unknown; retry: () => void };

export function useLoad<T>(load: () => Promise<T>, deps: unknown[]): Load<T> {
  const [got, setGot] = useState<{ data: T | null; error: unknown }>({ data: null, error: null });
  const [tries, setTries] = useState(0);
  useEffect(() => {
    let stale = false;
    const current = sinceNow();
    load().then(
      (data) => !stale && current() && setGot({ data, error: null }),
      (error) => !stale && current() && setGot({ data: null, error }),
    );
    return () => {
      stale = true;
    };
  }, [...deps, tries]);
  return { ...got, retry: () => setTries((n) => n + 1) };
}

// In place of a tab that has nothing to show yet, or whose load failed
export function Loading({ what, from }: { what: string; from?: Load<unknown> }) {
  if (!from?.error)
    return (
      <div class="tab-loading" role="status">
        <span class="spinner" /> Loading {what}…
      </div>
    );
  if (isNotPorted(from.error)) return <NotPorted what={what} />;
  return (
    <div class="tab-failed" role="alert">
      <p>Loading {what} failed.</p>
      <pre class="error">{String(from.error instanceof Error ? from.error.message : from.error)}</pre>
      <button onClick={from.retry}>Try again</button>
    </div>
  );
}

// Where a list has nothing in it: what to do about it
export function Empty({ children }: { children: ComponentChildren }) {
  return <p class="empty muted">{children}</p>;
}

// Copies a text and says so for a moment
export function CopyButton({ label, text }: { label: string; text: () => string | Promise<string> }) {
  const [done, setDone] = useState<"" | "Copied" | "Copying failed">("");
  useEffect(() => {
    if (!done) return;
    const t = setTimeout(() => setDone(""), 1500);
    return () => clearTimeout(t);
  }, [done]);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(await text());
      setDone("Copied");
    } catch {
      setDone("Copying failed");
    }
  };
  return (
    <button onClick={() => void copy()} aria-live="polite">
      {done || label}
    </button>
  );
}
