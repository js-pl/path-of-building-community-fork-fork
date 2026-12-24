// The Options dialog, laid out like upstream's Options popup
// (main:OpenOptionsPopup): sections under a header, each option a label
// right-aligned before its control, Save and Cancel below. Its one section
// so far is the build history's git settings (crates/settings), shown
// only when the app is served by the host, which keeps the history.

import { useEffect, useState } from "preact/hooks";
import { engine } from "../app";
import { Dialog } from "./Dialog";

type HistorySettings = {
  file: string;
  enabled: boolean;
  git: string;
  gitConfig: string;
  // The repository the versions are pushed to; empty for none
  backup: string;
  // What git the settings give: its path and version, "off", or why none
  found: { ok?: string; error?: string };
  // Whether the running host keeps a history
  active: boolean;
};

export function OptionsDialog({ onClose }: { onClose: () => void }) {
  const host = engine.hosted;
  const [saved, setSaved] = useState<HistorySettings | null>(null);
  const [enabled, setEnabled] = useState(true);
  const [git, setGit] = useState("");
  const [gitConfig, setGitConfig] = useState("");
  const [backup, setBackup] = useState("");
  // How trying the address above went; `null` while it isn't known
  const [tried, setTried] = useState<{ error: string | null } | "running" | null>(null);
  const [error, setError] = useState<string | null>(null);

  const show = (s: HistorySettings) => {
    setSaved(s);
    setEnabled(s.enabled);
    setGit(s.git);
    setGitConfig(s.gitConfig);
    setBackup(s.backup);
  };
  useEffect(() => {
    host?.host<HistorySettings>("settings").then(show, (e) => setError(String(e.message ?? e)));
  }, []);
  useEffect(() => host?.onEvent((e) => e.event === "backupTry" && setTried({ error: e.error })), []);
  const tryBackup = () => {
    setTried("running");
    host!.host("tryBackup", { remote: backup }).catch((e) => setTried({ error: String(e.message ?? e) }));
  };
  const save = async () => {
    try {
      show(await host!.host<HistorySettings>("setSettings", { enabled, git, gitConfig, backup }));
      setError(null);
      onClose();
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    }
  };

  const changed = saved && (saved.enabled !== enabled || saved.git !== git || saved.gitConfig !== gitConfig || saved.backup !== backup);
  return (
    <Dialog title="Options" class="options" onClose={onClose}>
      {host ? (
        <section>
          <div class="options-section">Build history</div>
          <label class="option-row">
            <span>Keep a history:</span>
            <input type="checkbox" checked={enabled} onChange={(e) => setEnabled((e.target as HTMLInputElement).checked)} />
          </label>
          <label class="option-row">
            <span>Git program:</span>
            <input type="text" value={git} placeholder="found on the PATH" onInput={(e) => setGit((e.target as HTMLInputElement).value)} />
          </label>
          <label class="option-row">
            <span>Git config file:</span>
            <input
              type="text"
              value={gitConfig}
              placeholder="your global gitconfig"
              onInput={(e) => setGitConfig((e.target as HTMLInputElement).value)}
            />
          </label>
          {saved ? (
            <p class="muted option-note">
              {saved.found.error ? <span class="error">Git can't be used: {saved.found.error}. </span> : <>Git: {saved.found.ok}. </>}
              {saved.active ? "The host keeps a history now." : "The host keeps no history now."} Changes to these take effect when the
              host starts again. Saved in <code>{saved.file}</code>.
            </p>
          ) : null}
          <label class="option-row">
            <span>Back up to:</span>
            <input
              type="text"
              value={backup}
              placeholder="nowhere"
              onInput={(e) => {
                setBackup((e.target as HTMLInputElement).value);
                setTried(null);
              }}
            />
          </label>
          <p class="muted option-note">
            A private git repository of yours, such as <code>https://github.com/you/builds.git</code>, or the full path of a folder with one.
            All your builds' versions are pushed there a few minutes after a change, never forced. Git logs in as you set it up; no password
            is kept here.
          </p>
          <div class="option-note">
            <button onClick={tryBackup} disabled={!backup.trim() || tried === "running" || !saved?.active}>
              Test the backup
            </button>{" "}
            <span role="status">
              {tried === "running" ? "Asking… git may open a window to log in." : tried && !tried.error ? "It works: builds can be pushed there." : ""}
            </span>
            {tried && tried !== "running" && tried.error ? <pre class="error backup-error">{tried.error}</pre> : null}
          </div>
        </section>
      ) : (
        <p class="muted">No options here yet.</p>
      )}
      {error ? <p class="error">{error}</p> : null}
      <div class="buttons options-buttons">
        {host ? (
          <button onClick={save} disabled={!changed}>
            Save
          </button>
        ) : null}
        <button onClick={onClose}>Cancel</button>
      </div>
    </Dialog>
  );
}
