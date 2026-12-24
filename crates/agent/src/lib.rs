//! The agent API: build-level verbs an agent calls, run on the build's
//! session within the caller's [`Grant`]. See `docs/agent.md`, "The agent
//! API".
//!
//! - **Reading** verbs answer from the session's views, compact and with
//!   names; text the build's author wrote comes only from `notes`, `items`
//!   with `text` and `export`, under an `untrusted` key ([`text`]).
//! - **Changing** verbs map onto the session's commands, so they run the
//!   same code as the UI. Each call is one labelled undo step, committed
//!   through the [`Store`] before it answers, with the stats it changed.
//! - **Grants**: a connection reads and edits the user's builds its grant
//!   names and the builds in its own agent directory (`agent/<name>`),
//!   nothing else; no verb widens a grant, takes a file path, deletes a
//!   build or rewrites history.
//!
//! The crate does no I/O: builds come from a [`Store`], and requests and
//! answers are JSON values, so any transport (the control socket, MCP)
//! can carry them.

mod area;
mod assume;
mod craft;
mod craft_mods;
pub mod engine;
mod eval;
mod evaluate;
mod front;
mod generate;
mod goal;
pub mod grant;
pub mod jobs;
mod loadout;
mod outside;
mod rares;
mod read;
mod respec;
pub mod schema;
mod search;
pub mod store;
pub mod text;
mod trade;
pub mod ui;
mod uniques;
mod version;
mod write;

pub use grant::{AGENT_PREFIX, Grant, agent_dir_name};
pub use jobs::Cancel;
pub use store::{BuildId, Edit, Entry, MemStore, Outside, Owner, Step, Store};
pub use version::content_hash;
pub use write::{LOADOUT, totals};

use serde_json::{Value as J, json};
use session::Dispatcher;
use session::typed::TypedData;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use version::Versions;

/// A request's cap, in bytes
pub const MAX_REQUEST: usize = 8 << 20;
/// Undo steps kept in memory per build; older ones are in the history
pub const UNDO_DEPTH: usize = 100;
/// Builds kept open at once by default; the least recently used one no
/// client shows is closed when another opens
pub const MAX_OPEN: usize = 8;

