// On the host only: the build's undo list, each step with who made it
// (you, or which agent), and its history, the build's git log, with a
// restore per version, of the build or of one loadout (a restore is a new
// version, so it can be undone too). See docs/agent.md, "Live sync" and "Build history".

import { useEffect, useRef, useState } from "preact/hooks";
import type { TabProps } from "../app";
import { engine } from "../app";
import { ConfirmDialog, Dialog } from "./Dialog";
import { Empty, Loading } from "./load";

type Steps = {
  version: number;
  name: string;
  // What `undo` takes back, newest first
  steps: { label: string; source: string }[];
  // What `redo` applies again, next first; any new change clears it
  redo: { label: string; source: string }[];
  // Every change since the host opened the build, newest first
  changes: { version: number; name: string; label: string; source: string; commit?: string | null }[];
};
type Version = {
  version: string;
  time: number;
  label: string;
  source: string;
  // The steps of your edits committed together
  steps: string[];
  // What you named it
  name: string | null;
  trailers: [string, string][];
};
// `error` says why the history fails, if it does; `more`: older versions
// than these
type History = {
  enabled: boolean;
  // Where the build was last pushed to and why the next push failed;
  // `null` without a backup
  backup: { time: number | null; version: string | null; branch: string | null; error: string | null } | null;
  pending: boolean;
  error?: string | null;
  versions: Version[];
  more: boolean;
};

const PAGE = 100;

// The page now shown after the first one was asked for again: the older
// versions loaded stay below it
function refreshed(old: History | null, first: History): History {
  const last = first.versions[first.versions.length - 1];
  const at = last && old ? old.versions.findIndex((v) => v.version === last.version) : -1;
  if (!old || at < 0) return first;
  const older = old.versions.slice(at + 1);
  return { ...first, versions: [...first.versions, ...older], more: older.length ? old.more : first.more };
}

// A version's stat changes its label doesn't say already
function changed(v: Version): string {
  return v.trailers
    .filter(([k]) => k !== "Loadout")
    .map(([k, x]) => `${k.replace(/-/g, " ")} ${x}`)
    .filter((t) => !v.label.includes(t))
    .join(", ");
}

// The loadouts a version changed
const loadoutsOf = (v: Version) => v.trailers.filter(([k]) => k === "Loadout").map(([, name]) => name);

// `user` is you; `agent claude-code` is that agent's connection
export function sourceLabel(source: string): string {
  if (source === "user") return "you";
  if (source.startsWith("agent ")) return source.slice(6);
  if (source === "outside") return "outside PoB";
  return source;
}

function SourceBadge({ source }: { source: string }) {
  const kind = source === "user" ? "user" : source.startsWith("agent ") ? "agent" : "other";
  return <span class={`source source-${kind}`}>{sourceLabel(source)}</span>;
}

// The build's version, in the top bar: the last commit in its history and
// how many of your edits came after it
export function VersionName(_: { rev: number }) {
  const host = engine.hosted!;
  const [, again] = useState(0);
  useEffect(() => host.onEvent(() => again((n) => n + 1)), []);
  const name = host.versionName;
  // Before the first commit it is only a count
  if (!/^[0-9a-f]{10}/.test(name)) return null;
  // The word after the dot is only for agents: it tells the host's runs apart
  const shown = name.split(".")[0];
  const waiting = shown.split("+")[1];
  const title = waiting
    ? `Version ${shown}: ${waiting} ${waiting === "1" ? "change" : "changes"} after the last one in the history`
    : `Version ${shown}, in the build's history`;
  return (
    <code class="version-name" title={title}>
      {shown}
    </code>
  );
}

function when(t: number): string {
  return new Date(t * 1000).toLocaleString();
}

