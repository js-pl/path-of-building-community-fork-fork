//! When a build's versions are committed: an agent's step at once, the
//! user's clicks coalesced.

use crate::{BuildRepo, Message, Result, Version};
use std::time::{Duration, Instant};

/// How long the user's edits wait without another before they are
/// committed together
pub const QUIET: Duration = Duration::from_secs(10);

/// How long [`Recorder::tick`] waits after a commit that failed
const RETRY: Duration = Duration::from_secs(30);

/// At most this many of the coalesced edits' labels go in the commit
const MAX_LABELS: usize = 30;

/// Records one open build's history:
///
/// - an agent's step is committed before [`Recorder::agent_step`] returns,
///   so a crash never loses it;
/// - what another program wrote to the build's file is committed as its own
///   version ([`Recorder::found`]), in the order things happened;
/// - the user's edits are held and committed together once [`QUIET`]
///   passes without another ([`Recorder::tick`]), before any agent step
///   (so the agent's commits stay its own), and on [`Recorder::close`] or
///   drop.
///
/// Made without a repository (no git), it records nothing and every
/// method answers `Ok(None)`, so the caller needs no other path.
#[derive(Debug)]
pub struct Recorder {
    repo: Option<BuildRepo>,
    quiet: Duration,
    /// What waits to be committed, oldest first
    pending: Vec<Pending>,
    /// After a commit that failed: not before
    retry: Option<Instant>,
}

#[derive(Debug)]
struct Pending {
    build: Vec<u8>,
    what: What,
}

#[derive(Debug)]
enum What {
    /// The user's edits, coalesced: their labels, and when the last was made
    Edits { labels: Vec<String>, last: Instant },
    /// A version of its own, due at once
    Found(Message),
}

impl Pending {
    fn message(&self) -> Message {
        let labels = match &self.what {
            What::Found(m) => return m.clone(),
            What::Edits { labels, .. } => labels,
        };
        if let [one] = labels.as_slice() {
            return Message::user(one.clone());
        }
        let mut message = Message::user(format!("{} edits", labels.len()));
        message.body = labels.iter().take(MAX_LABELS).cloned().collect();
        if labels.len() > MAX_LABELS {
            message
                .body
                .push(format!("and {} more", labels.len() - MAX_LABELS));
        }
        message
    }
}

impl Recorder {
    /// Records into `repo`; `None` records nothing
    pub fn new(repo: Option<BuildRepo>) -> Recorder {
        Recorder {
            repo,
            quiet: QUIET,
            pending: Vec::new(),
            retry: None,
        }
    }

    /// Waits `quiet` instead of [`QUIET`] before committing the user's edits
    pub fn with_quiet(mut self, quiet: Duration) -> Recorder {
        self.quiet = quiet;
        self
    }

    /// Whether anything is recorded
    pub fn is_enabled(&self) -> bool {
        self.repo.is_some()
    }

    pub fn repo(&self) -> Option<&BuildRepo> {
        self.repo.as_ref()
    }

    /// The user changed the build to `xml`, which the caller saved in the
    /// build's file; `label` is the undo step's. Runs no git: the edit is
    /// committed later, with the ones after it.
    pub fn user_edit(&mut self, xml: impl Into<String>, label: impl Into<String>) {
        if self.repo.is_none() {
            return;
        }
        let (build, label) = (xml.into().into_bytes(), label.into());
        if let Some(Pending {
            build: b,
            what: What::Edits { labels, last },
        }) = self.pending.last_mut()
        {
            *b = build;
            if labels.last() != Some(&label) {
                labels.push(label);
            }
            *last = Instant::now();
            return;
        }
        self.pending.push(Pending {
            build,
            what: What::Edits {
                labels: vec![label],
                last: Instant::now(),
            },
        });
    }

    /// The build's file was found to be `build`, which nobody recorded:
    /// a version of its own, after what waits already and before whatever
    /// comes next. [`Recorder::flush`] commits it.
    pub fn found(&mut self, build: impl Into<Vec<u8>>, message: Message) {
        if self.repo.is_some() {
            self.pending.push(Pending {
                build: build.into(),
                what: What::Found(message),
            });
        }
    }

    /// Whether anything waits to be committed
    pub fn is_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Whether the user's edits wait to be committed
    pub fn has_edits(&self) -> bool {
        self.pending
            .iter()
            .any(|p| matches!(p.what, What::Edits { .. }))
    }

    /// Whether `build` waits to be committed as a version found
    /// ([`Recorder::found`]): only this process has it, should the file
    /// change
    pub fn holds_found(&self, build: &[u8]) -> bool {
        self.pending
            .iter()
            .any(|p| matches!(p.what, What::Found(_)) && p.build == build)
    }

    /// The versions found ([`Recorder::found`]) that wait to be committed
    pub fn held(&self) -> impl Iterator<Item = &[u8]> {
        self.pending
            .iter()
            .filter(|p| matches!(p.what, What::Found(_)))
            .map(|p| p.build.as_slice())
    }

    /// When [`Recorder::tick`] commits what waits, if anything does
    pub fn due(&self) -> Option<Instant> {
        self.pending
            .iter()
            .map(|p| match &p.what {
                What::Edits { last, .. } => *last + self.quiet,
                What::Found(_) => Instant::now(),
            })
            .min()
            .map(|due| self.retry.map_or(due, |r| r.max(due)))
    }

    /// Commits the user's edits if [`QUIET`] passed since the last one;
    /// call it from a timer or the event loop
    pub fn tick(&mut self) -> Result<Option<Version>> {
        match self.due() {
            Some(due) if Instant::now() >= due => self.flush(),
            _ => Ok(None),
        }
    }

    /// Commits what waits, now, in order; the last version made. What
    /// can't be committed keeps waiting, so the next flush tries again.
    pub fn flush(&mut self) -> Result<Option<Version>> {
        let Some(repo) = &self.repo else {
            return Ok(None);
        };
        let mut made = None;
        while let Some(p) = self.pending.first() {
            match repo.record(&p.build, &p.message()) {
                Ok(v) => made = v.or(made),
                Err(e) => {
                    self.retry = Some(Instant::now() + RETRY);
                    return Err(e);
                }
            }
            self.pending.remove(0);
        }
        self.retry = None;
        Ok(made)
    }

    /// An agent changed the build to `xml`: the user's edits waiting are
    /// committed first, then this step, before it returns
    pub fn agent_step(&mut self, xml: &str, message: &Message) -> Result<Option<Version>> {
        self.flush()?;
        match &self.repo {
            Some(repo) => repo.commit(xml, message),
            None => Ok(None),
        }
    }

    /// Drops what waits; the caller keeps it elsewhere
    pub fn forget(&mut self) {
        self.pending.clear();
    }

    /// Commits whatever waits; the build was closed
    pub fn close(mut self) -> Result<Option<Version>> {
        self.flush()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // The last chance not to lose the user's edits; an error here has
        // no one to go to
        let _ = self.flush();
    }
}
