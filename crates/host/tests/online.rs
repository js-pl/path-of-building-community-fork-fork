//! What the host asks GGG for: nothing until the user turns it on, then
//! the same prices for the UI and an agent, and a login that only the UI
//! has, from a fake server.

#[path = "../../online/tests/fake/mod.rs"]
mod fake;

use agent::Grant;
use fake::{Fake, Reply};
use host::FsStore;
use host::control::Call;
use host::ui::{Host, Msg};
use host::ws::Out;
use online::ggg::{Endpoints, Ggg};
use online::prices::{CHAOS, DIVINE};
use serde_json::{Value as J, json};
use session::typed::TypedData;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

fn data() -> &'static TypedData {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../upstream/PathOfBuilding/src");
    Box::leak(Box::new(TypedData::from_source(&src).unwrap()))
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pob-online-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn exchange(a: &fake::Asked) -> Reply {
    let hour: i64 = a.line.rsplit('/').next().unwrap().parse().unwrap();
    let body = json!({
        "next_change_id": hour + 3600,
        "markets": [{
            "league": "Made Up",
            "market_id": "",
            "market_pair": [CHAOS, DIVINE],
            "volume_traded": { CHAOS: 15000, DIVINE: 100 },
            "lowest_ratio": { CHAOS: 140, DIVINE: 1 },
            "highest_ratio": { CHAOS: 160, DIVINE: 1 },
        }],
    });
    (200, String::new(), body.to_string())
}

struct Ui {
    h: Host<'static>,
    out: mpsc::Receiver<Out>,
}

impl Ui {
    fn next(&self) -> J {
        match self.out.recv_timeout(Duration::from_secs(20)).unwrap() {
            Out::Text(t) => serde_json::from_str(&t).unwrap(),
            _ => panic!("no text"),
        }
    }

    fn host(&mut self, what: &str, args: J) -> J {
        let text = json!({ "id": 1, "host": what, "args": args }).to_string();
        self.h.handle(Msg::Ui { client: 1, text });
        loop {
            let v = self.next();
            if v["id"] == 1 {
                return v;
            }
        }
    }

    /// The build shown, as saved
    fn xml(&mut self) -> String {
        let text = json!({ "id": 3, "req": { "cmd": "saveXml" } }).to_string();
        self.h.handle(Msg::Ui { client: 1, text });
        let r = self.polled(|v| v["id"] == 3);
        r["ok"]["xml"].as_str().unwrap().to_string()
    }

    /// A request GGG answers: its answer once polled
    fn later(&mut self, what: &str, args: J) -> J {
        let text = json!({ "id": 2, "host": what, "args": args }).to_string();
        self.h.handle(Msg::Ui { client: 1, text });
        self.polled(|v| v["id"] == 2)
    }

    /// The next message like this, polling as the host's loop does
    fn polled(&mut self, is: impl Fn(&J) -> bool) -> J {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < end, "no such message");
            self.h.poll_prices();
            self.h.poll_login();
            if let Ok(Out::Text(t)) = self.out.recv_timeout(Duration::from_millis(10)) {
                let v = serde_json::from_str(&t).unwrap();
                if is(&v) {
                    return v;
                }
            }
        }
    }

    fn agent(&mut self, req: J) -> J {
        let (tx, rx) = mpsc::channel();
        self.h.handle(Msg::Agent(Call {
            grant: Grant::new("claude", "claude-1").with_build("RF"),
            line: req.to_string(),
            progress: false,
            cancel: Default::default(),
            reply: tx,
        }));
        serde_json::from_str(&rx.recv().unwrap()).unwrap()
    }
}

/// A host on a build of its own, with a page open
fn host(name: &str) -> (Ui, PathBuf) {
    let dir = temp(name);
    let builds = dir.join("builds");
    std::fs::create_dir_all(builds.join("RF")).unwrap();
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus/generated/gen-0003.xml"),
        builds.join("RF/build.xml"),
    )
    .unwrap();
    let mut h = Host::new(data(), FsStore::new(&builds, None));
    h.default_build = Some("RF".into());
    h.settings = Some(dir.join("settings.json"));
    h.set_prices_dir(dir.join("prices"));
    let (tx, out) = mpsc::channel();
    h.handle(Msg::Open { client: 1, out: tx });
    (Ui { h, out }, dir)
}