// When the build was last backed up, and why it isn't now
function BackupLine({ backup }: { backup: NonNullable<History["backup"]> }) {
  const last = backup.time ? (
    <>
      Last backed up {when(backup.time)}, version <code>{backup.version!.slice(0, 10)}</code> in branch <code>{backup.branch}</code>.
    </>
  ) : (
    "Not backed up yet."
  );
  if (!backup.error) return <p class="muted">{last}</p>;
  return (
    <div class="history-fails" role="alert">
      <p>
        <strong>The backup fails.</strong> Your versions are kept here; the backup is tried again on its own. {last}
      </p>
      <pre class="error">{backup.error}</pre>
    </div>
  );
}

// Names a version ("before the respec"); empty takes the name away
function NameDialog({ version, onName, onClose }: { version: Version; onName: (name: string) => void; onClose: () => void }) {
  const [name, setName] = useState(version.name ?? "");
  return (
    <Dialog title="Name this version" onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          onClose();
          onName(name);
        }}
      >
        <p class="muted">{version.label}</p>
        <input aria-label="Name" value={name} maxLength={64} autoFocus placeholder="Before the respec" onInput={(e) => setName((e.target as HTMLInputElement).value)} />
        <div class="buttons">
          <button type="submit">Save</button>
          <button type="button" onClick={onClose}>
            Cancel
          </button>
        </div>
      </form>
    </Dialog>
  );
}

