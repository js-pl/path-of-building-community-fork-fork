// A weighted search for a better item for a slot, as a link to the official
// trade site that the user opens there: upstream's "Trade for these items"
// without a login. The app itself sends the site nothing (its API is not for
// other programs), so leagues are typed, not listed.

import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { engine } from "../app";
import type { ItemSlot, TradeLink, TradeOptions } from "../engine/types";
import { Dialog } from "./Dialog";
import { CopyButton } from "./load";

// What was chosen last, kept in this browser
const STORE = "pob-trade";

type Weight = { stat: string; weight: string };

type Saved = {
  league: string;
  realm: string;
  listed: string;
  weights: Weight[];
  corrupted: boolean;
  mirrored: boolean;
  scourge: boolean;
  talisman: boolean;
  eldritch: string;
  maxPrice: string;
  currency: string;
  maxLevel: string;
};

const DEFAULTS: Saved = {
  league: "Standard",
  realm: "pc",
  listed: "securable",
  weights: [],
  corrupted: true,
  mirrored: true,
  scourge: true,
  talisman: false,
  eldritch: "none",
  maxPrice: "",
  currency: "",
  maxLevel: "",
};

function readSaved(): Saved {
  try {
    return { ...DEFAULTS, ...JSON.parse(localStorage.getItem(STORE) ?? "{}") };
  } catch {
    return DEFAULTS;
  }
}

const LEAGUES = ["Standard", "Hardcore", "Ruthless", "Hardcore Ruthless"];
const ELDRITCH = ["Body Armour", "Helmet", "Gloves", "Boots"];
const UNIQUES = { megalomaniac: "Megalomaniac", watchers_eye: "Watcher's Eye" };

const isJewel = (slot: string) => slot.includes("Jewel");
const isAbyssal = (slot: string) => slot.includes("Abyssal");

type Props = { slots: ItemSlot[]; first?: string; onClose: () => void };

