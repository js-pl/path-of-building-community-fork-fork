//! MCP clients on the host: `pob mcp`'s stdio relay over the control
//! socket, through initialize, the tools, a read and an edit that commits;
//! a grant reaches no other build; `notifications/cancelled` stops the
//! search of the call it names, and nothing else.

use agent::Agent;
use history::Git;
use host::FsStore;
use host::control;
use host::local;
use host::ui::{Host, Msg};
use serde_json::{Value as J, json};
use session::typed::TypedData;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

fn data() -> &'static TypedData {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../upstream/PathOfBuilding/src");
    Box::leak(Box::new(TypedData::from_source(&src).unwrap()))
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pob-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A builds directory with the builds `RF` and `Other`
fn builds(dir: &Path) -> PathBuf {
    let builds = dir.join("builds");
    let xml = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/generated/gen-0003.xml"),
    )
    .unwrap();
    for b in ["RF", "Other"] {
        std::fs::create_dir_all(builds.join(b)).unwrap();
        std::fs::write(builds.join(b).join("build.xml"), &xml).unwrap();
    }
    builds
}

fn last_commit(repo: &Path) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["log", "-1", "--format=%h %s%n%b"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn rpc(id: u64, method: &str, params: J) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

#[test]
fn mcp_on_stdio() {
    let git = Git::find();
    let dir = temp("stdio");
    let builds = builds(&dir);
    let socket = local::endpoint_in(&dir.join("run"), "control.sock");
    let mut listener = local::listen(&socket).unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let stream = listener.accept().unwrap();
        let _ = control::connection(stream, tx, 0);
    });

    // The harness's side: its messages, one per line, as `pob mcp` reads them
    let input = [
        rpc(
            1,
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": { "name": "claude-code", "version": "2" } }),
        ),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        rpc(2, "tools/list", json!({})),
        rpc(
            3,
            "tools/call",
            json!({ "name": "summary", "arguments": {} }),
        ),
        rpc(
            4,
            "tools/call",
            json!({ "name": "allocate", "arguments": { "nodes": [36634] } }),
        ),
        rpc(
            5,
            "tools/call",
            json!({ "name": "summary", "arguments": { "build": "Other" } }),
        ),
        rpc(6, "tools/call", json!({ "name": "notes", "arguments": {} })),
    ]
    .join("\n");
    let s = socket.clone();
    let relay = std::thread::spawn(move || {
        let mut out = Vec::new();
        host::mcp::stdio(std::io::Cursor::new(input), &mut out, |harness: &str| {
            let hello = json!({ "hello": { "harness": harness, "builds": ["RF"] } });
            let mut c = local::Client::connect(&s, &hello)?;
            assert_eq!(c.hello["connection"], "claude-code");
            Ok(Box::new(
                move |req: &J, p: Option<&mut dyn FnMut(&J)>, cancel: &agent::Cancel| {
                    c.call_with(req, p, cancel)
                },
            ) as host::mcp::Relay)
        })
        .unwrap();
        out
    });
    let mut agent = Agent::new(data(), FsStore::new(&builds, git.clone()));
    control::answer(&mut agent, rx);
    let out = relay.join().unwrap();
    let answers: Vec<J> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(answers.len(), 6, "{answers:?}");
    let by_id = |id: u64| answers.iter().find(|a| a["id"] == id).unwrap();

    let init = &by_id(1)["result"];
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert!(init["capabilities"]["tools"].is_object());
    assert!(init["instructions"].as_str().unwrap().contains("untrusted"));
    let tools = by_id(2)["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "allocate"));

    let summary = &by_id(3)["result"];
    assert_ne!(summary["isError"], true, "{summary}");
    assert_eq!(summary["structuredContent"]["build"], "RF", "{summary}");

    let edit = &by_id(4)["result"];
    assert_ne!(edit["isError"], true, "{edit}");
    let commit = edit["structuredContent"]["commit"].as_str();
    if git.is_some() {
        let commit = commit.unwrap();
        // Committed before the answer, by the harness's connection
        let log = last_commit(&builds.join("RF"));
        assert!(log.starts_with(&commit[..7]), "{log} {commit}");
        assert!(log.contains("Source: agent claude-code"), "{log}");
    }
    let saved = std::fs::read_to_string(builds.join("RF/build.xml")).unwrap();
    let other = std::fs::read_to_string(builds.join("Other/build.xml")).unwrap();
    assert_ne!(saved, other);

    // Outside the grant
    let refused = &by_id(5)["result"];
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("grant")
    );

    // The author's text stays marked
    let notes = &by_id(6)["result"];
    assert!(
        notes["structuredContent"].get("untrusted").is_some(),
        "{notes}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stdio_without_a_host() {
    let input = [
        rpc(1, "initialize", json!({ "protocolVersion": "2025-11-25" })),
        rpc(2, "tools/call", json!({ "name": "summary" })),
    ]
    .join("\n");
    let mut out = Vec::new();
    host::mcp::stdio(std::io::Cursor::new(input), &mut out, |_: &str| {
        Err("no host on /x (start one with `pob host --headless`)".to_string())
    })
    .unwrap();
    let out = String::from_utf8(out).unwrap();
    let last: J = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    assert_eq!(last["result"]["isError"], true);
    assert!(
        last["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("pob host")
    );
}

/// An MCP client that writes while its calls run, as a harness does
struct Harness {
    to: std::io::PipeWriter,
    from: mpsc::Receiver<J>,
}

impl Harness {
    fn start(socket: &Path) -> Harness {
        let (input, to) = std::io::pipe().unwrap();
        let (from, output) = std::io::pipe().unwrap();
        let socket = socket.to_path_buf();
        std::thread::spawn(move || {
            host::mcp::stdio(std::io::BufReader::new(input), output, |_: &str| {
                let hello = json!({ "hello": { "harness": "t", "builds": ["RF"] } });
                let mut c = local::Client::connect(&socket, &hello)?;
                Ok(Box::new(
                    move |req: &J, p: Option<&mut dyn FnMut(&J)>, cancel: &agent::Cancel| {
                        c.call_with(req, p, cancel)
                    },
                ) as host::mcp::Relay)
            })
        });
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for l in std::io::BufReader::new(from).lines() {
                let Ok(l) = l else { return };
                if tx.send(serde_json::from_str(&l).unwrap()).is_err() {
                    return;
                }
            }
        });
        let mut h = Harness { to, from: rx };
        h.send(rpc(
            1,
            "initialize",
            json!({ "protocolVersion": "2025-06-18" }),
        ));
        assert_eq!(h.next()["id"], 1);
        h
    }

    fn send(&mut self, line: String) {
        writeln!(self.to, "{line}").unwrap();
    }

    fn tool(&mut self, id: u64, name: &str, args: J) {
        self.send(rpc(
            id,
            "tools/call",
            json!({ "name": name, "arguments": args, "_meta": { "progressToken": id } }),
        ));
    }

    fn cancel(&mut self, id: J) {
        self.send(
            json!({ "jsonrpc": "2.0", "method": "notifications/cancelled",
                "params": { "requestId": id, "reason": "the user stopped it" } })
            .to_string(),
        );
    }

    fn next(&self) -> J {
        self.from
            .recv_timeout(Duration::from_secs(60))
            .expect("a message")
    }

    /// The next answer, past progress notifications
    fn answer(&self) -> J {
        loop {
            let m = self.next();
            if m.get("id").is_some() {
                return m;
            }
        }
    }

    /// A job's status once it has stopped
    fn stopped(&mut self, id: u64, job: &str) -> J {
        self.tool(id, "job", json!({ "job": job, "wait": 60 }));
        let a = self.answer();
        assert_eq!(a["id"], id, "{a}");
        a["result"]["structuredContent"]["job"]["status"].clone()
    }
}

