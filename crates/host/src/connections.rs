//! The host's open connections, control socket and HTTP alike, so the
//! user can list them and close one (`pob agents connections`,
//! `pob agents disconnect`).

use agent::{Cancel, Grant};
use serde_json::{Value as J, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

/// How a connection is closed from outside it
pub type Closer = Box<dyn Fn() + Send>;

/// An admin request to the engine thread, and its answer
pub type Engine = std::sync::Arc<dyn Fn(J) -> Result<J, String> + Send + Sync>;

struct Entry {
    kind: &'static str,
    grant: Grant,
    token: Option<String>,
    client: Option<String>,
    /// Its harness was started without a sandbox (`pob agent
    /// --no-container` says so in the hello); not known otherwise
    unsandboxed: bool,
    since: i64,
    calls: u64,
    close: Closer,
}

/// A control connection's requests, one at a time, which a second
/// connection can cancel by their number
#[derive(Default)]
struct Requests {
    /// The one begun last
    last: Option<(u64, Arc<Cancel>)>,
    /// The highest number cancelled before its request came
    early: Option<u64>,
}

/// Lets a second connection cancel a control connection's requests while
/// it exists. Only the connection itself is told `key`, in its hello's
/// answer.
pub struct Cancellable<'a> {
    registry: &'a Registry,
    pub key: String,
}

impl Cancellable<'_> {
    /// The connection's request `n` begins; a client numbers them upwards
    pub fn begin(&self, n: u64) -> Arc<Cancel> {
        let cancel = Arc::new(Cancel::default());
        if let Some(r) = self.registry.requests.lock().unwrap().get_mut(&self.key) {
            if r.early == Some(n) {
                cancel.cancel();
            }
            r.last = Some((n, cancel.clone()));
        }
        cancel
    }
}

impl Drop for Cancellable<'_> {
    fn drop(&mut self) {
        self.registry.requests.lock().unwrap().remove(&self.key);
    }
}

/// The open connections
#[derive(Default)]
pub struct Registry {
    inner: Mutex<(u64, BTreeMap<u64, Entry>)>,
    /// The user's build the UI shows, which a connection asking for the
    /// UI's build is granted when it is made
    ui_build: Mutex<Option<String>>,
    /// Asks the engine thread for what only it can do (admin requests on
    /// agent directories)
    engine: Mutex<Option<Engine>>,
    /// The control connections' requests, by the connection's key
    requests: Mutex<HashMap<String, Requests>>,
}

impl Registry {
    /// Sets how the engine thread is asked ([`crate::ui::engine`])
    pub fn set_engine(&self, engine: Engine) {
        *self.engine.lock().unwrap() = Some(engine);
    }

    /// Asks the engine thread
    pub fn ask_engine(&self, req: J) -> Result<J, String> {
        // Not held while the engine works
        let engine = self.engine.lock().unwrap().clone();
        engine.ok_or("this host has no agent directories")?(req)
    }

    /// The agent directories of the open connections
    pub fn dirs(&self) -> BTreeSet<String> {
        let g = self.inner.lock().unwrap();
        g.1.values().map(|e| e.grant.dir.clone()).collect()
    }

    /// The user's build the UI shows now, if any
    pub fn ui_build(&self) -> Option<String> {
        self.ui_build.lock().unwrap().clone()
    }

    /// Notes the user's build the UI shows
    pub fn set_ui_build(&self, build: Option<String>) {
        *self.ui_build.lock().unwrap() = build;
    }

    /// Adds a connection: `kind` is `socket` or `http`, `token` the id of
    /// the token it came with; its id
    pub fn add(
        &self,
        kind: &'static str,
        grant: &Grant,
        token: Option<&str>,
        close: Closer,
    ) -> u64 {
        let mut g = self.inner.lock().unwrap();
        g.0 += 1;
        let id = g.0;
        g.1.insert(
            id,
            Entry {
                kind,
                grant: grant.clone(),
                token: token.map(String::from),
                client: None,
                unsandboxed: false,
                since: crate::control::now(),
                calls: 0,
                close,
            },
        );
        id
    }

