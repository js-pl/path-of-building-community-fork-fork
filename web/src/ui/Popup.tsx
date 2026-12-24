import type { MinionStats, Popup } from "../engine/types";
import type { TabProps } from "../app";
import { ColorText } from "./ColorText";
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

export function PopupView({
  popup,
  act,
}: {
  popup: Popup;
  act: TabProps["act"];
}) {
  return (
    <div class="modal-back">
      <div class="modal">
        <h3>
          <ColorText text={popup.title ?? ""} />
        </h3>
        {popup.lines.map((l, i) => (
          <p key={i}>
            <ColorText text={l} />
          </p>
        ))}
        {popup.controls.map((c) => (
          <ControlView
            key={c.path}
            path={c.path!}
            c={c}
            set={(path, change) => act("control", { path, ...change })}
          />
        ))}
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
          {popup.buttons.some((b) => b.name === "close") ? null : (
            <button onClick={() => act("closePopup")}>
              {popup.buttons.length === 0 ? "Close" : "Cancel"}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
