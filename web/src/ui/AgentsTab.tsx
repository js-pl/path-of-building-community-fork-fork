// On the host only: the agents connected now, each closed or its token
// revoked at once; the searches they run, with what each has found so far
// and a cancel (the agent then gets the best found); and the agent directories with their builds: open one
// to look at it, keep one (it moves, with its history, among your
// builds), or clean a directory up (it moves to the builds' trash/, which
// only you empty). See docs/agent.md, "Agent directories".

import { useEffect, useState } from "preact/hooks";
import type { TabProps } from "../app";
import { engine } from "../app";
import { ConfirmDialog } from "./Dialog";

type Connection = {
  id: number;
  kind: string;
  connection: string;
  client?: string | null;
  agent_directory: string;
  builds: string[];
  token?: string | null;
  // Started with `pob agent --no-container`
  unsandboxed?: boolean;
  since: number;
  calls: number;
};
// A search job (`front`, `dominating`, `respec`) on the host
type Job = {
  id: string;
  verb: string;
  build: string;
  by: string;
  running: boolean;
  status: string;
  seconds: number;
  budget_seconds: number;
  evaluations: number;
  phase?: string;
  best_so_far?: { changes?: string; change?: string[] };
};
// Finished searches shown below the running ones
const FINISHED = 5;
// A directory cleaned up, in the builds directory's trash
type Trashed = { dir: string; builds: string[]; size: number };
type Dir = { dir: string; size: number; builds: { name: string; build: string; size: number }[] };

function size(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1 << 20) return `${(n / 1024).toFixed(0)} kB`;
  return `${(n / (1 << 20)).toFixed(1)} MB`;
}

// What became of the directories cleaned up
type Cleaned = { cleaned: { dir: string; warning?: string | null }[]; failed: { dir: string; error: string }[]; in_use: string[] };
function cleanedText(r: Cleaned): string {
  const names = (l: { dir: string }[]) => l.map((c) => c.dir).join(", ");
  return [
    r.cleaned.length ? `${names(r.cleaned)} moved to the trash.` : "",
    ...r.cleaned.filter((c) => c.warning).map((c) => `${c.dir}: its last changes are in its files but not in its history (${c.warning}).`),
    ...r.failed.map((f) => `${f.dir} not moved: ${f.error}.`),
    r.in_use.length ? `${r.in_use.join(", ")} left alone, as the agent is connected.` : "",
  ]
    .filter(Boolean)
    .join(" ") || "Nothing to clean up.";
}

