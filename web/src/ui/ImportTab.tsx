// Import and export: build codes (as upstream's import tab reads and writes
// them), PoB XML files, links with the code in the URL, characters as JSON
// (CharacterImport), and builds saved in this browser.

import { useEffect, useState } from "preact/hooks";
import type { TabProps } from "../app";
import { engine } from "../app";
import type { Engine } from "../engine/client";
import { type BuildLink, CannotDownload, downloadBuild } from "../engine/buildSites";
import { type Import, readImport } from "../engine/importCode";
import { AccountImport } from "./AccountImport";
import { BuildLinkNote } from "./BuildLinkNote";
import { CharacterImport } from "./CharacterImport";
import { CopyButton, Empty } from "./load";
import { type Choice, ConfirmDialog } from "./Dialog";

type ImportArgs = Exclude<(Import & { valid: true })["args"], { link: BuildLink }>;

const STORE = "pob-builds";

type Saved = { name: string; code: string; saved: number };

function readSaved(): Saved[] {
  try {
    return JSON.parse(localStorage.getItem(STORE) ?? "[]");
  } catch {
    return [];
  }
}

// False when the browser's storage is full or unavailable
function writeSaved(list: Saved[]): boolean {
  try {
    localStorage.setItem(STORE, JSON.stringify(list));
    return true;
  } catch {
    return false;
  }
}

