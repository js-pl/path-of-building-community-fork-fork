// Bring over: a whole part of the loadout compared with replaces the open
// loadout's, as one step. What each would change, of other loadouts too, is
// the engine's to say (`bringOverPlan`).

import { useRef, useState } from "preact/hooks";
import type { TabProps } from "../app";
import { engine } from "../app";
import type { BringOverPlan } from "../engine/types";
import { Dialog } from "./Dialog";
import { Loading, useLoad } from "./load";

const parts: Record<string, string> = {
  tree: "Tree, with its class and jewels",
  gear: "Gear",
  gems: "Gems",
  config: "Config",
};

export function BringOver({ act, rev, from }: TabProps & { from: string }) {
  const [open, setOpen] = useState(false);
  // The part last brought over, until the build changes again
  const [done, setDone] = useState<{ text: string; rev?: number } | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  if (done && done.rev === undefined) done.rev = rev;
  const bring = async (part: string, text: string) => {
    setOpen(false);
    setDone(null);
    // Answered with anything, it was done
    if ((await act("bringOver", { from, part })) !== undefined) setDone({ text });
  };
  const undo = async () => {
    await act("undo");
    setDone(null);
    button.current?.focus();
  };
  return (
    <>
      <button ref={button} onClick={() => setOpen(true)}>
        Bring over...
      </button>
      {done && done.rev === rev ? (
        <span class="brought" role="status">
          {done.text} brought over. <button onClick={() => void undo()}>Undo</button>
        </span>
      ) : null}
      {open ? <Plan from={from} rev={rev} bring={bring} onClose={() => setOpen(false)} /> : null}
    </>
  );
}

function Plan({ from, rev, bring, onClose }: { from: string; rev: number; bring: (part: string, text: string) => void; onClose: () => void }) {
  const loaded = useLoad(() => engine.call<BringOverPlan>("bringOverPlan", { from }), [rev, from]);
  const plan = loaded.data;
  return (
    <Dialog title="Bring over" onClose={onClose}>
      {plan ? (
        <>
          <p>
            Replaces a whole part of <b class="mine">{plan.to}</b> with a copy of the one of <b class="theirs">{plan.from}</b>.
          </p>
          <ul class="bring-over">
            {plan.parts.map((p) => (
              <li key={p.part}>
                <div>
                  <b>{parts[p.part]}</b>
                  {p.notes.map((n) => (
                    <div key={n} class="muted">
                      {n}
                    </div>
                  ))}
                </div>
                <button disabled={!p.can} aria-label={`Bring over the ${p.part}`} onClick={() => bring(p.part, parts[p.part].split(",")[0])}>
                  Bring over
                </button>
              </li>
            ))}
          </ul>
        </>
      ) : (
        <Loading what="the loadouts" from={loaded} />
      )}
      <div class="buttons">
        <button onClick={onClose}>Cancel</button>
      </div>
    </Dialog>
  );
}