export function AgentsTab({ act, rev }: TabProps) {
  const host = engine.hosted!;
  const [connections, setConnections] = useState<Connection[]>([]);
  const [dirs, setDirs] = useState<Dir[]>([]);
  const [trash, setTrash] = useState<Trashed[]>([]);
  const [note, setNote] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  // The directory asked about before it is cleaned up; "" for all
  const [cleaning, setCleaning] = useState<string | null>(null);
  const [jobs, setJobs] = useState<Job[]>([]);

  // Looked at every second while one runs
  useEffect(() => {
    let stop = false;
    let t: ReturnType<typeof setTimeout>;
    const look = async () => {
      const list = await host.host<{ jobs: Job[] }>("jobs").then((r) => r.jobs, () => null);
      if (stop) return;
      if (list) setJobs(list);
      t = setTimeout(look, list?.some((j) => j.running) ? 1000 : 3000);
    };
    void look();
    return () => {
      stop = true;
      clearTimeout(t);
    };
  }, [tick]);

  // Connections come and go without changing the build: looked at again
  // every few seconds
  useEffect(() => {
    const t = setInterval(() => setTick((x) => x + 1), 5000);
    return () => clearInterval(t);
  }, []);
  useEffect(() => {
    host.host<{ connections: Connection[] }>("connections").then((r) => setConnections(r.connections), () => undefined);
    host.host<{ dirs: Dir[]; trash: Trashed[] }>("agents").then((r) => {
      setDirs(r.dirs);
      setTrash(r.trash);
    }, () => undefined);
  }, [rev, tick]);

  const run = async (what: string, args: Record<string, unknown>, done: (r: any) => string) => {
    try {
      const r = await host.host(what, args);
      setNote(done(r));
      await act("state");
      setTick((x) => x + 1);
    } catch (e) {
      setNote(String(e instanceof Error ? e.message : e));
    }
  };

  return (
    <div class="history-tab agents-tab">
      {note ? <p class="muted">{note}</p> : null}
      <section>
        <h3>Connected agents</h3>
        {connections.length ? (
          <table class="versions">
            <tbody>
              {connections.map((c) => (
                <tr key={c.id}>
                  <td>
                    <span class="source source-agent">{c.connection}</span>
                  </td>
                  <td class="label">
                    {c.client ?? c.kind}
                    {c.unsandboxed ? (
                      <span class="mark-unsandboxed" title="Started with pob agent --no-container: it runs as you, with your files">
                        unsandboxed
                      </span>
                    ) : null}
                    <span class="muted">
                      {" "}
                      · {c.kind === "http" ? "HTTP, token " + c.token : "this machine"} · builds: {c.builds.length ? c.builds.join(", ") : "none"} · own
                      directory {c.agent_directory} · {c.calls} calls since {new Date(c.since * 1000).toLocaleTimeString()}
                    </span>
                  </td>
                  <td>
                    <button onClick={() => run("disconnect", { id: c.id }, () => `${c.connection} disconnected.`)}>Disconnect</button>
                  </td>
                  <td>
                    {c.token ? (
                      <button
                        class="danger"
                        onClick={() => run("revoke", { token: c.token }, (r) => `Token ${c.token} revoked; ${r.closed} connection(s) closed.`)}
                      >
                        Revoke token
                      </button>
                    ) : null}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <p class="muted">
            No agent is connected. <code>pob agents install</code> adds PoB to Claude Code or Codex on this machine; <code>pob agents token</code> makes a
            token for MCP over HTTP.
          </p>
        )}
      </section>
      {jobs.length ? (
        <section>
          <h3>Searches</h3>
          <table class="versions jobs">
            <tbody>
              {[...jobs.filter((j) => j.running), ...jobs.filter((j) => !j.running).slice(0, FINISHED)].map((j) => (
                <tr key={j.id}>
                  <td>
                    <span class="source source-agent">{j.by}</span>
                  </td>
                  <td class="label">
                    {j.verb} on {j.build}
                    <span class="muted">
                      {" "}
                      · {j.running && j.status === "running" ? j.phase : j.status} · {j.evaluations} evaluations · {Math.round(j.seconds)} s
                      {j.running ? ` of ${Math.round(j.budget_seconds)} s` : ""}
                    </span>
                    {j.running ? <progress max={j.budget_seconds} value={Math.min(j.seconds, j.budget_seconds)} aria-label={`${j.verb}: time used`} /> : null}
                    {j.running && j.best_so_far?.changes ? (
                      <div class="muted">
                        Best so far: {j.best_so_far.changes}
                        {j.best_so_far.change?.length ? ` (${j.best_so_far.change.join(", ")})` : ""}
                      </div>
                    ) : null}
                  </td>
                  <td>
                    {j.running ? (
                      <button
                        disabled={j.status === "cancelling"}
                        title="The agent gets the best found so far"
                        onClick={() => run("cancel_job", { job: j.id }, (r) => (r.cancelled ? `Cancelled ${j.verb}.` : `${j.verb} had finished already.`))}
                      >
                        Cancel
                      </button>
                    ) : null}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      ) : null}
      <section>
        <h3>Agent directories</h3>
        <p class="muted">Builds the agents made for themselves. Keep one to make it yours; clean up what you don't need.</p>
        {dirs.length ? (
          <>
            {dirs.map((d) => (
              <div key={d.dir} class="agent-dir">
                <div class="toolbar">
                  <strong>{d.dir}</strong>
                  <span class="muted">{size(d.size)}</span>
                  <span class="spacer" />
                  <button onClick={() => setCleaning(d.dir)}>Clean up</button>
                </div>
                <table class="versions">
                  <tbody>
                    {d.builds.map((b) => (
                      <tr key={b.build}>
                        <td class="label">{b.name}</td>
                        <td class="muted">{size(b.size)}</td>
                        <td>
                          <button onClick={() => run("open", { build: b.build }, () => `Showing ${b.build}.`)}>Open</button>
                        </td>
                        <td>
                          <button onClick={() => run("keep", { build: b.build }, (r) => `Kept as ${r.build}.` + (r.warning ? ` Its last changes are in its file but not in its history (${r.warning}).` : ""))}>Keep</button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ))}
            <div class="buttons">
              <button class="danger" onClick={() => setCleaning("")}>
                Clean up all
              </button>
            </div>
          </>
        ) : (
          <p class="muted">No agent directories.</p>
        )}
      </section>
      {trash.length ? (
        <section>
          <h3>Trash</h3>
          <p class="muted">
            {size(trash.reduce((n, t) => n + t.size, 0))} in the builds directory's <code>trash</code>. PoB never empties it: delete it there yourself.
          </p>
          <table class="versions trash">
            <tbody>
              {trash.map((t) => (
                <tr key={t.dir}>
                  <td class="label">
                    {t.dir}
                    <span class="muted"> · {t.builds.length ? t.builds.join(", ") : "no builds"}</span>
                  </td>
                  <td class="muted">{size(t.size)}</td>
                  <td>
                    <button onClick={() => run("putBack", { name: t.dir }, (r) => `${r.dir} is an agent directory again.`)}>Put back</button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      ) : null}
      {cleaning !== null ? (
        <ConfirmDialog
          title="Clean up"
          text={`Move ${cleaning || "every agent directory but those of connected agents"} to the trash? Only you empty the trash, so nothing is lost.`}
          choices={[
            {
              label: "Move to the trash",
              run: () => void run("clean", cleaning ? { dir: cleaning } : {}, cleanedText),
            },
          ]}
          onClose={() => setCleaning(null)}
        />
      ) : null}
    </div>
  );
}
