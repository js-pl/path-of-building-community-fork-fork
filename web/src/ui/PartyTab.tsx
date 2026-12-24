// Party tab: upstream's own controls for party members' auras, curses,
// warcries, links and enemy conditions, and importing them from a build code
// or the link of one
import { Fragment } from "preact";
import { useState } from "preact/hooks";
import type { TabProps } from "../app";
import { engine } from "../app";
import { type BuildLink, buildLink, CannotDownload, downloadBuild } from "../engine/buildSites";
import type { Control } from "../engine/types";
import { BuildLinkNote } from "./BuildLinkNote";
import { ControlView, type SetControl } from "./Control";
import { Answer } from "./Field";
import { Loading, useLoad } from "./load";

const CODE = "party.importCodeIn";
const GO = "party.importCodeGo";

export function PartyTab({ rev, act, setControl }: TabProps) {
  const [failed, setFailed] = useState<{ link?: BuildLink; error?: string } | null>(null);
  const loaded = useLoad(() => engine.call<{ controls: Control[] }>("party"), [rev]);
  if (!loaded.data) return <Loading what="the party" from={loaded} />;
  // Import downloads a link's code first: the engine has no network
  const set: SetControl = (path, change) => {
    if (path === CODE) setFailed(null);
    const text = loaded.data?.controls.find((c) => c.path === CODE)?.text;
    const link = path === GO && change.click ? buildLink(text ?? "") : null;
    if (!link) return setControl(path, change);
    setFailed(null);
    void downloadBuild(link, !!engine.hosted)
      .then(async (code) => {
        await act("control", { path: CODE, text: code });
        setControl(GO, { click: true });
      })
      .catch((e) => setFailed(e instanceof CannotDownload ? { link: e.link } : { error: String(e instanceof Error ? e.message : e) }));
  };
  return (
    <Answer.Provider value={loaded.data}>
      <div class="party-tab">
        {loaded.data.controls.map((c) => (
          <Fragment key={c.path}>
            <ControlView path={c.path!} c={c} set={set} />
            {c.path === GO && failed?.link ? <BuildLinkNote link={failed.link} /> : null}
            {c.path === GO && failed?.error ? (
              <span class="error" role="alert">
                {failed.error}
              </span>
            ) : null}
          </Fragment>
        ))}
      </div>
    </Answer.Provider>
  );
}