/// The verbs, for help and for transports that list them
pub const VERBS: &[(&str, &str)] = &[
    ("builds", "the builds this connection may read and edit"),
    ("summary", "the sidebar's stats, grouped, and the warnings"),
    (
        "tree",
        "class, ascendancy, points, keystones, notables, masteries",
    ),
    ("skills", "socket groups and their gems"),
    (
        "items",
        "equipped items by slot and base, with the engine's lines; `text` adds the author's text, untrusted",
    ),
    ("config", "the configuration options set"),
    (
        "notes",
        "the build's author text (notes, labels, titles), untrusted",
    ),
    ("export", "the build's XML, untrusted"),
    (
        "search",
        "nodes, gems, uniques, bases, anoints, an item's crafts or config options by name or text",
    ),
    (
        "evaluate_item",
        "an item (pasted text or an id from `items`) in a slot, evaluated exactly on a copy of the build, and the mod weights of the slot; changes nothing",
    ),
    (
        "trade_link",
        "a link to the official trade site with a weighted search for a better item for a slot, for the user to open; what it searches for, as estimates; searches, opens and buys nothing itself",
    ),
    (
        "eval",
        "variants of the build, each a list of changes as `apply` takes them, evaluated exactly on copies on all cores: one row per variant with the stats, their changes and the warnings each adds; changes nothing",
    ),
    (
        "assumptions",
        "the configuration the numbers rest on and which numbers are exact; with `stat`, the options that change it and by how much, each evaluated exactly",
    ),
    (
        "best",
        "one generator's moves (tree, tree_remove, masteries, supports, gem_levels, items_remove, anoints, crafts, corruptions, uniques, rares), each evaluated exactly and ranked by an objective under constraints; says how much it searched; changes nothing",
    ),
    (
        "improve",
        "greedy improvement by an objective under constraints: steps of the generators' best moves, each evaluated exactly, proposed as one `apply`; changes nothing",
    ),
    (
        "front",
        "the Pareto front over two or more objectives under constraints: single moves of the generators and their combinations (a beam search), each evaluated exactly; runs as a job with a time budget; says how much it searched; changes nothing",
    ),
    (
        "dominating",
        "changes that are better than the build in at least one objective and worse in none, under constraints: the generators' moves and their combinations, each evaluated exactly; runs as a job with a time budget; changes nothing",
    ),
    (
        "respec",
        "local search on the tree at a fixed number of points: swaps of allocated nodes for better paths, each evaluated exactly, while an objective improves under constraints; runs as a job with a time budget; changes nothing",
    ),
    (
        "job",
        "a search job's progress or answer, waited for up to `wait` seconds; without `job`, the jobs of this connection's builds",
    ),
    (
        "cancel",
        "stops a search job; its answer is the best found so far",
    ),
    (
        "ui_context",
        "what the user is looking at in the UI: the build, the tab and the node, item, socket group, calcs cell or config option selected, and the item, gem or socket group the pointer is over (`hovered`)",
    ),
    (
        "prices",
        "currency prices of a league in chaos and divine orbs, from the hourly history of the in-game currency exchange, with their age; none of ordinary items. Off unless the user turned them on",
    ),
    (
        "history",
        "the build's last versions; `pending`: newer edits of the user's wait to be committed",
    ),
    (
        "changes_since",
        "the changes after a version, one of before a restart too",
    ),
    ("allocate", "allocates nodes with their paths"),
    ("deallocate", "deallocates nodes and what depends on them"),
    ("set_mastery", "a mastery's effect"),
    ("set_ascendancy", "the ascendancy"),
    ("set_level", "the character level"),
    (
        "set_gem",
        "a gem's name, level, quality or state; appends one without `gem`",
    ),
    ("remove_gem", "removes a gem"),
    ("add_group", "a socket group with gems"),
    ("set_group", "a group's state, Full DPS inclusion or slot"),
    ("set_main_skill", "the main socket group and skill"),
    (
        "add_item",
        "an item from its text, as copied in game, a unique by name, or a rare from its base and affixes",
    ),
    ("equip", "an item, or nothing, in a slot"),
    (
        "craft",
        "crafts an item of the build in place: an anoint, a bench mod, an eldritch implicit, an enchantment, a corruption or an affix",
    ),
    ("set_config", "a configuration option"),
    ("select_set", "the active tree, skill, item or config set"),
    ("apply", "several changes as one step"),
    ("undo", "undoes the build's last step"),
    (
        "redo",
        "applies again the step the last undo took back; any new change clears what can be redone",
    ),
    ("restore", "a version from the history, as a new version"),
    ("copy", "copies a build into the agent directory"),
    (
        "import",
        "a build from a build code or XML into the agent directory",
    ),
];

/// An open build: its session and what the agent API keeps beside it
struct Open<'d> {
    session: Dispatcher<'d>,
    /// The XML last saved
    xml: String,
    version: Versions,
    /// The loadouts with what stands for their content
    /// ([`loadout::contents`])
    loadouts: Vec<(String, u64)>,
    /// The steps that can be undone, oldest first
    undo: Vec<Undo>,
    /// The steps undone that can be applied again, the last undone last;
    /// each holds the XML with the step. Any new change clears it.
    redo: Vec<Undo>,
    /// Each change since the build was opened
    changes: Vec<Change>,
    /// When it was last used, by [`Agent`]'s clock
    used: u64,
}

/// What is kept of a build closed while idle: its version and changes go
/// on when it opens again; its session and undo list are gone
struct Parked {
    /// The XML last saved
    xml: String,
    version: Versions,
    changes: Vec<Change>,
}

/// A step that can be undone: the XML before it (or, to redo, with it),
/// its label and who made it
struct Undo {
    xml: String,
    label: String,
    source: String,
}

