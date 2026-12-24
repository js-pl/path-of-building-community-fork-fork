//! `tradeLink`: a link to the official trade site with the weighted search
//! upstream's trade popup makes for a slot ([`engine::trade_query`]), and
//! `tradeOptions`: what it takes. The user opens the link and searches
//! there; no request to the trade site is made here, as GGG's terms allow
//! no use of its internal API.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::save::base64;
use super::{Result, TypedSession};
use engine::calculator::MiscCalculator;
use engine::mod_weights::{
    Eldritch, JewelType, Special, StatWeight, WeightOptions, default_stat_weights,
};
use engine::parallel::Threads;
use engine::trade_query::{
    CURRENCIES, LISTED, REALMS, StatLimit, TradeFilters, build_url, trade_query,
};
use serde_json::{Value as J, json};

/// The longest link given. Servers and proxies commonly refuse request
/// lines over 8 KB, and some programs a link is pasted into cut it at
/// 2000 characters or a little more, so searches stay under that.
pub const MAX_LINK: usize = 2000;

/// The most stats required or ruled out, each way (upstream's popup has
/// room for 5)
const MAX_LIMITS: usize = 10;

/// `tradeHelpers.B64GzipEncode(str)`: how a search's link holds its query
pub fn query_id(json: &str) -> String {
    let data = json.as_bytes();
    // A gzip stream: no name, no time, unknown system
    let mut z = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    z.extend(miniz_oxide::deflate::compress_to_vec(data, 9));
    z.extend(crc32(data).to_le_bytes());
    z.extend((data.len() as u32).to_le_bytes());
    base64(&z).replace('+', "-").replace('/', "_")
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in data {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// A field that is missing or null, or of the type `f` reads
fn field<'r, T>(
    req: &'r J,
    key: &str,
    what: &str,
    f: impl Fn(&'r J) -> Option<T>,
) -> Result<Option<T>> {
    match req.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => f(v).map(Some).ok_or_else(|| format!("{key} is {what}")),
    }
}

fn flag(req: &J, key: &str) -> Result<Option<bool>> {
    field(req, key, "true or false", J::as_bool)
}

fn string<'r>(req: &'r J, key: &str) -> Result<Option<&'r str>> {
    field(req, key, "a string", J::as_str)
}

/// A number above 0 and at most `max`
fn number(req: &J, key: &str, max: f64) -> Result<Option<f64>> {
    let read = |v: &J| v.as_f64().filter(|n| *n > 0.0 && *n <= max);
    field(req, key, &format!("a number above 0, at most {max}"), read)
}

