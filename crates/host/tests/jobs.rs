//! A search job on the host's engine thread: a call waiting for its
//! answer holds up no other request, the answer comes once the job is
//! done, and the UI lists and cancels jobs.

use agent::Grant;
use host::FsStore;
use host::control::Call;
use host::ui::{Host, Msg};
use serde_json::{Value as J, json};
use session::typed::TypedData;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

fn data() -> &'static TypedData {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../upstream/PathOfBuilding/src");
    Box::leak(Box::new(TypedData::from_source(&src).unwrap()))
}

/// Sends an agent call; its answer comes on the receiver
fn call(to: &mpsc::Sender<Msg>, grant: &Grant, req: J) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    to.send(Msg::Agent(Call {
        grant: grant.clone(),
        line: req.to_string(),
        progress: false,
        cancel: Default::default(),
        reply: tx,
    }))
    .unwrap();
    rx
}

fn answer(rx: &mpsc::Receiver<String>, secs: u64) -> J {
    let a = rx
        .recv_timeout(Duration::from_secs(secs))
        .expect("an answer");
    serde_json::from_str(&a).unwrap()
}

#[test]
fn jobs_hold_up_nothing() {
    let dir = std::env::temp_dir().join(format!("pob-jobs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let builds = dir.join("builds");
    std::fs::create_dir_all(builds.join("RF")).unwrap();
    let xml = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/generated/gen-0003.xml"),
    )
    .unwrap();
    std::fs::write(builds.join("RF/build.xml"), xml).unwrap();
    let d = data();
    let (msgs, inbox) = mpsc::channel();
    let to = msgs.clone();
    let client = std::thread::spawn(move || {
        let g = Grant::new("test", "test-2026-11-24-000000").with_build("RF");
        let long = json!({ "verb": "front", "generators": ["tree", "supports"], "candidates": 200, "combine": 6, "beam": 60, "wait": 60, "seconds": 600 });
        // A long search that waits for its answer
        let search = call(&to, &g, long.clone());
        // Answered while the search runs, its answer still to come
        let s = answer(&call(&to, &g, json!({ "verb": "summary" })), 30);
        assert!(s["ok"].is_object(), "{s}");
        assert!(search.try_recv().is_err(), "the search answered first");
        let jobs = answer(&call(&to, &g, json!({ "verb": "job" })), 30);
        let id = jobs["ok"]["jobs"][0]["id"].as_str().unwrap().to_string();
        let c = answer(
            &call(&to, &g, json!({ "verb": "cancel", "job": id, "wait": 0 })),
            30,
        );
        assert!(c["ok"]["job"].is_object(), "{c}");
        // The waiting call gets the answer once the job stopped
        let r = answer(&search, 90);
        assert_eq!(r["ok"]["job"]["status"], "cancelled", "{r}");
        assert!(r["ok"]["rows"].is_array(), "{r}");
        // A long one, not waited for, listed and cancelled by the UI
        let mut started = long.clone();
        started["wait"] = json!(0);
        let r = answer(&call(&to, &g, started), 30);
        let id = r["ok"]["job"]["id"].as_str().unwrap().to_string();
        assert_eq!(r["ok"]["job"]["status"], "running", "{r}");
        let (out, ui) = mpsc::channel();
        to.send(Msg::Open { client: 1, out }).unwrap();
        let next = |ui: &mpsc::Receiver<host::ws::Out>| loop {
            let host::ws::Out::Text(t) = ui.recv_timeout(Duration::from_secs(30)).unwrap() else {
                continue;
            };
            let v: J = serde_json::from_str(&t).unwrap();
            if v.get("id").is_some() {
                return v;
            }
        };
        let ask = |what: &str, args: J| {
            to.send(Msg::Ui {
                client: 1,
                text: json!({ "id": 1, "host": what, "args": args }).to_string(),
            })
            .unwrap();
        };
        ask("jobs", json!({}));
        let jobs = next(&ui);
        assert!(
            jobs["ok"]["jobs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|j| j["id"] == id),
            "{jobs}"
        );
        // The newest first, with the UI's name of its build and who began it
        let job = &jobs["ok"]["jobs"][0];
        assert_eq!(job["id"], id, "{jobs}");
        assert_eq!(job["running"], true, "{jobs}");
        assert_eq!(job["build"], "RF", "{jobs}");
        assert_eq!(job["by"], "test", "{jobs}");
        assert!(job["phase"].is_string(), "{jobs}");
        assert_eq!(jobs["ok"]["jobs"][1]["running"], false, "{jobs}");
        ask("cancel_job", json!({ "job": id }));
        assert_eq!(next(&ui)["ok"]["cancelled"], true);
        let r = answer(
            &call(&to, &g, json!({ "verb": "job", "job": id, "wait": 60 })),
            90,
        );
        assert_eq!(r["ok"]["job"]["status"], "cancelled", "{r}");
        to.send(Msg::Stop).unwrap();
    });
    drop(msgs);
    let mut h = Host::new(d, FsStore::new(&builds, None));
    h.agent.background_jobs();
    h.run(inbox);
    client.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A tool call with a `progressToken` that waits for a search gets
/// progress notifications before its answer: over HTTP as an SSE stream,
/// on stdio as messages; without the token, the answer alone
#[test]
fn progress_over_mcp() {
    use std::io::{Read, Write};
    let dir = std::env::temp_dir().join(format!("pob-progress-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let builds = dir.join("builds");
    std::fs::create_dir_all(builds.join("RF")).unwrap();
    let xml = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/generated/gen-0003.xml"),
    )
    .unwrap();
    std::fs::write(builds.join("RF/build.xml"), xml).unwrap();
    let d = data();
    let (msgs, inbox) = mpsc::channel();
    let (calls, called) = mpsc::channel();
    let to = msgs.clone();
    std::thread::spawn(move || host::ui::forward(called, to));
    let registry = std::sync::Arc::new(host::connections::Registry::default());

    let tokens = host::tokens::Tokens::new(dir.join("tokens.json"));
    let (token, _) = tokens
        .mint(&Grant::new("http", "http-1").with_build("RF"), 0)
        .unwrap();
    let (listener, addr) = host::http::listen("127.0.0.1:0").unwrap();
    let endpoint = host::http::Http::new(tokens, calls.clone(), registry.clone());
    std::thread::spawn(move || endpoint.serve(listener, None));
    let socket = host::local::endpoint_in(&dir.join("run"), "control.sock");
    let local = host::local::listen(&socket).unwrap();
    std::thread::spawn(move || host::local::serve(local, calls, registry));

    let search = |token: Option<&str>| {
        let mut p = json!({ "name": "front", "arguments": {
            "generators": ["tree", "supports"], "candidates": 200, "combine": 6, "beam": 60,
            "wait": 60, "seconds": 4 } });
        if let Some(t) = token {
            p["_meta"] = json!({ "progressToken": t });
        }
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": p })
    };
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "clientInfo": { "name": "t" } } });
    // Notifications with the token, growing, then the answer
    let check = |messages: &[J]| {
        let (answer, notes) = messages.split_last().unwrap();
        assert_eq!(answer["id"], 2, "{answer}");
        assert!(answer["result"]["structuredContent"]["rows"].is_array());
        assert!(!notes.is_empty(), "no progress");
        let mut last = 0.0;
        for n in notes {
            assert_eq!(n["method"], "notifications/progress", "{n}");
            assert_eq!(n["params"]["progressToken"], "p", "{n}");
            let p = n["params"]["progress"].as_f64().unwrap();
            assert!(p > last, "{n}");
            assert!(n["params"]["total"].as_f64().unwrap() >= p, "{n}");
            last = p;
        }
    };
    let client = std::thread::spawn(move || {
        let post = |session: Option<&str>, accept: &str, body: &J| {
            let mut s = std::net::TcpStream::connect(addr).unwrap();
            let body = body.to_string();
            let session = session.map_or(String::new(), |s| format!("Mcp-Session-Id: {s}\r\n"));
            write!(
                s,
                "POST /mcp HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer {token}\r\n\
                 {session}Accept: {accept}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            let (head, body) = out.split_once("\r\n\r\n").unwrap();
            assert!(head.starts_with("HTTP/1.1 200"), "{head}");
            (head.to_ascii_lowercase(), body.to_string())
        };
        let both = "application/json, text/event-stream";
        let (head, _) = post(None, both, &init);
        let session = head
            .lines()
            .find_map(|l| l.strip_prefix("mcp-session-id: "))
            .unwrap()
            .to_string();
        let (head, body) = post(Some(&session), both, &search(Some("p")));
        assert!(head.contains("content-type: text/event-stream"), "{head}");
        assert!(body.ends_with("\r\n0\r\n\r\n"));
        // The chunks, put together, are the events
        let (mut rest, mut events) = (body.as_str(), String::new());
        while let Some((size, more)) = rest.split_once("\r\n") {
            let n = usize::from_str_radix(size, 16).unwrap();
            events.push_str(&more[..n]);
            rest = &more[n + 2..];
        }
        let messages: Vec<J> = events
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        check(&messages);
        // One JSON body without a token, or for a client that takes no stream
        for (accept, token) in [(both, None), ("application/json", Some("p"))] {
            let mut s = search(token);
            s["params"]["arguments"]["seconds"] = json!(1.5);
            let (head, body) = post(Some(&session), accept, &s);
            assert!(head.contains("content-type: application/json"), "{head}");
            let a: J = serde_json::from_str(&body).unwrap();
            assert_eq!(a["id"], 2, "{a}");
        }

        // The same on stdio, as `pob mcp` relays it
        let input = format!("{init}\n{}\n", search(Some("p")));
        let mut out = Vec::new();
        host::mcp::stdio(std::io::Cursor::new(input), &mut out, |_: &str| {
            let hello = json!({ "hello": { "harness": "t", "builds": ["RF"] } });
            let mut c = host::local::Client::connect(&socket, &hello)?;
            Ok(Box::new(
                move |req: &J, p: Option<&mut dyn FnMut(&J)>, cancel: &agent::Cancel| {
                    c.call_with(req, p, cancel)
                },
            ) as host::mcp::Relay)
        })
        .unwrap();
        let messages: Vec<J> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        check(&messages[1..]);
        msgs.send(Msg::Stop).unwrap();
    });
    let mut h = Host::new(d, FsStore::new(&builds, None));
    h.agent.background_jobs();
    h.run(inbox);
    client.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
