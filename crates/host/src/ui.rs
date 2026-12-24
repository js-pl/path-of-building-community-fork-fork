//! The web app's clients on the host's one engine thread. The host's
//! session of a build is its only copy: the UI's engine API requests run
//! on it beside the agents' verbs ([`agent::Agent::engine`]), and every
//! change, the UI's or an agent's, goes to every client as a change event,
//! in the order the changes were made.
//!
//! A client sends JSON text messages, each with an `id` the answer
//! carries:
//!
//! ```text
//! → {"id": 1, "req": {"cmd": "state"}}        the engine API, on the client's build
//! ← {"id": 1, "ok": {...}, "version": 3, "name": "1a2b3c4d5e+2.4k2p9x"}
//! → {"id": 2, "host": "builds", "args": {}}   the host's own requests
//! ← {"id": 2, "ok": {...}}
//! ← {"event": "change", "build": "RF", "version": 4, "name": "2b3c4d5e6f", "label": "...", "source": "agent claude", "commit": "2b3c4d5e6f"}
//! ← {"event": "commit", "build": "RF", "version": 4, "name": "2b3c4d5e6f"}   your edits were committed: another name
//! ← {"event": "history", "build": "RF", "error": "git ...: ..."}   the history fails (`null`: works again)
//! ← {"event": "prices"}   newer currency prices came, or why none did: `prices` has them
//! ← {"event": "login"}    the login with GGG changed: `loginState` has it
//! ```
//!
//! On connecting, a client is sent `{"event": "hello", ...}` with the
//! build it shows. `loadXml`, `loadCode`, `newBuild` and
//! `importCharacter` with `new` open a new build (they never replace one),
//! and the client is sent `{"event": "open"}`. The host request `import`
//! (`code` or `xml`) and `importCharacter` without `new` replace the build
//! shown or parts of it, as one step on top of its history.

use crate::FsStore;
use crate::backup::{Backup, News};
use crate::control::Call;
use crate::store::{AGENTS_DIR, Page};
use crate::ws::Out;
use agent::engine::{committed_json, event_json, label_of, opens_a_build};
use agent::{Agent, BuildId, Owner, Store};
use online::ggg::{Endpoints, Ggg};
use online::login::{Character, Later, Login};
use online::prices::Prices;
use serde_json::{Value as J, json};
use session::Dispatcher;
use session::typed::TypedData;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// What the engine thread is asked
pub enum Msg {
    /// An agent API call, from the control socket or MCP
    Agent(Call),
    /// A web app client connected; its frames go to `out`
    Open { client: u64, out: mpsc::Sender<Out> },
    /// A message from a web app client
    Ui { client: u64, text: String },
    /// A web app client is gone
    Close { client: u64 },
    /// The user's own command on agent directories (`pob agents`)
    Admin { req: J, reply: mpsc::Sender<R<J>> },
    /// The host stops
    Stop,
}

/// How the control socket's admin requests reach the engine thread
pub fn engine(to: mpsc::Sender<Msg>) -> crate::connections::Engine {
    let to = std::sync::Mutex::new(to);
    std::sync::Arc::new(move |req| {
        let (reply, answer) = mpsc::channel();
        let gone = |_| "the host is stopping".to_string();
        let to = to.lock().unwrap().clone();
        to.send(Msg::Admin { req, reply })
            .map_err(|_| "the host is stopping")?;
        answer.recv().map_err(gone)?
    })
}

/// Passes the agent API's calls on to the engine thread
pub fn forward(calls: mpsc::Receiver<Call>, to: mpsc::Sender<Msg>) {
    for c in calls {
        if to.send(Msg::Agent(c)).is_err() {
            break;
        }
    }
}

struct Client {
    out: mpsc::Sender<Out>,
    build: Option<BuildId>,
    /// The tab, selection and what the pointer is over, as it last
    /// reported them (`context`)
    tab: Option<String>,
    selection: Option<J>,
    hovered: Option<J>,
    /// When it last sent anything
    seen: Instant,
}

/// The engine thread's state: the agent API on the builds, and the web
/// app's clients
pub struct Host<'d> {
    pub agent: Agent<'d, FsStore>,
    /// Pushes the user's builds to a second place, if they chose one
    pub backup: Backup,
    data: &'d TypedData,
    clients: BTreeMap<u64, Client>,
    /// The client the user used last: its build is the one "the UI shows"
    active: Option<u64>,
    /// The build a client opens first, by name
    pub default_build: Option<String>,
    /// The agents' connections, for the UI's list
    pub registry: Option<std::sync::Arc<crate::connections::Registry>>,
    /// The tokens, for the UI's revoke
    pub tokens: Option<crate::tokens::Tokens>,
    /// The settings file, for the UI's Options
    pub settings: Option<std::path::PathBuf>,
    /// The currency prices, shared with the agents' verb
    prices: Rc<RefCell<Prices>>,
    /// The user's login with GGG, which only the UI reaches: no verb and
    /// no admin request does
    login: Login,
    /// Who asks GGG, by contact and client id
    api: Option<((String, String), Arc<Ggg>)>,
    /// The clients' requests that wait for GGG
    asked: Vec<Asked>,
}

