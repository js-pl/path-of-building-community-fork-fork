//! The control socket: the user's own processes (`pob ctl`, later `pob
//! mcp`) call the agent API on it, over [`crate::local`]: a Unix socket
//! (a named pipe on Windows) only the user can open;
//! one JSON line per request and per answer.
//!
//! A connection's first line is its hello, which fixes its grant:
//!
//! ```text
//! → {"hello": {"harness": "ctl", "builds": ["RF"], "agent": "ctl-2026-11-23-101500"}}
//! ← {"ok": {"connection": "ctl", "agent_directory": "...", "builds": ["RF"]}}
//! → {"verb": "summary"}
//! ← {"ok": {...}}
//! ```
//!
//! `agent` reuses an agent directory; without it the connection gets a new
//! one, `<harness>-<time>`. `"ui_build": true` with no `builds` grants the
//! user's build the UI shows when the connection is made (none when no UI
//! shows one); the grant stays that build when the UI shows another.
//!
//! A request sent as `{"progress": true, "request": {"verb": ...}}` that
//! waits for a search job gets `{"progress": <the job's state>}` lines
//! before its answer; the hello's answer says `"progress": true` when the
//! host does this.
//!
//! The hello's answer also has `"cancel": <key>` when the host can cancel
//! the connection's requests: those sent as `{"progress": ..., "request":
//! ..., "seq": <n>}`, numbered upwards, by the admin request `{"cancel":
//! {"key": <key>, "seq": <n>}}`. That one comes on a connection of its own,
//! as nothing can be written to a Windows pipe while a thread waits in a
//! read of it. A cancelled request answers `{"cancelled": true}`.
//!
//! `"unsandboxed": true` marks the connection for the user's list, nothing
//! more. The socket is the user's (only they can open
//! it), so a hello may name any of the user's builds; no request after it
//! changes the grant.

use crate::connections::{Cancellable, Closer, Registry};
use agent::{Agent, Cancel, Grant, Store, agent_dir_name};
use serde_json::{Value as J, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, mpsc};

/// A line's cap: a request's, and some room
pub const MAX_LINE: usize = agent::MAX_REQUEST + 1024;

/// A grant from a hello line
pub fn grant_of(hello: &J, now: i64) -> Result<Grant, String> {
    let h = hello
        .get("hello")
        .ok_or("the first line is the hello: {\"hello\": {...}}")?;
    let harness = h["harness"].as_str().unwrap_or("agent");
    let dir = match h["agent"].as_str() {
        Some(d) => {
            agent::grant::check_name(d)?;
            d.to_string()
        }
        None => agent_dir_name(harness, now),
    };
    let connection: String = harness
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    let mut g = Grant::new(
        if connection.is_empty() {
            "agent".into()
        } else {
            connection
        },
        dir,
    );
    for b in h["builds"].as_array().into_iter().flatten() {
        let b = b.as_str().ok_or("builds is a list of build names")?;
        agent::grant::check_name(b)?;
        if crate::store::reserved(b) {
            return Err(format!("{b} is not a build"));
        }
        g = g.with_build(b);
    }
    Ok(g)
}

/// A request from a connection, with where its answer goes
pub struct Call {
    pub grant: Grant,
    pub line: String,
    /// Whether [`progress_line`]s may come on `reply` before the answer
    pub progress: bool,
    /// Cancels it from another thread
    pub cancel: Arc<Cancel>,
    pub reply: mpsc::Sender<String>,
}

const PROGRESS: &str = "{\"progress\":";

/// A job's state for a call waiting for it, as a line before its answer
pub fn progress_line(job: &J) -> String {
    format!("{PROGRESS}{job}}}")
}

/// The job's state in a line, if it isn't the answer yet (an answer is
/// `{"ok": ...}` or `{"error": ...}`)
pub fn progress_of(line: &str) -> Option<J> {
    line.starts_with(PROGRESS)
        .then(|| {
            serde_json::from_str::<J>(line)
                .ok()?
                .get("progress")
                .cloned()
        })
        .flatten()
}

/// A request with whether its progress is asked for, and its number if it
/// can be cancelled
fn wrap_request(req: &J, progress: bool, seq: Option<u64>) -> J {
    let mut v = json!({ "progress": progress, "request": req });
    if let Some(n) = seq {
        v["seq"] = json!(n);
    }
    v
}

/// The request in a line, whether its progress is asked for, and its
/// number
fn unwrap_request(line: String) -> (String, bool, Option<u64>) {
    if line.trim_start().starts_with("{\"progress\"")
        && let Ok(v) = serde_json::from_str::<J>(&line)
        && let Some(r) = v.get("request")
    {
        return (r.to_string(), v["progress"] == true, v["seq"].as_u64());
    }
    (line, false, None)
}

