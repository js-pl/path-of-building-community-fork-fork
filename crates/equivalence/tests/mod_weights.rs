//! Mod weights: `engine::mod_weights::mod_weights` gives the weights of
//! upstream's `TradeQueryGenerator` (`StartQuery` and `ExecuteQuery`) on
//! the live oracle (`oracleModWeights` of `oracle/session.lua`), for each
//! third of each corpus build's equipped slots, an empty slot, a jewel
//! socket, the special items (Megalomaniac, Watcher's Eye) and a few sets
//! of stat weights and options, rotating by build. Numbers compare bitwise.
//! The weighted search `engine::trade_query` makes of them, with a few sets
//! of its options, has the same JSON as `FinishQuery`'s, byte for byte.
//! Builds that reach a part not ported yet are skipped and listed. A build that differs is asked of a fresh
//! oracle, since upstream changes shared skill data for the rest of the
//! process.
//!
//! The corpus runs in shards (`testkit::run_shards`), each with an oracle
//! process of its own. `WEIGHTS_FILTER=<substring>` limits the builds run.

use engine::calculator::MiscCalculator;
use engine::mod_weights::{Eldritch, JewelType, ModWeights, Special, StatWeight, WeightOptions};
use engine::parallel::Threads;
use engine::trade_query::{LISTED, StatLimit, TradeFilters, TradeQuery, build_url, trade_query};
use equivalence::oracle::{J, diff, parse};
use equivalence::typed_build::TypedData;
use equivalence::{corpus_builds, upstream_src};
use serde_json::{Value, json};
use session::Session;
use session::typed::trade_link::{MAX_LINK, query_id};
use std::collections::BTreeMap;

/// The equipment slots weighed, where the build has an item in them
const SLOTS: &[&str] = &[
    "Weapon 1",
    "Weapon 2",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring 1",
    "Ring 2",
    "Belt",
];

/// The stat weights and options, by build
fn options(k: usize) -> (WeightOptions, Value) {
    let sets: [&[(&str, f64)]; 4] = [
        &[("FullDPS", 1.0), ("TotalEHP", 0.5)],
        &[("Life", 1.0), ("FireTakenHit", 0.5)],
        &[("CombinedDPS", 1.0), ("Armour", 0.3), ("Evasion", 0.3)],
        &[("FullDPS", 1.0), ("TotalEHP", 0.5)],
    ];
    let set = sets[k % sets.len()];
    let stat_weights = set
        .iter()
        .map(|(s, w)| StatWeight::new(s, *w).unwrap_or_else(|| panic!("no power stat {s}")))
        .collect();
    let rich = k % 4 == 3;
    let typed = WeightOptions {
        stat_weights,
        include_corrupted: rich,
        include_talisman: rich,
        include_scourge: rich,
        include_eldritch: if rich {
            Eldritch::Regular
        } else if k % 4 == 1 {
            Eldritch::WithPresence
        } else {
            Eldritch::None
        },
        jewel_type: JewelType::Base,
        special: None,
    };
    let eldritch = match typed.include_eldritch {
        Eldritch::None => "Remove",
        Eldritch::Regular => "Keep regular",
        Eldritch::WithPresence => "Keep regular+presence",
    };
    let oracle = json!({
        "statWeights": set.iter().map(|(s, w)| json!({"stat": s, "weightMult": w})).collect::<Vec<_>>(),
        "includeCorrupted": rich,
        "includeTalisman": rich,
        "includeScourge": rich,
        "includeEldritch": eldritch,
        "jewelType": "Base",
    });
    (typed, oracle)
}

