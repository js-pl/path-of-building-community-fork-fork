//! The login and the characters against a fake GGG on this machine

mod fake;

use fake::{Asked, Fake, Reply};
use online::ggg::{Endpoints, Ggg, check_client_id};
use online::login::Login;
use serde_json::{Value as J, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

const ACCESS: &str = "made-up-access";
const REFRESH: &str = "made-up-refresh";

fn ggg(a: &Asked) -> Reply {
    let none = String::new;
    let path = a.line.split(' ').nth(1).unwrap();
    if a.line == "POST /oauth/token" {
        let given = json!({
            "access_token": ACCESS,
            "expires_in": 36000,
            "token_type": "bearer",
            "scope": "account:profile account:characters",
            "username": "Nobody",
            "refresh_token": REFRESH,
        });
        return (200, none(), given.to_string());
    }
    if a.header("authorization") != Some(&format!("Bearer {ACCESS}")) {
        return (401, none(), "{}".into());
    }
    let body = match path {
        "/api/character" => json!({ "characters": [
            { "id": "1", "name": "MadeUp", "realm": "pc", "class": "Witch", "league": "Standard", "level": 90, "experience": 1 },
            { "id": "2", "name": "Zoë/..", "realm": "pc", "class": "Duelist", "level": 2, "experience": 1 },
        ] }),
        "/api/character/MadeUp" => json!({ "character": { "name": "MadeUp", "equipment": [] } }),
        "/api/character/Zo%C3%AB%2F.." => json!({ "character": null }),
        _ => return (404, none(), "{}".into()),
    };
    (200, none(), body.to_string())
}

fn login(f: &Fake) -> Login {
    let g = Ggg::new(Endpoints::fake(f.port), "me@example.org", Some("made-up")).unwrap();
    let mut l = Login::default();
    l.set(Some(Arc::new(g)));
    l
}

/// The query of the address the user is sent to
fn query(url: &str) -> HashMap<String, String> {
    let q = url.split_once('?').unwrap().1;
    q.split('&')
        .map(|kv| kv.split_once('=').unwrap())
        .map(|(k, v)| {
            let v = v
                .replace("%3A", ":")
                .replace("%2F", "/")
                .replace("%20", " ");
            (k.to_string(), v)
        })
        .collect()
}

/// The browser on its way back: the status and the page
fn back(redirect: &str, query: &str) -> (u16, String) {
    let at = redirect.strip_prefix("http://").unwrap();
    let (host, path) = at.split_once('/').unwrap();
    let mut s = TcpStream::connect(host).unwrap();
    write!(s, "GET /{path}?{query} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    (out.split(' ').nth(1).unwrap().parse().unwrap(), out)
}

fn settled(l: &Login) -> J {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let s = l.state(online::now());
        if s["pending"] == false {
            return s;
        }
        assert!(Instant::now() < end, "{s}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn logged_in(l: &Login) -> J {
    let q = query(&l.start().unwrap());
    let (status, _) = back(
        &q["redirect_uri"],
        &format!("code=abc&state={}", q["state"]),
    );
    assert_eq!(status, 200);
    settled(l)
}

#[test]
fn a_login_and_a_character() {
    let f = Fake::new(ggg);
    let l = login(&f);
    assert!(l.characters(0).is_err());
    let url = l.start().unwrap();
    assert!(url.starts_with(&format!("http://127.0.0.1:{}/oauth/authorize?", f.port)));
    // Asked again, it is the same login
    assert_eq!(l.start().unwrap(), url);
    let q = query(&url);
    assert_eq!(q["client_id"], "made-up");
    assert_eq!(q["scope"], "account:profile account:characters");
    assert_eq!(q["code_challenge_method"], "S256");
    assert!(q["redirect_uri"].starts_with("http://127.0.0.1:"));

    // Another page's guess changes nothing
    let (status, page) = back(&q["redirect_uri"], "code=evil&state=guess");
    assert_eq!(status, 400);
    assert!(!page.contains("guess"), "{page}");
    assert_eq!(l.state(0)["pending"], true);
    assert!(f.asked().is_empty());

    let (status, page) = back(
        &q["redirect_uri"],
        &format!("code=abc&state={}", q["state"]),
    );
    assert_eq!(status, 200);
    assert!(page.contains("no-store") && !page.contains("abc"), "{page}");
    let s = settled(&l);
    assert_eq!(
        (&s["loggedIn"], &s["account"]),
        (&json!(true), &json!("Nobody"))
    );
    assert!(!s.to_string().contains("made-up"), "{s}");
    assert!(l.take_news());

    // The code went out once, with the verifier of the challenge
    let asked = f.asked();
    assert_eq!(asked.len(), 1);
    let form = query(&format!("?{}", asked[0].body));
    assert_eq!(form["code"], "abc");
    assert_eq!(form["redirect_uri"], q["redirect_uri"]);
    assert_eq!(form["grant_type"], "authorization_code");
    assert!(!form.contains_key("client_secret"));
    let hash = ring::digest::digest(&ring::digest::SHA256, form["code_verifier"].as_bytes());
    assert_eq!(q["code_challenge"].len(), 43);
    assert_eq!(hash.as_ref()[0] >> 2, sextet(&q["code_challenge"]));
    let agent = asked[0].header("user-agent").unwrap();
    assert!(agent.starts_with("OAuth made-up/"), "{agent}");
    assert!(agent.contains("(contact: me@example.org)"), "{agent}");
    // The way back is closed
    let host = q["redirect_uri"].trim_start_matches("http://");
    let host = host.trim_end_matches("/callback").to_string();
    assert!(TcpStream::connect(host).is_err());

    // Only a character of the list is asked for
    assert!(l.character("MadeUp", 0).is_err());
    let list = l.characters(0).unwrap().recv().unwrap().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!((list[0].class.as_str(), list[0].level), ("Witch", 90));
    assert!(l.character("../stash", 0).is_err());
    let c = l.character("MadeUp", 0).unwrap().recv().unwrap().unwrap();
    let c: J = serde_json::from_str(&c).unwrap();
    assert_eq!(c, json!({ "name": "MadeUp", "equipment": [] }));
    let e = l.character("Zoë/..", 0).unwrap().recv().unwrap();
    assert!(e.unwrap_err().contains("no character"));
    assert_eq!(f.asked().len(), 4);

    l.log_out();
    assert_eq!(l.state(0)["loggedIn"], false);
    assert!(l.characters(0).is_err());
    assert!(l.character("MadeUp", 0).is_err());
    assert_eq!(f.asked().len(), 4);
}

/// The first six bits a base64url text stands for
fn sextet(s: &str) -> u8 {
    match s.as_bytes()[0] {
        c @ b'A'..=b'Z' => c - b'A',
        c @ b'a'..=b'z' => c - b'a' + 26,
        c @ b'0'..=b'9' => c - b'0' + 52,
        b'-' => 62,
        _ => 63,
    }
}

#[test]
fn a_refusal_ends_the_login() {
    let f = Fake::new(ggg);
    let l = login(&f);
    let q = query(&l.start().unwrap());
    let refused = format!(
        "error=access_denied&error_description=x&state={}",
        q["state"]
    );
    back(&q["redirect_uri"], &refused);
    let s = settled(&l);
    assert_eq!(s["error"], "GGG gave no access: access_denied");
    assert_eq!(s["loggedIn"], false);
    assert!(f.asked().is_empty());
    // And another can begin, with a state of its own
    assert_ne!(query(&l.start().unwrap())["state"], q["state"]);
}

#[test]
fn a_code_ggg_does_not_take() {
    let f = Fake::new(|_| {
        let e = json!({ "error": "invalid_grant", "error_description": "secret" });
        (400, String::new(), e.to_string())
    });
    let l = login(&f);
    let s = logged_in(&l);
    assert_eq!(s["error"], "GGG's server answered 400 (invalid_grant)");
    // Errors count against the user: not at once again
    assert!(l.start().unwrap_err().contains("wait"));
}

#[test]
fn an_answer_that_is_not_an_access() {
    let bad = [
        json!({}),
        json!({ "access_token": "a\r\nb", "token_type": "bearer" }),
        json!({ "access_token": "a", "token_type": "mac" }),
        json!({ "access_token": "a", "token_type": "bearer", "scope": "account:profile" }),
    ];
    for b in bad {
        let text = b.to_string();
        let f = Fake::new(move |_| (200, String::new(), text.clone()));
        let s = logged_in(&login(&f));
        assert_eq!(s["loggedIn"], false, "{b}");
        assert!(s["error"].is_string(), "{b}");
    }
}

#[test]
fn an_access_that_ends_is_forgotten() {
    // It runs out
    let f = Fake::new(ggg);
    let l = login(&f);
    assert_eq!(logged_in(&l)["loggedIn"], true);
    let later = online::now() + 36000;
    assert!(l.characters(later).is_err());
    assert_eq!(l.state(0)["loggedIn"], false);
    assert_eq!(f.asked().len(), 1);

    // GGG refuses it
    let f = Fake::new(|a| match a.line.as_str() {
        "POST /oauth/token" => ggg(a),
        _ => (401, String::new(), "{}".into()),
    });
    let l = login(&f);
    logged_in(&l);
    assert!(l.characters(0).unwrap().recv().unwrap().is_err());
    let s = l.state(0);
    assert_eq!(s["loggedIn"], false);
    assert!(s["error"].as_str().unwrap().contains("log in again"), "{s}");
}

#[test]
fn logging_out_ends_a_login_under_way() {
    let f = Fake::new(ggg);
    let mut l = login(&f);
    let q = query(&l.start().unwrap());
    l.log_out();
    std::thread::sleep(Duration::from_millis(200));
    let at = q["redirect_uri"].trim_start_matches("http://");
    assert!(TcpStream::connect(at.trim_end_matches("/callback")).is_err());
    assert_eq!(l.state(0)["pending"], false);
    // So does turning it off, or another application
    logged_in(&l);
    l.set(None);
    assert_eq!(l.state(0)["loggedIn"], false);
    assert!(l.start().unwrap_err().contains("client id"));
}

#[test]
fn a_client_id_is_the_users_own() {
    assert_eq!(check_client_id(" my-app "), Ok("my-app"));
    for bad in ["", "pob", "PoB", "a b", "a\r\nb", "a/b", "a(b"] {
        assert!(check_client_id(bad).is_err(), "{bad:?}");
    }
    // Without one there is no login
    let mut l = Login::default();
    let g = Ggg::new(Endpoints::fake(1), "me@example.org", None).unwrap();
    l.set(Some(Arc::new(g)));
    assert_eq!(l.state(0)["available"], false);
    assert!(l.start().is_err());
}
