//! A build's history: every version of a build, kept in a git repository
//! of its own and written with the git the user has installed (git for
//! Windows under Windows). See `docs/history.md`.
//!
//! ```text
//! <root>/                       History: the builds' directory
//!   Righteous Fire/             BuildRepo: one ordinary git repository per build
//!     .git/
//!     .gitattributes            `* -text`: no tool changes a build's line endings
//!     build.xml                 the build, as `saveXml` writes it
//! ```
//!
//! The history is optional. Without git ([`Git::find`] gives `None`, or
//! `POB_GIT=off`), [`History::open`] gives no repository and a
//! [`Recorder`] made from that records nothing, so callers write the same
//! code either way.
//!
//! The history only grows: nothing here resets, rebases or force-pushes,
//! and restoring a version is a new commit on top of the others.

mod git;
mod recorder;

pub use git::{GIT_ENV, Git, GitOptions};
pub use recorder::{Edit, LONGEST, QUIET, Recorder, Totals};

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// The file a build is kept in, in its repository
pub const BUILD_FILE: &str = "build.xml";
/// The branch the history is on
pub const BRANCH: &str = "main";

const ATTRIBUTES: &str = "* -text\n";
const FALLBACK_NAME: &str = "Path of Building";
const FALLBACK_EMAIL: &str = "pob@localhost";

