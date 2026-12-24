//! The backup, against bare repositories in folders and a server that
//! never answers

use history::backup::{Ask, branch};
use history::{BuildRepo, Git, Message};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const V1: &str = "<PathOfBuilding>\n\t<Build level=\"1\"/>\n</PathOfBuilding>\n";
const V2: &str = "<PathOfBuilding>\n\t<Build level=\"2\"/>\n</PathOfBuilding>\n";
const V3: &str = "<PathOfBuilding>\n\t<Build level=\"3\"/>\n</PathOfBuilding>\n";
static GO: AtomicBool = AtomicBool::new(false);

fn scratch(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "backup-{name}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output();
    let out = out.unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A bare repository, and its full path
fn bare(root: &Path) -> (PathBuf, String) {
    let dir = root.join("backup.git");
    std::fs::create_dir(&dir).unwrap();
    run(&dir, &["init", "--quiet", "--bare"]);
    let path = dir.to_str().unwrap().to_string();
    (dir, path)
}

fn build(root: &Path, dir: &str, xml: &str) -> BuildRepo {
    let r = BuildRepo::open(Git::at("git").unwrap(), root.join(dir)).unwrap();
    r.commit(xml, &Message::user("a")).unwrap();
    r
}

fn ask(secs: u64) -> Ask<'static> {
    Ask {
        user: false,
        limit: Duration::from_secs(secs),
        cancel: &GO,
    }
}

#[test]
fn one_repository_holds_every_build() {
    let root = scratch("all");
    let (dir, remote) = bare(&root);
    let at = |b: &str| run(&dir, &["rev-parse", &format!("refs/heads/{b}")]);
    let a = build(&root, "a", V1);
    let b = build(&root, "b", V2);
    assert_eq!(a.pushed(&remote), None);
    for _ in 0..2 {
        let p = a.back_up(&remote, "RF", &ask(60)).unwrap().unwrap();
        assert_eq!(
            (p.branch.as_str(), Some(&p.version)),
            ("builds/RF", a.head().unwrap().as_ref())
        );
        assert_eq!(a.pushed(&remote), Some(p));
        b.back_up(&remote, "Cold: Öl/?", &ask(60)).unwrap().unwrap();
        a.commit(V3, &Message::user("b")).unwrap();
    }
    assert_eq!(
        at(&branch("Cold: Öl/?")),
        b.head().unwrap().unwrap().as_str()
    );
    assert_eq!(at("builds/RF"), a.pushed(&remote).unwrap().version.as_str());
    assert_eq!(a.pushed("https://example.invalid/x.git"), None);

    // Another build of the name, as after a new history: beside the first,
    // which stays, and there again the next time
    let c = build(&root, "c", V2);
    let first = at("builds/RF");
    for xml in [V3, V1] {
        let p = c.back_up(&remote, "RF", &ask(60)).unwrap().unwrap();
        assert_eq!(p.branch, "builds/RF@2");
        c.commit(xml, &Message::user("c")).unwrap();
    }
    assert_eq!(at("builds/RF"), first);

    // What the backup is for: the build with its versions, back from it
    let back = root.join("back");
    let from = [
        "clone",
        "--quiet",
        "--single-branch",
        "--branch",
        "builds/RF",
    ];
    run(
        &root,
        &[&from[..], &[&remote, back.to_str().unwrap()]].concat(),
    );
    run(&back, &["branch", "-m", "main"]);
    let r = BuildRepo::open(Git::at("git").unwrap(), &back).unwrap();
    assert_eq!(r.log(9).unwrap().len(), 2);
    assert_eq!(r.head().unwrap().unwrap().as_str(), first);
}

#[test]
fn a_refusal_or_a_missing_place_is_an_error() {
    let root = scratch("refused");
    let (dir, remote) = bare(&root);
    let a = build(&root, "a", V1);
    a.try_back_up(&remote, &ask(60)).unwrap();
    assert_eq!(run(&dir, &["for-each-ref"]), "", "a try pushes nothing");
    run(&dir, &["config", "receive.hideRefs", "refs/heads"]);
    for e in [
        a.back_up(&remote, "RF", &ask(60)).unwrap_err().to_string(),
        a.try_back_up(&remote, &ask(60))
            .err()
            .map_or("hidden".into(), |e| e.to_string()),
    ] {
        assert!(e.contains("hidden"), "{e}");
    }
    assert_eq!(a.pushed(&remote), None);
    let none = root.join("nowhere.git");
    let e = a
        .back_up(none.to_str().unwrap(), "RF", &ask(60))
        .unwrap_err();
    assert!(
        e.to_string().contains("not appear to be a git repository"),
        "{e}"
    );
    for bad in [
        "--force",
        "origin",
        "https://me:SECRET@example.invalid/x.git",
    ] {
        let e = a.back_up(bad, "RF", &ask(60)).unwrap_err().to_string();
        assert!(!e.contains("SECRET"), "{e}");
    }
}

/// A server that takes connections and says nothing. Tells when one is made
/// and when it is closed.
fn silent() -> (String, mpsc::Receiver<()>, mpsc::Receiver<()>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/builds.git", l.local_addr().unwrap());
    let (opened, open) = mpsc::channel();
    let (tx, closed) = mpsc::channel();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let _ = opened.send(());
            let _ = c.unwrap().read_to_end(&mut Vec::new());
            let _ = tx.send(());
        }
    });
    (url, open, closed)
}

#[test]
fn a_silent_server_is_given_up_on() {
    let root = scratch("silent");
    let a = build(&root, "a", V1);
    // Not through a proxy
    run(a.dir(), &["config", "http.proxy", ""]);
    let (url, open, closed) = silent();
    // On a slow machine the time can be up before git connects, which leaves
    // nothing to close: then once more with longer
    let connected = [2, 10, 40].into_iter().any(|limit| {
        let start = Instant::now();
        let e = a.back_up(&url, "RF", &ask(limit)).unwrap_err().to_string();
        assert!(e.contains("in time"), "{e}");
        assert!(start.elapsed() < Duration::from_secs(limit + 18));
        open.recv_timeout(Duration::from_secs(1)).is_ok()
    });
    assert!(connected, "git never connected");
    // What git started ended with it
    closed.recv_timeout(Duration::from_secs(20)).unwrap();

    let cancel = AtomicBool::new(false);
    std::thread::scope(|s| {
        let stop = &cancel;
        s.spawn(move || {
            // Cancelled in any case, or the other thread would wait on
            let connected = open.recv_timeout(Duration::from_secs(60));
            stop.store(true, Ordering::Relaxed);
            connected.unwrap();
        });
        let ask = Ask {
            user: true,
            limit: Duration::from_secs(120),
            cancel: &cancel,
        };
        let e = a.try_back_up(&url, &ask).unwrap_err().to_string();
        assert!(e.contains("stopped"), "{e}");
    });
    closed.recv_timeout(Duration::from_secs(20)).unwrap();
}

/// The user's git may turn an address into one with a token
#[test]
fn a_token_is_never_shown() {
    let root = scratch("token");
    let a = build(&root, "a", V1);
    run(a.dir(), &["config", "http.proxy", ""]);
    // Nothing listens there
    let key = "url.http://me:TOKEN@127.0.0.1:1/.insteadOf";
    run(a.dir(), &["config", key, "https://example.invalid/"]);
    let e = a
        .back_up("https://example.invalid/b.git", "RF", &ask(60))
        .unwrap_err()
        .to_string();
    assert!(!e.contains("TOKEN") && !e.contains("://"), "{e}");
    assert!(
        e.contains("127.0.0.1") || e.contains("unable to access"),
        "{e}"
    );
}
