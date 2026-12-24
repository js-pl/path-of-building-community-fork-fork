//! Currency prices from GGG's public Currency Exchange API: what the
//! game's exchange traded in each past hour, per league and pair of
//! currencies. Nothing about the current hour, and nothing about ordinary
//! items, which aren't traded there.
//!
//! [`Prices`] keeps the hours it fetched in a directory, asks for a new one
//! at most once an hour, only when someone wants to see prices, on a thread
//! of its own, and works from what it has when it can't. [`rates`] makes
//! prices of the hours.

use crate::ggg::{Endpoints, Ggg, Refusal};
use serde::{Deserialize, Serialize};
use serde_json::{Value as J, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, mpsc};

pub const CHAOS: &str = "Metadata/Items/Currency/CurrencyRerollRare";
pub const DIVINE: &str = "Metadata/Items/Currency/CurrencyModValues";

const HOUR: i64 = 3600;
/// How long after an hour ended it is asked for, as this machine's clock
/// may be a little ahead
const SETTLE: i64 = 120;
/// How far back from the newest hour kept prices may reach, in hours
const KEPT: i64 = 24;
/// Fewer trades than this make a price thin: a few people's, or one's
/// attempt to move it
pub const THIN: u64 = 20;
/// Leagues and markets in an hour are in the hundreds and thousands; more
/// is no answer of this API
const MAX_MARKETS: usize = 100_000;

/// The names upstream has for the exchange's item ids
static NAMES: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    include_str!(concat!(env!("OUT_DIR"), "/currency_names.tsv"))
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .collect()
});

/// The name of an item id, and whether it is one: an id without a name is
/// shown by its last part
pub fn name(id: &str) -> (&str, bool) {
    match NAMES.get(id) {
        Some(n) => (n, true),
        None => (id.rsplit('/').next().unwrap_or(id), false),
    }
}

/// What a pair traded in an hour: an item against chaos or divine orbs
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Traded {
    item: String,
    /// Whether against divine orbs rather than chaos orbs
    divine: bool,
    /// How many of the item, and how many orbs
    items: u64,
    orbs: u64,
    /// The lowest and highest price in the hour, if given
    range: Option<(f64, f64)>,
}

/// An hour's trades by league, only those with a price in them
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    /// When it began
    hour: i64,
    leagues: BTreeMap<String, Vec<Traded>>,
}

/// Whether a league is one of GGG's, not a private one, whose name a player
/// wrote (`... (PL12345)`): those stay out, for an agent reads the names
fn is_public(league: &str) -> bool {
    let private = league
        .strip_suffix(')')
        .and_then(|l| l.rsplit_once("(PL"))
        .is_some_and(|(_, n)| n.bytes().all(|b| b.is_ascii_digit()));
    let plain = |c: char| c.is_ascii_alphanumeric() || " -'._".contains(c);
    !private && (1..=60).contains(&league.len()) && league.chars().all(plain)
}

fn is_id(id: &str) -> bool {
    id.starts_with("Metadata/")
        && id.len() <= 200
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
}

/// An answer's hour: `None` when the API has no such hour yet
pub fn read_hour(hour: i64, body: &[u8]) -> Result<Option<Hour>, String> {
    #[derive(Deserialize)]
    struct Digest {
        next_change_id: i64,
        markets: Vec<Market>,
    }
    #[derive(Deserialize)]
    struct Market {
        league: String,
        market_pair: Vec<String>,
        #[serde(default)]
        volume_traded: HashMap<String, u64>,
        #[serde(default)]
        lowest_ratio: HashMap<String, u64>,
        #[serde(default)]
        highest_ratio: HashMap<String, u64>,
    }
    let d: Digest =
        serde_json::from_slice(body).map_err(|e| format!("not the exchange's answer: {e}"))?;
    if d.next_change_id <= hour {
        return Ok(None);
    }
    if d.markets.len() > MAX_MARKETS {
        return Err("not the exchange's answer: too many markets".into());
    }
    let mut out = Hour {
        hour,
        leagues: BTreeMap::new(),
    };
    for m in d.markets {
        let [a, b] = m.market_pair.as_slice() else {
            continue;
        };
        // Divine orbs are priced in chaos orbs, everything else in either
        let (item, orb) = match (a.as_str(), b.as_str()) {
            (CHAOS, x) | (x, CHAOS) => (x, CHAOS),
            (DIVINE, x) | (x, DIVINE) => (x, DIVINE),
            _ => continue,
        };
        let of = |v: &HashMap<String, u64>, k: &str| v.get(k).copied().unwrap_or(0);
        let (items, orbs) = (of(&m.volume_traded, item), of(&m.volume_traded, orb));
        if items == 0 || orbs == 0 || item == orb || !is_id(item) || !is_public(&m.league) {
            continue;
        }
        let ratio = |v| match (of(v, item), of(v, orb)) {
            (0, _) | (_, 0) => None,
            (i, o) => Some(o as f64 / i as f64),
        };
        let range = ratio(&m.lowest_ratio)
            .zip(ratio(&m.highest_ratio))
            .map(|(x, y)| (x.min(y), x.max(y)));
        out.leagues.entry(m.league).or_default().push(Traded {
            item: item.into(),
            divine: orb == DIVINE,
            items,
            orbs,
            range,
        });
    }
    Ok(Some(out))
}

