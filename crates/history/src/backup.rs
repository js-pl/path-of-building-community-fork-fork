//! The backup: a build's history pushed to a second place the user
//! chooses, a private repository online or a folder on another disk.
//!
//! One repository holds every build, each on a branch of its own
//! (`builds/<name>`). A push never forces: where the branch has another
//! history (a build that was started over, another PC's), the next of
//! `builds/<name>@2`, ... is used. Git logs in as the user set it up; no
//! password or token is taken, kept or shown.

use crate::{BRANCH, BuildRepo, Error, Result, Version};
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What was pushed last, in the build's `.git`
const MARK: &str = "pob-backup";
/// How many branches of other histories a push passes over
const MOST: u32 = 20;
/// Stands in messages for an address
const PLACE: &str = "<the backup>";

/// How a push may take its time and the user's
pub struct Ask<'a> {
    /// The user waits for it: the credential helper may open its window
    pub user: bool,
    /// It is stopped, with all it started, after this long
    pub limit: Duration,
    /// Set to stop it at once
    pub cancel: &'a AtomicBool,
}

/// What a build's last push to a place was
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushed {
    pub version: Version,
    pub branch: String,
    /// When, in seconds since 1970
    pub time: u64,
}

/// Whether git can push to `remote` as we do: an address without a
/// password in it, or the full path of a folder. An error says why not,
/// without repeating it.
pub fn check_remote(remote: &str) -> Result<()> {
    let bad = |e: &str| Err(Error::Invalid(format!("the backup's address {e}")));
    if remote.is_empty() || remote.trim() != remote {
        return bad("is empty or has spaces around it");
    }
    if remote.starts_with('-') || remote.chars().any(char::is_control) || remote.contains("::") {
        return bad("is none git can push to");
    }
    if let Some((scheme, rest)) = remote.split_once("://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let user = host.rsplit_once('@').map(|(u, _)| u);
        return match scheme.to_ascii_lowercase().as_str() {
            // A name alone may be a token too
            "https" | "http" if user.is_some() => bad(
                "has a name, password or token in it: leave it out, git asks your credential helper",
            ),
            "https" | "http" if rest.contains(['?', '#']) => {
                bad("has more after the repository, which may be a token: leave it out")
            }
            "ssh" if user.is_some_and(|u| u.contains(':')) => {
                bad("has a password in it: use an SSH key")
            }
            "https" | "http" | "ssh" if host.is_empty() => bad("names no server"),
            "https" | "http" | "ssh" | "file" => Ok(()),
            _ => bad("starts with none of https://, ssh:// and file://"),
        };
    }
    if Path::new(remote).is_absolute() {
        return Ok(());
    }
    // `git@github.com:me/builds.git`
    match remote.split_once(':') {
        Some((host, path))
            if host.len() > 1 && !path.is_empty() && !host.contains(['/', '\\', ' ']) =>
        {
            Ok(())
        }
        _ => bad("is neither one of https:// or ssh:// nor the full path of a folder"),
    }
}

