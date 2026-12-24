//! The weighted trade search upstream's trade popup makes for a slot, and
//! the link that opens it on the official trade site: `FinishQuery` of
//! `Classes/TradeQueryGenerator.lua` on the mod weights
//! ([`crate::mod_weights`]) and `buildUrl` of
//! `Classes/TradeQueryRequests.lua`. Nothing here asks the trade site
//! anything: its API is internal to the site and GGG's terms forbid using
//! it, so the user opens the link in their browser and searches there.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use crate::calc::m_max;
use crate::calc_override::Override;
use crate::calc_perform::Result;
use crate::calcs::lua_sort;
use crate::calculator::MiscCalculator;
use crate::item::{ItemContext, ModLine};
use crate::mod_weights::{
    JewelType, ModWeight, ModWeights, QueryMods, Special, WeightOptions, trade_categories, weigh,
    weighted_ratio,
};
use crate::parallel::Threads;
use std::collections::BTreeMap;

/// Where the official trade site's searches are
pub const SEARCH_URL: &str = "https://www.pathofexile.com/trade/search";

/// The currencies of a price limit (`currencyTable`): the trade site's id
/// and the name. Without one the limit is in the site's chaos equivalent.
pub const CURRENCIES: &[(&str, &str)] = &[
    ("chaos", "Chaos Orb"),
    ("divine", "Divine Orb"),
    ("alch", "Orb of Alchemy"),
    ("alt", "Orb of Alteration"),
    ("chrome", "Chromatic Orb"),
    ("exalted", "Exalted Orb"),
    ("blessed", "Blessed Orb"),
    ("chisel", "Cartographer's Chisel"),
    ("gcp", "Gemcutter's Prism"),
    ("jewellers", "Jeweller's Orb"),
    ("scour", "Orb of Scouring"),
    ("regret", "Orb of Regret"),
    ("fusing", "Orb of Fusing"),
    ("chance", "Orb of Chance"),
    ("regal", "Regal Orb"),
    ("vaal", "Vaal Orb"),
];

/// Which listings to search (`tradeTypes`): the trade site's option and
/// the popup's name for it. The first is the default.
pub const LISTED: &[(&str, &str)] = &[
    ("securable", "Instant buyout"),
    ("available", "Instant buyout and in person"),
    ("onlineleague", "In person (online in league)"),
    ("online", "In person (online)"),
    ("any", "Any (includes offline)"),
];

/// The realms (`realmIds`): the trade site's id and the name
pub const REALMS: &[(&str, &str)] = &[("pc", "PC"), ("xbox", "Xbox"), ("sony", "Sony")];

/// A stat the search asks for or rules out, by its trade id
#[derive(Clone, Debug, PartialEq)]
pub struct StatLimit {
    pub trade_id: String,
    pub min: Option<f64>,
}

/// What a search asks for besides the weighted sum (the rest of
/// `StartQuery`'s options)
#[derive(Clone, Debug, PartialEq)]
pub struct TradeFilters {
    /// An option of [`LISTED`]
    pub listed: String,
    pub include_mirrored: bool,
    pub max_price: Option<f64>,
    /// An id of [`CURRENCIES`]
    pub currency: Option<String>,
    pub max_level: Option<f64>,
    pub sockets: Option<f64>,
    pub links: Option<f64>,
    /// `includeAllWEMods`: the Watcher's Eye mods of the build's auras
    /// that got no weight, at weight 0
    pub all_watchers_eye_mods: bool,
    /// The "and" group (`requiredMods`)
    pub required: Vec<StatLimit>,
    /// The "not" group (`blockedMods`)
    pub blocked: Vec<StatLimit>,
}

impl Default for TradeFilters {
    fn default() -> Self {
        TradeFilters {
            listed: LISTED[0].0.into(),
            include_mirrored: true,
            max_price: None,
            currency: None,
            max_level: None,
            sockets: None,
            links: None,
            all_watchers_eye_mods: false,
            required: Vec::new(),
            blocked: Vec::new(),
        }
    }
}