/// A client's request and its answer, `{"ok": ...}` or `{"error": ...}`,
/// over a control connection; `progress` gets the state of a job it waits
/// for, `seq` is its number where the host can cancel it
pub fn ask(
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    req: &J,
    progress: Option<&mut dyn FnMut(&J)>,
    seq: Option<u64>,
) -> Result<J, String> {
    let line = match (&progress, seq) {
        (None, None) => req.to_string(),
        _ => wrap_request(req, progress.is_some(), seq).to_string(),
    };
    writeln!(writer, "{line}").map_err(|e| e.to_string())?;
    let mut progress = progress;
    loop {
        let line = read_line(reader)
            .map_err(|e| e.to_string())?
            .ok_or("the host closed the connection")?;
        match progress_of(&line) {
            Some(job) => {
                if let Some(p) = &mut progress {
                    p(&job);
                }
            }
            None => return serde_json::from_str(&line).map_err(|e| e.to_string()),
        }
    }
}

/// Reads one line of at most [`MAX_LINE`] bytes; `None` at the end
pub fn read_line(r: &mut impl BufRead) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = r.take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > MAX_LINE {
        return Err(std::io::Error::other("a line over the size limit"));
    }
    Ok(Some(String::from_utf8_lossy(&buf).trim_end().to_string()))
}

/// Serves one connection: its hello, then its requests through `calls`
pub fn connection(
    stream: impl Read + Write,
    calls: mpsc::Sender<Call>,
    now: i64,
) -> std::io::Result<()> {
    connection_in(stream, calls, now, None)
}

/// An answer to an `admin` hello, the user's own commands, which no verb
/// reaches: `"connections"`, `{"disconnect": <id>}` or `{"revoked": <token
/// id>}` (closes the connections made with a token just revoked) from the
/// host's registry, as is `{"cancel": {"key", "seq"}}`, which a client
/// sends for its own request on another connection; `"agent_directories"` and `{"clean": <directory> |
/// null}` from the engine thread
fn admin(req: &J, registry: &Registry) -> J {
    if req == "connections" {
        return json!({ "ok": { "connections": registry.list() } });
    }
    if let Some(id) = req.get("disconnect") {
        return match id.as_u64() {
            Some(id) => json!({ "ok": { "closed": registry.disconnect(id) } }),
            None => json!({ "error": "disconnect takes a connection's id" }),
        };
    }
    if let Some(c) = req.get("cancel") {
        return match (c["key"].as_str(), c["seq"].as_u64()) {
            (Some(key), Some(n)) => {
                registry.cancel_request(key, n);
                json!({ "ok": {} })
            }
            _ => json!({ "error": "cancel takes a connection's key and a request's seq" }),
        };
    }
    if req == "ui_build" {
        return json!({ "ok": { "build": registry.ui_build() } });
    }
    if let Some(t) = req.get("revoked").and_then(J::as_str) {
        return json!({ "ok": { "closed": registry.disconnect_token(t) } });
    }
    if req == "agent_directories" || req.get("clean").is_some() {
        return match registry.ask_engine(req.clone()) {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "error": e }),
        };
    }
    json!({ "error": "admin is \"connections\", \"agent_directories\", {\"clean\": <directory> | null}, \"ui_build\", {\"disconnect\": <id>} or {\"revoked\": <token id>}" })
}

/// Serves one connection, listed in `registry` (with how to close it)
/// while it lasts
pub fn connection_in(
    stream: impl Read + Write,
    calls: mpsc::Sender<Call>,
    now: i64,
    registry: Option<(&Registry, Closer)>,
) -> std::io::Result<()> {
    let mut stream = BufReader::new(stream);
    let Some(hello) = read_line(&mut stream)? else {
        return Ok(());
    };
    let hello = serde_json::from_str::<J>(&hello).map_err(|e| format!("not JSON: {e}"));
    if let (Ok(h), Some((reg, _))) = (&hello, &registry)
        && let Some(req) = h.get("admin")
    {
        writeln!(stream.get_mut(), "{}", admin(req, reg))?;
        return Ok(());
    }
    let unsandboxed = matches!(&hello, Ok(h) if h["hello"]["unsandboxed"] == true);
    let ui_build = |h: &J| h["hello"]["ui_build"] == true;
    let grant = match hello.and_then(|h| grant_of(&h, now).map(|g| (g, ui_build(&h)))) {
        Ok((mut g, ui)) => {
            // Fixed now: the build the UI shows as the connection is made
            if ui
                && g.builds.is_empty()
                && let Some(b) = registry.as_ref().and_then(|(r, _)| r.ui_build())
            {
                g = g.with_build(b);
            }
            g
        }
        Err(e) => {
            writeln!(stream.get_mut(), "{}", json!({ "error": e }))?;
            return Ok(());
        }
    };
    let cancellable = registry.as_ref().and_then(|(r, _)| r.cancellable());
    let mut answer = json!({ "ok": {
        "connection": grant.connection,
        "agent_directory": grant.dir,
        "builds": grant.builds,
        "progress": true,
    } });
    if let Some(c) = &cancellable {
        answer["ok"]["cancel"] = json!(c.key);
    }
    writeln!(stream.get_mut(), "{answer}")?;
    let listed = registry.map(|(reg, close)| (reg, reg.add("socket", &grant, None, close)));
    if let Some((reg, id)) = listed
        && unsandboxed
    {
        reg.set_unsandboxed(id);
    }
    let r = serve_lines(&mut stream, &grant, calls, listed, cancellable.as_ref());
    if let Some((reg, id)) = listed {
        reg.remove(id);
    }
    r
}

