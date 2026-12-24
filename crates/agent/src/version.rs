//! What a build's versions are called: the id of the last commit, plus how
//! many changes came after it, `1a2b3c4d5e+2`. Before the first commit, and
//! without a history, the count with a word of this run's own,
//! `run4k2p9.3`, so a version of an earlier run is never taken for one of
//! this. Inside, versions are counted; events go by the count.

use crate::R;
use crate::read::short;
use std::hash::{BuildHasher, DefaultHasher, Hash, Hasher, RandomState};
use std::sync::OnceLock;

/// What stands for a build's content when its commits are matched with its
/// versions, in this process only
pub fn content_hash(xml: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    xml.hash(&mut h);
    h.finish()
}

/// This run's word, another one each time
fn run() -> &'static str {
    static RUN: OnceLock<String> = OnceLock::new();
    RUN.get_or_init(|| {
        let mut n = RandomState::new().hash_one(std::process::id());
        let mut s = String::from("run");
        for _ in 0..6 {
            s.push(char::from_digit((n % 36) as u32, 36).unwrap());
            n /= 36;
        }
        s
    })
}

/// An open build's versions, counted since it was first opened
#[derive(Clone, Debug, Default)]
pub(crate) struct Versions {
    count: u64,
    /// The commits known, each with the version it holds, oldest first
    commits: Vec<(String, u64)>,
    /// The content of the versions after the last commit
    waiting: Vec<(u64, u64)>,
}

impl Versions {
    /// A build as opened
    pub fn new(xml: &str) -> Versions {
        let mut v = Versions::default();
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
            Some((c, at)) => format!("{}+{}", short(c), n - at),
            None => format!("{}.{n}", run()),
        }
    }

    /// The count of a version given as text; `None` when it is no version
    /// of this run
    pub fn find(&self, name: &str) -> Option<u64> {
        let n = if let Some(n) = name.strip_prefix(run()).and_then(|n| n.strip_prefix('.')) {
            n.parse().ok()?
        } else {
            let (commit, more) = split(name)?;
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

/// `1a2b3c4d5e+2` as the commit and the changes after it
pub(crate) fn split(name: &str) -> Option<(&str, u64)> {
    match name.split_once('+') {
        Some((c, n)) => Some((c, n.parse().ok()?)),
        None => Some((name, 0)),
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
        let first = v.name();
        assert!(first.starts_with("run") && first.ends_with(".0"), "{first}");
        assert_eq!(v.find(&first), Some(0));
        v.change("b");
        // As found, then the change waits
        assert_eq!(made(&mut v, "aaaaaaaaaaaaaaa", "a"), Some(0));
        assert_eq!(v.name(), "aaaaaaaaaa+1");
        v.change("c");
        v.change("d");
        let two = v.name_of(2);
        assert_eq!(two, "aaaaaaaaaa+2");
        // Committed up to the second change: the version stays the same
        // one under both names
        assert_eq!(made(&mut v, "bbbbbbbbbbbbbbb", "c"), Some(2));
        assert_eq!(v.name(), "bbbbbbbbbb+1");
        assert_eq!(v.find(&two), Some(2));
        assert_eq!(v.find("aaaaaaaaaa+3"), Some(3));
        assert!(v.check(Some("aaaaaaaaaa+3")).is_ok());
        assert!(v.check(Some("bbbbbbbbbbbb+1")).is_ok());
        assert!(v.check(Some("bbbbbbbbbb")).is_err());
        assert_eq!(v.find(&first), Some(0));
        // Never ones, or of another run
        for n in [
            "aaaaaaaaaa+4",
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
        assert_eq!(v.name(), "aaaaaaaaaa+3");
        // Another program's
        assert_eq!(made(&mut v, "bbbbbbbbbbbbbbb", "z"), None);
        assert_eq!(made(&mut v, "ccccccccccccccc", "c"), Some(3));
        assert_eq!(v.name(), "cccccccccc");
    }
}
