//! The builds directory, with each build's history:
//!
//! ```text
//! <builds>/
//!   <name>/build.xml                 the user's builds, a git repository each
//!   agents/<agent dir>/<name>/...    the agents' builds, the same way
//! ```
//!
//! Every agent step is committed with `Recorder::agent_step` before the
//! store returns. Without git the files are still written, and there is
//! no history. Nothing here deletes a build or rewrites its history.
//!
//! Other programs may write a build's file too. It is compared with what
//! was last saved when a build is opened, while it is open and before
//! every save, and what they wrote is committed as a version of its own
//! (`Source: outside`) before anything goes over it.

use agent::store::{BuildId, Edit, Entry, Outside, Owner, Result, Step, Store};
use history::{BUILD_FILE, BuildRepo, Git, Message, Recorder, Source};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// The directory of the agents' builds in the builds directory; no user's
/// build has this name
pub const AGENTS_DIR: &str = "agents";
/// Where cleaned up agent directories go, which only the user empties; no
/// user's build has this name either
pub const TRASH_DIR: &str = "trash";

/// Whether a name is one of the builds directory's own, never a build's
pub fn reserved(name: &str) -> bool {
    name == AGENTS_DIR || name == TRASH_DIR
}

/// Whether no new build may get this name: [`reserved`] in any case, as
/// `Agents` is the directory `agents` on Windows and macOS. One that is
/// there already, on Linux, can still be opened.
pub fn reserved_for_new(name: &str) -> bool {
    [AGENTS_DIR, TRASH_DIR]
        .iter()
        .any(|r| name.eq_ignore_ascii_case(r))
}

/// How long a file that doesn't look like a whole build is left alone, as
/// another program may still be writing it
const UNFINISHED: Duration = Duration::from_secs(2);

/// How old a file's time must be to tell a change made after it: some
/// systems only count in steps of up to two seconds
const FRESH: Duration = Duration::from_secs(3);

/// Labels of the versions other programs made
const FOUND_OPENING: &str = "changed outside PoB, found when it was opened";
const FOUND_RUNNING: &str = "changed outside PoB";

pub struct FsStore {
    root: PathBuf,
    git: Option<Git>,
    recorders: HashMap<BuildId, Recorder>,
    /// Commits of builds since closed, not yet taken ([`Store::made`])
    made: HashMap<BuildId, Vec<(String, u64)>>,
    /// The builds' files as last read or written
    files: HashMap<BuildId, Known>,
    /// Outside versions a save went on top of, until they are told
    overtaken: HashMap<BuildId, (Option<String>, String)>,
    /// The builds whose history fails now
    failing: BTreeMap<BuildId, Failure>,
    /// Builds whose history began to fail, or works again, since
    /// [`FsStore::take_health`]
    health: BTreeSet<BuildId>,
    /// Git's clean-ups of builds closed, which may still run
    gc: HashMap<BuildId, std::process::Child>,
    quiet: Option<Duration>,
}

/// Why a build's history fails
#[derive(PartialEq)]
struct Failure {
    error: String,
    /// It can't be read, which a commit that works doesn't mend
    reading: bool,
}

/// A build's file as last read or written
struct Known {
    bytes: Vec<u8>,
    stat: Option<Stat>,
    /// It changed just before it was read: another change may give it the
    /// same time and size, so these don't tell yet
    fresh: bool,
    /// Since when it is seen half written
    unfinished: Option<(Stat, Instant)>,
}

/// Tells most changes of a file without reading it
type Stat = (SystemTime, u64);

