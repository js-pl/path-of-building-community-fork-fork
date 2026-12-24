//! The HTTPS client: no redirects followed, every request with a time
//! limit, every answer with a size limit. Its callers decide which
//! addresses may be asked.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

/// A value for a query, a form or one part of a path: everything but the
/// unreserved characters in percent signs
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What a client allows
#[derive(Clone, Debug)]
pub struct Options {
    pub user_agent: String,
    /// For the whole exchange
    pub timeout: Duration,
    /// A larger answer (unpacked) is refused
    pub max_bytes: u64,
    /// Whether plain `http` is allowed: only for tests' servers on this
    /// machine
    pub plain: bool,
}

/// A server's answer
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub status: u16,
    /// Names in lower case
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(k, _)| k == name);
        found.next().map(|(_, v)| v.as_str())
    }
}

/// A client; cheap to make, its connections are kept while it lives
#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    max_bytes: u64,
}

impl Client {
    pub fn new(o: &Options) -> Client {
        use ureq::tls::{RootCerts, TlsConfig};
        let agent = ureq::Agent::config_builder()
            .https_only(!o.plain)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .timeout_global(Some(o.timeout))
            .user_agent(&o.user_agent)
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .unversioned_rustls_crypto_provider(Arc::new(
                        rustls::crypto::ring::default_provider(),
                    ))
                    .build(),
            );
        // A test's server is on this machine: no proxy on the way
        let agent = if o.plain { agent.proxy(None) } else { agent };
        Client {
            agent: agent.build().into(),
            max_bytes: o.max_bytes,
        }
    }

    /// The answer, whatever its status; an error when there is none
    pub fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Answer, String> {
        let mut r = self.agent.get(url);
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        self.read(r.call())
    }

    /// Sends a form
    pub fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<Answer, String> {
        let body: Vec<String> = form
            .iter()
            .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
            .collect();
        self.read(
            self.agent
                .post(url)
                .content_type("application/x-www-form-urlencoded")
                .send(body.join("&")),
        )
    }

    fn read(
        &self,
        r: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<Answer, String> {
        let mut r = r.map_err(|e| e.to_string())?;
        let headers = r
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
            .collect();
        let mut body = Vec::new();
        r.body_mut()
            .as_reader()
            .take(self.max_bytes + 1)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
        if body.len() as u64 > self.max_bytes {
            return Err("the answer is too large".into());
        }
        Ok(Answer {
            status: r.status().as_u16(),
            headers,
            body,
        })
    }
}