/// One of a list of (id, name) by its id, else the first
fn one_of(req: &J, key: &str, list: &[(&'static str, &str)]) -> Result<&'static str> {
    let Some(id) = string(req, key)? else {
        return Ok(list[0].0);
    };
    let ids: Vec<&str> = list.iter().map(|(i, _)| *i).collect();
    list.iter()
        .map(|(i, _)| *i)
        .find(|i| *i == id)
        .ok_or_else(|| format!("no {key} {id:?}: {}", ids.join(", ")))
}

fn weights(req: &J) -> Result<WeightOptions> {
    let what = "a list of 1 to 20 {\"stat\": \"FullDPS\", \"weight\": 1}";
    let list = |v: &'_ J| {
        let l = v.as_array()?;
        (1..=20).contains(&l.len()).then(|| l.clone())
    };
    let stat_weights = match field(req, "statWeights", what, list)? {
        None => default_stat_weights(),
        Some(l) => l
            .iter()
            .map(|w| {
                let stat = w["stat"].as_str().ok_or("a stat weight names its stat")?;
                let weight = match w.get("weight") {
                    None | Some(J::Null) => 1.0,
                    Some(v) => v.as_f64().ok_or("a stat's weight is a number")?,
                };
                StatWeight::new(stat, weight).ok_or_else(|| format!("no stat {stat:?}"))
            })
            .collect::<Result<_>>()?,
    };
    let eldritch = [("none", ""), ("regular", ""), ("presence", "")];
    Ok(WeightOptions {
        stat_weights,
        include_corrupted: flag(req, "corrupted")?.unwrap_or(false),
        include_talisman: flag(req, "talisman")?.unwrap_or(false),
        include_scourge: flag(req, "scourge")?.unwrap_or(false),
        include_eldritch: match one_of(req, "eldritch", &eldritch)? {
            "regular" => Eldritch::Regular,
            "presence" => Eldritch::WithPresence,
            _ => Eldritch::None,
        },
        jewel_type: match one_of(req, "jewel", &[("base", ""), ("abyss", "")])? {
            "abyss" => JewelType::Abyss,
            _ => JewelType::Base,
        },
        special: match string(req, "special")? {
            None => None,
            Some("megalomaniac") => Some(Special::Megalomaniac),
            Some("watchers_eye") => Some(Special::WatchersEye),
            Some("pearl_of_tsoatha") => Some(Special::PearlOfTsoatha),
            Some(s) => {
                return Err(format!(
                    "no special {s:?}: megalomaniac, watchers_eye, pearl_of_tsoatha"
                ));
            }
        },
    })
}

/// The stats required or ruled out: `[{"tradeId", "min"?}]`
fn limits(req: &J, key: &str) -> Result<Vec<StatLimit>> {
    let what = format!(
        "a list of at most {MAX_LIMITS} stats, each with its trade id as the mod weights give it (`explicit.stat_3299347043`) and a `min` number if it needs one"
    );
    let list = |v: &J| {
        let l = v.as_array().filter(|l| l.len() <= MAX_LIMITS)?;
        l.iter()
            .map(|s| {
                let id = s["tradeId"].as_str()?;
                let known = |c: char| c.is_ascii_alphanumeric() || "._|".contains(c);
                let ok = id.contains('.') && id.len() <= 100 && id.chars().all(known);
                let min = match s.get("min") {
                    None | Some(J::Null) => None,
                    Some(v) => Some(v.as_f64()?),
                };
                ok.then(|| StatLimit {
                    trade_id: id.to_string(),
                    min,
                })
            })
            .collect()
    };
    Ok(field(req, key, &what, list)?.unwrap_or_default())
}

fn filters(req: &J, special: bool) -> Result<TradeFilters> {
    let currency = match string(req, "currency")? {
        None => None,
        Some(_) => Some(one_of(req, "currency", CURRENCIES)?.to_string()),
    };
    Ok(TradeFilters {
        listed: one_of(req, "listed", LISTED)?.to_string(),
        // The popup doesn't ask for the uniques, which can't be mirrored
        include_mirrored: flag(req, "mirrored")?.unwrap_or(true) && !special,
        max_price: number(req, "maxPrice", 1e6)?,
        currency,
        max_level: number(req, "maxLevel", 100.0)?,
        sockets: number(req, "sockets", 6.0)?,
        links: number(req, "links", 6.0)?,
        all_watchers_eye_mods: flag(req, "allWatchersEyeMods")?.unwrap_or(false),
        required: limits(req, "required")?,
        blocked: limits(req, "blocked")?,
    })
}

impl TypedSession<'_> {
    /// `tradeLink`: the link for a slot, and what it searches for
    pub fn trade_link(&self, req: &J) -> Result<J> {
        let opts = weights(req)?;
        let filters = filters(req, opts.special.is_some())?;
        let realm = one_of(req, "realm", REALMS)?;
        let league = string(req, "league")?.unwrap_or("Standard").trim();
        if league.is_empty() || league.len() > 100 || league.chars().any(char::is_control) {
            return Err("league is a league's name, such as Standard".into());
        }
        let slot = match opts.special {
            Some(Special::Megalomaniac) => None,
            _ => Some(string(req, "slot")?.ok_or("a trade search is for a slot")?),
        };
        if let Some(s) = slot {
            let slots = &self.build.items.ordered_slots;
            if !slots.iter().any(|x| x.slot_name == s) {
                return Err(format!("no slot {s:?}"));
            }
            if opts.special == Some(Special::WatchersEye) && !s.starts_with("Jewel ") {
                return Err("a Watcher's Eye goes in a jewel socket".into());
            }
        }
        let data = self.data.calc_data();
        let calc = MiscCalculator::new(&self.build, &data)?;
        let mut q = trade_query(
            &calc,
            &self.data.item_context(),
            &self.data.game.query_mods,
            slot,
            &opts,
            &filters,
            Threads::available(),
        )?;
        if q.stats.is_empty() {
            return Err("Could not generate search, found no mods to search for".into());
        }
        let link = |json: &str| build_url(realm, league, &query_id(json));
        let mut url = link(&q.json());
        let mut shortened = 0;
        while url.len() > MAX_LINK && q.leave_out_last() {
            shortened += 1;
            url = link(&q.json());
        }
        if url.len() > MAX_LINK {
            return Err("the search is too long for a link: require or rule out less".into());
        }
        let stat = |s: &engine::trade_query::WeightFilter| {
            json!({
                "line": s.line,
                "weight": s.weight,
                "gain": s.gain,
                "tradeId": s.trade_id,
            })
        };
        let weighed: Vec<J> = opts
            .stat_weights
            .iter()
            .map(|w| json!({ "stat": w.stat.stat, "label": w.stat.label, "weight": w.weight }))
            .collect();
        Ok(json!({
            "url": url,
            "slot": slot,
            "category": q.weights.category,
            "testBase": q.weights.test_base,
            "realm": realm,
            "league": league,
            "listed": filters.listed,
            "statWeights": weighed,
            "minWeight": q.min_weight,
            "stats": q.stats.iter().map(stat).collect::<Vec<_>>(),
            "leftOut": q.left_out.iter().map(stat).collect::<Vec<_>>(),
            "shortened": shortened,
        }))
    }

    /// `tradeOptions`: what `tradeLink` takes, for a dialog
    pub fn trade_options() -> J {
        let list = |l: &[(&str, &str)]| -> Vec<J> {
            l.iter()
                .map(|(id, label)| json!({ "id": id, "label": label }))
                .collect()
        };
        let stats: Vec<J> = engine::power::power_stats()
            .into_iter()
            .filter(|p| !p.ignore_for_items && p.stat.is_some())
            .map(|p| json!({ "stat": p.stat, "label": p.label }))
            .collect();
        let default: Vec<J> = default_stat_weights()
            .iter()
            .map(|w| json!({ "stat": w.stat.stat, "weight": w.weight }))
            .collect();
        json!({
            "listed": list(LISTED),
            "currencies": list(CURRENCIES),
            "realms": list(REALMS),
            "stats": stats,
            "statWeights": default,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gzip_stream() {
        // The check value of CRC-32
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let id = query_id("{\"a\":1}");
        assert!(id.starts_with("H4sI"), "{id}");
        assert!(!id.contains(['+', '/']));
    }
}