fn stat(file: &Path) -> Option<Stat> {
    let m = std::fs::metadata(file).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// A file's bytes; `None` when there is no such file
fn read_file(file: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(file) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

impl FsStore {
    /// The builds in `root`; `git` keeps their history, `None` keeps none
    pub fn new(root: impl Into<PathBuf>, git: Option<Git>) -> FsStore {
        FsStore {
            root: root.into(),
            git,
            recorders: HashMap::new(),
            made: HashMap::new(),
            files: HashMap::new(),
            overtaken: HashMap::new(),
            failing: BTreeMap::new(),
            health: BTreeSet::new(),
            gc: HashMap::new(),
            quiet: None,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn git(&self) -> Option<&Git> {
        self.git.as_ref()
    }

    pub fn has_history(&self) -> bool {
        self.git.is_some()
    }

    fn owner_dir(&self, owner: &Owner) -> PathBuf {
        match owner {
            Owner::User => self.root.clone(),
            Owner::Agent(d) => self.root.join(AGENTS_DIR).join(d),
        }
    }

    /// A build's directory; its name is one directory, never a path
    pub fn dir(&self, id: &BuildId) -> Result<PathBuf> {
        let ok = !id.name.is_empty()
            && id.name != "."
            && id.name != ".."
            && !id.name.contains(['/', '\\'])
            && !(id.owner == Owner::User && reserved(&id.name));
        if let Owner::Agent(d) = &id.owner
            && (d.is_empty() || d == "." || d == ".." || d.contains(['/', '\\']))
        {
            return Err(format!("not an agent directory: {d:?}"));
        }
        if !ok {
            return Err(format!("not a build name: {:?}", id.name));
        }
        Ok(self.owner_dir(&id.owner).join(&id.name))
    }

    fn recorder(&mut self, id: &BuildId) -> Result<&mut Recorder> {
        if !self.recorders.contains_key(id) {
            // Made with its first commit, so failing to make it is a commit
            // that fails, not an edit
            let repo = match &self.git {
                Some(git) => Some(BuildRepo::at(git.clone(), self.dir(id)?)),
                None => None,
            };
            let mut r = Recorder::new(repo).with_totals(agent::totals);
            if let Some(q) = self.quiet {
                r = r.with_quiet(q);
            }
            self.recorders.insert(id.clone(), r);
        }
        Ok(self.recorders.get_mut(id).unwrap())
    }

    fn repo(&mut self, id: &BuildId) -> Result<Option<BuildRepo>> {
        Ok(self.recorder(id)?.repo().cloned())
    }

    fn save(&mut self, id: &BuildId, xml: &str, step: &Step) -> Result<Option<String>> {
        let source = if step.restore {
            Source::Restore
        } else if step.redo {
            Source::Redo
        } else if step.user {
            Source::User
        } else {
            Source::Agent(step.agent.clone())
        };
        let mut message = Message::new(source, step.label.clone());
        message.trailers = step.trailers.clone();
        self.found_before_saving(id)?;
        if self.git.is_some() {
            self.as_found(
                id,
                if step.user {
                    "as found before the import"
                } else {
                    "as found before the first agent step"
                },
            )?;
            // Commits it, then writes build.xml
            let made = self.recorder(id)?.agent_step(xml, &message);
            self.note(id, made.as_ref().err());
            match made {
                Ok(version) => {
                    self.saved(id, xml)?;
                    return Ok(version.map(|v| v.as_str().to_string()));
                }
                Err(e) if !step.by_user => return Err(e.to_string()),
                // The user's own is saved all the same, and committed once
                // the history works again
                Err(_) => {
                    if let Some(k) = self.files.get(id) {
                        self.set_aside(id, &k.bytes)?;
                    }
                    self.write(id, xml)?;
                    self.recorder(id)?.found(xml, message);
                    return Ok(None);
                }
            }
        }
        self.write(id, xml)?;
        Ok(None)
    }

    /// A build that has no history yet is committed as it was found first,
    /// so the first step can be undone from it
    fn as_found(&mut self, id: &BuildId, label: &str) -> Result<()> {
        let Some(found) = self.files.get(id).map(|k| k.bytes.clone()) else {
            return Ok(());
        };
        let rec = self.recorder(id)?;
        if !rec.is_pending() && rec.repo().is_some_and(|r| matches!(r.head(), Ok(None))) {
            rec.found(found, Message::user(label));
            // Now: only this process has it once the file changes
            let made = rec.flush();
            self.note(id, made.as_ref().err());
        }
        Ok(())
    }

    /// Copies what the file holds aside when it is a version found whose
    /// commit fails, as the next save goes over it
    fn keep_held(&mut self, id: &BuildId) -> Result<()> {
        if let (Some(r), Some(k)) = (self.recorders.get(id), self.files.get(id))
            && r.holds_found(&k.bytes)
        {
            self.set_aside(id, &k.bytes)?;
        }
        Ok(())
    }

    /// Reads a build's file and, when another program changed it since it
    /// was last read or written, commits what it holds as a version of its
    /// own, after the user's edits that wait. `Some` when a build known
    /// before changed; the bytes are then in `files`.
    ///
    /// A commit that fails is tried again before the next one; until then
    /// the version waits in memory ([`Recorder::holds_found`]).
    fn look(&mut self, id: &BuildId) -> Result<Option<Found>> {
        let file = self.dir(id)?.join(BUILD_FILE);
        // Before reading: a change in between is seen the next time
        let now = stat(&file);
        let Some(bytes) = read_file(&file)? else {
            return Ok(None);
        };
        let known = self.files.get(id);
        if let Some(k) = known
            && k.bytes == bytes
        {
            self.know(id, bytes, now);
            return Ok(None);
        }
        let before = known.map(|k| k.bytes.clone());
        let mut found = Found::default();
        let has_repo = self.dir(id)?.join(".git").exists();
        // Without a history yet, a build opened is committed as found by
        // the first save
        if self.git.is_some() && (has_repo || before.is_some()) {
            let rec = self.recorder(id)?;
            found.waiting = rec.has_edits();
            let head = rec.repo().map(|r| (r, r.head()));
            if !rec.is_pending()
                && let Some((repo, Ok(Some(v)))) = &head
                && repo.read_bytes(v).is_ok_and(|b| b == bytes)
            {
                // The newest version, as it should be when a build is opened
                found.commit = Some(v.as_str().to_string());
                self.note(id, None);
                self.know(id, bytes, now);
                return Ok(before.map(|_| found));
            }
            let empty = matches!(head, Some((_, Ok(None))));
            if empty && !rec.is_pending() {
                match &before {
                    Some(b) => rec.found(b.clone(), Message::user("as found")),
                    None => rec.found(bytes.clone(), Message::user("as found")),
                }
            }
            if !empty || before.is_some() {
                let label = match before {
                    Some(_) => FOUND_RUNNING,
                    None => FOUND_OPENING,
                };
                rec.found(bytes.clone(), Message::new(Source::Outside, label));
            }
            let made = rec.flush();
            self.note(id, made.as_ref().err());
            found.commit = made.ok().flatten().map(|v| v.as_str().to_string());
        }
        self.know(id, bytes, now);
        Ok(before.map(|_| found))
    }

    fn know(&mut self, id: &BuildId, bytes: impl Into<Vec<u8>>, stat: Option<Stat>) {
        let known = Known {
            bytes: bytes.into(),
            stat,
            fresh: stat.is_none_or(|(at, _)| {
                at.elapsed().is_ok_and(|e| e < FRESH) || at > SystemTime::now()
            }),
            unfinished: None,
        };
        self.files.insert(id.clone(), known);
    }

    /// The build's file holds `xml` now, written by us
    fn saved(&mut self, id: &BuildId, xml: &str) -> Result<()> {
        let at = stat(&self.dir(id)?.join(BUILD_FILE));
        self.know(id, xml, at);
        Ok(())
    }

    /// The look before every save: what is found then is overtaken by it
    fn found_before_saving(&mut self, id: &BuildId) -> Result<()> {
        if let Some(found) = self.look(id)? {
            let kept = self.keep_outside(id)?;
            self.overtaken.insert(id.clone(), (found.commit, kept));
        }
        Ok(())
    }

    /// Writes a build's file, whole, moved into place
    fn write(&mut self, id: &BuildId, xml: &str) -> Result<()> {
        let dir = self.dir(id)?;
        let file = dir.join(BUILD_FILE);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        history::write(&file, xml.as_bytes()).map_err(|e| e.to_string())?;
        self.saved(id, xml)
    }

    /// Copies what a build's file holds beside it, as `outside-<n>.xml`,
    /// for a version the history can't take; the copy's name
    fn set_aside(&self, id: &BuildId, bytes: &[u8]) -> Result<String> {
        let dir = self.dir(id)?;
        for n in 1.. {
            let name = format!("outside-{n}.xml");
            let path = dir.join(&name);
            match read_file(&path)? {
                Some(b) if b == bytes => return Ok(name),
                Some(_) => {}
                None => {
                    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
                    return Ok(name);
                }
            }
        }
        unreachable!()
    }
}

/// What a look at a build's file found
#[derive(Default)]
struct Found {
    /// Its version in the history, if one was made
    commit: Option<String>,
    /// Whether the user's edits still waited to be committed
    waiting: bool,
}

/// Which versions [`FsStore::log_noted`] gives
pub enum Page {
    /// The last ones, this many
    Last(usize),
    /// This many before a version
    Before(String, usize),
    /// Those with a name
    Named,
    /// This many that changed a loadout, before a version if one is given
    Loadout(String, Option<String>, usize),
}

/// Commits as [`Store::made`] gives them
fn hashed(made: Vec<(history::Version, Vec<u8>)>) -> impl Iterator<Item = (String, u64)> {
    made.into_iter()
        .map(|(v, b)| (v.as_str().to_string(), agent::content_hash(&b)))
}

impl Store for FsStore {
    fn list(&self, owner: &Owner) -> Result<Vec<String>> {
        let dir = self.owner_dir(owner);
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.path().join(BUILD_FILE).is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !(*owner == Owner::User && reserved(n)))
            .collect();
        names.sort();
        Ok(names)
    }

    fn read(&self, id: &BuildId) -> Result<Option<String>> {
        let file = self.dir(id)?.join(BUILD_FILE);
        match std::fs::read_to_string(&file) {
            Ok(x) => Ok(Some(x)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", file.display())),
        }
    }

    fn create(&mut self, id: &BuildId, xml: &str, step: &Step) -> Result<Option<String>> {
        if self.dir(id)?.join(BUILD_FILE).exists() {
            return Err(format!("a build {} exists already", id.name));
        }
        self.save(id, xml, step)
    }

    fn commit(&mut self, id: &BuildId, xml: &str, step: &Step) -> Result<Option<String>> {
        if !self.dir(id)?.join(BUILD_FILE).exists() {
            return Err(format!("no build {}", id.name));
        }
        self.save(id, xml, step)
    }

    fn head(&mut self, id: &BuildId) -> Option<String> {
        if !self.dir(id).ok()?.join(".git").exists() {
            return None;
        }
        // What the file holds was committed when it was opened, or waits
        let rec = self.recorder(id).ok()?;
        if rec.is_pending() {
            return None;
        }
        let v = rec.repo()?.head().ok()??;
        Some(v.as_str().to_string())
    }

    fn made(&mut self, id: &BuildId) -> Vec<(String, u64)> {
        let mut made = self.made.remove(id).unwrap_or_default();
        if let Some(r) = self.recorders.get_mut(id) {
            made.extend(hashed(r.take_made()));
        }
        made
    }

    fn pending(&self, id: &BuildId) -> bool {
        self.recorders.get(id).is_some_and(Recorder::is_pending)
    }

    fn user_edit(&mut self, id: &BuildId, xml: &str, edit: &Edit) -> Result<()> {
        let file = self.dir(id)?.join(BUILD_FILE);
        if !file.exists() {
            return Err(format!("no build {}", id.name));
        }
        self.found_before_saving(id)?;
        if self.git.is_some() {
            // So the user's first edit can be undone from the history too
            self.as_found(id, "as found before the first edit")?;
            self.keep_held(id)?;
        }
        // The file is saved at once; its commit waits for the user's next
        // edits (`Recorder`)
        self.write(id, xml)?;
        let edit = history::Edit {
            area: edit.area.into(),
            label: edit.label.into(),
            before: edit.before.into(),
            after: edit.after.into(),
            trailers: (edit.loadouts.iter())
                .map(|l| (agent::LOADOUT.into(), l.clone()))
                .collect(),
        };
        self.recorder(id)?.user_edit(xml, edit);
        Ok(())
    }

    fn log(&self, id: &BuildId, n: usize) -> Result<Vec<Entry>> {
        self.page(id, &Page::Last(n))
    }

    fn read_version(&self, id: &BuildId, version: &str) -> Result<String> {
        let git = self.git.as_ref().ok_or("there is no history: git is off")?;
        let repo = BuildRepo::open(git.clone(), self.dir(id)?).map_err(|e| e.to_string())?;
        let v = repo.resolve(version).map_err(|e| e.to_string())?;
        repo.read(&v).map_err(|e| e.to_string())
    }

    fn open(&mut self, id: &BuildId) -> Result<Option<String>> {
        // As if it were never seen: compared with the history
        self.files.remove(id);
        self.look(id)?;
        self.read(id)
    }

    fn outside(&mut self, id: &BuildId) -> Result<Option<Outside>> {
        let file = self.dir(id)?.join(BUILD_FILE);
        let now = stat(&file);
        let Some(known) = self.files.get_mut(id) else {
            return Ok(None);
        };
        let Some(at) = now else { return Ok(None) };
        if known.stat == now && !known.fresh {
            return Ok(None);
        }
        if !read_file(&file)?.is_some_and(|b| looks_whole(&b)) {
            // Another program may still be writing it
            match known.unfinished {
                Some((s, since)) if s == at && since.elapsed() >= UNFINISHED => {}
                Some((s, _)) if s == at => return Ok(None),
                _ => {
                    known.unfinished = Some((at, Instant::now()));
                    return Ok(None);
                }
            }
        }
        let Some(found) = self.look(id)? else {
            return Ok(None);
        };
        let known = &self.files[id];
        Ok(Some(Outside {
            xml: String::from_utf8(known.bytes.clone()).ok(),
            commit: found.commit,
            waiting: found.waiting,
        }))
    }

    fn keep_outside(&mut self, id: &BuildId) -> Result<String> {
        let Some(known) = self.files.get(id) else {
            return Ok("in the history".into());
        };
        let in_history = self
            .recorders
            .get(id)
            .is_some_and(|r| r.is_enabled() && !r.holds_found(&known.bytes));
        if in_history {
            return Ok("in the history".into());
        }
        let name = self.set_aside(id, &known.bytes)?;
        Ok(format!("in {name} beside the build's file"))
    }

    fn overtaken(&mut self, id: &BuildId) -> Option<(Option<String>, String)> {
        self.overtaken.remove(id)
    }

    fn closed(&mut self, id: &BuildId) {
        if let Err(e) = self.release(id) {
            eprintln!("pob host: {}: the history: {e}", id.name);
        }
        self.start_gc(id);
    }
}

impl FsStore {
    /// Commits the user's edits that waited long enough; call it often.
    /// The versions committed, by build.
    pub fn tick(&mut self) -> Vec<(BuildId, String)> {
        let mut out = Vec::new();
        let mut failed = Vec::new();
        for (id, r) in &mut self.recorders {
            match r.tick() {
                Ok(Some(v)) => out.push((id.clone(), v.as_str().to_string())),
                Ok(None) => {}
                Err(e) => failed.push((id.clone(), e)),
            }
        }
        for (id, _) in &out {
            self.note(id, None);
        }
        for (id, e) in failed {
            self.note(&id, Some(&e));
        }
        out
    }

    /// Notes whether a build's last commit went well
    fn note(&mut self, id: &BuildId, error: Option<&history::Error>) {
        self.health_is(id, error.map(|e| e.to_string()), false);
    }

    fn health_is(&mut self, id: &BuildId, error: Option<String>, reading: bool) {
        let was = self.failing.get(id);
        match error {
            Some(error) => {
                let now = Failure { error, reading };
                if was == Some(&now) {
                    return;
                }
                eprintln!("pob host: {}: the history: {}", id.name, now.error);
                self.failing.insert(id.clone(), now);
            }
            None if was.is_some_and(|f| f.reading == reading) => {
                self.failing.remove(id);
            }
            None => return,
        }
        self.health.insert(id.clone());
    }

    /// Versions of a build, newest first; empty without a history
    fn page(&self, id: &BuildId, page: &Page) -> Result<Vec<Entry>> {
        let Some(git) = &self.git else {
            return Ok(Vec::new());
        };
        let dir = self.dir(id)?;
        if !dir.join(".git").exists() {
            return Ok(Vec::new());
        }
        let repo = BuildRepo::open(git.clone(), dir).map_err(|e| e.to_string())?;
        let log = match page {
            Page::Last(n) => repo.log(*n),
            Page::Before(v, n) => repo.resolve(v).and_then(|v| repo.log_before(Some(&v), *n)),
            Page::Named => repo.named(),
            Page::Loadout(l, before, n) => before
                .as_ref()
                .map(|v| repo.resolve(v))
                .transpose()
                .and_then(|v| repo.log_with((agent::LOADOUT, l), v.as_ref(), *n)),
        };
        Ok(log
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|e| Entry {
                version: e.version.as_str().to_string(),
                time: e.time,
                label: e.label,
                source: e.source.to_string(),
                trailers: e.trailers,
                steps: e.steps,
                name: e.name,
            })
            .collect())
    }

    /// Names a version, or takes its name away when `name` is empty
    pub fn name_version(&mut self, id: &BuildId, version: &str, name: &str) -> Result<()> {
        let repo = self.repo(id)?.ok_or("there is no history: git is off")?;
        let v = repo.resolve(version).map_err(|e| e.to_string())?;
        repo.set_name(&v, name).map_err(|e| e.to_string())
    }

    /// Versions of a build, noting whether the history can be read
    pub fn log_noted(&mut self, id: &BuildId, page: &Page) -> Result<Vec<Entry>> {
        let log = self.page(id, page);
        self.health_is(id, log.as_ref().err().cloned(), true);
        log
    }

    fn works(&mut self, id: &BuildId) {
        if self.failing.remove(id).is_some() {
            self.health.insert(id.clone());
        }
    }

    /// Why a build's history fails now, if it does
    pub fn failing(&self, id: &BuildId) -> Option<&str> {
        self.failing.get(id).map(|f| f.error.as_str())
    }

    /// The builds whose history began to fail, or works again, since the
    /// last call, with why
    pub fn take_health(&mut self) -> Vec<(BuildId, Option<String>)> {
        std::mem::take(&mut self.health)
            .into_iter()
            .map(|id| {
                let e = self.failing(&id).map(String::from);
                (id, e)
            })
            .collect()
    }

    /// Starts a new history for a build whose history fails: sets the old
    /// repository aside under another name and commits the build as it is,
    /// after what still waited. The old one's name.
    pub fn start_new_history(&mut self, id: &BuildId) -> Result<Option<String>> {
        if self.git.is_none() {
            return Err("there is no history: git is off".into());
        }
        // Tried once more: nothing is set aside that works
        let rec = self.recorder(id)?;
        let works = rec
            .flush()
            .and_then(|_| rec.repo().map_or(Ok(vec![]), |r| r.log(usize::MAX)));
        if works.is_ok() {
            self.works(id);
            return Err("the history works again: nothing was set aside".into());
        }
        let repo = rec.repo().expect("git is on").clone();
        let old = match repo.exists() {
            true => Some(repo.set_aside().map_err(|e| e.to_string())?),
            false => None,
        };
        let file = self.files.get(id).map(|k| k.bytes.clone());
        let rec = self.recorder(id)?;
        if let Some(b) = file {
            rec.found(b, Message::user("as found: a new history"));
        }
        let made = rec.flush();
        self.works(id);
        self.note(id, made.as_ref().err());
        made.map_err(|e| e.to_string())?;
        Ok(old)
    }

    /// Commits a build's waiting edits now and forgets its recorder (its
    /// directory is moved, say). When that fails nothing is lost: the edits
    /// are in the build's file, and a version only we still have is copied
    /// beside it.
    pub fn release(&mut self, id: &BuildId) -> Result<()> {
        self.files.remove(id);
        self.overtaken.remove(id);
        self.failing.remove(id);
        // Git's clean-up has files open, which stops a move on Windows
        if let Some(mut gc) = self.gc.remove(id) {
            let _ = gc.wait();
        }
        let Some(mut r) = self.recorders.remove(id) else {
            return Ok(());
        };
        let made = r.flush().map(|_| ()).map_err(|e| e.to_string());
        self.made
            .entry(id.clone())
            .or_default()
            .extend(hashed(r.take_made()));
        if made.is_err() {
            let held: Vec<Vec<u8>> = r.held().map(<[u8]>::to_vec).collect();
            r.forget();
            let now = read_file(&self.dir(id)?.join(BUILD_FILE))?;
            for h in held.iter().filter(|h| now.as_ref() != Some(*h)) {
                self.set_aside(id, h)?;
            }
        }
        made
    }

    /// Has git clean up a build's repository, now that it is closed
    fn start_gc(&mut self, id: &BuildId) {
        self.gc
            .retain(|_, c| !matches!(c.try_wait(), Ok(Some(_)) | Err(_)));
        if let (Some(git), Ok(dir)) = (&self.git, self.dir(id)) {
            let repo = BuildRepo::at(git.clone(), dir);
            if repo.exists()
                && !self.gc.contains_key(id)
                && let Ok(c) = repo.start_gc()
            {
                self.gc.insert(id.clone(), c);
            }
        }
    }

    /// Waits `quiet` before committing the user's edits of builds opened
    /// from now on (tests)
    pub fn set_quiet(&mut self, quiet: Duration) {
        self.quiet = Some(quiet);
    }

    /// Adds a user's build, committed at once; an error if one by that
    /// name exists
    pub fn add(&mut self, id: &BuildId, xml: &str, label: &str) -> Result<()> {
        if self.dir(id)?.join(BUILD_FILE).exists() {
            return Err(format!("a build {} exists already", id.name));
        }
        if id.owner == Owner::User && reserved_for_new(&id.name) {
            return Err(format!("not a build name: {:?}", id.name));
        }
        self.write(id, xml)?;
        let rec = self.recorder(id)?;
        rec.user_edit(xml, history::Edit::new("", label));
        rec.flush().map(|_| ()).map_err(|e| e.to_string())
    }

    /// A name for a new build of the user's: `name`, or the next free
    /// `name (2)`
    pub fn free_name(&self, name: &str) -> BuildId {
        BuildId::user(history::free_name(name, |n| {
            reserved_for_new(n) || self.root.join(n).exists()
        }))
    }

    /// The agent directories, by name, sorted
    pub fn agent_dirs(&self) -> Result<Vec<String>> {
        directories(&self.root.join(AGENTS_DIR))
    }

    /// The bytes a build's directory holds, its history with it
    pub fn size(&self, id: &BuildId) -> Result<u64> {
        Ok(dir_size(&self.dir(id)?))
    }

    /// Keeps an agent's build: moves its repository, with its history,
    /// among the user's builds as `name`, or the next free `name (2)`. Its
    /// new name, and why its last changes couldn't be committed, if so.
    pub fn keep(&mut self, from: &BuildId, name: &str) -> Result<(BuildId, Option<String>)> {
        if from.owner == Owner::User {
            return Err(format!("{} is a build of yours already", from.name));
        }
        let src = self.dir(from)?;
        if !src.join(BUILD_FILE).is_file() {
            return Err(format!("no build {}", from.name));
        }
        let to = self.free_name(name);
        let warning = self.release(from).err();
        let dest = self.dir(&to)?;
        history::rename(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))?;
        Ok((to, warning))
    }

    /// Cleans up an agent directory: moves it, with what is left in it,
    /// into `trash/`, which only the user empties. Where it went, and why
    /// last changes in it couldn't be committed, if so.
    pub fn clean(&mut self, dir: &str) -> Result<(PathBuf, Option<String>)> {
        let owner = Owner::Agent(dir.to_string());
        let probe = BuildId {
            owner: owner.clone(),
            name: "x".into(),
        };
        let src = self.dir(&probe)?.parent().unwrap().to_path_buf();
        if !src.is_dir() {
            return Err(format!("no agent directory {dir}"));
        }
        let gone: BTreeSet<BuildId> = (self.recorders.keys())
            .chain(self.gc.keys())
            .filter(|id| id.owner == owner)
            .cloned()
            .collect();
        let mut warnings = Vec::new();
        for id in gone {
            if let Err(e) = self.release(&id) {
                warnings.push(format!("{}: {e}", id.name));
            }
        }
        let trash = self.root.join(TRASH_DIR);
        std::fs::create_dir_all(&trash).map_err(|e| format!("{}: {e}", trash.display()))?;
        let dest = free_dir(&trash, dir);
        history::rename(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))?;
        Ok((dest, (!warnings.is_empty()).then(|| warnings.join("; "))))
    }

    /// The directories in the trash, by name, sorted, each with its builds
    /// and the bytes it holds
    pub fn trash(&self) -> Result<Vec<(String, Vec<String>, u64)>> {
        let trash = self.root.join(TRASH_DIR);
        directories(&trash)?
            .into_iter()
            .map(|name| {
                let dir = trash.join(&name);
                let builds = directories(&dir)?
                    .into_iter()
                    .filter(|b| dir.join(b).join(BUILD_FILE).is_file())
                    .collect();
                Ok((name, builds, dir_size(&dir)))
            })
            .collect()
    }

    /// Puts a directory of the trash back among the agent directories,
    /// under the name it had if that is free; its name there
    pub fn put_back(&mut self, name: &str) -> Result<String> {
        let trash = self.root.join(TRASH_DIR);
        if !directories(&trash)?.iter().any(|d| d == name) {
            return Err(format!("no {name} in the trash"));
        }
        let agents = self.root.join(AGENTS_DIR);
        std::fs::create_dir_all(&agents).map_err(|e| format!("{}: {e}", agents.display()))?;
        // `name (2)` is the second of that name in the trash
        let had = name
            .strip_suffix(')')
            .and_then(|n| n.rsplit_once(" ("))
            .filter(|(_, k)| k.parse::<u32>().is_ok())
            .map_or(name, |(had, _)| had);
        let dest = free_dir(&agents, had);
        let src = trash.join(name);
        history::rename(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))?;
        Ok(dest.file_name().unwrap().to_string_lossy().into_owned())
    }

    /// Commits whatever the recorders hold; the host stops
    pub fn close(&mut self) {
        let open: Vec<BuildId> = self.recorders.keys().cloned().collect();
        for id in open {
            self.closed(&id);
        }
    }

    /// The repository of a build, for tests and tools
    pub fn build_repo(&mut self, id: &BuildId) -> Result<Option<BuildRepo>> {
        self.repo(id)
    }
}

/// Whether a build's file ends as one does; one being written doesn't
fn looks_whole(bytes: &[u8]) -> bool {
    bytes.trim_ascii_end().ends_with(b"</PathOfBuilding>")
}

/// The directories in `dir`, by name, sorted; none when it isn't there
fn directories(dir: &Path) -> Result<Vec<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

/// `name` in `parent`, or the first of `name (2)`, ... that isn't there
fn free_dir(parent: &Path, name: &str) -> PathBuf {
    let first = parent.join(name);
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|k| parent.join(format!("{name} ({k})")))
        .find(|d| !d.exists())
        .expect("a free name")
}

/// The bytes under a directory
fn dir_size(p: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(p) else {
        return 0;
    };
    if !m.is_dir() {
        return m.len();
    }
    std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| dir_size(&e.path()))
        .sum()
}
