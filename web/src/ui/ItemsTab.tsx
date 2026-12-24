// Items tab: the build's slots and items, and upstream's item editor (the
// "display item") with its own controls: variants, crafted affixes, quality,
// influences, catalysts, cluster jewels, enchants, anoints and corruption.
// Items come from their text, upstream's crafting base picker, or upstream's
// unique, rare and viscera templates.

import { Fragment } from "preact";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { hoverable, reportContext } from "./context";
import type { TabProps } from "../app";
import { engine } from "../app";
import { sinceNow } from "../engine/edits";
import type { DisplayItem, Item, Items, TooltipLine } from "../engine/types";
import { ColorText } from "./ColorText";
import { ControlView } from "./Control";
import { listKeys, rowTab } from "./keys";
import { Answer, Select } from "./Field";
import { CopyButton, Empty, Loading, useLoad } from "./load";
import { TooltipView, useTips } from "./Tooltip";
import { TradeDialog } from "./TradeDialog";
import { isNotPorted } from "../engine/client";
import { NotPorted, notPortedTitle } from "./NotPorted";

type Template = { name: string; type: string; base?: string; raw: string };

// The databases `itemDb` lists
const databases = [
  { kind: "unique", label: "Uniques...", name: "uniques" },
  { kind: "rare", label: "Rare templates...", name: "rare templates" },
  { kind: "viscera", label: "Viscera...", name: "viscera" },
];

// The Wickerman's limbs: the first of their slots gets a heading
const firstLimb = "Head";

// Rows of the unique and rare lists shown at once
const DB_SHOWN = 200;

const rarityColor: Record<string, string> = {
  NORMAL: "#c8c8c8",
  MAGIC: "#8888ff",
  RARE: "#ffff77",
  UNIQUE: "#af6025",
  RELIC: "#60c060",
};