/// A stat of the weighted sum
#[derive(Clone, Debug, PartialEq)]
pub struct WeightFilter {
    pub trade_id: String,
    pub weight: f64,
    /// The mod line tested
    pub line: String,
    /// The gain of the line tested (`meanStatDiff`)
    pub gain: f64,
}

/// A weighted trade search
#[derive(Clone, Debug, PartialEq)]
pub struct TradeQuery {
    /// The mod weights the search is made of
    pub weights: ModWeights,
    /// The least weighted sum searched for: half of what the item now in
    /// the slot gives
    pub min_weight: f64,
    /// The weighted sum's stats, the ones that can add the most first
    pub stats: Vec<WeightFilter>,
    /// Stats that got a weight and are not in the search, best first: the
    /// trade site limits how much one search holds
    pub left_out: Vec<WeightFilter>,
    filters: Json,
    /// The query's other fields (`status`, `queryExtra`)
    fields: BTreeMap<&'static str, Json>,
    required: Vec<StatLimit>,
    blocked: Vec<StatLimit>,
}

/// The query's JSON, written as `dkjson.encode` does
#[derive(Clone, Debug, PartialEq)]
enum Json {
    Bool(bool),
    Num(f64),
    Str(String),
    List(Vec<Json>),
    Map(BTreeMap<&'static str, Json>),
}

fn map<const N: usize>(entries: [(&'static str, Json); N]) -> Json {
    Json::Map(BTreeMap::from(entries))
}

fn text(s: &str) -> Json {
    Json::Str(s.to_string())
}

impl Json {
    fn write(&self, out: &mut String) {
        match self {
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) if n.is_finite() => out.push_str(&lua::value::format_number(*n)),
            Json::Num(_) => out.push_str("null"),
            Json::Str(s) => {
                out.push('"');
                for c in s.chars() {
                    match c {
                        '"' | '\\' => {
                            out.push('\\');
                            out.push(c);
                        }
                        c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
                        c => out.push(c),
                    }
                }
                out.push('"');
            }
            Json::List(l) => {
                out.push('[');
                for (i, v) in l.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    v.write(out);
                }
                out.push(']');
            }
            // An empty Lua table is an array to dkjson
            Json::Map(m) if m.is_empty() => out.push_str("[]"),
            Json::Map(m) => {
                out.push('{');
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    text(k).write(out);
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}

impl TradeQuery {
    /// The query as the trade site reads it (`dkjson.encode(query)`)
    pub fn json(&self) -> String {
        let weights = self
            .stats
            .iter()
            .map(|s| {
                map([
                    ("id", text(&s.trade_id)),
                    ("value", map([("weight", Json::Num(s.weight))])),
                ])
            })
            .collect();
        let limits = |l: &[StatLimit]| {
            Json::List(
                l.iter()
                    .map(|s| {
                        let value = s.min.map(|m| ("min", Json::Num(m)));
                        map([
                            ("id", text(&s.trade_id)),
                            ("value", Json::Map(value.into_iter().collect())),
                        ])
                    })
                    .collect(),
            )
        };
        let mut q = self.fields.clone();
        q.insert("filters", self.filters.clone());
        q.insert(
            "stats",
            Json::List(vec![
                map([
                    ("type", text("weight")),
                    ("value", map([("min", Json::Num(self.min_weight))])),
                    ("filters", Json::List(weights)),
                ]),
                map([("type", text("and")), ("filters", limits(&self.required))]),
                map([("type", text("not")), ("filters", limits(&self.blocked))]),
            ]),
        );
        let mut out = String::new();
        Json::Map(q).write(&mut out);
        out
    }

    /// Leaves out the stat of the weighted sum that adds the least, for a
    /// link that would be too long; whether there was one to leave out
    pub fn leave_out_last(&mut self) -> bool {
        if self.stats.len() < 2 {
            return false;
        }
        let last = self.stats.pop().expect("a stat");
        self.left_out.insert(0, last);
        true
    }
}

/// `murmurHash2(key, seed)` of `Modules/Common.lua`
fn murmur_hash2(key: &[u8], seed: u32) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let mut h = seed ^ key.len() as u32;
    let mut chunks = key.chunks_exact(4);
    for c in &mut chunks {
        let mut k = u32::from_le_bytes([c[0], c[1], c[2], c[3]]).wrapping_mul(M);
        k = (k ^ (k >> 24)).wrapping_mul(M);
        h = h.wrapping_mul(M) ^ k;
    }
    let rest = chunks.remainder();
    if !rest.is_empty() {
        let mut k = [0; 4];
        k[..rest.len()].copy_from_slice(rest);
        h = (h ^ u32::from_le_bytes(k)).wrapping_mul(M);
    }
    h = (h ^ (h >> 13)).wrapping_mul(M);
    h ^ (h >> 15)
}

/// `HashStats({ stat })`: the number in the trade id of a mod with this
/// one stat
fn hash_stat(stat: &str) -> u32 {
    let h = murmur_hash2(stat.as_bytes(), 0xC58F_1A7B);
    murmur_hash2(&h.to_le_bytes(), 0x0231_2233)
}

/// `pseudoMap`: single resistances and attributes are searched as the
/// item's total
fn pseudo_total(hash: &str) -> Option<&'static str> {
    Some(match hash {
        "3372524247" => "pseudo.pseudo_total_fire_resistance",
        "4220027924" => "pseudo.pseudo_total_cold_resistance",
        "1671376347" => "pseudo.pseudo_total_lightning_resistance",
        "2923486259" => "pseudo.pseudo_total_chaos_resistance",
        "4080418644" => "pseudo.pseudo_total_strength",
        "3261801346" => "pseudo.pseudo_total_dexterity",
        "328541901" => "pseudo.pseudo_total_intelligence",
        _ => return None,
    })
}

/// `ignoredStats`: all resistances, all attributes and the hybrid ones,
/// which the totals count already
fn ignored_stats() -> Vec<String> {
    let mut out: Vec<String> = ["2901986750", "1379411836", "2897413282"]
        .map(String::from)
        .into();
    let mut add = |stat: String| out.push(hash_stat(&stat).to_string());
    let elements = ["fire", "cold", "lightning", "chaos"];
    for a in elements {
        for b in elements {
            add(format!("{a}_and_{b}_damage_resistance_%"));
        }
    }
    let attributes = ["dexterity", "strength", "intelligence"];
    for a in attributes {
        for b in attributes {
            add(format!("base_{a}_and_{b}"));
            add(format!("additional_{a}_and_{b}"));
        }
    }
    out
}

/// The digits of a trade id's `stat_<digits>`
fn stat_hash(id: &str) -> &str {
    let rest = id.split_once("stat_").map_or("", |(_, r)| r);
    let end = rest.find(|c: char| !c.is_ascii_digit());
    &rest[..end.unwrap_or(rest.len())]
}

/// `addMoreWEMods`: the Watcher's Eye mods of the auras the build has,
/// those without a weight at weight 0. Upstream goes over the mods in
/// `pairs` order, this by key.
fn add_watchers_eye_mods(calc: &MiscCalculator, mods: &QueryMods, weights: &mut Vec<ModWeight>) {
    let skills = calc.build().skills.as_ref();
    for group in skills.map_or(&[][..], |s| s.socket_group_list()) {
        for gem in &group.gem_list {
            if !gem.enabled {
                continue;
            }
            let name = &gem.name_spec;
            let aura = if name.contains("Vaal") && gem.enable_global2 {
                name.replace("Vaal ", "")
                    .replace("Impurity", "Purity")
                    .replace("of", "Of")
                    .replace(' ', "")
            } else if gem.gem.as_ref().is_some_and(|g| g.tags.contains("aura")) || gem.from_item {
                name.replace("of", "Of").replace(' ', "")
            } else {
                continue;
            };
            for m in mods.group("WatchersEye") {
                if crate::pat::is_match(&m.key, &aura)
                    && !weights.iter().any(|w| w.trade_id == m.trade_id)
                {
                    weights.push(ModWeight {
                        trade_id: m.trade_id.clone(),
                        key: m.key.clone(),
                        line: m.text.clone(),
                        value: 0.0,
                        weight: 0.0,
                        mean_stat_diff: 0.0,
                        invert: false,
                    });
                }
            }
        }
    }
}

/// The weighted search of `StartQuery(slot, options)`, `ExecuteQuery` and
/// `FinishQuery`, for an item better than the one in `slot`
pub fn trade_query(
    calc: &MiscCalculator,
    ctx: &ItemContext,
    mods: &QueryMods,
    slot: Option<&str>,
    opts: &WeightOptions,
    filters: &TradeFilters,
    threads: Threads,
) -> Result<TradeQuery> {
    let (weights, mut test_item) = weigh(calc, ctx, mods, slot, opts, threads)?;
    let tab = &calc.build().items;
    let original = slot.and_then(|s| {
        let sel = tab.ordered_slots.iter().find(|x| x.slot_name == s)?;
        tab.item(sel.sel_item_id)
    });

    // The item now in the slot without its anoint or enchant
    let ratio = match (slot, original) {
        (Some(s), Some(item)) => {
            let mut lines: Vec<ModLine> = [
                &item.explicit_mod_lines,
                &item.scourge_mod_lines,
                &item.implicit_mod_lines,
                &item.crucible_mod_lines,
            ]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
            // Upstream fails on an item with variant groups, whose choices
            // the test item doesn't have: here the lines chosen count
            if lines.iter().any(|l| l.variant_group_list.is_some()) {
                lines.retain(|l| item.check_mod_line_variant(l));
                for l in &mut lines {
                    l.variant_list = None;
                    l.version_list = None;
                    l.variant_group_list = None;
                }
            }
            test_item.explicit_mod_lines = lines;
            let raw = test_item.build_raw();
            test_item.parse_raw(ctx, &raw, None, false)?;
            let ovr = Override {
                rep_item: Some((s.to_string(), Some(test_item))),
                ..Override::default()
            };
            weighted_ratio(
                calc.base(),
                &calc.calculate(&ovr, true)?,
                &opts.stat_weights,
            )
        }
        _ => weighted_ratio(calc.base(), calc.base(), &opts.stat_weights),
    };
    // All of an item's stats at once are worth more than their sum, so
    // half of it is asked for
    let min_weight = (ratio * 1000.0 - weights.base_stat_value) * 0.5;

    let mut list = weights.weights.clone();
    if filters.all_watchers_eye_mods {
        add_watchers_eye_mods(calc, mods, &mut list);
    }
    // The mods that can add the most first
    lua_sort(&mut list, |a, b| {
        if a.mean_stat_diff == b.mean_stat_diff {
            a.weight.abs() > b.weight.abs()
        } else {
            a.mean_stat_diff > b.mean_stat_diff
        }
    });
    let ignored = ignored_stats();
    let mut stats: Vec<WeightFilter> = Vec::new();
    for m in list {
        let hash = stat_hash(&m.trade_id);
        if ignored.iter().any(|i| i == hash) {
            continue;
        }
        let weight = if m.invert { -m.weight } else { m.weight };
        let total = pseudo_total(hash);
        if let Some(id) = total
            && let Some(s) = stats.iter_mut().find(|s| s.trade_id == id)
        {
            s.weight = m_max(weight, s.weight);
            continue;
        }
        stats.push(WeightFilter {
            trade_id: total.map_or(m.trade_id, String::from),
            weight,
            line: m.line,
            gain: m.mean_stat_diff,
        });
    }

    let mut fields = BTreeMap::from([("status", map([("option", text(&filters.listed))]))]);
    let mut filter = BTreeMap::new();
    // The trade site takes a complexity of 200: 54 for the weighted sum,
    // 4 for the type filters, 4 for the "and" group
    let mut budget = 200 - 54 - 4 - 4;
    match opts.special {
        Some(Special::Megalomaniac) => {
            fields.insert("name", text("Megalomaniac"));
            fields.insert("type", text("Medium Cluster Jewel"));
            budget -= 4;
        }
        Some(Special::WatchersEye) => {
            fields.insert("name", text("Watcher's Eye"));
            filter.insert("type_filters", type_filters("jewel", "unique"));
            budget -= 2;
        }
        Some(Special::PearlOfTsoatha) => {
            fields.insert("name", text("Pearl of Tsoatha"));
            budget -= 2;
        }
        None => {
            let slot = slot.unwrap_or_default();
            let mut category = trade_categories(slot, original).map_or("", |(c, _)| c);
            if slot.contains("Jewel") && !slot.contains("Abyssal") {
                category = match opts.jewel_type {
                    JewelType::Base => "jewel.base",
                    JewelType::Abyss => "jewel.abyss",
                };
            }
            filter.insert("type_filters", type_filters(category, "nonunique"));
        }
    }
    budget -= 4 * (filters.required.len() + filters.blocked.len()) as i64;
    let given = |n: Option<f64>| n.filter(|n| *n > 0.0);
    let exactly = |n: f64| map([("max", Json::Num(n)), ("min", Json::Num(n))]);
    let enabled = |f: Json| map([("disabled", Json::Bool(false)), ("filters", f)]);
    if !filters.include_mirrored {
        budget -= 3;
        filter.insert(
            "misc_filters",
            enabled(map([("mirrored", Json::Bool(false))])),
        );
    }
    if let Some(max) = given(filters.max_price) {
        budget -= 3;
        let mut price = BTreeMap::from([("max", Json::Num(max))]);
        if let Some(c) = &filters.currency {
            price.insert("option", text(c));
        }
        filter.insert(
            "trade_filters",
            map([("filters", map([("price", Json::Map(price))]))]),
        );
    }
    if let Some(max) = given(filters.max_level) {
        budget -= 3;
        filter.insert(
            "req_filters",
            enabled(map([("lvl", map([("max", Json::Num(max))]))])),
        );
    }
    let mut sockets = BTreeMap::new();
    for (key, n) in [("sockets", filters.sockets), ("links", filters.links)] {
        if let Some(n) = given(n) {
            budget -= 3;
            sockets.insert(key, exactly(n));
        }
    }
    if !sockets.is_empty() {
        filter.insert("socket_filters", enabled(Json::Map(sockets)));
    }

    // 4 for each stat, with room left for an account and a price
    let room = if budget < 8 { 0 } else { (budget - 4) / 4 };
    let left_out = stats.split_off((room as usize).min(stats.len()));
    Ok(TradeQuery {
        weights,
        min_weight,
        stats,
        left_out,
        filters: Json::Map(filter),
        fields,
        required: filters.required.clone(),
        blocked: filters.blocked.clone(),
    })
}

fn type_filters(category: &str, rarity: &str) -> Json {
    map([(
        "filters",
        map([
            ("category", map([("option", text(category))])),
            ("rarity", map([("option", text(rarity))])),
        ]),
    )])
}

/// `TradeQueryRequests:buildUrl(".../trade/search", realm, league,
/// queryId)`: a search's page on the trade site. `query_id` is the query's
/// JSON gzipped and in URL-safe base64 (`B64GzipEncode`).
pub fn build_url(realm: &str, league: &str, query_id: &str) -> String {
    let mut url = SEARCH_URL.to_string();
    if !realm.is_empty() && realm != "pc" {
        url.push('/');
        url.push_str(realm);
    }
    url.push('/');
    for b in league.bytes() {
        match b {
            b'-' | b'.' | b'_' | b'~' => url.push(b as char),
            b if b.is_ascii_alphanumeric() => url.push(b as char),
            b => url.push_str(&format!("%{b:02X}")),
        }
    }
    url.push('/');
    url.push_str(query_id);
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_as_upstreams_loop() {
        // `if budget < 8 then break end; budget = budget - 4`
        for budget in -20i64..200 {
            let (mut b, mut n) = (budget, 0);
            while b >= 8 {
                b -= 4;
                n += 1;
            }
            let room = if budget < 8 { 0 } else { (budget - 4) / 4 };
            assert_eq!(room, n, "{budget}");
        }
    }

    #[test]
    fn hashes_of_trade_ids() {
        assert_eq!(stat_hash("explicit.stat_3372524247"), "3372524247");
        assert_eq!(stat_hash("explicit.stat_4089743927|1|2"), "4089743927");
        assert_eq!(stat_hash("pseudo.pseudo_total_strength"), "");
    }
}
