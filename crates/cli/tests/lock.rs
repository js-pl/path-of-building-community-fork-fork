//! One host per builds directory: what `pob` does on one a host has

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
