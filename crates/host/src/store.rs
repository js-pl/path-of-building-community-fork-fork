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

use agent::store::{BuildId, Entry, Outside, Owner, Result, Step, Store};
use history::{BUILD_FILE, BuildRepo, Git, Message, Recorder, Source};
use std::collections::HashMap;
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
    /// The builds' files as last read or written
    files: HashMap<BuildId, Known>,
    /// Outside versions a save went on top of, until they are told
    overtaken: HashMap<BuildId, (Option<String>, String)>,
    quiet: Option<Duration>,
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
            files: HashMap::new(),
            overtaken: HashMap::new(),
            quiet: None,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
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
            let repo = match &self.git {
                Some(git) => {
                    Some(BuildRepo::open(git.clone(), self.dir(id)?).map_err(|e| e.to_string())?)
                }
                None => None,
            };
            let mut r = Recorder::new(repo);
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
            let version = self
                .recorder(id)?
                .agent_step(xml, &message)
                .map_err(|e| e.to_string())?;
            self.saved(id, xml)?;
            return Ok(version.map(|v| v.as_str().to_string()));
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
        if !rec.is_pending()
            && rec
                .repo()
                .is_some_and(|r| r.head().ok().flatten().is_none())
        {
            rec.found(found, Message::user(label));
            // Now: only this process has it once the file changes
            if let Err(e) = rec.flush() {
                eprintln!("pob host: {}: the history: {e}", id.name);
            }
        }
        self.keep_held(id)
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
            let empty = rec
                .repo()
                .is_some_and(|r| r.head().ok().flatten().is_none());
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
            match rec.flush() {
                Ok(v) => found.commit = v.map(|v| v.as_str().to_string()),
                Err(e) => eprintln!("pob host: {}: the history: {e}", id.name),
            }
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
        // One told before may still wait for its commit
        self.keep_held(id)
    }

    /// Writes a build's file, whole, moved into place
    fn write(&mut self, id: &BuildId, xml: &str) -> Result<()> {
        let dir = self.dir(id)?;
        let file = dir.join(BUILD_FILE);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = dir.join(format!("{BUILD_FILE}.tmp"));
        std::fs::write(&tmp, xml).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))?;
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

    fn user_edit(&mut self, id: &BuildId, xml: &str, label: &str) -> Result<()> {
        let file = self.dir(id)?.join(BUILD_FILE);
        if !file.exists() {
            return Err(format!("no build {}", id.name));
        }
        self.found_before_saving(id)?;
        if self.git.is_some() {
            // So the user's first edit can be undone from the history too
            self.as_found(id, "as found before the first edit")?;
        }
        // The file is saved at once; its commit waits for the user's next
        // edits (`Recorder`)
        self.write(id, xml)?;
        self.recorder(id)?.user_edit(xml, label);
        Ok(())
    }

    fn log(&self, id: &BuildId, n: usize) -> Result<Vec<Entry>> {
        let Some(git) = &self.git else {
            return Ok(Vec::new());
        };
        let dir = self.dir(id)?;
        if !dir.join(".git").exists() {
            return Ok(Vec::new());
        }
        let repo = BuildRepo::open(git.clone(), dir).map_err(|e| e.to_string())?;
        Ok(repo
            .log(n)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|e| Entry {
                version: e.version.as_str().to_string(),
                time: e.time,
                label: e.label,
                source: e.source.to_string(),
                trailers: e.trailers,
            })
            .collect())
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
    }
}

impl FsStore {
    /// Commits the user's edits that waited long enough; call it often.
    /// The versions committed, by build.
    pub fn tick(&mut self) -> Vec<(BuildId, Result<String>)> {
        let mut out = Vec::new();
        for (id, r) in &mut self.recorders {
            match r.tick() {
                Ok(Some(v)) => out.push((id.clone(), Ok(v.as_str().to_string()))),
                Ok(None) => {}
                Err(e) => out.push((id.clone(), Err(e.to_string()))),
            }
        }
        out
    }

    /// Whether the user's edits of a build wait to be committed
    pub fn is_pending(&self, id: &BuildId) -> bool {
        self.recorders.get(id).is_some_and(Recorder::is_pending)
    }

    /// Commits a build's waiting edits now and forgets its recorder (its
    /// directory is moved, say)
    pub fn release(&mut self, id: &BuildId) -> Result<()> {
        self.files.remove(id);
        self.overtaken.remove(id);
        match self.recorders.remove(id) {
            Some(r) => r.close().map(|_| ()).map_err(|e| e.to_string()),
            None => Ok(()),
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
        self.write(id, xml)?;
        let rec = self.recorder(id)?;
        rec.user_edit(xml, label);
        rec.flush().map(|_| ()).map_err(|e| e.to_string())
    }

    /// The agent directories, by name, sorted
    pub fn agent_dirs(&self) -> Result<Vec<String>> {
        let dir = self.root.join(AGENTS_DIR);
        let entries = match std::fs::read_dir(&dir) {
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

    /// The bytes a build's directory holds, its history with it
    pub fn size(&self, id: &BuildId) -> Result<u64> {
        Ok(dir_size(&self.dir(id)?))
    }

    /// Keeps an agent's build: moves its repository, with its history,
    /// among the user's builds as `name`, or the next free `name (2)`
    pub fn keep(&mut self, from: &BuildId, name: &str) -> Result<BuildId> {
        if from.owner == Owner::User {
            return Err(format!("{} is a build of yours already", from.name));
        }
        let src = self.dir(from)?;
        if !src.join(BUILD_FILE).is_file() {
            return Err(format!("no build {}", from.name));
        }
        let base = history::dir_name(name);
        let mut pick = base.clone();
        let mut k = 2;
        while reserved(&pick) || self.dir(&BuildId::user(pick.clone()))?.exists() {
            pick = format!("{base} ({k})");
            k += 1;
        }
        let to = BuildId::user(pick);
        self.release(from)?;
        let dest = self.dir(&to)?;
        std::fs::rename(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))?;
        Ok(to)
    }

    /// Cleans up an agent directory: moves it, with what is left in it,
    /// into `trash/`, which only the user empties; where it went
    pub fn clean(&mut self, dir: &str) -> Result<PathBuf> {
        let owner = Owner::Agent(dir.to_string());
        let probe = BuildId {
            owner: owner.clone(),
            name: "x".into(),
        };
        let src = self.dir(&probe)?.parent().unwrap().to_path_buf();
        if !src.is_dir() {
            return Err(format!("no agent directory {dir}"));
        }
        let gone: Vec<BuildId> = self
            .recorders
            .keys()
            .filter(|id| id.owner == owner)
            .cloned()
            .collect();
        for id in gone {
            self.release(&id)?;
        }
        let trash = self.root.join(TRASH_DIR);
        std::fs::create_dir_all(&trash).map_err(|e| format!("{}: {e}", trash.display()))?;
        let mut dest = trash.join(dir);
        let mut k = 2;
        while dest.exists() {
            dest = trash.join(format!("{dir} ({k})"));
            k += 1;
        }
        std::fs::rename(&src, &dest).map_err(|e| format!("{}: {e}", src.display()))?;
        Ok(dest)
    }

    /// Commits whatever the recorders hold; the host stops
    pub fn close(&mut self) {
        for (_, r) in self.recorders.drain() {
            let _ = r.close();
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
