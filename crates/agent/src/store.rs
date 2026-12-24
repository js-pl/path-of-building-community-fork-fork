//! Where builds are kept: the host's builds directory with its history
//! (`crates/host`), or memory ([`MemStore`], for tests and the browser).
//! The verbs do no I/O themselves; they go through a [`Store`].

use std::collections::BTreeMap;

/// Whose a build is: the user's own, or in an agent's directory
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    User,
    /// An agent directory, by its name
    Agent(String),
}

/// A build in a store: its owner and its directory name
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuildId {
    pub owner: Owner,
    pub name: String,
}

impl BuildId {
    pub fn user(name: impl Into<String>) -> BuildId {
        BuildId {
            owner: Owner::User,
            name: name.into(),
        }
    }

    pub fn agent(dir: impl Into<String>, name: impl Into<String>) -> BuildId {
        BuildId {
            owner: Owner::Agent(dir.into()),
            name: name.into(),
        }
    }
}

/// One step's commit: the undo step's label, who made it and what it
/// changed (`Full DPS: +3.1%`)
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub label: String,
    /// The connection that made it
    pub agent: String,
    /// A restore of an earlier version
    pub restore: bool,
    /// A step undone before, applied again
    pub redo: bool,
    /// The user's own, committed at once (an import into the build)
    pub user: bool,
    /// Whether the user made it, whatever its kind (a restore, a redo): it
    /// is saved even when the history can't take it
    pub by_user: bool,
    pub trailers: Vec<(String, String)>,
}

/// A version in a build's history
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub version: String,
    /// Unix seconds
    pub time: i64,
    pub label: String,
    pub source: String,
    pub trailers: Vec<(String, String)>,
    /// The steps of the user's edits committed together
    pub steps: Vec<String>,
    /// What the user named it
    pub name: Option<String>,
}

/// An edit of the user's
#[derive(Clone, Debug, Default)]
pub struct Edit<'a> {
    /// The part of the build it changed (`Tree`, `Items`); edits of one
    /// area are committed together. Empty: none in particular.
    pub area: &'a str,
    pub label: &'a str,
    /// The stats before and after it, for [`crate::totals`]
    pub before: &'a [Option<f64>],
    pub after: &'a [Option<f64>],
    /// The loadouts it changed
    pub loadouts: &'a [String],
}

/// A build's file, changed by another program since the store last read
/// or wrote it
#[derive(Clone, Debug, PartialEq)]
pub struct Outside {
    /// What the file holds; `None` when it isn't text
    pub xml: Option<String>,
    /// Its version in the history, if one was made
    pub commit: Option<String>,
    /// Whether the user's edits still waited to be committed: they are now,
    /// before the other program's version
    pub waiting: bool,
}

pub type Result<T> = std::result::Result<T, String>;

/// Keeps builds and their history. No method deletes a build or rewrites
/// its history.
pub trait Store {
    /// The builds an owner has, by name, sorted
    fn list(&self, owner: &Owner) -> Result<Vec<String>>;
    /// A build's current XML; `None` when there is no such build
    fn read(&self, id: &BuildId) -> Result<Option<String>>;
    /// Makes a new build; an error if one by that name exists
    fn create(&mut self, id: &BuildId, xml: &str, step: &Step) -> Result<Option<String>>;
    /// Saves a build's new version and commits it before returning; the
    /// version, or `None` without a history
    fn commit(&mut self, id: &BuildId, xml: &str, step: &Step) -> Result<Option<String>>;
    /// Saves the user's edit of a build; its commit may wait, coalesced
    /// with the user's next edits of the same area
    fn user_edit(&mut self, id: &BuildId, xml: &str, edit: &Edit) -> Result<()>;
    /// Whether edits of the user's wait to be committed, so the last
    /// version in the history isn't the build as it is
    fn pending(&self, _id: &BuildId) -> bool {
        false
    }
    /// The commit that holds the build as it is, if one does
    fn head(&mut self, _id: &BuildId) -> Option<String> {
        None
    }
    /// The commits made of a build since the last call, oldest first, each
    /// with its content's [`crate::content_hash`]: the user's edits are
    /// committed some time after they are made
    fn made(&mut self, _id: &BuildId) -> Vec<(String, u64)> {
        Vec::new()
    }
    /// The last `n` versions, newest first; empty without a history
    fn log(&self, id: &BuildId, n: usize) -> Result<Vec<Entry>>;
    /// The build's XML at a version
    fn read_version(&self, id: &BuildId, version: &str) -> Result<String>;
    /// A build's current XML, read to open it ([`Store::read`]): changes
    /// made while nobody had it open become a version of their own first
    fn open(&mut self, id: &BuildId) -> Result<Option<String>> {
        self.read(id)
    }
    /// What another program wrote to an open build's file since the last
    /// look, told once; a version of its own in the history by then
    fn outside(&mut self, _id: &BuildId) -> Result<Option<Outside>> {
        Ok(None)
    }
    /// The outside version last told of isn't loaded, so the next save goes
    /// over it: makes sure it is kept, and says where
    fn keep_outside(&mut self, _id: &BuildId) -> Result<String> {
        Ok("in the history".into())
    }
    /// The outside version the last save found and went on top of, if any,
    /// told once: its version, and where it is kept
    fn overtaken(&mut self, _id: &BuildId) -> Option<(Option<String>, String)> {
        None
    }
    /// The build's session closed while idle: commit what waits (the
    /// user's coalesced edits) and let go of what is kept for it
    fn closed(&mut self, _id: &BuildId) {}
}