/// What went wrong
#[derive(Debug)]
pub enum Error {
    /// No git program could be run
    NoGit(String),
    /// A git command failed
    Git {
        command: String,
        status: String,
        stderr: String,
    },
    /// Reading or writing a file, or starting git, failed
    Io {
        what: String,
        source: std::io::Error,
    },
    /// An argument we refuse: a version that isn't one, a remote that
    /// reads as an option
    Invalid(String),
    /// What had to be committed first, before an agent's step, can't be
    Earlier(&'static str, Box<Error>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoGit(e) => write!(f, "git not found: {e}"),
            Error::Git {
                command,
                status,
                stderr,
            } => write!(f, "{command}: {status}: {stderr}"),
            Error::Io { what, source } => write!(f, "{what}: {source}"),
            Error::Invalid(e) => f.write_str(e),
            Error::Earlier(what, e) => {
                write!(f, "{what} must be committed first, which failed: {e}")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn io(what: impl fmt::Display, path: &Path) -> impl FnOnce(std::io::Error) -> Error {
    let what = format!("{what} {}", path.display());
    move |source| Error::Io { what, source }
}

/// A version of a build: the full hash of its commit
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version(String);

impl Version {
    /// The full hash
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The first 10 characters, as shown to people
    pub fn short(&self) -> &str {
        &self.0[..self.0.len().min(10)]
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Who made a change: the `Source` trailer of its commit
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The user, in the UI
    User,
    /// An agent, by the name of its connection
    Agent(String),
    /// A restore of an earlier version
    Restore,
    /// A step undone before, applied again
    Redo,
    /// Another program, or an earlier run that ended before it committed:
    /// the build's file wasn't the last version recorded
    Outside,
    /// A source this version doesn't know, as written
    Other(String),
}

impl Source {
    fn parse(s: &str) -> Source {
        match s.split_once(' ') {
            _ if s == "user" => Source::User,
            _ if s == "restore" => Source::Restore,
            _ if s == "redo" => Source::Redo,
            _ if s == "outside" => Source::Outside,
            Some(("agent", name)) => Source::Agent(name.to_string()),
            _ if s == "agent" => Source::Agent(String::new()),
            _ => Source::Other(s.to_string()),
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::User => f.write_str("user"),
            Source::Agent(n) if n.is_empty() => f.write_str("agent"),
            Source::Agent(n) => write!(f, "agent {n}"),
            Source::Restore => f.write_str("restore"),
            Source::Redo => f.write_str("redo"),
            Source::Outside => f.write_str("outside"),
            Source::Other(s) => f.write_str(s),
        }
    }
}

/// A commit's message: the undo step's label, then trailers for its
/// source and what it changed (`Full DPS: +3.1%`)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub label: String,
    pub source: Source,
    /// Lines under the label, e.g. the steps of coalesced edits
    pub body: Vec<String>,
    /// Trailers after `Source`, in order
    pub trailers: Vec<(String, String)>,
}

impl Message {
    pub fn new(source: Source, label: impl Into<String>) -> Message {
        Message {
            label: label.into(),
            source,
            body: Vec::new(),
            trailers: Vec::new(),
        }
    }

    /// The user's change, labelled
    pub fn user(label: impl Into<String>) -> Message {
        Message::new(Source::User, label)
    }

    /// An agent's step, labelled; `agent` names its connection
    pub fn agent(agent: impl Into<String>, label: impl Into<String>) -> Message {
        Message::new(Source::Agent(agent.into()), label)
    }

    /// Adds a trailer: `.trailer("Full DPS", "+3.1%")`
    pub fn trailer(mut self, key: impl Into<String>, value: impl Into<String>) -> Message {
        self.trailers.push((key.into(), value.into()));
        self
    }

    /// The text git gets. Labels and values are single lines without
    /// control characters, keys without `:`, so each reads back as given.
    fn text(&self) -> String {
        let mut s = one_line(&self.label);
        if s.is_empty() {
            s.push_str("Edit");
        }
        s.push_str("\n\n");
        let body: Vec<String> = self
            .body
            .iter()
            .map(|l| one_line(l))
            .filter(|l| !l.is_empty())
            .collect();
        for line in &body {
            s.push_str(line);
            s.push('\n');
        }
        if !body.is_empty() {
            s.push('\n');
        }
        s.push_str(&format!("Source: {}\n", one_line(&self.source.to_string())));
        for (k, v) in &self.trailers {
            let k: String = one_line(k)
                .chars()
                .map(|c| if c == ':' || c == ' ' { '-' } else { c })
                .collect();
            if !k.is_empty() {
                s.push_str(&format!("{k}: {}\n", one_line(v)));
            }
        }
        s
    }
}

/// Where [`BuildRepo::set_name`] keeps names
const TAGS: &str = "pob/";
const MAIN: &str = "refs/heads/main";

/// A tag, and the commit it is on
struct Tag {
    reference: String,
    commit: String,
    message: String,
}

impl Tag {
    /// Its name after `pob/`, if it is one of ours
    fn slug(&self) -> Option<&str> {
        self.reference
            .strip_prefix("refs/tags/")?
            .strip_prefix(TAGS)
    }
}

/// A version's name as every platform's files take it, as refs may be:
/// `Before the respec!` is `before-the-respec`
fn slug(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    // `v-` keeps clear of Windows' device names (`con`, `nul`)
    match words.join("-") {
        s if s.is_empty() => "version".into(),
        s if s.len() <= 4 => format!("v-{s}"),
        s => s,
    }
}

/// `s` on one line, without control characters
fn one_line(s: &str) -> String {
    s.split(|c: char| c.is_control())
        .filter(|p| !p.trim().is_empty())
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A version in the history, as [`BuildRepo::log`] lists it
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub version: Version,
    /// When it was committed, in seconds since the Unix epoch
    pub time: i64,
    pub label: String,
    pub source: Source,
    /// The lines under the label: the steps of the user's edits
    pub steps: Vec<String>,
    /// The trailers but `Source`, in order
    pub trailers: Vec<(String, String)>,
    /// What the user named it ([`BuildRepo::set_name`]), or a tag's name
    pub name: Option<String>,
}

impl Entry {
    /// The value of the trailer `key`, e.g. `Full DPS`
    pub fn trailer(&self, key: &str) -> Option<&str> {
        self.trailers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
}

/// The builds' directory: one git repository per build in it
#[derive(Clone, Debug)]
pub struct History {
    root: PathBuf,
    git: Option<Git>,
}

impl History {
    /// The history under `root`, with the git [`Git::find`] finds, if any
    pub fn new(root: impl Into<PathBuf>) -> History {
        History::with_git(root, Git::find())
    }

    /// The history under `root` with `git`; `None` keeps no history
    pub fn with_git(root: impl Into<PathBuf>, git: Option<Git>) -> History {
        History {
            root: root.into(),
            git,
        }
    }

    /// Whether there is a git to keep the history with
    pub fn is_enabled(&self) -> bool {
        self.git.is_some()
    }

    pub fn git(&self) -> Option<&Git> {
        self.git.as_ref()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The repository of the build `name`, made if there is none yet;
    /// `None` without git. The name becomes a directory name that every
    /// platform takes ([`dir_name`]).
    pub fn open(&self, name: &str) -> Result<Option<BuildRepo>> {
        match &self.git {
            None => Ok(None),
            Some(git) => BuildRepo::open(git.clone(), self.root.join(dir_name(name))).map(Some),
        }
    }

    /// The builds that have a repository here, by directory name, sorted
    pub fn builds(&self) -> Result<Vec<String>> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io("reading", &self.root)(e)),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io("reading", &self.root))?;
            if entry.path().join(".git").exists() {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        names.sort();
        Ok(names)
    }
}

/// The longest name a new build gets, in characters: with the path before
/// it and git's objects after it, it has to fit Windows' 260
pub const MAX_NAME: usize = 64;
/// ... and in bytes, as file systems count them (255 at most, with room
/// for a number)
const MAX_NAME_BYTES: usize = 240;

/// Whether a name is short enough for a new build
pub fn fits(name: &str) -> bool {
    name.chars().count() <= MAX_NAME && name.len() <= MAX_NAME_BYTES
}

/// `name` cut so that it fits with `suffix` after it
fn with_suffix(name: &str, suffix: &str) -> String {
    let mut s = name.to_string();
    while !fits(&format!("{s}{suffix}")) {
        s.pop();
    }
    if s.len() < name.len() {
        s.truncate(s.trim_end_matches(['.', ' ']).len());
    }
    s + suffix
}

/// `name` as a new directory's ([`dir_name`]), or the first of `name (2)`,
/// `name (3)`, ... that isn't `taken`
pub fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = dir_name(name);
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|k| with_suffix(&base, &format!(" ({k})")))
        .find(|n| !taken(n))
        .expect("a free name")
}

/// `name` as a directory name that Windows, macOS and Linux all take:
/// characters Windows forbids become `_`, trailing dots and spaces go,
/// device names (`CON`, `COM1`) get a leading `_`, and what is longer than
/// [`MAX_NAME`] is cut
pub fn dir_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = s.trim_end_matches(['.', ' ']).trim_start();
    s = trimmed.to_string();
    if s.is_empty() || s == "." || s == ".." {
        return "build".into();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if device {
        s.insert(0, '_');
    }
    with_suffix(&s, "")
}

/// One build's repository: `build.xml` and its history on `main`
#[derive(Clone, Debug)]
pub struct BuildRepo {
    git: Git,
    dir: PathBuf,
}

impl BuildRepo {
    /// The repository in `dir`, made (with its directory) if there is none
    pub fn open(git: Git, dir: impl Into<PathBuf>) -> Result<BuildRepo> {
        let repo = BuildRepo::at(git, dir);
        if !repo.exists() {
            repo.init()?;
        }
        Ok(repo)
    }

