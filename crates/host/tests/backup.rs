//! The host's backup: which builds go where and when, and that nothing
//! waits for it

use agent::Grant;
use history::Git;
use host::FsStore;
use host::backup::Pace;
use host::ui::{Host, Msg};
use serde_json::{Value as J, json};
use session::typed::TypedData;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};

fn data() -> &'static TypedData {
    static DATA: OnceLock<TypedData> = OnceLock::new();
    DATA.get_or_init(|| {
        let src =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../upstream/PathOfBuilding/src");
        TypedData::from_source(&src).unwrap()
    })
}

struct Dir(PathBuf);

impl Dir {
    /// With the build `RF` in `builds`, and an empty bare repository
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("pob-backup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("builds/RF")).unwrap();
        std::fs::create_dir_all(d.join("backup.git")).unwrap();
        let corpus =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/generated/gen-0003.xml");
        std::fs::copy(corpus, d.join("builds/RF/build.xml")).unwrap();
        let d = Dir(d);
        git_in(&d.0.join("backup.git"), &["init", "--quiet", "--bare"]);
        d
    }

    fn remote(&self) -> String {
        self.0.join("backup.git").to_str().unwrap().into()
    }

    /// The backup's branches, each with its commit
    fn backed_up(&self) -> Vec<(String, String)> {
        let format = "--format=%(refname) %(objectname)";
        git_in(&self.0.join("backup.git"), &["for-each-ref", format])
            .lines()
            .map(|l| l.split_once(' ').unwrap())
            .map(|(b, v)| (b.into(), v.into()))
            .collect()
    }

    fn break_history(&self) {
        std::fs::write(self.0.join("builds/RF/.git/refs/heads/main"), "").unwrap();
    }

    fn head(&self, build: &str) -> String {
        git_in(&self.0.join("builds").join(build), &["rev-parse", "main"])
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git_in(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(dir).args(args).output();
    let o = o.unwrap();
    assert!(o.status.success(), "{args:?}: {o:?}");
    String::from_utf8(o.stdout).unwrap().trim().into()
}

const QUICK: Pace = Pace {
    quiet: Duration::from_millis(100),
    longest: Duration::from_secs(1),
    retry: Duration::from_secs(1),
    limit: Duration::from_secs(60),
    try_limit: Duration::from_secs(60),
    stopping: Duration::from_secs(60),
};

/// A running host with a page on it
struct Run {
    msgs: mpsc::Sender<Msg>,
    out: mpsc::Receiver<host::ws::Out>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Run {
    fn new(dir: &Dir, git: &Git, remote: &str, pace: Pace) -> Run {
        let store = FsStore::new(dir.0.join("builds"), Some(git.clone()));
        let remote = remote.to_string();
        let settings = dir.0.join("settings.json");
        let (msgs, inbox) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut h = Host::new(data(), store);
            h.default_build = Some("RF".into());
            h.settings = Some(settings);
            h.backup.set_pace(pace);
            h.set_backup(&remote).unwrap();
            h.run(inbox);
        });
        let (tx, out) = mpsc::channel();
        msgs.send(Msg::Open { client: 1, out: tx }).unwrap();
        Run {
            msgs,
            out,
            thread: Some(thread),
        }
    }

    /// The next message to the page that `f` takes
    fn wait(&self, f: impl Fn(&J) -> bool) -> J {
        let end = Instant::now() + Duration::from_secs(90);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let Ok(host::ws::Out::Text(t)) = self.out.recv_timeout(left) else {
                panic!("no such message");
            };
            let m: J = serde_json::from_str(&t).unwrap();
            if f(&m) {
                return m;
            }
        }
    }

    fn host(&self, what: &str, args: J) -> J {
        let text = json!({ "id": 9, "host": what, "args": args }).to_string();
        self.msgs.send(Msg::Ui { client: 1, text }).unwrap();
        self.wait(|m| m["id"] == 9)
    }

    fn level(&self, level: u32) -> J {
        let (reply, answer) = mpsc::channel();
        self.msgs
            .send(Msg::Agent(host::control::Call {
                grant: Grant::new("claude", "claude-1").with_build("RF"),
                line: json!({ "verb": "set_level", "level": level }).to_string(),
                reply,
                progress: false,
                cancel: Default::default(),
            }))
            .unwrap();
        serde_json::from_str(&answer.recv().unwrap()).unwrap()
    }

    fn stop(&mut self) {
        let _ = self.msgs.send(Msg::Stop);
        self.thread.take().unwrap().join().unwrap();
    }
}

