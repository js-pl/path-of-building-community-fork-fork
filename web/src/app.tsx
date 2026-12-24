import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import { Engine, isNotPorted } from "./engine/client";
import { editSent, sinceNow } from "./engine/edits";
import type { State } from "./engine/types";
import { Sidebar } from "./ui/Sidebar";
import { TreeTab } from "./ui/TreeTab";
import { CalcsTab } from "./ui/CalcsTab";
import { SkillsTab } from "./ui/SkillsTab";
import { ItemsTab } from "./ui/ItemsTab";
import { ConfigTab } from "./ui/ConfigTab";
import { NotesTab } from "./ui/NotesTab";
import { PartyTab } from "./ui/PartyTab";
import { CompareTab } from "./ui/CompareTab";
import { ImportTab, loadFromHash } from "./ui/ImportTab";
import { PopupView } from "./ui/Popup";
import { HistoryTab, VersionName } from "./ui/HistoryTab";
import { AgentsTab } from "./ui/AgentsTab";
import { OptionsDialog } from "./ui/OptionsDialog";
import { PricesDialog } from "./ui/PricesDialog";
import { BuildPicker } from "./ui/BuildPicker";
import { reportContext } from "./ui/context";
import { typing } from "./ui/keys";
import type { SetControl } from "./ui/Control";

export const engine = new Engine();

// The sidebar's controls the state leaves out
const SIDEBAR_MORE = ["build.buildLoadouts", "build.duplicateLoadout", "build.mainSkillMinionLibrary"];

// What every tab gets: the engine, an edit function that refreshes the
// build state afterwards, and a revision that changes after every edit
export type TabProps = {
  act: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T | undefined>;
  setControl: SetControl;
  rev: number;
  state: State;
  openTab: (tab: Tab) => void;
};

const baseTabs = ["Import/Export", "Tree", "Skills", "Items", "Calcs", "Config", "Notes", "Party", "Compare"] as const;
// On the host, the build's undo list and history too
const hostTabs = ["History", "Agents"] as const;
type Tab = (typeof baseTabs)[number] | (typeof hostTabs)[number];
const tabs: readonly Tab[] = engine.hosted ? [...baseTabs, ...hostTabs] : baseTabs;

// Ctrl+I, and Ctrl+1 to 7 from the tree on, as upstream; 8 is Compare
function shortcut(t: Tab): string | undefined {
  const n = (baseTabs as readonly Tab[]).indexOf(t);
  return n < 0 ? undefined : n === 0 ? "Ctrl+I" : `Alt+${n}`;
}