    /// The repository in `dir`, made with its first commit if there is none
    pub fn at(git: Git, dir: impl Into<PathBuf>) -> BuildRepo {
        BuildRepo {
            git,
            dir: dir.into(),
        }
    }

    /// Whether there is a repository, whatever its state
    pub fn exists(&self) -> bool {
        self.dir.join(".git").exists()
    }

    /// Sets the repository aside under a name of its own beside the build,
    /// where any git tool still opens it; its name. The next commit starts
    /// a new one.
    pub fn set_aside(&self) -> Result<String> {
        let from = self.dir.join(".git");
        let name = (1..)
            .map(|n| format!("old-history-{n}.git"))
            .find(|n| !self.dir.join(n).exists())
            .expect("a free name");
        rename(&from, &self.dir.join(&name)).map_err(io("setting aside", &from))?;
        Ok(name)
    }

    /// Makes the repository. What a crash leaves half made is an error from
    /// then on ([`BuildRepo::head`]), never taken for one with no versions.
    fn init(&self) -> Result<()> {
        std::fs::create_dir_all(&self.dir).map_err(io("creating", &self.dir))?;
        self.git.run(&self.dir, &["init", "--quiet"], None)?;
        // `init -b` needs git 2.28; this works on any
        let head = format!("refs/heads/{BRANCH}");
        self.git
            .run(&self.dir, &["symbolic-ref", "HEAD", &head], None)?;
        self.identify()?;
        write(&self.dir.join(".gitattributes"), ATTRIBUTES.as_bytes())?;
        // A crash between writing and renaming leaves `build.xml.tmp`
        let exclude = self.dir.join(".git").join("info").join("exclude");
        if let Some(parent) = exclude.parent() {
            std::fs::create_dir_all(parent).map_err(io("creating", parent))?;
        }
        write(&exclude, b"*.tmp\n")
    }

