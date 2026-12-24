// The Options dialog, laid out like upstream's Options popup
// (main:OpenOptionsPopup): sections under a header, each option a label
// right-aligned before its control, Save and Cancel below. Its sections so
// far are the build history's git settings and what the host may ask GGG's
// API for (crates/settings), shown only when the app is served by the host,
// which does both.

import { useEffect, useState } from "preact/hooks";
import { engine } from "../app";
import { Dialog } from "./Dialog";

type Settings = {
  file: string;
  enabled: boolean;
  git: string;
  gitConfig: string;
  // The repository the versions are pushed to; empty for none
  backup: string;
  // Whether to ask GGG for currency prices, and the contact it wants
  prices: boolean;
  contact: string;
  // The user's own application registered with GGG
  clientId: string;
  // What git the settings give: its path and version, "off", or why none
  found: { ok?: string; error?: string };
  // Whether the running host keeps a history
  active: boolean;
};

export function OptionsDialog({ onClose }: { onClose: () => void }) {
  const host = engine.hosted;
  const [saved, setSaved] = useState<Settings | null>(null);
  const [enabled, setEnabled] = useState(true);
  const [git, setGit] = useState("");
  const [gitConfig, setGitConfig] = useState("");
  const [backup, setBackup] = useState("");
  const [prices, setPrices] = useState(false);
  const [contact, setContact] = useState("");
  const [clientId, setClientId] = useState("");
  // How trying the address above went; `null` while it isn't known
  const [tried, setTried] = useState<{ error: string | null } | "running" | null>(null);
  const [error, setError] = useState<string | null>(null);

  const show = (s: Settings) => {
    setSaved(s);
    setEnabled(s.enabled);
    setGit(s.git);
    setGitConfig(s.gitConfig);
    setBackup(s.backup);
    setPrices(s.prices);
    setContact(s.contact);
    setClientId(s.clientId);
  };
  useEffect(() => {
    host?.host<Settings>("settings").then(show, (e) => setError(String(e.message ?? e)));
  }, []);
  useEffect(() => host?.onEvent((e) => e.event === "backupTry" && setTried({ error: e.error })), []);
  const tryBackup = () => {
    setTried("running");
    host!.host("tryBackup", { remote: backup }).catch((e) => setTried({ error: String(e.message ?? e) }));
  };
  const save = async () => {
    try {
      show(await host!.host<Settings>("setSettings", { enabled, git, gitConfig, backup, prices, contact, clientId }));
      setError(null);
      onClose();
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    }
  };

  const now = { enabled, git, gitConfig, backup, prices, contact, clientId };
  const changed = saved && (Object.keys(now) as (keyof typeof now)[]).some((k) => saved[k] !== now[k]);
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
          <div class="options-section">Online</div>
          <label class="option-row">
            <span>Currency prices:</span>
            <input type="checkbox" checked={prices} onChange={(e) => setPrices((e.target as HTMLInputElement).checked)} />
          </label>
          <label class="option-row">
            <span>Your contact for GGG:</span>
            <input type="text" value={contact} placeholder="an email address or link" onInput={(e) => setContact((e.target as HTMLInputElement).value)} />
          </label>
          <p class="muted option-note">
            Prices come from Grinding Gear Games' public API, asked once an hour at most and only when you or an agent look at them. GGG wants to
            know whom to reach about the requests, so your contact is sent to it with each one; without it nothing is asked for. Agents see the
            prices, never the contact.
          </p>
          <label class="option-row">
            <span>Client id for logging in:</span>
            <input type="text" value={clientId} placeholder="none" onInput={(e) => setClientId((e.target as HTMLInputElement).value)} />
          </label>
          <p class="muted option-note">
            Only for importing characters by logging in: the id of an application you registered with GGG yourself, a public client sent back to{" "}
            <code>http://127.0.0.1:8732/callback</code>. GGG isn't taking new ones now, and another app's id can't be used. Changing it logs you
            out.
          </p>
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
