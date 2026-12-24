//! A made-up GGG on this machine: answers as a test tells it to and keeps
//! what it was asked. Tests never contact the real one.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// A request as it came
#[derive(Clone, Debug)]
pub struct Asked {
    /// `GET /path?query`
    pub line: String,
    /// With names in lower case
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Asked {
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(k, _)| k == name);
        found.next().map(|(_, v)| v.as_str())
    }
}

/// Status, more headers (each with its line end) and body
pub type Reply = (u16, String, String);

pub struct Fake {
    pub port: u16,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Fake {
    pub fn new(answer: impl Fn(&Asked) -> Reply + Send + 'static) -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(s) = s else { continue };
                let mut r = BufReader::new(s);
                let mut lines = Vec::new();
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    lines.push(line.trim().to_string());
                }
                let Some(first) = lines.first() else { continue };
                let mut a = Asked {
                    line: first.trim_end_matches(" HTTP/1.1").to_string(),
                    headers: lines[1..]
                        .iter()
                        .filter_map(|l| l.split_once(':'))
                        .map(|(k, v)| (k.to_lowercase(), v.trim().to_string()))
                        .collect(),
                    body: String::new(),
                };
                let n = a.header("content-length").and_then(|n| n.parse().ok());
                let mut body = vec![0; n.unwrap_or(0)];
                if r.read_exact(&mut body).is_err() {
                    continue;
                }
                a.body = String::from_utf8_lossy(&body).into_owned();
                log.lock().unwrap().push(a.clone());
                let (status, headers, body) = answer(&a);
                let _ = write!(
                    r.get_mut(),
                    "HTTP/1.1 {status} x\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Fake { port, asked }
    }

    /// What it was asked so far
    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }
}