    /// Commits need an identity: the user's if git has one, else ours, in
    /// the repository's own config. Whether anything was missing.
    fn identify(&self) -> Result<bool> {
        let mut set = false;
        for (key, fallback) in [("user.name", FALLBACK_NAME), ("user.email", FALLBACK_EMAIL)] {
            if self.git.run(&self.dir, &["config", key], None).is_err() {
                self.git
                    .run(&self.dir, &["config", "--local", key, fallback], None)?;
                set = true;
            }
        }
        Ok(set)
    }

    /// The repository's directory, to open in any git tool
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The build's file in the working tree
    pub fn file(&self) -> PathBuf {
        self.dir.join(BUILD_FILE)
    }

    /// Commits `xml` as the build's new version and writes it to the
    /// build's file. `None` when it is the version already committed:
    /// nothing changed, nothing is committed.
    ///
    /// The file is replaced only once the commit exists, so when this fails
    /// the file is as it was. Should replacing it fail, the history gets the
    /// file's version back on top.
    pub fn commit(&self, xml: &str, message: &Message) -> Result<Option<Version>> {
        std::fs::create_dir_all(&self.dir).map_err(io("creating", &self.dir))?;
        let file = self.file();
        let new = write_beside(&file, xml.as_bytes())?;
        let version = self.record(xml.as_bytes(), message).inspect_err(|_| {
            let _ = std::fs::remove_file(&new);
        })?;
        if let Err(e) = replace(&new, &file) {
            if version.is_some()
                && let Ok(old) = std::fs::read(&file)
            {
                let back = Message::new(
                    Source::Restore,
                    "Put back: the build's file could not be written",
                );
                self.record(&old, &back)?;
            }
            return Err(e);
        }
        Ok(version)
    }

    /// Commits `build` as the build's new version without touching the
    /// file, which may hold something newer already. `None` when it is the
    /// version already committed.
    ///
    /// The commit is made from git's objects and put on [`BRANCH`] if that
    /// is still where it was read: neither the index (a lock left there,
    /// files the user staged) nor the branch the user has checked out plays
    /// a part, and other files committed to the branch stay.
    pub fn record(&self, build: &[u8], message: &Message) -> Result<Option<Version>> {
        if !self.exists() {
            self.init()?;
        }
        let blob = self.hash(build)?;
        let mut tries = 0;
        loop {
            let tip = self.tip()?;
            let tree = self.tree(tip.as_ref(), &blob)?;
            if tip.as_ref().is_some_and(|t| t.tree == tree) {
                return Ok(None);
            }
            let parent = tip.as_ref().map(|t| &t.version);
            let version = self.commit_tree(&tree, parent, message)?;
            // The old value: none yet is all zeros
            let old = parent.map_or("0".repeat(version.0.len()), |p| p.0.clone());
            let branch = format!("refs/heads/{BRANCH}");
            let moved = self.git.run(
                &self.dir,
                &["update-ref", "-m", "pob", &branch, version.as_str(), &old],
                None,
            );
            match moved {
                Ok(_) => {
                    self.refresh_index(&blob);
                    return Ok(Some(version));
                }
                // Another git put a commit there meanwhile: ours goes on top
                Err(_) if tries < 3 && self.head()?.as_ref() != parent => tries += 1,
                Err(e) => return Err(e),
            }
        }
    }

