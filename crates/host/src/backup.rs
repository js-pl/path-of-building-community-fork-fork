//! The backup's schedule: which of the user's builds are pushed when, one
//! at a time, each on a thread of its own with a time limit, so nothing
//! waits for a slow network. `history::backup` has the push itself. See
//! `docs/history.md`, "Backup".

use history::backup::{Ask, Pushed, check_remote};
use history::{BuildRepo, Git};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How the backup spends its time
#[derive(Clone, Copy)]
pub struct Pace {
    /// A push waits this long after the last commit
    pub quiet: Duration,
    /// ... and at most this long after the first one not pushed
    pub longest: Duration,
    /// How long after one that failed the next is tried
    pub retry: Duration,
    /// A push is stopped after this long
    pub limit: Duration,
    /// ... and a try after this long, as the user may have to log in
    pub try_limit: Duration,
    /// How long all pushes may take together when the host stops
    pub stopping: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        let min = |n: u64| Duration::from_secs(60 * n);
        Pace {
            quiet: min(3),
            longest: min(15),
            retry: min(15),
            limit: min(2),
            try_limit: min(3),
            stopping: Duration::from_secs(20),
        }
    }
}

/// When a build is pushed
struct Due {
    first: Instant,
    at: Instant,
}

enum Job {
    Push(String),
    Try,
}

struct Running {
    job: Job,
    cancel: Arc<AtomicBool>,
    done: mpsc::Receiver<Result<(), String>>,
}

/// What happened since the last [`Backup::poll`]
#[derive(Debug, PartialEq)]
pub enum News {
    /// A build's backup worked, or failed
    Build(String, Option<String>),
    /// The try ended
    Try(Option<String>),
}

pub struct Backup {
    git: Option<Git>,
    remote: Option<String>,
    pace: Pace,
    /// The user's builds that may have something to push, by name
    due: BTreeMap<String, Due>,
    /// Why the last push of a build failed
    failing: BTreeMap<String, String>,
    running: Option<Running>,
    news: Vec<News>,
}

impl Backup {
    /// No backup until [`Backup::set_remote`]
    pub fn new(git: Option<Git>) -> Backup {
        Backup {
            git,
            remote: None,
            pace: Pace::default(),
            due: BTreeMap::new(),
            failing: BTreeMap::new(),
            running: None,
            news: Vec::new(),
        }
    }

    pub fn set_pace(&mut self, pace: Pace) {
        self.pace = pace;
    }

    /// Whether builds are pushed anywhere
    pub fn on(&self) -> bool {
        self.git.is_some() && self.remote.is_some()
    }

    /// Backs the user's builds `names` up at `remote` from now on, or
    /// nowhere when it is empty. All are looked at once: edits may have
    /// come after the last push.
    pub fn set_remote(&mut self, remote: &str, names: Vec<String>) -> Result<(), String> {
        let remote = remote.trim();
        if !remote.is_empty() {
            check_remote(remote).map_err(|e| e.to_string())?;
        }
        let new = (!remote.is_empty()).then(|| remote.to_string());
        if new == self.remote {
            return Ok(());
        }
        self.stop();
        self.due.clear();
        self.failing.clear();
        self.remote = new;
        for n in names {
            self.touched(&n);
        }
        Ok(())
    }

    /// The build `name` has a new version
    pub fn touched(&mut self, name: &str) {
        if !self.on() {
            return;
        }
        let now = Instant::now();
        let first = self.due.get(name).map_or(now, |d| d.first);
        let at = (now + self.pace.quiet).min(first + self.pace.longest);
        self.due.insert(name.to_string(), Due { first, at });
    }

    /// Takes note of what ended and starts what is due. `dir` finds a
    /// build's directory.
    pub fn poll(&mut self, dir: impl Fn(&str) -> Option<PathBuf>) -> Vec<News> {
        if let Some(r) = &self.running {
            match r.done.try_recv() {
                Ok(end) => self.ended(end),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(_) => self.ended(Err("the backup stopped by itself".into())),
            }
        }
        if self.running.is_none() {
            let now = Instant::now();
            let next = self.due.iter().filter(|(_, d)| d.at <= now);
            if let Some(name) = next.min_by_key(|(_, d)| d.at).map(|(n, _)| n.clone()) {
                self.push(name, &dir, self.pace.limit);
            }
        }
        std::mem::take(&mut self.news)
    }