// `#build=<code>` in the URL loads that build
export async function loadFromHash(e: Engine): Promise<boolean> {
  const m = location.hash.match(/^#build=(.+)$/);
  if (!m) return false;
  await e.call("loadCode", { code: decodeURIComponent(m[1]) });
  return true;
}

// Upstream's import modes (ImportTab.lua, importCodeMode)
type Mode = "this" | "new" | "compare";
type Loaded = { error?: string; note?: string; link?: BuildLink };

export function ImportTab({ act, state, rev, openTab }: TabProps) {
  const [input, setInput] = useState("");
  // An opened .xml file takes the place of the pasted text
  const [file, setFile] = useState<{ name: string; text: string } | null>(null);
  const [checked, setChecked] = useState<Import | null>(null);
  const [mode, setMode] = useState<Mode>("this");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<Loaded | null>(null);
  const [asking, setAsking] = useState<{ title: string; text: string; choices: Choice[] } | null>(null);
  const [code, setCode] = useState("");
  const [saved, setSaved] = useState<Saved[]>(readSaved);
  const [name, setName] = useState(state.name);

  useEffect(() => setName(state.name), [state.name]);
  // A code is of the build as it was
  useEffect(() => setCode(""), [rev]);

  const text = file?.text ?? input;
  useEffect(() => {
    let stale = false;
    setResult(null);
    readImport(text).then((r) => !stale && setChecked(r));
    return () => {
      stale = true;
    };
  }, [text]);

  // Whether the host commits the build before an import replaces it
  const kept = !!engine.hosted?.history;

  const importThis = async (args: ImportArgs) => {
    if (engine.hosted) {
      const r = await engine.hosted.host<{ unchanged?: boolean }>("import", args);
      if (r.unchanged) return setResult({ note: "This build is the same already: nothing changed." });
    } else await load(args, state.name);
    done();
  };
  const importNew = async (args: ImportArgs) => {
    await load(args, file?.name ?? "Imported build");
    done();
  };
  // The build stays as it is; the Compare tab shows the other beside it
  const importComparison = async (args: ImportArgs) => {
    await engine.call("compareImport", { ...args, label: file?.name ?? "Imported comparison" });
    done("Compare");
  };
  const load = (args: ImportArgs, buildName: string) => engine.call("xml" in args ? "loadXml" : "loadCode", { ...args, name: buildName });
  const done = (tab: "Tree" | "Compare" = "Tree") => {
    setInput("");
    setFile(null);
    void act("state");
    openTab(tab);
  };
  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setResult(null);
    try {
      await f();
    } catch (e) {
      setResult(e instanceof CannotDownload ? { link: e.link } : { error: String(e instanceof Error ? e.message : e) });
    } finally {
      setBusy(false);
    }
  };

  // In the browser one build is open at a time, and opening another drops
  // it: with unsaved changes, ask first. The host keeps every build.
  const leaving = async (go: () => Promise<void>) => {
    if (engine.hosted || !state.unsaved) return void run(go);
    // Saved here as it is, though the engine knows of no file
    const now = await engine.call<{ code: string }>("saveCode").catch(() => null);
    if (saved.some((s) => s.code === now?.code)) return void run(go);
    setAsking({
      title: "Unsaved changes",
      text: `${state.name} has unsaved changes, which are lost when another build opens.`,
      choices: [
        { label: "Save in this browser", run: () => void run(async () => ((await saveHere()) ? go() : undefined)) },
        { label: "Don't save", danger: true, run: () => void run(go) },
      ],
    });
  };

  const startImport = () => {
    if (!checked?.valid || busy) return;
    const { args } = checked;
    if (!("link" in args)) return startImportOf(args);
    void run(async () => {
      const got = await downloadBuild(args.link, !!engine.hosted);
      const read = await readImport(got);
      if (!read?.valid || "link" in read.args) throw new Error(`${args.link.label} gave no build at this link.`);
      startImportOf(read.args);
    });
  };
  const startImportOf = (args: ImportArgs) => {
    if (mode === "compare") return void run(() => importComparison(args));
    if (mode === "new") return void leaving(() => importNew(args));
    setAsking({
      title: "Build Import",
      text: kept
        ? "Importing to the current build will replace ALL existing data for this build. The build as it is now is kept in its history first, where you can restore it."
        : "Warning: Importing to the current build will erase ALL existing data for this build.",
      choices: [{ label: "Import", danger: !kept, run: () => void run(() => importThis(args)) }],
    });
  };

  const exportCode = async () => {
    const r = await engine.call<{ code: string }>("saveCode");
    setCode(r.code);
    return r.code;
  };

  const downloadXml = async () => {
    const { xml } = await engine.call<{ xml: string }>("saveXml");
    const a = document.createElement("a");
    a.href = URL.createObjectURL(new Blob([xml], { type: "application/xml" }));
    a.download = `${name || "build"}.xml`;
    a.click();
    URL.revokeObjectURL(a.href);
  };

  const saveHere = async (): Promise<boolean> => {
    const c = await exportCode();
    const list = [{ name: name || "Unnamed build", code: c, saved: Date.now() }, ...saved.filter((s) => s.name !== (name || "Unnamed build"))];
    if (!writeSaved(list)) {
      setResult({ error: "The build could not be saved: this browser's storage is full or turned off." });
      return false;
    }
    setSaved(list);
    return true;
  };

  return (
    <div class="import-tab">
      <section>
        <h3>Import</h3>
        <p id="import-hint">To import a build, enter its link, code or XML here:</p>
        <textarea
          rows={6}
          aria-labelledby="import-hint"
          value={input}
          disabled={!!file}
          onInput={(e) => setInput((e.target as HTMLTextAreaElement).value)}
          onKeyDown={(e) => {
            if (e.key !== "Enter" || e.shiftKey) return;
            e.preventDefault();
            startImport();
          }}
        />
        <p class="import-state" role="status">
          {file ? (
            <>
              {file.name}.xml{" "}
              <button class="small" onClick={() => setFile(null)}>
                Remove
              </button>{" "}
            </>
          ) : null}
          {checked ? <span class={checked.valid ? "good" : "error"}>{checked.detail}</span> : null}
          {result?.error ? <span class="error"> {result.error}</span> : null}
          {result?.link ? <BuildLinkNote link={result.link} /> : null}
          {result?.note ? <span> {result.note}</span> : null}
        </p>
        <div class="buttons">
          <select aria-label="Import mode" value={mode} disabled={!checked?.valid} onChange={(e) => setMode((e.target as HTMLSelectElement).value as Mode)}>
            <option value="this">Import to this build</option>
            <option value="new">Import to a new build</option>
            <option value="compare">Import as comparison</option>
          </select>
          <button onClick={startImport} disabled={!checked?.valid || busy}>
            {busy ? "Importing…" : "Import"}
          </button>
          <label class="file">
            Open .xml file
            <input
              type="file"
              accept=".xml,text/xml"
              onChange={async (e) => {
                const el = e.target as HTMLInputElement;
                const f = el.files?.[0];
                if (f) setFile({ name: f.name.replace(/\.xml$/i, ""), text: await f.text() });
                // The same file can be opened again
                el.value = "";
              }}
            />
          </label>
          <button
            onClick={() =>
              leaving(async () => {
                await engine.call("newBuild");
                done();
              })
            }
          >
            New build
          </button>
        </div>
      </section>
      <CharacterImport leaving={leaving} changed={() => void act("state")} />
      {engine.hosted ? <AccountImport host={engine.hosted} changed={() => void act("state")} /> : null}
      <section>
        <h3>Export</h3>
        <div class="buttons">
          <button onClick={exportCode}>Generate build code</button>
          <CopyButton label="Copy code" text={exportCode} />
          <CopyButton
            label="Copy link"
            text={async () => {
              const url = `${location.origin}${location.pathname}#build=${encodeURIComponent(await exportCode())}`;
              history.replaceState(null, "", url);
              return url;
            }}
          />
          <button onClick={downloadXml}>Download .xml</button>
        </div>
        {code ? <textarea rows={4} readOnly value={code} /> : null}
      </section>
      <section>
        <h3>Builds saved in this browser</h3>
        <div class="buttons">
          <input type="text" aria-label="Name" value={name} onInput={(e) => setName((e.target as HTMLInputElement).value)} />
          <button onClick={() => void saveHere()}>Save current build</button>
        </div>
        {saved.length ? null : <Empty>None yet.</Empty>}
        <ul class="saved">
          {saved.map((s) => (
            <li key={s.name}>
              <button
                onClick={() =>
                  leaving(async () => {
                    await load({ code: s.code }, s.name);
                    done();
                  })
                }
              >
                {s.name}
              </button>
              <span class="date">{new Date(s.saved).toLocaleString()}</span>
              <button
                class="small"
                onClick={() => {
                  const list = saved.filter((x) => x !== s);
                  setSaved(list);
                  writeSaved(list);
                }}
              >
                delete
              </button>
            </li>
          ))}
        </ul>
      </section>
      {asking ? <ConfirmDialog {...asking} onClose={() => setAsking(null)} /> : null}
    </div>
  );
}