/// A change to a build, as `changes_since` gives it
#[derive(Clone, Debug)]
struct Change {
    version: u64,
    label: String,
    source: String,
    commit: Option<String>,
}

/// The agent API on a store of builds. Not `Send`: the host runs it on
/// one thread, and connections pass it their requests.
pub struct Agent<'d, S: Store> {
    data: &'d TypedData,
    store: S,
    open: BTreeMap<BuildId, Open<'d>>,
    /// Builds closed while idle
    parked: BTreeMap<BuildId, Parked>,
    /// Ticks on each use of an open build
    clock: u64,
    /// How many builds stay open at once
    max_open: usize,
    /// The builds a client shows, which stay open
    shown: BTreeSet<BuildId>,
    /// What the UI shows, as the host reports it
    ui: Option<ui::UiView>,
    /// Where `prices` gets them
    prices: Option<PriceSource>,
    names: Names,
    /// The changes not yet taken by [`Agent::take_events`]
    events: Vec<Event>,
    /// The commits not yet taken by [`Agent::take_commits`]
    commits: Vec<Committed>,
    /// The search jobs
    jobs: jobs::Jobs,
}

/// What `prices` asks for
pub struct PriceQuery<'a> {
    /// Default: the league with the most trades
    pub league: Option<&'a str>,
    /// Only these, by name or a part of it
    pub names: Option<&'a [String]>,
    pub limit: usize,
}

/// Answers `prices` at once, as the host does: this crate asks no network
pub type PriceSource = Box<dyn FnMut(&PriceQuery) -> Result<J, String>>;

/// The names the engine knows, which answers quote; asked for once. Its
/// own value, so evaluations on other threads carry a copy.
#[derive(Clone, Default)]
pub(crate) struct Names {
    /// The gem names
    gems: Option<HashSet<String>>,
    /// The unique items, `Title, Base`
    uniques: Option<HashSet<String>>,
}

/// A change to a build, for the change events a host sends every client:
/// the build's new version, counted and by name, the step's label and who
/// made it (`user`, `agent <connection>`); the same as `changes_since` gives
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub build: BuildId,
    pub version: u64,
    pub name: String,
    pub label: String,
    pub source: String,
    pub commit: Option<String>,
}

/// Changes made before were committed (the user's edits, coalesced), so
/// the build's version has another name
#[derive(Clone, Debug, PartialEq)]
pub struct Committed {
    pub build: BuildId,
    pub version: u64,
    pub name: String,
}

/// Who makes a step: an agent's connection, or the user in the UI
#[derive(Clone, Copy)]
pub(crate) enum Who<'a> {
    Agent(&'a Grant),
    User,
}

impl Who<'_> {
    pub(crate) fn source(&self) -> String {
        match self {
            Who::Agent(g) => format!("agent {}", g.connection),
            Who::User => "user".into(),
        }
    }
}

type R<T> = Result<T, String>;

/// A session command's answer
fn cmd(s: &mut Dispatcher, req: J) -> R<J> {
    let text = s.request(&req.to_string())?;
    let mut v: J = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if let Some(e) = v.get("error") {
        let e = e
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| e.to_string());
        return Err(format!("{}: {e}", req["cmd"].as_str().unwrap_or("?")));
    }
    Ok(v["ok"].take())
}