export function App() {
  const [state, setState] = useState<State | null>(null);
  const [error, setError] = useState<string | null>(null);
  // An edit the engine does not have yet: a notice, not an error
  const [notice, setNotice] = useState<string | null>(null);
  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => setNotice(null), 6000);
    return () => clearTimeout(t);
  }, [notice]);
  // The host went away: nothing here works until the page finds it again
  const [gone, setGone] = useState(false);
  // Why the build's history fails, until it works again or is dismissed
  const [unkept, setUnkept] = useState<string | null>(null);
  const [rev, setRev] = useState(0);
  const [tab, setTab] = useState<Tab>("Tree");
  // Reported before the new tab renders, so the tab's own selection
  // follows it
  const pickTab = (t: Tab) => {
    reportContext({ tab: t });
    setTab(t);
  };
  useEffect(() => reportContext({ tab }), []);
  // The tab strip scrolls on small screens
  const strip = useRef<HTMLElement>(null);
  useEffect(() => {
    strip.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest", inline: "center" });
  }, [tab, !!state]);
  const [options, setOptions] = useState(false);
  const [prices, setPrices] = useState(false);
  const [busy, setBusy] = useState(false);
  // Only a slow edit shows the busy bar, so quick ones never flicker
  const [showBusy, setShowBusy] = useState(false);
  useEffect(() => {
    if (!busy) return setShowBusy(false);
    const t = setTimeout(() => setShowBusy(true), 150);
    return () => clearTimeout(t);
  }, [busy]);

  // Above an open dialog too, which covers everything else
  const toasts = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const t = toasts.current;
    if (!t?.showPopover) return;
    if (t.matches(":popover-open")) t.hidePopover();
    if (error || notice || gone || unkept) t.showPopover();
  }, [error, notice, gone, unkept, !!state]);

  const refresh = useCallback(async () => {
    const current = sinceNow();
    const [s, more] = await Promise.all([engine.call<State>("state"), engine.call<State["controls"]>("controls", { paths: SIDEBAR_MORE }).catch(() => ({}))]);
    if (!current()) return;
    setState({ ...s, controls: { ...s.controls, ...more } });
    setRev((r) => r + 1);
  }, []);

  // The edits the engine has yet to answer. Only the last of several in a
  // row shows the build again: the ones before are out of date already
  const waiting = useRef(0);
  const act = useCallback(
    async <T,>(cmd: string, args: Record<string, unknown> = {}) => {
      waiting.current++;
      editSent();
      setBusy(true);
      setNotice(null);
      let answered = false;
      try {
        const r = await engine.call<T>(cmd, args);
        waiting.current--;
        answered = true;
        if (!waiting.current) await refresh();
        return r;
      } catch (e) {
        if (!answered) waiting.current--;
        if (isNotPorted(e)) setNotice(`Not available in this engine yet: ${cmd}.`);
        else setError(String(e instanceof Error ? e.message : e));
        // The build stays as it was; show it as it is now
        if (!answered) await refresh().catch(() => undefined);
        return undefined;
      } finally {
        if (!waiting.current) setBusy(false);
      }
    },
    [refresh],
  );

  const setControl: SetControl = useCallback((path, change) => void act("control", { path, ...change }), [act]);

  // On the host, an agent's change, or another tab's, shows at once
  useEffect(() => {
    // The hello may have come before this
    setUnkept(engine.hosted?.historyError ?? null);
    engine.hosted?.onEvent((e) => {
      if (e.event === "closed") return setGone(true);
      setUnkept(engine.hosted!.historyError);
      if (e.event === "history") return setRev((r) => r + 1);
      // Only the version's name: the build is the same
      if (e.event === "commit" || e.event === "prices" || e.event === "login") return;
      if (e.event === "change" && e.build !== engine.hosted?.build) return;
      if (e.event === "change" && e.source === "outside") setNotice(`This build was ${e.label}.`);
      void refresh().catch((err) => setError(String(err instanceof Error ? err.message : err)));
    });
  }, [refresh]);

  useEffect(() => {
    (async () => {
      try {
        // On the host, `?build=<name>` shows that build in this page
        const asked = engine.hosted ? new URLSearchParams(location.search).get("build") : null;
        if (asked && asked !== engine.hosted?.build) {
          await engine.hosted!.host("open", { build: asked }).catch((e) => setError(String(e instanceof Error ? e.message : e)));
        }
        if (await loadFromHash(engine)) {
          // On the host the code became a build of its own; a reload
          // mustn't make another
          if (engine.hosted) history.replaceState(null, "", location.pathname + location.search);
        } else await engine.call("state");
        await refresh();
      } catch (e) {
        setError(String(e instanceof Error ? e.message : e));
      }
    })();
  }, [refresh]);

  // Upstream's shortcuts (Build.lua). A browser keeps Ctrl with a digit for
  // its own tabs, so Alt does the same
  const ready = !!state;
  useEffect(() => {
    if (!ready) return;
    const key = (e: KeyboardEvent) => {
      const ctrl = e.ctrlKey || e.metaKey;
      if ((!ctrl && !e.altKey) || e.shiftKey || document.querySelector("dialog[open]")) return;
      const run = (f: () => void) => {
        e.preventDefault();
        f();
      };
      const digit = e.code.match(/^Digit([1-8])$/);
      if (digit && ctrl !== e.altKey) return run(() => pickTab(baseTabs[Number(digit[1])]));
      if (!ctrl || e.altKey) return;
      const k = e.key.toLowerCase();
      if (k === "i") return run(() => pickTab("Import/Export"));
      if (k === "f") {
        const search = document.querySelector<HTMLInputElement>(".content [data-search]");
        if (search)
          run(() => {
            search.focus();
            search.select();
          });
        return;
      }
      if (typing(e)) return;
      if (k === "z") run(() => void act("undo"));
      // Only the host has a redo list
      else if (k === "y" && engine.hosted) run(() => void act("redo"));
    };
    addEventListener("keydown", key);
    return () => removeEventListener("keydown", key);
  }, [ready, act]);

  if (!state) {
    return (
      <div class="loading">
        {error ? (
          <div class="tab-failed" role="alert">
            <p>The engine did not start.</p>
            <pre class="error">{error}</pre>
            <button onClick={() => location.reload()}>Try again</button>
          </div>
        ) : (
          <div class="loading-card">
            <span class="spinner large" />
            <p>Loading the engine and game data…</p>
          </div>
        )}
      </div>
    );
  }
  const props: TabProps = { act, setControl, rev, state, openTab: pickTab };
  return (
    <div class={"app" + (showBusy ? " calculating" : "")}>
      <header class="topbar">
        <span class="title" title={state.name}>
          {engine.hosted ? <BuildPicker rev={rev} onError={setError} /> : state.name}
          {engine.hosted?.history ? <VersionName rev={rev} /> : null}
          {/* On the host every edit is saved at once */}
          {state.unsaved && !engine.hosted ? <span class="unsaved" title="Unsaved changes" /> : null}
        </span>
        <nav
          class="tabs"
          role="tablist"
          ref={strip}
          onKeyDown={(e) => {
            const at = tabs.indexOf(tab);
            const to = { ArrowRight: (at + 1) % tabs.length, ArrowLeft: (at + tabs.length - 1) % tabs.length, Home: 0, End: tabs.length - 1 }[e.key];
            if (to === undefined) return;
            e.preventDefault();
            pickTab(tabs[to]);
            (e.currentTarget.children[to] as HTMLElement).focus();
          }}
        >
          {tabs.map((t) => (
            <button key={t} role="tab" aria-selected={t === tab} tabIndex={t === tab ? 0 : -1} title={shortcut(t)} class={t === tab ? "active" : ""} onClick={() => pickTab(t)}>
              {t}
            </button>
          ))}
        </nav>
        {engine.hosted ? (
          <div class="options-button">
            <button class="ghost" onClick={() => setPrices(true)}>
              Prices
            </button>
            <button class="ghost" onClick={() => setOptions(true)}>
              Options
            </button>
          </div>
        ) : null}
        <div class={"busy-bar" + (showBusy ? " shown" : "")} aria-hidden={!showBusy} />
      </header>
      <Sidebar {...props} />
      <main class="content" role="tabpanel" aria-label={tab}>
        <div class="toasts" ref={toasts} popover="manual">
          {gone ? (
            <div class="toast error-toast" role="alert">
              <span>The connection to pob host closed. Edits can't be made until it runs again.</span>
              <button onClick={() => location.reload()}>Reconnect</button>
            </div>
          ) : null}
          {error && !gone ? (
            <div class="toast error-toast" role="alert">
              <span>{error}</span>
              <button class="ghost" title="Dismiss" onClick={() => setError(null)}>
                ✕
              </button>
            </div>
          ) : null}
          {unkept && !gone && tab !== "History" ? (
            <div class="toast error-toast" role="alert">
              <span>This build's versions aren't being kept: its history fails. Your edits are still saved.</span>
              <button onClick={() => pickTab("History")}>Details</button>
              <button class="ghost" title="Dismiss" onClick={() => setUnkept(null)}>
                ✕
              </button>
            </div>
          ) : null}
          {notice ? (
            <div class="toast" role="status">
              <span>{notice}</span>
              <button class="ghost" title="Dismiss" onClick={() => setNotice(null)}>
                ✕
              </button>
            </div>
          ) : null}
        </div>
        {tab === "Import/Export" ? <ImportTab {...props} /> : null}
        {tab === "Tree" ? <TreeTab {...props} /> : null}
        {tab === "Skills" ? <SkillsTab {...props} /> : null}
        {tab === "Items" ? <ItemsTab {...props} /> : null}
        {tab === "Calcs" ? <CalcsTab {...props} /> : null}
        {tab === "Config" ? <ConfigTab {...props} /> : null}
        {tab === "Notes" ? <NotesTab {...props} /> : null}
        {tab === "Party" ? <PartyTab {...props} /> : null}
        {tab === "Compare" ? <CompareTab {...props} /> : null}
        {tab === "History" ? <HistoryTab {...props} /> : null}
        {tab === "Agents" ? <AgentsTab {...props} /> : null}
      </main>
      {state.popups.length ? <PopupView key={`${state.popups.length} ${state.popups[0].title}`} popup={state.popups[0]} act={act} /> : null}
      {prices ? (
        <PricesDialog
          onClose={() => setPrices(false)}
          onOptions={() => {
            setPrices(false);
            setOptions(true);
          }}
        />
      ) : null}
      {options ? <OptionsDialog onClose={() => setOptions(false)} /> : null}
    </div>
  );
}