/// What an `importCharacter` from the account may say of the import
const CHARACTER_OPTIONS: &[&str] = &[
    "tree",
    "items",
    "deleteJewels",
    "clearItems",
    "clearSkills",
    "ignoreWeaponSwap",
];

/// A client's request that is answered once GGG has
struct Asked {
    client: u64,
    id: J,
    then: Then,
}

enum Then {
    /// The account's characters
    List(Later<Vec<Character>>),
    /// A character for the build shown when it was asked for, with the
    /// options of the import
    Import(BuildId, J, Later<String>),
}

type R<T> = Result<T, String>;

/// The host requests the Agents tab repeats on a timer: a page left open
/// on it isn't the one the user used last because of them
const POLLED: &[&str] = &["connections", "agents", "jobs"];

/// A build's name for the UI: a user's build by its name, an agent's as
/// `agents/<dir>/<name>`
pub fn ui_name(id: &BuildId) -> String {
    match &id.owner {
        Owner::User => id.name.clone(),
        Owner::Agent(d) => format!("{AGENTS_DIR}/{d}/{}", id.name),
    }
}

/// A build from its UI name
pub fn parse_name(name: &str) -> R<BuildId> {
    let id = match name.strip_prefix(&format!("{AGENTS_DIR}/")) {
        Some(rest) => {
            let (d, n) = rest
                .split_once('/')
                .ok_or_else(|| format!("not a build: {name:?}"))?;
            BuildId::agent(d, n)
        }
        None => BuildId::user(name),
    };
    Ok(id)
}