export function TradeDialog({ slots, first, onClose }: Props) {
  const shown = useMemo(() => slots.filter((s) => s.shown), [slots]);
  const sockets = shown.filter((s) => s.nodeId !== undefined);
  const [options, setOptions] = useState<TradeOptions | null>(null);
  const [saved, setSaved] = useState(readSaved);
  // A slot's name, or one of UNIQUES
  const [target, setTarget] = useState(first ?? shown[0]?.name ?? "megalomaniac");
  const [socket, setSocket] = useState(sockets[0]?.name ?? "");
  const [jewel, setJewel] = useState("base");
  const [count, setCount] = useState({ sockets: "", links: "" });
  const [allMods, setAllMods] = useState(false);
  const [link, setLink] = useState<TradeLink | "running" | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    engine.call<TradeOptions>("tradeOptions").then(setOptions, (e) => setError(String(e.message ?? e)));
  }, []);
  const weights = saved.weights.length ? saved.weights : (options?.statWeights ?? []).map((w) => ({ stat: w.stat, weight: String(w.weight) }));

  // Any change makes the link shown an old one
  const fresh = () => {
    setLink(null);
    setError(null);
  };
  const change = (part: Partial<Saved>) => {
    fresh();
    const next = { ...saved, ...part };
    setSaved(next);
    try {
      localStorage.setItem(STORE, JSON.stringify(next));
    } catch {
      // Not remembered, then
    }
  };
  const pick = <T,>(set: (v: T) => void) => (v: T) => {
    fresh();
    set(v);
  };

  const special = target in UNIQUES ? (target as keyof typeof UNIQUES) : undefined;
  const has = {
    socket: special === "watchers_eye",
    mirrored: !special,
    // Upstream asks in the leagues that have them
    scourge: !special && !isJewel(target) && ["Standard", "Hardcore"].includes(saved.league.trim()),
    talisman: target === "Amulet",
    eldritch: ELDRITCH.includes(target),
    jewel: !special && isJewel(target) && !isAbyssal(target),
    sockets: !special && !isJewel(target) && !target.includes("Flask"),
    links: !special && !/Jewel|Flask|Belt|Ring|Amulet/.test(target),
  };
  const num = (s: string) => (s.trim() ? Number(s) : undefined);
  const make = async () => {
    setError(null);
    setLink("running");
    try {
      setLink(
        await engine.call<TradeLink>("tradeLink", {
          slot: special === "megalomaniac" ? undefined : has.socket ? socket : target,
          special,
          league: saved.league,
          realm: saved.realm,
          listed: saved.listed,
          statWeights: weights.map((w) => ({ stat: w.stat, weight: Number(w.weight) || 0 })),
          corrupted: saved.corrupted,
          mirrored: has.mirrored ? saved.mirrored : undefined,
          scourge: has.scourge && saved.scourge,
          talisman: has.talisman && saved.talisman,
          eldritch: has.eldritch ? saved.eldritch : undefined,
          jewel: has.jewel ? jewel : undefined,
          sockets: has.sockets ? num(count.sockets) : undefined,
          links: has.links ? num(count.links) : undefined,
          allWatchersEyeMods: has.socket && allMods,
          maxPrice: num(saved.maxPrice),
          currency: saved.currency || undefined,
          maxLevel: num(saved.maxLevel),
        }),
      );
    } catch (e) {
      setLink(null);
      setError(String(e instanceof Error ? e.message : e).replace(/^tradeLink: /, ""));
    }
  };
  const setWeight = (i: number, part: Partial<Weight>) => change({ weights: weights.map((w, k) => (k === i ? { ...w, ...part } : w)) });

  const select = (value: string, set: (v: string) => void, list: { id: string; label: string }[], label?: string) => (
    <select value={value} aria-label={label} onChange={(e) => set(e.currentTarget.value)}>
      {list.map((o) => (
        <option key={o.id} value={o.id}>
          {o.label}
        </option>
      ))}
    </select>
  );
  const check = (value: boolean, set: (v: boolean) => void) => <input type="checkbox" checked={value} onChange={(e) => set(e.currentTarget.checked)} />;
  const number = (value: string, set: (v: string) => void, max: number, label?: string) => (
    <input type="number" min={1} max={max} value={value} aria-label={label} placeholder="any" onInput={(e) => set(e.currentTarget.value)} />
  );

  return (
    <Dialog title="Trade for these items" class="options trade" keep onClose={onClose}>
      <p class="muted">
        Makes a link to a weighted search on the official trade site, for an item better than the one in the slot. Open it there to search.
      </p>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void make();
        }}
      >
        <label class="option-row">
          <span>Slot:</span>
          <select value={target} onChange={(e) => pick(setTarget)(e.currentTarget.value)}>
            {shown.map((s) => (
              <option key={s.name} value={s.name}>
                {s.label}
              </option>
            ))}
            <optgroup label="Uniques">
              <option value="megalomaniac">{UNIQUES.megalomaniac}</option>
              {sockets.length ? <option value="watchers_eye">{UNIQUES.watchers_eye}</option> : null}
            </optgroup>
          </select>
        </label>
        {has.socket ? (
          <label class="option-row">
            <span>Jewel socket:</span>
            {select(socket, pick(setSocket), sockets.map((s) => ({ id: s.name, label: s.label })))}
          </label>
        ) : null}
        <label class="option-row">
          <span>League:</span>
          <input type="text" required maxLength={100} list="trade-leagues" value={saved.league} onInput={(e) => change({ league: e.currentTarget.value })} />
          <datalist id="trade-leagues">
            {LEAGUES.map((l) => (
              <option key={l} value={l} />
            ))}
          </datalist>
        </label>
        <label class="option-row">
          <span>Realm:</span>
          {select(saved.realm, (realm) => change({ realm }), options?.realms ?? [])}
        </label>
        <label class="option-row">
          <span>Listed:</span>
          {select(saved.listed, (listed) => change({ listed }), options?.listed ?? [])}
        </label>

        <div class="options-section">Search weights</div>
        {weights.map((w, i) => (
          <div class="trade-weight" key={i}>
            <select value={w.stat} aria-label="Stat" onChange={(e) => setWeight(i, { stat: e.currentTarget.value })}>
              {options?.stats.map((s) => (
                <option key={s.stat} value={s.stat}>
                  {s.label}
                </option>
              ))}
            </select>
            <input type="number" step="any" required aria-label="Weight" value={w.weight} onInput={(e) => setWeight(i, { weight: e.currentTarget.value })} />
            <button type="button" class="small" aria-label="Remove this stat" disabled={weights.length < 2} onClick={() => change({ weights: weights.filter((_, k) => k !== i) })}>
              ×
            </button>
          </div>
        ))}
        <div class="buttons">
          <button type="button" disabled={!options || weights.length >= 20} onClick={() => change({ weights: [...weights, { stat: "Life", weight: "1" }] })}>
            Add a stat
          </button>
          <button type="button" disabled={!saved.weights.length} onClick={() => change({ weights: [] })}>
            Reset
          </button>
        </div>

        <div class="options-section">Query options</div>
        {special !== "megalomaniac" ? (
          <label class="option-row" title="Weighs corruption implicits too. A search holds only so many stats, so others may be left out for them.">
            <span>Corrupted mods:</span>
            {check(saved.corrupted, (corrupted) => change({ corrupted }))}
          </label>
        ) : null}
        {has.mirrored ? (
          <label class="option-row">
            <span>Mirrored items:</span>
            {check(saved.mirrored, (mirrored) => change({ mirrored }))}
          </label>
        ) : null}
        {has.scourge ? (
          <label class="option-row">
            <span>Scourge mods:</span>
            {check(saved.scourge, (scourge) => change({ scourge }))}
          </label>
        ) : null}
        {has.talisman ? (
          <label class="option-row">
            <span>Talisman mods:</span>
            {check(saved.talisman, (talisman) => change({ talisman }))}
          </label>
        ) : null}
        {has.eldritch ? (
          <label class="option-row">
            <span>Eldritch mods:</span>
            {select(saved.eldritch, (eldritch) => change({ eldritch }), [
              { id: "none", label: "Not weighed" },
              { id: "regular", label: "Regular" },
              { id: "presence", label: "Regular and presence" },
            ])}
          </label>
        ) : null}
        {has.jewel ? (
          <label class="option-row">
            <span>Jewel type:</span>
            {select(jewel, pick(setJewel), [
              { id: "base", label: "Base" },
              { id: "abyss", label: "Abyss" },
            ])}
          </label>
        ) : null}
        {has.socket ? (
          <label class="option-row" title="Adds the mods of your auras that no weight could be calculated for, at weight 0">
            <span>Include all Watcher's Eye mods:</span>
            {check(allMods, pick(setAllMods))}
          </label>
        ) : null}
        <div class="option-row">
          <span>Max price:</span>
          <div class="trade-price">
            {number(saved.maxPrice, (maxPrice) => change({ maxPrice }), 1000000, "Max price")}
            {select(saved.currency, (currency) => change({ currency }), [{ id: "", label: "Chaos Orb Equivalent" }, ...(options?.currencies ?? [])], "Currency")}
          </div>
        </div>
        <label class="option-row">
          <span>Max level:</span>
          {number(saved.maxLevel, (maxLevel) => change({ maxLevel }), 100)}
        </label>
        {has.sockets ? (
          <label class="option-row">
            <span># of sockets:</span>
            {number(count.sockets, (v) => pick(setCount)({ ...count, sockets: v }), 6)}
          </label>
        ) : null}
        {has.links ? (
          <label class="option-row">
            <span># of links:</span>
            {number(count.links, (v) => pick(setCount)({ ...count, links: v }), 6)}
          </label>
        ) : null}

        <div class="buttons options-buttons">
          <button disabled={!options || link === "running"}>Make the link</button>
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
      </form>
      <div role="status">
        {link === "running" ? (
          <p class="muted">
            <span class="spinner" /> Calculating mod weights…
          </p>
        ) : null}
      </div>
      {error ? (
        <p class="error" role="alert">
          {error}
        </p>
      ) : null}
      {link && link !== "running" ? <Result link={link} /> : null}
    </Dialog>
  );
}

function Result({ link }: { link: TradeLink }) {
  // Below the options, which can fill the dialog
  const el = useRef<HTMLElement>(null);
  useEffect(() => el.current?.scrollIntoView({ block: "nearest" }), [link]);
  return (
    <section class="trade-link" ref={el}>
      <div class="buttons options-buttons">
        <a href={link.url} target="_blank" rel="noopener noreferrer">
          Open the search on pathofexile.com
        </a>
        <CopyButton label="Copy link" text={() => link.url} />
      </div>
      <p class="muted">
        The weights are estimates: each mod alone, on a blank rare. Copy a listing's item text there and paste it on the Items tab for its exact
        numbers.
        {link.leftOut.length ? ` A search holds only so much, so ${link.leftOut.length} stats that add less are left out.` : ""}
      </p>
      <details>
        <summary>
          {link.stats.length} stats, a weighted sum of {link.minWeight.toFixed(1)} or more
        </summary>
        <table>
          <tbody>
            {link.stats.map((s) => (
              <tr key={s.tradeId}>
                <td>{s.line}</td>
                <td class="muted">{s.weight.toFixed(2)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </details>
    </section>
  );
}
