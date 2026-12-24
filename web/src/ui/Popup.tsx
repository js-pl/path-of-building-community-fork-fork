import type { Popup } from "../engine/types";
import type { TabProps } from "../app";
import { ColorText, stripColors } from "./ColorText";
import { Dialog } from "./Dialog";
import { Answer } from "./Field";
import { ControlView } from "./Control";

export function PopupView({
  popup,
  act,
}: {
  popup: Popup;
  act: TabProps["act"];
}) {
  return (
    <Dialog title={stripColors(popup.title ?? "")} heading={<ColorText text={popup.title ?? ""} />} keep onClose={() => act("closePopup")}>
      {popup.lines.map((l, i) => (
        <p key={i}>
          <ColorText text={l} />
        </p>
      ))}
      <Answer.Provider value={popup}>
        {popup.controls.map((c) => (
          <ControlView
            key={c.path}
            path={c.path!}
            c={c}
            set={(path, change) => act("control", { path, ...change })}
          />
        ))}
      </Answer.Provider>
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
    </Dialog>
  );
}
