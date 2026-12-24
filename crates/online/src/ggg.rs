//! GGG's documented API: its addresses, which are fixed, who asks, and one
//! request at a time within [`Limits`].

use crate::http::{Answer, Client, Options};
use crate::limits::Limits;
use std::sync::Mutex;
use std::time::Duration;

/// The largest answers are the exchange's hours, about 1 MB
const MAX_BYTES: u64 = 32 << 20;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Where the API is
#[derive(Clone, Debug)]
pub struct Endpoints {
    /// Public, no login
    pub exchange: String,
    /// Whether this is a test's server on this machine
    plain: bool,
}

impl Default for Endpoints {
    fn default() -> Endpoints {
        Endpoints {
            exchange: "https://web.poecdn.com/api/currency-exchange".into(),
            plain: false,
        }
    }
}

impl Endpoints {
    /// A test's fake server on this machine. No setting, flag or variable
    /// leads here
    pub fn fake(port: u16) -> Endpoints {
        Endpoints {
            exchange: format!("http://127.0.0.1:{port}/api/currency-exchange"),
            plain: true,
        }
    }
}

/// Who GGG can reach about the requests, as the user gave it: an email
/// address or a link. In a header, so only what fits there.
pub fn check_contact(contact: &str) -> Result<&str, String> {
    let c = contact.trim();
    if c.is_empty() {
        return Err("GGG asks for a contact with every request: set online.contact".into());
    }
    if c.len() > 200
        || !c
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"()".contains(&b))
    {
        return Err("the contact is one email address or link, without spaces or brackets".into());
    }
    Ok(c)
}

/// The `User-Agent` GGG's guidelines ask for: what this is and the user's
/// contact
fn user_agent(contact: &str) -> String {
    format!(
        "path-of-building-fork-fork/{} (contact: {contact})",
        env!("CARGO_PKG_VERSION")
    )
}

/// Why a request gave no answer to use
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// Not sent: the limits say to wait this many seconds
    Wait(i64),
    /// Answered with this status
    Status(u16),
    /// No answer
    Failed(String),
    /// An answer that isn't what the API documents
    Unread(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Wait(s) => write!(f, "GGG's rate limits: wait {s} seconds"),
            Refusal::Status(s) => write!(f, "GGG's server answered {s}"),
            Refusal::Failed(e) => write!(f, "GGG's server can't be reached: {e}"),
            Refusal::Unread(e) => write!(f, "GGG's answer can't be read: {e}"),
        }
    }
}

/// The API, for one contact
pub struct Ggg {
    client: Client,
    pub endpoints: Endpoints,
    /// Held during a request: one at a time
    limits: Mutex<Limits>,
}

impl Ggg {
    pub fn new(endpoints: Endpoints, contact: &str) -> Result<Ggg, String> {
        let client = Client::new(&Options {
            user_agent: user_agent(check_contact(contact)?),
            timeout: TIMEOUT,
            max_bytes: MAX_BYTES,
            plain: endpoints.plain,
        });
        Ok(Ggg {
            client,
            endpoints,
            limits: Mutex::default(),
        })
    }

    /// Asks for `url`, on the caller's thread. `endpoint` names what it
    /// is one of, for the limits. Only this crate makes requests.
    pub(crate) fn get(
        &self,
        endpoint: &str,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Answer, Refusal> {
        self.send(endpoint, || self.client.get(url, headers))
    }

    fn send(
        &self,
        endpoint: &str,
        ask: impl FnOnce() -> Result<Answer, String>,
    ) -> Result<Answer, Refusal> {
        let mut limits = self.limits.lock().unwrap_or_else(|e| e.into_inner());
        let sent = crate::now();
        if let Some(s) = limits.wait(endpoint, sent) {
            return Err(Refusal::Wait(s));
        }
        let a = ask();
        limits.answered(endpoint, a.as_ref().ok(), sent, crate::now());
        match a {
            Ok(a) if a.status == 200 => Ok(a),
            Ok(a) => Err(Refusal::Status(a.status)),
            Err(e) => Err(Refusal::Failed(e)),
        }
    }
}