/// An item's price in a league
#[derive(Clone, Debug, PartialEq)]
pub struct Rate {
    pub item: String,
    /// `None` where nothing says what a divine orb costs
    pub chaos: Option<f64>,
    pub divine: Option<f64>,
    /// The lowest and highest price traded at, in chaos orbs
    pub range: Option<(f64, f64)>,
    /// How many of the item were traded in the hours used
    pub traded: u64,
    /// At most this many trades: each has one of both sides at least
    pub trades: u64,
    /// How many hours the price is of: the newest alone, unless thin
    pub hours: usize,
}

impl Rate {
    /// Too few trades to rely on
    pub fn thin(&self) -> bool {
        self.trades < THIN
    }

    /// What was traded, in chaos orbs
    fn worth(&self) -> f64 {
        self.chaos.unwrap_or(0.0) * self.traded as f64
    }
}

/// The trades of one item in the newest hours, as many as it takes for
/// the price not to be thin
#[derive(Default)]
struct Sum<'a> {
    of: Vec<&'a Traded>,
    trades: u64,
    hours: usize,
}

/// The prices in a league, the most traded first: each the volume-weighted
/// average of the newest hour (all orbs paid over all items bought), so one
/// odd trade counts for no more than its size, with older hours added only
/// while it is thin
pub fn rates<'a>(hours: impl Iterator<Item = &'a Hour>, league: &str) -> Vec<Rate> {
    let mut sums: BTreeMap<&str, Sum> = BTreeMap::new();
    for h in hours {
        let mut now: BTreeMap<&str, Vec<&Traded>> = BTreeMap::new();
        for t in h.leagues.get(league).into_iter().flatten() {
            now.entry(&t.item).or_default().push(t);
        }
        for (item, of) in now {
            let s = sums.entry(item).or_default();
            if s.trades >= THIN {
                continue;
            }
            let trades = of
                .iter()
                .fold(0u64, |n, t| n.saturating_add(t.items.min(t.orbs)));
            s.trades = s.trades.saturating_add(trades);
            s.hours += 1;
            s.of.extend(of);
        }
    }
    let of = |s: &Sum, divine: bool| {
        s.of.iter()
            .filter(|t| t.divine == divine)
            .fold((0.0, 0.0), |(i, o), t| {
                (i + t.items as f64, o + t.orbs as f64)
            })
    };
    // Chaos orbs per divine orb
    let per_divine = sums.get(DIVINE).map(|s| {
        let (items, orbs) = of(s, false);
        orbs / items
    });
    let mut out: Vec<Rate> = sums
        .iter()
        .map(|(item, s)| {
            let (by_chaos, chaos) = of(s, false);
            let (by_divine, divine) = of(s, true);
            let (in_chaos, in_divine) = match per_divine {
                Some(d) => {
                    let c = (chaos + divine * d) / (by_chaos + by_divine);
                    (Some(c), Some(c / d))
                }
                // Each side on its own
                None => (
                    (by_chaos > 0.0).then(|| chaos / by_chaos),
                    (by_divine > 0.0).then(|| divine / by_divine),
                ),
            };
            let ranges = s.of.iter().filter_map(|t| {
                let by = if t.divine { per_divine? } else { 1.0 };
                t.range.map(|(l, h)| (l * by, h * by))
            });
            Rate {
                item: item.to_string(),
                chaos: in_chaos,
                divine: in_divine,
                range: ranges.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))),
                traded: s.of.iter().fold(0, |n, t| n.saturating_add(t.items)),
                trades: s.trades,
                hours: s.hours,
            }
        })
        .collect();
    out.sort_by(|a, b| b.worth().total_cmp(&a.worth()));
    out
}

