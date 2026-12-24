//! What a build's versions are called: the id of the last commit, plus how
//! many changes came after it and a word of this run's own,
//! `1a2b3c4d5e+2.4k2p9x`. Before the first commit, and without a history,
//! the count with that word, `run4k2p9x.3`. So what an earlier run called
//! a version it never committed is never taken for one of this. Inside,
//! versions are counted; events go by the count.

use crate::R;
use crate::read::short;
use std::hash::{BuildHasher, DefaultHasher, Hash, Hasher, RandomState};

/// What stands for a build's content when its commits are matched with its
/// versions, in this process only
pub fn content_hash(xml: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    xml.hash(&mut h);
    h.finish()
}

/// A word for the versions of a build opened now, another one each time
fn new_word() -> String {
    let mut n = RandomState::new().hash_one(std::process::id());
    let mut s = String::new();
    for _ in 0..6 {
        s.push(char::from_digit((n % 36) as u32, 36).unwrap());
        n /= 36;
    }
    s
}

/// An open build's versions, counted since it was first opened
#[derive(Clone, Debug)]
pub(crate) struct Versions {
    /// In the names of versions not committed: they are this run's only
    word: String,
    count: u64,
    /// The commits known, each with the version it holds, oldest first
    commits: Vec<(String, u64)>,
    /// The content of the versions after the last commit
    waiting: Vec<(u64, u64)>,
}

impl Versions {
    /// A build as opened
    pub fn new(xml: &str) -> Versions {
        let mut v = Versions {
            word: new_word(),
            count: 0,
            commits: Vec::new(),
            waiting: Vec::new(),
        };
        v.is(xml);
        v
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    /// What the version now holds, as a commit may have it
    pub fn is(&mut self, xml: &str) {
        self.waiting
            .push((self.count, content_hash(xml.as_bytes())));
    }

    /// The build changed to `xml`
    pub fn change(&mut self, xml: &str) {
        self.count += 1;
        self.is(xml);
    }

    /// The version now is `commit`
    pub fn at_commit(&mut self, commit: &str) {
        if !self.commits.iter().any(|(c, _)| c == commit) {
            self.commits.push((commit.into(), self.count));
            self.waiting.clear();
        }
    }

    /// `commit` was made, of this content. The last version it holds;
    /// `None` when it is none of the versions (another program's).
    pub fn made(&mut self, commit: &str, hash: u64) -> Option<u64> {
        if self.commits.iter().any(|(c, _)| c == commit) {
            return None;
        }
        let at = self.waiting.iter().rfind(|(_, h)| *h == hash)?.0;
        self.waiting.retain(|(n, _)| *n > at);
        self.commits.push((commit.into(), at));
        Some(at)
    }

    /// The version now, as text
    pub fn name(&self) -> String {
        self.name_of(self.count)
    }

    /// A version by its count, as text
    pub fn name_of(&self, n: u64) -> String {
        match self.commits.iter().rfind(|(_, at)| *at <= n) {
            Some((c, at)) if *at == n => short(c),
            Some((c, at)) => format!("{}+{}.{}", short(c), n - at, self.word),
            None => format!("run{}.{n}", self.word),
        }
    }

    /// The count of a version given as text; `None` when it is no version
    /// of this run
    pub fn find(&self, name: &str) -> Option<u64> {
        let n = if let Some(n) = name.strip_prefix("run") {
            let n = n.strip_prefix(self.word.as_str())?.strip_prefix('.')?;
            n.parse().ok()?
        } else {
            let (commit, after) = split(name);
            let more = match after {
                Some(after) => {
                    let (n, word) = after.split_once('.')?;
                    if word != self.word {
                        return None;
                    }
                    n.parse().ok()?
                }
                None => 0,
            };
            let (_, at) = self.commits.iter().rfind(|(c, _)| is_commit(c, commit))?;
            at.checked_add(more)?
        };
        (n <= self.count).then_some(n)
    }

    /// Refuses a change planned on another version
    pub fn check(&self, expect: Option<&str>) -> R<()> {
        match expect {
            Some(v) if self.find(v) != Some(self.count) => Err(format!(
                "the build changed since version {}; it is at version {} now: look again",
                crate::text::clean(v, 60, false),
                self.name()
            )),
            _ => Ok(()),
        }
    }
}

/// `1a2b3c4d5e+2.4k2p9x` as the commit and what tells the changes after it
pub(crate) fn split(name: &str) -> (&str, Option<&str>) {
    match name.split_once('+') {
        Some((c, after)) => (c, Some(after)),
        None => (name, None),
    }
}

/// Whether `given` names a commit: as we shorten it, or more of it
pub(crate) fn is_commit(commit: &str, given: &str) -> bool {
    short(commit) == given || (given.len() > 10 && commit.starts_with(given))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(v: &mut Versions, commit: &str, xml: &str) -> Option<u64> {
        v.made(commit, content_hash(xml.as_bytes()))
    }

    #[test]
    fn names_of_versions() {
        let mut v = Versions::new("a");
        let w = v.word.clone();
        let first = v.name();
        assert!(first.starts_with("run") && first.ends_with(".0"), "{first}");
        assert_eq!(v.find(&first), Some(0));
        v.change("b");
        // As found, then the change waits
        assert_eq!(made(&mut v, "aaaaaaaaaaaaaaa", "a"), Some(0));
        assert_eq!(v.name(), format!("aaaaaaaaaa+1.{w}"));
        v.change("c");
        v.change("d");
        let two = v.name_of(2);
        assert_eq!(two, format!("aaaaaaaaaa+2.{w}"));
        // Committed up to the second change: the version stays the same
        // one under both names
        assert_eq!(made(&mut v, "bbbbbbbbbbbbbbb", "c"), Some(2));
        assert_eq!(v.name(), format!("bbbbbbbbbb+1.{w}"));
        assert_eq!(v.find(&two), Some(2));
        let three = format!("aaaaaaaaaa+3.{w}");
        assert_eq!(v.find(&three), Some(3));
        assert!(v.check(Some(&three)).is_ok());
        assert!(v.check(Some(&format!("bbbbbbbbbbbb+1.{w}"))).is_ok());
        assert!(v.check(Some("bbbbbbbbbb")).is_err());
        assert_eq!(v.find(&first), Some(0));
        // Never ones, or of another run
        for n in [
            &format!("aaaaaaaaaa+4.{w}"),
            &format!("aaaaaaaaaa+x.{w}"),
            // Without this run's word it may be another run's
            "aaaaaaaaaa+3",
            "aaaaaaaaaa+3.",
            "aaaaaaaaaa+3.000000x",
            "run000000x.3",
            "aaa",
            "cccccccccc",
            "run0.1",
            "",
            "+1",
            "x+y",
            "3",
        ] {
            assert_eq!(v.find(n), None, "{n}");
            assert!(v.check(Some(n)).is_err(), "{n}");
        }
    }

    /// Edits that come to nothing make no commit; the count goes on, so no
    /// name is given twice
    #[test]
    fn a_name_is_one_state() {
        let mut v = Versions::new("a");
        v.at_commit("aaaaaaaaaaaaaaa");
        assert_eq!(v.name(), "aaaaaaaaaa");
        v.change("b");
        v.change("a");
        v.change("c");
        assert_eq!(v.name(), format!("aaaaaaaaaa+3.{}", v.word));
        // Another program's
        assert_eq!(made(&mut v, "bbbbbbbbbbbbbbb", "z"), None);
        assert_eq!(made(&mut v, "ccccccccccccccc", "c"), Some(3));
        assert_eq!(v.name(), "cccccccccc");
    }
}
