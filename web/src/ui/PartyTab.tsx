// Party tab: upstream's own controls for party members' auras, curses,
// warcries, links and enemy conditions, and importing them from a build code
import type { TabProps } from "../app";
import { engine } from "../app";
import type { Control } from "../engine/types";
import { ControlView } from "./Control";
import { Answer } from "./Field";
import { Loading, useLoad } from "./load";

export function PartyTab({ rev, setControl }: TabProps) {
  const loaded = useLoad(() => engine.call<{ controls: Control[] }>("party"), [rev]);
  if (!loaded.data) return <Loading what="the party" from={loaded} />;
  return (
    <Answer.Provider value={loaded.data}>
      <div class="party-tab">
        {loaded.data.controls.map((c) => (
          <ControlView key={c.path} path={c.path!} c={c} set={setControl} />
        ))}
      </div>
    </Answer.Provider>
  );
}
