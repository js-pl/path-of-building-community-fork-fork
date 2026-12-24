//! What the host asks GGG for: nothing until the user turns it on, then
//! the same prices for the UI and an agent, from a fake server.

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

#[test]
fn prices_for_the_ui_and_an_agent() {
    let dir = temp("prices");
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
    let mut ui = Ui { h, out };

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
    let ggg = Ggg::new(Endpoints::fake(f.port), "me@example.org").unwrap();
    ui.h.set_prices_source(Arc::new(ggg));

    // Asked for once wanted, and told when they came
    let r = ui.host("prices", json!({}));
    assert_eq!(r["ok"]["fetching"], true, "{r}");
    let end = Instant::now() + Duration::from_secs(20);
    let event = loop {
        assert!(Instant::now() < end, "no event");
        ui.h.poll_prices();
        match ui.out.recv_timeout(Duration::from_millis(10)) {
            Ok(Out::Text(t)) => break serde_json::from_str::<J>(&t).unwrap(),
            _ => continue,
        }
    };
    assert_eq!(event, json!({ "event": "prices" }));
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