fn serve_lines(
    stream: &mut BufReader<impl Read + Write>,
    grant: &Grant,
    calls: mpsc::Sender<Call>,
    listed: Option<(&Registry, u64)>,
    cancellable: Option<&Cancellable>,
) -> std::io::Result<()> {
    while let Some(line) = read_line(stream)? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some((reg, id)) = listed {
            reg.touch(id);
        }
        let (tx, rx) = mpsc::channel();
        let (line, progress, seq) = unwrap_request(line);
        let cancel = match (cancellable, seq) {
            (Some(c), Some(n)) => c.begin(n),
            _ => Arc::default(),
        };
        let call = Call {
            grant: grant.clone(),
            line,
            progress,
            cancel,
            reply: tx,
        };
        if calls.send(call).is_err() {
            break;
        }
        // The answer, after its job's progress if asked for
        loop {
            let Ok(line) = rx.recv() else { return Ok(()) };
            writeln!(stream.get_mut(), "{line}")?;
            stream.get_mut().flush()?;
            if progress_of(&line).is_none() {
                break;
            }
        }
    }
    Ok(())
}

/// Answers the connections' calls, one at a time and each to its end (so
/// none is cancelled), until every sender is gone
pub fn answer<S: Store>(agent: &mut Agent<S>, calls: mpsc::Receiver<Call>) {
    for c in calls {
        let answer = agent.call_str(&c.grant, &c.line);
        let _ = c.reply.send(answer);
    }
}

/// Seconds since the Unix epoch
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines() {
        let req = json!({ "verb": "front", "wait": 5 });
        for (progress, seq) in [(true, None), (true, Some(1)), (false, Some(2))] {
            let line = wrap_request(&req, progress, seq).to_string();
            let (r, p, n) = unwrap_request(line);
            assert_eq!(serde_json::from_str::<J>(&r).unwrap(), req);
            assert_eq!((p, n), (progress, seq));
        }
        assert_eq!(
            unwrap_request(req.to_string()),
            (req.to_string(), false, None)
        );
        let job = json!({ "id": "j1", "phase": "x" });
        assert_eq!(progress_of(&progress_line(&job)), Some(job.clone()));
        assert_eq!(
            progress_of(&json!({ "ok": { "progress": 1 } }).to_string()),
            None
        );

        // A client gets the progress, then the answer
        let lines = format!("{}\n{}\n", progress_line(&job), json!({ "ok": 1 }));
        let (mut sent, mut seen) = (Vec::new(), Vec::new());
        let mut note = |j: &J| seen.push(j.clone());
        let a = ask(
            &mut lines.as_bytes(),
            &mut sent,
            &req,
            Some(&mut note),
            None,
        )
        .unwrap();
        assert_eq!(a, json!({ "ok": 1 }));
        assert_eq!(seen, [job]);
        assert!(String::from_utf8(sent).unwrap().contains("\"request\""));
    }

    #[test]
    fn hellos() {
        let g = grant_of(
            &json!({ "hello": { "harness": "ctl", "builds": ["RF"] } }),
            0,
        )
        .unwrap();
        assert_eq!(g.connection, "ctl");
        assert_eq!(g.dir, "ctl-1970-01-01-000000");
        assert_eq!(g.builds, ["RF"]);
        let g = grant_of(&json!({ "hello": { "agent": "mine" } }), 0).unwrap();
        assert_eq!(g.dir, "mine");
        assert!(grant_of(&json!({ "hello": { "agent": "../x" } }), 0).is_err());
        assert!(grant_of(&json!({ "hello": { "builds": ["a/b"] } }), 0).is_err());
        assert!(grant_of(&json!({ "hello": { "builds": ["agents"] } }), 0).is_err());
        assert!(grant_of(&json!({ "verb": "summary" }), 0).is_err());
    }
}