/// A search far longer than the test
fn long_search() -> J {
    json!({ "generators": ["tree", "supports"], "candidates": 200, "combine": 6, "beam": 60,
        "wait": 120, "seconds": 600 })
}

#[test]
fn cancelled_on_stdio() {
    let dir = temp("cancelled");
    let builds = builds(&dir);
    let socket = local::endpoint_in(&dir.join("run"), "control.sock");
    let listener = local::listen(&socket).unwrap();
    let (msgs, inbox) = mpsc::channel();
    let (calls, called) = mpsc::channel();
    let to = msgs.clone();
    std::thread::spawn(move || host::ui::forward(called, to));
    let registry = std::sync::Arc::new(host::connections::Registry::default());
    std::thread::spawn(move || local::serve(listener, calls, registry));
    let build = builds.join("RF/build.xml");
    let before = std::fs::read_to_string(&build).unwrap();

    let client = std::thread::spawn(move || {
        // Stops the host also when an assertion fails
        struct Stop(mpsc::Sender<Msg>);
        impl Drop for Stop {
            fn drop(&mut self) {
                let _ = self.0.send(Msg::Stop);
            }
        }
        let _stop = Stop(msgs);
        let mut a = Harness::start(&socket);
        let mut b = Harness::start(&socket);
        a.tool(2, "front", long_search());
        let running = a.next();
        assert_eq!(running["method"], "notifications/progress", "{running}");
        // Another connection has no request 2: its cancels stop nothing,
        // nor do ids of another type, unknown ones and the finished 1
        b.cancel(json!(2));
        for id in [json!("2"), json!(77), json!(1), J::Null] {
            a.cancel(id);
        }
        b.tool(3, "job", json!({ "job": "j1" }));
        let j = b.answer();
        assert_eq!(
            j["result"]["structuredContent"]["job"]["status"], "running",
            "{j}"
        );
        // Another call waiting for the search stops only its waiting
        b.tool(4, "job", json!({ "job": "j1", "wait": 120 }));
        assert_eq!(b.next()["method"], "notifications/progress");
        b.cancel(json!(4));
        b.tool(5, "job", json!({ "job": "j1" }));
        let j = b.answer();
        assert_eq!(j["id"], 5, "{j}");
        assert_eq!(
            j["result"]["structuredContent"]["job"]["status"], "running",
            "{j}"
        );

        // A call waiting its turn is cancelled too, and never begins
        a.tool(6, "allocate", json!({ "nodes": [36634] }));
        a.cancel(json!(6));
        // The search stops; neither call is answered
        a.cancel(json!(2));
        a.send(rpc(7, "ping", json!({})));
        assert_eq!(a.answer()["id"], 7);
        assert_eq!(b.stopped(8, "j1"), "cancelled");
        // Late, and the connection goes on
        a.cancel(json!(2));
        a.tool(9, "summary", json!({}));
        let s = a.answer();
        assert_eq!(s["id"], 9, "{s}");
        assert_eq!(s["result"]["structuredContent"]["build"], "RF", "{s}");

        // Cancelled right behind the call, over and over: whether it began
        // or not, no search is left running
        for id in 10..20 {
            let mut search = long_search();
            search["wait"] = json!(if id % 2 == 0 { 120 } else { 0 });
            a.tool(id, "front", search);
            std::thread::sleep(Duration::from_millis((id - 10) * 4));
            a.cancel(json!(id));
            a.send(rpc(100, "ping", json!({})));
            let mut m = a.answer();
            if m["id"] == id {
                // Answered first: the answer names the job to cancel
                let job = &m["result"]["structuredContent"]["job"]["id"];
                a.tool(101, "cancel", json!({ "job": job, "wait": 60 }));
                m = a.answer();
                assert_eq!(m["id"], 100, "{m}");
                assert_eq!(a.answer()["id"], 101);
            }
            assert_eq!(m["id"], 100, "{m}");
            b.tool(102, "job", json!({}));
            let jobs = b.answer()["result"]["structuredContent"]["jobs"].clone();
            for j in jobs.as_array().unwrap() {
                assert_ne!(j["status"], "running", "{jobs}");
                assert_eq!(b.stopped(103, j["id"].as_str().unwrap()), "cancelled");
            }
        }
    });
    let mut h = Host::new(data(), FsStore::new(&builds, None));
    h.agent.background_jobs();
    h.run(inbox);
    client.join().unwrap();
    assert_eq!(std::fs::read_to_string(&build).unwrap(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A host from before `cancel` in its hello: it is asked as it always was,
/// and a cancelled call gets its answer
#[test]
fn cancelled_with_an_older_host() {
    let dir = temp("older");
    let socket = local::endpoint_in(&dir.join("run"), "control.sock");
    let mut listener = local::listen(&socket).unwrap();
    let (asked, was_asked) = mpsc::channel();
    let (go, wait) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut s = std::io::BufReader::new(listener.accept().unwrap());
        control::read_line(&mut s).unwrap();
        writeln!(s.get_mut(), "{}", json!({ "ok": { "progress": true } })).unwrap();
        while let Some(l) = control::read_line(&mut s).unwrap() {
            asked.send(serde_json::from_str::<J>(&l).unwrap()).unwrap();
            wait.recv().unwrap();
            writeln!(s.get_mut(), "{}", json!({ "ok": { "rows": [] } })).unwrap();
        }
    });
    let mut a = Harness::start(&socket);
    a.tool(2, "front", json!({}));
    let req = was_asked.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(
        req,
        json!({ "progress": true, "request": { "verb": "front" } })
    );
    a.cancel(json!(2));
    // Read by now, as the one after it
    a.tool(3, "summary", json!({}));
    a.cancel(json!(3));
    std::thread::sleep(Duration::from_millis(200));
    go.send(()).unwrap();
    assert_eq!(a.answer()["id"], 2);
    // The one cancelled before its turn isn't sent
    a.send(rpc(4, "ping", json!({})));
    assert_eq!(a.answer()["id"], 4);
    assert!(was_asked.try_recv().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