export function ItemsTab({ act, rev, setControl }: TabProps) {
  const loaded = useLoad(() => engine.call<Items>("items"), [rev]);
  const items = loaded.data;
  const [selected, setSelected] = useState<number | null>(null);
  const [tip, setTip] = useState<TooltipLine[] | null>(null);
  const [text, setText] = useState("");
  const tips = useTips(rev);
  const [display, setDisplay] = useState<DisplayItem | null>(null);
  const [db, setDb] = useState<{ kind: string; list: Template[] | null } | null>(null);
  const [dbSearch, setDbSearch] = useState("");
  const [trade, setTrade] = useState(false);

  useEffect(() => reportContext({ selection: selected === null ? null : { item: selected } }), [selected]);
  useEffect(() => {
    if (selected === null) return setTip(null);
    engine
      .call<{ lines: TooltipLine[] }>("itemTooltip", { id: selected })
      .then((t) => setTip(t.lines))
      .catch(() => setTip(null));
  }, [selected, rev]);

  useEffect(() => {
    const current = sinceNow();
    engine
      .call<DisplayItem>("displayItem")
      .catch(() => null)
      .then((d) => current() && setDisplay(d));
  }, [rev]);

  // An opened list is for searching
  const dbInput = useRef<HTMLInputElement>(null);
  useEffect(() => dbInput.current?.focus(), [db?.kind]);

  const itemTip = (id: number, slot?: string) => () => engine.call<{ lines: TooltipLine[] }>("itemTooltip", { id, slot }).then((t) => t.lines);

  const byId = useMemo(() => new Map((items?.items ?? []).map((i) => [i.id, i])), [items]);

  if (!items) return <Loading what="items" from={loaded} />;

  const openDb = async (kind: string) => {
    if (db?.kind === kind) return setDb(null);
    try {
      setDb({ kind, list: await engine.call<Template[]>("itemDb", { kind }) });
    } catch (e) {
      if (!isNotPorted(e)) throw e;
      setDb({ kind, list: null });
    }
  };
  const dbName = databases.find((x) => x.kind === db?.kind)?.name;
  // An unallocated socket keeps its jewel, but does not equip it
  const equipped = new Set(items.slots.filter((s) => s.shown || s.nodeId === undefined).map((s) => s.item));
  const q = dbSearch.trim().toLowerCase();
  const dbList = db?.list ? db.list.filter((t) => !q || t.name.toLowerCase().includes(q) || (t.base ?? "").toLowerCase().includes(q)).slice(0, DB_SHOWN) : [];

  return (
    <Answer.Provider value={items}>
      <div class="items-tab">
        <div class="slots">
          <button class="trade-button" title="A link to a search on the official trade site for better items for this build" onClick={() => setTrade(true)}>
            Trade for these items
          </button>
          {items.itemSets.length > 1 ? (
            <Select aria-label="Item set" value={String(items.activeItemSet)} onPick={(v) => act("selectItemSet", { id: Number(v) })}>
              {items.itemSets.map((s) => (
                <option key={s.id} value={String(s.id)}>
                  {s.title}
                </option>
              ))}
            </Select>
          ) : null}
          <table>
            <tbody>
              {items.slots
                .filter((s) => s.shown)
                .map((s) => (
                  <Fragment key={s.name}>
                    {s.name === firstLimb ? (
                      <tr>
                        <th colSpan={2}>Wickerman:</th>
                      </tr>
                    ) : null}
                    <tr {...(s.item ? { ...hoverable({ slot: s.name }), ...tips.on(`${s.name}:${s.item}`, itemTip(s.item, s.name)) } : {})}>
                      <th>{s.label}</th>
                      <td>
                        <Select
                          aria-label={s.label}
                          value={String(s.item ?? 0)}
                          style={{ color: rarityColor[byId.get(s.item ?? 0)?.rarity ?? ""] }}
                          onPick={(v) => act("equipItem", { slot: s.name, id: Number(v) })}
                          onFocus={() => s.item && setSelected(s.item)}
                        >
                          <option value="0" style={{ color: "var(--muted)" }}>
                            None
                          </option>
                          {s.candidates.map((id) => (
                            <option key={id} value={String(id)} style={{ color: rarityColor[byId.get(id)?.rarity ?? ""] }}>
                              {byId.get(id)?.name ?? id}
                              {id !== s.item && equipped.has(id) ? " (equipped)" : ""}
                            </option>
                          ))}
                        </Select>
                      </td>
                    </tr>
                  </Fragment>
                ))}
            </tbody>
          </table>
        </div>
        <div class="item-list">
          <h3>All items</h3>
          <ul onKeyDown={listKeys}>
            {items.items.map((i, n) => (
              <li key={i.id} class={selected === i.id ? "selected" : ""} {...hoverable({ item: i.id })}>
                <button
                  class="row"
                  aria-pressed={selected === i.id}
                  tabIndex={rowTab(n, items.items.findIndex((x) => x.id === selected))}
                  onClick={() => setSelected(i.id)}
                  style={{ color: rarityColor[i.rarity] }}
                  {...(selected === i.id ? {} : tips.on(`${i.id}`, itemTip(i.id)))}
                >
                  {i.name}
                </button>
              </li>
            ))}
          </ul>
          {items.items.length ? null : <Empty>No items yet. Craft one, take a unique, or paste one copied in game.</Empty>}
          {selected !== null && byId.get(selected) ? (
            <ItemActions
              item={byId.get(selected)!}
              onEdit={(it) => act("setDisplayItem", { id: it.id })}
              onDelete={async (it) => {
                await act("deleteItem", { id: it.id });
                setSelected(null);
              }}
            />
          ) : null}
          {tip ? <TooltipView lines={tip} /> : null}
        </div>
        <div class="item-editor">
          <div class="buttons">
            <button onClick={() => act("craftItem")} disabled={!engine.ported("craftItem")} title={engine.ported("craftItem") ? undefined : notPortedTitle}>
              Craft item...
            </button>
            {databases.map(({ kind, label }) => (
              <button key={kind} onClick={() => openDb(kind)} disabled={!engine.ported("itemDb")} title={engine.ported("itemDb") ? undefined : notPortedTitle}>
                {label}
              </button>
            ))}
          </div>
          {db && !db.list ? <NotPorted what={dbName ?? db.kind} /> : null}
          {db?.list ? (
            <div class="item-db">
              <input type="search" data-search ref={dbInput} placeholder={`Search ${dbName}`} value={dbSearch} onInput={(e) => setDbSearch((e.target as HTMLInputElement).value)} />
              <ul onKeyDown={listKeys}>
                {dbList.map((t, i) => (
                  <li key={i}>
                    <button
                      class="row"
                      tabIndex={rowTab(i, 0)}
                      {...tips.on(t.raw, () => engine.call<{ lines: TooltipLine[] }>("previewItem", { text: t.raw }).then((p) => p.lines))}
                      onClick={async () => {
                        setDb(null);
                        await act("setDisplayItem", { text: t.raw });
                      }}
                    >
                      <ColorText text={t.name} /> <span class="base">{t.base}</span>
                    </button>
                  </li>
                ))}
              </ul>
              {dbList.length ? null : <Empty>Nothing matches “{dbSearch}”.</Empty>}
              {dbList.length === DB_SHOWN ? <Empty>The first {DB_SHOWN}; search to narrow them down.</Empty> : null}
            </div>
          ) : null}
          {display?.item ? (
            <div class="display-item">
              <h3>{display.existing ? "Editing item" : "New item"}</h3>
              <div class="buttons">
                <button onClick={() => act("saveDisplayItem")}>{display.existing ? "Save changes" : "Add to build"}</button>
                <CopyButton label="Copy text" text={() => display.item!.raw} />
                <button onClick={() => act("setDisplayItem")}>Close</button>
              </div>
              <div class="display-controls">
                <Answer.Provider value={display}>
                  {(display.controls ?? []).map((c) => (
                    <ControlView key={c.path} path={c.path!} c={c} set={setControl} />
                  ))}
                </Answer.Provider>
              </div>
              {display.lines ? <TooltipView lines={display.lines} /> : null}
            </div>
          ) : (
            <>
              <p>Paste an item copied in game (Ctrl+C), or write one.</p>
              <textarea rows={12} aria-label="Item text" value={text} onInput={(e) => setText((e.target as HTMLTextAreaElement).value)} />
              <div class="buttons">
                <button
                  disabled={!text.trim()}
                  onClick={async () => {
                    await act("setDisplayItem", { text });
                    setText("");
                  }}
                >
                  Open in editor
                </button>
              </div>
            </>
          )}
        </div>
        {trade ? <TradeDialog slots={items.slots} first={items.slots.find((s) => s.shown && s.item && s.item === selected)?.name} onClose={() => setTrade(false)} /> : null}
        {tips.view}
      </div>
    </Answer.Provider>
  );
}

function ItemActions({ item, onEdit, onDelete }: { item: Item; onEdit: (i: Item) => void; onDelete: (i: Item) => void }) {
  return (
    <div class="buttons">
      <button onClick={() => onEdit(item)}>Edit</button>
      <CopyButton label="Copy" text={() => item.raw} />
      <button onClick={() => onDelete(item)}>Delete</button>
    </div>
  );
}