/// A store in memory, with a history of its own
#[derive(Default, Debug)]
pub struct MemStore {
    pub builds: BTreeMap<BuildId, Vec<(Entry, String)>>,
    made: BTreeMap<BuildId, Vec<(String, u64)>>,
}

impl MemStore {
    pub fn new() -> MemStore {
        MemStore::default()
    }

    /// Adds a user's build, as if it were saved before
    pub fn insert(&mut self, id: BuildId, xml: impl Into<String>) {
        let entry = Entry {
            version: "v1".into(),
            time: 0,
            label: "saved".into(),
            source: "user".into(),
            trailers: Vec::new(),
            steps: Vec::new(),
            name: None,
        };
        self.builds.insert(id, vec![(entry, xml.into())]);
    }

    fn push(&mut self, id: &BuildId, xml: &str, step: &Step) -> Option<String> {
        let source = if step.restore {
            "restore".to_string()
        } else if step.redo {
            "redo".to_string()
        } else if step.user {
            "user".to_string()
        } else {
            format!("agent {}", step.agent)
        };
        self.push_as(id, xml, step, source)
    }

    fn push_as(&mut self, id: &BuildId, xml: &str, step: &Step, source: String) -> Option<String> {
        let list = self.builds.entry(id.clone()).or_default();
        if list.last().is_some_and(|(_, x)| x == xml) {
            return None;
        }
        let version = format!("v{}", list.len() + 1);
        let entry = Entry {
            version: version.clone(),
            time: 0,
            label: step.label.clone(),
            source,
            trailers: step.trailers.clone(),
            steps: Vec::new(),
            name: None,
        };
        list.push((entry, xml.to_string()));
        let made = (version.clone(), crate::content_hash(xml.as_bytes()));
        self.made.entry(id.clone()).or_default().push(made);
        Some(version)
    }
}

impl Store for MemStore {
    fn list(&self, owner: &Owner) -> Result<Vec<String>> {
        Ok(self
            .builds
            .keys()
            .filter(|id| &id.owner == owner)
            .map(|id| id.name.clone())
            .collect())
    }

    fn read(&self, id: &BuildId) -> Result<Option<String>> {
        Ok(self
            .builds
            .get(id)
            .and_then(|l| l.last())
            .map(|(_, x)| x.clone()))
    }

    fn create(&mut self, id: &BuildId, xml: &str, step: &Step) -> Result<Option<String>> {
        if self.builds.contains_key(id) {
            return Err(format!("a build {} exists already", id.name));
        }
        Ok(self.push(id, xml, step))
    }

    fn commit(&mut self, id: &BuildId, xml: &str, step: &Step) -> Result<Option<String>> {
        if !self.builds.contains_key(id) {
            return Err(format!("no build {}", id.name));
        }
        Ok(self.push(id, xml, step))
    }

    fn user_edit(&mut self, id: &BuildId, xml: &str, edit: &Edit) -> Result<()> {
        if !self.builds.contains_key(id) {
            return Err(format!("no build {}", id.name));
        }
        let step = Step {
            label: edit.label.into(),
            agent: String::new(),
            restore: false,
            redo: false,
            user: true,
            by_user: true,
            trailers: Vec::new(),
        };
        // Committed at once: memory has nothing to coalesce
        self.push_as(id, xml, &step, "user".into());
        Ok(())
    }

    fn head(&mut self, id: &BuildId) -> Option<String> {
        self.builds.get(id)?.last().map(|(e, _)| e.version.clone())
    }

    fn made(&mut self, id: &BuildId) -> Vec<(String, u64)> {
        self.made.remove(id).unwrap_or_default()
    }

    fn log(&self, id: &BuildId, n: usize) -> Result<Vec<Entry>> {
        Ok(self
            .builds
            .get(id)
            .map(|l| l.iter().rev().take(n).map(|(e, _)| e.clone()).collect())
            .unwrap_or_default())
    }

    fn read_version(&self, id: &BuildId, version: &str) -> Result<String> {
        self.builds
            .get(id)
            .and_then(|l| l.iter().find(|(e, _)| e.version == version))
            .map(|(_, x)| x.clone())
            .ok_or_else(|| format!("no version {version}"))
    }
}
