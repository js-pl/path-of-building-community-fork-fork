// Import a character from its JSON (upstream's character import, without
// the download). The options and the import itself are for any source of
// characters: `CharacterOptionsForm` and `importCharacter`.

import { useState } from "preact/hooks";
import { engine } from "../app";
import { type CharacterOptions, characterDefaults, importCharacter, readCharacter, tooLarge } from "../engine/characterImport";

type Set = (o: CharacterOptions) => void;

// What to import, and what of the open build it replaces
export function CharacterOptionsForm({ value, set, intoNew }: { value: CharacterOptions; set: Set; intoNew: boolean }) {
  const box = (key: keyof CharacterOptions, label: string, enabled = true) => (
    <label class={enabled ? "" : "off"}>
      <input
        type="checkbox"
        checked={value[key]}
        disabled={!enabled}
        onChange={(e) => set({ ...value, [key]: (e.target as HTMLInputElement).checked })}
      />{" "}
      {label}
    </label>
  );
  return (
    <div class="character-options">
      <div>
        {box("tree", "Passive tree and jewels")}
        <div class="sub">{box("deleteJewels", "Delete all equipped jewels first", value.tree && !intoNew)}</div>
      </div>
      <div>
        {box("items", "Items and skills")}
        <div class="sub">
          {box("clearItems", "Delete all equipped items first", value.items && !intoNew)}
          {box("clearSkills", "Delete all existing skills first", value.items && !intoNew)}
          {box("ignoreWeaponSwap", "Leave out the weapon swap", value.items)}
        </div>
      </div>
    </div>
  );
}

type Props = {
  // Opens another build after asking about unsaved changes
  leaving: (go: () => Promise<void>) => Promise<void>;
  // Shows the build as it is now
  changed: () => void;
};

export function CharacterImport({ leaving, changed }: Props) {
  const [input, setInput] = useState("");
  // An opened file takes the place of the pasted text
  const [file, setFile] = useState<{ name: string; text: string } | null>(null);
  const [options, setOptions] = useState(characterDefaults);
  const [target, setTarget] = useState<"this" | "new">("this");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<{ error?: string; note?: string }>({});

  const text = file?.text ?? input;
  const checked = readCharacter(text);
  const ready = !!checked?.valid && !busy && (options.tree || options.items);

  const run = async () => {
    setBusy(true);
    setResult({});
    try {
      const skipped = await importCharacter(engine, text, options, target);
      const left = skipped.length ? ` Left out, as PoB does not know them: ${skipped.join(", ")}.` : "";
      setInput("");
      setFile(null);
      setResult({ note: `Imported ${checked?.detail}.${left}` });
      changed();
    } catch (e) {
      setResult({ error: String(e instanceof Error ? e.message : e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <section class="character-import">
      <h3>Import a character</h3>
      <p id="character-hint">
        Enter a character's JSON or open its file: the answer of the official Path of Exile API for one character, which a tool you signed in to with your account can
        save for you.
      </p>
      <textarea
        rows={4}
        aria-labelledby="character-hint"
        value={input}
        disabled={!!file}
        onInput={(e) => {
          setInput((e.target as HTMLTextAreaElement).value);
          setResult({});
        }}
      />
      <p class="import-state" role="status">
        {file ? (
          <>
            {file.name}{" "}
            <button class="small" onClick={() => setFile(null)}>
              Remove
            </button>{" "}
          </>
        ) : null}
        {checked ? <span class={checked.valid ? "good" : "error"}>{checked.detail}</span> : null}
        {result.error ? <span class="error"> {result.error}</span> : null}
        {result.note ? <span> {result.note}</span> : null}
      </p>
      <CharacterOptionsForm value={options} set={setOptions} intoNew={target === "new"} />
      <div class="buttons">
        <select aria-label="Character goes into" value={target} onChange={(e) => setTarget((e.target as HTMLSelectElement).value as "this" | "new")}>
          <option value="this">Into this build</option>
          <option value="new">Into a new build</option>
        </select>
        <button disabled={!ready} onClick={() => void (target === "new" ? leaving(run) : run())}>
          {busy ? "Importing…" : "Import character"}
        </button>
        <label class="file">
          Open .json file
          <input
            type="file"
            accept=".json,application/json"
            onChange={async (e) => {
              const el = e.target as HTMLInputElement;
              const f = el.files?.[0];
              const large = f && tooLarge(f.size);
              setResult(large ? { error: large } : {});
              if (f && !large) setFile({ name: f.name, text: await f.text() });
              // The same file can be opened again
              el.value = "";
            }}
          />
        </label>
      </div>
    </section>
  );
}
