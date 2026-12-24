//! The prices' cache against a fake server: one request an hour at most,
//! over restarts too, none while they are off, and old prices when there is
//! no answer.

mod fake;

use fake::{Asked, Fake, Reply};
use online::ggg::{Endpoints, Ggg, check_contact};
use online::prices::{CHAOS, DIVINE, Prices};
use serde_json::{Value as J, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HOUR: i64 = 3600;
/// 20 minutes into an hour
const NOW: i64 = 500_000 * HOUR + 1200;

fn dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("prices-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// The hour asked for: a divine orb costs as many chaos orbs as the hour's
/// number says after 499,000
fn exchange(a: &Asked) -> Reply {
    let hour: i64 = a.line.rsplit('/').next().unwrap().parse().unwrap();
    let price = hour / HOUR - 499_000;
    let body = json!({
        "next_change_id": hour + HOUR,
        "markets": [{
            "league": "Made Up",
            "market_id": format!("{CHAOS}|{DIVINE}"),
            "market_pair": [CHAOS, DIVINE],
            "volume_traded": { CHAOS: 100 * price, DIVINE: 100 },
            "lowest_stock": { CHAOS: 1, DIVINE: 1 },
            "highest_stock": { CHAOS: 1, DIVINE: 1 },
            "lowest_ratio": { CHAOS: price, DIVINE: 1 },
            "highest_ratio": { CHAOS: price, DIVINE: 1 },
        }],
    });
    (200, String::new(), body.to_string())
}

fn on(p: &mut Prices, port: u16) {
    let ggg = Ggg::new(Endpoints::fake(port), "me@example.org", None).unwrap();
    p.set(Some(Arc::new(ggg)));
}

fn answer(p: &mut Prices, now: i64) -> J {
    p.answer(None, None, 10, now).unwrap()
}

/// The answer once no request is under way
fn settled(p: &mut Prices, now: i64) -> J {
    let end = Instant::now() + Duration::from_secs(20);
    p.want(now);
    while p.fetching() {
        assert!(Instant::now() < end, "no answer");
        p.poll(now);
        std::thread::sleep(Duration::from_millis(5));
    }
    answer(p, now)
}

#[test]
fn nothing_is_asked_while_off() {
    let f = Fake::new(exchange);
    let d = dir("off");
    let mut p = Prices::new(&d);
    p.want(NOW);
    assert!(!p.fetching());
    let e = p.answer(None, None, 10, NOW).unwrap_err();
    assert!(e.contains("online.prices"), "{e}");
    on(&mut p, f.port);
    p.set(None);
    p.want(NOW);
    assert!(p.answer(None, None, 10, NOW).is_err());
    assert!(f.asked().is_empty());
    assert!(!d.exists());
}

#[test]
fn one_request_an_hour_over_restarts() {
    let f = Fake::new(exchange);
    let d = dir("hourly");
    let mut p = Prices::new(&d);
    on(&mut p, f.port);
    // Nothing yet, and being asked for
    let a = answer(&mut p, NOW);
    assert_eq!((&a["fetching"], &a["rates"]), (&json!(true), &json!([])));
    let a = settled(&mut p, NOW);
    assert_eq!(a["league"], "Made Up", "{a}");
    assert_eq!(a["chaos_per_divine"], 999.0);
    assert_eq!((&a["age"], &a["stale"]), (&json!("20 min"), &json!(false)));
    assert_eq!(a["rates"][0]["name"], "Divine Orb");
    let asked = f.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].line,
        format!("GET /api/currency-exchange/{}", 499_999 * HOUR)
    );
    let agent = asked[0].header("user-agent").unwrap();
    assert!(agent.ends_with("(contact: me@example.org)"), "{agent}");

    // The same hour, by a host started again too
    settled(&mut p, NOW + 600);
    let mut p = Prices::new(&d);
    on(&mut p, f.port);
    assert_eq!(settled(&mut p, NOW + 900)["chaos_per_divine"], 999.0);
    assert_eq!(f.asked().len(), 1);

    // The next one
    let a = settled(&mut p, NOW + HOUR);
    assert_eq!(
        (f.asked().len(), &a["chaos_per_divine"]),
        (2, &json!(1000.0))
    );

    // Days later the old hours go
    settled(&mut p, NOW + 48 * HOUR);
    let mut files: Vec<String> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(
        files,
        [format!("{}.json", 500_047 * HOUR), "state.json".into()]
    );
}