/// The search's own options, by build, typed and as the oracle request's
fn filters(k: usize) -> (TradeFilters, Value) {
    // Up to more limits than leave room for the weighted sum
    let limits = |n: usize| -> Vec<StatLimit> {
        (0..n)
            .map(|i| StatLimit {
                trade_id: format!("explicit.stat_{}", 1000 + i),
                min: (i % 2 == 0).then_some(10.0 + i as f64 / 4.0),
            })
            .collect()
    };
    let (required, blocked) = match k % 6 {
        1 => (limits(2), limits(1)),
        3 => (limits(5), limits(5)),
        5 => (limits(20), limits(15)),
        _ => (vec![], vec![]),
    };
    let max_price = [None, Some(25.0), Some(1.5), Some(0.0)][k % 4];
    let currency = [None, Some("divine")][k / 4 % 2];
    let max_level = [None, Some(68.0)][k % 2];
    let sockets = [None, Some(6.0), None, Some(4.0)][k % 4];
    let links = [None, None, Some(5.0), Some(4.0)][k % 4];
    let listed = k % LISTED.len();
    let typed = TradeFilters {
        listed: LISTED[listed].0.into(),
        include_mirrored: !k.is_multiple_of(3),
        max_price,
        currency: currency.map(String::from),
        max_level,
        sockets,
        links,
        all_watchers_eye_mods: k.is_multiple_of(2),
        required,
        blocked,
    };
    let list = |l: &[StatLimit]| {
        let entry = |s: &StatLimit| match s.min {
            Some(m) => json!({ "tradeId": s.trade_id, "value": m }),
            None => json!({ "tradeId": s.trade_id }),
        };
        l.iter().map(entry).collect::<Vec<_>>()
    };
    let mut oracle = json!({
        "listed": listed + 1,
        "includeMirrored": typed.include_mirrored,
        "includeAllWEMods": typed.all_watchers_eye_mods,
        "requiredMods": list(&typed.required),
        "blockedMods": list(&typed.blocked),
    });
    let given = [
        ("maxPrice", json!(max_price)),
        ("maxPriceType", json!(currency)),
        ("maxLevel", json!(max_level)),
        ("sockets", json!(sockets)),
        ("links", json!(links)),
    ];
    for (key, v) in given {
        if !v.is_null() {
            oracle[key] = v;
        }
    }
    (typed, oracle)
}

/// A query of the sample, typed and as the oracle request's case
struct Case {
    name: String,
    slot: Option<String>,
    opts: WeightOptions,
    filters: TradeFilters,
    oracle: Value,
}

fn cases(b: &engine::build::Build, k: usize) -> Vec<Case> {
    let tab = &b.items;
    let filled = |slot: &str| {
        tab.ordered_slots
            .iter()
            .find(|s| s.slot_name == slot)
            .is_some_and(|s| tab.item(s.sel_item_id).is_some())
    };
    let (opts, mut oracle) = options(k);
    let (filters, query) = filters(k);
    oracle["query"] = query;
    let case = |name: String, slot: Option<&str>, special: Option<(Special, &str)>| {
        let mut opts = opts.clone();
        let mut oracle = oracle.clone();
        if let Some(s) = slot {
            oracle["slot"] = json!(s);
        }
        if let Some((s, name)) = special {
            opts.special = Some(s);
            oracle["special"] = json!(name);
        }
        Case {
            name,
            slot: slot.map(str::to_string),
            opts,
            filters: filters.clone(),
            oracle,
        }
    };
    // Whether upstream's search fails on the slot's item
    let groups = |slot: &str| {
        tab.ordered_slots
            .iter()
            .find(|s| s.slot_name == slot)
            .and_then(|s| tab.item(s.sel_item_id))
            .is_some_and(|i| {
                i.explicit_mod_lines
                    .iter()
                    .any(|l| l.variant_group_list.is_some())
            })
    };
    // A third of the slots per build, rotating, and those with an item of
    // variant groups
    let mut out: Vec<Case> = SLOTS
        .iter()
        .enumerate()
        .filter(|(j, s)| filled(s) && ((j + k).is_multiple_of(3) || groups(s)))
        .map(|(_, s)| case(s.to_string(), Some(s), None))
        .collect();
    // An empty slot weighs on the default base
    if let Some(s) = SLOTS.iter().find(|s| !filled(s)) {
        out.push(case(format!("empty {s}"), Some(s), None));
    }
    // A jewel socket of the tree, with the jewel types
    let jewel = tab
        .ordered_slots
        .iter()
        .find(|s| s.node_id.is_some() && s.slot_name.contains("Jewel"))
        .map(|s| s.slot_name.clone());
    if let Some(j) = jewel.as_ref().filter(|_| k % 3 == 1) {
        let mut c = case(format!("{j} abyss"), Some(j), None);
        c.opts.jewel_type = JewelType::Abyss;
        c.oracle["jewelType"] = json!("Abyss");
        out.push(c);
        out.push(case(
            format!("{j} Watcher's Eye"),
            Some(j),
            Some((Special::WatchersEye, "Watcher's Eye")),
        ));
    }
    if k % 3 == 2 {
        out.push(case(
            "Megalomaniac".into(),
            None,
            Some((Special::Megalomaniac, "Megalomaniac")),
        ));
    }
    out
}

/// A result as the oracle gives it, the weights by trade mod id
fn result_json(q: &TradeQuery) -> J {
    let w: &ModWeights = &q.weights;
    let mut weights = BTreeMap::new();
    for m in &w.weights {
        let entry = BTreeMap::from([
            ("invert".to_string(), J::Bool(m.invert)),
            ("meanStatDiff".to_string(), J::Num(m.mean_stat_diff)),
            ("weight".to_string(), J::Num(m.weight)),
        ]);
        weights.insert(m.trade_id.clone(), J::Obj(entry));
    }
    let mut obj = BTreeMap::from([
        ("baseStatValue".to_string(), J::Num(w.base_stat_value)),
        ("weights".to_string(), J::Obj(weights)),
        ("query".to_string(), J::Str(q.json())),
    ]);
    if q.stats.is_empty() {
        let e = "Could not generate search, found no mods to search for";
        obj.insert("queryError".to_string(), J::Str(e.into()));
    }
    if let Some(c) = &w.category {
        obj.insert("category".to_string(), J::Str(c.clone()));
    }
    J::Obj(obj)
}

