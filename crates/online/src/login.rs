//! The user's login with GGG and their characters: OAuth 2.1 for a public
//! client, as GGG documents it. The authorization code grant with PKCE
//! (S256), sent back to this machine only, for the scopes [`SCOPES`].
//!
//! - **Starting.** [`Login::start`] makes a `state` and a code verifier and
//!   gives the address where the user logs in, at GGG. Only the host's own
//!   page can ask for that (`crates/host/src/web.rs` checks its origin and
//!   key).
//! - **Finishing.** Until it ends, a listener on `127.0.0.1` waits for GGG
//!   to send the browser back. Only a request with this login's `state`
//!   ends it: another page that opens the address changes nothing.
//! - **The token** is kept in memory only, and forgotten when it runs out,
//!   when GGG refuses it, on [`Login::log_out`] and when the host ends. It
//!   is never written, shown or logged; the refresh token is dropped. GGG's
//!   endpoint to revoke one takes a scope of its own, which we don't ask
//!   for: the user can revoke the access on their profile's applications
//!   page.

use crate::ggg::{Ggg, Refusal, error_code};
use crate::http::encode;
use serde::{Deserialize, Serialize};
use serde_json::{Value as J, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

pub const SCOPES: &str = "account:profile account:characters";
/// The path GGG sends the user back to
pub const CALLBACK: &str = "/callback";
/// How long a login may take
const PATIENCE: Duration = Duration::from_secs(600);
/// A request to the listener is a few hundred bytes
const MAX_REQUEST: u64 = 16 << 10;

/// The access GGG gave. No `Debug`: it must not end up in a message
struct Token {
    access: String,
    /// The account's name, for the user
    account: Option<String>,
    until: i64,
}

/// A login begun
struct Pending {
    url: String,
    /// Set when the listener is to stop
    over: Arc<AtomicBool>,
}

/// A character as the account's list has it
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Character {
    pub name: String,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub league: Option<String>,
    #[serde(default)]
    pub level: u32,
}

#[derive(Default)]
struct Shared {
    pending: Option<Pending>,
    token: Option<Arc<Token>>,
    /// The account's characters, once asked for: only these can be asked
    /// for by name
    characters: Vec<Character>,
    /// Why the last login, or the access, ended
    error: Option<String>,
    news: bool,
}

/// The answer to come of a request made on a thread of its own
pub type Later<T> = mpsc::Receiver<Result<T, String>>;

/// The login of one user. Off until [`Login::set`] names an API with a
/// client id.
#[derive(Default)]
pub struct Login {
    ggg: Option<Arc<Ggg>>,
    shared: Arc<Mutex<Shared>>,
}

fn lock(s: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

/// Base64 for addresses, without padding (RFC 4648, section 5)
fn base64url(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for i in 0..=c.len() {
            out.push(DIGITS[(n >> (18 - 6 * i)) as usize & 63] as char);
        }
    }
    out
}

/// The S256 challenge of a code verifier (RFC 7636, section 4.2)
fn challenge(verifier: &str) -> String {
    base64url(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref())
}

impl Shared {
    /// Drops the access and everything it brought
    fn forget(&mut self, why: Option<String>) {
        if let Some(p) = self.pending.take() {
            p.over.store(true, Ordering::SeqCst);
        }
        self.token = None;
        self.characters.clear();
        self.error = why;
        self.news = true;
    }

    /// The access, if it is still good
    fn token(&mut self, now: i64) -> Result<Arc<Token>, String> {
        if self.token.as_ref().is_some_and(|t| t.until <= now) {
            self.forget(Some("the login ran out: log in again".into()));
        }
        self.token.clone().ok_or_else(|| "not logged in".into())
    }
}

impl Login {
    /// Logs in at `ggg` from now on; nowhere with `None` or without a
    /// client id. Another application or none ends the login there was.
    pub fn set(&mut self, ggg: Option<Arc<Ggg>>) {
        let ggg = ggg.filter(|g| g.client_id().is_some());
        let same = match (&self.ggg, &ggg) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same {
            lock(&self.shared).forget(None);
            self.ggg = ggg;
        }
    }

    pub fn take_news(&self) -> bool {
        std::mem::take(&mut lock(&self.shared).news)
    }

    /// For the user's page: whether logging in is possible, under way or
    /// done, and why the last one ended. Never the token.
    pub fn state(&self, now: i64) -> J {
        let mut s = lock(&self.shared);
        let token = s.token(now).ok();
        json!({
            "available": self.ggg.is_some(),
            "pending": s.pending.is_some(),
            "loggedIn": token.is_some(),
            "account": token.and_then(|t| t.account.clone()),
            "error": s.error,
        })
    }

    /// Begins a login: the address at GGG the user's browser must open.
    /// While one is under way, its address again.
    pub fn start(&self) -> Result<String, String> {
        let ggg = self.ggg.clone().ok_or(
            "logging in needs a client id: an application registered with GGG (online.clientId)",
        )?;
        let client_id = ggg.client_id().expect("set checks it").to_string();
        if let Some(p) = &lock(&self.shared).pending {
            return Ok(p.url.clone());
        }
        // Its code would be good for 30 seconds only
        if let Some(s) = ggg.wait(TOKEN) {
            return Err(Refusal::Wait(s).to_string());
        }
        let (listener, port) = listen(ggg.endpoints.redirect_port)?;
        let redirect = format!("http://127.0.0.1:{port}{CALLBACK}");
        let state = base64url(&crate::random(32)?);
        let verifier = base64url(&crate::random(32)?);
        let query: Vec<String> = [
            ("client_id", client_id.as_str()),
            ("response_type", "code"),
            ("scope", SCOPES),
            ("state", &state),
            ("redirect_uri", &redirect),
            ("code_challenge", &challenge(&verifier)),
            ("code_challenge_method", "S256"),
        ]
        .iter()
        .map(|(k, v)| format!("{k}={}", encode(v)))
        .collect();
        let url = format!("{}?{}", ggg.endpoints.authorize, query.join("&"));
        let over = Arc::new(AtomicBool::new(false));
        let mut s = lock(&self.shared);
        s.error = None;
        s.news = true;
        s.pending = Some(Pending {
            url: url.clone(),
            over: over.clone(),
        });
        drop(s);
        let attempt = Attempt {
            ggg,
            client_id,
            redirect,
            port,
            state,
            verifier,
            over,
            shared: self.shared.clone(),
        };
        std::thread::spawn(move || attempt.run(listener));
        Ok(url)
    }

    /// Ends a login under way, and forgets the access and what it brought
    pub fn log_out(&self) {
        lock(&self.shared).forget(None);
    }

    /// Asks for the account's characters
    pub fn characters(&self, now: i64) -> Result<Later<Vec<Character>>, String> {
        #[derive(Deserialize)]
        struct List {
            characters: Vec<Character>,
        }
        self.ask("character-list", "/character".into(), now, |s, body| {
            let l: List = serde_json::from_slice(body).map_err(|e| e.to_string())?;
            s.characters = l.characters.clone();
            Ok(l.characters)
        })
    }

    /// Asks for one of the characters [`Login::characters`] gave: its
    /// `character` object as JSON text, as GGG documents it
    pub fn character(&self, name: &str, now: i64) -> Result<Later<String>, String> {
        // A name GGG doesn't know would be an error counted against the user
        let known = lock(&self.shared).characters.iter().any(|c| c.name == name);
        if !known || name.bytes().all(|b| b == b'.') {
            return Err(format!("no character {name:?} in the account's list"));
        }
        let path = format!("/character/{}", encode(name));
        self.ask("character", path, now, |_, body| {
            let v: J = serde_json::from_slice(body).map_err(|e| e.to_string())?;
            match &v["character"] {
                c @ J::Object(_) => Ok(c.to_string()),
                _ => Err("no character in it".into()),
            }
        })
    }

    /// Asks for `path` with the user's access, on a thread of its own
    fn ask<T: Send + 'static>(
        &self,
        endpoint: &'static str,
        path: String,
        now: i64,
        read: impl FnOnce(&mut Shared, &[u8]) -> Result<T, String> + Send + 'static,
    ) -> Result<Later<T>, String> {
        let token = lock(&self.shared).token(now)?;
        let ggg = self.ggg.clone().ok_or("not logged in")?;
        let shared = self.shared.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let url = format!("{}{path}", ggg.endpoints.api);
            let access = format!("Bearer {}", token.access);
            let got = ggg.get(endpoint, &url, &[("Authorization", &access)]);
            let mut s = lock(&shared);
            // Logged out meanwhile: what came is dropped
            let still = s.token.as_ref().is_some_and(|t| Arc::ptr_eq(t, &token));
            let r = match got {
                _ if !still => Err("logged out".into()),
                Ok(a) => read(&mut s, &a.body).map_err(|e| Refusal::Unread(e).to_string()),
                Err(Refusal::Status(401, _)) => {
                    let why = "GGG no longer takes this login: log in again".to_string();
                    s.forget(Some(why.clone()));
                    Err(why)
                }
                Err(e) => Err(e.to_string()),
            };
            drop(s);
            let _ = tx.send(r);
        });
        Ok(rx)
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        self.log_out();
    }
}

