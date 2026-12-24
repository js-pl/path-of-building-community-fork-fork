// Config tab: upstream's options, shown when upstream shows them
import { useState } from "preact/hooks";
import type { TabProps } from "../app";
import { engine } from "../app";
import type { Config } from "../engine/types";
import { ColorText, stripColors } from "./ColorText";
import { ControlView } from "./Control";
import { controlTip } from "./ControlTip";
import { reportContext } from "./context";
import { Answer, Select } from "./Field";
import { Empty, Loading, useLoad } from "./load";

export function ConfigTab({ rev, act, setControl }: TabProps) {
  const loaded = useLoad(() => engine.call<Config>("config"), [rev]);
  const config = loaded.data;
  const [search, setSearch] = useState("");
  if (!config) return <Loading what="options" from={loaded} />;
  const q = search.trim().toLowerCase();
  const none = q && !config.sections.some((s) => s.vars.some((v) => v.shown && stripColors(v.label ?? "").toLowerCase().includes(q)));
  return (
    <Answer.Provider value={config}>
      <div class="config-tab">
        <div class="toolbar">
          {config.configSets.length > 1 ? (
            <Select aria-label="Config set" value={String(config.activeConfigSet)} onPick={(v) => act("selectConfigSet", { id: Number(v) })}>
              {config.configSets.map((s) => (
                <option key={s.id} value={String(s.id)}>
                  {s.title}
                </option>
              ))}
            </Select>
          ) : null}
          <input type="search" data-search aria-label="Search options" placeholder="Search options" value={search} onInput={(e) => setSearch((e.target as HTMLInputElement).value)} />
        </div>
        {none ? <Empty>No option matches “{search.trim()}”.</Empty> : null}
        <div class="config-grid">
          {config.sections.map((sec) => {
            const vars = q ? sec.vars.filter((v) => stripColors(v.label ?? "").toLowerCase().includes(q)) : sec.vars;
            if (!vars.some((v) => v.shown)) return null;
            return (
              <section key={sec.label} class="config-section">
                <h3>
                  <ColorText text={sec.label} />
                </h3>
                {vars.map((v) => {
                  // The option used last is the selection; a click doesn't
                  // focus every control in every browser, a change tells too
                  const select = () => reportContext({ selection: { option: v.var } });
                  return (
                    <div key={v.var} class="config-option" onFocusIn={select} onChange={select}>
                      <ControlView path={`config.${v.var}`} c={v} set={setControl} tip={controlTip(`config.${v.var}`, v.sel)} rev={rev} />
                    </div>
                  );
                })}
              </section>
            );
          })}
        </div>
      </div>
    </Answer.Provider>
  );
}
