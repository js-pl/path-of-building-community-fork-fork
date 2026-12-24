//! When a build's versions are committed: an agent's step at once, the
//! user's clicks coalesced.

use crate::{BuildRepo, Error, Message, Result, Version};
use std::time::{Duration, Instant};

/// How long the user's edits wait without another before they are
/// committed together
pub const QUIET: Duration = Duration::from_secs(10);

/// Steady editing is committed after this long, however short the pauses
pub const LONGEST: Duration = Duration::from_secs(120);

/// How long [`Recorder::tick`] waits after a commit that failed
const RETRY: Duration = Duration::from_secs(30);

/// At most this many of the coalesced edits' labels go in the commit
const MAX_LABELS: usize = 30;

/// An edit of the user's, for [`Recorder::user_edit`]
#[derive(Clone, Debug, Default)]
pub struct Edit {
    /// The part of the build it changed; empty: none in particular
    pub area: String,
    /// The undo step's label
    pub label: String,
    /// The build's stats before and after it, as [`Totals`] takes them
    pub before: Vec<Option<f64>>,
    pub after: Vec<Option<f64>>,
    /// Trailers the commit gets once each, whichever edits have them
    pub trailers: Vec<(String, String)>,
}

impl Edit {
    pub fn new(area: impl Into<String>, label: impl Into<String>) -> Edit {
        Edit {
            area: area.into(),
            label: label.into(),
            ..Edit::default()
        }
    }
}

/// The trailers for what edits changed together, from the stats before the
/// first and after the last
pub type Totals = fn(&[Option<f64>], &[Option<f64>]) -> Vec<(String, String)>;

/// Records one open build's history:
///
/// - an agent's step is committed before [`Recorder::agent_step`] returns,
///   so a crash never loses it;
/// - what another program wrote to the build's file is committed as its own
///   version ([`Recorder::found`]), in the order things happened;
/// - the user's edits are held and committed together once [`QUIET`]
///   passes without another or [`LONGEST`] since the first, or when an edit
///   is in another area of the build ([`Recorder::tick`]); before any agent
///   step (so the agent's commits stay its own); and on
///   [`Recorder::close`] or drop.
///
/// Made without a repository (no git), it records nothing and every
/// method answers `Ok(None)`, so the caller needs no other path.
#[derive(Debug)]
pub struct Recorder {
    repo: Option<BuildRepo>,
    quiet: Duration,
    longest: Duration,
    totals: Option<Totals>,
    /// What waits to be committed, oldest first
    pending: Vec<Pending>,
    /// The commits made since [`Recorder::take_made`], with their content
    made: Vec<(Version, Vec<u8>)>,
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
    /// The user's edits, coalesced: their areas and labels, and when the
    /// first and the last were made
    Edits {
        labels: Vec<(String, String)>,
        first: Instant,
        last: Instant,
        /// The stats before the first and after the last
        before: Vec<Option<f64>>,
        after: Vec<Option<f64>>,
        trailers: Vec<(String, String)>,
    },
    /// A version of its own, due at once
    Found(Message),
}

impl Pending {
    fn message(&self, totals: Option<Totals>) -> Message {
        let (labels, trailers) = match &self.what {
            What::Found(m) => return m.clone(),
            What::Edits {
                labels,
                before,
                after,
                trailers,
                ..
            } => {
                let mut all = totals.map_or(vec![], |t| t(before, after));
                all.extend(trailers.iter().cloned());
                (labels, all)
            }
        };
        if let [(_, one)] = labels.as_slice() {
            let mut message = Message::user(one.clone());
            message.trailers = trailers;
            return message;
        }
        let mut message = Message::user(subject(labels));
        message.trailers = trailers;
        message.body = labels
            .iter()
            .take(MAX_LABELS)
            .map(|(_, l)| l.clone())
            .collect();
        if labels.len() > MAX_LABELS {
            message
                .body
                .push(format!("and {} more", labels.len() - MAX_LABELS));
        }
        message
    }
}

/// "Tree: 12 changes", or "Tree: 12 changes, Skills: 2" for edits of
/// several areas
fn subject(labels: &[(String, String)]) -> String {
    let mut areas: Vec<(&str, usize)> = Vec::new();
    for (area, _) in labels {
        let area = if area.is_empty() { "Build" } else { area };
        match areas.iter_mut().find(|(a, _)| *a == area) {
            Some((_, n)) => *n += 1,
            None => areas.push((area, 1)),
        }
    }
    let each: Vec<String> = areas
        .iter()
        .enumerate()
        .map(|(i, (area, n))| match (i, n) {
            (0, 1) => format!("{area}: 1 change"),
            (0, n) => format!("{area}: {n} changes"),
            (_, n) => format!("{area}: {n}"),
        })
        .collect();
    each.join(", ")
}