/// The token endpoint's name for the limits
const TOKEN: &str = "oauth-token";

/// Binds the address GGG sends the user back to. A listener just stopped
/// may need a moment to let go of it.
fn listen(port: u16) -> Result<(TcpListener, u16), String> {
    let end = Instant::now() + Duration::from_millis(300);
    let l = loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => break l,
            Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                return Err(format!(
                    "127.0.0.1:{port}, where GGG sends you back to: {e}"
                ));
            }
        }
    };
    l.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    Ok((l, port))
}

/// A login under way, on the listener's thread
struct Attempt {
    ggg: Arc<Ggg>,
    client_id: String,
    redirect: String,
    port: u16,
    state: String,
    verifier: String,
    over: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
}

/// What a request to the listener is
#[derive(Debug, PartialEq)]
enum Back {
    Code(String),
    /// GGG says no: the error's code
    Refused(String),
    /// Not GGG's answer to this login
    NotOurs,
}

/// Reads a request to the listener: its target and `Host` header
fn read_request(stream: &TcpStream) -> Option<(String, String)> {
    let mut r = BufReader::new(stream.take(MAX_REQUEST));
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut parts = line.split_ascii_whitespace();
    let (method, target) = (parts.next()?, parts.next()?.to_string());
    if method != "GET" {
        return None;
    }
    let mut hosts = Vec::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line.trim().is_empty() {
            break;
        }
        let (k, v) = line.split_once(':')?;
        if k.eq_ignore_ascii_case("host") {
            hosts.push(v.trim().to_string());
        }
    }
    (hosts.len() == 1).then(|| (target, hosts.remove(0)))
}