/// The oracle's result in the form of [`result_json`]
fn oracle_json(j: J) -> J {
    let J::Obj(mut o) = j else { return j };
    let list = match o.remove("weights") {
        Some(J::Arr(a)) => a,
        _ => Vec::new(),
    };
    let mut weights = BTreeMap::new();
    for w in list {
        let J::Obj(mut w) = w else { continue };
        let Some(J::Str(id)) = w.remove("tradeModId") else {
            continue;
        };
        weights.insert(id, J::Obj(w));
    }
    o.insert("weights".into(), J::Obj(weights));
    J::Obj(o)
}

/// The oracle's answer for a build: each case's result (or upstream's
/// error)
fn ask(
    oracle: &Session,
    id: &str,
    xml: &str,
    cases: &[Case],
) -> Result<Vec<Result<J, String>>, String> {
    // `cmd` first: the oracle tells its own requests by their start
    let rest = json!({
        "id": id,
        "xml": xml,
        "cases": cases.iter().map(|c| c.oracle.clone()).collect::<Vec<_>>(),
    })
    .to_string();
    let req = format!(r#"{{"cmd":"oracleModWeights",{}"#, &rest[1..]);
    let res = oracle.request(&req)?;
    let J::Obj(mut o) = parse(res.as_bytes(), &mut 0) else {
        return Err(format!("not an object: {res}"));
    };
    if let Some(J::Str(e)) = o.remove("error") {
        return Err(e);
    }
    let Some(J::Obj(mut ok)) = o.remove("ok") else {
        return Err(format!("an answer of neither ok nor error: {res}"));
    };
    let answers = match ok.remove("cases") {
        Some(J::Arr(a)) => a,
        _ => Vec::new(),
    };
    Ok(answers
        .into_iter()
        .map(|a| match a {
            J::Obj(mut a) if a.contains_key("error") => match a.remove("error") {
                Some(J::Str(e)) => Err(e),
                e => Err(format!("{e:?}")),
            },
            a => Ok(oracle_json(a)),
        })
        .collect())
}

/// Upstream's error where its `FinishQuery` fails on an item with variant
/// groups: the test item has none of its choices. The port searches with
/// the lines chosen; the weights still compare.
const VARIANT_GROUPS: &str = "field 'variantList' (a nil value)";

fn upstream_fails(want: &J) -> bool {
    matches!(want, J::Obj(w) if matches!(w.get("queryFailed"),
        Some(J::Str(e)) if e.ends_with(VARIANT_GROUPS)))
}

/// The differences of a build's weights from the oracle's
fn differences(
    got: &[std::result::Result<TradeQuery, String>],
    cases: &[Case],
    answers: &[Result<J, String>],
) -> Vec<String> {
    let mut fail = Vec::new();
    for ((case, got), want) in cases.iter().zip(got).zip(answers) {
        match (got, want) {
            (Ok(g), Ok(w)) => {
                let (mut d, mut g, mut w) = (Vec::new(), result_json(g), w.clone());
                if upstream_fails(&w)
                    && let (J::Obj(g), J::Obj(w)) = (&mut g, &mut w)
                {
                    g.remove("query");
                    w.remove("queryFailed");
                }
                diff(&g, &w, "", &mut d);
                fail.extend(d.into_iter().map(|d| format!("{}: {d}", case.name)));
            }
            (Err(_), Err(_)) => {}
            (Ok(_), Err(e)) => fail.push(format!("{}: upstream failed: {e}", case.name)),
            (Err(e), Ok(_)) => fail.push(format!("{}: typed failed: {e}", case.name)),
        }
    }
    if cases.len() != answers.len() {
        fail.push(format!("{} cases, {} answers", cases.len(), answers.len()));
    }
    fail
}

/// Shards of the corpus, each with an oracle of its own
const SHARDS: usize = 4;

#[test]
fn mod_weights_match_upstream() {
    let test = "mod_weights_match_upstream";
    if let Some(shard) = testkit::shard() {
        let (k, n) = shard.split_once('/').unwrap();
        return run_shard(k.parse().unwrap(), n.parse().unwrap());
    }
    let shards: Vec<String> = (0..SHARDS).map(|k| format!("{k}/{SHARDS}")).collect();
    testkit::run_shards(
        test,
        &shards,
        &[" builds", "aligned ", "searches ", "links: "],
    );
}

fn run_shard(k: usize, n: usize) {
    let filter = std::env::var("WEIGHTS_FILTER").unwrap_or_default();
    let mut data = TypedData::load();
    let mut oracle = Session::oracle(&upstream_src()).unwrap_or_else(|e| panic!("{e}"));
    let mut failures = Vec::new();
    let (mut compared, mut queries, mut weights) = (0, 0, 0);
    let mut aligned: Vec<String> = Vec::new();
    let mut failing: Vec<String> = Vec::new();
    // Each link's length, its stats and its case
    let mut links: Vec<(usize, usize, String)> = Vec::new();
    let mut skips: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let builds = corpus_builds()
        .into_iter()
        .filter(|(id, _)| id.contains(&filter))
        .enumerate()
        .filter(|(i, _)| i % n == k);
    for (i, (id, xml)) in builds {
        let root = engine::xml::parse(&xml).unwrap_or_else(|e| panic!("{id}: {e}"));
        data.load_tree(&root);
        let mut build = match data.load_build(&root) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{id}: build: {e}"));
                continue;
            }
        };
        let calc_data = data.calc_data();
        let calc = engine::calcs::build_outputs(&mut build, &calc_data)
            .and_then(|_| MiscCalculator::new(&build, &calc_data));
        let calc = match calc {
            Ok(c) => c,
            Err(e) if e.starts_with("not ported") => {
                skips.entry(e).or_default().push(id.clone());
                continue;
            }
            Err(e) => {
                failures.push(format!("{id}: typed calculator failed: {e}"));
                continue;
            }
        };
        let ctx = data.item_context();
        let mut got = Vec::new();
        let mut kept = Vec::new();
        for c in cases(&build, i) {
            let r = trade_query(
                &calc,
                &ctx,
                &data.query_mods,
                c.slot.as_deref(),
                &c.opts,
                &c.filters,
                Threads::Sequential,
            );
            match r {
                Err(e) if e.starts_with("not ported") => {
                    skips.entry(e).or_default().push(format!("{id} {}", c.name));
                }
                r => {
                    got.push(r);
                    kept.push(c);
                }
            }
        }
        let cases = kept;
        compared += 1;
        queries += cases.len();
        weights += got
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .map(|q| q.weights.weights.len())
            .sum::<usize>();
        for (q, c) in got.iter().zip(&cases) {
            // Searches with 35 stats required or ruled out are not the
            // session's: it takes 10 of each
            if let Ok(q) = q
                && c.filters.required.len() <= 10
            {
                let url = build_url("xbox", "A League Of Some Length", &query_id(&q.json()));
                links.push((url.len(), q.stats.len(), format!("{id} {}", c.name)));
            }
        }
        let answers =
            ask(&oracle, &id, &xml, &cases).unwrap_or_else(|e| panic!("{id}: oracle: {e}"));
        for (c, a) in cases.iter().zip(&answers) {
            if a.as_ref().is_ok_and(upstream_fails) {
                failing.push(format!("{id} {}", c.name));
            }
        }
        let mut fail = differences(&got, &cases, &answers);
        // Upstream changes shared skill data for good, so a build loaded
        // earlier can change the oracle's answers: a build that differs is
        // asked of a fresh oracle, and aligned when that one agrees
        if !fail.is_empty() {
            oracle = Session::oracle(&upstream_src()).unwrap_or_else(|e| panic!("{e}"));
            let answers =
                ask(&oracle, &id, &xml, &cases).unwrap_or_else(|e| panic!("{id}: oracle: {e}"));
            if differences(&got, &cases, &answers).is_empty() {
                aligned.push(id.clone());
                fail.clear();
            }
        }
        if !fail.is_empty() {
            let n = fail.len();
            fail.truncate(if filter.is_empty() { 20 } else { 500 });
            failures.push(format!(
                "{id}: {n} differences\n    {}",
                fail.join("\n    ")
            ));
        }
    }
    let skipped: usize = skips.values().map(Vec::len).sum();
    eprintln!(
        "{compared} builds, {queries} queries, {weights} weights compared, {skipped} skipped: {skips:?}"
    );
    eprintln!("aligned with a fresh oracle: {aligned:?}");
    eprintln!("searches upstream fails to make (variant groups): {failing:?}");
    links.sort();
    let long = links.iter().filter(|l| l.0 > MAX_LINK).count();
    let median = links.get(links.len() / 2).map(|l| l.0);
    let longest = links.last();
    eprintln!("links: median {median:?}, longest {longest:?}, {long} over {MAX_LINK}");
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