/// The branch of the build `name`: two names never give the same. What a
/// branch can't have is written as `%` and two hex digits.
pub fn branch(name: &str) -> String {
    let mut out = String::from("builds/");
    for (i, c) in name.char_indices() {
        let last = i + c.len_utf8() == name.len();
        let plain = match c {
            '.' => {
                i > 0 && !last && !name[i..].starts_with("..") && !name[i..].starts_with(".lock")
            }
            '-' | '_' | '(' | ')' | '+' | ',' | '=' | '!' | '\'' | '&' | '#' => true,
            c if c.is_ascii() => c.is_ascii_alphanumeric(),
            c => !c.is_control() && !c.is_whitespace(),
        };
        if plain {
            out.push(c);
        } else {
            for b in c.to_string().bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

/// Git's message without any address: one may have a token in it, also one
/// git made from ours (`url.<base>.insteadOf`)
fn without_addresses(text: &str, remote: &str) -> String {
    let text = text.replace(remote, PLACE);
    let lines: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(12)
        .map(|l| {
            let words = l.split(' ').map(|w| match w.contains("://") {
                true => PLACE,
                false => w,
            });
            words.collect::<Vec<_>>().join(" ")
        })
        .collect();
    lines.join("\n")
}

impl BuildRepo {
    /// Pushes the history to the backup at `remote`, to the branch of the
    /// build `name`. Never forced. `None` when there is nothing to push.
    pub fn back_up(&self, remote: &str, name: &str, ask: &Ask) -> Result<Option<Pushed>> {
        check_remote(remote)?;
        let Some(version) = self.head()? else {
            return Ok(None);
        };
        let end = Instant::now() + ask.limit;
        for k in 1..=MOST {
            let branch = match k {
                1 => branch(name),
                k => format!("{}@{k}", branch(name)),
            };
            let to = format!("{}:refs/heads/{branch}", version.as_str());
            if self.push_to(remote, &[], &to, ask, end)? {
                let time = SystemTime::now().duration_since(UNIX_EPOCH);
                let pushed = Pushed {
                    version,
                    branch,
                    time: time.map_or(0, |t| t.as_secs()),
                };
                self.mark(remote, &pushed)?;
                return Ok(Some(pushed));
            }
        }
        Err(Error::Invalid(format!(
            "the backup has {MOST} other histories of a build of this name"
        )))
    }

    /// Whether the backup at `remote` takes a push, without pushing
    pub fn try_back_up(&self, remote: &str, ask: &Ask) -> Result<()> {
        check_remote(remote)?;
        let end = Instant::now() + ask.limit;
        let head = self
            .head()?
            .ok_or_else(|| Error::Invalid(format!("{BRANCH} has no version yet")))?;
        // A name no build's branch has
        let to = format!("{}:refs/heads/pob-try", head.as_str());
        self.push_to(remote, &["--dry-run"], &to, ask, end)?;
        Ok(())
    }

    /// The last push of this build to `remote`, if there was one
    pub fn pushed(&self, remote: &str) -> Option<Pushed> {
        let text = std::fs::read_to_string(self.dir.join(".git").join(MARK)).ok()?;
        let mut parts = text.trim().splitn(4, ' ');
        if parts.next()? != place_hash(remote) {
            return None;
        }
        Some(Pushed {
            time: parts.next()?.parse().ok()?,
            version: Version(parts.next()?.into()),
            branch: parts.next()?.into(),
        })
    }

    fn mark(&self, remote: &str, p: &Pushed) -> Result<()> {
        // The address itself stays out of the build's directory
        let (hash, version) = (place_hash(remote), p.version.as_str());
        let text = format!("{hash} {} {version} {}\n", p.time, p.branch);
        crate::write(&self.dir.join(".git").join(MARK), text.as_bytes())
    }

    /// Pushes; `false` when the branch there has another history
    fn push_to(
        &self,
        remote: &str,
        more: &[&str],
        refspec: &str,
        ask: &Ask,
        end: Instant,
    ) -> Result<bool> {
        let mut args = vec![
            // Its warnings would hide what matters
            "-c",
            "push.negotiate=false",
            "push",
            "--porcelain",
            "--no-verify",
            "--no-force",
            "--no-follow-tags",
            "--no-signed",
            "--recurse-submodules=no",
        ];
        args.extend(more);
        args.extend(["--", remote, refspec]);
        let mut cmd = self.git.command(&self.dir, &args);
        self.quieted(&mut cmd, ask.user);
        let failed = |e: String| Error::Invalid(without_addresses(&e, remote));
        let done = run_until(cmd, end, ask.cancel).map_err(failed)?;
        if done.ok {
            return Ok(true);
        }
        // `!<tab>from:to<tab>[rejected] (fetch first)`: not one a server
        // refuses for its own reasons, which is `[remote rejected]`
        let other = done.out.lines().any(|l| {
            l.starts_with('!')
                && l.split('\t')
                    .nth(2)
                    .is_some_and(|r| r.starts_with("[rejected]"))
        });
        if other {
            return Ok(false);
        }
        // Why a server refuses the branch is in that line, the rest apart
        let refused = done.out.lines().filter(|l| l.starts_with('!'));
        let mut why: Vec<&str> = refused.filter_map(|l| l.split('\t').nth(2)).collect();
        why.push(done.err.trim());
        if why.iter().all(|w| w.is_empty()) {
            why = vec!["git push failed and didn't say why"];
        }
        Err(failed(why.join("\n")))
    }

    /// Sets what git may ask, and in which language it answers
    fn quieted(&self, cmd: &mut Command, user: bool) {
        // Its answer is read
        cmd.env("LC_ALL", "C").env("LANGUAGE", "");
        // These print what is sent
        for v in [
            "GIT_TRACE",
            "GIT_TRACE_CURL",
            "GIT_TRACE_PACKET",
            "GIT_CURL_VERBOSE",
        ] {
            cmd.env_remove(v);
        }
        cmd.env("GIT_ALLOW_PROTOCOL", "https:http:ssh:file");
        if !user {
            // No window out of nowhere: it fails, which the app shows
            cmd.env("GCM_INTERACTIVE", "never")
                .env("GIT_ASKPASS", "")
                .env("SSH_ASKPASS_REQUIRE", "never");
        }
        // SSH would ask on a terminal nobody sees. A command of the user's
        // own is left as it is; the time limit is what stops it.
        let own = ["GIT_SSH_COMMAND", "GIT_SSH"]
            .iter()
            .any(|v| std::env::var_os(v).is_some())
            || self
                .git
                .run(&self.dir, &["config", "--get", "core.sshCommand"], None)
                .is_ok();
        if !own {
            cmd.env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes");
        }
    }
}

fn place_hash(remote: &str) -> String {
    // FNV-1a, as this only tells whether the address changed
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in remote.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

struct Done {
    ok: bool,
    out: String,
    err: String,
}

/// Runs a command until it ends, `end` or `cancel`, when it is stopped with
/// the programs it started
fn run_until(
    mut cmd: Command,
    end: Instant,
    cancel: &AtomicBool,
) -> std::result::Result<Done, String> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git doesn't run: {e}"))?;
    let out = read(child.stdout.take());
    let err = read(child.stderr.take());
    let mut wait = Duration::from_millis(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {}
            Err(e) => {
                stop(&mut child);
                return Err(format!("git doesn't run: {e}"));
            }
        }
        let cancelled = cancel.load(Ordering::Relaxed);
        if cancelled || Instant::now() >= end {
            stop(&mut child);
            return Err(match cancelled {
                true => "the backup was stopped".into(),
                false => "the backup didn't answer in time".into(),
            });
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_millis(100));
    };
    // A program left running may hold them open
    let text = |r: mpsc::Receiver<Vec<u8>>| {
        let bytes = r.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(Done {
        ok: status.success(),
        out: text(out),
        err: text(err),
    })
}

/// Reads all of a pipe on a thread of its own
fn read(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut bytes);
        }
        let _ = tx.send(bytes);
    });
    rx
}

