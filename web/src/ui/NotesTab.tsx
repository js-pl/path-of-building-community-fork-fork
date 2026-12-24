import { useEffect, useRef, useState } from "preact/hooks";
import type { TabProps } from "../app";
import { engine } from "../app";
import { Loading, useLoad } from "./load";

export function NotesTab({ act, rev }: TabProps) {
  const loaded = useLoad(() => engine.call<{ text: string }>("notes"), [rev]);
  const [text, setText] = useState<string | null>(null);
  // What the user typed and the engine doesn't have yet
  const edited = useRef<string | null>(null);
  const save = () => {
    const t = edited.current;
    edited.current = null;
    if (t !== null) void act("setNotes", { text: t });
  };
  useEffect(() => {
    // Another build, or an undo: shown unless the user is typing
    if (loaded.data && edited.current === null) setText(loaded.data.text);
  }, [loaded.data]);
  // Leaving the tab by a shortcut leaves the text without a blur
  useEffect(() => save, []);
  if (text === null) return <Loading what="notes" from={loaded} />;
  return (
    <div class="notes-tab">
      <textarea
        aria-label="Notes"
        placeholder="Notes about this build"
        value={text}
        onInput={(e) => setText((edited.current = e.currentTarget.value))}
        onBlur={save}
      />
    </div>
  );
}