    /// Makes a control connection's requests cancellable; `None` without
    /// randomness for its key
    pub fn cancellable(&self) -> Option<Cancellable<'_>> {
        let key: String = crate::tokens::random(16)
            .ok()?
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut r = self.requests.lock().unwrap();
        r.insert(key.clone(), Requests::default());
        Some(Cancellable {
            registry: self,
            key,
        })
    }

    /// Cancels request `n` of the control connection with `key`, also one
    /// still to come; one answered already, or of an unknown key, is
    /// ignored
    pub fn cancel_request(&self, key: &str, n: u64) {
        let cancel = {
            let mut g = self.requests.lock().unwrap();
            let Some(r) = g.get_mut(key) else { return };
            match &r.last {
                Some((last, _)) if n < *last => return,
                Some((last, c)) if n == *last => c.clone(),
                _ => {
                    r.early = r.early.max(Some(n));
                    return;
                }
            }
        };
        cancel.cancel();
    }

    /// Notes a call on a connection
    pub fn touch(&self, id: u64) {
        if let Some(e) = self.inner.lock().unwrap().1.get_mut(&id) {
            e.calls += 1;
        }
    }

    /// Names the MCP client on a connection
    pub fn set_client(&self, id: u64, client: &str) {
        if let Some(e) = self.inner.lock().unwrap().1.get_mut(&id) {
            e.client = Some(client.chars().take(64).collect());
        }
    }

    /// Marks a connection as one of a harness started without a sandbox
    pub fn set_unsandboxed(&self, id: u64) {
        if let Some(e) = self.inner.lock().unwrap().1.get_mut(&id) {
            e.unsandboxed = true;
        }
    }

    /// Forgets a connection that ended
    pub fn remove(&self, id: u64) {
        self.inner.lock().unwrap().1.remove(&id);
    }

    /// Closes a connection; whether there was one
    pub fn disconnect(&self, id: u64) -> bool {
        let e = self.inner.lock().unwrap().1.remove(&id);
        match e {
            Some(e) => {
                (e.close)();
                true
            }
            None => false,
        }
    }

    /// Closes the connections made with a token; how many
    pub fn disconnect_token(&self, token: &str) -> usize {
        let gone: Vec<Entry> = {
            let mut g = self.inner.lock().unwrap();
            let ids: Vec<u64> =
                g.1.iter()
                    .filter(|(_, e)| e.token.as_deref() == Some(token))
                    .map(|(id, _)| *id)
                    .collect();
            ids.iter().filter_map(|id| g.1.remove(id)).collect()
        };
        for e in &gone {
            (e.close)();
        }
        gone.len()
    }

    /// The connections, oldest first
    pub fn list(&self) -> J {
        let g = self.inner.lock().unwrap();
        J::Array(
            g.1.iter()
                .map(|(id, e)| {
                    json!({
                        "id": id,
                        "kind": e.kind,
                        "connection": e.grant.connection,
                        "client": e.client,
                        "agent_directory": e.grant.dir,
                        "builds": e.grant.builds,
                        "token": e.token,
                        "unsandboxed": e.unsandboxed,
                        "since": e.since,
                        "calls": e.calls,
                    })
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cancel reaches the request it numbers, before or after that one
    /// comes, and no other request or connection
    #[test]
    fn cancelled_requests() {
        let r = Registry::default();
        let (a, b) = (r.cancellable().unwrap(), r.cancellable().unwrap());
        assert_ne!(a.key, b.key);
        let (a1, b1) = (a.begin(1), b.begin(1));
        r.cancel_request("", 1);
        assert!(!a1.cancelled() && !b1.cancelled());
        r.cancel_request(&a.key, 1);
        assert!(a1.cancelled() && !b1.cancelled());
        // Sent on another connection, a cancel can overtake its request
        r.cancel_request(&a.key, 3);
        assert!(!a.begin(2).cancelled());
        assert!(a.begin(3).cancelled());
        // Too late: the next one isn't hit
        let a4 = a.begin(4);
        r.cancel_request(&a.key, 3);
        assert!(!a4.cancelled());
        assert!(!b1.cancelled());
        let key = b.key.clone();
        drop(b);
        r.cancel_request(&key, 1);
        assert!(!b1.cancelled());
        assert_eq!(r.requests.lock().unwrap().len(), 1);
    }
}