    /// Stores `bytes` as an object; its name
    fn hash(&self, bytes: &[u8]) -> Result<String> {
        self.line(&["hash-object", "-w", "--stdin"], Some(bytes))
    }

    /// Runs git for one line of output
    fn line(&self, args: &[&str], input: Option<&[u8]>) -> Result<String> {
        Ok(text(self.git.run(&self.dir, args, input)?)?
            .trim()
            .to_string())
    }

    /// The tree after `tip` with the build in `blob`
    fn tree(&self, tip: Option<&Tip>, blob: &str) -> Result<String> {
        let mut entries = match tip {
            Some(t) => self
                .git
                .run(&self.dir, &["ls-tree", "-z", &t.tree], None)?
                .split(|b| *b == 0)
                .filter(|e| !e.is_empty() && !e.ends_with(format!("\t{BUILD_FILE}").as_bytes()))
                .flat_map(|e| [e, b"\0"].concat())
                .collect::<Vec<u8>>(),
            None => {
                let attributes = self.hash(ATTRIBUTES.as_bytes())?;
                format!("100644 blob {attributes}\t.gitattributes\0").into_bytes()
            }
        };
        entries.extend(format!("100644 blob {blob}\t{BUILD_FILE}\0").bytes());
        self.line(&["mktree", "-z"], Some(&entries))
    }

    fn commit_tree(
        &self,
        tree: &str,
        parent: Option<&Version>,
        message: &Message,
    ) -> Result<Version> {
        let mut args = vec!["commit-tree", tree, "-F", "-"];
        if let Some(p) = parent {
            args.extend(["-p", p.as_str()]);
        }
        let text = message.text();
        let made = match self.line(&args, Some(text.as_bytes())) {
            // The identity may be gone: a cloned repository, another PC
            Err(e @ Error::Git { .. }) => match self.identify() {
                Ok(true) => self.line(&args, Some(text.as_bytes())),
                _ => Err(e),
            },
            r => r,
        }?;
        Ok(Version(made))
    }

    /// Brings git's index up to the version committed, so the user's git
    /// tools show nothing changed. Only while they have our branch checked
    /// out; it is their convenience, so failing is fine.
    fn refresh_index(&self, blob: &str) {
        let head = std::fs::read_to_string(self.dir.join(".git").join("HEAD"));
        if head.is_ok_and(|h| h.trim() == format!("ref: refs/heads/{BRANCH}")) {
            let build = format!("100644,{blob},{BUILD_FILE}");
            let mut args = vec!["update-index", "--add", "--cacheinfo", &build];
            if !self.dir.join(".git").join("index").exists() {
                args.extend(["--", ".gitattributes"]);
            }
            let _ = self.git.run(&self.dir, &args, None);
        }
    }

    /// The latest version, `None` before the first commit. A repository
    /// that can't be read is an error, never taken for an empty one.
    pub fn head(&self) -> Result<Option<Version>> {
        Ok(self.tip()?.map(|t| t.version))
    }

    fn tip(&self) -> Result<Option<Tip>> {
        if !self.exists() {
            return Ok(None);
        }
        let branch = format!("refs/heads/{BRANCH}");
        let out = self.git.run(
            &self.dir,
            &[
                "rev-parse",
                "--git-dir",
                &format!("{branch}^{{commit}}"),
                &format!("{branch}^{{tree}}"),
                "--",
            ],
            None,
        );
        match out {
            Ok(out) => {
                let out = text(out)?;
                let mut lines = out.lines();
                // A repository around the builds directory is not ours
                let ours = lines
                    .next()
                    .is_some_and(|d| d == ".git" || self.dir.join(".git").is_file());
                match (ours, lines.next(), lines.next()) {
                    (true, Some(v), Some(t)) => Ok(Some(Tip {
                        version: Version(v.to_string()),
                        tree: t.to_string(),
                    })),
                    _ => Err(Error::Invalid(format!(
                        "no repository of its own in {}",
                        self.dir.display()
                    ))),
                }
            }
            Err(e @ Error::Git { .. }) => {
                // No versions yet, or versions that can't be read?
                let refs = self.git.run(
                    &self.dir,
                    &["for-each-ref", "--count=1", "--format=%(refname)"],
                    None,
                )?;
                let git = self.dir.join(".git");
                let traces = [&branch, &format!("logs/{branch}"), "packed-refs"];
                if refs.is_empty() && !traces.iter().any(|t| git.join(t).exists()) {
                    Ok(None)
                } else {
                    Err(e)
                }
            }
            Err(e) => Err(e),
        }
    }

