import type { Control, MinionStats, Popup, State } from "../engine/types";
import type { TabProps } from "../app";
import { engine } from "../app";
import { ColorText, stripColors } from "./ColorText";
import { Dialog } from "./Dialog";
import { Answer } from "./Field";
import { ControlView } from "./Control";

const MINION_STATS: [keyof MinionStats, string][] = [
  ["life", "Life"],
  ["energyShield", "Energy Shield"],
  ["armour", "Armour"],
  ["evasion", "Evasion"],
  ["block", "Block"],
  ["resists", "Resists"],
  ["movementSpeed", "Movement Speed"],
];

function MinionStatsView({ minion }: { minion: MinionStats }) {
  return (
    <div class="minion-stats">
      <h4>
        <ColorText text={minion.name} />
      </h4>
      <dl>
        {MINION_STATS.map(([key, label]) => (
          <div key={key}>
            <dt>{label}</dt>
            <dd>
              <ColorText text={String(minion[key])} />
            </dd>
          </div>
        ))}
      </dl>
    </div>
  );
}

// The controls, with buttons and check boxes that follow each other in one row
function inRows(controls: Control[]): Control[][] {
  const rows: Control[][] = [];
  for (const c of controls) {
    const last = rows[rows.length - 1];
    const small = c.class === "ButtonControl" || c.class === "CheckBoxControl";
    if (small && last?.[0].class === c.class) last.push(c);
    else rows.push([c]);
  }
  return rows;
}

// Names and searches, whose buttons and lists follow every letter typed
const LIVE = /\.(edit|searchText)$/;

export function PopupView({
  popup,
  act,
}: {
  popup: Popup;
  act: TabProps["act"];
}) {
  // Enter in a name saves, as in upstream, unless the engine refuses the name
  const save = async (path: string, text: string) => {
    await act("control", { path, text });
    const now = await engine.call<State>("state");
    if (now.popups[0]?.title === popup.title && now.popups[0].buttons.some((b) => b.name === "save" && b.enabled)) await act("popupButton", { name: "save" });
  };
  return (
    <Dialog title={stripColors(popup.title ?? "")} heading={<ColorText text={popup.title ?? ""} />} keep onClose={() => act("closePopup")}>
      {popup.lines.map((l, i) => (
        <p key={i}>
          <ColorText text={l} />
        </p>
      ))}
      <Answer.Provider value={popup}>
        {inRows(popup.controls).map((row) => (
          <div key={row[0].path} class={row.length > 1 ? "buttons control-row" : undefined}>
            {row.map((c) => (
              <ControlView
                key={c.path}
                path={c.path!}
                c={c}
                set={(path, change) => act("control", { path, ...change })}
                live={LIVE.test(c.path!)}
                onEnter={popup.buttons.some((b) => b.name === "save") ? save : undefined}
              />
            ))}
          </div>
        ))}
      </Answer.Provider>
      {popup.minion ? <MinionStatsView minion={popup.minion} /> : null}
      <div class="buttons">
        {popup.buttons.map((b) => (
          <button
            key={b.name}
            disabled={!b.enabled}
            onClick={() => act("popupButton", { name: b.name })}
          >
            <ColorText text={b.label} />
          </button>
        ))}
        {/* Upstream's unnamed buttons (Cancel) and Escape close the popup;
            while it is open the engine takes no other tab's input */}
        {popup.buttons.some((b) => b.name === "close" || b.name === "cancel") ? null : (
          <button onClick={() => act("closePopup")}>
            {popup.buttons.length === 0 ? "Close" : "Cancel"}
          </button>
        )}
      </div>
    </Dialog>
  );
}