impl<'d, S: Store> Agent<'d, S> {
    pub fn new(data: &'d TypedData, store: S) -> Agent<'d, S> {
        Agent {
            data,
            store,
            open: BTreeMap::new(),
            parked: BTreeMap::new(),
            clock: 0,
            max_open: MAX_OPEN,
            shown: BTreeSet::new(),
            ui: None,
            prices: None,
            names: Names::default(),
            events: Vec::new(),
            commits: Vec::new(),
            jobs: jobs::Jobs::default(),
        }
    }

    /// Where `prices` gets them; without one it has none
    pub fn set_prices(&mut self, source: PriceSource) {
        self.prices = Some(source);
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
    }

    /// Answers a request as text, `{"ok": ...}` or `{"error": "..."}`;
    /// a call that waits for a search job waits on this thread
    pub fn call_str(&mut self, grant: &Grant, request: &str) -> String {
        let r = self.respond_str(grant, request);
        self.block(r).to_string()
    }

    fn respond_str(&mut self, grant: &Grant, request: &str) -> jobs::Reply {
        if request.len() > MAX_REQUEST {
            return jobs::Reply::Now(
                json!({ "error": format!("a request is at most {MAX_REQUEST} bytes") }),
            );
        }
        match serde_json::from_str::<J>(request) {
            Ok(req) => self.respond(grant, &req),
            Err(e) => jobs::Reply::Now(json!({ "error": format!("not JSON: {e}") })),
        }
    }

    /// Answers a request, `{"verb": "...", ...}`: `{"ok": ...}` or
    /// `{"error": "..."}`; a call that waits for a search job waits on
    /// this thread
    pub fn call(&mut self, grant: &Grant, request: &J) -> J {
        let r = self.respond(grant, request);
        self.block(r)
    }

    fn respond(&mut self, grant: &Grant, req: &J) -> jobs::Reply {
        let r = match req["verb"].as_str() {
            Some("front" | "dominating") => self.front_job(grant, req),
            Some("respec") => self.respec_job(grant, req),
            Some("job") => self.job(grant, req),
            Some("cancel") => self.cancel(grant, req),
            _ => {
                return jobs::Reply::Now(match self.answer(grant, req) {
                    Ok(v) => json!({ "ok": v }),
                    Err(e) => json!({ "error": e }),
                });
            }
        };
        r.unwrap_or_else(|e| jobs::Reply::Now(json!({ "error": e })))
    }

    fn answer(&mut self, grant: &Grant, req: &J) -> R<J> {
        let verb = req["verb"]
            .as_str()
            .ok_or("a request names its verb: {\"verb\": \"summary\", ...}")?;
        if !VERBS.iter().any(|(v, _)| *v == verb) {
            return Err(format!("no verb {verb:?}; the verbs: {}", verb_names()));
        }
        let build = req.get("build").and_then(J::as_str);
        match verb {
            "builds" => self.builds(grant),
            "ui_context" => self.ui_context(grant, req),
            "prices" => self.prices(req),
            "evaluate_item" => {
                let id = grant.resolve(build)?;
                let name = grant.api_name(&id);
                self.evaluate_item(&id, name, req)
            }
            "trade_link" => {
                let id = grant.resolve(build)?;
                let name = grant.api_name(&id);
                self.trade_link(&id, name, req)
            }
            "eval" | "assumptions" | "best" | "improve" => {
                let id = grant.resolve(build)?;
                let name = grant.api_name(&id);
                match verb {
                    "eval" => self.eval(&id, name, req),
                    "assumptions" => self.assumptions(&id, name, req),
                    "best" => self.best(&id, name, req),
                    _ => self.improve(&id, name, req),
                }
            }
            "copy" => self.copy(grant, req),
            "import" => self.import(grant, req),
            "summary" | "tree" | "skills" | "items" | "config" | "notes" | "export" | "search"
            | "history" | "changes_since" => {
                let id = grant.resolve(build)?;
                self.read(grant, &id, verb, req)
            }
            _ => {
                let id = grant.resolve(build)?;
                self.write(grant, &id, verb, req)
            }
        }
    }

    /// The build's open session, opened from the store when it is not.
    /// Opening one may close the least recently used other build no
    /// client shows ([`Agent::set_max_open`]).
    fn open(&mut self, id: &BuildId) -> R<&mut Open<'d>> {
        self.clock += 1;
        if self.open.contains_key(id) {
            self.look(id);
        } else {
            let xml = self
                .store
                .open(id)?
                .ok_or_else(|| format!("no build {}", id.name))?;
            let mut session = Dispatcher::typed(self.data);
            cmd(
                &mut session,
                json!({ "cmd": "loadXml", "xml": xml, "name": id.name }),
            )?;
            // As the session writes it, so a change that changes nothing
            // is seen as such
            let file = xml.clone();
            let xml = cmd(&mut session, json!({ "cmd": "saveXml" }))?["xml"]
                .as_str()
                .map(String::from)
                .unwrap_or(xml);
            // What was committed before is in `head`
            self.store.made(id);
            let head = self.store.head(id);
            let parked = self.parked.remove(id);
            let changed = parked.as_ref().is_some_and(|p| p.xml != xml);
            let version = match &parked {
                Some(p) => p.version.clone(),
                None => {
                    let mut v = Versions::new(&file);
                    v.is(&xml);
                    v
                }
            };
            let loadouts = loadout::contents(&mut session, &xml);
            let mut o = Open {
                loadouts,
                session,
                xml,
                version,
                undo: Vec::new(),
                redo: Vec::new(),
                changes: parked.map(|p| p.changes).unwrap_or_default(),
                used: self.clock,
            };
            if changed {
                self.changed_outside(id, &mut o, outside::WHILE_CLOSED.into(), None, false);
            }
            if let Some(h) = head {
                o.version.at_commit(&h);
            }
            self.open.insert(id.clone(), o);
            self.close_idle(Some(id));
        }
        let o = self.open.get_mut(id).unwrap();
        o.used = self.clock;
        Ok(o)
    }