/// Decodes a query's value; `None` when it isn't text
fn decode(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        out.push(match c {
            b'%' => {
                let hex = [b.next()?, b.next()?];
                if !hex.iter().all(u8::is_ascii_hexdigit) {
                    return None;
                }
                u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?
            }
            b'+' => b' ',
            c => c,
        });
    }
    String::from_utf8(out).ok()
}

/// What a request to the listener on `port` is, for the login with `state`
fn read_back(target: &str, host: &str, port: u16, state: &str) -> Back {
    // Another name that leads here (DNS rebinding) isn't what GGG was given
    if host != format!("127.0.0.1:{port}") {
        return Back::NotOurs;
    }
    let Some(query) = target
        .strip_prefix(CALLBACK)
        .and_then(|q| q.strip_prefix('?'))
    else {
        return Back::NotOurs;
    };
    // Each at most once: of two, which one counts?
    let one = |name: &str| {
        let mut of = query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .filter(|(k, _)| *k == name)
            .map(|(_, v)| decode(v));
        let first = of.next().flatten();
        if of.next().is_some() { None } else { first }
    };
    if !one("state").is_some_and(|s| crate::same(&s, state)) {
        return Back::NotOurs;
    }
    match (one("code"), one("error")) {
        (Some(c), None) if !c.is_empty() => Back::Code(c),
        (_, Some(e)) => Back::Refused(error_code(&e).unwrap_or_else(|| "an error".into())),
        _ => Back::Refused("no code".into()),
    }
}