export function HistoryTab({ act, rev, openTab }: TabProps) {
  const host = engine.hosted!;
  const [steps, setSteps] = useState<Steps | null>(null);
  const [history, setHistory] = useState<History | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Your edits were committed: the same build, a new version in the list
  const [commits, setCommits] = useState(0);
  useEffect(() => host.onEvent((e) => (e.event === "commit" || e.event === "backup") && e.build === host.build && setCommits((n) => n + 1)), []);

  useEffect(() => {
    host.host<Steps>("steps").then(setSteps, (e) => setError(String(e.message ?? e)));
    look();
  }, [rev, commits]);

  // Only the versions with a name; `null`: all are shown
  const [named, setNamed] = useState<Version[] | null>(null);
  // Only the versions that changed this loadout; "": all are shown
  const [loadout, setLoadout] = useState("");
  // The build's loadouts, for the choice
  const [loadouts, setLoadouts] = useState<string[]>([]);
  // The filter an answer is for: one that comes late is for another list
  const wanted = useRef("");
  const failed = (e: unknown) => setError(String(e instanceof Error ? e.message : e));
  function look() {
    const of = wanted.current;
    host
      .host<History>("history", { n: PAGE, ...(of ? { loadout: of } : {}) })
      .then((h) => wanted.current === of && setHistory((old) => refreshed(old, h)), failed);
    engine.call<{ list: { name: string }[] }>("loadouts").then((l) => setLoadouts(l.list.map((x) => x.name)), failed);
  }
  const showLoadout = (name: string) => {
    wanted.current = name;
    setLoadout(name);
    setNamed(null);
    setHistory((h) => h && { ...h, versions: [], more: false });
    look();
  };
  const showNamed = (on: boolean) => {
    if (!on) return setNamed(null);
    host.host<History>("history", { named: true }).then((h) => setNamed(h.versions), failed);
  };
  const showMore = () => {
    const last = history!.versions[history!.versions.length - 1].version;
    host.host<History>("history", { n: PAGE, before: last, ...(loadout ? { loadout } : {}) }).then(
      (page) =>
        wanted.current === loadout &&
        setHistory((h) =>
          h && h.versions[h.versions.length - 1]?.version === last ? { ...h, versions: [...h.versions, ...page.versions], more: page.more } : h,
        ),
      failed,
    );
  };
  const [naming, setNaming] = useState<Version | null>(null);
  const setName = async (v: Version, name: string) => {
    try {
      await host.host("nameVersion", { version: v.version, name });
      setError(null);
      const given = (x: Version) => (x.version === v.version ? { ...x, name: name.trim() || null } : x);
      setHistory((h) => h && { ...h, versions: h.versions.map(given) });
      setNamed((n) => n && n.map(given).filter((x) => x.name));
    } catch (e) {
      failed(e);
    }
  };
  // Beside the build in the Compare tab; the build stays as it is
  const compare = async (v: Version) => {
    try {
      await host.host("compareVersion", { version: v.version, label: `${v.version.slice(0, 10)} ${v.name ?? v.label}` });
      await act("state");
      openTab("Compare");
    } catch (e) {
      failed(e);
    }
  };

  const [asked, setAsked] = useState<Version | null>(null);
  // What a restore left as it was
  const [note, setNote] = useState<string | null>(null);
  const [renew, setRenew] = useState(false);
  const newHistory = async () => {
    try {
      const r = await host.host<{ old: string | null }>("newHistory");
      setError(null);
      setStarted(r.old);
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    }
    // Another history: nothing of the old one stays
    setHistory(null);
    showLoadout("");
  };
  // Where the history before a new one went
  const [started, setStarted] = useState<string | null>(null);

  // The build as it was, or one loadout of it
  const restore = async (v: Version, only?: string) => {
    try {
      const r = await host.host<{ unchanged?: boolean; kept?: string[] }>("restore", { version: v.version, ...(only ? { loadout: only } : {}) });
      const kept = r.kept?.length ? `Not restored, as other loadouts use the same: ${r.kept.join(", ")}.` : null;
      const same = only ? `“${only}” is as it was in that version: nothing changed.` : "That version is the build as it is now: nothing changed.";
      setError(null);
      setNote([r.unchanged ? same : null, kept].filter(Boolean).join(" ") || null);
      await act("state");
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    }
  };

  // Also those that are gone, whose versions can still bring them back
  const choice = [...new Set([...loadouts, ...(loadout ? [loadout] : []), ...(history?.versions ?? []).flatMap(loadoutsOf)])];
  return (
    <div class="history-tab">
      {error ? <p class="error">{error}</p> : null}
      {note ? <p role="status">{note}</p> : null}
      <section>
        <h3>Changes</h3>
        <p class="muted">Every change since the host opened the build, newest first, and who made it.</p>
        {!steps ? (
          error ? null : <Loading what="changes" />
        ) : steps.changes.length ? (
          <ol class="steps">
            {steps.changes.map((c) => (
              <li key={c.version}>
                <SourceBadge source={c.source} />
                <span class="label">{c.label}</span>
                <code class="muted">{c.name}</code>
              </li>
            ))}
          </ol>
        ) : (
          <p class="muted">No changes yet.</p>
        )}
        <div class="buttons">
          {steps && steps.steps.length ? (
            <button onClick={() => act("undo")}>
              Undo “{steps.steps[0].label}” <SourceBadge source={steps.steps[0].source} />
            </button>
          ) : (
            <span class="muted">Nothing to undo since the build was opened; restore a version below.</span>
          )}
          {steps && steps.redo.length ? (
            <button onClick={() => act("redo")}>
              Redo “{steps.redo[0].label}” <SourceBadge source={steps.redo[0].source} />
            </button>
          ) : null}
        </div>
      </section>
      <section>
        <h3>History</h3>
        {history?.error ? (
          <div class="history-fails" role="alert">
            <p>
              <strong>The history fails, so new versions aren't kept.</strong> Your edits are still saved in the build's file; agents can't
              change the build until it works again.
            </p>
            <pre class="error">{history.error}</pre>
            <button onClick={() => setRenew(true)}>Start a new history</button>
          </div>
        ) : null}
        {started ? (
          <p class="muted">
            A new history was started. The old one is in <code>{started}</code> in the build's directory.
          </p>
        ) : null}
        {history && !history.enabled ? (
          <p class="muted">The history is off: versions aren't kept. Turn it on in Options.</p>
        ) : (
          <>
            <p class="muted">
              Every version of the build, kept in its git repository. Your edits are committed together after 10 seconds without
              another, when you go on in another area, and before an agent's step.{history?.pending ? " Your latest edits wait to be committed." : ""}
            </p>
            {history?.backup ? <BackupLine backup={history.backup} /> : null}
            {history && !history.error && !history.versions.length && !loadout ? <Empty>No versions yet: the first is kept with your first edit.</Empty> : null}
            {choice.length > 1 || loadout ? (
              <label class="check">
                Changes to{" "}
                <select value={loadout} onChange={(e) => showLoadout((e.target as HTMLSelectElement).value)}>
                  <option value="">all of the build</option>
                  {choice.map((l) => (
                    <option key={l} value={l}>
                      {l}
                    </option>
                  ))}
                </select>
              </label>
            ) : null}
            {history?.versions.length && !loadout ? (
              <label class="check">
                <input type="checkbox" checked={named !== null} onChange={(e) => showNamed((e.target as HTMLInputElement).checked)} /> Only named versions
              </label>
            ) : null}
            {named && !named.length ? <Empty>No version has a name yet.</Empty> : null}
            <table class="versions">
              <tbody>
                {(named ?? history?.versions ?? []).map((v) => {
                  const current = !loadout && v.version === history?.versions[0]?.version && !history?.pending;
                  const of = choice.length > 1 ? loadoutsOf(v) : [];
                  const stats = changed(v);
                  return (
                    <tr key={v.version}>
                      <td class="muted">{when(v.time)}</td>
                      <td>
                        <SourceBadge source={v.source} />
                      </td>
                      <td class="label">
                        {v.name ? <strong class="given-name">{v.name}</strong> : null}
                        {of.map((l) => (
                          <span key={l} class="source loadout">
                            {l}
                          </span>
                        ))}
                        {v.steps.length ? (
                          <details>
                            <summary>
                              {v.label}
                              {stats ? <span class="muted"> · {stats}</span> : null}
                            </summary>
                            <ol>
                              {v.steps.map((s, i) => (
                                <li key={i}>{s}</li>
                              ))}
                            </ol>
                          </details>
                        ) : (
                          <>
                            {v.label}
                            {stats ? <span class="muted"> · {stats}</span> : null}
                          </>
                        )}
                      </td>
                      <td>
                        <code>{v.version.slice(0, 10)}</code>
                      </td>
                      <td class="actions">
                        <button class="ghost" onClick={() => setNaming(v)}>
                          {v.name ? "Rename" : "Name"}
                        </button>
                        {current ? (
                          <span class="muted">current</span>
                        ) : (
                          <>
                            <button class="ghost" title="Show this version beside the build as it is now" onClick={() => void compare(v)}>
                              Compare
                            </button>
                            <button onClick={() => setAsked(v)}>Restore</button>
                          </>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            {!named && history?.more ? <button onClick={showMore}>Show more</button> : null}
          </>
        )}
      </section>
      {renew ? (
        <ConfirmDialog
          title="Start a new history"
          text="This sets the build's git repository aside under another name, without deleting anything, and starts a new one with the build as it is now. The versions before are then only in the old one, for a git tool to repair or read."
          choices={[{ label: "Start a new history", run: () => void newHistory() }]}
          onClose={() => setRenew(false)}
        />
      ) : null}
      {naming ? <NameDialog version={naming} onName={(n) => void setName(naming, n)} onClose={() => setNaming(null)} /> : null}
      {asked ? (
        <ConfirmDialog
          title="Restore"
          text={`Restore the build as it was at "${asked.label}"? This adds a new version; nothing is lost.`}
          choices={[
            ...(loadout ? [loadout] : choice.length > 1 ? loadoutsOf(asked) : []).map((l) => ({ label: `Only “${l}”`, run: () => void restore(asked, l) })),
            { label: loadout || (choice.length > 1 && loadoutsOf(asked).length) ? "The whole build" : "Restore", run: () => void restore(asked) },
          ]}
          onClose={() => setAsked(null)}
        />
      ) : null}
    </div>
  );
}