#[test]
fn an_error_is_not_asked_again_in_the_hour() {
    let f = Fake::new(|_| (403, String::new(), "{}".into()));
    let d = dir("refused");
    let mut p = Prices::new(&d);
    on(&mut p, f.port);
    let a = settled(&mut p, NOW);
    assert_eq!(a["error"], "GGG's server answered 403");
    // Nor by turning it off and on, or a host started again
    p.set(None);
    on(&mut p, f.port);
    settled(&mut p, NOW + 60);
    let mut p = Prices::new(&d);
    on(&mut p, f.port);
    settled(&mut p, NOW + 1800);
    assert_eq!(f.asked().len(), 1);
    settled(&mut p, NOW + HOUR);
    assert_eq!(f.asked().len(), 2);
}

#[test]
fn an_answer_that_is_none_changes_nothing() {
    let first = std::sync::atomic::AtomicBool::new(true);
    let f = Fake::new(move |a| {
        if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
            exchange(a)
        } else {
            (200, String::new(), "<html>later</html>".into())
        }
    });
    let mut p = Prices::new(dir("none"));
    on(&mut p, f.port);
    settled(&mut p, NOW);
    let a = settled(&mut p, NOW + HOUR);
    assert!(
        a["error"].as_str().unwrap().contains("can't be read"),
        "{a}"
    );
    assert_eq!(a["chaos_per_divine"], 999.0);
}

#[test]
fn offline_the_prices_kept_are_shown_with_their_age() {
    let f = Fake::new(exchange);
    let d = dir("offline");
    let mut p = Prices::new(&d);
    on(&mut p, f.port);
    settled(&mut p, NOW);
    // A port nobody listens on
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = gone.local_addr().unwrap().port();
    drop(gone);
    let mut p = Prices::new(&d);
    on(&mut p, port);
    let a = settled(&mut p, NOW + 30 * HOUR);
    assert_eq!(a["chaos_per_divine"], 999.0);
    assert_eq!((&a["age"], &a["stale"]), (&json!("1 d 6 h"), &json!(true)));
    let e = a["error"].as_str().unwrap();
    assert!(e.contains("can't be reached"), "{e}");
    // Not tried again at once, then sooner than in an hour
    assert!(!p.fetching());
    p.want(NOW + 30 * HOUR + 30);
    assert!(!p.fetching());
}

#[test]
fn names_and_leagues_are_found_or_told() {
    let f = Fake::new(exchange);
    let mut p = Prices::new(dir("names"));
    on(&mut p, f.port);
    settled(&mut p, NOW);
    let names = ["divine".to_string(), "Headhunter".to_string()];
    let a = p.answer(Some("made up"), Some(&names), 10, NOW).unwrap();
    assert_eq!(a["rates"].as_array().unwrap().len(), 1);
    assert_eq!(a["not_traded"], json!(["headhunter"]));
    let e = p.answer(Some("Nowhere"), None, 10, NOW).unwrap_err();
    assert!(e.contains("Made Up"), "{e}");
}

#[test]
fn a_contact_fits_a_header() {
    assert_eq!(check_contact(" me@example.org "), Ok("me@example.org"));
    for bad in ["", " ", "a b", "a\r\nCookie: x", "(x)", "é@example.org"] {
        assert!(check_contact(bad).is_err(), "{bad:?}");
    }
}
