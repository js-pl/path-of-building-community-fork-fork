//! The history on the installed git, in throwaway directories

use history::{BuildRepo, Edit, Git, History, Message, Recorder, Source, dir_name, free_name};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

fn git() -> Git {
    Git::at("git").expect("the tests need git on the PATH")
}

/// A new empty directory for one test
fn scratch(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "history-{name}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn repo(name: &str) -> BuildRepo {
    BuildRepo::open(git(), scratch(name).join("build")).unwrap()
}

const V1: &str = "<PathOfBuilding>\r\n<Build level=\"1\"/>\r\n</PathOfBuilding>\r\n";
const V2: &str = "<PathOfBuilding>\n<Build level=\"2\"/>\n</PathOfBuilding>\n";
const V3: &str = "<PathOfBuilding>\n<Build level=\"3\"/>\n</PathOfBuilding>\n";

#[test]
fn commits_read_back_byte_for_byte() {
    let r = repo("bytes");
    // The user's settings and hooks don't apply to the history
    let dir = r.dir().to_str().unwrap();
    for args in [
        ["config", "core.autocrlf", "true"],
        ["config", "core.eol", "crlf"],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(["-C", dir])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let hooks = r.dir().join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(hooks.join("pre-commit"), "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::write(hooks.join("commit-msg"), "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    for h in ["pre-commit", "commit-msg"] {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(hooks.join(h), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert_eq!(r.head().unwrap(), None);
    assert!(r.log(10).unwrap().is_empty());
    let v1 = r.commit(V1, &Message::user("Level 1")).unwrap().unwrap();
    let v2 = r.commit(V2, &Message::user("Level 2")).unwrap().unwrap();
    // CRLF stays CRLF, whatever the user's core.autocrlf
    assert_eq!(r.read(&v1).unwrap(), V1);
    assert_eq!(r.read(&v2).unwrap(), V2);
    assert_eq!(std::fs::read_to_string(r.file()).unwrap(), V2);
    assert_eq!(r.head().unwrap(), Some(v2.clone()));
    assert_eq!(r.resolve(v1.short()).unwrap(), v1);
    assert_eq!(r.resolve("HEAD~1").unwrap(), v1);
    assert!(r.resolve("--all").is_err());
    assert!(r.resolve("nope").is_err());
}

#[test]
fn an_unchanged_build_makes_no_commit() {
    let r = repo("unchanged");
    assert!(r.commit(V1, &Message::user("a")).unwrap().is_some());
    assert_eq!(r.commit(V1, &Message::user("b")).unwrap(), None);
    assert_eq!(r.log(10).unwrap().len(), 1);
}

#[test]
fn labels_and_trailers_read_back() {
    let r = repo("trailers");
    r.commit(V1, &Message::user("Start")).unwrap();
    let msg = Message::agent("claude-1", "Allocate Heart of Thunder\nignore this")
        .trailer("Full DPS", "+3.1%")
        .trailer("Life", "-2");
    let v = r.commit(V2, &msg).unwrap().unwrap();
    let log = r.log(10).unwrap();
    assert_eq!(log.len(), 2);
    let e = &log[0];
    assert_eq!(e.version, v);
    assert_eq!(e.label, "Allocate Heart of Thunder ignore this");
    assert_eq!(e.source, Source::Agent("claude-1".into()));
    assert_eq!(e.trailer("Full-DPS"), Some("+3.1%"));
    assert_eq!(e.trailer("life"), Some("-2"));
    assert!(e.time > 1_600_000_000);
    assert_eq!(log[1].label, "Start");
    assert_eq!(log[1].source, Source::User);
    assert_eq!(r.log(1).unwrap().len(), 1);
}

#[test]
fn a_label_starting_with_a_hash_is_kept() {
    let r = repo("hash");
    r.commit(V1, &Message::user("#1 build")).unwrap();
    assert_eq!(r.log(1).unwrap()[0].label, "#1 build");
}

#[test]
fn restore_is_a_new_commit() {
    let r = repo("restore");
    let v1 = r.commit(V1, &Message::user("One")).unwrap().unwrap();
    r.commit(V2, &Message::user("Two")).unwrap().unwrap();
    let v3 = r.restore(&v1).unwrap().unwrap();
    assert_eq!(r.read(&v3).unwrap(), V1);
    assert_eq!(std::fs::read_to_string(r.file()).unwrap(), V1);
    let log = r.log(10).unwrap();
    assert_eq!(log.len(), 3);
    assert_eq!(log[0].source, Source::Restore);
    assert_eq!(log[0].label, format!("Restore {}: One", v1.short()));
    assert_eq!(log[0].trailer("Restores"), Some(v1.as_str()));
    // Restoring the latest version again changes nothing
    assert_eq!(r.restore(&v3).unwrap(), None);
}

#[test]
fn reopening_keeps_the_history() {
    let dir = scratch("reopen").join("b");
    let v1 = BuildRepo::open(git(), &dir)
        .unwrap()
        .commit(V1, &Message::user("One"))
        .unwrap()
        .unwrap();
    let r = BuildRepo::open(git(), &dir).unwrap();
    assert_eq!(r.head().unwrap(), Some(v1));
}

#[test]
fn one_repository_per_build() {
    let root = scratch("builds");
    let h = History::with_git(&root, Some(git()));
    assert!(h.is_enabled());
    assert!(h.builds().unwrap().is_empty());
    let a = h.open("Righteous Fire").unwrap().unwrap();
    let b = h.open("Cyclone: <slam>?").unwrap().unwrap();
    a.commit(V1, &Message::user("a")).unwrap();
    b.commit(V2, &Message::user("b")).unwrap();
    assert_eq!(
        h.builds().unwrap(),
        vec!["Cyclone_ _slam__".to_string(), "Righteous Fire".to_string()]
    );
    assert_eq!(a.log(10).unwrap().len(), 1);
    assert_eq!(b.log(10).unwrap().len(), 1);
    assert_eq!(a.dir(), root.join("Righteous Fire"));
}

#[test]
fn without_git_nothing_is_recorded() {
    let root = scratch("nogit");
    let h = History::with_git(&root, None);
    assert!(!h.is_enabled());
    assert!(h.open("x").unwrap().is_none());
    let mut rec = Recorder::new(None);
    assert!(!rec.is_enabled());
    rec.user_edit(V1, Edit::new("Tree", "edit"));
    assert!(!rec.is_pending());
    assert_eq!(rec.agent_step(V2, &Message::agent("a", "b")).unwrap(), None);
    assert_eq!(rec.close().unwrap(), None);
    assert!(std::fs::read_dir(&root).unwrap().next().is_none());
    assert!(Git::at(root.join("no-such-git")).is_err());
}

#[test]
fn user_edits_coalesce_and_agent_steps_stay_apart() {
    let r = repo("coalesce");
    let mut rec = Recorder::new(Some(r.clone())).with_quiet(Duration::from_secs(3600));
    rec.user_edit(V1, Edit::new("Tree", "Allocate A"));
    rec.user_edit(V2, Edit::new("Tree", "Allocate B"));
    rec.user_edit(V2, Edit::new("Tree", "Allocate B"));
    // Not quiet long enough yet
    assert_eq!(rec.tick().unwrap(), None);
    assert!(rec.is_pending());
    assert!(r.log(10).unwrap().is_empty());
    // An agent step commits the user's edits first, then its own
    rec.agent_step(V3, &Message::agent("claude", "Swap gem"))
        .unwrap()
        .unwrap();
    assert!(!rec.is_pending());
    let log = r.log(10).unwrap();
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].label, "Swap gem");
    assert_eq!(log[1].label, "Tree: 2 changes");
    assert_eq!(log[1].source, Source::User);
    assert_eq!(r.read(&log[1].version).unwrap(), V2);
}

#[test]
fn user_edits_commit_once_quiet() {
    let r = repo("quiet");
    let mut rec = Recorder::new(Some(r.clone())).with_quiet(Duration::ZERO);
    rec.user_edit(V1, Edit::new("Tree", "Level up"));
    let v = rec.tick().unwrap().unwrap();
    assert_eq!(r.log(10).unwrap()[0].version, v);
    assert_eq!(r.log(10).unwrap()[0].label, "Level up");
    assert_eq!(rec.tick().unwrap(), None);
}

#[test]
fn steady_editing_is_committed_too() {
    let r = repo("steady");
    let mut rec = Recorder::new(Some(r.clone()))
        .with_quiet(Duration::from_secs(3600))
        .with_longest(Duration::from_millis(50));
    rec.user_edit(V1, Edit::new("Tree", "Allocate A"));
    std::thread::sleep(Duration::from_millis(60));
    rec.user_edit(V2, Edit::new("Tree", "Allocate B"));
    rec.tick().unwrap().unwrap();
    assert_eq!(labels(&r), ["Tree: 2 changes"]);
    // The time counts from the first edit after it
    rec.user_edit(V3, Edit::new("Tree", "Allocate C"));
    assert!(rec.due().unwrap() > std::time::Instant::now());
}

#[test]
fn another_area_closes_the_edits_before_it() {
    let r = repo("areas");
    let mut rec = Recorder::new(Some(r.clone())).with_quiet(Duration::from_secs(3600));
    rec.user_edit(V1, Edit::new("Tree", "Allocate A"));
    // Nothing in particular: stays in the area
    rec.user_edit(V2, Edit::new("", "Look"));
    assert_eq!(rec.tick().unwrap(), None);
    rec.user_edit(V3, Edit::new("Skills", "Level a gem"));
    // Only the tree's edits: the gems' may go on
    rec.tick().unwrap().unwrap();
    assert_eq!(labels(&r), ["Tree: 2 changes"]);
    assert_eq!(r.read(&r.log(1).unwrap()[0].version).unwrap(), V2);
    assert!(rec.has_edits());
    assert_eq!(rec.tick().unwrap(), None);
    rec.close().unwrap().unwrap();
    assert_eq!(labels(&r), ["Level a gem", "Tree: 2 changes"]);
}

#[test]
fn edits_of_several_areas_stay_together_while_commits_fail() {
    let r = repo("areas-fail");
    r.commit("<a/>", &Message::user("One")).unwrap();
    let lock = r.dir().join(".git/refs/heads/main.lock");
    std::fs::write(&lock, "").unwrap();
    let mut rec = Recorder::new(Some(r.clone())).with_quiet(Duration::ZERO);
    rec.user_edit(V1, Edit::new("Tree", "Allocate A"));
    assert!(rec.tick().is_err());
    rec.user_edit(V2, Edit::new("Skills", "Level a gem"));
    rec.user_edit(V3, Edit::new("Tree", "Allocate B"));
    let e = rec.agent_step(V1, &Message::agent("a", "b")).unwrap_err();
    assert!(e.to_string().contains("the user's earlier edits"), "{e}");
    std::fs::remove_file(&lock).unwrap();
    rec.flush().unwrap().unwrap();
    assert_eq!(labels(&r), ["Tree: 2 changes, Skills: 1", "One"]);
}

#[test]
fn closing_or_dropping_commits_what_waits() {
    let r = repo("close");
    let mut rec = Recorder::new(Some(r.clone())).with_quiet(Duration::from_secs(3600));
    rec.user_edit(V1, Edit::new("Tree", "a"));
    rec.close().unwrap().unwrap();
    {
        let mut rec = Recorder::new(Some(r.clone())).with_quiet(Duration::from_secs(3600));
        rec.user_edit(V2, Edit::new("Tree", "b"));
    }
    assert_eq!(r.log(10).unwrap().len(), 2);
}

#[test]
fn pushes_a_backup_without_forcing() {
    let root = scratch("push");
    let backup = root.join("backup.git");
    let out = std::process::Command::new("git")
        .args(["init", "--quiet", "--bare"])
        .arg(&backup)
        .status()
        .unwrap();
    assert!(out.success());
    let a = BuildRepo::open(git(), root.join("a")).unwrap();
    a.commit(V1, &Message::user("a")).unwrap();
    a.push(backup.to_str().unwrap()).unwrap();
    a.commit(V2, &Message::user("b")).unwrap();
    a.push(backup.to_str().unwrap()).unwrap();
    // Another build's unrelated history is refused, not forced over
    let b = BuildRepo::open(git(), root.join("b")).unwrap();
    b.commit(V3, &Message::user("c")).unwrap();
    assert!(b.push(backup.to_str().unwrap()).is_err());
    assert!(a.push("--force").is_err());
}

#[test]
fn directory_names_every_platform_takes() {
    assert_eq!(dir_name("Righteous Fire"), "Righteous Fire");
    assert_eq!(dir_name("a/b\\c:d"), "a_b_c_d");
    assert_eq!(dir_name("trailing. . "), "trailing");
    assert_eq!(dir_name(""), "build");
    assert_eq!(dir_name(".."), "build");
    assert_eq!(dir_name("CON"), "_CON");
    assert_eq!(dir_name("com1.xml"), "_com1.xml");
    assert_eq!(dir_name("Console"), "Console");
    assert_eq!(dir_name("Ünïcode ✓"), "Ünïcode ✓");
    // No longer than 64 characters, nor than a file system takes
    assert_eq!(dir_name(&"x".repeat(300)), "x".repeat(64));
    assert_eq!(
        dir_name(&format!("{} {}", "x".repeat(63), "y")),
        "x".repeat(63)
    );
    assert!(dir_name(&"🔥".repeat(300)).len() <= 240);
    let long = "x".repeat(300);
    let taken = ["x".repeat(64), format!("{} (2)", "x".repeat(60))];
    let free = free_name(&long, |n| taken.iter().any(|t| t == n));
    assert_eq!(free, format!("{} (3)", "x".repeat(60)));
    // The longest one is made, history and all
    let h = History::with_git(scratch("long"), Some(git()));
    let r = h.open(&"ü".repeat(300)).unwrap().unwrap();
    assert!(r.commit(V1, &Message::user("a")).unwrap().is_some());
}

#[test]
fn a_gitconfig_of_its_own_replaces_the_global_one() {
    let root = scratch("gitconfig");
    let config = root.join("pob.gitconfig");
    std::fs::write(
        &config,
        "[user]\n\tname = Exile\n\temail = exile@wraeclast\n",
    )
    .unwrap();
    let options = history::GitOptions {
        enabled: true,
        program: Some("git".into()),
        config: Some(config.clone()),
    };
    let git = Git::from_options(&options).unwrap().unwrap();
    assert_eq!(git.config(), Some(config.as_path()));
    let r = BuildRepo::open(git, root.join("b")).unwrap();
    r.commit(V1, &Message::user("a")).unwrap();
    let out = std::process::Command::new("git")
        .args([
            "-C",
            r.dir().to_str().unwrap(),
            "log",
            "-1",
            "--format=%an <%ae>",
        ])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "Exile <exile@wraeclast>"
    );
    // Off is off; a gitconfig that isn't there is an error
    let off = history::GitOptions {
        enabled: false,
        ..options.clone()
    };
    assert!(Git::from_options(&off).unwrap().is_none());
    let missing = history::GitOptions {
        config: Some(root.join("none")),
        ..options
    };
    assert!(Git::from_options(&missing).is_err());
}

/// Runs git as the user would, on their own
fn user_git(r: &BuildRepo, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(r.dir())
        .args(["-c", "user.name=u", "-c", "user.email=u@localhost"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn labels(r: &BuildRepo) -> Vec<String> {
    r.log(100).unwrap().into_iter().map(|e| e.label).collect()
}

#[test]
fn a_lock_a_killed_git_left_stops_nothing() {
    let r = repo("index-lock");
    r.commit(V1, &Message::user("One")).unwrap();
    let lock = r.dir().join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    r.commit(V2, &Message::user("Two")).unwrap().unwrap();
    assert_eq!(labels(&r), ["Two", "One"]);
    std::fs::remove_file(&lock).unwrap();
    r.commit(V3, &Message::user("Three")).unwrap().unwrap();
    // The index is up to date again for the user's tools
    assert_eq!(user_git(&r, &["status", "--porcelain"]), "");
}

#[test]
fn a_commit_that_fails_leaves_the_file() {
    let r = repo("fails");
    r.commit(V1, &Message::user("One")).unwrap();
    // The branch can't move
    let lock = r.dir().join(".git/refs/heads/main.lock");
    std::fs::write(&lock, "").unwrap();
    assert!(r.commit(V2, &Message::user("Two")).is_err());
    assert_eq!(std::fs::read_to_string(r.file()).unwrap(), V1);
    assert!(!r.dir().join("build.xml.tmp").exists());
    // The user's edits keep waiting, and are committed once it works
    let mut rec = Recorder::new(Some(r.clone())).with_quiet(Duration::ZERO);
    rec.user_edit(V2, Edit::new("Tree", "Two"));
    assert!(rec.tick().is_err());
    assert!(rec.is_pending());
    std::fs::remove_file(&lock).unwrap();
    rec.flush().unwrap().unwrap();
    assert_eq!(labels(&r), ["Two", "One"]);
}

#[test]
fn a_history_that_cant_be_read_is_an_error() {
    type Damage = (&'static str, fn(&BuildRepo));
    let damage: [Damage; 5] = [
        ("an empty .git", |r| {
            std::fs::remove_dir_all(r.dir().join(".git")).unwrap();
            std::fs::create_dir(r.dir().join(".git")).unwrap();
        }),
        ("the newest commit empty", |r| {
            let v = r.head().unwrap().unwrap();
            let (a, b) = v.as_str().split_at(2);
            let object = r.dir().join(".git/objects").join(a).join(b);
            // Git makes its objects read-only
            std::fs::remove_file(&object).unwrap();
            std::fs::write(&object, "").unwrap();
        }),
        ("the newest commit gone", |r| {
            let v = r.head().unwrap().unwrap();
            let (a, b) = v.as_str().split_at(2);
            std::fs::remove_file(r.dir().join(".git/objects").join(a).join(b)).unwrap();
        }),
        ("the branch's file empty", |r| {
            std::fs::write(r.dir().join(".git/refs/heads/main"), "").unwrap();
        }),
        ("the branch renamed", |r| {
            user_git(r, &["branch", "-m", "main", "mine"]);
        }),
    ];
    for (what, break_it) in damage {
        let r = repo("damaged");
        r.commit(V1, &Message::user("One")).unwrap();
        r.commit(V2, &Message::user("Two")).unwrap();
        break_it(&r);
        assert!(r.head().is_err(), "{what}");
        assert!(r.log(10).is_err(), "{what}");
        // Nothing new is started over it
        assert!(r.commit(V3, &Message::user("Three")).is_err(), "{what}");
        assert_eq!(std::fs::read_to_string(r.file()).unwrap(), V2, "{what}");
    }
}

/// A damaged repository inside another one: git must not find that one
#[test]
fn a_repository_around_the_builds_is_left_alone() {
    let root = scratch("around");
    let outer = BuildRepo::open(git(), &root).unwrap();
    let before = outer.commit(V1, &Message::user("outer")).unwrap();
    let inner = BuildRepo::open(git(), root.join("RF")).unwrap();
    inner.commit(V2, &Message::user("inner")).unwrap();
    std::fs::remove_dir_all(root.join("RF/.git")).unwrap();
    std::fs::create_dir(root.join("RF/.git")).unwrap();
    assert!(inner.head().is_err());
    assert!(inner.commit(V3, &Message::user("lost")).is_err());
    assert_eq!(outer.head().unwrap(), before);
}

#[test]
fn another_branch_checked_out_changes_nothing() {
    let r = repo("branch");
    let one = r.commit(V1, &Message::user("One")).unwrap().unwrap();
    user_git(&r, &["switch", "-q", "-c", "mine"]);
    r.commit(V2, &Message::user("Two")).unwrap();
    assert_eq!(labels(&r), ["Two", "One"]);
    // `HEAD` in a version is our latest, not theirs
    assert_eq!(Some(r.resolve("HEAD").unwrap()), r.head().unwrap());
    assert_eq!(r.resolve("HEAD~1").unwrap(), one);
    assert_eq!(user_git(&r, &["rev-parse", "mine"]).trim(), one.as_str());
}

#[test]
fn what_the_user_staged_or_committed_stays_theirs() {
    let r = repo("staged");
    r.commit(V1, &Message::user("One")).unwrap();
    std::fs::write(r.dir().join("staged.txt"), "a").unwrap();
    user_git(&r, &["add", "staged.txt"]);
    let v = r.commit(V2, &Message::user("Two")).unwrap().unwrap();
    let files = |v: &str| user_git(&r, &["ls-tree", "--name-only", v]);
    assert_eq!(files(v.as_str()), ".gitattributes\nbuild.xml\n");
    assert_eq!(user_git(&r, &["status", "--porcelain"]), "A  staged.txt\n");
    // Committed by them, it stays in the versions after
    user_git(&r, &["commit", "-q", "-m", "mine"]);
    let v = r.commit(V3, &Message::user("Three")).unwrap().unwrap();
    assert_eq!(files(v.as_str()), ".gitattributes\nbuild.xml\nstaged.txt\n");
    assert_eq!(labels(&r), ["Three", "mine", "Two", "One"]);
    assert_eq!(user_git(&r, &["status", "--porcelain"]), "");
}

/// Two writers at once: each version is one of theirs, whole, under its
/// own label, and none is missing
#[test]
fn two_writers_never_mix() {
    let r = repo("writers");
    r.commit(V1, &Message::user("start")).unwrap();
    let each = 12;
    let made: usize = std::thread::scope(|s| {
        let write = |who: &'static str| {
            let r = r.clone();
            move || {
                (0..each)
                    .filter(|n| {
                        let build = format!("{who} {n}");
                        r.record(build.as_bytes(), &Message::user(build.clone()))
                            .is_ok()
                    })
                    .count()
            }
        };
        let (a, b) = (s.spawn(write("a")), s.spawn(write("b")));
        a.join().unwrap() + b.join().unwrap()
    });
    let log = r.log(100).unwrap();
    assert_eq!(log.len(), made + 1);
    for e in &log[..made] {
        assert_eq!(r.read(&e.version).unwrap(), e.label);
    }
}

#[test]
fn an_identity_that_is_gone_is_made_again() {
    let r = repo("identity");
    let config = r.dir().join("../none.gitconfig");
    std::fs::write(&config, "[user]\n\tuseConfigOnly = true\n").unwrap();
    let git = git().with_config(&config).unwrap();
    r.commit(V1, &Message::user("One")).unwrap();
    // As in a clone of a backup
    for key in ["user.name", "user.email"] {
        let _ = std::process::Command::new("git")
            .arg("-C")
            .arg(r.dir())
            .args(["config", "--local", "--unset", key])
            .status();
    }
    let r = BuildRepo::open(git, r.dir()).unwrap();
    r.commit(V2, &Message::user("Two")).unwrap().unwrap();
}

#[test]
fn the_users_edits_list_their_steps_and_totals() {
    let r = repo("steps");
    let mut rec = Recorder::new(Some(r.clone())).with_totals(|before, after| {
        vec![("Life".into(), format!("{:?} {:?}", before[0], after[0]))]
    });
    let edit = |label: &str, before: f64, after: f64| Edit {
        before: vec![Some(before)],
        after: vec![Some(after)],
        ..Edit::new("Tree", label)
    };
    rec.user_edit(V1, edit("Allocate A: a node", 1.0, 2.0));
    rec.user_edit(V2, edit("Allocate B", 2.0, 5.0));
    rec.flush().unwrap().unwrap();
    rec.user_edit(V3, edit("Allocate C", 5.0, 6.0));
    rec.flush().unwrap().unwrap();
    let log = r.log(10).unwrap();
    assert_eq!(log[1].label, "Tree: 2 changes");
    assert_eq!(log[1].steps, ["Allocate A: a node", "Allocate B"]);
    assert_eq!(log[1].trailer("Life"), Some("Some(1.0) Some(5.0)"));
    assert_eq!(log[0].label, "Allocate C");
    assert!(log[0].steps.is_empty());
    assert_eq!(log[0].trailer("Life"), Some("Some(5.0) Some(6.0)"));
    // Page by page
    let before = r.log_before(Some(&log[0].version), 5).unwrap();
    assert_eq!(before, log[1..]);
    assert!(r.log_before(Some(&log[1].version), 5).unwrap().is_empty());
}

#[test]
fn versions_have_names() {
    let r = repo("version-names");
    let a = r.commit(V1, &Message::user("One")).unwrap().unwrap();
    let b = r.commit(V2, &Message::user("Two")).unwrap().unwrap();
    let names = |r: &BuildRepo| -> Vec<Option<String>> {
        r.log(10).unwrap().into_iter().map(|e| e.name).collect()
    };
    assert!(r.named().unwrap().is_empty());
    r.set_name(&a, "  #1: Before\nthe respec \u{e9}! ").unwrap();
    assert_eq!(
        names(&r),
        [None, Some("#1: Before the respec \u{e9}!".into())]
    );
    assert_eq!(r.named().unwrap().len(), 1);
    // Git's tools have it too
    assert_eq!(r.resolve("pob/1-before-the-respec").unwrap(), a);
    // Two may have the same name, and Windows' device names are no trouble
    r.set_name(&a, "con").unwrap();
    r.set_name(&b, "Con").unwrap();
    assert_eq!(names(&r), [Some("Con".into()), Some("con".into())]);
    // Another name takes the place of the first; the same again is fine
    r.set_name(&b, "Con").unwrap();
    r.set_name(&b, "Boss").unwrap();
    r.set_name(&a, "").unwrap();
    assert_eq!(names(&r), [Some("Boss".into()), None]);
    assert!(r.set_name(&a, &"x".repeat(65)).is_err());
    // The user's own tags show, and stay
    let tag = std::process::Command::new("git")
        .arg("-C")
        .arg(r.dir())
        .args(["tag", "v1.0", a.as_str()])
        .status()
        .unwrap();
    assert!(tag.success());
    assert_eq!(names(&r)[1], Some("v1.0".into()));
    r.set_name(&a, "Mine").unwrap();
    assert_eq!(names(&r)[1], Some("Mine".into()));
    r.set_name(&a, "").unwrap();
    assert_eq!(names(&r)[1], Some("v1.0".into()));
    // The history itself is as it was
    assert_eq!(r.log(10).unwrap().len(), 2);
}