#[test]
fn prices_for_the_ui_and_an_agent() {
    let (mut ui, dir) = host("prices");

    // Off, and not on without a contact
    assert_eq!(ui.host("prices", json!({}))["ok"], json!({ "on": false }));
    let r = ui.agent(json!({ "verb": "prices" }));
    assert!(r["error"].as_str().unwrap().contains("are off"), "{r}");
    let r = ui.host("setSettings", json!({ "prices": true }));
    assert!(r["error"].as_str().unwrap().contains("contact"), "{r}");
    assert_eq!(ui.host("settings", json!({}))["ok"]["prices"], false);
    // On the settings alone nothing is asked for; the fake server takes
    // GGG's place before anything is
    let set = json!({ "prices": true, "contact": "me@example.org" });
    let r = ui.host("setSettings", set);
    assert_eq!(r["ok"]["contact"], "me@example.org", "{r}");
    let f = Fake::new(exchange);
    let ggg = Ggg::new(Endpoints::fake(f.port), "me@example.org", None).unwrap();
    ui.h.ask_at(Some(Arc::new(ggg)), true);

    // Asked for once wanted, and told when they came
    let r = ui.host("prices", json!({}));
    assert_eq!(r["ok"]["fetching"], true, "{r}");
    ui.polled(|v| *v == json!({ "event": "prices" }));
    let r = ui.host("prices", json!({ "league": "Made Up" }));
    assert_eq!(r["ok"]["chaos_per_divine"], 150.0, "{r}");
    let r = ui.agent(json!({ "verb": "prices", "names": ["Divine Orb", "Mageblood"] }));
    assert_eq!(r["ok"]["rates"][0]["chaos"], 150.0, "{r}");
    assert_eq!(r["ok"]["not_traded"], json!(["mageblood"]));
    // Never who asks
    assert!(!r.to_string().contains("example.org"), "{r}");
    let r = ui.agent(json!({ "verb": "prices", "names": "Divine Orb" }));
    assert!(r["error"].is_string(), "{r}");
    assert_eq!(f.asked().len(), 1);

    // Turned off
    let r = ui.host("setSettings", json!({ "prices": false }));
    assert!(r.get("error").is_none(), "{r}");
    assert_eq!(ui.host("prices", json!({}))["ok"], json!({ "on": false }));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_login_only_the_ui_has() {
    const ACCESS: &str = "made-up-access";
    let (mut ui, dir) = host("login");
    // No client id, no login; and it takes a contact
    let r = ui.host("loginState", json!({}));
    assert_eq!(r["ok"]["available"], false, "{r}");
    let r = ui.host("login", json!({}));
    assert!(r["error"].as_str().unwrap().contains("client id"), "{r}");
    let r = ui.host("setSettings", json!({ "clientId": "made-up" }));
    assert!(r["error"].as_str().unwrap().contains("contact"), "{r}");
    let set = json!({ "clientId": "made-up", "contact": "me@example.org" });
    let r = ui.host("setSettings", set);
    assert_eq!(r["ok"]["clientId"], "made-up", "{r}");
    let r = ui.host("loginState", json!({}));
    assert_eq!(r["ok"]["available"], true, "{r}");

    let f = Fake::new(|a| {
        let body = match a.line.as_str() {
            "POST /oauth/token" => json!({ "access_token": ACCESS, "token_type": "bearer" }),
            "GET /api/character" => json!({ "characters": [{ "name": "MadeUp" }] }),
            _ => json!({ "character": { "name": "MadeUp", "class": "Witch", "level": 12,
                "equipment": [
                    { "id": "a", "inventoryId": "Ring", "frameType": 2, "name": "Made Up Loop",
                      "typeLine": "Ruby Ring", "ilvl": 5, "explicitMods": ["+20 to maximum Life"] },
                    { "id": "b", "inventoryId": "Helm", "frameType": 0, "name": "",
                      "typeLine": "No Such Hat", "ilvl": 5 },
                ],
                "passives": { "hashes": [] } } }),
        };
        (200, String::new(), body.to_string())
    });
    let ggg = Ggg::new(Endpoints::fake(f.port), "me@example.org", Some("made-up")).unwrap();
    ui.h.ask_at(Some(Arc::new(ggg)), false);
    let r = ui.later("characters", json!({}));
    assert_eq!(r["error"], "not logged in");

    // The browser logs in and comes back
    let r = ui.host("login", json!({}));
    let url = r["ok"]["url"].as_str().unwrap().to_string();
    let of = |k: &str| {
        let q = url.split_once(&format!("{k}=")).unwrap().1;
        q.split('&').next().unwrap().to_string()
    };
    let redirect = of("redirect_uri").replace("%3A", ":").replace("%2F", "/");
    let at = redirect.trim_start_matches("http://");
    let at = at.trim_end_matches("/callback");
    let mut s = std::net::TcpStream::connect(at).unwrap();
    let state = of("&state");
    std::io::Write::write_all(
        &mut s,
        format!("GET /callback?code=abc&state={state} HTTP/1.1\r\nHost: {at}\r\n\r\n").as_bytes(),
    )
    .unwrap();
    let mut page = String::new();
    std::io::Read::read_to_string(&mut s, &mut page).unwrap();
    assert!(page.contains("Logged in"), "{page}");
    ui.polled(|v| *v == json!({ "event": "login" }));
    let r = ui.host("loginState", json!({}));
    assert_eq!(r["ok"]["loggedIn"], true, "{r}");

    let r = ui.later("characters", json!({}));
    assert_eq!(r["ok"]["characters"][0]["name"], "MadeUp", "{r}");
    // Fetched and imported into the build shown, with the options given
    let before = ui.xml();
    let options = json!({ "tree": false, "items": false });
    let r = ui.later(
        "importCharacter",
        json!({ "name": "MadeUp", "options": options }),
    );
    assert!(
        r["error"].as_str().unwrap().contains("nothing to import"),
        "{r}"
    );
    assert_eq!(ui.xml(), before);
    // `new` isn't one of them
    let options = json!({ "tree": false, "new": true });
    let r = ui.later(
        "importCharacter",
        json!({ "name": "MadeUp", "options": options }),
    );
    assert_eq!(r["ok"]["skipped"], json!(["No Such Hat"]), "{r}");
    assert!(ui.xml().contains("Made Up Loop"));
    assert_eq!(f.asked().last().unwrap().line, "GET /api/character/MadeUp");
    let r = ui.later("importCharacter", json!({ "name": "Other" }));
    assert!(r["error"].as_str().unwrap().contains("no character"), "{r}");

    // No verb for it, and the token is in no file
    for verb in ["login", "loginState", "characters", "importCharacter"] {
        let r = ui.agent(json!({ "verb": verb }));
        assert!(r["error"].as_str().unwrap().contains("no verb"), "{r}");
    }
    no_file_has(&dir, ACCESS);

    // Logged out, nothing more is asked for
    ui.host("logOut", json!({}));
    let r = ui.host("loginState", json!({}));
    assert_eq!(r["ok"]["loggedIn"], false, "{r}");
    let n = f.asked().len();
    assert!(ui.later("characters", json!({}))["error"].is_string());
    assert_eq!(f.asked().len(), n);
    let _ = std::fs::remove_dir_all(&dir);
}

fn no_file_has(dir: &std::path::Path, text: &str) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            no_file_has(&p, text);
        } else {
            let b = std::fs::read(&p).unwrap();
            assert!(!String::from_utf8_lossy(&b).contains(text), "{p:?}");
        }
    }
}
