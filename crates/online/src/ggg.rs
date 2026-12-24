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
    /// Where the user logs in and allows the access
    pub authorize: String,
    pub token: String,
    /// Under it, what the login gives access to
    pub api: String,
    /// The port of this machine GGG sends the user back to; 0 for any
    pub redirect_port: u16,
    /// Whether this is a test's server on this machine
    plain: bool,
}

impl Default for Endpoints {
    fn default() -> Endpoints {
        Endpoints {
            exchange: "https://web.poecdn.com/api/currency-exchange".into(),
            authorize: "https://www.pathofexile.com/oauth/authorize".into(),
            token: "https://www.pathofexile.com/oauth/token".into(),
            api: "https://api.pathofexile.com".into(),
            redirect_port: 8732,
            plain: false,
        }
    }
}

impl Endpoints {
    /// A test's fake server on this machine. No setting, flag or variable
    /// leads here
    pub fn fake(port: u16) -> Endpoints {
        let at = format!("http://127.0.0.1:{port}");
        Endpoints {
            exchange: format!("{at}/api/currency-exchange"),
            authorize: format!("{at}/oauth/authorize"),
            token: format!("{at}/oauth/token"),
            api: format!("{at}/api"),
            redirect_port: 0,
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

/// The id of an application the user registered with GGG. Ours to refuse:
/// upstream's, which GGG gave to upstream.
pub fn check_client_id(id: &str) -> Result<&str, String> {
    let id = id.trim();
    let fits = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
    if id.is_empty() || id.len() > 100 || !id.bytes().all(fits) {
        return Err("a client id has letters, digits, `-`, `_` and `.` only".into());
    }
    if id.eq_ignore_ascii_case("pob") {
        return Err(
            "that is Path of Building Community's own client id: it can't be used here".into(),
        );
    }
    Ok(id)
}

/// The `User-Agent` GGG's guidelines ask for: the application, by its
/// client id if it has one, and the user's contact
fn user_agent(contact: &str, client: Option<&str>) -> String {
    const NAME: &str = "path-of-building-fork-fork";
    let version = env!("CARGO_PKG_VERSION");
    match client {
        Some(id) => format!("OAuth {id}/{version} (contact: {contact}) {NAME}"),
        None => format!("{NAME}/{version} (contact: {contact})"),
    }
}

/// Why a request gave no answer to use
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// Not sent: the limits say to wait this many seconds
    Wait(i64),
    /// Answered with this status, and the code of an OAuth error
    Status(u16, Option<String>),
    /// No answer
    Failed(String),
    /// An answer that isn't what the API documents
    Unread(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Wait(s) => write!(f, "GGG's rate limits: wait {s} seconds"),
            Refusal::Status(s, None) => write!(f, "GGG's server answered {s}"),
            Refusal::Status(s, Some(c)) => write!(f, "GGG's server answered {s} ({c})"),
            Refusal::Failed(e) => write!(f, "GGG's server can't be reached: {e}"),
            Refusal::Unread(e) => write!(f, "GGG's answer can't be read: {e}"),
        }
    }
}

/// The API, for one contact
pub struct Ggg {
    client: Client,
    pub endpoints: Endpoints,
    client_id: Option<String>,
    /// Held during a request: one at a time
    limits: Mutex<Limits>,
}

impl Ggg {
    pub fn new(
        endpoints: Endpoints,
        contact: &str,
        client_id: Option<&str>,
    ) -> Result<Ggg, String> {
        let client_id = client_id.map(check_client_id).transpose()?;
        let client = Client::new(&Options {
            user_agent: user_agent(check_contact(contact)?, client_id),
            timeout: TIMEOUT,
            max_bytes: MAX_BYTES,
            plain: endpoints.plain,
        });
        Ok(Ggg {
            client,
            endpoints,
            client_id: client_id.map(String::from),
            limits: Mutex::default(),
        })
    }

    /// The application the user registered, without which nobody logs in
    pub fn client_id(&self) -> Option<&str> {
        self.client_id.as_deref()
    }

    /// How many seconds a request to `endpoint` would have to wait; `None`
    /// too while another is under way
    pub(crate) fn wait(&self, endpoint: &str) -> Option<i64> {
        self.limits.try_lock().ok()?.wait(endpoint, crate::now())
    }

    /// Sends a form to `url`, as [`Ggg::get`]
    pub(crate) fn post_form(
        &self,
        endpoint: &str,
        url: &str,
        form: &[(&str, &str)],
    ) -> Result<Answer, Refusal> {
        self.send(endpoint, || self.client.post_form(url, form))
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
            Ok(a) => Err(Refusal::Status(a.status, oauth_error(&a.body))),
            Err(e) => Err(Refusal::Failed(e)),
        }
    }
}

/// An OAuth error's code, `{"error": "invalid_grant"}`: only what a code
/// can be, never the text beside it
pub(crate) fn oauth_error(body: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    error_code(v["error"].as_str()?)
}

pub(crate) fn error_code(code: &str) -> Option<String> {
    let fits = code.len() <= 40 && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    (fits && !code.is_empty()).then(|| code.to_string())
}