/// The page the user sees after GGG sent them back: a fixed text, nothing
/// of the request
fn page(stream: &mut TcpStream, status: &str, text: &str) {
    let body = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Login</title><p>{text}</p></html>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

impl Attempt {
    fn run(self, listener: TcpListener) {
        let end = Instant::now() + PATIENCE;
        while !self.over.load(Ordering::SeqCst) {
            if Instant::now() > end {
                return self.end(Err("nobody logged in for 10 minutes".into()));
            }
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(25));
                continue;
            };
            // Some systems hand the listener's mode on
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            let back = read_request(&stream).map_or(Back::NotOurs, |(target, host)| {
                read_back(&target, &host, self.port, &self.state)
            });
            let result = match back {
                Back::NotOurs => {
                    page(
                        &mut stream,
                        "400 Bad Request",
                        "This is not a login Path of Building waits for.",
                    );
                    continue;
                }
                Back::Code(code) => self.exchange(&code),
                Back::Refused(why) => Err(format!("GGG gave no access: {why}")),
            };
            drop(listener);
            let text = match &result {
                Ok(_) => "Logged in. Close this page and go back to Path of Building.",
                Err(_) => "Not logged in. Go back to Path of Building, which says why.",
            };
            page(&mut stream, "200 OK", text);
            return self.end(result);
        }
    }

    /// The code for the access
    fn exchange(&self, code: &str) -> Result<Token, String> {
        #[derive(Deserialize)]
        struct Given {
            access_token: String,
            token_type: String,
            expires_in: Option<i64>,
            scope: Option<String>,
            username: Option<String>,
        }
        let form = [
            ("client_id", self.client_id.as_str()),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &self.redirect),
            ("scope", SCOPES),
            ("code_verifier", &self.verifier),
        ];
        let sent = crate::now();
        let a = self
            .ggg
            .post_form(TOKEN, &self.ggg.endpoints.token, &form)
            .map_err(|e| e.to_string())?;
        // Serde's message could quote the answer
        let g: Given = serde_json::from_slice(&a.body)
            .map_err(|_| Refusal::Unread("no access in it".into()).to_string())?;
        // It goes into a header
        let fits =
            !g.access_token.is_empty() && g.access_token.bytes().all(|b| b.is_ascii_graphic());
        if !g.token_type.eq_ignore_ascii_case("bearer") || !fits {
            return Err(Refusal::Unread("no access in it".into()).to_string());
        }
        let scope = g.scope.unwrap_or_else(|| SCOPES.into());
        if !scope
            .split_ascii_whitespace()
            .any(|s| s == "account:characters")
        {
            return Err("GGG gave no access to the characters".into());
        }
        // Ten hours for a public client, if it doesn't say
        let lasts = g.expires_in.unwrap_or(10 * 3600).clamp(0, 30 * 24 * 3600);
        Ok(Token {
            access: g.access_token,
            account: g.username,
            until: sent + lasts,
        })
    }

    fn end(self, result: Result<Token, String>) {
        let mut s = lock(&self.shared);
        // Ended by the user, or another began: this one no longer counts
        if self.over.load(Ordering::SeqCst) {
            return;
        }
        s.pending = None;
        s.news = true;
        match result {
            Ok(t) => {
                s.token = Some(Arc::new(t));
                s.characters.clear();
                s.error = None;
            }
            Err(e) => s.error = Some(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 7636, appendix B
    #[test]
    fn the_challenge_is_the_rfcs() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        for (bytes, text) in [("", ""), ("f", "Zg"), ("fo", "Zm8"), ("foo", "Zm9v")] {
            assert_eq!(base64url(bytes.as_bytes()), text);
        }
        assert_eq!(base64url(&crate::random(32).unwrap()).len(), 43);
    }

    #[test]
    fn only_this_logins_state_counts() {
        let back = |t: &str| read_back(t, "127.0.0.1:8732", 8732, "abc");
        assert_eq!(
            back("/callback?code=x%2By&state=abc"),
            Back::Code("x+y".into())
        );
        assert_eq!(
            back("/callback?error=access_denied&state=abc"),
            Back::Refused("access_denied".into())
        );
        assert_eq!(
            back("/callback?error=%3Cscript%3E&state=abc"),
            Back::Refused("an error".into())
        );
        assert_eq!(back("/callback?state=abc"), Back::Refused("no code".into()));
        for other in [
            "/callback?code=x&state=abd",
            "/callback?code=x",
            "/callback?error=access_denied",
            "/callback?code=x&state=abc&state=abd",
            "/callback?code=x&state=",
            "/callback?code=x&state=%zz",
            "/callback",
            "/callbacks?code=x&state=abc",
            "/?code=x&state=abc",
            "http://127.0.0.1:8732/callback?code=x&state=abc",
        ] {
            assert_eq!(back(other), Back::NotOurs, "{other}");
        }
        for host in ["localhost:8732", "evil.example:8732", "127.0.0.1", ""] {
            let b = read_back("/callback?code=x&state=abc", host, 8732, "abc");
            assert_eq!(b, Back::NotOurs, "{host}");
        }
    }
}