    /// Closes the least recently used builds no client shows while more
    /// than the cap are open, keeping `keep`. Their waiting commits are
    /// made ([`Store::closed`]); their versions and changes go on when
    /// they open again, their undo lists don't.
    fn close_idle(&mut self, keep: Option<&BuildId>) {
        while self.open.len() > self.max_open {
            let Some(idle) = self
                .open
                .iter()
                .filter(|(k, _)| Some(*k) != keep && !self.shown.contains(*k))
                .min_by_key(|(_, o)| o.used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            let mut o = self.open.remove(&idle).unwrap();
            self.store.closed(&idle);
            self.committed(&idle, &mut o, true);
            self.parked.insert(
                idle.clone(),
                Parked {
                    xml: o.xml,
                    version: o.version,
                    changes: o.changes,
                },
            );
        }
    }

    /// How many builds stay open at once, at least 1; others close when
    /// idle
    pub fn set_max_open(&mut self, n: usize) {
        self.max_open = n.max(1);
        self.close_idle(None);
    }

    /// The builds the UI's clients show: they stay open. Builds no longer
    /// shown close if more than the cap are open.
    pub fn set_shown(&mut self, shown: impl IntoIterator<Item = BuildId>) {
        let shown: BTreeSet<BuildId> = shown.into_iter().collect();
        if shown != self.shown {
            self.shown = shown;
            self.close_idle(None);
        }
    }

    /// The builds open now
    pub fn open_builds(&self) -> Vec<BuildId> {
        self.open.keys().cloned().collect()
    }

    /// Notes the commits the store made of an open build; `tell` the
    /// clients of them ([`Agent::take_commits`])
    fn committed(&mut self, id: &BuildId, o: &mut Open<'d>, tell: bool) {
        let mut any = false;
        for (commit, hash) in self.store.made(id) {
            let Some(at) = o.version.made(&commit, hash) else {
                continue;
            };
            any = true;
            for c in o.changes.iter_mut().rev() {
                if c.version <= at && c.commit.is_none() {
                    c.commit = Some(commit.clone());
                }
            }
        }
        if any && tell {
            self.commits.push(Committed {
                build: id.clone(),
                version: o.version.count(),
                name: o.version.name(),
            });
        }
    }

    /// A build's version if it was opened, without opening it
    fn known_version(&self, id: &BuildId) -> Option<String> {
        self.open
            .get(id)
            .map(|o| o.version.name())
            .or_else(|| self.parked.get(id).map(|p| p.version.name()))
    }

    fn builds(&mut self, grant: &Grant) -> R<J> {
        let mut out = Vec::new();
        for name in &grant.builds {
            let id = BuildId::user(name.clone());
            let exists = self.open.contains_key(&id) || self.store.read(&id)?.is_some();
            out.push(json!({
                "build": name,
                "owner": "user",
                "exists": exists,
                "version": self.known_version(&id),
            }));
        }
        for name in self.store.list(&Owner::Agent(grant.dir.clone()))? {
            let id = BuildId::agent(grant.dir.clone(), name);
            out.push(json!({
                "build": grant.api_name(&id),
                "owner": "agent",
                "version": self.known_version(&id),
            }));
        }
        Ok(json!({
            "builds": out,
            "default": grant.builds.first(),
            "agent_directory": grant.dir,
        }))
    }

    fn prices(&mut self, req: &J) -> R<J> {
        check_fields(req, &["league", "names", "limit"])?;
        let names = match req.get("names") {
            None | Some(J::Null) => None,
            Some(J::Array(n)) if (1..=50).contains(&n.len()) => Some(
                n.iter()
                    .map(|n| n.as_str().map(String::from))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("names is a list of currencies' names")?,
            ),
            _ => return Err("names is a list of 1 to 50 currencies' names".into()),
        };
        let query = PriceQuery {
            league: opt_str(req, "league")?,
            names: names.as_deref(),
            limit: opt_u64(req, "limit")?.unwrap_or(30).clamp(1, 200) as usize,
        };
        let source = self.prices.as_mut().ok_or("no prices here")?;
        source(&query)
    }

    /// The gem names the engine knows
    fn gem_names(&mut self, s: &mut Dispatcher) -> R<&HashSet<String>> {
        self.names.gems(s)
    }

    /// The unique items the engine knows, `Title, Base`
    fn unique_names(&mut self, s: &mut Dispatcher) -> R<&HashSet<String>> {
        self.names.uniques(s)
    }
}

impl Names {
    /// The gem names the engine knows
    pub(crate) fn gems(&mut self, s: &mut Dispatcher) -> R<&HashSet<String>> {
        if self.gems.is_none() {
            let list = cmd(s, json!({ "cmd": "gemList" }))?;
            let names = list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|g| g["name"].as_str().map(String::from))
                .collect();
            self.gems = Some(names);
        }
        Ok(self.gems.as_ref().unwrap())
    }