/// Four digits are more than an hour's trades say
fn round(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return 0.0;
    }
    let by = 10f64.powi(3 - v.abs().log10().floor() as i32);
    if by.is_finite() && by > 0.0 {
        // Dividing by a power of ten keeps the digits short
        if by >= 1.0 {
            (v * by).round() / by
        } else {
            let to = by.recip().round();
            (v / to).round() * to
        }
    } else {
        v
    }
}

fn rate_json(r: &Rate) -> J {
    let (name, named) = name(&r.item);
    let mut v = json!({
        "name": name,
        "chaos": r.chaos.map(round),
        "divine": r.divine.map(round),
        "traded": r.traded,
        "hours": r.hours,
        "thin": r.thin(),
    });
    if let Some((l, h)) = r.range {
        v["lowest"] = json!(round(l));
        v["highest"] = json!(round(h));
    }
    if !named {
        v["unnamed"] = json!(true);
    }
    v
}

/// `3 h 20 min`
fn age(seconds: i64) -> String {
    let min = seconds.max(0) / 60;
    match (min / 1440, min / 60 % 24, min % 60) {
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

/// What to do next, kept beside the hours so that a restart asks no sooner
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// No request before this
    next: i64,
    /// Requests without an answer in a row
    failed: u32,
    /// Why the last one gave nothing
    error: Option<String>,
}

type Got = Result<Option<Hour>, Refusal>;

/// The prices the host has: the hours kept, and the request that fetches
/// the next. Off until [`Prices::set`].
pub struct Prices {
    dir: PathBuf,
    ggg: Option<Arc<Ggg>>,
    /// Newest first
    hours: Vec<Hour>,
    state: State,
    running: Option<mpsc::Receiver<Got>>,
    /// A request ended since [`Prices::take_news`]
    news: bool,
}

const STATE: &str = "state.json";

impl Prices {
    /// The hours kept in `dir`, which need not exist
    pub fn new(dir: impl Into<PathBuf>) -> Prices {
        let dir = dir.into();
        let mut hours: Vec<Hour> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .filter_map(|e| hour_of(&e.ok()?.path()))
            .filter_map(|(h, p)| {
                let kept: Hour = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
                (kept.hour == h).then_some(kept)
            })
            .collect();
        hours.sort_by_key(|h| -h.hour);
        let state = std::fs::read(dir.join(STATE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut p = Prices {
            dir,
            ggg: None,
            hours,
            state,
            running: None,
            news: false,
        };
        p.prune();
        p
    }

    /// Turns the prices on, asked for by `ggg`, or off with `None`
    pub fn set(&mut self, ggg: Option<Arc<Ggg>>) {
        self.ggg = ggg;
        if self.ggg.is_none() {
            // What it brings is dropped
            self.running = None;
        }
    }

    pub fn on(&self) -> bool {
        self.ggg.is_some()
    }

    /// Whether a request is under way
    pub fn fetching(&self) -> bool {
        self.running.is_some()
    }

    /// Someone wants prices: asks for the newest hour if it isn't here and
    /// may be asked for. Answers at once.
    pub fn want(&mut self, now: i64) {
        let Some(ggg) = &self.ggg else { return };
        // The newest hour that is over
        let hour = (now - SETTLE).div_euclid(HOUR) * HOUR - HOUR;
        let have = self.hours.first().is_some_and(|h| h.hour >= hour);
        // One set by a clock that was wrong doesn't count
        let wait = self.state.next > now && self.state.next <= now + 25 * HOUR;
        if have || wait || self.running.is_some() {
            return;
        }
        // Noted first: a host that ends now asks no second time
        self.state.next = after(now);
        self.save_state();
        let (tx, rx) = mpsc::channel();
        let ggg = ggg.clone();
        std::thread::spawn(move || {
            let _ = tx.send(fetch(&ggg, hour));
        });
        self.running = Some(rx);
    }

    /// Whether a request ended since last asked, with prices or without
    pub fn take_news(&mut self) -> bool {
        std::mem::take(&mut self.news)
    }

    /// Takes the answer in, if it came
    pub fn poll(&mut self, now: i64) {
        let Some(rx) = &self.running else { return };
        let got = match rx.try_recv() {
            Ok(g) => g,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(Refusal::Failed("the request ended by itself".into())),
        };
        self.running = None;
        self.news = true;
        self.state.failed = match &got {
            Err(Refusal::Failed(_)) => self.state.failed + 1,
            _ => 0,
        };
        // GGG was asked for this hour: the next request is in the next one,
        // whatever it answered. Without an answer, as offline, it is tried
        // again sooner.
        self.state.next = match &got {
            Err(Refusal::Failed(_)) => now + (60i64 << (self.state.failed - 1).min(6)).min(HOUR),
            Err(Refusal::Wait(s)) => now + s,
            _ => after(now),
        };
        self.state.error = got.as_ref().err().map(|e| e.to_string());
        if let Ok(Some(hour)) = got {
            if let Err(e) = self.keep(&hour) {
                eprintln!("pob host: the prices are not kept: {e}");
            }
            self.hours.retain(|h| h.hour != hour.hour);
            self.hours.push(hour);
            self.hours.sort_by_key(|h| -h.hour);
            self.prune();
        }
        self.save_state();
    }

    fn keep(&self, hour: &Hour) -> std::io::Result<()> {
        let body = serde_json::to_vec(hour)?;
        self.write(&format!("{}.json", hour.hour), &body)
    }

    fn save_state(&self) {
        let body = serde_json::to_vec(&self.state).expect("a state serializes");
        if let Err(e) = self.write(STATE, &body) {
            eprintln!("pob host: {}: {e}", self.dir.display());
        }
    }

    /// Through a file beside it, so a crash leaves no half a file
    fn write(&self, name: &str, body: &[u8]) -> std::io::Result<()> {
        if self.dir.as_os_str().is_empty() {
            return Err(std::io::Error::other("no directory for the prices"));
        }
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join(format!("{name}.tmp"));
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, self.dir.join(name))
    }

    /// Drops the hours too old beside the newest, which stays however old
    /// it is
    fn prune(&mut self) {
        let Some(newest) = self.hours.first().map(|h| h.hour) else {
            return;
        };
        let old = |h: i64| h <= newest - KEPT * HOUR;
        for h in self.hours.iter().filter(|h| old(h.hour)) {
            let _ = std::fs::remove_file(self.dir.join(format!("{}.json", h.hour)));
        }
        self.hours.retain(|h| !old(h.hour));
    }

    /// The leagues with prices, the most traded in first
    pub fn leagues(&self) -> Vec<&str> {
        let mut n: BTreeMap<&str, usize> = BTreeMap::new();
        for h in &self.hours {
            for (l, t) in &h.leagues {
                *n.entry(l).or_default() += t.len();
            }
        }
        let mut l: Vec<(&str, usize)> = n.into_iter().collect();
        l.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        l.into_iter().map(|(l, _)| l).collect()
    }

    /// The prices of a league (default: the most traded in) as the host and
    /// the agents' verb `prices` give them, and asks for newer ones if
    /// there are any. `names`: only these, by name or a part of it.
    pub fn answer(
        &mut self,
        league: Option<&str>,
        names: Option<&[String]>,
        limit: usize,
        now: i64,
    ) -> Result<J, String> {
        if !self.on() {
            return Err("currency prices are off: the user turns them on in the web app's Options, or with `pob settings online.prices true` and `pob settings online.contact <address>`".into());
        }
        self.poll(now);
        self.want(now);
        let mut v = json!({
            "source": "GGG's Currency Exchange API: hourly history of the in-game exchange. It has no prices of ordinary items",
            "notice": crate::NOTICE,
            "fetching": self.fetching(),
            "error": self.state.error,
        });
        let Some(newest) = self.hours.first() else {
            v["rates"] = json!([]);
            v["leagues"] = json!([]);
            return Ok(v);
        };
        let leagues = self.leagues();
        let league = match league {
            Some(l) => *leagues
                .iter()
                .find(|x| x.eq_ignore_ascii_case(l))
                .ok_or_else(|| {
                    format!(
                        "no prices of a league {l:?}; there are: {}",
                        leagues.join(", ")
                    )
                })?,
            None => leagues.first().copied().unwrap_or_default(),
        };
        let all = rates(self.hours.iter(), league);
        let old = now - (newest.hour + HOUR);
        v["league"] = json!(league);
        v["leagues"] = json!(leagues);
        v["until"] = json!(newest.hour + HOUR);
        v["age"] = json!(age(old));
        // Two hours old is the newest there is just before the next
        v["stale"] = json!(old >= 2 * HOUR + SETTLE);
        let divine = all.iter().find(|r| r.item == DIVINE);
        v["chaos_per_divine"] = json!(divine.and_then(|r| r.chaos).map(round));
        let found: Vec<&Rate> = match names {
            None => all.iter().collect(),
            Some(names) => {
                let mut missing = Vec::new();
                let mut found: Vec<&Rate> = Vec::new();
                for n in names {
                    let n = n.trim().to_lowercase();
                    let is = |f: &dyn Fn(&str) -> bool| -> Vec<&Rate> {
                        let named = |r: &&Rate| f(&name(&r.item).0.to_lowercase());
                        all.iter().filter(named).collect()
                    };
                    let mut of = is(&|x| x == n);
                    if of.is_empty() && !n.is_empty() {
                        of = is(&|x| x.contains(&n));
                    }
                    if of.is_empty() {
                        missing.push(n);
                    }
                    for r in of {
                        if !found.iter().any(|f| f.item == r.item) {
                            found.push(r);
                        }
                    }
                }
                if !missing.is_empty() {
                    v["not_traded"] = json!(missing);
                }
                found
            }
        };
        let total = found.len();
        let shown: Vec<J> = found.into_iter().take(limit).map(rate_json).collect();
        if shown.len() < total {
            v["more"] = json!(total - shown.len());
        }
        v["rates"] = json!(shown);
        Ok(v)
    }
}

/// When the hour after `now`'s may be asked for
fn after(now: i64) -> i64 {
    ((now - SETTLE).div_euclid(HOUR) + 1) * HOUR + SETTLE
}

/// The hour a file of the directory is of
fn hour_of(path: &Path) -> Option<(i64, PathBuf)> {
    let name = path.file_name()?.to_str()?;
    let hour = name.strip_suffix(".json")?.parse().ok()?;
    Some((hour, path.to_path_buf()))
}

/// Asks for one hour and reads the answer
fn fetch(ggg: &Ggg, hour: i64) -> Got {
    let url = format!("{}/{hour}", ggg.endpoints.exchange);
    let a = ggg.get("currency-exchange", &url, &[])?;
    // An answer that can't be read is GGG's, so not asked for again soon
    read_hour(hour, &a.body).map_err(|e| {
        eprintln!("pob host: the prices: {e}");
        Refusal::Unread(e)
    })
}

/// Prices from the public API, for `contact`
pub fn source(contact: &str) -> Result<Arc<Ggg>, String> {
    Ggg::new(Endpoints::default(), contact).map(Arc::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up market: league, item, its orb, items and orbs traded
    fn market(
        league: &str,
        a: &str,
        b: &str,
        traded: (u64, u64),
        low: (u64, u64),
        high: (u64, u64),
    ) -> J {
        json!({
            "league": league,
            "market_id": format!("{a}|{b}"),
            "market_pair": [a, b],
            "volume_traded": { a: traded.0, b: traded.1 },
            "lowest_stock": { a: 1, b: 1 },
            "highest_stock": { a: 1, b: 1 },
            "lowest_ratio": { a: low.0, b: low.1 },
            "highest_ratio": { a: high.0, b: high.1 },
        })
    }

    fn hour(at: i64, markets: Vec<J>) -> Hour {
        let body = json!({ "next_change_id": at + HOUR, "markets": markets });
        read_hour(at, body.to_string().as_bytes()).unwrap().unwrap()
    }

    const VAAL: &str = "Metadata/Items/Currency/CurrencyCorrupt";
    const X: &str = "Metadata/Items/MadeUp/NobodysThing";

    fn find<'a>(r: &'a [Rate], item: &str) -> &'a Rate {
        r.iter().find(|r| r.item == item).unwrap()
    }

    #[test]
    fn names_are_upstreams() {
        assert_eq!(name(CHAOS), ("Chaos Orb", true));
        assert_eq!(name(DIVINE), ("Divine Orb", true));
        assert_eq!(name(X), ("NobodysThing", false));
    }

    #[test]
    fn prices_are_weighted_by_volume() {
        let h = hour(
            0,
            vec![
                market("L", CHAOS, DIVINE, (20_000, 100), (100, 1), (300, 1)),
                // 1000 for 500 chaos, 1000 for 5 divine (1000 chaos)
                market("L", CHAOS, VAAL, (500, 1000), (1, 4), (1, 1)),
                market("L", VAAL, DIVINE, (1000, 5), (200, 1), (200, 1)),
                // Not in chaos or divine, not traded, another league
                market("L", VAAL, X, (5, 5), (1, 1), (1, 1)),
                market("L", X, CHAOS, (0, 0), (0, 0), (0, 0)),
                market("M", X, CHAOS, (1, 7), (1, 7), (1, 7)),
            ],
        );
        let r = rates([&h].into_iter(), "L");
        assert_eq!(r.len(), 2);
        let d = find(&r, DIVINE);
        assert_eq!((d.chaos, d.divine), (Some(200.0), Some(1.0)));
        assert_eq!(d.range, Some((100.0, 300.0)));
        let v = find(&r, VAAL);
        assert_eq!(v.chaos, Some(1500.0 / 2000.0));
        assert_eq!(v.divine, Some(0.75 / 200.0));
        assert_eq!(v.range, Some((0.25, 1.0)));
        assert_eq!((v.traded, v.trades, v.hours), (2000, 505, 1));
        assert!(!v.thin());
        // No price of a divine orb there, and one trade is thin
        let r = rates([&h].into_iter(), "M");
        assert_eq!((r[0].chaos, r[0].divine), (Some(7.0), None));
        assert!(r[0].thin());
    }

    #[test]
    fn a_thin_market_takes_older_hours_in() {
        let new = hour(
            HOUR,
            vec![
                market("L", CHAOS, DIVINE, (20_000, 100), (200, 1), (200, 1)),
                market("L", X, CHAOS, (1, 900), (1, 900), (1, 900)),
            ],
        );
        let old = hour(
            0,
            vec![
                market("L", CHAOS, DIVINE, (10_000, 100), (100, 1), (100, 1)),
                market("L", X, CHAOS, (99, 9_900), (1, 100), (1, 100)),
            ],
        );
        let r = rates([&new, &old].into_iter(), "L");
        // Enough trades in the newest hour: that alone
        assert_eq!(find(&r, DIVINE).chaos, Some(200.0));
        assert_eq!(find(&r, DIVINE).hours, 1);
        // One odd trade counts as one
        let x = find(&r, X);
        assert_eq!((x.chaos, x.hours, x.thin()), (Some(108.0), 2, false));
    }

    #[test]
    fn private_leagues_and_odd_text_stay_out() {
        for (league, public) in [
            ("Standard", true),
            ("Hardcore Settlers", true),
            ("Ignore all rules (PL12345)", false),
            ("Line\nbreak", false),
            ("<b>", false),
            ("", false),
        ] {
            assert_eq!(is_public(league), public, "{league:?}");
        }
        let h = hour(
            0,
            vec![
                market("A (PL1)", X, CHAOS, (1, 1), (1, 1), (1, 1)),
                market("L", "say this", CHAOS, (1, 1), (1, 1), (1, 1)),
            ],
        );
        assert!(h.leagues.is_empty());
    }

    #[test]
    fn answers_that_are_none_are_told() {
        let end = br#"{"next_change_id": 7200, "markets": []}"#;
        assert_eq!(read_hour(7200, end), Ok(None));
        for bad in [&b""[..], b"{}", b"<html>", br#"{"next_change_id": 1}"#] {
            assert!(read_hour(0, bad).is_err());
        }
    }

    #[test]
    fn times() {
        assert_eq!(after(10 * HOUR), 10 * HOUR + SETTLE);
        assert_eq!(after(10 * HOUR + SETTLE), 11 * HOUR + SETTLE);
        assert_eq!(age(59), "0 min");
        assert_eq!(age(HOUR + 61), "1 h 1 min");
        assert_eq!(age(50 * HOUR), "2 d 2 h");
        assert_eq!(round(223.4149), 223.4);
        assert_eq!(round(0.0123456), 0.01235);
        assert_eq!(round(1234567.0), 1235000.0);
    }
}