    /// The version `rev` names: a hash or its prefix, `HEAD~2`, a tag
    pub fn resolve(&self, rev: &str) -> Result<Version> {
        if rev.starts_with('-') || rev.trim().is_empty() {
            return Err(Error::Invalid(format!("not a version: {rev:?}")));
        }
        // `HEAD` is the latest version, whatever the user has checked out
        let rev = match rev.strip_prefix("HEAD") {
            Some(rest) if rest.is_empty() || rest.starts_with(['~', '^', '@']) => {
                format!("refs/heads/{BRANCH}{rest}")
            }
            _ => rev.to_string(),
        };
        let spec = format!("{rev}^{{commit}}");
        let out = self
            .git
            .run(
                &self.dir,
                &["rev-parse", "--verify", "--quiet", &spec],
                None,
            )
            .map_err(|_| Error::Invalid(format!("no version {rev:?} in {}", self.dir.display())))?;
        Ok(Version(text(out)?.trim().to_string()))
    }

    /// The build's XML at `version`
    pub fn read(&self, version: &Version) -> Result<String> {
        text(self.read_bytes(version)?)
    }

    /// The build at `version` as committed, XML or not (a file another
    /// program wrote)
    pub fn read_bytes(&self, version: &Version) -> Result<Vec<u8>> {
        let spec = format!("{}:{BUILD_FILE}", version.as_str());
        self.git.run(&self.dir, &["cat-file", "blob", &spec], None)
    }

    /// Commits the build's file as it is when it isn't the last version
    /// (another program wrote it), so what comes next doesn't lose it.
    /// `None` when there is nothing to commit.
    pub fn record_found(&self, label: &str) -> Result<Option<Version>> {
        let file = self.file();
        let found = match std::fs::read(&file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io("reading", &file)(e)),
        };
        self.record(&found, &Message::new(Source::Outside, label))
    }

    /// The last `n` versions, newest first
    pub fn log(&self, n: usize) -> Result<Vec<Entry>> {
        self.log_before(None, n)
    }

    /// The last `n` versions before `version` (`None`: up to the latest),
    /// newest first
    pub fn log_before(&self, version: Option<&Version>, n: usize) -> Result<Vec<Entry>> {
        if n == 0 || self.head()?.is_none() {
            return Ok(Vec::new());
        }
        let count = format!("--max-count={}", n.min(i32::MAX as usize));
        let mut args = vec!["--first-parent", &count];
        match version {
            Some(v) => args.extend(["--skip=1", v.as_str()]),
            None => args.push(MAIN),
        }
        self.entries(&args, &self.names()?)
    }

