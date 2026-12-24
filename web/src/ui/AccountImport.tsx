// Importing a character of the user's Path of Exile account, on the host
// only: it logs in at GGG in the user's own browser and keeps the access in
// memory (crates/online/src/login.rs). This page never sees it.

import { useEffect, useState } from "preact/hooks";
import { engine } from "../app";
import { type CharacterOptions, characterDefaults } from "../engine/characterImport";
import type { HostTransport } from "../engine/client";
import { CharacterOptionsForm } from "./CharacterImport";
import { ConfirmDialog } from "./Dialog";
import { Empty } from "./load";

type Login = {
  // Whether there are a client id and a contact in the Options
  available: boolean;
  pending: boolean;
  loggedIn: boolean;
  account: string | null;
  error: string | null;
  notice: string;
};
type Character = { name: string; class: string; league: string | null; level: number };

const message = (e: unknown) => String(e instanceof Error ? e.message : e);

export function AccountImport({ host, changed }: { host: HostTransport; changed: () => void }) {
  const [login, setLogin] = useState<Login | null>(null);
  // Where to log in, once a login was begun
  const [url, setUrl] = useState<string | null>(null);
  const [characters, setCharacters] = useState<Character[] | null>(null);
  const [name, setName] = useState("");
  const [options, setOptions] = useState<CharacterOptions>(characterDefaults);
  const [note, setNote] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let gone = false;
    const look = () =>
      host.host<Login>("loginState").then(
        (l) => {
          if (gone) return;
          setLogin(l);
          if (!l.pending) setUrl(null);
          if (!l.loggedIn) setCharacters(null);
        },
        (e) => !gone && setError(message(e)),
      );
    void look();
    const end = host.onEvent((e) => e.event === "login" && void look());
    return () => {
      gone = true;
      end();
    };
  }, []);

  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      await f();
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };
  const list = () =>
    run(async () => {
      const r = await host.host<{ characters: Character[] }>("characters");
      setCharacters(r.characters);
      setName(r.characters[0]?.name ?? "");
    });
  const importIt = () =>
    run(async () => {
      const r = await host.host<{ skipped?: string[] }>("importCharacter", { name, options });
      const left = r.skipped?.length ? ` Left out, as PoB does not know them: ${r.skipped.join(", ")}.` : "";
      setNote(`Imported ${name}.${left}`);
      changed();
    });

  if (!login) return error ? <p class="error">{error}</p> : null;
  return (
    <section class="account-import">
      <h3>Import from your account</h3>
      {!login.available ? (
        <p>
          Importing a character from your Path of Exile account needs an application registered with Grinding Gear Games, and GGG isn't taking new
          ones now. If you have one of your own, a public client, put its client id and your contact in the Options. Without one, import a
          character's JSON or a build's code or link above.
        </p>
      ) : login.loggedIn ? (
        <>
          <p role="status">Logged in{login.account ? ` as ${login.account}` : ""}.</p>
          {characters?.length === 0 ? <Empty>This account has no characters.</Empty> : null}
          {characters?.length ? <CharacterOptionsForm value={options} set={setOptions} intoNew={false} /> : null}
          <div class="buttons">
            {characters?.length ? (
              <>
                <select aria-label="Character" value={name} disabled={busy} onChange={(e) => setName((e.target as HTMLSelectElement).value)}>
                  {characters.map((c) => (
                    <option key={c.name} value={c.name}>
                      {`${c.name}: level ${c.level} ${c.class}${c.league ? `, ${c.league}` : ""}`}
                    </option>
                  ))}
                </select>
                <button onClick={() => setAsking(true)} disabled={busy || !name || !(options.tree || options.items)}>
                  Import to this build
                </button>
              </>
            ) : null}
            <button onClick={list} disabled={busy}>
              {busy ? "Asking GGG…" : characters ? "Look again" : "Show my characters"}
            </button>
            <button onClick={() => void run(async () => void (await host.host("logOut")))}>Log out</button>
          </div>
          <p class="muted">
            The login is kept in memory only, until you log out or the host stops. You can also revoke it on your Path of Exile profile, under
            applications.
          </p>
        </>
      ) : (
        <>
          <p>
            You log in at pathofexile.com, not here, and allow this app to see your account's name and characters. GGG warns there that it can't
            tell which app is asking, as for every app on a computer.
          </p>
          <div class="buttons">
            {url ? (
              <a href={url} target="_blank" rel="noopener noreferrer">
                Continue at pathofexile.com
              </a>
            ) : (
              <button disabled={busy} onClick={() => void run(async () => setUrl((await host.host<{ url: string }>("login")).url))}>
                {login.pending ? "Go on logging in" : "Log in"}
              </button>
            )}
            {login.pending ? <button onClick={() => void run(async () => void (await host.host("logOut")))}>Cancel</button> : null}
          </div>
          {login.pending ? <p role="status">Waiting for you to log in…</p> : null}
          {login.error ? <p class="error">{login.error}</p> : null}
        </>
      )}
      {error ? <p class="error">{error}</p> : null}
      {note ? <p role="status">{note}</p> : null}
      <p class="muted">{login.notice}</p>
      {asking ? (
        <ConfirmDialog
          title="Character Import"
          text={
            engine.hosted?.history
              ? `This puts ${name} into this build with the options chosen. The build as it is now is kept in its history.`
              : `This puts ${name} into this build with the options chosen.`
          }
          choices={[{ label: "Import", danger: !engine.hosted?.history, run: () => void importIt() }]}
          onClose={() => setAsking(false)}
        />
      ) : null}
    </section>
  );
}