/// Kills git and what it started (`git-remote-https`, `ssh`, a helper),
/// which would go on without it
fn stop(child: &mut Child) {
    let id = child.id();
    let mut all = if cfg!(windows) {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &id.to_string()]);
        c
    } else {
        let mut c = Command::new("kill");
        c.args(["-KILL", "--", &format!("-{id}")]);
        c
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        all.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = all
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let folder = if cfg!(windows) {
            r"D:\builds.git"
        } else {
            "/mnt/builds.git"
        };
        for ok in [
            "https://github.com/me/builds.git",
            "ssh://git@github.com/me/builds.git",
            "git@github.com:me/builds.git",
            "file:///mnt/builds.git",
            folder,
        ] {
            assert!(check_remote(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            " https://github.com/me/b",
            "https://me:SECRET@github.com/me/builds.git",
            "https://SECRET@github.com/me/builds.git",
            "https://github.com/me/builds.git?private_token=SECRET",
            "ssh://git:SECRET@github.com/me/builds.git",
            "ext::sh -c SECRET",
            "ftp://SECRET/x",
            "https:///x",
            "--force",
            "origin",
            "builds.git",
            "../SECRET",
            "a\nb:c",
        ] {
            let e = check_remote(bad).expect_err(bad).to_string();
            assert!(!e.contains("SECRET"), "{e}");
        }
    }

    #[test]
    fn branches() {
        assert_eq!(branch("RF"), "builds/RF");
        assert_eq!(branch("RF (2)"), "builds/RF%20(2)");
        assert_eq!(branch("Öl 100%"), "builds/Öl%20100%25");
        assert_eq!(branch("a@2"), "builds/a%402");
        assert_eq!(branch(".x..y.lock"), "builds/%2Ex%2E.y%2Elock");
        assert_eq!(branch("v1.2."), "builds/v1.2%2E");
    }

    #[test]
    fn messages_have_no_address() {
        let r = "https://host/me/b.git";
        let m = "fatal: unable to access 'https://me:TOKEN@host/me/b.git/': no\n\nsee https://x/y";
        let clean = without_addresses(m, r);
        assert!(
            !clean.contains("TOKEN") && !clean.contains("://"),
            "{clean}"
        );
        assert!(clean.ends_with(&format!("no\nsee {PLACE}")), "{clean}");
    }
}