    /// The last `n` versions with a trailer, from `version` on as
    /// [`BuildRepo::log_before`] takes it
    pub fn log_with(
        &self,
        (key, value): (&str, &str),
        version: Option<&Version>,
        n: usize,
    ) -> Result<Vec<Entry>> {
        if n == 0 || self.head()?.is_none() {
            return Ok(Vec::new());
        }
        let mut line = String::from("--grep=^");
        for c in format!("{key}: {}", one_line(value)).chars() {
            if r".[]{}()*+?^$|\".contains(c) {
                line.push('\\');
            }
            line.push(c);
        }
        line.push('$');
        let count = format!("--max-count={}", n.min(i32::MAX as usize));
        let from = version.map(|v| format!("{}^", v.as_str()));
        // Not `--skip`, which counts what the search finds
        if let Some(from) = &from
            && self.resolve(from).is_err()
        {
            return Ok(Vec::new());
        }
        let args = [
            "--first-parent",
            "--extended-regexp",
            &line,
            &count,
            from.as_deref().unwrap_or(MAIN),
        ];
        self.entries(&args, &self.names()?)
    }

    /// The versions with a name, newest first
    pub fn named(&self) -> Result<Vec<Entry>> {
        if self.head()?.is_none() {
            return Ok(Vec::new());
        }
        let names = self.names()?;
        if names.is_empty() {
            return Ok(Vec::new());
        }
        // Only the history's own: a tag may be on any commit
        let all = self.entries(&["--first-parent", MAIN], &names)?;
        Ok(all.into_iter().filter(|e| e.name.is_some()).collect())
    }

    /// The named versions' names, by commit: tags, ours by the name in
    /// their message
    fn names(&self) -> Result<HashMap<String, String>> {
        let mut names = HashMap::new();
        for t in self.tags()? {
            let ours = t.slug().is_some();
            if ours || !names.contains_key(&t.commit) {
                let short = t.reference.trim_start_matches("refs/tags/");
                let name = if ours { &t.message } else { short };
                names.insert(t.commit.clone(), name.to_string());
            }
        }
        Ok(names)
    }

    fn tags(&self) -> Result<Vec<Tag>> {
        let out = text(self.git.run(
            &self.dir,
            &[
                "for-each-ref",
                "--format=%(refname)%1f%(objectname)%1f%(*objectname)%1f%(contents:subject)",
                "refs/tags",
            ],
            None,
        )?)?;
        Ok(out
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(4, '\u{1f}').collect();
                let [reference, object, peeled, message] = f[..] else {
                    return None;
                };
                Some(Tag {
                    reference: reference.into(),
                    commit: if peeled.is_empty() { object } else { peeled }.into(),
                    message: message.into(),
                })
            })
            .collect())
    }

    /// Names a version, as a tag `pob/<name>`, in place of the name it had
    /// from us; an empty name takes that away. No version changes, and tags
    /// the user made stay.
    pub fn set_name(&self, version: &Version, name: &str) -> Result<()> {
        let name = one_line(name);
        if name.chars().count() > MAX_NAME {
            return Err(Error::Invalid(format!(
                "a version's name has at most {MAX_NAME} characters"
            )));
        }
        let tags = self.tags()?;
        let old = tags
            .iter()
            .filter(|t| t.commit == version.as_str())
            .filter_map(Tag::slug)
            .collect::<Vec<_>>();
        let mut new = None;
        if !name.is_empty() {
            let base = slug(&name);
            let free = (1..)
                .map(|n| match n {
                    1 => base.clone(),
                    n => format!("{base}-{n}"),
                })
                // One of this version's own may be replaced
                .find(|s| old.contains(&s.as_str()) || tags.iter().all(|t| t.slug() != Some(s)))
                .expect("a free name");
            self.identify()?;
            self.git.run(
                &self.dir,
                &[
                    "tag",
                    "--annotate",
                    "--no-sign",
                    "--force",
                    "--cleanup=whitespace",
                    "--file=-",
                    &format!("{TAGS}{free}"),
                    version.as_str(),
                ],
                Some(name.as_bytes()),
            )?;
            new = Some(free);
        }
        for s in old.iter().filter(|s| Some(**s) != new.as_deref()) {
            self.git
                .run(&self.dir, &["tag", "--delete", &format!("{TAGS}{s}")], None)?;
        }
        Ok(())
    }

    /// `git log` with `args`, read
    fn entries(&self, args: &[&str], names: &HashMap<String, String>) -> Result<Vec<Entry>> {
        let mut all = vec![
            "log",
            "--format=%H%x1f%ct%x1f%s%x1f%(trailers:only,unfold)%x1f%b%x1e",
        ];
        all.extend(args);
        all.push("--");
        let out = text(self.git.run(&self.dir, &all, None)?)?;
        Ok(out
            .split('\u{1e}')
            .filter_map(|record| {
                let mut fields = record.trim_start_matches('\n').split('\u{1f}');
                let version = Version(fields.next()?.trim().to_string());
                if version.0.is_empty() {
                    return None;
                }
                let time = fields.next()?.trim().parse().unwrap_or(0);
                let label = fields.next()?.to_string();
                let mut source = Source::Other(String::new());
                let mut trailers = Vec::new();
                for line in fields.next().unwrap_or("").lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        let (k, v) = (k.trim(), v.trim());
                        if k.eq_ignore_ascii_case("Source") {
                            source = Source::parse(v);
                        } else {
                            trailers.push((k.to_string(), v.to_string()));
                        }
                    }
                }
                let body = fields.next().unwrap_or("").trim();
                // Ours end with the trailers, after an empty line
                let steps = match source {
                    Source::Other(_) => body,
                    _ => body.rsplit_once("\n\n").map_or("", |(steps, _)| steps),
                };
                Some(Entry {
                    name: names.get(&version.0).cloned(),
                    version,
                    time,
                    label,
                    source,
                    steps: steps.lines().map(String::from).collect(),
                    trailers,
                })
            })
            .collect())
    }

    /// Makes `version` the build's latest version again, as a new commit,
    /// so the restore can be undone too. `None` when it already is.
    pub fn restore(&self, version: &Version) -> Result<Option<Version>> {
        let xml = self.read(version)?;
        let label = self.label(version)?;
        let message = Message::new(
            Source::Restore,
            format!("Restore {}: {label}", version.short()),
        )
        .trailer("Restores", version.as_str());
        self.commit(&xml, &message)
    }

    fn label(&self, version: &Version) -> Result<String> {
        let out = self.git.run(
            &self.dir,
            &["log", "-1", "--format=%s", version.as_str(), "--"],
            None,
        )?;
        Ok(text(out)?.trim().to_string())
    }

    /// Starts git's own clean-up, which packs the objects once there are
    /// many, in a process that may go on after this returns
    /// (`gc --auto`, so the user's `gc.auto` decides)
    pub fn start_gc(&self) -> Result<std::process::Child> {
        self.git.start(
            &self.dir,
            &["-c", "gc.autoDetach=false", "gc", "--auto", "--quiet"],
        )
    }

    /// Pushes the history to `remote` (a URL, a path, or a remote's name)
    /// as a backup. Never forced: a remote with other history refuses it.
    pub fn push(&self, remote: &str) -> Result<()> {
        if remote.starts_with('-') || remote.trim().is_empty() {
            return Err(Error::Invalid(format!("not a remote: {remote:?}")));
        }
        let refspec = format!("refs/heads/{BRANCH}:refs/heads/{BRANCH}");
        self.git.run(
            &self.dir,
            &["push", "--quiet", "--no-verify", remote, &refspec],
            None,
        )?;
        Ok(())
    }
}

/// Where [`BRANCH`] is: its commit and that commit's tree
struct Tip {
    version: Version,
    tree: String,
}

/// Writes `bytes` to `path` through a file beside it, on the disk before
/// it takes the old one's place, so a crash or a power cut leaves the old
/// file or the new one, never half of one
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let new = write_beside(path, bytes)?;
    replace(&new, path)
}

/// Writes `bytes` to `<path>.tmp`
fn write_beside(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all()
        })
        .map_err(io("writing", &tmp))?;
    Ok(tmp)
}

fn replace(new: &Path, path: &Path) -> Result<()> {
    rename(new, path).map_err(io("replacing", path))
}

/// Renames a file or a directory. Windows refuses while a program has it,
/// or a file in it, open, as a virus scanner has for a moment: tried again
/// for a second there.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut left = if cfg!(windows) { 20 } else { 0 };
    loop {
        match std::fs::rename(from, to) {
            // Access denied, sharing violation, lock violation
            Err(e) if left > 0 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            r => return r,
        }
    }
}

fn text(out: Vec<u8>) -> Result<String> {
    String::from_utf8(out).map_err(|_| Error::Invalid("git gave text that isn't UTF-8".into()))
}