#[test]
fn versions_are_backed_up() {
    let Some(git) = Git::find() else { return };
    let dir = Dir::new("versions");
    let rf = "refs/heads/builds/RF".to_string();
    let mut r = Run::new(&dir, &git, &dir.remote(), QUICK);
    r.level(60);
    // An agent's copy stays here
    let (reply, answer) = mpsc::channel();
    let grant = Grant::new("claude", "claude-1").with_build("RF");
    let line = json!({ "verb": "copy", "name": "try" }).to_string();
    let call = host::control::Call {
        grant,
        line,
        reply,
        progress: false,
        cancel: Default::default(),
    };
    r.msgs.send(Msg::Agent(call)).unwrap();
    assert!(answer.recv().unwrap().contains("ok"));
    let e = r.wait(|m| m["event"] == "backup");
    assert_eq!((&e["build"], &e["error"]), (&json!("RF"), &J::Null));
    assert_eq!(dir.backed_up(), [(rf.clone(), dir.head("RF"))]);
    let b = r.host("history", json!({}))["ok"]["backup"].clone();
    assert_eq!(b["version"], dir.head("RF"));
    assert_eq!(b["branch"], "builds/RF");
    assert!(b["time"].as_u64().unwrap() > 1_700_000_000, "{b}");
    // Each later step too, not only what was there when the host started
    for level in [70, 71] {
        r.level(level);
        while dir.backed_up() != [(rf.clone(), dir.head("RF"))] {
            r.wait(|m| m["event"] == "backup");
        }
    }
    r.stop();

    // What is new when the host stops goes along
    let slow = Pace {
        quiet: Duration::from_secs(3600),
        longest: Duration::from_secs(3600),
        ..QUICK
    };
    let mut r = Run::new(&dir, &git, &dir.remote(), slow);
    r.level(61);
    assert_ne!(dir.backed_up()[0].1, dir.head("RF"));
    r.stop();
    assert_eq!(dir.backed_up(), [(rf.clone(), dir.head("RF"))]);

    // And what a run without a backup, or one that crashed, left
    let mut r = Run::new(&dir, &git, "", QUICK);
    r.level(62);
    assert_eq!(r.host("history", json!({}))["ok"]["backup"], J::Null);
    r.stop();
    assert_ne!(dir.backed_up()[0].1, dir.head("RF"));
    let mut r = Run::new(&dir, &git, &dir.remote(), QUICK);
    r.wait(|m| m["event"] == "backup");
    assert_eq!(dir.backed_up(), [(rf.clone(), dir.head("RF"))]);

    // A new history goes beside the old one
    let old = dir.head("RF");
    dir.break_history();
    let a = r.host("newHistory", json!({}));
    assert!(a.get("ok").is_some(), "{a}");
    r.level(63);
    while dir.backed_up().len() < 2 {
        r.wait(|m| m["event"] == "backup");
    }
    r.stop();
    let new = format!("{rf}@2");
    assert_eq!(dir.backed_up(), [(rf, old), (new, dir.head("RF"))]);
}

#[test]
fn nothing_waits_for_a_silent_server() {
    let Some(git) = Git::find() else { return };
    let dir = Dir::new("silent");
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/builds.git", l.local_addr().unwrap());
    let (tx, asked) = mpsc::channel();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for c in l.incoming() {
            held.push(c);
            let _ = tx.send(());
        }
    });
    let pace = Pace {
        stopping: Duration::from_secs(1),
        ..QUICK
    };
    let mut r = Run::new(&dir, &git, "", pace);
    r.level(60);
    let rf = dir.0.join("builds/RF");
    git_in(&rf, &["config", "http.proxy", ""]);
    let a = r.host("setSettings", json!({ "backup": url }));
    assert_eq!(a["ok"]["backup"], url.as_str(), "{a}");
    asked.recv_timeout(Duration::from_secs(60)).unwrap();
    // It hangs now; the engine goes on
    let start = Instant::now();
    assert!(r.level(61).get("ok").is_some());
    // The repository is free to move
    dir.break_history();
    let a = r.host("newHistory", json!({}));
    assert!(a.get("ok").is_some(), "{a}");
    git_in(&rf, &["config", "http.proxy", ""]);
    r.level(62);
    assert!(start.elapsed() < Duration::from_secs(20));
    let start = Instant::now();
    r.stop();
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn the_backup_is_tried_first() {
    let Some(git) = Git::find() else { return };
    let dir = Dir::new("try");
    let mut r = Run::new(&dir, &git, "", QUICK);
    let tried = |r: &Run, remote: &str| -> J {
        let a = r.host("tryBackup", json!({ "remote": remote }));
        match a.get("error") {
            Some(e) => e.clone(),
            None => r.wait(|m| m["event"] == "backupTry")["error"].clone(),
        }
    };
    let e = tried(&r, &dir.remote());
    assert!(
        e.as_str().unwrap().contains("no build has a version"),
        "{e}"
    );
    r.level(60);
    assert_eq!(tried(&r, &dir.remote()), J::Null);
    assert!(dir.backed_up().is_empty(), "a try pushes nothing");
    let none = dir.0.join("none").to_str().unwrap().to_string();
    let e = tried(&r, &none);
    assert!(
        e.as_str().unwrap().contains("not appear to be a git"),
        "{e}"
    );
    // A password is neither taken nor written down
    let bad = "https://me:SECRET@example.invalid/b.git";
    for e in [
        tried(&r, bad),
        r.host("setSettings", json!({ "backup": bad }))["error"].clone(),
    ] {
        let e = e.as_str().unwrap();
        assert!(e.contains("password") && !e.contains("SECRET"), "{e}");
    }
    assert!(!dir.0.join("settings.json").exists());
    r.stop();
}