    /// The unique items the engine knows, `Title, Base`
    pub(crate) fn uniques(&mut self, s: &mut Dispatcher) -> R<&HashSet<String>> {
        if self.uniques.is_none() {
            let list = cmd(s, json!({ "cmd": "itemDb", "kind": "unique" }))?;
            let names = list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|g| g["name"].as_str().map(String::from))
                .collect();
            self.uniques = Some(names);
        }
        Ok(self.uniques.as_ref().unwrap())
    }
}

fn verb_names() -> String {
    VERBS.iter().map(|(v, _)| *v).collect::<Vec<_>>().join(", ")
}

/// A request's optional unsigned field
fn opt_u64(req: &J, key: &str) -> R<Option<u64>> {
    match req.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("{key} is a whole number")),
    }
}

fn opt_str<'a>(req: &'a J, key: &str) -> R<Option<&'a str>> {
    match req.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(J::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{key} is a string")),
    }
}

fn need_str<'a>(req: &'a J, key: &str) -> R<&'a str> {
    opt_str(req, key)?.ok_or_else(|| format!("{key} is missing"))
}

fn opt_bool(req: &J, key: &str) -> R<Option<bool>> {
    match req.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(J::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("{key} is true or false")),
    }
}

/// Fails on fields a verb doesn't take, so a typo isn't silently ignored
fn check_fields(req: &J, allowed: &[&str]) -> R<()> {
    if let Some(o) = req.as_object() {
        for k in o.keys() {
            if k != "verb" && !allowed.contains(&k.as_str()) {
                return Err(format!(
                    "{} takes no field {k:?}; it takes: {}",
                    req["verb"].as_str().unwrap_or("?"),
                    allowed.join(", ")
                ));
            }
        }
    }
    Ok(())
}
