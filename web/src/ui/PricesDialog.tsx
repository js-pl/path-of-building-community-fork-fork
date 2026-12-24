// Currency prices, on the host only: what the game's currency exchange
// traded in the last hour GGG tells of, by league (crates/online). Off
// until turned on in the Options.

import { useEffect, useState } from "preact/hooks";
import { engine } from "../app";
import { Dialog } from "./Dialog";
import { Empty } from "./load";

type Rate = {
  name: string;
  chaos: number | null;
  divine: number | null;
  lowest?: number;
  highest?: number;
  traded: number;
  // The hours the price is of, more than one where few traded
  hours: number;
  thin: boolean;
  // GGG's id, for want of a name
  unnamed?: boolean;
};
type Prices =
  | { on: false }
  | {
      on: true;
      league?: string;
      leagues: string[];
      age?: string;
      stale?: boolean;
      fetching: boolean;
      error: string | null;
      notice: string;
      rates: Rate[];
    };

const number = (n: number | null | undefined) => (n == null ? "" : n.toLocaleString("en", { maximumSignificantDigits: 4 }));

export function PricesDialog({ onClose, onOptions }: { onClose: () => void; onOptions: () => void }) {
  const host = engine.hosted!;
  const [prices, setPrices] = useState<Prices | null>(null);
  const [league, setLeague] = useState<string | undefined>(undefined);
  const [search, setSearch] = useState("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let stale = false;
    const look = () =>
      host.host<Prices>("prices", { league }).then(
        (p) => {
          if (stale) return;
          setPrices(p);
          setError(null);
        },
        (e) => !stale && setError(String(e instanceof Error ? e.message : e)),
      );
    void look();
    // Newer ones came
    const end = host.onEvent((e) => e.event === "prices" && void look());
    return () => {
      stale = true;
      end();
    };
  }, [league]);

  const p = prices?.on ? prices : null;
  const wanted = search.trim().toLowerCase();
  const shown = p?.rates.filter((r) => r.name.toLowerCase().includes(wanted)) ?? [];
  return (
    <Dialog title="Currency prices" class="prices" onClose={onClose}>
      {prices && !prices.on ? (
        <>
          <p>
            Prices of currency and other stackable items, as traded on the game's own currency exchange, come from GGG's public API. They are
            off: nothing is asked for until you turn them on.
          </p>
          <div class="buttons">
            <button onClick={onOptions}>Open the Options</button>
          </div>
        </>
      ) : null}
      {p ? (
        <>
          <div class="prices-head">
            <select aria-label="League" value={p.league} onChange={(e) => setLeague((e.target as HTMLSelectElement).value)}>
              {p.leagues.map((l) => (
                <option key={l} value={l}>
                  {l}
                </option>
              ))}
            </select>
            <input type="search" aria-label="Search" placeholder="Search" value={search} onInput={(e) => setSearch((e.target as HTMLInputElement).value)} />
          </div>
          <p class="muted" role="status">
            {p.age ? <span class={p.stale ? "error" : ""}>{p.age} old. </span> : null}
            {p.fetching ? "Asking GGG for newer prices… " : null}
            {p.error ? <span class="error">The last request brought none: {p.error}. </span> : null}
          </p>
          {shown.length ? (
            <div class="table-scroll prices-table">
              <table>
                <thead>
                  <tr>
                    <th>Currency</th>
                    <th>Chaos</th>
                    <th>Divine</th>
                    <th>Traded</th>
                  </tr>
                </thead>
                <tbody>
                  {shown.map((r, i) => (
                    <tr key={i} class={r.thin ? "thin" : ""}>
                      <td title={r.unnamed ? "Path of Building has no name for this: GGG's id" : undefined}>{r.name}</td>
                      <td title={r.lowest == null ? undefined : `Between ${number(r.lowest)} and ${number(r.highest)} chaos`}>{number(r.chaos)}</td>
                      <td>{number(r.divine)}</td>
                      <td title={r.hours > 1 ? `In ${r.hours} hours, as few were traded` : "In the last hour"}>
                        {r.thin ? "few: " : ""}
                        {r.traded.toLocaleString("en")}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : p.fetching ? null : (
            <Empty>{p.rates.length ? "Nothing by that name is traded here." : "No prices yet."}</Empty>
          )}
          <p class="muted">
            Averages by volume of what the currency exchange traded, which GGG gives by the hour once it is over. Where few were traded, a price
            says little. There are no prices of ordinary items here. {p.notice}
          </p>
        </>
      ) : null}
      {error ? <p class="error">{error}</p> : null}
      <div class="buttons">
        <button onClick={onClose}>Close</button>
      </div>
    </Dialog>
  );
}