impl<'d> Host<'d> {
    pub fn new(data: &'d TypedData, store: FsStore) -> Host<'d> {
        let backup = Backup::new(store.git().cloned());
        // Off until `set_online`
        let prices = Rc::new(RefCell::new(Prices::new("")));
        let mut agent = Agent::new(data, store);
        let p = prices.clone();
        agent.set_prices(Box::new(move |q| {
            p.borrow_mut()
                .answer(q.league, q.names, q.limit, online::now())
        }));
        Host {
            backup,
            agent,
            prices,
            login: Login::default(),
            api: None,
            asked: Vec::new(),
            data,
            clients: BTreeMap::new(),
            active: None,
            default_build: None,
            registry: None,
            tokens: None,
            settings: None,
        }
    }

    /// Answers until every sender is gone, committing the user's edits
    /// when they have waited long enough
    pub fn run(&mut self, msgs: mpsc::Receiver<Msg>) {
        loop {
            // Soon when calls wait for a search job's answer, or GGG's
            let soon = self.agent.waiting() || !self.asked.is_empty();
            let wait = if soon { 20 } else { 500 };
            match msgs.recv_timeout(Duration::from_millis(wait)) {
                Ok(Msg::Stop) => break,
                Ok(m) => self.handle(m),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            self.agent.poll();
            self.agent.store_mut().tick();
            // What other programs wrote to the open builds, and the commits
            self.agent.look_outside();
            self.broadcast();
            self.poll_backup();
            self.poll_prices();
            self.poll_login();
        }
        self.agent.store_mut().close();
        // The commits just made too
        self.broadcast();
        let store = self.agent.store();
        self.backup.finish(|n| store.dir(&BuildId::user(n)).ok());
    }

    /// Backs the user's builds up at `remote` from now on; empty for not
    pub fn set_backup(&mut self, remote: &str) -> R<()> {
        let names = self.agent.store().list(&Owner::User)?;
        self.backup.set_remote(remote, names)
    }

    /// Keeps the currency prices in `dir`; none are asked for until
    /// [`Host::set_online`]
    pub fn set_prices_dir(&mut self, dir: impl Into<std::path::PathBuf>) {
        *self.prices.borrow_mut() = Prices::new(dir);
    }

    /// Asks GGG for what the settings say from now on: nothing without a
    /// contact. Another contact or client id ends the login there was.
    pub fn set_online(&mut self, s: &settings::OnlineSettings) -> R<()> {
        let id = Some(s.client_id.as_str()).filter(|i| !i.is_empty());
        let who = (s.contact.clone(), s.client_id.clone());
        let kept = self.api.take().filter(|(w, _)| s.wanted() && *w == who);
        let api = match kept {
            Some((_, a)) => Some(a),
            None if !s.wanted() => None,
            None => match Ggg::new(Endpoints::default(), &s.contact, id) {
                Ok(a) => Some(Arc::new(a)),
                Err(e) => {
                    self.ask_at(None, false);
                    return Err(e);
                }
            },
        };
        self.ask_at(api.clone(), s.prices);
        self.api = api.map(|a| (who, a));
        Ok(())
    }

    /// Asks `api` from now on, for prices too if `prices`; [`Host::set_online`]
    /// makes the real one, a test its own
    pub fn ask_at(&mut self, api: Option<Arc<Ggg>>, prices: bool) {
        self.prices.borrow_mut().set(api.clone().filter(|_| prices));
        self.login.set(api);
    }

    /// Goes on with what waits for GGG: answers the clients that asked for
    /// characters, and tells all when the login changed
    pub fn poll_login(&mut self) {
        use mpsc::TryRecvError::{Disconnected, Empty};
        let gone = || Err("the request ended by itself".to_string());
        for a in std::mem::take(&mut self.asked) {
            let answer = match &a.then {
                Then::List(rx) => match rx.try_recv() {
                    Err(Empty) => None,
                    Err(Disconnected) => Some(gone()),
                    Ok(r) => Some(r.map(|c| json!({ "characters": c }))),
                },
                Then::Import(build, options, rx) => match rx.try_recv() {
                    Err(Empty) => None,
                    Err(Disconnected) => Some(gone()),
                    Ok(r) => {
                        let build = build.clone();
                        Some(r.and_then(|c| self.import_character(&build, &c, options)))
                    }
                },
            };
            match answer {
                None => self.asked.push(a),
                Some(Ok(v)) => self.send(a.client, &json!({ "id": a.id, "ok": v })),
                Some(Err(e)) => self.send(a.client, &json!({ "id": a.id, "error": e })),
            }
        }
        if self.login.take_news() {
            for k in self.clients.keys() {
                self.send(*k, &json!({ "event": "login" }));
            }
        }
    }

    /// Puts a character into a build, as the user's step: `character` is
    /// GGG's documented `character` object as JSON text, which the session
    /// command `importCharacter` turns into the build. The one place where
    /// the login and the import meet.
    fn import_character(&mut self, build: &BuildId, character: &str, options: &J) -> R<J> {
        let mut req = json!({ "cmd": "importCharacter", "character": character });
        // Into the build shown only: no `new` or `name` from here
        for key in CHARACTER_OPTIONS {
            if let Some(v) = options.get(key) {
                req[*key] = v.clone();
            }
        }
        let mut a = self.agent.engine(build, &req);
        match a["error"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(a["ok"].take()),
        }
    }

    /// Tells the clients when prices came
    pub fn poll_prices(&mut self) {
        let news = {
            let mut p = self.prices.borrow_mut();
            p.poll(online::now());
            p.take_news()
        };
        if news {
            for k in self.clients.keys() {
                self.send(*k, &json!({ "event": "prices" }));
            }
        }
    }

    /// Goes on with the backup and tells the clients how it went
    fn poll_backup(&mut self) {
        let store = self.agent.store();
        let news = self.backup.poll(|n| store.dir(&BuildId::user(n)).ok());
        for n in news {
            let v = match n {
                News::Build(name, error) => {
                    json!({ "event": "backup", "build": name, "error": error })
                }
                News::Try(error) => json!({ "event": "backupTry", "error": error }),
            };
            for k in self.clients.keys() {
                self.send(*k, &v);
            }
        }
    }

    pub fn handle(&mut self, m: Msg) {
        match m {
            Msg::Agent(c) => {
                self.agent.set_ui(self.ui_view());
                // The answer first, then the events, as for the UI's own.
                // A call waiting for a search job is answered by `poll`
                // once the job finishes, so it holds nothing up
                let reply = c.reply;
                let progress = c.progress.then(|| {
                    let to = reply.clone();
                    Box::new(move |job: J| {
                        let _ = to.send(crate::control::progress_line(&job));
                    }) as Box<dyn FnMut(J)>
                });
                self.agent
                    .submit_with(&c.grant, &c.line, progress, c.cancel, move |a| {
                        let _ = reply.send(a);
                    });
            }
            Msg::Open { client, out } => {
                self.clients.insert(
                    client,
                    Client {
                        out,
                        build: None,
                        tab: None,
                        selection: None,
                        hovered: None,
                        seen: Instant::now(),
                    },
                );
                self.active = Some(client);
                let hello = match self.initial_build() {
                    Ok(id) => {
                        let (version, name) = self.agent.version(&id).unwrap_or_default();
                        let v = json!({
                            "event": "hello",
                            "build": ui_name(&id),
                            "version": version,
                            "name": name,
                            "history": self.agent.store().has_history(),
                            "historyError": self.agent.store().failing(&id),
                        });
                        if let Some(c) = self.clients.get_mut(&client) {
                            c.build = Some(id);
                        }
                        v
                    }
                    Err(e) => json!({ "event": "hello", "error": e }),
                };
                self.send(client, &hello);
            }
            Msg::Ui { client, text } => {
                if let Some(answer) = self.ui(client, &text) {
                    self.send(client, &answer);
                }
            }
            Msg::Close { client } => {
                self.clients.remove(&client);
                self.asked.retain(|a| a.client != client);
                if self.active == Some(client) {
                    self.active = None;
                }
            }
            Msg::Admin { req, reply } => {
                let _ = reply.send(self.admin(&req));
            }
            Msg::Stop => {}
        }
        // The builds the clients show stay open; others close when idle
        let shown: Vec<BuildId> = self
            .clients
            .values()
            .filter_map(|c| c.build.clone())
            .collect();
        self.agent.set_shown(shown);
        // What the UI shows, for `ui_context`, requests naming no build
        // and hellos asking for the UI's build
        let view = self.ui_view();
        if let Some(r) = &self.registry {
            r.set_ui_build(
                view.as_ref()
                    .filter(|v| v.build.owner == Owner::User)
                    .map(|v| v.build.name.clone()),
            );
        }
        self.agent.set_ui(view);
        self.broadcast();
    }

    /// An admin request on agent directories: `"agent_directories"`, or
    /// `{"clean": <directory>}`, or `null` for all but those an open
    /// connection has (`in_use`)
    fn admin(&mut self, req: &J) -> R<J> {
        if req == "agent_directories" {
            return self.agent_dirs();
        }
        let all = self.agent.store().agent_dirs()?;
        match &req["clean"] {
            J::Null => {
                let open = self.registry.as_ref().map(|r| r.dirs()).unwrap_or_default();
                let (in_use, idle) = all.into_iter().partition(|d| open.contains(d));
                Ok(self.clean(idle, in_use))
            }
            // One that isn't there, as when its agent made no build, is
            // nothing to clean
            J::String(d) => {
                let dirs = all.into_iter().filter(|a| a == d).collect();
                Ok(self.clean(dirs, Vec::new()))
            }
            _ => Err("clean takes an agent directory, or null for all".into()),
        }
    }

    /// Moves agent directories to `trash/`, each on its own: `cleaned` with
    /// where each went (and a `warning` when its last changes couldn't be
    /// committed), `failed` with why one didn't move, and `in_use` as given
    fn clean(&mut self, dirs: Vec<String>, in_use: Vec<String>) -> J {
        let (mut cleaned, mut failed) = (Vec::new(), Vec::new());
        for d in dirs {
            match self.clean_one(&d) {
                Ok((to, warning)) => cleaned.push(json!({
                    "dir": d,
                    "trash": to.display().to_string(),
                    "warning": warning,
                })),
                Err(e) => failed.push(json!({ "dir": d, "error": e })),
            }
        }
        json!({ "cleaned": cleaned, "failed": failed, "in_use": in_use })
    }

    fn clean_one(&mut self, d: &str) -> R<(std::path::PathBuf, Option<String>)> {
        for name in self.agent.store().list(&Owner::Agent(d.to_string()))? {
            self.agent.close(&BuildId::agent(d, name));
        }
        let done = self.agent.store_mut().clean(d)?;
        let owner = Owner::Agent(d.to_string());
        self.moved(|b| b.owner == owner, None)?;
        Ok(done)
    }

    /// What the UI shows: the build, tab, selection and what the pointer
    /// is over, of the client used last, else of the one heard from last
    pub fn ui_view(&self) -> Option<agent::ui::UiView> {
        let (_, c) = self
            .active
            .and_then(|k| self.clients.get_key_value(&k))
            .filter(|(_, c)| c.build.is_some())
            .or_else(|| {
                self.clients
                    .iter()
                    .filter(|(_, c)| c.build.is_some())
                    .max_by_key(|(_, c)| c.seen)
            })?;
        Some(agent::ui::UiView {
            build: c.build.clone()?,
            tab: c.tab.clone(),
            selection: c.selection.clone(),
            hovered: c.hovered.clone(),
            age: c.seen.elapsed().as_secs(),
            clients: self.clients.len(),
        })
    }

    fn send(&self, client: u64, v: &J) {
        if let Some(c) = self.clients.get(&client) {
            let _ = c.out.send(Out::Text(v.to_string()));
        }
    }

    /// Sends the changes made to every client, in order
    fn broadcast(&mut self) {
        for (id, error) in self.agent.store_mut().take_health() {
            let v = json!({ "event": "history", "build": ui_name(&id), "error": error });
            for k in self.clients.keys() {
                self.send(*k, &v);
            }
        }
        let events = self.agent.take_events();
        let commits = self.agent.take_commits();
        // A step's own commit comes with its event, the user's edits'
        // later. An agent's own copies aren't pushed.
        let stepped = events.iter().filter(|e| e.commit.is_some());
        for id in stepped
            .map(|e| &e.build)
            .chain(commits.iter().map(|c| &c.build))
            .filter(|b| b.owner == Owner::User)
        {
            self.backup.touched(&id.name);
        }
        let changes: Vec<String> = events
            .iter()
            .map(|e| event_json(e, &ui_name(&e.build)).to_string())
            .collect();
        let commits: Vec<String> = commits
            .iter()
            .map(|c| committed_json(c, &ui_name(&c.build)).to_string())
            .collect();
        for v in changes.into_iter().chain(commits) {
            for c in self.clients.values() {
                let _ = c.out.send(Out::Text(v.clone()));
            }
        }
    }

    /// The build a client shows first: the default build, else the user's
    /// build saved last, else a new one
    fn initial_build(&mut self) -> R<BuildId> {
        if let Some(name) = &self.default_build {
            return Ok(BuildId::user(name.clone()));
        }
        let store = self.agent.store();
        let mut newest: Option<(std::time::SystemTime, String)> = None;
        for name in store.list(&Owner::User)? {
            let id = BuildId::user(name.clone());
            let t = std::fs::metadata(store.dir(&id)?.join(history::BUILD_FILE))
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            if newest.as_ref().is_none_or(|(n, _)| t > *n) {
                newest = Some((t, name));
            }
        }
        let id = match newest {
            Some((_, name)) => BuildId::user(name),
            None => self.new_build(&json!({ "cmd": "newBuild" }))?.0,
        };
        self.default_build = Some(id.name.clone());
        Ok(id)
    }

    /// Makes a new user build from a request that opens one
    /// ([`opens_a_build`]), under a name no build has; the build and the
    /// engine's answer
    fn new_build(&mut self, req: &J) -> R<(BuildId, J)> {
        let mut s = Dispatcher::typed(self.data);
        let a: J =
            serde_json::from_str(&s.request(&req.to_string())?).map_err(|e| e.to_string())?;
        if let Some(e) = a.get("error") {
            return Err(e.as_str().unwrap_or_default().to_string());
        }
        let save: J =
            serde_json::from_str(&s.request(r#"{"cmd":"saveXml"}"#)?).map_err(|e| e.to_string())?;
        let xml = save["ok"]["xml"]
            .as_str()
            .ok_or("saveXml gave no XML")?
            .to_string();
        let state: J =
            serde_json::from_str(&s.request(r#"{"cmd":"state"}"#)?).map_err(|e| e.to_string())?;
        let name = req["name"]
            .as_str()
            .filter(|n| !n.trim().is_empty())
            .or(state["ok"]["name"].as_str())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or("New build");
        let store = self.agent.store_mut();
        let id = store.free_name(name);
        let label = match req["cmd"].as_str() {
            Some("newBuild") => "new build".to_string(),
            Some("importCharacter") => label_of(req),
            _ => "import".to_string(),
        };
        store.add(&id, &xml, &label)?;
        self.backup.touched(&id.name);
        Ok((id, a))
    }

    /// Answers a client's message; `None` when [`Host::poll_login`] does
    fn ui(&mut self, client: u64, text: &str) -> Option<J> {
        let msg: J = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => return Some(json!({ "error": format!("not JSON: {e}") })),
        };
        // The user uses this client, unless it only looks again on a timer
        // or tells that the pointer left it, maybe for another page
        if !msg["host"].as_str().is_some_and(|h| POLLED.contains(&h))
            && !self.pointer_left(client, &msg)
            && let Some(c) = self.clients.get_mut(&client)
        {
            c.seen = Instant::now();
            self.active = Some(client);
        }
        let mut answer = match self.ask_ggg(client, &msg) {
            Some(Ok(then)) => {
                let id = msg["id"].clone();
                self.asked.push(Asked { client, id, then });
                return None;
            }
            Some(Err(e)) => json!({ "error": e }),
            None => match self.ui_answer(client, &msg) {
                Ok(v) => v,
                Err(e) => json!({ "error": e }),
            },
        };
        answer["id"] = msg["id"].clone();
        Some(answer)
    }

    /// The host requests GGG answers: `characters`, and `importCharacter`
    /// with the `name` of one of them, into the build shown
    fn ask_ggg(&mut self, client: u64, msg: &J) -> Option<R<Then>> {
        let now = online::now();
        match msg["host"].as_str()? {
            "characters" => Some(self.login.characters(now).map(Then::List)),
            "importCharacter" => Some((|| {
                let shown = self.clients.get(&client).and_then(|c| c.build.clone());
                let build = shown.ok_or("no build is open")?;
                let name = msg["args"]["name"]
                    .as_str()
                    .ok_or("importCharacter names a character")?;
                let options = msg["args"]["options"].clone();
                Ok(Then::Import(
                    build,
                    options,
                    self.login.character(name, now)?,
                ))
            })()),
            _ => None,
        }
    }

    /// Whether a message only tells that the pointer is over nothing now
    fn pointer_left(&self, client: u64, msg: &J) -> bool {
        let args = &msg["args"];
        msg["host"] == "context"
            && self.clients.get(&client).is_some_and(|c| {
                c.hovered.is_some()
                    && agent::ui::hovered(&args["hovered"]).is_none()
                    && c.tab.as_deref() == args["tab"].as_str()
                    && c.selection == agent::ui::selection(&args["selection"])
            })
    }

    fn ui_answer(&mut self, client: u64, msg: &J) -> R<J> {
        let build = self
            .clients
            .get(&client)
            .and_then(|c| c.build.clone())
            .ok_or("no build is open")?;
        if let Some(req) = msg.get("req") {
            if opens_a_build(req) {
                let (id, answer) = self.new_build(req)?;
                self.open(client, id.clone())?;
                let mut opened = json!({ "build": ui_name(&id) });
                // What of a character was left out
                if let Some(skipped) = answer["ok"].get("skipped") {
                    opened["skipped"] = skipped.clone();
                }
                return Ok(json!({ "ok": opened }));
            }
            let mut a = self.agent.engine(&build, req);
            let (version, name) = self.agent.version(&build).unwrap_or_default();
            a["version"] = json!(version);
            a["name"] = json!(name);
            return Ok(a);
        }
        let what = msg["host"]
            .as_str()
            .ok_or("a message is {\"req\": ...} or {\"host\": ...}")?;
        let req = &msg["args"];
        let ok = match what {
            "builds" => {
                let mut list = Vec::new();
                for name in self.agent.store().list(&Owner::User)? {
                    list.push(json!(name));
                }
                json!({ "builds": list, "current": ui_name(&build) })
            }
            "steps" => self.agent.steps(&build)?,
            "context" => {
                // What the user looks at, for `ui_context`: ids only, the
                // agent API names them
                let tab = req["tab"]
                    .as_str()
                    .filter(|t| agent::ui::TABS.contains(t))
                    .map(String::from);
                let selection = agent::ui::selection(&req["selection"]);
                let hovered = agent::ui::hovered(&req["hovered"]);
                if let Some(c) = self.clients.get_mut(&client) {
                    c.tab = tab;
                    c.selection = selection;
                    c.hovered = hovered;
                }
                json!({})
            }
            "history" => {
                let n = req["n"].as_u64().unwrap_or(50).min(500) as usize;
                // One more tells whether there are more
                let before = req["before"].as_str();
                let page = match before {
                    _ if req["named"] == true => Page::Named,
                    _ if req["loadout"].is_string() => Page::Loadout(
                        req["loadout"].as_str().unwrap_or_default().into(),
                        before.map(String::from),
                        n + 1,
                    ),
                    Some(v) => Page::Before(v.into(), n + 1),
                    None => Page::Last(n + 1),
                };
                let store = self.agent.store_mut();
                // Why it can't be read is in `error`
                let mut log = store.log_noted(&build, &page).unwrap_or_default();
                let more = !matches!(page, Page::Named) && log.len() > n;
                if more {
                    log.truncate(n);
                }
                let versions: Vec<J> = log
                    .into_iter()
                    .map(|e| {
                        json!({
                            "version": e.version,
                            "time": e.time,
                            "label": e.label,
                            "source": e.source,
                            "steps": e.steps,
                            "name": e.name,
                            "trailers": e.trailers.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                let backup = match build.owner {
                    Owner::User => self.backup.status(&build.name, store.dir(&build)?),
                    Owner::Agent(_) => None,
                };
                json!({
                    "backup": backup.map(|(last, error)| json!({
                        "time": last.as_ref().map(|l| l.time),
                        "version": last.as_ref().map(|l| l.version.as_str()),
                        "branch": last.as_ref().map(|l| &l.branch),
                        "error": error,
                    })),
                    "build": ui_name(&build),
                    "enabled": store.has_history(),
                    "pending": store.pending(&build),
                    "error": store.failing(&build),
                    "versions": versions,
                    "more": more,
                })
            }
            "nameVersion" => {
                let v = req["version"]
                    .as_str()
                    .ok_or("nameVersion names a version")?;
                let name = req["name"].as_str().unwrap_or_default();
                self.agent.store_mut().name_version(&build, v, name)?;
                json!({})
            }
            "compareVersion" => {
                // Beside the build in the Compare tab, no change of it
                let v = req["version"]
                    .as_str()
                    .ok_or("compareVersion names a version")?;
                let xml = self.agent.store().read_version(&build, v)?;
                let label = req["label"].as_str().unwrap_or(v);
                let req = json!({ "cmd": "compareImport", "xml": xml, "label": label });
                let a = self.agent.engine(&build, &req);
                if let Some(e) = a.get("error") {
                    return Err(e.as_str().unwrap_or_default().to_string());
                }
                if a["ok"]["imported"] != true {
                    return Err("that version can't be loaded".into());
                }
                json!({})
            }
            "newHistory" => {
                // It has the repository's files open
                self.backup.stop();
                let old = self.agent.store_mut().start_new_history(&build)?;
                if build.owner == Owner::User {
                    self.backup.touched(&build.name);
                }
                json!({ "old": old })
            }
            "restore" => {
                let v = req["version"].as_str().ok_or("restore names a version")?;
                let a = match req["loadout"].as_str() {
                    Some(l) => self.agent.restore_loadout_by_user(&build, v, l),
                    None => self.agent.restore_by_user(&build, v),
                };
                if let Some(e) = a.get("error") {
                    return Err(e.as_str().unwrap_or_default().to_string());
                }
                a["ok"].clone()
            }
            "import" => {
                let a = self.agent.import_by_user(&build, req);
                if let Some(e) = a.get("error") {
                    return Err(e.as_str().unwrap_or_default().to_string());
                }
                a["ok"].clone()
            }
            "agents" => self.agent_dirs()?,
            "keep" => {
                let from = parse_name(req["build"].as_str().ok_or("keep names a build")?)?;
                if from.owner == Owner::User {
                    return Err("keep takes a build of an agent directory".into());
                }
                let name = req["name"].as_str().unwrap_or(&from.name).to_string();
                self.agent.close(&from);
                let (to, warning) = self.agent.store_mut().keep(&from, &name)?;
                self.backup.touched(&to.name);
                self.moved(|b| *b == from, Some(&to))?;
                json!({ "build": ui_name(&to), "warning": warning })
            }
            // All but those of connected agents, unless one is named
            "clean" => self.admin(&json!({ "clean": req["dir"] }))?,
            "putBack" => {
                let name = req["name"].as_str().ok_or("putBack names a directory")?;
                json!({ "dir": self.agent.store_mut().put_back(name)? })
            }
            "jobs" => {
                let named = |(id, mut job): (BuildId, J)| {
                    job["build"] = json!(ui_name(&id));
                    job
                };
                let jobs: Vec<J> = self.agent.jobs().into_iter().map(named).collect();
                json!({ "jobs": jobs })
            }
            "cancel_job" => {
                let id = req["job"].as_str().ok_or("cancel_job takes a job's id")?;
                json!({ "cancelled": self.agent.cancel_job(id) })
            }
            "connections" => match &self.registry {
                Some(r) => json!({ "connections": r.list() }),
                None => json!({ "connections": [] }),
            },
            "disconnect" => {
                let id = req["id"]
                    .as_u64()
                    .ok_or("disconnect takes a connection's id")?;
                let r = self.registry.as_ref().ok_or("no connections")?;
                json!({ "closed": r.disconnect(id) })
            }
            "revoke" => {
                let t = req["token"].as_str().ok_or("revoke takes a token's id")?;
                let tokens = self.tokens.as_ref().ok_or("no tokens on this host")?;
                if !tokens.revoke(t)? {
                    return Err(format!("no token {t}"));
                }
                let closed = self.registry.as_ref().map_or(0, |r| r.disconnect_token(t));
                json!({ "revoked": t, "closed": closed })
            }
            "settings" => {
                let path = self.settings.as_ref().ok_or("no settings file")?;
                let s = settings::Settings::load(path).map_err(|e| e.to_string())?;
                self.settings_json(path, &s)?
            }
            "setSettings" => {
                let path = self.settings.clone().ok_or("no settings file")?;
                let mut s = settings::Settings::load(&path).map_err(|e| e.to_string())?;
                let backup = s.history.backup.clone();
                let online = s.online.clone();
                for (key, field) in [
                    ("history.enabled", "enabled"),
                    ("history.git", "git"),
                    ("history.gitConfig", "gitConfig"),
                    ("history.backup", "backup"),
                    ("online.prices", "prices"),
                    ("online.contact", "contact"),
                    ("online.clientId", "clientId"),
                ] {
                    let v = match &req[field] {
                        J::Null => continue,
                        J::String(t) => t.clone(),
                        v => v.to_string(),
                    };
                    s.set(key, &v).map_err(|e| e.to_string())?;
                }
                if s.online.wanted() {
                    online::ggg::check_contact(&s.online.contact)?;
                }
                s.save(&path).map_err(|e| e.to_string())?;
                // At once, unless it is as it was: `--backup` may differ
                if s.history.backup != backup {
                    self.set_backup(&s.history.backup)?;
                    // The pages look again
                    for (k, c) in &self.clients {
                        if let Some(b) = &c.build {
                            let v =
                                json!({ "event": "backup", "build": ui_name(b), "error": null });
                            self.send(*k, &v);
                        }
                    }
                }
                if s.online != online {
                    self.set_online(&s.online)?;
                }
                self.settings_json(&path, &s)?
            }
            // The login with GGG: where it stands, the address the user
            // logs in at, and its end. The event `login` tells of changes.
            "loginState" => {
                let mut v = self.login.state(online::now());
                v["notice"] = json!(online::NOTICE);
                v
            }
            "login" => json!({ "url": self.login.start()? }),
            "logOut" => {
                self.login.log_out();
                json!({})
            }
            // Newer ones being fetched are told of with an event, `prices`
            "prices" => {
                let league = req["league"].as_str();
                let mut p = self.prices.borrow_mut();
                if p.on() {
                    let mut v = p.answer(league, None, usize::MAX, online::now())?;
                    v["on"] = json!(true);
                    v
                } else {
                    json!({ "on": false })
                }
            }
            // How it went comes as an event, `backupTry`
            "tryBackup" => {
                let remote = req["remote"].as_str().ok_or("tryBackup has a remote")?;
                let store = self.agent.store();
                let names = store.list(&Owner::User)?.into_iter();
                let dirs = names.filter_map(|n| store.dir(&BuildId::user(n)).ok());
                self.backup.start_try(remote, dirs.collect())?;
                json!({})
            }
            "open" => {
                let name = req["build"].as_str().ok_or("open names a build")?;
                let id = parse_name(name)?;
                if self.agent.store().read(&id)?.is_none() {
                    return Err(format!("no build {name}"));
                }
                self.open(client, id.clone())?;
                let (version, v) = self.agent.version(&id)?;
                json!({ "build": ui_name(&id), "version": version, "name": v })
            }
            other => return Err(format!("no host request {other:?}")),
        };
        Ok(json!({ "ok": ok }))
    }

    /// The history's settings, what git they give, and whether the host
    /// keeps a history now (settings take effect when it starts)
    fn settings_json(&self, path: &std::path::Path, s: &settings::Settings) -> R<J> {
        let h = &s.history;
        let git = match h.git() {
            Ok(Some(g)) => json!({ "ok": format!("{} ({})", g.program().display(), g.version()) }),
            Ok(None) => json!({ "ok": "off" }),
            Err(e) => json!({ "error": e.to_string() }),
        };
        Ok(json!({
            "file": path.display().to_string(),
            "enabled": h.enabled,
            "git": h.git,
            "gitConfig": h.git_config,
            "backup": h.backup,
            "prices": s.online.prices,
            "contact": s.online.contact,
            "clientId": s.online.client_id,
            "found": git,
            "active": self.agent.store().has_history(),
        }))
    }

    /// The agent directories with their builds and sizes, and what is in the
    /// trash
    fn agent_dirs(&mut self) -> R<J> {
        let store = self.agent.store();
        let mut dirs = Vec::new();
        for d in store.agent_dirs()? {
            let mut builds = Vec::new();
            let mut total = 0;
            for name in store.list(&Owner::Agent(d.clone()))? {
                let id = BuildId::agent(d.clone(), name.clone());
                let size = store.size(&id)?;
                total += size;
                builds.push(json!({ "name": name, "build": ui_name(&id), "size": size }));
            }
            dirs.push(json!({ "dir": d, "builds": builds, "size": total }));
        }
        let trash: Vec<J> = self
            .agent
            .store()
            .trash()?
            .into_iter()
            .map(|(dir, builds, size)| json!({ "dir": dir, "builds": builds, "size": size }))
            .collect();
        Ok(json!({ "dirs": dirs, "trash": trash }))
    }

    /// Clients that showed a build that moved show it where it went, or
    /// the first build
    fn moved(&mut self, gone: impl Fn(&BuildId) -> bool, to: Option<&BuildId>) -> R<()> {
        let showing: Vec<u64> = self
            .clients
            .iter()
            .filter(|(_, c)| c.build.as_ref().is_some_and(&gone))
            .map(|(k, _)| *k)
            .collect();
        for k in showing {
            let id = match to {
                Some(t) => t.clone(),
                None => self.initial_build()?,
            };
            self.open(k, id)?;
        }
        Ok(())
    }

    /// Shows a build in a client
    fn open(&mut self, client: u64, id: BuildId) -> R<()> {
        let (version, name) = self.agent.version(&id)?;
        if let Some(c) = self.clients.get_mut(&client) {
            if c.build.as_ref() != Some(&id) {
                c.selection = None;
                c.hovered = None;
            }
            c.build = Some(id.clone());
        }
        self.send(
            client,
            &json!({
                "event": "open",
                "build": ui_name(&id),
                "version": version,
                "name": name,
                "historyError": self.agent.store().failing(&id),
            }),
        );
        Ok(())
    }
}
