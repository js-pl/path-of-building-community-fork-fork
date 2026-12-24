//! `pob history` beside others that write a build: a host that has the
//! builds directory, another program

use host::local;
use host::lock::BuildsLock;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The `pob` built with this test; nextest says where an archive put it
fn pob() -> Command {
    let exe = std::env::var_os("NEXTEST_BIN_EXE_pob")
        .map_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_pob")), PathBuf::from);
    Command::new(exe)
}

fn history(repo: &Path, args: &[&str]) -> Output {
    pob()
        .arg("history")
        .arg(repo)
        .args(args)
        .env("POB_SETTINGS", repo.join("no-settings.json"))
        .output()
        .unwrap()
}

#[test]
fn a_second_host_and_history_commands_are_refused() {
    if history::Git::find().is_none() {
        eprintln!("no git: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pob-cli-lock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let builds = dir.join("builds");
    let rf = builds.join("RF");
    std::fs::create_dir_all(&rf).unwrap();
    let (v1, v2) = (dir.join("1.xml"), dir.join("2.xml"));
    std::fs::write(&v1, "<PathOfBuilding>1</PathOfBuilding>").unwrap();
    std::fs::write(&v2, "<PathOfBuilding>2</PathOfBuilding>").unwrap();
    let (v1, v2) = (v1.to_str().unwrap(), v2.to_str().unwrap());
    let err = |o: &Output| String::from_utf8_lossy(&o.stderr).to_string();

    let o = history(&rf, &["commit", v1]);
    assert!(o.status.success(), "{}", err(&o));

    // This test is the host that has the directory
    let held = BuildsLock::take(&builds).unwrap();
    // Another socket doesn't make it another host's
    let o = pob()
        .args(["host", "--headless", "--listen", "none", "--builds"])
        .arg(&builds)
        .arg("--socket")
        .arg(local::endpoint_in(&dir.join("other"), "control.sock"))
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(err(&o).contains("a host is running already"), "{}", err(&o));
    for args in [&["commit", v2][..], &["restore", "HEAD"]] {
        let o = history(&rf, args);
        assert!(!o.status.success(), "{args:?}");
        assert!(err(&o).contains("a host is running already"), "{}", err(&o));
    }
    // Reading is fine meanwhile
    let o = history(&rf, &["show", "HEAD"]);
    assert_eq!(o.stdout, b"<PathOfBuilding>1</PathOfBuilding>");
    assert_eq!(
        std::fs::read(rf.join("build.xml")).unwrap(),
        b"<PathOfBuilding>1</PathOfBuilding>"
    );

    drop(held);
    let o = history(&rf, &["commit", v2]);
    assert!(o.status.success(), "{}", err(&o));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn history_commands_keep_what_another_program_wrote() {
    if history::Git::find().is_none() {
        eprintln!("no git: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pob-cli-found-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let rf = dir.join("RF");
    std::fs::create_dir_all(&dir).unwrap();
    let xml = dir.join("new.xml");
    let (xml, file) = (xml.to_str().unwrap(), rf.join("build.xml"));
    let commit = |text: &str| {
        std::fs::write(xml, text).unwrap();
        assert!(history(&rf, &["commit", xml]).status.success());
    };
    commit("<PathOfBuilding>1</PathOfBuilding>");
    std::fs::write(&file, "<PathOfBuilding>theirs</PathOfBuilding>").unwrap();
    commit("<PathOfBuilding>2</PathOfBuilding>");
    std::fs::write(&file, "<PathOfBuilding>theirs too</PathOfBuilding>").unwrap();
    // The version `HEAD~2` names before anything is added: the first
    assert!(history(&rf, &["restore", "HEAD~2"]).status.success());
    let held: Vec<String> = (0..5)
        .map(|n| history(&rf, &["show", &format!("HEAD~{n}")]).stdout)
        .map(|o| String::from_utf8(o).unwrap())
        .map(|x| {
            x.replace("<PathOfBuilding>", "")
                .replace("</PathOfBuilding>", "")
        })
        .collect();
    assert_eq!(held, ["1", "theirs too", "2", "theirs", "1"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Told to end (Ctrl-C does the same), the host commits what waits and
/// backs it up
#[cfg(unix)]
#[test]
fn a_host_told_to_end_backs_up_first() {
    if history::Git::find().is_none() {
        eprintln!("no git: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pob-cli-stop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (rf, backup) = (dir.join("builds/RF"), dir.join("backup.git"));
    std::fs::create_dir_all(&rf).unwrap();
    std::fs::create_dir_all(&backup).unwrap();
    let corpus = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/generated/gen-0003.xml"
    );
    std::fs::copy(corpus, rf.join("build.xml")).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let o = Command::new("git").arg("-C").arg(dir).args(args).output();
        String::from_utf8(o.unwrap().stdout).unwrap()
    };
    git(&backup, &["init", "--quiet", "--bare"]);
    let socket = local::endpoint_in(&dir, "control.sock");
    let mut host = pob()
        .args(["host", "--headless", "--listen", "none", "--builds"])
        .arg(dir.join("builds"))
        .arg("--socket")
        .arg(&socket)
        .arg("--backup")
        .arg(&backup)
        .env("POB_SETTINGS", dir.join("settings.json"))
        .env("POB_TOKENS", dir.join("tokens.json"))
        .spawn()
        .unwrap();
    let ctl = || {
        let mut c = pob();
        c.arg("ctl").arg("--socket").arg(&socket);
        c.args(["--build", "RF", "set_level", "level=61"]);
        c.output().unwrap()
    };
    let end = std::time::Instant::now() + std::time::Duration::from_secs(90);
    let mut o = ctl();
    while !o.status.success() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(200));
        o = ctl();
    }
    assert!(o.status.success(), "{o:?}");
    assert_eq!(git(&backup, &["for-each-ref"]), "");
    let id = host.id().to_string();
    assert!(Command::new("kill").arg(&id).status().unwrap().success());
    assert!(host.wait().unwrap().success());
    let head = git(&rf, &["rev-parse", "main"]);
    assert_eq!(head.trim().len(), 40);
    assert_eq!(git(&backup, &["rev-parse", "builds/RF"]), head);
    // By hand it is there already, and another build has its own branch
    let o = history(&rf, &["push", backup.to_str().unwrap()]);
    let said = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(said.trim().ends_with("in branch builds/RF"), "{o:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