impl Recorder {
    /// Records into `repo`; `None` records nothing
    pub fn new(repo: Option<BuildRepo>) -> Recorder {
        Recorder {
            repo,
            quiet: QUIET,
            longest: LONGEST,
            totals: None,
            pending: Vec::new(),
            made: Vec::new(),
            retry: None,
        }
    }

    /// Waits `quiet` instead of [`QUIET`] before committing the user's edits
    pub fn with_quiet(mut self, quiet: Duration) -> Recorder {
        self.quiet = quiet;
        self
    }

    /// Commits steady editing after `longest` instead of [`LONGEST`]
    pub fn with_longest(mut self, longest: Duration) -> Recorder {
        self.longest = longest;
        self
    }

    /// Gives the user's commits trailers for what they changed
    pub fn with_totals(mut self, totals: Totals) -> Recorder {
        self.totals = Some(totals);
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
    /// build's file. Runs no git: the edit is committed later, with the
    /// ones after it in the same area.
    pub fn user_edit(&mut self, xml: impl Into<String>, edit: Edit) {
        if self.repo.is_none() {
            return;
        }
        let build = xml.into().into_bytes();
        let Edit {
            mut area,
            label,
            before: was,
            after: is,
            trailers: more,
        } = edit;
        if let Some(Pending {
            build: b,
            what:
                What::Edits {
                    labels,
                    last,
                    after,
                    trailers,
                    ..
                },
        }) = self.pending.last_mut()
            && let Some((current, _)) = labels.last()
            // While commits fail, one group: each keeps a whole build
            && (area.is_empty()
                || current.is_empty()
                || *current == area
                || self.retry.is_some())
        {
            if area.is_empty() {
                area.clone_from(current);
            } else if current.is_empty() {
                labels.iter_mut().for_each(|(a, _)| a.clone_from(&area));
            }
            *b = build;
            let edit = (area, label);
            if labels.last() != Some(&edit) {
                labels.push(edit);
            }
            *last = Instant::now();
            *after = is;
            for t in more {
                if !trailers.contains(&t) {
                    trailers.push(t);
                }
            }
            return;
        }
        let now = Instant::now();
        self.pending.push(Pending {
            build,
            what: What::Edits {
                labels: vec![(area, label)],
                first: now,
                last: now,
                before: was,
                after: is,
                trailers: more,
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
        let due = match &self.pending.first()?.what {
            // Nothing more joins edits that something else came after
            What::Edits { first, last, .. } if self.pending.len() == 1 => {
                (*last + self.quiet).min(*first + self.longest)
            }
            _ => Instant::now(),
        };
        Some(self.retry.map_or(due, |r| r.max(due)))
    }

    /// Commits what is due: the user's edits once [`QUIET`] or [`LONGEST`]
    /// passed or their area changed. Call it from a timer or the event loop
    pub fn tick(&mut self) -> Result<Option<Version>> {
        let mut made = None;
        while self.due().is_some_and(|due| Instant::now() >= due) {
            made = self.commit_first()?.or(made);
        }
        Ok(made)
    }

    /// Commits what waits, now, in order; the last version made. What
    /// can't be committed keeps waiting, so the next flush tries again.
    pub fn flush(&mut self) -> Result<Option<Version>> {
        let mut made = None;
        while !self.pending.is_empty() {
            made = self.commit_first()?.or(made);
        }
        Ok(made)
    }

    /// Commits the oldest of what waits
    fn commit_first(&mut self) -> Result<Option<Version>> {
        let (Some(repo), Some(p)) = (&self.repo, self.pending.first()) else {
            return Ok(None);
        };
        match repo.record(&p.build, &p.message(self.totals)) {
            Ok(v) => {
                let p = self.pending.remove(0);
                self.made.extend(v.clone().map(|v| (v, p.build)));
                self.retry = None;
                Ok(v)
            }
            Err(e) => {
                self.retry = Some(Instant::now() + RETRY);
                Err(e)
            }
        }
    }

    /// An agent changed the build to `xml`: the user's edits waiting are
    /// committed first, then this step, before it returns
    pub fn agent_step(&mut self, xml: &str, message: &Message) -> Result<Option<Version>> {
        if let Err(e) = self.flush() {
            let whose = match self.pending.first().map(|p| &p.what) {
                Some(What::Found(_)) => "an earlier version",
                _ => "the user's earlier edits",
            };
            return Err(Error::Earlier(whose, Box::new(e)));
        }
        match &self.repo {
            Some(repo) => {
                let v = repo.commit(xml, message)?;
                self.made.extend(v.clone().map(|v| (v, xml.into())));
                Ok(v)
            }
            None => Ok(None),
        }
    }

    /// The commits made since the last call, oldest first, each with the
    /// build it holds
    pub fn take_made(&mut self) -> Vec<(Version, Vec<u8>)> {
        std::mem::take(&mut self.made)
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