    fn push(&mut self, name: String, dir: impl Fn(&str) -> Option<PathBuf>, limit: Duration) {
        self.due.remove(&name);
        let (Some(git), Some(remote), Some(dir)) = (&self.git, self.remote.clone(), dir(&name))
        else {
            return;
        };
        let repo = BuildRepo::at(git.clone(), dir);
        if !repo.exists() {
            return;
        }
        let build = name.clone();
        self.start(Job::Push(name), move |cancel| {
            let head = repo.head().map_err(|e| e.to_string())?;
            if head.is_none() || repo.pushed(&remote).map(|p| p.version) == head {
                return Ok(());
            }
            let ask = Ask {
                user: false,
                limit,
                cancel,
            };
            repo.back_up(&remote, &build, &ask)
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
    }

    /// Tries whether `remote` takes a push, from the first of the
    /// directories `dirs` with a history. The user waits for it, so git's
    /// credential helper may ask. [`News::Try`] tells how it went.
    pub fn start_try(&mut self, remote: &str, dirs: Vec<PathBuf>) -> Result<(), String> {
        let git = self.git.as_ref().ok_or("there is no history: git is off")?;
        check_remote(remote.trim()).map_err(|e| e.to_string())?;
        let repos = dirs
            .into_iter()
            .map(|d| BuildRepo::at(git.clone(), d))
            .collect::<Vec<_>>();
        let repo = repos
            .into_iter()
            .find(|r| r.exists() && r.head().is_ok_and(|h| h.is_some()))
            .ok_or("no build has a version to try with yet: change one first")?;
        // The user waits: what is pushed now is pushed again later
        self.stop();
        let (remote, limit) = (remote.trim().to_string(), self.pace.try_limit);
        self.start(Job::Try, move |cancel| {
            let ask = Ask {
                user: true,
                limit,
                cancel,
            };
            repo.try_back_up(&remote, &ask).map_err(|e| e.to_string())
        });
        Ok(())
    }

    fn start(
        &mut self,
        job: Job,
        f: impl FnOnce(&AtomicBool) -> Result<(), String> + Send + 'static,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, done) = mpsc::channel();
        let c = cancel.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f(&c));
        });
        self.running = Some(Running { job, cancel, done });
    }

    fn ended(&mut self, end: Result<(), String>) {
        let Some(r) = self.running.take() else { return };
        match (r.job, end.err()) {
            (Job::Try, e) => self.news.push(News::Try(e)),
            (Job::Push(name), None) => {
                self.failing.remove(&name);
                self.news.push(News::Build(name, None));
            }
            (Job::Push(name), Some(e)) => {
                if self.failing.get(&name) != Some(&e) {
                    eprintln!("pob host: {name}: the backup: {e}");
                }
                let now = Instant::now();
                self.due.entry(name.clone()).or_insert(Due {
                    first: now,
                    at: now + self.pace.retry,
                });
                self.failing.insert(name.clone(), e.clone());
                self.news.push(News::Build(name, Some(e)));
            }
        }
    }

    /// Stops what runs now and waits for its end, as when the build's
    /// repository is about to move. A push stopped is due again.
    pub fn stop(&mut self) {
        let Some(r) = self.running.take() else { return };
        r.cancel.store(true, Ordering::Relaxed);
        // Unless it ended just before
        let end = r.done.recv().unwrap_or(Ok(()));
        match r.job {
            Job::Push(name) if end.is_err() => self.touched(&name),
            Job::Push(_) => {}
            Job::Try => self
                .news
                .push(News::Try(Some("the backup was stopped".into()))),
        }
    }

    /// Pushes what is left, all together within [`Pace::stopping`]; the
    /// host stops. What isn't pushed is when it next starts.
    pub fn finish(&mut self, dir: impl Fn(&str) -> Option<PathBuf>) {
        let end = Instant::now() + self.pace.stopping;
        let names: Vec<String> = self.due.keys().cloned().collect();
        if !names.is_empty() {
            eprintln!("pob host: backing up the last changes");
        }
        for name in [None].into_iter().chain(names.into_iter().map(Some)) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            if let Some(name) = name {
                self.push(name, &dir, left);
            }
            // The first round waits for one already running
            if let Some(r) = &self.running
                && let Ok(e) = r.done.recv_timeout(left)
            {
                self.ended(e);
            }
            self.stop();
        }
    }

    /// The build's backup for the History tab: the last push and why the
    /// next one failed; `None` when builds aren't backed up
    pub fn status(&self, name: &str, dir: PathBuf) -> Option<(Option<Pushed>, Option<&str>)> {
        let (git, remote) = (self.git.as_ref()?, self.remote.as_ref()?);
        let last = BuildRepo::at(git.clone(), dir).pushed(remote);
        Some((last, self.failing.get(name).map(String::as_str)))
    }
}

impl Drop for Backup {
    fn drop(&mut self) {
        self.stop();
    }
}
