//! The typed engine's commands give the oracle's JSON, for
//! every corpus build. `SESSION_FILTER=<substring>[,<substring>…]` limits the builds,
//! `SESSION_ALL=1` runs the phases that take every nth build on all of them.

use serde_json::{Value as J, json};
use session::typed::{TypedData, TypedSession};
// The typed engine with its reference kept in step, under the name the
// tests were written with
use session::{Paired as Dispatcher, Session};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn src() -> PathBuf {
    root().join("upstream/PathOfBuilding/src")
}

/// The XML builds of `corpus/corpus.toml`, by id
fn corpus() -> Vec<(String, PathBuf)> {
    let filter = std::env::var("SESSION_FILTER").unwrap_or_default();
    let mut out = corpus_files();
    out.retain(|(id, _)| filter.split(',').any(|f| id.contains(f)));
    out
}

/// The step of a phase that takes every `n`th build: 1 with `SESSION_ALL`,
/// as the nightly sets it, for every build
fn every(n: usize) -> usize {
    if std::env::var("SESSION_ALL").is_ok() {
        1
    } else {
        n
    }
}

/// Every build file of the corpus
fn corpus_files() -> Vec<(String, PathBuf)> {
    let text = std::fs::read_to_string(root().join("corpus/corpus.toml")).unwrap();
    let value = |l: &str| {
        l.split_once('=')
            .map(|(_, v)| v.trim().trim_matches('"').to_string())
    };
    let (mut out, mut id, mut first, mut count) = (Vec::new(), None, 0, 0);
    for l in text.lines().map(str::trim) {
        if l.starts_with("id =") {
            id = value(l);
        } else if l.starts_with("path =") {
            out.push((id.take().unwrap(), root().join(value(l).unwrap())));
        } else if l.starts_with("first_seed =") {
            first = value(l).unwrap().parse().unwrap();
        } else if l.starts_with("count =") {
            count = value(l).unwrap().parse().unwrap();
        }
    }
    for seed in first..first + count {
        out.push((
            format!("gen-{seed:04}"),
            root().join(format!("corpus/generated/gen-{seed:04}.xml")),
        ));
    }
    out.retain(|(_, p)| p.extension().is_some_and(|e| e == "xml"));
    out
}

fn answer(r: Result<String, String>, what: &str) -> J {
    let text = r.unwrap_or_else(|e| panic!("{what}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{what}: {e}: {text}"))
}

/// Where two JSON values differ, as paths, in their canonical forms
/// ([`unordered`])
fn diff(a: &J, b: &J, path: &str, out: &mut Vec<String>) {
    let (mut a, mut b) = (a.clone(), b.clone());
    unordered(&mut a);
    unordered(&mut b);
    diff_values(&a, &b, path, out)
}

/// What upstream gives in `pairs` order over string or table keys, which
/// LuaJIT does not reproduce between runs (its string hash is seeded per
/// process), in a canonical order: breakdown rows, tree connectors, the
/// base-type lines of an item's text (`{variant:..}` runs), the party's
/// enemy modifiers and exported mods (`<value>|Skill:..` runs). Build codes are compared decoded (zlib and miniz
/// compress differently).
/// The key upstream sorts a control's list of mods by (the first line with
/// numbers and ranges as `$`, `ItemsTab`'s corruption and crafting popups);
/// entries with equal keys come in `pairs` order
fn mod_list_key(l: &J) -> String {
    let s = l.as_str().unwrap_or("").to_lowercase();
    let s = s.split('/').next().unwrap_or("").to_string();
    let s = engine::pat::gsub(&s, "%(.-%)", "$");
    let s = engine::pat::gsub(&s, "[%+%-%%]", "");
    engine::pat::gsub(&s, "%d+", "$")
}

fn unordered(v: &mut J) {
    // A comma list in curse slot order, which follows `pairs` over the
    // party's curse names
    let sort_list = |s: &mut String| {
        let mut parts: Vec<&str> = s.split(", ").collect();
        parts.sort_unstable();
        *s = parts.join(", ");
    };
    match v {
        J::Object(m) => {
            if let Some(J::String(s)) = m.get_mut("CurseList") {
                sort_list(s);
            }
            if m.get("label").and_then(J::as_str) == Some("Curses and Debuffs")
                && let Some(J::Array(cells)) = m.get_mut("cells")
            {
                for c in cells {
                    if let Some(J::String(s)) = c.get_mut("text") {
                        sort_list(s);
                    }
                }
            }
            // Timeless jewel seeds whose totals differ only by the order
            // their weights were added in (the radius' `pairs` order)
            if m.get("class").and_then(J::as_str) == Some("TimelessJewelListControl")
                && let Some(J::Array(a)) = m.get_mut("list")
            {
                a.sort_by_key(|r| r.to_string());
                m.remove("sel");
            }
            // The two legion passives "Minion Attack and Cast Speed" an
            // abyss jewel replaces a node with: each stat line has the same
            // `(2-3)` range, which `BuildAllDependsAndPaths` fills with the
            // roll of whichever stat `pairs(changedNode.stats)` visits
            // first, so both lines carry one of the node's two rolls
            if m.get("name").and_then(J::as_str) == Some("Minion Attack and Cast Speed")
                && let Some(J::Array(a)) = m.get_mut("stats")
                && a.len() == 2
            {
                let roll = |l: &J, stat: &str| {
                    l.as_str()?
                        .strip_prefix("Minions have ")?
                        .strip_suffix(stat)?
                        .parse::<u32>()
                        .ok()
                };
                if let (Some(x), Some(y)) = (
                    roll(&a[0], "% increased Attack Speed"),
                    roll(&a[1], "% increased Cast Speed"),
                ) && x == y
                {
                    a[0] = json!("Minions have #% increased Attack Speed");
                    a[1] = json!("Minions have #% increased Cast Speed");
                }
            }
            for (k, x) in m.iter_mut() {
                if k == "code"
                    && let Some(xml) = x.as_str().and_then(session::dispatch::decode_build_code)
                {
                    *x = J::String(xml);
                }
                // LuaJIT names what it indexed; the oracle does not
                if k == "error"
                    && let J::String(e) = x
                    && let Some(i) = e.find("attempt to index ")
                    && e.ends_with("(a nil value)")
                {
                    *e = format!("{}attempt to index a nil value", &e[..i]);
                }
                unordered(x);
                // A timeless jewel seed's node names, which upstream lists
                // in the `pairs` order of the tree data's string keys
                if k == "lines"
                    && let J::Array(a) = x
                {
                    let text = |l: &J| l["text"].as_str().unwrap_or("").to_string();
                    let mut i = 0;
                    while i < a.len() {
                        if !text(&a[i]).starts_with("^8                ") {
                            i += 1;
                            continue;
                        }
                        let start = i;
                        i += 1;
                        while i < a.len() && text(&a[i]).starts_with("                ") {
                            i += 1;
                        }
                        let mut names: Vec<String> = a[start..i]
                            .iter()
                            .map(|l| text(l).trim_start_matches("^8").to_string())
                            .collect();
                        names.sort();
                        for (k, n) in names.into_iter().enumerate() {
                            let n = if k == 0 { format!("^8{n}") } else { n };
                            a[start + k]["text"] = J::String(n);
                        }
                    }
                }
                // A unique's flavour text, which upstream picks in `pairs`
                // order when it has several
                if k == "lines"
                    && let J::Array(a) = x
                    && let Some(alt) = ALTERNATES.get()
                {
                    let text = |l: &J| l["text"].as_str().unwrap_or("").to_string();
                    let mut i = 0;
                    while i < a.len() {
                        let found = alt.flavours.iter().find(|(f, _)| {
                            a.len() - i >= f.len()
                                && f.iter()
                                    .enumerate()
                                    .all(|(j, l)| text(&a[i + j]) == format!("^xAF6025{l}"))
                        });
                        let Some((f, first)) = found else {
                            i += 1;
                            continue;
                        };
                        let model = a[i].clone();
                        let lines: Vec<J> = first
                            .iter()
                            .map(|l| {
                                let mut m = model.clone();
                                m["text"] = J::String(format!("^xAF6025{l}"));
                                m
                            })
                            .collect();
                        let n = lines.len();
                        a.splice(i..i + f.len(), lines);
                        i += n;
                    }
                }
                // A weapon that uses both hand slots compared in a weapon
                // slot while the other holds one too, or a ring that forbids
                // other rings in a ring slot: each disables the other, and `calcs.initEnv` breaks the cycle starting from
                // the slot `pairs(itemDisablers)` gives first
                if k == "lines"
                    && let J::Array(a) = x
                    && let Some(slots) = a.iter().find_map(|l| match l["text"].as_str()? {
                        "^x8888FFUses both hand slots" => Some(" Weapon "),
                        "^x8888FFCan't use other Rings" => Some(" Ring "),
                        _ => None,
                    })
                {
                    let text = |l: &J| l["text"].as_str().unwrap_or("").to_string();
                    let header = |t: &str| {
                        t.starts_with("^7Equipping this item in ")
                            || t.starts_with("^7Removing this item from ")
                    };
                    let mut keep = Vec::new();
                    let mut dropping = false;
                    for l in a.drain(..) {
                        let t = text(&l);
                        if header(&t) || l.get("separator").is_some() {
                            dropping = header(&t) && t.contains(slots);
                        }
                        if !dropping {
                            keep.push(l);
                        }
                    }
                    *a = keep;
                }
                if k == "sourceName"
                    && let J::String(n) = x
                    && let Some(short) = ALTERNATES.get().and_then(|a| a.variants.get(n.as_str()))
                {
                    *n = short.clone();
                }
                // A control's list of mods, which upstream gathers in
                // `pairs` order and sorts by the first line with numbers
                // and ranges as `$` (`ItemsTab`'s corruption and crafting
                // popups): ties in either order
                if k == "list"
                    && let J::Array(a) = x
                    && a.len() > 1
                    && a.iter().all(J::is_string)
                {
                    let norm = mod_list_key;
                    let mut i = 0;
                    while i < a.len() {
                        let mut j = i + 1;
                        while j < a.len() && norm(&a[j]) == norm(&a[i]) {
                            j += 1;
                        }
                        a[i..j].sort_by_key(|l| l.to_string());
                        i = j;
                    }
                }
                // Connectors between two nodes that both link to the other
                // keep the direction of the node `pairs(tree.nodes)`
                // visits first; the nodes' table has a string key too
                if k == "connectors"
                    && let J::Array(a) = x
                {
                    for c in a.iter_mut() {
                        if let (Some(p), Some(q)) = (c["a"].as_u64(), c["b"].as_u64())
                            && p > q
                        {
                            c["a"] = json!(q);
                            c["b"] = json!(p);
                        }
                    }
                }
                if (k == "rows" || k == "connectors")
                    && let J::Array(a) = x
                {
                    a.sort_by_key(|r| r.to_string());
                }
            }
        }
        J::Array(a) => a.iter_mut().for_each(unordered),
        // `data.gemForSkill` names whichever alternate Vaal Righteous Fire
        // `pairs(data.gems)` sets up last
        J::String(s)
            if s.contains("Vaal Righteous Fire of Arcane Devotion")
                || s.contains("VaalRighteousFireAltX") =>
        {
            *s = s
                .replace(
                    "Vaal Righteous Fire of Arcane Devotion",
                    "Vaal Righteous Fire",
                )
                .replace("VaalRighteousFireAltX", "VaalRighteousFire");
            unordered(v);
        }
        // `data.gemForSkill` names whichever gem sharing a granted effect
        // `pairs(data.gems)` sets up last
        J::String(s)
            if ALTERNATES
                .get()
                .is_some_and(|alt| alt.gems.iter().any(|(n, _)| s.contains(n.as_str()))) =>
        {
            for (n, short) in &ALTERNATES.get().unwrap().gems {
                if s.contains(n.as_str()) {
                    *s = s.replace(n.as_str(), short);
                }
            }
            unordered(v);
        }
        J::String(s) if s.contains('\n') => {
            let mut lines: Vec<&str> = s.split('\n').collect();
            let enemy_mods = s.starts_with("^7-----");
            let mut i = 0;
            while i < lines.len() {
                let group = |l: &str| {
                    if enemy_mods {
                        !l.starts_with("---") && !l.starts_with("^7---")
                    } else {
                        l.trim_start().starts_with("{variant:") || l.contains("|Skill:")
                    }
                };
                let start = i;
                while i < lines.len() && group(lines[i]) {
                    i += 1;
                }
                lines[start..i].sort_unstable();
                i += 1;
            }
            *s = lines.join("\n");
        }
        _ => {}
    }
}

fn diff_values(a: &J, b: &J, path: &str, out: &mut Vec<String>) {
    match (a, b) {
        (J::Object(x), J::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                let (u, v) = (x.get(k).unwrap_or(&J::Null), y.get(k).unwrap_or(&J::Null));
                diff_values(u, v, &format!("{path}.{k}"), out);
            }
        }
        (J::Array(x), J::Array(y)) if x.len() == y.len() => {
            for (i, (u, v)) in x.iter().zip(y).enumerate() {
                diff_values(u, v, &format!("{path}[{i}]"), out);
            }
        }
        _ if a != b => out.push(format!("{path}: typed {a}, oracle {b}")),
        _ => {}
    }
}

fn data() -> &'static TypedData {
    let t = Instant::now();
    let data = Box::leak(Box::new(
        TypedData::from_source(&src()).unwrap_or_else(|e| panic!("{e}")),
    ));
    eprintln!("typed data in {:.1?}", t.elapsed());
    ALTERNATES.get_or_init(|| Alternates::of(data));
    data
}

/// What upstream picks in `pairs` order over string keys, so the oracle
/// may pick another of (see [`unordered`])
#[derive(Default)]
struct Alternates {
    /// Gem names sharing a granted effect (`data.gemForSkill` keeps the
    /// one `pairs(data.gems)` sets up last), to the shortest of them
    gems: Vec<(String, String)>,
    /// Skill names of gems sharing a game id (a gem and its transfigured
    /// variants), to the shortest: a breakdown row's source names the
    /// skill whose `Skill:` source `processMod` set last on mods their
    /// skills share, in `pairs(data.skills)` order
    variants: std::collections::HashMap<String, String>,
    /// The skills of curse gems (marks too)
    curse_skills: std::collections::HashSet<String>,
    /// The item bases, and those that are weapons
    bases: std::collections::HashSet<String>,
    weapon_bases: std::collections::HashSet<String>,
    /// A unique's flavour texts but the first, to its first
    /// (`flavourLookup` is read in `pairs` order)
    flavours: Vec<(Vec<String>, Vec<String>)>,
}

static ALTERNATES: std::sync::OnceLock<Alternates> = std::sync::OnceLock::new();

impl Alternates {
    fn of(data: &TypedData) -> Self {
        let mut by_effect: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
        for g in data.game.skills.gems() {
            let names = by_effect.entry(g.granted_effect.id.as_str()).or_default();
            if !names.contains(&g.name.as_str()) {
                names.push(&g.name);
            }
        }
        let mut gems = Vec::new();
        for names in by_effect.values().filter(|n| n.len() > 1) {
            let short = names.iter().min_by_key(|n| (n.len(), **n)).unwrap();
            for n in names.iter().filter(|n| *n != short) {
                gems.push((n.to_string(), short.to_string()));
            }
        }
        // Longer names first, as a shorter one can be part of them
        gems.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
        let mut by_game_id: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
        for g in data.game.skills.gems() {
            by_game_id
                .entry(g.game_id.as_str())
                .or_default()
                .push(&g.granted_effect.name);
        }
        let mut variants = std::collections::HashMap::new();
        for names in by_game_id.values().filter(|n| n.len() > 1) {
            let short = names.iter().min_by_key(|n| (n.len(), **n)).unwrap();
            for n in names {
                variants.insert(n.to_string(), short.to_string());
            }
        }
        let mut flavours = Vec::new();
        for list in data.game.items.flavour_text.values() {
            for (_, t) in list.iter().skip(1) {
                flavours.push((t.clone(), list[0].1.clone()));
            }
        }
        let curse_skills = data
            .game
            .skills
            .gems()
            .iter()
            .filter(|g| g.tags.contains("curse"))
            .map(|g| g.granted_effect.id.clone())
            .collect();
        let weapon_bases = data
            .game
            .items
            .bases()
            .iter()
            .filter(|b| b.weapon.is_some())
            .map(|b| b.name.clone())
            .collect();
        let bases = data
            .game
            .items
            .bases()
            .iter()
            .map(|b| b.name.clone())
            .collect();
        Alternates {
            gems,
            variants,
            curse_skills,
            bases,
            weapon_bases,
            flavours,
        }
    }
}

/// The reference session: upstream on LuaJIT (`oracle/session.lua`)
fn session() -> Session {
    Session::oracle(&src()).unwrap_or_else(|e| panic!("{e}"))
}

/// The phases of `typed_session_matches_oracle`, with the number of
/// shards each splits the corpus into
const PHASES: [(&str, usize); 17] = [
    ("commands", 2),
    ("geometry", 3),
    ("calcs", 3),
    ("tree", 3),
    ("skills", 3),
    ("save", 3),
    ("items", 3),
    ("config", 3),
    ("tooltips", 3),
    ("party", 2),
    ("new", 1),
    ("overlays", 2),
    ("power", 2),
    ("variants", 2),
    ("nodepower", 2),
    ("specs", 3),
    ("compare", 3),
];

/// The typed engine's commands against the oracle's: the
/// sidebar and outputs, the tree's geometry, the Calcs tab, tree, skills
/// and item edits, the saved files and the tooltips, each over the corpus. Each phase runs on shards of the
/// corpus, each in a process of its own with one data and one oracle
/// session (`testkit::run_shards`). `SESSION_PHASES=calcs,tree` runs only these,
/// `SESSION_SHARDS=<n>` splits each phase in `n` shards.
#[test]
fn typed_session_matches_oracle() {
    let test = "typed_session_matches_oracle";
    let Some(shard) = testkit::shard() else {
        let phases = std::env::var("SESSION_PHASES").unwrap_or_default();
        let run = |p: &str| phases.is_empty() || phases.split(',').any(|x| x == p);
        let count: Option<usize> = std::env::var("SESSION_SHARDS")
            .ok()
            .and_then(|s| s.parse().ok());
        let shards: Vec<String> = PHASES
            .iter()
            .filter(|(p, _)| run(p))
            .flat_map(|&(p, n)| {
                let n = count.unwrap_or(n);
                (0..n).map(move |k| format!("{p} {k}/{n}"))
            })
            .collect();
        return testkit::run_shards(
            test,
            &shards,
            &[
                " builds",
                " edits",
                " trees",
                "skipped ",
                " compared",
                "aligned ",
                "fell back ",
                "fallback",
            ],
        );
    };
    let (phase, part) = shard.split_once(' ').unwrap();
    let (k, n) = part.split_once('/').unwrap();
    SHARD.set((k.parse().unwrap(), n.parse().unwrap())).unwrap();
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    at_build(&mut d, "");
    match phase {
        "commands" => commands_match(data, &mut d),
        "geometry" => geometry_matches(&mut d),
        "calcs" => calcs_match(data, &mut d, corpus_xml()),
        "variants" => calcs_match(data, &mut d, breakdown_variants()),
        "tree" => {
            tree_edits_match(&mut d, corpus_xml());
            tree_controls_match(&mut d);
        }
        "specs" => tree_edits_match(&mut d, spec_variants()),
        "skills" => skills_edits_match(&mut d),
        "save" => saves_match(&mut d),
        "items" => items_edits_match(data, &mut d),
        "config" => config_edits_match(&mut d),
        "tooltips" => tooltips_match(data, &mut d),
        "overlays" => overlays_match(data, &mut d),
        "party" => party_match(data, &mut d),
        "new" => new_build_matches(&mut d),
        "power" => power_sorts_match(&mut d),
        "nodepower" => node_power_match(data, &mut d),
        "compare" => compare_tab_matches(data, &mut d),
        _ => panic!("unknown phase {phase}"),
    }
    at_build(&mut d, "");
    report_fallbacks(phase);
}

/// Loads builds with every active skill that has a global effect, one per
/// socket group, once for each kind of weapons, as a skill the weapons cannot
/// use is not calculated. Upstream sets a skill's `hasGlobalEffect` when a
/// calculation first looks a stat of it up in `data.skillStatMap`, and
/// `GemSelectControl` gives a gem without it the build's DPS instead of
/// calculating it: on the oracle, its list then no longer depends on what
/// the process calculated before (the typed engine has the flags from the
/// load, `vaal_global_effect_matches_after_the_first_calculation`)
fn calculate_global_skills(d: &mut Dispatcher) {
    let mut groups = String::new();
    for g in data().game.skills.gems() {
        let e = &g.granted_effect;
        if e.has_global_effect && !e.support && !e.unsupported {
            groups += &format!(
                "<Skill enabled=\"true\" mainActiveSkill=\"1\"><Gem gemId=\"{}\" variantId=\"{}\" skillId=\"{}\" level=\"20\" quality=\"20\" enabled=\"true\" enableGlobal1=\"true\" enableGlobal2=\"true\" count=\"1\"/></Skill>",
                g.game_id, g.variant_id, e.id
            );
        }
    }
    for (main, off) in [
        ("Rusted Hatchet", "Rusted Sword"),
        ("Rusted Hatchet", "Splintered Tower Shield"),
        ("Rusted Sword", "Splintered Tower Shield"),
        ("Driftwood Club", "Splintered Tower Shield"),
        ("Driftwood Sceptre", "Splintered Tower Shield"),
        ("Nailed Fist", "Nailed Fist"),
        ("Glass Shank", "Glass Shank"),
        ("Driftwood Wand", "Driftwood Wand"),
        ("Crude Bow", ""),
        ("Gnarled Branch", ""),
    ] {
        let (mut items, mut slots) = (String::new(), String::new());
        for (i, base) in [main, off]
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.is_empty())
        {
            let i = i + 1;
            items += &format!("<Item id=\"{i}\">Rarity: NORMAL\n{base}\n</Item>");
            slots += &format!("<Slot name=\"Weapon {i}\" itemId=\"{i}\"/>");
        }
        let xml = format!(
            "<PathOfBuilding><Build level=\"100\" targetVersion=\"3_0\" mainSocketGroup=\"1\" className=\"Scion\"/><Skills>{groups}</Skills><Items activeItemSet=\"1\">{items}<ItemSet id=\"1\">{slots}</ItemSet></Items></PathOfBuilding>"
        );
        let load = json!({"cmd": "loadXml", "xml": xml}).to_string();
        let r = answer(d.reference_request(&load), "global skills");
        assert!(r.get("error").is_none(), "global skills: {r}");
        let items = answer(d.reference_request(r#"{"cmd":"items"}"#), "items");
        let slots = items["ok"]["slots"].as_array().unwrap();
        let held = |name: &str| {
            slots
                .iter()
                .any(|s| s["name"] == name && s["item"].is_u64())
        };
        assert!(
            held("Weapon 1") && held("Weapon 2") != off.is_empty(),
            "{main} and {off} are not equipped"
        );
    }
}

/// The Skills tab's gem dropdown sorted by DPS (`gemList` of a group's
/// gem slot: `GemSelectControl`'s list, each gem's DPS in the slot) and the
/// Items tab's item databases (`controls` of `items.uniqueDB` sorted by a
/// stat and searched, its inputs, `items.rareDB` searched) give the
/// oracle's, on every eighth corpus build ([`every`])
/// Power stats the anoint popup is sorted by per build, and its rows
/// hovered after each
const ANOINT_SORTS: usize = 4;
const ANOINT_ROWS: usize = 3;

fn power_sorts_match(d: &mut Dispatcher) {
    calculate_global_skills(d);
    let (mut failures, mut compared, mut items_compared) = (Vec::new(), 0, 0);
    let mut anoints_compared = 0;
    let (mut t_typed, mut t_tr) = (Duration::ZERO, Duration::ZERO);
    let builds: Vec<_> = corpus().into_iter().step_by(every(8)).collect();
    for (n, (id, path)) in mine(builds).into_iter().enumerate() {
        at_build(d, &id);
        let xml = std::fs::read_to_string(&path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
        let group = skills["ok"]["mainSocketGroup"].as_f64().unwrap_or(1.0);
        let gems = skills["ok"]["groups"][group as usize - 1]["gems"]
            .as_array()
            .map_or(0, Vec::len);
        let slot = if n % 2 == 0 && gems >= 2 { 2 } else { gems + 1 };
        let req = json!({"cmd": "gemList", "group": group, "slot": slot}).to_string();
        d.typed_error = None;
        let t = Instant::now();
        let typed = answer(d.request(&req), "typed gemList");
        t_typed += t.elapsed();
        if let Some(e) = d.typed_error.take() {
            failures.push(format!("{id}: gemList fell back: {e}"));
            continue;
        }
        let t = Instant::now();
        let tr = answer(d.reference_request(&req), "oracle gemList");
        t_tr += t.elapsed();
        if let Ok(dir) = std::env::var("SESSION_DUMP") {
            for (k, v) in [("typed", &typed), ("oracle", &tr)] {
                std::fs::write(format!("{dir}/{id}-{k}.json"), v.to_string()).unwrap();
            }
        }
        let (mut typed, mut tr) = (typed, tr);
        // `GemSelectControl` calculates the candidates in `pairs` order of
        // their ids, and a mirage (`CalcMirages`) picks its skill from the
        // global cache by socket slot, where the candidates calculated
        // before left theirs: on the oracle, which LuaJIT's string hash
        // decides, so the candidates of builds with one are compared
        // without their DPS (and their order, which follows it)
        let mirage = [
            "The Saviour",
            "Tawhoa's Felling",
            "SupportMirageArcher",
            "GeneralsCry",
        ]
        .iter()
        .any(|m| xml.contains(m));
        // A mirage among the candidates (General's Cry, Mirage Archer)
        // picks from the same cache: on any build, so these candidates
        // are left out
        let mirage_gem = |g: &J| {
            let id = g["id"].as_str().unwrap_or("");
            id.contains("GeneralsCry") || id.contains("MirageArcher")
        };
        for v in [&mut typed, &mut tr] {
            if let Some(a) = v["ok"]["gems"].as_array_mut() {
                a.retain(|g| !mirage_gem(g));
                if mirage {
                    for g in a.iter_mut() {
                        if let Some(o) = g.as_object_mut() {
                            o.remove("dps");
                        }
                    }
                    a.sort_by_key(|g| g["id"].to_string());
                }
            }
        }
        let mut out = Vec::new();
        diff(&typed, &tr, &format!("gemList {group}/{slot}"), &mut out);
        if !out.is_empty() {
            let n = out.len();
            out.truncate(10);
            failures.push(format!("{id}: {n} differences\n    {}", out.join("\n    ")));
        }
        compared += 1;
        // The unique database sorted by a stat, its search limiting it to a
        // few items (one a flask), and the rare one searched
        const SEARCHES: [&str; 6] = ["kaom", "atziri", "doryani", "lioneye", "berek", "rigwald"];
        const SORTS: [usize; 5] = [3, 12, 2, 15, 1];
        let edits = [
            json!({"cmd": "control", "path": "items.uniqueDB.search", "text": SEARCHES[n % SEARCHES.len()]}),
            json!({"cmd": "control", "path": "items.uniqueDB.sort", "sel": SORTS[n % SORTS.len()]}),
            json!({"cmd": "control", "path": "items.rareDB.search", "text": "amulet"}),
            // An item type and a league `LoadLeaguesAndTypes` adds
            json!({"cmd": "control", "path": "items.uniqueDB.type", "sel": if n % 4 == 1 { 6 + n % 7 } else { 1 }}),
            json!({"cmd": "control", "path": "items.uniqueDB.league", "sel": if n % 3 == 2 { 3 + n % 5 } else { 1 }}),
            json!({"cmd": "control", "path": "items.rareDB.type", "sel": 6 + n % 9}),
            json!({"cmd": "control", "path": "items.visceraDB.slot", "sel": 15 + n % 4}),
        ];
        for e in &edits {
            let r = answer(d.request(&e.to_string()), "item db control");
            if let Some(err) = d.typed_error.take() {
                failures.push(format!("{id}: {e}: fell back: {err}"));
            }
            assert!(r.get("error").is_none(), "{id}: {e}: {r}");
        }
        let paths = [
            "items.uniqueDB",
            "items.rareDB",
            "items.uniqueDB.sort",
            "items.uniqueDB.search",
            "items.uniqueDB.slot",
            "items.uniqueDB.type",
            "items.uniqueDB.league",
            "items.uniqueDB.requirement",
            "items.uniqueDB.obtainable",
            "items.uniqueDB.searchMode",
            "items.rareDB.search",
            "items.rareDB.sort",
            "items.rareDB.type",
            "items.visceraDB",
            "items.visceraDB.slot",
            "items.visceraDB.type",
            "items.visceraDB.searchMode",
            "items.selectDB",
        ];
        let req = json!({"cmd": "controls", "paths": paths}).to_string();
        // Then with the rare templates and the viscera selected
        for (k, select) in [None, Some(2), Some(3)].into_iter().enumerate() {
            if let Some(sel) = select {
                let e = json!({"cmd": "control", "path": "items.selectDB", "sel": sel});
                answer(d.request(&e.to_string()), "selectDB");
                if let Some(err) = d.typed_error.take() {
                    failures.push(format!("{id}: selectDB fell back: {err}"));
                }
            }
            let t = Instant::now();
            let typed = answer(d.request(&req), "typed item db");
            t_typed += t.elapsed();
            if let Some(e) = d.typed_error.take() {
                failures.push(format!("{id}: item db fell back: {e}"));
                break;
            }
            let t = Instant::now();
            let tr = answer(d.reference_request(&req), "oracle item db");
            t_tr += t.elapsed();
            let mut out = Vec::new();
            diff(&typed, &tr, &format!("itemDb {k}"), &mut out);
            if !out.is_empty() {
                let n = out.len();
                out.truncate(10);
                failures.push(format!(
                    "{id}: {n} item db differences\n    {}",
                    out.join("\n    ")
                ));
            }
            if k == 0 {
                items_compared += typed["ok"]["items.uniqueDB"]["list"]
                    .as_array()
                    .map_or(0, Vec::len);
            }
        }
        // The anoint popup of the equipped amulet sorted by power stats
        // in turn (each notable's power: the calculator with the amulet
        // anointed with it, less without), its first rows hovered (the
        // stats anointing each gives)
        let items = answer(d.request(r#"{"cmd":"items"}"#), "items");
        let amulet = items["ok"]["slots"]
            .as_array()
            .and_then(|s| s.iter().find(|s| s["name"] == "Amulet"))
            .and_then(|s| s["item"].as_f64());
        if let Some(amulet) = amulet {
            let mut out = Vec::new();
            let mut ok = true;
            for e in [
                json!({"cmd": "setDisplayItem", "id": amulet}),
                json!({"cmd": "control", "path": "items.displayItemAnoint", "click": true}),
            ] {
                let r = answer(d.request(&e.to_string()), "anoint popup");
                if let Some(err) = d.typed_error.take() {
                    failures.push(format!("{id}: {e}: fell back: {err}"));
                    ok = false;
                    break;
                }
                if r.get("error").is_some() {
                    ok = false;
                    break;
                }
            }
            let state = answer(d.request(r#"{"cmd":"state"}"#), "state");
            let sorts = state["ok"]["popups"][0]["controls"]
                .as_array()
                .and_then(|c| c.iter().find(|c| c["path"] == "popup.notableDB.sort"))
                .and_then(|c| c["list"].as_array())
                .map_or(0, Vec::len);
            if ok && sorts > 1 {
                for k in 0..ANOINT_SORTS {
                    let sel = 2 + (n * ANOINT_SORTS + k) % (sorts - 1);
                    let e = json!({"cmd": "control", "path": "popup.notableDB.sort", "sel": sel});
                    answer(d.request(&e.to_string()), "anoint sort");
                    if let Some(err) = d.typed_error.take() {
                        failures.push(format!("{id}: {e}: fell back: {err}"));
                        break;
                    }
                    let label = format!("anoint sort {sel}");
                    let r = r#"{"cmd":"state"}"#;
                    let typed = answer(d.request(r), "typed state");
                    let tr = answer(d.reference_request(r), "oracle state");
                    diff(&typed, &tr, &label, &mut out);
                    for index in 1..=ANOINT_ROWS {
                        let r = json!({"cmd": "controlTooltip", "path": "popup.notableDB", "index": index})
                            .to_string();
                        let typed = answer(d.request(&r), "typed anoint tooltip");
                        let tr = answer(d.reference_request(&r), "oracle anoint tooltip");
                        diff(&typed, &tr, &format!("{label} {r}"), &mut out);
                    }
                    anoints_compared += 1;
                }
            }
            answer(d.request(r#"{"cmd":"closePopup"}"#), "closePopup");
            d.typed_error = None;
            if !out.is_empty() {
                let k = out.len();
                out.truncate(10);
                failures.push(format!(
                    "{id}: {k} anoint differences\n    {}",
                    out.join("\n    ")
                ));
            }
        }
    }
    eprintln!(
        "{compared} gem lists and item databases compared ({items_compared} unique rows), {anoints_compared} anoint sorts: typed {t_typed:.1?}, oracle {t_tr:.1?}"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Node tooltips of tattooed nodes and of the nodes timeless jewels
/// conquer, which the corpus has none of: the builds of
/// `equivalence::variants` (tattoos; a build with each timeless jewel)
fn overlays_match(data: &'static TypedData, d: &mut Dispatcher) {
    const JEWELS: [&str; 11] = [
        "Glorious Vanity",
        "Lethal Pride",
        "Brutal Restraint",
        "Militant Faith",
        "Elegant Hubris",
        "Heroic Tragedy",
        "Festering Vengeance",
        "Extinguishing Grasp",
        "Baleful Dominion",
        "Destructive Aspiration",
        "Reclaimed Malevolence",
    ];
    let mut eq = equivalence::typed_build::TypedData::load();
    let mut seen = std::collections::HashSet::new();
    let mut builds = equivalence::variants::tattoo_variants(&mut eq);
    builds.extend(
        equivalence::variants::timeless_variants(&mut eq)
            .into_iter()
            .filter(|(id, _)| seen.insert(id.split('-').nth(1).unwrap_or("").to_string())),
    );
    let tree = data.tree(data.game.latest_tree_version()).unwrap();
    let (mut failures, mut compared, mut aligned) = (Vec::new(), 0, Vec::new());
    for (id, xml) in mine(builds) {
        at_build(d, &id);
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let state = answer(d.request(r#"{"cmd":"treeState"}"#), "treeState");
        let alloc: Vec<u32> = state["ok"]["alloc"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_u64().map(|v| v as u32))
            .collect();
        // The tattooed nodes
        let attr = |e: &str, k: &str| -> Option<String> {
            Some(
                e.split(&format!("{k}=\""))
                    .nth(1)?
                    .split('"')
                    .next()?
                    .to_string(),
            )
        };
        let mut nodes: Vec<u32> = xml
            .split("<Override ")
            .skip(1)
            .filter_map(|o| attr(o, "nodeId")?.parse().ok())
            .collect();
        // The nodes in the radius of the sockets with timeless jewels
        let timeless: Vec<String> = xml
            .split("<Item ")
            .skip(1)
            .filter(|i| {
                JEWELS
                    .iter()
                    .any(|j| i.split("</Item>").next().unwrap_or("").contains(j))
            })
            .filter_map(|i| attr(i, "id"))
            .collect();
        for sock in xml.split("<Socket ").skip(1) {
            if !attr(sock, "itemId").is_some_and(|i| timeless.contains(&i)) {
                continue;
            }
            let Some(radius) = attr(sock, "nodeId")
                .and_then(|n| n.parse::<u32>().ok())
                .and_then(|n| tree.node(n)?.nodes_in_radius.as_ref()?.last())
            else {
                continue;
            };
            let (on, off): (Vec<u32>, Vec<u32>) = radius.iter().partition(|n| alloc.contains(n));
            nodes.extend(on);
            nodes.extend(off.into_iter().step_by(every(8)));
        }
        nodes.sort_unstable();
        nodes.dedup();
        let mut out = Vec::new();
        let mut recheck = Vec::new();
        for n in nodes {
            let req = json!({"cmd": "nodeTooltip", "id": n}).to_string();
            let typed = answer(d.request(&req), "typed");
            let tr = answer(d.reference_request(&req), "oracle");
            let mut lines = Vec::new();
            diff(&typed, &tr, &req, &mut lines);
            if !lines.is_empty() {
                recheck.push((req, typed, lines));
            }
            compared += 1;
        }
        // `ReplaceNode` wipes the reminder text a node reads from the
        // shared tree node (`wipeTable(old.reminderText)`), for every later
        // build of the process: a tooltip that differs is asked again of a
        // fresh oracle session, and aligned when that one agrees
        if !recheck.is_empty() {
            let fresh = session();
            let load = json!({"cmd": "loadXml", "xml": xml}).to_string();
            answer(fresh.request(&load), "fresh load");
            for (req, typed, lines) in recheck {
                let tr = answer(fresh.request(&req), "fresh");
                let mut again = Vec::new();
                diff(&typed, &tr, &req, &mut again);
                if again.is_empty() {
                    aligned.push(format!("{id}: {req}"));
                } else {
                    out.extend(lines);
                }
            }
        }
        // The tattooed spec copied in Manage Passive Trees, then switched to
        if xml.contains("<Override ") {
            let specs = answer(d.request(r#"{"cmd":"treeSpecs"}"#), "treeSpecs");
            let active = specs["ok"]["active"].clone();
            for r in [
                json!({"cmd": "control", "path": "items.specButton", "click": true}),
                json!({"cmd": "control", "path": "popup.1", "sel": active, "click": true}),
                json!({"cmd": "control", "path": "popup.1.copy", "click": true}),
                json!({"cmd": "popupButton", "name": "save"}),
            ] {
                answer(d.request(&r.to_string()), "copy tree");
                assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            }
            let n = specs["ok"]["list"].as_array().map_or(1, Vec::len) + 1;
            let r = json!({"cmd": "selectTreeSpec", "index": n}).to_string();
            answer(d.request(&r), "selectTreeSpec");
            compare_views(
                d,
                &["treeSpecs", "treeState", "state", "outputs"],
                &format!("{id} tattooed copy"),
                &mut out,
            );
            compare_saves(d, &format!("{id} tattooed copy"), &mut out);
            answer(d.request(r#"{"cmd":"closePopup"}"#), "closePopup");
            assert!(d.typed_active(), "{id} closePopup: {:?}", d.typed_error);
            // The copy's tattoos removed while the first tree keeps its own,
            // then the first tree's tattooed nodes: `ReplaceNode` empties
            // the tattoo's shared reminder text only where the load's
            // `BuildAllDependsAndPaths` already did
            for r in [
                json!({"cmd": "control", "path": "tree.reset", "click": true}),
                json!({"cmd": "popupButton", "name": "removeTattoo"}),
            ] {
                answer(d.request(&r.to_string()), "remove the copy's tattoos");
                assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            }
            let label = format!("{id} the copy's tattoos removed");
            compare_views(d, &["treeState", "state", "outputs"], &label, &mut out);
            let r = json!({"cmd": "selectTreeSpec", "index": active}).to_string();
            answer(d.request(&r), "selectTreeSpec");
            compare_views(
                d,
                &["treeSpecs", "treeState", "state", "outputs"],
                &label,
                &mut out,
            );
            for o in xml.split("<Override ").skip(1) {
                let Some(n) = attr(o, "nodeId") else { continue };
                let req =
                    json!({"cmd": "nodeTooltip", "id": n.parse::<u32>().unwrap()}).to_string();
                let typed = answer(d.request(&req), "typed");
                let tr = answer(d.reference_request(&req), "oracle");
                diff(&typed, &tr, &format!("{label} first tree {req}"), &mut out);
                compared += 1;
            }
            compare_saves(d, &label, &mut out);
            // The build again, its tattoos removed (Reset Tree/Tattoos'
            // Remove All Tattoos)
            let steps = [
                json!({"cmd": "loadXml", "xml": xml}),
                json!({"cmd": "control", "path": "tree.reset", "click": true}),
                json!({"cmd": "popupButton", "name": "removeTattoo"}),
            ];
            for r in &steps {
                answer(d.request(&r.to_string()), "remove tattoos");
                assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            }
            answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
            let label = format!("{id} tattoos removed");
            compare_views(
                d,
                &["treeState", "state", "outputs", "tree"],
                &label,
                &mut out,
            );
            compare_saves(d, &label, &mut out);
            // The nodes' tooltips; a fresh oracle session for those the
            // process-wide reminder text wipe changed
            let tattooed: Vec<u32> = xml
                .split("<Override ")
                .skip(1)
                .filter_map(|o| attr(o, "nodeId")?.parse().ok())
                .collect();
            let mut recheck = Vec::new();
            for n in tattooed {
                let req = json!({"cmd": "nodeTooltip", "id": n}).to_string();
                let typed = answer(d.request(&req), "typed");
                let tr = answer(d.reference_request(&req), "oracle");
                let mut lines = Vec::new();
                diff(&typed, &tr, &format!("{label} {req}"), &mut lines);
                if !lines.is_empty() {
                    recheck.push((req, typed, lines));
                }
            }
            if !recheck.is_empty() {
                let fresh = session();
                for r in &steps {
                    answer(fresh.request(&r.to_string()), "fresh");
                }
                for (req, typed, lines) in recheck {
                    let tr = answer(fresh.request(&req), "fresh");
                    let mut again = Vec::new();
                    diff(&typed, &tr, &req, &mut again);
                    if again.is_empty() {
                        aligned.push(format!("{label}: {req}"));
                    } else {
                        out.extend(lines);
                    }
                }
            }
        }
        // The tattooed tree copied and converted to an older version with
        // tattoos (the version drop-down's Copy + Convert): the copy keeps
        // the tattoos (`RestoreUndoState`'s `hashOverrides`)
        if xml.contains("<Override ") {
            let versions = &data.game.tree_versions;
            let sel = versions.iter().position(|v| v.as_str() == "3_25").unwrap() + 1;
            let label = format!("{id} converted to 3_25");
            for r in [
                json!({"cmd": "loadXml", "xml": xml}),
                json!({"cmd": "control", "path": "tree.versionSelect", "sel": sel}),
                json!({"cmd": "popupButton", "name": "convertCopy"}),
                json!({"cmd": "closePopup"}),
            ] {
                answer(d.request(&r.to_string()), "convert");
                assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            }
            compare_views(
                d,
                &["treeSpecs", "treeState", "state", "outputs", "tree"],
                &label,
                &mut out,
            );
            for o in xml.split("<Override ").skip(1) {
                let Some(n) = attr(o, "nodeId") else { continue };
                let req =
                    json!({"cmd": "nodeTooltip", "id": n.parse::<u32>().unwrap()}).to_string();
                let typed = answer(d.request(&req), "typed");
                let tr = answer(d.reference_request(&req), "oracle");
                diff(&typed, &tr, &format!("{label} {req}"), &mut out);
                compared += 1;
            }
            compare_saves(d, &label, &mut out);
        }
        if !out.is_empty() {
            let n = out.len();
            out.truncate(4);
            for l in &mut out {
                if let Some((at, _)) = l.char_indices().nth(600) {
                    l.truncate(at);
                }
            }
            failures.push(format!("{id} ({n}):\n  {}", out.join("\n  ")));
        }
    }
    spec_versions_match(d, &mut failures);
    eprintln!(
        "{compared} overlay node tooltips compared, aligned with a fresh oracle session {}:\n{}",
        aligned.len(),
        aligned.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Corpus builds with a copy of their active spec on other tree versions,
/// which the corpus has none of: switching to each and back gives the
/// oracle's sidebar, outputs, tree, items and file
fn spec_versions_match(d: &mut Dispatcher, failures: &mut Vec<String>) {
    let builds: Vec<(String, String)> = mine(corpus())
        .into_iter()
        .step_by(every(8))
        .map(|(id, path)| (id, std::fs::read_to_string(&path).unwrap()))
        .collect();
    for (id, xml) in builds {
        // The active spec, copied on two other versions
        let Some(start) = xml.find("<Spec ") else {
            continue;
        };
        let tag_end = start + xml[start..].find('>').unwrap();
        let end = if xml.as_bytes()[tag_end - 1] == b'/' {
            tag_end + 1
        } else {
            start + xml[start..].find("</Spec>").unwrap() + "</Spec>".len()
        };
        let spec = &xml[start..end];
        let copies: String = ["3_15", "3_25"]
            .iter()
            .map(|v| {
                let mut c = spec.to_string();
                if let Some(at) = c.find("treeVersion=\"") {
                    let e = at + c[at + 13..].find('"').unwrap() + 14;
                    c.replace_range(at..e, &format!("treeVersion=\"{v}\""));
                }
                c
            })
            .collect();
        let xml = format!("{}{copies}{}", &xml[..end], &xml[end..]);
        let id = format!("{id}-spec-versions");
        at_build(d, &id);
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let specs = answer(d.request(r#"{"cmd":"treeSpecs"}"#), "treeSpecs");
        let n = specs["ok"]["list"].as_array().map_or(1, Vec::len);
        let active = specs["ok"]["active"].as_u64().unwrap_or(1) as usize;
        let (mut out, mut broken) = (Vec::new(), false);
        for to in [n - 1, n, active] {
            let req = json!({"cmd": "selectTreeSpec", "index": to}).to_string();
            answer(d.request(&req), "selectTreeSpec");
            if !d.typed_active() {
                break;
            }
            answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
            // A copy upstream cannot show (nodes its tree version lacks)
            let probe = answer(d.reference_request(r#"{"cmd":"state"}"#), "state");
            if probe.get("error").is_some() {
                eprintln!("{id}: spec {to} fails in the oracle: {}", probe["error"]);
                broken = true;
                break;
            }
            for c in ["state", "outputs", "treeState", "items", "treeSpecs"] {
                let q = json!({ "cmd": c }).to_string();
                let t = answer(d.request(&q), c);
                let tr = answer(d.reference_request(&q), c);
                diff(&t, &tr, &format!("spec {to}: {c}"), &mut out);
            }
        }
        if broken {
            continue;
        }
        if out.is_empty() && d.typed_active() {
            compare_saves(d, "after the spec switches", &mut out);
        }
        if !out.is_empty() {
            let k = out.len();
            out.truncate(4);
            for l in &mut out {
                if let Some((at, _)) = l.char_indices().nth(600) {
                    l.truncate(at);
                }
            }
            failures.push(format!("{id} ({k}):\n  {}", out.join("\n  ")));
        }
    }
}

/// The fallbacks the typed session still has, as substrings of their
/// reasons: any other fails the test. Remove one once it is typed.
const KNOWN_FALLBACKS: &[&str] = &[
    // Upstream fails the rebuild after two cluster subgraphs shared an id
    // (`Entrance for subGraph not linked to parent socket???`)
    "rebuilding cluster subgraphs that shared an id",
    // The tooltip's stat comparison, where the oracle carries another
    // build's change of upstream's shared data (see `compare_display`)
    "aligned with a fresh oracle session",
    // Party builds upstream fails on as well (`party_match` checks that
    // the oracle fails on them too)
    "upstream fails too",
    // A fractional enemy level, which upstream's accuracy sums fail on
    "an enemy level without a monster accuracy",
];

/// The build the dispatcher's fallbacks are recorded for, and each
/// fallback so far: build, command and why
static FALLBACKS: std::sync::Mutex<(String, Vec<String>)> =
    std::sync::Mutex::new((String::new(), Vec::new()));

/// Records the dispatcher's fallbacks for the build so far, then starts
/// recording for `id`
fn at_build(d: &mut Dispatcher, id: &str) {
    let mut f = FALLBACKS.lock().unwrap();
    for (cmd, why) in d.fallbacks.drain(..) {
        let line = format!("{}: {cmd}: {why}", f.0);
        f.1.push(line);
    }
    f.0 = id.to_string();
}

/// A fallback outside the dispatcher, for the current build
fn note_fallback(cmd: &str, why: &str) {
    let mut f = FALLBACKS.lock().unwrap();
    let line = format!("{}: {cmd}: {why}", f.0);
    f.1.push(line);
}

/// Prints every fallback of the phase and fails on unknown ones
fn report_fallbacks(phase: &str) {
    let f = FALLBACKS.lock().unwrap();
    for l in &f.1 {
        eprintln!("fallback {phase} {l}");
    }
    eprintln!("{} fallbacks in phase {phase}", f.1.len());
    let unknown: Vec<&String> =
        f.1.iter()
            .filter(|l| !KNOWN_FALLBACKS.iter().any(|k| l.contains(k)))
            .collect();
    assert!(
        unknown.is_empty(),
        "fallbacks not in KNOWN_FALLBACKS:\n{}",
        unknown
            .iter()
            .map(|l| l.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// `newBuild` opens the oracle's empty build: its views and file
fn new_build_matches(d: &mut Dispatcher) {
    answer(d.request(r#"{"cmd":"newBuild"}"#), "newBuild");
    assert!(
        d.typed_active(),
        "the typed engine did not open a new build"
    );
    let mut out = Vec::new();
    for cmd in [
        "state",
        "outputs",
        "skills",
        "items",
        "calcs",
        "treeState",
        "treeSpecs",
    ] {
        let req = json!({"cmd": cmd}).to_string();
        let typed = answer(d.request(&req), cmd);
        let tr = answer(d.reference_request(&req), cmd);
        diff(&typed, &tr, cmd, &mut out);
    }
    compare_saves(d, "newBuild", &mut out);
    // Then a skill
    for req in [
        json!({"cmd": "addSocketGroup"}),
        json!({"cmd": "setGem", "group": 1, "gem": 1, "name": "Fireball"}),
        json!({"cmd": "setGem", "group": 1, "gem": 2, "name": "Added Fire Damage"}),
    ] {
        let typed = answer(d.request(&req.to_string()), "typed edit");
        assert!(d.typed_active(), "{req}: {:?}", d.typed_error);
        let tr = answer(d.reference_request(r#"{"cmd":"skills"}"#), "oracle edit");
        assert!(tr.get("error").is_none(), "{req}: {tr}");
        assert!(typed.get("error").is_none(), "{req}: {typed}");
    }
    for cmd in ["state", "outputs", "skills"] {
        let req = json!({"cmd": cmd}).to_string();
        let typed = answer(d.request(&req), cmd);
        let tr = answer(d.reference_request(&req), cmd);
        diff(&typed, &tr, &format!("after a skill: {cmd}"), &mut out);
    }
    compare_saves(d, "newBuild with a skill", &mut out);
    out.truncate(20);
    assert!(out.is_empty(), "newBuild differs:\n{}", out.join("\n"));
}

/// The notes, and the tooltips of every socket group and item and of
/// nodes on and around the tree, give the oracle's on every corpus
/// build, also after a few edits; `SESSION_NODES` sets the nodes per build
fn tooltips_match(data: &'static TypedData, d: &mut Dispatcher) {
    let (mut failures, mut fell_back, mut aligned) = (Vec::new(), Vec::new(), Vec::new());
    let mut counts: std::collections::BTreeMap<&str, (usize, Duration, Duration)> =
        Default::default();
    let nodes_per_build: usize = std::env::var("SESSION_NODES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let tree = data.tree(data.game.latest_tree_version()).unwrap();
    for (id, path) in mine(corpus()) {
        at_build(d, &id);
        let xml = std::fs::read_to_string(&path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let mut rng = Lcg(seed(&id) + 23);
        let mut out = Vec::new();
        // Requests that differ, rechecked on a fresh oracle session, with the
        // edits made before them
        let mut recheck: Vec<(String, J, Vec<String>, Vec<String>)> = Vec::new();
        let edits = std::cell::RefCell::new(Vec::<String>::new());
        let mut compare = |d: &mut Dispatcher, req: J| {
            let r = req.to_string();
            let cmd = req["cmd"].as_str().unwrap().to_string();
            if !d.typed_active() {
                return;
            }
            d.typed_error = None;
            let t = Instant::now();
            let typed = answer(d.request(&r), "typed");
            let tt = t.elapsed();
            let fell = d.typed_error.take();
            let t = Instant::now();
            let tr = answer(d.reference_request(&r), "oracle");
            let c = counts.entry(Box::leak(cmd.into_boxed_str())).or_default();
            match fell {
                Some(e) => {
                    let e = e.lines().next().unwrap_or("").to_string();
                    fell_back.push(format!("{id}: {r:.120}: {e:.160}"));
                }
                None => {
                    c.0 += 1;
                    c.1 += tt;
                    c.2 += t.elapsed();
                    let mut lines = Vec::new();
                    diff(&typed, &tr, &format!("{r:.200}"), &mut lines);
                    if !lines.is_empty() {
                        recheck.push((r, typed, lines, edits.borrow().clone()));
                    }
                }
            }
        };
        compare(d, json!({"cmd": "notes"}));
        compare(d, json!({"cmd": "party"}));
        let groups = answer(d.request(r#"{"cmd":"skills"}"#), "skills")["ok"]["groups"]
            .as_array()
            .map_or(0, Vec::len);
        for g in 1..=groups {
            compare(d, json!({"cmd": "socketGroupTooltip", "index": g}));
        }
        let items = answer(d.request(r#"{"cmd":"items"}"#), "items");
        for item in items["ok"]["items"].as_array().into_iter().flatten() {
            compare(d, json!({"cmd": "itemTooltip", "id": item["id"]}));
        }
        // Equipped items compared in their own slot, and the first item's
        // text as a preview
        let slots: Vec<J> = items["ok"]["slots"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["item"].is_number())
            .cloned()
            .collect();
        for _ in 0..3.min(slots.len()) {
            let s = &slots[rng.below(slots.len())];
            let req = json!({"cmd": "itemTooltip", "id": s["item"], "slot": s["name"]});
            compare(d, req);
        }
        if let Some(raw) = items["ok"]["items"][0]["raw"].as_str() {
            compare(d, json!({"cmd": "previewItem", "text": raw}));
        }
        // Allocated nodes, their neighbours, and the allocated sockets
        let state = answer(d.request(r#"{"cmd":"treeState"}"#), "treeState");
        let alloc: Vec<u32> = state["ok"]["alloc"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_u64().map(|v| v as u32))
            .collect();
        let mut near: Vec<u32> = alloc
            .iter()
            .filter_map(|n| tree.node_index.get(n))
            .flat_map(|&i| tree.nodes[i].linked_id.iter().copied())
            .filter(|n| !alloc.contains(n))
            .collect();
        near.sort_unstable();
        near.dedup();
        let mut nodes: Vec<u32> = slots
            .iter()
            .filter_map(|s| s["nodeId"].as_u64().map(|n| n as u32))
            .take(2)
            .collect();
        for k in 0..nodes_per_build {
            let pool = if k % 2 == 0 { &alloc } else { &near };
            if !pool.is_empty() {
                nodes.push(pool[rng.below(pool.len())]);
            }
        }
        // Tattooed nodes, and nodes in the radius of socketed jewels,
        // which timeless jewels conquer
        for o in xml.split("<Override ").skip(1) {
            let id = o
                .split("nodeId=\"")
                .nth(1)
                .and_then(|v| v.split('"').next()?.parse::<u32>().ok());
            nodes.extend(id);
        }
        for s in &slots {
            let Some(radius) = s["nodeId"]
                .as_u64()
                .and_then(|n| tree.node(n as u32)?.nodes_in_radius.as_ref()?.last())
            else {
                continue;
            };
            let (on, off): (Vec<u32>, Vec<u32>) = radius.iter().partition(|n| alloc.contains(n));
            for pool in [&on, &on, &off] {
                if !pool.is_empty() {
                    nodes.push(pool[rng.below(pool.len())]);
                }
            }
        }
        nodes.sort_unstable();
        nodes.dedup();
        for n in nodes {
            compare(d, json!({"cmd": "nodeTooltip", "id": n}));
        }
        // Notes edited, and tooltips after a tree edit
        let text = format!("Notes of {id}\n^_1colour ^_xFF0000and ^1codes");
        let req = json!({"cmd": "setNotes", "text": text}).to_string();
        answer(d.request(&req), "setNotes");
        edits.borrow_mut().push(req);
        compare(d, json!({"cmd": "notes"}));
        if let Some(&n) = near.first() {
            let req = json!({"cmd": "clickNode", "id": n}).to_string();
            answer(d.request(&req), "clickNode");
            edits.borrow_mut().push(req);
            compare(d, json!({"cmd": "nodeTooltip", "id": n}));
            for g in 1..=groups.min(2) {
                compare(d, json!({"cmd": "socketGroupTooltip", "index": g}));
            }
        }
        if d.typed_active() {
            compare_saves_after_hovers(d, "after the notes", &mut out);
            compare(d, json!({"cmd": "notes"}));
        }
        // Upstream changes shared skill data for good (`ProcessSocketGroup`
        // clears a triggered granted skill's level cost), so a build loaded
        // earlier in the session can change the oracle's answer: a
        // request that differs is asked again of a fresh oracle session, with
        // the same edits before it, and aligned when that one agrees
        for (r, typed, lines, done) in recheck {
            let fresh = session();
            let load = json!({"cmd": "loadXml", "xml": xml}).to_string();
            answer(fresh.request(&load), "fresh load");
            for e in &done {
                answer(fresh.request(e), "fresh edit");
            }
            let tr = answer(fresh.request(&r), "fresh");
            let mut again = Vec::new();
            diff(&typed, &tr, &r, &mut again);
            if again.is_empty() {
                aligned.push(format!("{id}: {r:.120}"));
            } else {
                out.extend(lines);
            }
        }
        if !out.is_empty() {
            let n = out.len();
            out.truncate(8);
            failures.push(format!("{id} ({n}):\n  {}", out.join("\n  ")));
        }
    }
    eprintln!(
        "aligned with a fresh oracle session {}:\n{}",
        aligned.len(),
        aligned.join("\n")
    );
    for (cmd, (n, t, tr)) in &counts {
        eprintln!("{cmd}: {n} compared, typed {t:.1?}, oracle {tr:.1?}");
    }
    eprintln!("fell back {}:\n{}", fell_back.len(), fell_back.join("\n"));
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The views compared after a config or class edit
const CONFIG_VIEWS: [&str; 4] = ["config", "state", "outputs", "treeState"];

/// Compares read-only commands of the typed engine and the oracle
fn compare_views(d: &mut Dispatcher, cmds: &[&str], label: &str, out: &mut Vec<String>) {
    for cmd in cmds {
        let q = json!({ "cmd": cmd }).to_string();
        let typed = answer(d.request(&q), cmd);
        assert!(d.typed_active(), "{label} {cmd}: {:?}", d.typed_error);
        let tr = answer(d.reference_request(&q), cmd);
        diff(&typed, &tr, &format!("{label} {cmd}"), out);
    }
}

/// The Compare tab's views
const COMPARE_VIEWS: [&str; 5] = [
    "state",
    "compare",
    "compareSummary",
    "compareSkills",
    "compareItems",
];

/// A random change of the Compare tab's selectors: another set, spec, main
/// skill or part of it on the build compared with, or another build
fn compare_edit(d: &mut Dispatcher, rng: &mut Lcg) -> Option<J> {
    let c = answer(d.request(r#"{"cmd":"compare"}"#), "compare");
    let shown: Vec<(&String, &J)> = c["ok"]["controls"]
        .as_object()?
        .iter()
        .filter(|(_, c)| {
            c["shown"] == true
                && (c["class"] == "EditControl"
                    || c["list"].as_array().is_some_and(|l| l.len() > 1))
        })
        .collect();
    let (path, c) = shown.get(rng.below(shown.len()))?;
    Some(if c["class"] == "EditControl" {
        let text = ["1", "3", "10", ""][rng.below(4)];
        json!({"cmd": "control", "path": path, "text": text})
    } else {
        let n = c["list"].as_array().map_or(1, Vec::len);
        json!({"cmd": "control", "path": path, "sel": rng.below(n) + 1})
    })
}

/// A random change of an option in the Compare tab's configuration, on
/// either build
fn compare_option_edit(d: &mut Dispatcher, rng: &mut Lcg) -> Option<J> {
    let q = json!({"cmd": "compareConfig", "showAll": rng.below(2) == 0}).to_string();
    let c = answer(d.request(&q), "compareConfig");
    let rows: Vec<&J> = (c["ok"]["sections"].as_array()?.iter())
        .flat_map(|s| s["rows"].as_array().into_iter().flatten())
        .collect();
    let row = rows.get(rng.below(rows.len()))?;
    let side = ["p", "c"][rng.below(2)];
    let path = format!("compare.cfg_{side}_{}", row["var"].as_str()?);
    let c = &row[side];
    Some(if let Some(state) = c["state"].as_bool() {
        json!({"cmd": "control", "path": path, "state": !state})
    } else if let Some(list) = c["list"].as_array() {
        json!({"cmd": "control", "path": path, "sel": rng.below(list.len()) + 1})
    } else {
        let text = ["", "0", "5", "100", "-10", "3.5"][rng.below(6)];
        json!({"cmd": "control", "path": path, "text": text})
    })
}

/// The mods of a `compareCalcsTooltip` with the same value, which come in
/// the order the calculation added them (as [`unordered`]'s breakdown
/// rows), by text. The order by value stays.
fn sort_equal_mods(tooltip: &mut J) {
    // The open build's value, or the only one
    fn value(l: &J) -> Option<&str> {
        let t = l["text"].as_str()?.strip_prefix("    ^")?;
        let t = t.strip_prefix("x33FF77").or(t.strip_prefix('7'))?;
        Some(t.split("^7").next()?.trim_end())
    }
    let Some(lines) = tooltip["ok"]["lines"].as_array_mut() else {
        return;
    };
    for run in lines.chunk_by_mut(|a, b| value(a).is_some() && value(a) == value(b)) {
        run.sort_by_key(|l| l["text"].to_string());
    }
}

/// [`align_keystone_sources`] for the lines of a `compareCalcsTooltip`:
/// one of a tree keystone's mods that the oracle shows with another source,
/// alike otherwise, takes the typed one. The number of lines so aligned.
fn align_keystone_lines(typed: &J, tr: &mut J, tree: &engine::tree::PassiveTree) -> usize {
    let texts = |t: &J| -> Vec<String> {
        (t["ok"]["lines"].as_array().into_iter().flatten())
            .map(|l| l["text"].as_str().unwrap_or("").to_string())
            .collect()
    };
    let (ours, theirs) = (texts(typed), texts(tr));
    let mut aligned = 0;
    for a in ours.iter().filter(|a| !theirs.contains(a)) {
        let Some((value, source)) = a.split_once("^7Tree   ^7") else {
            continue;
        };
        let name = source.split("  ").next().unwrap_or("");
        if !tree.keystone_map.contains_key(name) {
            continue;
        }
        let stat = &source[name.len()..];
        let other = (theirs.iter()).position(|b| {
            b.starts_with(value) && b.ends_with(stat) && !b.contains("^7Tree ") && !ours.contains(b)
        });
        if let Some(i) = other {
            tr["ok"]["lines"][i]["text"] = json!(a);
            aligned += 1;
        }
    }
    aligned
}

/// The lines of a `compareCalcsTooltip` the oracle shows without their
/// item's name take the typed ones: an item made anew without an id (the
/// power report's) leaves `Item:-1` as the source of the mods it shares
/// with the build's own. The stat's name follows where the cell has several.
fn align_unnamed_items(typed: &J, tr: &mut J) {
    let theirs = tr["ok"]["lines"].as_array_mut().into_iter().flatten();
    let ours = typed["ok"]["lines"].as_array().into_iter().flatten();
    for (a, b) in ours.zip(theirs) {
        if let (Some(x), Some(y)) = (a["text"].as_str(), b["text"].as_str())
            && let Some((value, stat)) = y.split_once("^7Item   ^7")
            && (stat.is_empty() || stat.starts_with("  "))
            && let Some(rest) = x.strip_prefix(value)
            && rest.starts_with("^7Item   ^7^x")
            && rest.ends_with(stat)
        {
            b["text"] = a["text"].clone();
        }
    }
}

/// Names Explosive Trap as the source of the mods it shares with its
/// transfigured variant (`baseMods`), on both sides: they carry the skill
/// `pairs(data.skills)` visits last, by LuaJIT's string hash
fn shared_skill_source(tooltip: &mut J) {
    let lines = tooltip["ok"]["lines"].as_array_mut();
    for l in lines.into_iter().flatten() {
        if let Some(t) = l["text"].as_str()
            && t.contains("^7Skill  ^7Explosive Trap of Shrapnel")
        {
            l["text"] = json!(t.replace("Explosive Trap of Shrapnel", "Explosive Trap"));
        }
    }
}

/// Leaves a node's reminder text out when the oracle has none: a tattoo's
/// `ReplaceNode` wipes the tree node's own table, which the builds on the
/// tree share, where the typed session keeps each build's to itself
fn drop_wiped_reminder(typed: &mut J, tr: &J) {
    let reminder = |l: &J| {
        (l["text"].as_str()).is_some_and(|t| t.starts_with("^xA0A080") && !t.contains("Tip:"))
    };
    let theirs = tr["ok"]["lines"].as_array();
    if theirs.is_none_or(|l| l.iter().any(reminder)) {
        return;
    }
    if let Some(lines) = typed["ok"]["lines"].as_array_mut()
        && let Some(i) = lines.iter().position(reminder)
    {
        let n = lines[i..].iter().take_while(|l| reminder(l)).count();
        // With the separator before it
        lines.drain(i.saturating_sub(1)..i + n);
    }
}

/// Two builds imported to compare each build with, changes of the
/// Compare tab's selectors and of the open build, and the removal of one
/// give the oracle's Compare tab after each step
fn compare_tab_matches(data: &TypedData, d: &mut Dispatcher) {
    let latest = data.tree(data.game.latest_tree_version()).unwrap();
    let (mut mirages, mut aligned) = (0, 0);
    let (mut failures, mut steps, mut times) = (Vec::new(), 0, [Duration::ZERO; 2]);
    let steps_per_build: usize = std::env::var("SESSION_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4);
    // The builds to compare with come from the whole corpus, whatever
    // `SESSION_FILTER` leaves
    let all = corpus_files();
    for (id, path) in mine(corpus()) {
        at_build(d, &id);
        let xml = std::fs::read_to_string(&path).unwrap();
        let load = json!({"cmd": "loadXml", "xml": xml}).to_string();
        answer(d.request(&load), "load");
        if !d.typed_active() {
            continue;
        }
        let mut rng = Lcg(seed(&id) + 17);
        let mut out = Vec::new();
        // The Saviour's mirage picks its skill from the global cache, which
        // upstream's builds share and importing one wipes: afterwards the
        // tooltips of the other depend on LuaJIT's string hash, so they are
        // left out
        let mut mirage = xml.contains("The Saviour");
        let mut log = Vec::new();
        for label in [Some("Imported - A - B"), None] {
            let (other, file) = &all[rng.below(all.len())];
            let xml = std::fs::read_to_string(file).unwrap();
            mirage |= xml.contains("The Saviour");
            let mut r = json!({"cmd": "compareImport", "xml": xml});
            if let Some(l) = label {
                r["label"] = json!(l);
            }
            let t = Instant::now();
            let typed = answer(d.request(&r.to_string()), "import");
            times[0] += t.elapsed();
            log.push(format!("import {other}"));
            if !d.typed_active() {
                break;
            }
            assert_eq!(typed["ok"]["imported"], true, "{id} with {other}: {typed}");
        }
        for step in 0..=steps_per_build {
            if !d.typed_active() || !out.is_empty() {
                break;
            }
            if step > 0 {
                let r = if step == steps_per_build {
                    Some(json!({"cmd": "control", "path": "compare.removeBtn", "click": true}))
                } else if rng.below(4) == 0
                    && let Some(slot) = {
                        let items = answer(d.request(r#"{"cmd":"compareItems"}"#), "items");
                        let slots = items["ok"]["slots"].as_array().cloned().unwrap_or_default();
                        let slots: Vec<J> =
                            slots.into_iter().filter(|s| s.get("c").is_some()).collect();
                        slots.get(rng.below(slots.len())).map(|s| s["slot"].clone())
                    }
                {
                    Some(json!({"cmd": "compareCopyItem", "slot": slot, "use": rng.below(3) > 0}))
                } else if rng.below(6) == 0 {
                    // A click in the tree of the build compared with
                    let tree = r#"{"cmd":"compareTree","against":"build"}"#;
                    let tree = answer(d.request(tree), "tree");
                    let ids: Vec<u32> = (tree["ok"]["nodes"].as_object().into_iter().flatten())
                        .filter_map(|(id, _)| id.parse().ok())
                        .collect();
                    let id = ids.get(rng.below(ids.len()));
                    id.map(|id| json!({"cmd": "clickNode", "id": id, "compare": true}))
                } else if rng.below(3) == 0 {
                    compare_option_edit(d, &mut rng)
                } else if rng.below(8) == 0 {
                    let copy = ["copySpecBtn", "copySpecUseBtn", "copyConfigBtn"][rng.below(3)];
                    let path = format!("compare.{copy}");
                    Some(json!({"cmd": "control", "path": path, "click": true}))
                } else if rng.below(5) == 0 {
                    // The open build changes under the comparison
                    Some(json!({"cmd": "control", "path": "build.mainSocketGroup",
                        "sel": rng.below(6) + 1}))
                } else {
                    compare_edit(d, &mut rng)
                };
                let Some(r) = r else { continue };
                log.push(r.to_string());
                answer(d.request(&r.to_string()), "compare edit");
                if !d.typed_active() {
                    break;
                }
            }
            let label = format!("step {step}");
            let mut queries: Vec<J> = COMPARE_VIEWS.map(|c| json!({ "cmd": c })).into();
            // An item's tooltip on either side and that of equipping the
            // other build's
            let items = answer(d.request(r#"{"cmd":"compareItems"}"#), "items");
            let slots = items["ok"]["slots"].as_array().cloned().unwrap_or_default();
            let slot = &slots[rng.below(slots.len())];
            if mirage {
                mirages += 1;
            }
            if slot.get("p").is_some() && !mirage {
                queries.push(json!({"cmd": "compareItemTooltip", "slot": slot["slot"]}));
            }
            if slot.get("c").is_some() && !mirage {
                let slot = &slot["slot"];
                queries.push(json!({"cmd": "compareItemTooltip", "slot": slot, "compare": true}));
                queries.push(json!({"cmd": "compareEquipTooltip", "slot": slot}));
            }
            queries.push(match rng.below(3) {
                0 => json!({"cmd": "compareConfig"}),
                1 => json!({"cmd": "compareConfig", "showAll": true}),
                _ => {
                    let search = ["enemy", "is it", "life|mana", "%", "charges"][rng.below(5)];
                    json!({"cmd": "compareConfig", "search": search, "showAll": true})
                }
            });
            // The power report of a stat, some of its categories (the slowest
            // view: not at every step)
            let mut power = json!({"cmd": "comparePower", "index": 1 + rng.below(75)});
            if rng.below(3) == 0 {
                power["index"] = json!(1);
            }
            for k in ["tree", "items", "skillGems", "supportGems", "config"] {
                if rng.below(3) == 0 {
                    power[k] = json!(false);
                }
            }
            if !mirage && rng.below(3) == 0 {
                queries.push(power);
                if slot.get("c").is_some() {
                    queries.push(json!({"cmd": "comparePowerTooltip", "slot": slot["slot"]}));
                }
            }
            // The trees over each other and side by side, with nodes that
            // differ and any others
            let against = match rng.below(3) {
                0 => json!(rng.below(3) + 1),
                _ => json!("build"),
            };
            let tree = json!({"cmd": "compareTree", "against": against});
            let view = answer(d.request(&tree.to_string()), "tree");
            queries.push(tree);
            queries.push(json!({"cmd": "treeState", "compare": true}));
            if rng.below(4) == 0 {
                queries.push(json!({"cmd": "tree", "compare": true}));
            }
            let mut ids: Vec<(u32, &J)> = (view["ok"]["nodes"].as_object().into_iter().flatten())
                .map(|(id, change)| (id.parse().unwrap(), change))
                .collect();
            let picked = |rng: &mut Lcg, l: &[(u32, &J)]| l.get(rng.below(l.len())).map(|n| n.0);
            let mut nodes: Vec<u32> = (0..2).filter_map(|_| picked(&mut rng, &ids)).collect();
            ids.retain(|n| n.1 == "changed");
            nodes.extend(picked(&mut rng, &ids));
            let only: Vec<(u32, &J)> =
                (view["ok"]["only"]["nodes"].as_array().into_iter().flatten())
                    .map(|n| (n["id"].as_u64().unwrap() as u32, n))
                    .collect();
            nodes.extend(picked(&mut rng, &only));
            for id in nodes.iter().filter(|_| !mirage) {
                queries.push(json!({"cmd": "nodeTooltip", "id": id, "against": against}));
            }
            if let Some(id) = nodes.first() {
                queries.push(json!({"cmd": "nodePath", "id": id, "compare": true}));
            }
            // The calcs, a few of their rows' tooltips and a build's buffs
            let only = rng.below(2) == 0;
            let calcs = json!({"cmd": "compareCalcs", "onlyDifferences": only});
            let view = answer(d.request(&calcs.to_string()), "calcs");
            queries.push(calcs);
            let rows: Vec<&J> = (view["ok"]["sections"].as_array().into_iter().flatten())
                .flat_map(|s| s["subs"].as_array().into_iter().flatten())
                .flat_map(|s| s["rows"].as_array().into_iter().flatten())
                .collect();
            for _ in 0..if mirage || rows.is_empty() { 0 } else { 6 } {
                let cell = &rows[rng.below(rows.len())]["cell"];
                queries.push(json!({"cmd": "compareCalcsTooltip", "cell": cell}));
            }
            let key = ["SkillBuffs", "SkillDebuffs"][rng.below(2)];
            let compare = rng.below(2) == 0;
            queries.push(json!({"cmd": "compareBuffs", "key": key, "compare": compare}));
            for q in queries {
                let cmd = q["cmd"].as_str().unwrap_or("");
                let text = q.to_string();
                let t = Instant::now();
                let mut typed = answer(d.request(&text), cmd);
                times[0] += t.elapsed();
                assert!(d.typed_active(), "{id} {text}: {:?}", d.typed_error);
                let t = Instant::now();
                let mut tr = answer(d.reference_request(&text), cmd);
                times[1] += t.elapsed();
                if cmd == "compareBuffs" {
                    // A mod's table as its value, by address
                    let rows = typed["ok"]["rows"].as_array().into_iter().flatten();
                    let theirs = tr["ok"]["rows"].as_array_mut().into_iter().flatten();
                    for (a, b) in rows.zip(theirs) {
                        if b[0].as_str().is_some_and(|v| v.starts_with("table: 0x")) {
                            assert!(a[0].as_str().is_some_and(|v| v.starts_with("Modifier: ")));
                            b[0] = a[0].clone();
                        }
                    }
                }
                if cmd == "comparePower" {
                    // Upstream's rows of jewels are without their slot
                    let rows = typed["ok"]["rows"].as_array().into_iter().flatten();
                    let theirs = tr["ok"]["rows"].as_array_mut().into_iter().flatten();
                    for (a, b) in rows.zip(theirs) {
                        let jewel = a["slot"].as_str().is_some_and(|s| s.starts_with("Jewel "));
                        if jewel && b["slot"] == "?" {
                            b["slot"] = a["slot"].clone();
                        }
                    }
                }
                if cmd == "nodeTooltip" {
                    drop_wiped_reminder(&mut typed, &tr);
                }
                if cmd == "compareCalcsTooltip" {
                    shared_skill_source(&mut typed);
                    shared_skill_source(&mut tr);
                    aligned += align_keystone_lines(&typed, &mut tr, latest);
                    align_unnamed_items(&typed, &mut tr);
                    sort_equal_mods(&mut typed);
                    sort_equal_mods(&mut tr);
                }
                diff(&typed, &tr, &format!("{label} {text}"), &mut out);
            }
            steps += 1;
        }
        if !out.is_empty() {
            let n = out.len();
            out.truncate(10);
            failures.push(format!(
                "{id}: {n} differences\n    {}\n    {}",
                log.join("\n    "),
                out.join("\n    ")
            ));
        }
    }
    eprintln!(
        "{steps} compare edits ({mirages} without tooltips for a mirage, {aligned} keystone sources aligned), typed {:.1?}, oracle {:.1?}",
        times[0], times[1]
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A random edit of the Configuration tab's shown options, the class,
/// ascendancy and bloodline drop-downs (with the class change popup),
/// config sets and the tree's undo
fn config_edit(d: &mut Dispatcher, rng: &mut Lcg) -> J {
    let config = answer(d.request(r#"{"cmd":"config"}"#), "config");
    let state = answer(d.request(r#"{"cmd":"state"}"#), "state");
    if let Some(p) = state["ok"]["popups"].as_array().and_then(|p| p.first()) {
        let _ = p;
        return match rng.below(3) {
            0 => json!({"cmd": "popupButton", "name": "confirm"}),
            1 => json!({"cmd": "closePopup"}),
            // A button the class change popup has without a name
            _ => json!({"cmd": "popupButton", "name": "cancel"}),
        };
    }
    if rng.below(12) == 0 {
        // No popup to press
        return json!({"cmd": "popupButton", "name": "confirm"});
    }
    let vars: Vec<&J> = config["ok"]["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["vars"].as_array().unwrap())
        .collect();
    if rng.below(5) == 0 {
        // The custom modifier groups: the shown ones' controls (found by
        // asking the oracle, as their indices follow every control
        // the tab made), a new group
        let paths: Vec<String> = (1000..1200)
            .map(|n| format!("configTab.{n}.textEdit"))
            .collect();
        let tr = answer(
            d.reference_request(&json!({"cmd": "controls", "paths": paths}).to_string()),
            "oracle controls",
        );
        let shown: Vec<String> = tr["ok"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter(|(_, c)| c["shown"] == J::Bool(true))
                    .map(|(p, _)| p.trim_end_matches(".textEdit").to_string())
                    .collect()
            })
            .unwrap_or_default();
        if shown.is_empty() || rng.below(5) == 0 {
            return json!({"cmd": "control", "path": "configTab.customModsAddBlock", "click": true});
        }
        let b = &shown[rng.below(shown.len())];
        let texts = [
            "",
            "10% increased Damage",
            "+50 to maximum Life\nAdds 1 to 2 Fire Damage",
            "nonsense line",
        ];
        return match rng.below(5) {
            0 => json!({"cmd": "control", "path": format!("{b}.deleteBtn"), "click": true}),
            1 => json!({"cmd": "control", "path": format!("{b}.titleEdit"), "text": "Renamed"}),
            2 => {
                json!({"cmd": "control", "path": format!("{b}.enableCheck"), "state": rng.below(2) == 0})
            }
            3 => json!({"cmd": "controlTooltip", "path": format!("{b}.enableCheck")}),
            _ => {
                json!({"cmd": "control", "path": format!("{b}.textEdit"), "text": texts[rng.below(texts.len())]})
            }
        };
    }
    if rng.below(5) == 0 {
        // The tab's search, Show All Configurations and the set
        // drop-down, which the tab fills when it draws
        return match rng.below(4) {
            0 | 1 => {
                let s = [
                    "",
                    "life",
                    "enemy",
                    "is the",
                    "%",
                    "[",
                    "  ",
                    "(burning|shocked)",
                    "x^7y",
                ][rng.below(9)];
                json!({"cmd": "control", "path": "configTab.search", "text": s})
            }
            2 => json!({"cmd": "control", "path": "configTab.toggleConfigs", "click": true}),
            _ => json!({"cmd": "control", "path": "configTab.setSelect", "sel": rng.below(3) + 1}),
        };
    }
    match rng.below(10) {
        0 | 1 => {
            let path = [
                "build.classDrop",
                "build.ascendDrop",
                "build.secondaryAscendDrop",
            ][rng.below(3)];
            let n = state["ok"]["controls"][path]["list"]
                .as_array()
                .map_or(1, Vec::len);
            json!({"cmd": "control", "path": path, "sel": rng.below(n) + 1})
        }
        2 => json!({"cmd": "undo"}),
        3 => {
            let sets = config["ok"]["configSets"].as_array().unwrap();
            let id = &sets[rng.below(sets.len())]["id"];
            json!({"cmd": "selectConfigSet", "id": id})
        }
        // A search that hides every option: cleared
        _ if vars.is_empty() => json!({"cmd": "control", "path": "configTab.search", "text": ""}),
        _ => {
            let v = vars[rng.below(vars.len())];
            let path = format!("config.{}", v["var"].as_str().unwrap());
            match v["class"].as_str().unwrap() {
                "CheckBoxControl" => {
                    json!({"cmd": "control", "path": path, "state": v["state"] != J::Bool(true)})
                }
                "DropDownControl" => {
                    let n = v["list"].as_array().unwrap().len();
                    json!({"cmd": "control", "path": path, "sel": rng.below(n) + 1})
                }
                _ => {
                    let texts = ["", "0", "1", "5", "50", "100", "-10", "3.5", "1000"];
                    json!({"cmd": "control", "path": path, "text": texts[rng.below(texts.len())]})
                }
            }
        }
    }
}

/// `controls` of the shown custom modifier groups and Add Mod Group
fn compare_custom_mod_groups(d: &mut Dispatcher, label: &str, out: &mut Vec<String>) {
    let paths: Vec<String> = (1000..1200).map(|n| format!("configTab.{n}")).collect();
    let tr = answer(
        d.reference_request(&json!({"cmd": "controls", "paths": paths}).to_string()),
        "oracle controls",
    );
    let mut paths = vec!["configTab.customModsAddBlock".to_string()];
    for (p, c) in tr["ok"].as_object().into_iter().flatten() {
        if c["shown"] == J::Bool(true) && c["class"] == "CustomModBlockControl" {
            paths.push(p.clone());
            for inner in [
                "textEdit",
                "titleEdit",
                "enableCheck",
                "deleteBtn",
                "addModBtn",
            ] {
                paths.push(format!("{p}.{inner}"));
            }
        }
    }
    let q = json!({"cmd": "controls", "paths": paths}).to_string();
    let t = answer(d.request(&q), "typed controls");
    let tr = answer(d.reference_request(&q), "oracle controls");
    diff(&t, &tr, &format!("{label} custom modifier groups"), out);
}

/// Random sequences of Configuration tab edits, class changes and undo
/// give the oracle's options (shown, values, tooltips), sidebar,
/// outputs and tree after each step; then a new build does
fn config_edits_match(d: &mut Dispatcher) {
    let (mut failures, mut steps, mut times) = (Vec::new(), 0, [Duration::ZERO; 2]);
    let mut popup_tooltips = 0;
    let mut skipped = Vec::new();
    let steps_per_build: usize = std::env::var("SESSION_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    for (id, path) in mine(corpus()) {
        at_build(d, &id);
        let xml = std::fs::read_to_string(&path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let mut rng = Lcg(seed(&id) + 3);
        let mut out = Vec::new();
        compare_views(d, &CONFIG_VIEWS, "load", &mut out);
        for step in 0..steps_per_build {
            if !out.is_empty() {
                break;
            }
            let open = answer(d.request(r#"{"cmd":"state"}"#), "state")["ok"]["popups"]
                .as_array()
                .is_some_and(|p| !p.is_empty());
            if !open && rng.below(8) == 0 {
                // Manage Config Sets: sets copied,
                // added, renamed, deleted and switched between edits
                let r = json!({"cmd": "control", "path": "configTab.setManage", "click": true});
                answer(d.request(&r.to_string()), "manage");
                let label = format!("step {step} config sets");
                let (mut log, mut counts) = (Vec::new(), Default::default());
                if !d.typed_active()
                    || drive_popups(d, &mut rng, &label, &mut log, &mut out, &mut counts)
                {
                    let e = d.typed_error.clone().unwrap_or_default();
                    skipped.push(format!("{id}: {e}"));
                    break;
                }
                if std::env::var("SESSION_DUMP").is_ok() {
                    eprintln!("{id} {label} {log:?}");
                }
                answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
                compare_views(d, &CONFIG_VIEWS, &label, &mut out);
                steps += 1;
                continue;
            }
            let req = config_edit(d, &mut rng);
            let label = format!("step {step} {req}");
            if std::env::var("SESSION_DUMP").is_ok() {
                eprintln!("{id} {label}");
            }
            let r = req.to_string();
            let t = Instant::now();
            let typed = answer(d.request(&r), "typed edit");
            times[0] += t.elapsed();
            if !d.typed_active() {
                let e = d.typed_error.clone().unwrap_or_default();
                assert!(e.starts_with("not ported"), "{id}: {label}: {e}");
                skipped.push(format!("{id}: {e}"));
                if e.contains("upstream fails") {
                    // Upstream's failure leaves its session broken: a
                    // fresh one for the builds after
                    at_build(d, &id);
                    *d = Dispatcher::new(session(), data());
                }
                break;
            }
            if typed.get("error").is_some() || req["cmd"] == "controlTooltip" {
                // An error changes nothing, nor does a tooltip: the
                // oracle's own answer
                let tr = answer(d.reference_request(&r), "oracle edit");
                diff(&typed, &tr, &label, &mut out);
            }
            let t = Instant::now();
            answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
            times[1] += t.elapsed();
            compare_views(d, &CONFIG_VIEWS, &label, &mut out);
            compare_custom_mod_groups(d, &label, &mut out);
            // An allocated mastery's tooltip with the class change popup
            // open compares reallocating it
            let state = answer(d.request(r#"{"cmd":"state"}"#), "state");
            if state["ok"]["popups"]
                .as_array()
                .is_some_and(|p| !p.is_empty())
            {
                let tree = answer(d.request(r#"{"cmd":"treeState"}"#), "treeState");
                let mastery = tree["ok"]["masteries"]
                    .as_object()
                    .and_then(|m| m.keys().next()?.parse::<u32>().ok());
                if let Some(m) = mastery {
                    // An allocated mastery has no dependent nodes: its path
                    // (`depends`) is itself
                    let p = json!({"cmd": "nodePath", "id": m}).to_string();
                    let path = answer(d.request(&p), "nodePath");
                    assert_eq!(path["ok"]["path"], json!([m]), "{id}: {label}: {p}");
                    let q = json!({"cmd": "nodeTooltip", "id": m}).to_string();
                    let t = answer(d.request(&q), "typed tooltip");
                    let tr = answer(d.reference_request(&q), "oracle tooltip");
                    diff(&t, &tr, &format!("{label} {q}"), &mut out);
                    popup_tooltips += 1;
                }
            }
            steps += 1;
        }
        if out.is_empty() && d.typed_active() {
            compare_saves(d, "after the config edits", &mut out);
        }
        if !out.is_empty() {
            let n = out.len();
            out.truncate(8);
            failures.push(format!("{id} ({n}):\n  {}", out.join("\n  ")));
        }
    }
    // A new build, a class change on it and its undo, in the first shard
    let mut out = Vec::new();
    if SHARD.get().is_none_or(|&(k, _)| k == 0) {
        at_build(d, "newBuild");
        answer(d.request(r#"{"cmd":"newBuild"}"#), "newBuild");
        assert!(d.typed_active(), "newBuild: {:?}", d.typed_error);
        let views = [
            "config",
            "state",
            "outputs",
            "treeState",
            "skills",
            "items",
            "treeSpecs",
        ];
        compare_views(d, &views, "newBuild", &mut out);
        compare_saves(d, "new build", &mut out);
        for req in [
            json!({"cmd": "control", "path": "build.classDrop", "sel": 3}),
            json!({"cmd": "control", "path": "build.ascendDrop", "sel": 2}),
            json!({"cmd": "undo"}),
            json!({"cmd": "undo"}),
            json!({"cmd": "undo"}),
        ] {
            answer(d.request(&req.to_string()), "new build edit");
            compare_views(d, &CONFIG_VIEWS, &format!("new build {req}"), &mut out);
        }
    }
    if !out.is_empty() {
        let n = out.len();
        out.truncate(8);
        failures.push(format!("newBuild ({n}):\n  {}", out.join("\n  ")));
    }
    eprintln!(
        "{steps} edits: typed {:.1?}, oracle {:.1?} (with its replays), {popup_tooltips} mastery tooltips compared with a popup open\nskipped:\n{}",
        times[0],
        times[1],
        skipped.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// This process's shard of the corpus: the `k`-th of every `n` builds
static SHARD: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();

/// The builds of this process's shard
fn mine<T>(builds: Vec<T>) -> Vec<T> {
    let (k, n) = SHARD.get().copied().unwrap_or((0, 1));
    builds
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % n == k)
        .map(|(_, b)| b)
        .collect()
}

/// The corruption popup's mods by their label, with the levels of the mods
/// of that label
fn corruption_levels(data: &TypedData) -> HashMap<String, Vec<f64>> {
    let mut out: HashMap<String, Vec<f64>> = HashMap::new();
    for m in data.game.items.item_mods.values().flat_map(|s| &s.list) {
        let corrupts = m.id.starts_with("UniqueSpecialCorruption")
            || matches!(
                m.typ.as_deref(),
                Some("Corrupted" | "ScourgeUpside" | "ScourgeDownside")
            );
        if corrupts && let Some(level) = m.level {
            out.entry(m.lines.join("/")).or_default().push(level);
        }
    }
    out
}

/// Whether the entry at `i` of the corruption popup's implicit list ties
/// with another on both of its sort's keys, the name and the level: `pairs`
/// decides which comes first, so one index picks either mod
fn corruption_tied(levels: &HashMap<String, Vec<f64>>, c: &J, list: &[J], i: usize) -> bool {
    if !c["path"]
        .as_str()
        .is_some_and(|p| p.starts_with("popup.implicit"))
    {
        return false;
    }
    let of = |l: &J| l.as_str().and_then(|l| levels.get(l));
    let Some(mine) = list.get(i).and_then(of) else {
        return false;
    };
    list.iter().enumerate().any(|(j, l)| {
        j != i
            && mod_list_key(l) == mod_list_key(&list[i])
            && of(l).is_some_and(|o| o.iter().any(|x| mine.contains(x)))
    })
}

/// Random sequences of item, set, spec, config set, level and socket
/// group copy edits, items added, edited and saved from the editor give
/// the oracle's items, skills, sidebar, outputs and specs after each
/// step, and its file at the end
fn items_edits_match(typed_data: &TypedData, d: &mut Dispatcher) {
    let (mut failures, mut steps, mut times) = (Vec::new(), 0, [Duration::ZERO; 2]);
    let mut skipped = Vec::new();
    let mut weapon_skips = 0;
    let mut popups = 0;
    let mut popup_inputs: std::collections::BTreeMap<String, usize> = Default::default();
    let levels = corruption_levels(typed_data);
    let steps_per_build: usize = std::env::var("SESSION_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    // Item texts of the builds so far, for adding and editing items
    let mut pool: Vec<J> = Vec::new();
    let mut db_pool: Vec<J> = Vec::new();
    // Forbidden Flame and Flesh, which bring their counterpart along
    let mut forbidden: Vec<J> = Vec::new();
    for (id, path) in mine(corpus()) {
        at_build(d, &id);
        let xml = std::fs::read_to_string(&path).unwrap();
        // The edits since the load, for a fresh oracle session's recheck
        let mut log = vec![json!({"cmd": "loadXml", "xml": xml}).to_string()];
        answer(d.request(&log[0]), "load");
        if !d.typed_active() {
            continue;
        }
        let mut rng = Lcg(seed(&id) + 11);
        let mut out = Vec::new();
        let compare = |d: &mut Dispatcher, req: &J, label: &str, out: &mut Vec<String>| {
            let r = req.to_string();
            let typed = answer(d.request(&r), "typed");
            let tr = answer(d.reference_request(&r), "oracle");
            diff(&typed, &tr, &format!("{label} {r}"), out);
            typed
        };
        if db_pool.is_empty() {
            // The item databases, once: their uniques and templates also
            // go in the pool, the Forbidden jewels always
            for kind in ["unique", "rare"] {
                let db = compare(
                    d,
                    &json!({"cmd": "itemDb", "kind": kind}),
                    "itemDb",
                    &mut out,
                );
                for (i, item) in db["ok"].as_array().into_iter().flatten().enumerate() {
                    let name = item["name"].as_str().unwrap_or("");
                    if name.starts_with("Forbidden Fl") {
                        forbidden.push(item["raw"].clone());
                    } else if i % 37 == 0 {
                        db_pool.push(item["raw"].clone());
                    }
                }
            }
        }
        if seed(&id).is_multiple_of(3) {
            // The active item set shared, the shared set (of several
            // items) dragged back into the build, and both lists reordered
            for r in [
                json!({"cmd": "control", "path": "items.setManage", "click": true}),
                json!({"cmd": "control", "path": "popup.setList", "sel": 1, "dragTo": "popup.sharedList"}),
                json!({"cmd": "control", "path": "popup.sharedList", "sel": 1, "dragTo": "popup.setList"}),
                json!({"cmd": "control", "path": "popup.setList", "sel": 1, "moveTo": 3}),
                json!({"cmd": "control", "path": "popup.sharedList", "sel": 1, "moveTo": 3}),
                json!({"cmd": "closePopup"}),
            ] {
                // Upstream adds the dragged set's items in `pairs` order of
                // their slot names, so their ids depend on LuaJIT's string
                // hash seed, as then do all later item steps
                if r["dragTo"] == "popup.setList" {
                    continue;
                }
                log.push(r.to_string());
                answer(d.request(&r.to_string()), "shared sets");
                assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
                compare_views(
                    d,
                    &["state", "items"],
                    &format!("shared sets {r}"),
                    &mut out,
                );
            }
        }
        let mut items = compare(d, &json!({"cmd": "items"}), "start", &mut out);
        if let Some(a) = items["ok"]["items"].as_array() {
            pool.extend(a.iter().map(|i| i["raw"].clone()));
        }
        let mut ambiguous = false;
        for step in 0..steps_per_build {
            if !out.is_empty() {
                break;
            }
            let pick = |rng: &mut Lcg, a: &J| -> Option<J> {
                let a = a.as_array()?;
                (!a.is_empty()).then(|| a[rng.below(a.len())].clone())
            };
            let slots: Vec<J> = items["ok"]["slots"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|s| s["shown"] == true)
                .collect();
            let specs = answer(d.request(r#"{"cmd":"treeSpecs"}"#), "treeSpecs");
            let n_specs = specs["ok"]["list"].as_array().map_or(1, Vec::len);
            let groups = answer(d.request(r#"{"cmd":"skills"}"#), "skills")["ok"]["groups"]
                .as_array()
                .map_or(0, Vec::len);
            let req = match rng.below(14) {
                0 | 1 if !slots.is_empty() => {
                    let slot = &slots[rng.below(slots.len())];
                    let item = pick(&mut rng, &slot["candidates"])
                        .filter(|_| rng.below(4) != 0)
                        .unwrap_or(json!(0));
                    json!({"cmd": "equipItem", "slot": slot["name"], "id": item})
                }
                2 => match pick(&mut rng, &items["ok"]["items"]) {
                    Some(i) => json!({"cmd": "deleteItem", "id": i["id"]}),
                    None => continue,
                },
                3 => match pick(&mut rng, &items["ok"]["itemSets"]) {
                    Some(s) => json!({"cmd": "selectItemSet", "id": s["id"]}),
                    None => continue,
                },
                4 => json!({"cmd": "selectTreeSpec", "index": rng.below(n_specs) + 1}),
                5 => json!({"cmd": "selectConfigSet", "id": rng.below(2) + 1}),
                6 if groups > 0 => {
                    let c = compare(
                        d,
                        &json!({"cmd": "copySocketGroup", "index": rng.below(groups) + 1}),
                        &format!("step {step}"),
                        &mut out,
                    );
                    match c["ok"]["text"].as_str() {
                        Some(t) => json!({"cmd": "pasteSocketGroup", "text": t}),
                        None => continue,
                    }
                }
                8 => {
                    let text = if rng.below(3) == 0 && !db_pool.is_empty() {
                        &db_pool[rng.below(db_pool.len())]
                    } else if rng.below(4) == 0 && !forbidden.is_empty() {
                        &forbidden[rng.below(forbidden.len())]
                    } else {
                        &pool[rng.below(pool.len())]
                    };
                    match pick(&mut rng, &J::Array(slots.clone())).filter(|_| rng.below(2) == 0) {
                        Some(slot) => json!({"cmd": "addItem", "text": text, "slot": slot["name"]}),
                        None => json!({"cmd": "addItem", "text": text}),
                    }
                }
                9 => match pick(&mut rng, &items["ok"]["items"]) {
                    Some(i) => {
                        let text = &pool[rng.below(pool.len())];
                        json!({"cmd": "editItem", "id": i["id"], "text": text})
                    }
                    None => continue,
                },
                10 | 11 => {
                    let open = match pick(&mut rng, &items["ok"]["items"]) {
                        Some(i) if rng.below(2) == 0 => {
                            json!({"cmd": "setDisplayItem", "id": i["id"]})
                        }
                        _ => json!({"cmd": "setDisplayItem", "text": pool[rng.below(pool.len())]}),
                    };
                    compare(d, &open, &format!("step {step}"), &mut out);
                    log.push(open.to_string());
                    let label = format!("step {step} {open}");
                    compare_display(d, &label, &log, &mut out);
                    json!({"cmd": "saveDisplayItem"})
                }
                13 => {
                    // The item editor: an item opened, random changes to
                    // its controls, then saved
                    let open = match pick(&mut rng, &items["ok"]["items"]) {
                        Some(i) if rng.below(2) == 0 => {
                            json!({"cmd": "setDisplayItem", "id": i["id"]})
                        }
                        _ => json!({"cmd": "setDisplayItem", "text": pool[rng.below(pool.len())]}),
                    };
                    answer(d.request(&open.to_string()), "open");
                    log.push(open.to_string());
                    let mut fell_back = !d.typed_active();
                    for _ in 0..rng.below(4) + 1 {
                        if fell_back {
                            break;
                        }
                        // Shown on both, as the editor is drawn before a click:
                        // upstream's sliders take their values when drawn
                        let shown =
                            compare_display(d, &format!("step {step} {open}"), &log, &mut out);
                        let controls: Vec<J> = shown["ok"]["controls"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|c| {
                                let p = c["path"].as_str().unwrap_or("");
                                c["enabled"] == true
                                    && c["class"] != "LabelControl"
                                    && (c["class"] != "ButtonControl"
                                        || p.contains("AddSocket")
                                        || p.contains("Enchant")
                                        || p.contains("Anoint")
                                        || p.contains("Corrupt")
                                        || p.contains("AddImplicit")
                                        || p.contains("AddCustom")
                                        || p.contains("AddCrucible")
                                        || p.contains("CustomModifierRemove"))
                            })
                            .collect();
                        // The popups more often than the other controls
                        let opens = |p: &str| {
                            p.contains("Enchant")
                                || p.contains("Anoint")
                                || p.contains("Corrupt")
                                || p.contains("AddImplicit")
                                || p.contains("AddCustom")
                                || p.contains("AddCrucible")
                        };
                        let openers: Vec<J> = controls
                            .iter()
                            .filter(|c| c["path"].as_str().is_some_and(opens))
                            .cloned()
                            .collect();
                        let popup =
                            pick(&mut rng, &J::Array(openers)).filter(|_| rng.below(3) == 0);
                        // The modifier sorting now and then too
                        let sorting = controls
                            .iter()
                            .find(|c| c["path"] == "items.craftingSorting")
                            .cloned()
                            .filter(|_| rng.below(6) == 0);
                        let Some(c) = popup
                            .or(sorting)
                            .or_else(|| pick(&mut rng, &J::Array(controls)))
                        else {
                            break;
                        };
                        let path = c["path"].clone();
                        let r = match c["class"].as_str().unwrap_or("") {
                            "DropDownControl" => {
                                let n = c["list"].as_array().map_or(1, Vec::len);
                                json!({"cmd": "control", "path": path, "sel": rng.below(n) + 1})
                            }
                            "EditControl" => {
                                let text = ["0", "20", "7", "", "28"][rng.below(5)];
                                json!({"cmd": "control", "path": path, "text": text})
                            }
                            "CheckBoxControl" => {
                                json!({"cmd": "control", "path": path, "state": c["state"] != true})
                            }
                            "SliderControl" => {
                                let val = rng.below(11) as f64 / 10.0;
                                json!({"cmd": "control", "path": path, "val": val})
                            }
                            _ => json!({"cmd": "control", "path": path, "click": true}),
                        }
                        .to_string();
                        if r.contains("craftingSorting") {
                            *popup_inputs
                                .entry("items.craftingSorting".into())
                                .or_default() += 1;
                        }
                        answer(d.request(&r), "editor control");
                        log.push(r.clone());
                        if !d.typed_active() {
                            fell_back = true;
                            break;
                        }
                        let label = format!("step {step} {r}");
                        if r.contains("click") && opens(&r) {
                            // The popup: random choices, then one of the
                            // buttons that close it
                            popups += 1;
                            compare(d, &json!({"cmd": "state"}), &label, &mut out);
                            let mut closed = false;
                            for _ in 0..rng.below(6) {
                                let st = answer(d.request(r#"{"cmd":"state"}"#), "state");
                                let popup = &st["ok"]["popups"][0];
                                let mut inputs: Vec<J> = popup["controls"]
                                    .as_array()
                                    .cloned()
                                    .unwrap_or_default()
                                    .into_iter()
                                    // Sorting by power only now and then
                                    .filter(|c| c["path"] != "popup.sort" || rng.below(4) == 0)
                                    .collect();
                                for b in popup["buttons"].as_array().into_iter().flatten() {
                                    if b["name"] == "implicits" || b["name"] == "rolls" {
                                        inputs.push(json!({"class": "ButtonControl", "path": format!("popup.{}", b["name"].as_str().unwrap_or(""))}));
                                    }
                                }
                                let Some(c) = pick(&mut rng, &J::Array(inputs)) else {
                                    break;
                                };
                                let r = match c["class"].as_str().unwrap_or("") {
                                    "CheckBoxControl" => {
                                        json!({"cmd": "control", "path": c["path"], "state": c["state"] != true})
                                    }
                                    "SliderControl" => {
                                        let val = rng.below(11) as f64 / 10.0;
                                        json!({"cmd": "control", "path": c["path"], "val": val})
                                    }
                                    "ButtonControl" => {
                                        json!({"cmd": "control", "path": c["path"], "click": true})
                                    }
                                    "EditControl" => {
                                        let text = ["", "life", "(fire|cold) damage", "energy", "z"][rng.below(5)];
                                        json!({"cmd": "control", "path": c["path"], "text": text})
                                    }
                                    _ => {
                                        let list = c["list"].as_array().cloned().unwrap_or_default();
                                        let i = rng.below(list.len().max(1));
                                        if corruption_tied(&levels, &c, &list, i) {
                                            *popup_inputs
                                                .entry("tied implicit left out".into())
                                                .or_default() += 1;
                                            continue;
                                        }
                                        json!({"cmd": "control", "path": c["path"], "sel": i + 1})
                                    }
                                }
                                .to_string();
                                *popup_inputs
                                    .entry(c["path"].as_str().unwrap_or("").to_string())
                                    .or_default() += 1;
                                answer(d.request(&r), "popup control");
                                log.push(r.clone());
                                if !d.typed_active() {
                                    closed = true;
                                    break;
                                }
                                compare(
                                    d,
                                    &json!({"cmd": "state"}),
                                    &format!("step {step} {r}"),
                                    &mut out,
                                );
                            }
                            if closed {
                                fell_back = true;
                                break;
                            }
                            let st = answer(d.request(r#"{"cmd":"state"}"#), "state");
                            // Hover tooltips: an entry of an input, and the
                            // save button
                            let inputs = st["ok"]["popups"][0]["controls"].clone();
                            if let Some(c) = pick(&mut rng, &inputs).filter(|c| {
                                c["path"] != "popup.sort" && c["path"] != "popup.notableDB.sort"
                            }) {
                                let list = c["list"].as_array().cloned().unwrap_or_default();
                                let n = list.len().max(1);
                                let index = rng.below(n);
                                // An entry tied with a neighbour on the sort
                                // key sits where `pairs` put it, so against
                                // the oracle the same index can be another mod
                                let tied = |j: usize| {
                                    j < list.len()
                                        && list[j].is_string()
                                        && [j.wrapping_sub(1), j + 1].iter().any(|&k| {
                                            list.get(k).is_some_and(|o| {
                                                mod_list_key(o) == mod_list_key(&list[j])
                                            })
                                        })
                                };
                                if !tied(index) {
                                    let req = json!({"cmd": "controlTooltip", "path": c["path"], "index": index + 1});
                                    compare(d, &req, &format!("step {step}"), &mut out);
                                    *popup_inputs.entry("tooltip".into()).or_default() += 1;
                                }
                            }
                            if rng.below(2) == 0 {
                                let req = json!({"cmd": "controlTooltip", "path": "popup.save"});
                                compare(d, &req, &format!("step {step}"), &mut out);
                            }
                            let mut closing: Vec<String> = st["ok"]["popups"][0]["buttons"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|b| b["name"].as_str().map(String::from))
                                .filter(|n| n == "save" || n == "remove" || n == "close")
                                .collect();
                            closing.push("save".into());
                            let button = &closing[rng.below(closing.len())];
                            let r = json!({"cmd": "popupButton", "name": button}).to_string();
                            answer(d.request(&r), "popup button");
                            log.push(r.clone());
                            if !d.typed_active() {
                                fell_back = true;
                                break;
                            }
                        }
                        compare_display(d, &label, &log, &mut out);
                        compare(d, &json!({"cmd": "state"}), &label, &mut out);
                    }
                    if fell_back {
                        json!({"cmd": "state"})
                    } else {
                        json!({"cmd": "saveDisplayItem"})
                    }
                }
                7 => {
                    // The item list: rows selected, clicked (Ctrl to equip,
                    // twice to edit), filtered, sorted and deleted, a
                    // confirmation answered
                    let paths = [
                        "items.itemList",
                        "items.itemList.loadoutFilter",
                        "items.itemList.sort",
                        "items.itemList.deleteUnused",
                        "items.itemList.deleteAll",
                        "items.itemList.delete",
                        "items.sharedItemList",
                        "items.sharedItemList.delete",
                    ];
                    let view = json!({"cmd": "controls", "paths": paths});
                    let mut fell_back = false;
                    for _ in 0..rng.below(4) + 1 {
                        let label = format!("step {step} item list");
                        let c = compare(d, &view, &label, &mut out);
                        let rows = c["ok"]["items.itemList"]["list"]
                            .as_array()
                            .map_or(0, Vec::len);
                        let filters = c["ok"]["items.itemList.loadoutFilter"]["list"]
                            .as_array()
                            .map_or(1, Vec::len);
                        if rows > 0 && rng.below(3) == 0 {
                            let index = rng.below(rows) + 1;
                            let req = json!({"cmd": "controlTooltip", "path": "items.itemList", "index": index});
                            compare(d, &req, &label, &mut out);
                            *popup_inputs
                                .entry("items.itemList tooltip".into())
                                .or_default() += 1;
                        }
                        let click =
                            |path: &str| json!({"cmd": "control", "path": path, "click": true});
                        let shared = c["ok"]["items.sharedItemList"]["list"]
                            .as_array()
                            .map_or(0, Vec::len);
                        let r = match rng.below(16) {
                            15 => {
                                // The tab's own controls: their descriptions,
                                // a set's tooltip, then one of them used
                                let paths = [
                                    "items.setSelect",
                                    "items.specSelect",
                                    "items.weaponSwap1",
                                    "items.weaponSwap2",
                                    "items.craftDisplayItem",
                                    "items.newDisplayItem",
                                    "items.setManage",
                                    "items.specButton",
                                ];
                                let c = compare(
                                    d,
                                    &json!({"cmd": "controls", "paths": paths}),
                                    &label,
                                    &mut out,
                                );
                                let sets = c["ok"]["items.setSelect"]["list"]
                                    .as_array()
                                    .map_or(1, Vec::len);
                                let tip = json!({"cmd": "controlTooltip", "path": "items.setSelect", "index": rng.below(sets) + 1});
                                compare(d, &tip, &label, &mut out);
                                let path = paths[rng.below(6)];
                                *popup_inputs.entry(path.into()).or_default() += 1;
                                match path {
                                    "items.setSelect" => {
                                        json!({"cmd": "control", "path": path, "sel": rng.below(sets + 1) + 1})
                                    }
                                    "items.specSelect" => {
                                        let n =
                                            c["ok"][path]["list"].as_array().map_or(1, Vec::len);
                                        json!({"cmd": "control", "path": path, "sel": rng.below(n + 1) + 1})
                                    }
                                    "items.craftDisplayItem" | "items.newDisplayItem" => {
                                        // A popup opens: driven, then closed
                                        let r =
                                            json!({"cmd": "control", "path": path, "click": true})
                                                .to_string();
                                        answer(d.request(&r), "items control");
                                        log.push(r);
                                        if !d.typed_active()
                                            || drive_popups(
                                                d,
                                                &mut rng,
                                                &label,
                                                &mut log,
                                                &mut out,
                                                &mut popup_inputs,
                                            )
                                        {
                                            fell_back = true;
                                            break;
                                        }
                                        continue;
                                    }
                                    _ => json!({"cmd": "control", "path": path, "click": true}),
                                }
                            }
                            13 if rng.below(3) == 0 => {
                                // A row of the item list or the shared item
                                // list dragged within its list
                                let (src, n) = if rng.below(2) == 0 {
                                    ("items.itemList", rows)
                                } else {
                                    ("items.sharedItemList", shared)
                                };
                                if n == 0 {
                                    continue;
                                }
                                *popup_inputs.entry(format!("move {src}")).or_default() += 1;
                                json!({"cmd": "control", "path": src, "sel": rng.below(n) + 1, "moveTo": rng.below(n + 1) + 1})
                            }
                            13 => {
                                // A row dragged between the item list, the
                                // databases and the shared item list
                                let (src, n, dst) = match rng.below(4) {
                                    0 => ("items.itemList", rows, "items.sharedItemList"),
                                    1 => ("items.sharedItemList", shared, "items.itemList"),
                                    k => {
                                        let db = if rng.below(2) == 0 {
                                            "items.uniqueDB"
                                        } else {
                                            "items.rareDB"
                                        };
                                        let c = compare(
                                            d,
                                            &json!({"cmd": "controls", "paths": [db]}),
                                            &label,
                                            &mut out,
                                        );
                                        let n = c["ok"][db]["list"].as_array().map_or(0, Vec::len);
                                        (
                                            db,
                                            n,
                                            if k == 2 {
                                                "items.itemList"
                                            } else {
                                                "items.sharedItemList"
                                            },
                                        )
                                    }
                                };
                                if n == 0 {
                                    continue;
                                }
                                // Or onto a shown slot, or the minion drop-down
                                if rng.below(3) == 0 {
                                    let dst = match rng.below(6) {
                                        0 => "build.mainSkillMinion".to_string(),
                                        _ if !slots.is_empty() => format!(
                                            "slots.{}",
                                            slots[rng.below(slots.len())]["name"]
                                                .as_str()
                                                .unwrap_or("")
                                        ),
                                        _ => continue,
                                    };
                                    *popup_inputs
                                        .entry(format!("drag {src} {}", &dst[..5]))
                                        .or_default() += 1;
                                    json!({"cmd": "control", "path": src, "sel": rng.below(n) + 1, "dragTo": dst})
                                } else {
                                    let target_len = if dst == "items.itemList" {
                                        rows
                                    } else {
                                        shared
                                    };
                                    let mut r = json!({"cmd": "control", "path": src, "sel": rng.below(n) + 1, "dragTo": dst});
                                    if rng.below(2) == 0 {
                                        r["at"] = json!(rng.below(target_len + 1) + 1);
                                    }
                                    *popup_inputs
                                        .entry(format!("drag {src} {dst}"))
                                        .or_default() += 1;
                                    r
                                }
                            }
                            14 if shared > 0 => {
                                // The shared item list: a row's tooltip,
                                // selected, clicked twice or deleted
                                let index = rng.below(shared) + 1;
                                let req = json!({"cmd": "controlTooltip", "path": "items.sharedItemList", "index": index});
                                compare(d, &req, &label, &mut out);
                                *popup_inputs
                                    .entry("items.sharedItemList".into())
                                    .or_default() += 1;
                                match rng.below(4) {
                                    0 if c["ok"]["items.sharedItemList.delete"]["enabled"]
                                        == true =>
                                    {
                                        click("items.sharedItemList.delete")
                                    }
                                    1 => {
                                        json!({"cmd": "control", "path": "items.sharedItemList", "key": "DELETE"})
                                    }
                                    2 => {
                                        json!({"cmd": "control", "path": "items.sharedItemList", "sel": index, "click": true, "doubleClick": true})
                                    }
                                    _ => {
                                        json!({"cmd": "control", "path": "items.sharedItemList", "sel": index})
                                    }
                                }
                            }
                            12 => {
                                // Manage Item, Skill or Config Sets
                                let path = [
                                    "items.setManage",
                                    "skills.setManage",
                                    "configTab.setManage",
                                    "items.specButton",
                                ][rng.below(4)];
                                let r = json!({"cmd": "control", "path": path, "click": true})
                                    .to_string();
                                *popup_inputs.entry(path.into()).or_default() += 1;
                                answer(d.request(&r), "manage");
                                log.push(r);
                                if !d.typed_active()
                                    || drive_popups(
                                        d,
                                        &mut rng,
                                        &label,
                                        &mut log,
                                        &mut out,
                                        &mut popup_inputs,
                                    )
                                {
                                    fell_back = true;
                                    break;
                                }
                                continue;
                            }
                            10 | 11 => {
                                // A row of an item database
                                let db = if rng.below(2) == 0 {
                                    "items.uniqueDB"
                                } else {
                                    "items.rareDB"
                                };
                                let c = compare(
                                    d,
                                    &json!({"cmd": "controls", "paths": [db]}),
                                    &label,
                                    &mut out,
                                );
                                let n = c["ok"][db]["list"].as_array().map_or(0, Vec::len);
                                if n == 0 {
                                    continue;
                                }
                                let index = rng.below(n) + 1;
                                if rng.below(3) == 0 {
                                    let req = json!({"cmd": "controlTooltip", "path": db, "index": index});
                                    compare(d, &req, &label, &mut out);
                                    *popup_inputs.entry(format!("{db} tooltip")).or_default() += 1;
                                }
                                let mut r = json!({"cmd": "control", "path": db, "sel": index, "click": true});
                                if rng.below(2) == 0 {
                                    r["ctrl"] = json!(true);
                                    r["shift"] = json!(rng.below(2) == 0);
                                } else {
                                    r["doubleClick"] = json!(true);
                                }
                                r
                            }
                            0..=3 if rows > 0 => {
                                let mut r = json!({"cmd": "control", "path": "items.itemList", "sel": rng.below(rows) + 1});
                                match rng.below(4) {
                                    0 => {
                                        r["click"] = json!(true);
                                        r["doubleClick"] = json!(true);
                                    }
                                    1 => {
                                        r["click"] = json!(true);
                                        r["ctrl"] = json!(true);
                                        r["shift"] = json!(rng.below(2) == 0);
                                    }
                                    2 => r["click"] = json!(true),
                                    _ => {}
                                }
                                r
                            }
                            4 | 5 => {
                                json!({"cmd": "control", "path": "items.itemList.loadoutFilter", "sel": rng.below(filters) + 1})
                            }
                            6 => click("items.itemList.sort"),
                            7 => click("items.itemList.deleteUnused"),
                            8 => click("items.itemList.deleteAll"),
                            // A disabled button cannot be clicked
                            _ if c["ok"]["items.itemList.delete"]["enabled"] == true
                                && rng.below(2) == 0 =>
                            {
                                click("items.itemList.delete")
                            }
                            _ => {
                                json!({"cmd": "control", "path": "items.itemList", "key": "DELETE"})
                            }
                        };
                        let key = r["path"].as_str().unwrap_or("").to_string()
                            + if r["doubleClick"] == true {
                                " double"
                            } else if r["ctrl"] == true {
                                " ctrl"
                            } else {
                                ""
                            };
                        *popup_inputs.entry(key).or_default() += 1;
                        let r = r.to_string();
                        answer(d.request(&r), "item list");
                        log.push(r.clone());
                        if !d.typed_active() {
                            fell_back = true;
                            break;
                        }
                        let label = format!("step {step} {r}");
                        let st = compare(d, &json!({"cmd": "state"}), &label, &mut out);
                        let title = st["ok"]["popups"][0]["title"].as_str().unwrap_or("");
                        if title == "Delete Item" || title == "Delete All" {
                            let confirm =
                                rng.below(3) != 0 && (title == "Delete Item" || rng.below(2) == 0);
                            let r = if confirm {
                                json!({"cmd": "popupButton", "name": "confirm"})
                            } else {
                                json!({"cmd": "closePopup"})
                            }
                            .to_string();
                            *popup_inputs
                                .entry(format!("{title} confirm {confirm}"))
                                .or_default() += 1;
                            answer(d.request(&r), "confirmation");
                            log.push(r.clone());
                            if !d.typed_active() {
                                fell_back = true;
                                break;
                            }
                            compare(
                                d,
                                &json!({"cmd": "state"}),
                                &format!("step {step} {r}"),
                                &mut out,
                            );
                        }
                        compare_display(d, &label, &log, &mut out);
                    }
                    if !fell_back {
                        compare(d, &view, &format!("step {step} item list end"), &mut out);
                    }
                    json!({"cmd": "state"})
                }
                12 => {
                    // Craft Item: random choices, Create or Cancel, the
                    // text editor of a unique, then the item saved
                    let types = 70;
                    let mut reqs = vec![json!({"cmd": "craftItem"})];
                    for _ in 0..rng.below(4) {
                        reqs.push(match rng.below(4) {
                            0 => json!({"cmd": "control", "path": "popup.rarity", "sel": rng.below(5) + 1}),
                            1 => json!({"cmd": "control", "path": "popup.type", "sel": rng.below(types) + 1}),
                            2 => json!({"cmd": "control", "path": "popup.base", "sel": rng.below(12) + 1}),
                            _ => {
                                let text = ["", "Doom Crest", " "][rng.below(3)];
                                json!({"cmd": "control", "path": "popup.title", "text": text})
                            }
                        });
                    }
                    let cancel = rng.below(6) == 0;
                    reqs.push(json!({"cmd": "popupButton", "name": if cancel { "cancel" } else { "save" }}));
                    let mut fell_back = false;
                    for r in &reqs {
                        let r = r.to_string();
                        answer(d.request(&r), "craft step");
                        log.push(r.clone());
                        if !d.typed_active() {
                            fell_back = true;
                            break;
                        }
                        let label = format!("step {step} {r}");
                        compare(d, &json!({"cmd": "state"}), &label, &mut out);
                        compare_display(d, &label, &log, &mut out);
                    }
                    if fell_back || cancel {
                        json!({"cmd": "state"})
                    } else {
                        // The text editor a unique opens, saved or closed
                        let st = answer(d.request(r#"{"cmd":"state"}"#), "state");
                        if st["ok"]["popups"][0]["title"] == "Edit Item Text" {
                            let r = if rng.below(4) == 0 {
                                json!({"cmd": "closePopup"})
                            } else {
                                json!({"cmd": "popupButton", "name": "save"})
                            };
                            answer(d.request(&r.to_string()), "edit text");
                            log.push(r.to_string());
                        }
                        json!({"cmd": "saveDisplayItem"})
                    }
                }
                _ => {
                    let text = ["1", "50", "100", "150", "", "37"][rng.below(6)];
                    json!({"cmd": "control", "path": "build.characterLevel", "text": text})
                }
            };
            let label = format!("step {step}");
            let r = req.to_string();
            let t = Instant::now();
            answer(d.request(&r), "typed edit");
            log.push(r.clone());
            times[0] += t.elapsed();
            if !d.typed_active() {
                let e = d.typed_error.clone().unwrap_or_default();
                assert!(e.starts_with("not ported"), "{id}: {label} {r}: {e}");
                skipped.push(format!("{id}: {r}: {e}"));
                if e.contains("upstream fails") {
                    // Upstream's own assert leaves its session broken for
                    // the builds after: a fresh one for them
                    at_build(d, &id);
                    *d = Dispatcher::new(session(), data());
                }
                break;
            }
            let t = Instant::now();
            answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
            times[1] += t.elapsed();
            let before = out.len();
            for f in ["state", "outputs", "skills", "treeSpecs"] {
                compare(d, &json!({"cmd": f}), &format!("{label} {r}"), &mut out);
            }
            let paths = [
                "build.characterLevel",
                "build.classDrop",
                "build.ascendDrop",
            ];
            compare(
                d,
                &json!({"cmd": "controls", "paths": paths}),
                &format!("{label} {r}"),
                &mut out,
            );
            items = compare(
                d,
                &json!({"cmd": "items"}),
                &format!("{label} {r}"),
                &mut out,
            );
            if out.len() > before && weapon_slot_ambiguous(d, &req) {
                out.truncate(before);
                weapon_skips += 1;
                skipped.push(format!(
                    "{id}: {label} {r}: a non-weapon in Weapon 1, which upstream fails on when `pairs(self.slots)` reaches Weapon 2 first"
                ));
                ambiguous = true;
                break;
            }
            steps += 1;
        }
        if out.is_empty() && d.typed_active() && !ambiguous {
            compare_saves(d, "after the edits", &mut out);
        }
        if !out.is_empty() {
            let n = out.len();
            out.truncate(8);
            failures.push(format!("{id} ({n}):\n  {}", out.join("\n  ")));
        }
    }
    eprintln!(
        "{steps} item and set edits ({popups} item editor popups, inputs {popup_inputs:?}): typed {:.1?}, oracle {:.1?} (with its replays), {weapon_skips} builds ended by a non-weapon in Weapon 1\nskipped:\n{}",
        times[0],
        times[1],
        skipped.join("\n")
    );
    assert!(
        weapon_skips <= WEAPON_SLOT_SKIPS,
        "{weapon_skips} builds ended by a non-weapon in Weapon 1, more than {WEAPON_SLOT_SKIPS}:\n{}",
        skipped.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Whether the reference failed on an item edit that put a non-weapon
/// (`req`'s item text) into Weapon 1, and failed so: upstream equips it,
/// then `ItemsTab:PopulateSlots` goes through `pairs(self.slots)`, and
/// when it reaches Weapon 2 before Weapon 1 has dropped the item,
/// `IsItemValidForSlot` indexes `weaponTypeInfo` with its type and fails
/// (leaving the build broken), so LuaJIT's string hash decides
fn weapon_slot_ambiguous(d: &mut Dispatcher, req: &J) -> bool {
    let Some(text) = req["text"].as_str() else {
        return false;
    };
    if !matches!(req["cmd"].as_str(), Some("addItem" | "editItem")) {
        return false;
    }
    let Some(alt) = ALTERNATES.get() else {
        return false;
    };
    // The base: a line of its own, or in a magic item's name
    let base = text.lines().skip(1).take(2).find_map(|l| {
        alt.bases
            .iter()
            .filter(|b| l.contains(b.as_str()))
            .max_by_key(|b| b.len())
    });
    let non_weapon = base.is_some_and(|b| !alt.weapon_bases.contains(b));
    if !non_weapon {
        return false;
    }
    // That failure, and no other: asked of the reference itself, not after
    // replaying the edits it failed on
    let last = answer(
        d.reference().request(r#"{"cmd":"oracleLastError"}"#),
        "oracleLastError",
    );
    last["ok"].as_str().is_some_and(|e| {
        engine::pat::is_match(
            e,
            "^Classes/ItemsTab%.lua:%d+: attempt to index a nil value",
        )
    })
}

/// Builds an items shard may end early for [`weapon_slot_ambiguous`]: more
/// would be a regression hiding behind upstream's nondeterminism
const WEAPON_SLOT_SKIPS: usize = 3;

/// `displayItem` of both. The tooltip's stat comparison of the
/// oracle can carry another build's mutation of upstream's shared
/// data (`ProcessSocketGroup` clears a triggered granted skill's level
/// cost): lines that differ are asked again of a fresh oracle session, with
/// the edits of `log` since the load, and aligned when that one agrees
/// Random choices in the front popup and the ones it opens (a list's
/// rows clicked and keyed, enabled buttons, edits' text, a row's tooltip),
/// the state compared after each, then every popup closed; whether the
/// typed session fell back
fn drive_popups(
    d: &mut Dispatcher,
    rng: &mut Lcg,
    label: &str,
    log: &mut Vec<String>,
    out: &mut Vec<String>,
    counts: &mut std::collections::BTreeMap<String, usize>,
) -> bool {
    let cmp = |d: &mut Dispatcher, req: &J, out: &mut Vec<String>| {
        let r = req.to_string();
        let typed = answer(d.request(&r), "typed");
        let tr = answer(d.reference_request(&r), "oracle");
        diff(&typed, &tr, &format!("{label} {r}"), out);
        typed
    };
    let choices = rng.below(8) + 1;
    for i in 0..choices + 6 {
        let st = cmp(d, &json!({"cmd": "state"}), out);
        let Some(popup) = st["ok"]["popups"].get(0).cloned() else {
            return false;
        };
        let title = popup["title"].as_str().unwrap_or("").to_string();
        let buttons: Vec<String> = popup["buttons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["enabled"] == true)
            .filter_map(|b| b["name"].as_str().map(String::from))
            .collect();
        let r = if i >= choices {
            // Closing: Done or Cancel, else the popup closed
            match buttons.iter().find(|b| *b == "close" || *b == "cancel") {
                Some(b) => json!({"cmd": "popupButton", "name": b}),
                None => json!({"cmd": "closePopup"}),
            }
        } else {
            let mut inputs: Vec<J> = popup["controls"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|c| c["enabled"] == true)
                .collect();
            for b in &buttons {
                inputs.push(json!({"class": "PopupButton", "name": b}));
            }
            // Import Tree, Export Tree and Done, or Done alone, have no name
            let unnamed: &[usize] = match title.as_str() {
                "Manage Passive Trees" => &[2, 3, 4],
                "Manage Loadouts" => &[2],
                _ => &[],
            };
            for k in unnamed {
                inputs.push(json!({"class": "ButtonControl", "path": format!("popup.{k}")}));
            }
            if inputs.is_empty() {
                continue;
            }
            let c = &inputs[rng.below(inputs.len())];
            let path = c["path"].clone();
            let class = c["class"].as_str().unwrap_or("");
            let key = format!(
                "{title}: {}",
                c["path"].as_str().or(c["name"].as_str()).unwrap_or("")
            );
            *counts.entry(key).or_default() += 1;
            if class.ends_with("ListControl") {
                let n = c["list"].as_array().map_or(0, Vec::len);
                if n > 0 && rng.below(4) == 0 {
                    let req =
                        json!({"cmd": "controlTooltip", "path": path, "index": rng.below(n) + 1});
                    cmp(d, &req, out);
                }
                match rng.below(6) {
                    0 if c["sel"].is_number() => {
                        json!({"cmd": "control", "path": path, "key": "DELETE"})
                    }
                    1 if c["sel"].is_number() => {
                        json!({"cmd": "control", "path": path, "key": "F2"})
                    }
                    // Between the build's and the shared item sets
                    2 if n > 0 && (path == "popup.setList" || path == "popup.sharedList") => {
                        let dst = if path == "popup.setList" {
                            "popup.sharedList"
                        } else {
                            "popup.setList"
                        };
                        json!({"cmd": "control", "path": path, "sel": rng.below(n) + 1, "dragTo": dst})
                    }
                    // A row dragged within a mutable list
                    3 if n > 0
                        && matches!(
                            class,
                            "ItemSetListControl"
                                | "SkillSetListControl"
                                | "ConfigSetListControl"
                                | "PassiveSpecListControl"
                                | "BuildSetListControl"
                                | "SharedItemSetListControl"
                        ) =>
                    {
                        json!({"cmd": "control", "path": path, "sel": rng.below(n) + 1, "moveTo": rng.below(n + 1) + 1})
                    }
                    _ if n > 0 => {
                        let mut r = json!({"cmd": "control", "path": path, "sel": rng.below(n) + 1, "click": true});
                        if rng.below(2) == 0 {
                            r["doubleClick"] = json!(true);
                        }
                        r
                    }
                    _ => continue,
                }
            } else if class == "PopupButton" {
                json!({"cmd": "popupButton", "name": c["name"]})
            } else if class == "ButtonControl" {
                json!({"cmd": "control", "path": path, "click": true})
            } else if class == "EditControl" && title == "Import Tree" && path == "popup.edit" {
                json!({"cmd": "control", "path": path, "text": tree_link(d, rng)})
            } else if class == "EditControl" {
                let text = ["New set", "", " ", "Alt {1}", "Default", "Copy"][rng.below(6)];
                json!({"cmd": "control", "path": path, "text": text})
            } else if class == "CheckBoxControl" {
                json!({"cmd": "control", "path": path, "state": c["state"] != true})
            } else {
                let n = c["list"].as_array().map_or(1, Vec::len);
                json!({"cmd": "control", "path": path, "sel": rng.below(n) + 1})
            }
        };
        let r = r.to_string();
        answer(d.request(&r), "popup step");
        log.push(r);
        if !d.typed_active() {
            return true;
        }
    }
    // Whatever is still open
    for _ in 0..8 {
        let st = cmp(d, &json!({"cmd": "state"}), out);
        if st["ok"]["popups"].as_array().is_none_or(|p| p.is_empty()) {
            break;
        }
        let r = json!({"cmd": "closePopup"}).to_string();
        answer(d.request(&r), "close");
        log.push(r);
        if !d.typed_active() {
            return true;
        }
    }
    false
}

fn compare_display(d: &mut Dispatcher, label: &str, log: &[String], out: &mut Vec<String>) -> J {
    let r = json!({"cmd": "displayItem"}).to_string();
    let mut typed = answer(d.request(&r), "typed");
    let answer_typed = typed.clone();
    let mut tr = answer(d.reference_request(&r), "oracle");
    if !typed["ok"].is_object() || !tr["ok"].is_object() {
        diff(&typed, &tr, &format!("{label} {r}"), out);
        return answer_typed;
    }
    let (tl, rl) = (typed["ok"]["lines"].take(), tr["ok"]["lines"].take());
    diff(&typed, &tr, &format!("{label} {r}"), out);
    if tl != rl {
        let fresh = session();
        for e in log {
            answer(fresh.request(e), "fresh edit");
        }
        let fl = answer(fresh.request(&r), "fresh")["ok"]["lines"].take();
        if fl == tl {
            note_fallback("displayItem", "aligned with a fresh oracle session");
        } else {
            // Under their key, which the canonical forms go by
            let (tl, rl) = (json!({ "lines": tl }), json!({ "lines": rl }));
            diff(&tl, &rl, &format!("{label} {r}"), out);
        }
    }
    answer_typed
}

/// `saveXml` of both on the dispatcher's build: where they differ
fn compare_saves(d: &mut Dispatcher, label: &str, out: &mut Vec<String>) {
    compare_saves_with(d, label, out, |_| {});
}

/// [`compare_saves`] after item tooltips. Upstream's comparison without an
/// item calculates on the build's own gems: a skill only usable then gets its
/// first minion written on its gem, which the save shows. The typed engine's
/// tooltips change no build, so the oracle's `skillMinion` is left out where
/// the typed line is the same but for it.
fn compare_saves_after_hovers(d: &mut Dispatcher, label: &str, out: &mut Vec<String>) {
    let mut typed: Option<Vec<String>> = None;
    compare_saves_with(d, label, out, |save| {
        let Some(xml) = save["ok"]["xml"].as_str() else {
            return;
        };
        let lines: Vec<String> = xml.split('\n').map(String::from).collect();
        let Some(typed) = &typed else {
            typed = Some(lines);
            return;
        };
        let lines: Vec<String> = lines
            .into_iter()
            .enumerate()
            .map(|(i, line)| {
                let without = line.split_once(" skillMinion=\"").and_then(|(a, b)| {
                    let (_, b) = b.split_once('"')?;
                    Some(format!("{a}{b}"))
                });
                without.filter(|w| typed.get(i) == Some(w)).unwrap_or(line)
            })
            .collect();
        save["ok"]["xml"] = json!(lines.join("\n"));
    });
}

/// [`compare_saves`], with both files put through `canon` first
fn compare_saves_with(
    d: &mut Dispatcher,
    label: &str,
    out: &mut Vec<String>,
    mut canon: impl FnMut(&mut J),
) {
    let mut typed = answer(d.request(r#"{"cmd":"saveXml"}"#), "typed save");
    let mut tr = answer(d.reference_request(r#"{"cmd":"saveXml"}"#), "oracle save");
    unordered(&mut typed);
    unordered(&mut tr);
    canon(&mut typed);
    canon(&mut tr);
    let (a, b) = (typed["ok"]["xml"].as_str(), tr["ok"]["xml"].as_str());
    if a != b && std::env::var("DUMP_SAVES").is_ok() {
        eprintln!(
            "TYPED\n{}\nTRANSLATED\n{}",
            a.unwrap_or(""),
            b.unwrap_or("")
        );
    }
    if a != b {
        let (a, b) = (a.unwrap_or(""), b.unwrap_or(""));
        let line = a.lines().zip(b.lines()).position(|(x, y)| x != y);
        let at = |s: &str| {
            line.and_then(|l| s.lines().nth(l))
                .unwrap_or("")
                .to_string()
        };
        out.push(format!(
            "{label}: saveXml differs:\n  typed {:?}\n  oracle {:?}",
            at(a),
            at(b)
        ));
    }
}

/// `saveXml` and `saveCode` give the oracle's file, byte for byte;
/// a file saved by either loads in the other to the same file, sidebar
/// and outputs (design layer 8)
fn saves_match(d: &mut Dispatcher) {
    let (mut failures, mut times, mut n) = (Vec::new(), [Duration::ZERO; 2], 0);
    for (id, path) in mine(corpus()) {
        at_build(d, &id);
        let xml = std::fs::read_to_string(&path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let mut out = Vec::new();
        answer(d.reference_request(r#"{"cmd":"treeState"}"#), "oracle load");
        let t = Instant::now();
        let typed = answer(d.request(r#"{"cmd":"saveXml"}"#), "typed save");
        times[0] += t.elapsed();
        if !d.typed_active() {
            let e = d.typed_error.clone().unwrap_or_default();
            assert!(e.starts_with("not ported"), "{id}: saveXml: {e}");
            continue;
        }
        // The oracle replays the typed save first
        answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
        let t = Instant::now();
        let tr = answer(d.reference_request(r#"{"cmd":"saveXml"}"#), "oracle save");
        times[1] += t.elapsed();
        diff(&typed, &tr, "saveXml", &mut out);
        let code = |d: &mut Dispatcher, typed: bool| {
            let r = r#"{"cmd":"saveCode"}"#;
            answer(
                if typed {
                    d.request(r)
                } else {
                    d.reference_request(r)
                },
                "saveCode",
            )
        };
        let (a, b) = (code(d, true), code(d, false));
        diff(&a, &b, "saveCode", &mut out);
        let typed_xml = typed["ok"]["xml"].as_str().unwrap().to_string();
        let tr_xml = tr["ok"]["xml"].as_str().unwrap().to_string();
        // The typed file in the oracle
        let views: Vec<J> = ["state", "outputs"]
            .iter()
            .map(|c| answer(d.request(&json!({"cmd": c}).to_string()), c))
            .collect();
        let load = json!({"cmd": "loadXml", "xml": typed_xml}).to_string();
        answer(d.reference_request(&load), "oracle load");
        for (c, v) in ["state", "outputs"].iter().zip(&views) {
            let tr = answer(d.reference_request(&json!({"cmd": c}).to_string()), c);
            diff(v, &tr, &format!("typed file in the oracle: {c}"), &mut out);
        }
        answer(d.request(&load), "typed load");
        compare_saves(d, "typed file", &mut out);
        // The oracle file in the typed engine
        let load = json!({"cmd": "loadXml", "xml": tr_xml}).to_string();
        answer(d.request(&load), "typed load");
        compare_saves(d, "oracle file", &mut out);
        for c in ["state", "outputs"] {
            let t = answer(d.request(&json!({"cmd": c}).to_string()), c);
            let tr = answer(d.reference_request(&json!({"cmd": c}).to_string()), c);
            diff(&t, &tr, &format!("oracle file: {c}"), &mut out);
        }
        n += 1;
        if !out.is_empty() {
            out.truncate(6);
            failures.push(format!("{id}:\n  {}", out.join("\n  ")));
        }
    }
    eprintln!(
        "{n} builds saved: typed saveXml {:.1?}, oracle {:.1?}",
        times[0], times[1]
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A build file with each `<Spec>`'s nodes and masteries as a tree link,
/// as `PassiveSpec:EncodeURL` writes it
fn specs_as_urls(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(at) = rest.find("<Spec ") {
        out.push_str(&rest[..at]);
        let end = at + rest[at..].find('>').unwrap();
        let closed = rest[..end].ends_with('/');
        let tag = &rest[at + 6..if closed { end - 1 } else { end }];
        let mut attrs = Vec::new();
        let mut a = std::collections::HashMap::new();
        for part in tag.split('"').collect::<Vec<_>>().chunks(2) {
            if let [k, v] = part {
                let k = k.trim().trim_end_matches('=').to_string();
                a.insert(k.clone(), v.to_string());
                attrs.push((k, v.to_string()));
            }
        }
        let num = |k: &str| a.get(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        let mut ids: Vec<u32> = a["nodes"]
            .split(',')
            .filter_map(|n| n.parse().ok())
            .collect();
        ids.sort();
        let masteries: std::collections::HashMap<u32, u32> = a
            .get("masteryEffects")
            .map(|m| {
                m.split('}')
                    .filter_map(|e| {
                        let (n, e) = e.trim_start_matches([',', '{']).split_once(',')?;
                        Some((n.parse().ok()?, e.parse().ok()?))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut b: Vec<u8> = vec![0, 0, 0, 6, num("classId") as u8];
        b.push((num("secondaryAscendClassId") << 2 | num("ascendClassId")) as u8);
        let (mut nodes, mut clusters, mut mastery) = (Vec::new(), Vec::new(), Vec::new());
        for id in ids {
            if id < 65536 && nodes.len() < 255 * 2 {
                nodes.extend([(id / 256) as u8, (id % 256) as u8]);
                if let Some(e) = masteries.get(&id) {
                    mastery.extend([(e / 256) as u8, (e % 256) as u8]);
                    mastery.extend([(id / 256) as u8, (id % 256) as u8]);
                }
            } else if id >= 65536 {
                let c = id - 65536;
                clusters.extend([(c / 256) as u8, (c % 256) as u8]);
            }
        }
        b.push((nodes.len() / 2) as u8);
        b.extend(nodes);
        b.push((clusters.len() / 2) as u8);
        b.extend(clusters);
        b.push((mastery.len() / 4) as u8);
        b.extend(mastery);
        let url = base64(&b).replace('+', "-").replace('/', "_");
        out.push_str("<Spec");
        for (k, v) in attrs {
            if k != "nodes" && k != "masteryEffects" {
                out.push_str(&format!(" {k}=\"{v}\""));
            }
        }
        out.push_str(&format!(
            "><URL>https://www.pathofexile.com/passive-skill-tree/{url}</URL>"
        ));
        if closed {
            out.push_str("</Spec>");
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Standard base64 with padding
/// A tree link for Import Tree: the build's allocated nodes under another
/// class, on one of the sites and versions the popup reads, or a broken one
fn tree_link(d: &mut Dispatcher, rng: &mut Lcg) -> String {
    let st = answer(d.request(r#"{"cmd":"treeState"}"#), "treeState");
    let nodes: Vec<u64> = st["ok"]["alloc"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(J::as_u64)
        .filter(|n| *n < 65536)
        .take(200)
        .collect();
    // The selected masteries of those nodes: (node, effect)
    let masteries: Vec<(u64, u64)> = st["ok"]["masteries"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.parse().ok()?, v.as_u64()?)))
        .filter(|(n, _)| nodes.contains(n))
        .collect();
    let class = rng.below(7) as u8;
    let ascend = rng.below(4) as u8;
    match rng.below(10) {
        // A link PoEURL would resolve
        0 => return "http://poeurl.com/dABz".into(),
        // poeplanner's: little endian, its own version numbers
        1 | 2 => {
            let version: u16 = [51, 47, 33, 99][rng.below(4)];
            let mut b: Vec<u8> = vec![0, 0, 0, 0, 0, 0];
            b.extend(version.to_le_bytes());
            b.extend([class, rng.below(3) as u8, 0]);
            b.extend((nodes.len() as u16).to_le_bytes());
            for n in &nodes {
                b.extend((*n as u16).to_le_bytes());
            }
            b.extend([0, 0, 0, 0]);
            // Masteries on the latest tree only: an old one does not have
            // their nodes, which upstream fails on
            let ms: &[(u64, u64)] = if version == 51 { &masteries } else { &[] };
            b.extend((ms.len() as u16).to_le_bytes());
            for (n, e) in ms {
                b.extend((*n as u16).to_le_bytes());
                b.extend((*e as u16).to_le_bytes());
            }
            if rng.below(8) == 0 {
                b.truncate(10);
            }
            let code = base64(&b).replace('+', "-").replace('/', "_");
            return format!("https://poeplanner.com/{code}");
        }
        _ => {}
    }
    let (version, class) = match rng.below(8) {
        0 => (7, 1),
        1 => (6, 9),
        k => (if k == 2 { 4 } else { 6 }, class),
    };
    let k = rng.below(6);
    let prefix = [
        "https://www.pathofexile.com/passive-skill-tree/",
        "https://www.pathofexile.com/passive-skill-tree/3.15.0/",
        "https://www.pathofexile.com/fullscreen-passive-skill-tree/3.25.0/",
        "https://www.pathofexile.com/passive-skill-tree/2.6.2/",
        "https://poeskilltree.com/?v=3.20.0#",
        "https://www.pathofexile.com/passive-skill-tree/ruthless/",
    ][k];
    let mut b: Vec<u8> = vec![0, 0, 0, version, class, ascend];
    b.push(nodes.len() as u8);
    for n in &nodes {
        b.push((n / 256) as u8);
        b.push((n % 256) as u8);
    }
    b.push(0);
    // Masteries on the latest tree only (the first and the 2.6.2 links)
    let ms: &[(u64, u64)] = if k == 0 || k == 3 { &masteries } else { &[] };
    b.push(ms.len() as u8);
    for (n, e) in ms {
        b.extend([
            (e / 256) as u8,
            (e % 256) as u8,
            (n / 256) as u8,
            (n % 256) as u8,
        ]);
    }
    let code = base64(&b).replace('+', "-").replace('/', "_");
    if rng.below(8) == 0 {
        return format!("{prefix}AAAA");
    }
    format!("{prefix}{code}")
}

/// The active spec as a tree link of the latest tree, with its class and
/// masteries: the official format, or poeplanner's
fn own_tree_link(d: &mut Dispatcher, poe_planner: bool) -> String {
    let st = answer(d.request(r#"{"cmd":"treeState"}"#), "treeState");
    let nodes: Vec<u64> = st["ok"]["alloc"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(J::as_u64)
        .filter(|n| *n < 65536)
        .take(250)
        .collect();
    let masteries: Vec<(u64, u64)> = st["ok"]["masteries"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.parse().ok()?, v.as_u64()?)))
        .filter(|(n, _)| nodes.contains(n))
        .collect();
    let class = st["ok"]["classId"].as_u64().unwrap_or(0) as u8;
    let ascend = st["ok"]["ascendClassId"].as_u64().unwrap_or(0) as u8;
    let mut b: Vec<u8> = Vec::new();
    if poe_planner {
        b.extend([0, 0, 0, 0, 0, 0, 51, 0, class, ascend, 0]);
        b.extend((nodes.len() as u16).to_le_bytes());
        for n in &nodes {
            b.extend((*n as u16).to_le_bytes());
        }
        b.extend([0, 0, 0, 0]);
        b.extend((masteries.len() as u16).to_le_bytes());
        for (n, e) in &masteries {
            b.extend((*n as u16).to_le_bytes());
            b.extend((*e as u16).to_le_bytes());
        }
    } else {
        b.extend([0, 0, 0, 6, class, ascend, nodes.len() as u8]);
        for n in &nodes {
            b.extend([(n / 256) as u8, (n % 256) as u8]);
        }
        b.push(0);
        b.push(masteries.len() as u8);
        for (n, e) in &masteries {
            b.extend([
                (e / 256) as u8,
                (e % 256) as u8,
                (n / 256) as u8,
                (n % 256) as u8,
            ]);
        }
    }
    let code = base64(&b).replace('+', "-").replace('/', "_");
    if poe_planner {
        format!("https://poeplanner.com/{code}")
    } else {
        format!("https://www.pathofexile.com/passive-skill-tree/{code}")
    }
}

fn base64(b: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &x)| n | u32::from(x) << (16 - 8 * i));
        for i in 0..4 {
            if i <= c.len() {
                s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// `loadXml`, `loadCode`, `state`, `outputs` and `treeState`
fn commands_match(data: &'static TypedData, d: &mut Dispatcher) {
    let (mut failures, mut skipped, mut compared) = (Vec::new(), Vec::new(), 0);
    let mut times = [Duration::ZERO; 4];
    let mut builds: Vec<(String, String)> = corpus()
        .into_iter()
        .map(|(id, path)| {
            let xml = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            (id, xml)
        })
        .collect();
    // The character level's auto mode, on every tenth build
    let auto: Vec<(String, String)> = builds
        .iter()
        .step_by(every(10))
        .filter_map(|(id, xml)| {
            let at = xml.find("characterLevelAutoMode=\"")?;
            let end = at + xml[at..].find("\" ")? + 1;
            let v = format!(
                "{}characterLevelAutoMode=\"true\"{}",
                &xml[..at],
                &xml[end..]
            );
            Some((format!("{id}-auto"), v))
        })
        .collect();
    builds.extend(auto);
    // The specs as tree links (`<URL>`, the old format), on every tenth
    // build from the fifth
    let urls: Vec<(String, String)> = builds
        .iter()
        .skip(every(5) - 1)
        .step_by(every(10))
        .map(|(id, xml)| (format!("{id}-url"), specs_as_urls(xml)))
        .collect();
    builds.extend(urls);
    let builds = mine(builds);
    for (id, xml) in builds {
        at_build(d, &id);
        if let Err(e) = TypedSession::load(data, &xml, None) {
            skipped.push(format!("{id}: {e}"));
            note_fallback("loadXml", &e);
            continue;
        }
        let load = json!({"cmd": "loadXml", "xml": xml}).to_string();
        let t = Instant::now();
        answer(d.request(&load), "typed load");
        times[0] += t.elapsed();
        assert!(
            d.typed_active(),
            "{id}: the typed engine did not load the build"
        );
        let mut typed = Vec::new();
        for cmd in ["state", "outputs", "treeState"] {
            let t = Instant::now();
            typed.push(answer(d.request(&json!({"cmd": cmd}).to_string()), cmd));
            times[1] += t.elapsed();
        }
        let t = Instant::now();
        answer(d.reference_request(r#"{"cmd":"state"}"#), "oracle load");
        times[2] += t.elapsed();
        for (cmd, typed) in ["state", "outputs", "treeState"].iter().zip(typed) {
            let t = Instant::now();
            let tr = answer(d.reference_request(&json!({"cmd": cmd}).to_string()), cmd);
            times[3] += t.elapsed();
            let mut out = Vec::new();
            diff(&typed, &tr, cmd, &mut out);
            if !out.is_empty() {
                out.truncate(8);
                failures.push(format!("{id}:\n  {}", out.join("\n  ")));
            }
        }
        if compared == 0 {
            // A build code loads typed to the same sidebar
            let code = answer(d.reference_request(r#"{"cmd":"saveCode"}"#), "saveCode");
            let req = json!({"cmd": "loadCode", "code": code["ok"]["code"]}).to_string();
            answer(d.request(&req), "loadCode");
            assert!(
                d.typed_active(),
                "{id}: the typed engine did not load the build code"
            );
            let typed = answer(d.request(r#"{"cmd":"state"}"#), "state");
            let tr = answer(d.reference_request(r#"{"cmd":"state"}"#), "state");
            assert_eq!(typed, tr, "{id}: state after loadCode");
        }
        compared += 1;
    }
    eprintln!(
        "{compared} builds: typed load {:.1?}, typed state+outputs {:.1?}; oracle load and state {:.1?}, state+outputs {:.1?}",
        times[0], times[1], times[2], times[3]
    );
    eprintln!("skipped {}:\n{}", skipped.len(), skipped.join("\n"));
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// `tree` (the geometry: nodes, cluster jewel subgraphs, connectors,
/// classes) gives the oracle's for every corpus build, and for an
/// empty build on each tree version
fn geometry_matches(d: &mut Dispatcher) {
    let mut builds: Vec<(String, String)> = corpus()
        .into_iter()
        .map(|(id, path)| (id, std::fs::read_to_string(&path).unwrap()))
        .collect();
    let src = gamedata::Source::load(&src()).unwrap_or_else(|e| panic!("{e}"));
    if std::env::var("SESSION_FILTER").is_err() {
        for v in src.tree_versions().unwrap_or_else(|e| panic!("{e}")) {
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<PathOfBuilding>
	<Build level="1" targetVersion="3_0" className="Scion" ascendClassName="None" mainSocketGroup="1" viewMode="TREE" characterLevelAutoMode="false" bandit="None" pantheonMajorGod="None" pantheonMinorGod="None"/>
	<Tree activeSpec="1">
		<Spec treeVersion="{v}" classId="0" ascendClassId="0" nodes=""/>
	</Tree>
	<Skills activeSkillSet="1"><SkillSet id="1"/></Skills>
	<Items activeItemSet="1"><ItemSet id="1"/></Items>
	<Config/>
</PathOfBuilding>"#
            );
            builds.push((format!("empty {v}"), xml));
        }
    }
    let builds = mine(builds);
    let (mut failures, mut compared, mut skipped) = (Vec::new(), 0, Vec::new());
    let mut times = [Duration::ZERO; 2];
    for (id, xml) in builds {
        at_build(d, &id);
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            skipped.push(format!("{id}: {:?}", d.typed_error));
            continue;
        }
        let t = Instant::now();
        let typed = answer(d.request(r#"{"cmd":"tree"}"#), "typed tree");
        times[0] += t.elapsed();
        assert!(d.typed_active(), "{id}: {:?}", d.typed_error);
        let t = Instant::now();
        let tr = answer(d.reference_request(r#"{"cmd":"tree"}"#), "oracle tree");
        times[1] += t.elapsed();
        assert!(tr.get("ok").is_some(), "{id}: {tr}");
        let mut out = Vec::new();
        diff(&typed, &tr, "tree", &mut out);
        if !out.is_empty() {
            let n = out.len();
            out.truncate(8);
            for l in &mut out {
                if let Some((at, _)) = l.char_indices().nth(400) {
                    l.truncate(at);
                }
            }
            failures.push(format!("{id} ({n}):\n  {}", out.join("\n  ")));
        }
        compared += 1;
    }
    eprintln!(
        "{compared} trees: typed {:.1?}, oracle {:.1?} (with its loads)\nskipped:\n{}",
        times[0],
        times[1],
        skipped.join("\n")
    );
    assert!(
        skipped.is_empty() && failures.is_empty(),
        "{} skipped, {} differ:\n{}",
        skipped.len(),
        failures.len(),
        failures.join("\n")
    );
}

/// `<Import exportParty="true"/>`: the build exports its buffs
fn with_export(xml: &str) -> String {
    match xml.find("exportParty=\"false\"") {
        Some(at) => format!(
            "{}exportParty=\"true\"{}",
            &xml[..at],
            &xml[at + "exportParty=\"false\"".len()..]
        ),
        None if xml.contains("<Import/>") => {
            xml.replace("<Import/>", "<Import exportParty=\"true\"/>")
        }
        None if xml.contains("<Import ") => {
            xml.replacen("<Import ", "<Import exportParty=\"true\" ", 1)
        }
        None => xml.replace(
            "</PathOfBuilding>",
            "<Import exportParty=\"true\"/>\n</PathOfBuilding>",
        ),
    }
}

/// The build with these socket groups added after its others, each gem
/// of a group at its natural maximum level and 20% quality
fn with_groups(data: &TypedData, xml: &str, groups: &[&[&str]]) -> Option<String> {
    let mut add = String::new();
    for names in groups {
        add.push_str("<Skill enabled=\"true\" label=\"Party\" includeInFullDPS=\"false\">\n");
        for name in *names {
            let gem = data
                .game
                .skills
                .gems()
                .iter()
                .find(|g| g.name == *name)
                .unwrap_or_else(|| panic!("no gem {name}"));
            add.push_str(&format!(
                "<Gem count=\"1\" enableGlobal1=\"true\" enableGlobal2=\"true\" enabled=\"true\" gemId=\"{}\" level=\"{}\" nameSpec=\"{}\" quality=\"20\" skillId=\"{}\" variantId=\"{}\"/>\n",
                gem.game_id, gem.natural_max_level, gem.name, gem.id, gem.variant_id
            ));
        }
        add.push_str("</Skill>\n");
    }
    let at = xml.find("</SkillSet>")?;
    Some(format!("{}{add}{}", &xml[..at], &xml[at..]))
}

/// XML text content
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The `ExportedBuffs` of a saved build, by name
fn exported(xml: &str) -> Vec<(String, String)> {
    let root = engine::xml::parse(xml).unwrap();
    let party = root.child("PathOfBuilding").and_then(|p| p.child("Party"));
    party
        .iter()
        .flat_map(|p| p.elements())
        .filter(|e| e.elem == "ExportedBuffs")
        .filter_map(|e| {
            let text = e.children.iter().find_map(|c| match c {
                engine::xml::Node::Text(t) => Some(t.clone()),
                _ => None,
            })?;
            Some((e.attr("name")?.to_string(), text))
        })
        .collect()
}

/// The build with these party buffs imported (its Party tab replaced)
fn with_party(xml: &str, buffs: &[(String, String)]) -> String {
    let mut party =
        String::from("<Party ShowAdvanceTools=\"false\" append=\"false\" destination=\"All\">\n");
    for (name, text) in buffs {
        party.push_str(&format!(
            "<ImportedBuffs name=\"{name}\">{}</ImportedBuffs>\n",
            escape(text)
        ));
    }
    party.push_str("</Party>");
    let start = xml.find("<Party ");
    let end = start.and_then(|s| {
        let rest = &xml[s..];
        let close = rest.find('>')?;
        if rest[..close].ends_with('/') {
            Some(s + close + 1)
        } else {
            rest.find("</Party>").map(|e| s + e + "</Party>".len())
        }
    });
    match (start, end) {
        (Some(s), Some(e)) => format!("{}{party}{}", &xml[..s], &xml[e..]),
        _ => xml.replace("</PathOfBuilding>", &format!("{party}\n</PathOfBuilding>")),
    }
}

/// Compares saved files line by line. Upstream's `modLib.mergeKeystones`
/// gives a keystone's shared mods the source of whatever else grants it,
/// also the copies the tree added (see `align_keystone_sources`): an
/// exported mod line that differs only by the typed source being the
/// tree's is aligned. The number of lines so aligned.
fn compare_party_saves(typed: &str, tr: &str, out: &mut Vec<String>) -> usize {
    let (mut typed, mut tr) = (J::String(typed.into()), J::String(tr.into()));
    unordered(&mut typed);
    unordered(&mut tr);
    let (typed, tr) = (typed.as_str().unwrap(), tr.as_str().unwrap());
    let mut aligned = 0;
    if typed.lines().count() != tr.lines().count() {
        out.push("saveXml differs in its number of lines".into());
        return 0;
    }
    for (a, b) in typed.lines().zip(tr.lines()) {
        if a == b {
            continue;
        }
        let (x, y): (Vec<&str>, Vec<&str>) = (a.split('|').collect(), b.split('|').collect());
        let keystone = x.len() == y.len()
            && x.len() > 2
            && x[1].starts_with("Tree:")
            && x.iter()
                .zip(&y)
                .enumerate()
                .all(|(i, (u, v))| i == 1 || u == v);
        if keystone {
            aligned += 1;
        } else {
            out.push(format!("saveXml differs:\n  typed {a:?}\n  oracle {b:?}"));
            return aligned;
        }
    }
    aligned
}

/// Party members' stats as a support build exports them, with every flag
/// the calculations read of party members
const PARTY_STATS: &str = "EnemyFireResistEqualToYours
FireResist=40
EnemyChaosResistEqualToYours
ChaosResist=-30
PartyMemberMaximumEnduranceChargesEqualToYours
EnduranceChargesMax=6
PartyMemberFortifyEqualToYours
FortificationStacks=20
MovementSpeedMod|percent|max=150
Life=5000
BlockChanceMax=80
BlockChance=55
MaxLifeLeechRatePercent=25
EnergyShieldRecoveryCap=3000
MainHand.CritChance=12.5";

/// Every link skill's mods as a support build exports them
const PARTY_LINKS: &str = "Destructive Link
130
1|Skill:DestructiveLink|MainHandCritIsEqualToParent|FLAG|-|-|type=GlobalEffect/effectType=Link
---
Protective Link
100
1|Skill:ProtectiveLink|MaximumBlockAttackChanceIsEqualToParent|FLAG|-|-|type=GlobalEffect/effectType=Link
1|Skill:ProtectiveLink|BlockAttackChanceIsEqualToParent|FLAG|-|-|type=GlobalEffect/effectType=Link
---
Soul Link
110
30|Skill:SoulLink|TakenFromParentESBeforeYou|BASE|-|-|type=GlobalEffect/effectType=Link
---
Vampiric Link
100
1|Skill:VampiricLink|MaximumLifeLeechIsEqualToParent|FLAG|-|-|type=GlobalEffect/effectType=Link
---
Flame Link
100
20|Skill:FlameLink|PhysicalDamageGainAsFire|BASE|-|-|type=GlobalEffect/effectType=Link,type=PerStat/actor=parent/div=100/stat=Life
---";

/// Socket groups that give a supporting build buffs to export: a link,
/// an aura, a curse or mark, a warcry, by build
const PARTY_GROUPS: [&[&[&str]]; 8] = [
    &[&["Destructive Link"], &["Determination"], &["Despair"]],
    &[&["Flame Link"], &["Pride"], &["Rallying Cry"]],
    &[&["Protective Link"], &["Vaal Grace"], &["Assassin's Mark"]],
    &[&["Intuitive Link"], &["Wrath"], &["Intimidating Cry"]],
    &[&["Vampiric Link"], &["Malevolence"], &["Punishment"]],
    &[&["Soul Link"], &["Purity of Elements"], &["Ancestral Cry"]],
    &[&["Vaal Haste"], &["Haste"], &["Enfeeble"]],
    &[],
];

/// The Party tab: corpus builds that export their buffs, some with
/// socket groups added that give them buffs to export, and each corpus
/// build with another's exported buffs imported as party members' give
/// the oracle's sidebar, outputs, Calcs tab and file.
/// `PARTY_STEP=<n>` takes every nth build (default 2, see [`every`])
fn party_match(data: &'static TypedData, d: &mut Dispatcher) {
    let step: usize = std::env::var("PARTY_STEP")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(every(2));
    let builds: Vec<(String, String)> = mine(corpus())
        .into_iter()
        .step_by(step)
        .map(|(id, path)| (id, std::fs::read_to_string(&path).unwrap()))
        .collect();
    let (mut failures, mut compared, mut skipped) = (Vec::new(), 0, Vec::new());
    let mut aligned = 0;
    let mut check = |d: &mut Dispatcher, id: &str, xml: &str, failures: &mut Vec<String>| {
        at_build(d, id);
        // `PARTY_DUMP=<dir>` writes the builds there
        if let Ok(dir) = std::env::var("PARTY_DUMP") {
            std::fs::write(Path::new(&dir).join(format!("{id}.xml")), xml).unwrap();
        }
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            let e = d.typed_error.clone().unwrap_or_default();
            // Where the typed engine fails, upstream does
            let tr = answer(d.reference_request(r#"{"cmd":"outputs"}"#), "oracle");
            if !e.starts_with("not ported") && tr.get("error").is_none() {
                failures.push(format!("{id}: typed fails ({e}), the oracle does not"));
            }
            if tr.get("error").is_some() {
                // A build neither loads is not a fallback
                d.fallbacks.clear();
            }
            skipped.push(format!("{id}: {e}"));
            return None;
        }
        if party_curses_ambiguous(d) {
            skipped.push(format!(
                "{id}: more party curses than the limit, which upstream picks in `pairs` order"
            ));
            return None;
        }
        let mut out = Vec::new();
        let typed: Vec<J> = ["state", "outputs"]
            .iter()
            .map(|c| answer(d.request(&json!({"cmd": c}).to_string()), c))
            .collect();
        answer(d.reference_request(r#"{"cmd":"state"}"#), "oracle load");
        for (c, t) in ["state", "outputs"].iter().zip(&typed) {
            let tr = answer(d.reference_request(&json!({"cmd": c}).to_string()), c);
            diff(t, &tr, c, &mut out);
        }
        if out.is_empty() {
            let (_, o, _) = compare_calcs(data, d, id, &mut [Duration::ZERO; 2]);
            out.extend(o);
        }
        // The tab's view, twice: its first layout wraps the notes label
        for k in 0..2 {
            let t = answer(d.request(r#"{"cmd":"party"}"#), "party");
            let tr = answer(d.reference_request(r#"{"cmd":"party"}"#), "party");
            diff(&t, &tr, &format!("party view {k}"), &mut out);
        }
        let typed_save = answer(d.request(r#"{"cmd":"saveXml"}"#), "typed save");
        let tr = answer(d.reference_request(r#"{"cmd":"saveXml"}"#), "oracle save");
        if out.is_empty() {
            let a = typed_save["ok"]["xml"].as_str().unwrap_or("");
            let b = tr["ok"]["xml"].as_str().unwrap_or("");
            aligned += compare_party_saves(a, b, &mut out);
        }
        compared += 1;
        if !out.is_empty() {
            let n = out.len();
            out.truncate(8);
            failures.push(format!("{id} ({n}):\n  {}", out.join("\n  ")));
        }
        tr["ok"]["xml"].as_str().map(String::from)
    };
    let mut exports: Vec<Vec<(String, String)>> = Vec::new();
    let mut codes: Vec<String> = Vec::new();
    for (k, (id, xml)) in builds.iter().enumerate() {
        let groups = PARTY_GROUPS[k % PARTY_GROUPS.len()];
        let xml = with_groups(data, &with_export(xml), groups).unwrap_or_else(|| with_export(xml));
        let saved = check(d, &format!("{id}-export"), &xml, &mut failures);
        if let Some(x) = &saved {
            let z = miniz_oxide::deflate::compress_to_vec_zlib(x.as_bytes(), 9);
            codes.push(base64(&z).replace('+', "-").replace('/', "_"));
        }
        exports.push(saved.map(|x| exported(&x)).unwrap_or_default());
    }
    let n = builds.len();
    for (k, (id, xml)) in builds.iter().enumerate() {
        let from = (k + 1) % n;
        let buffs = &exports[from];
        if buffs.is_empty() {
            continue;
        }
        let xml = with_party(xml, buffs);
        check(
            d,
            &format!("{id}-party-{}", builds[from].0),
            &xml,
            &mut failures,
        );
    }
    // Party members' stats and every link's mods, written by hand
    for (k, (id, xml)) in builds.iter().enumerate().step_by(every(4)) {
        let mut buffs = exports[(k + 2) % n].clone();
        buffs.retain(|(name, _)| name != "PartyMemberStats" && name != "Link Skills");
        buffs.push(("PartyMemberStats".into(), PARTY_STATS.into()));
        buffs.push(("Link Skills".into(), PARTY_LINKS.into()));
        // With the advanced info shown: the texts in their edit boxes
        let xml = with_party(xml, &buffs).replacen(
            "ShowAdvanceTools=\"false\"",
            "ShowAdvanceTools=\"true\"",
            1,
        );
        check(d, &format!("{id}-party-stats"), &xml, &mut failures);
    }
    party_controls_match(d, &builds, &exports, &codes, &mut failures, &mut skipped);
    eprintln!(
        "{compared} party builds compared, {aligned} keystone sources aligned; skipped {}:\n{}",
        skipped.len(),
        skipped.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The Party tab's views after a change
const PARTY_VIEWS: [&str; 3] = ["party", "state", "outputs"];

/// Whether the party's curses are more than its curse limit. Upstream
/// slots them in `pairs` order over a table keyed by curse name, all of
/// priority 0, so which ones take the slots follows LuaJIT's string hash,
/// which it seeds per process: upstream itself differs from run to run.
/// The oracle (and the typed engine) take them in import order.
fn party_curses_ambiguous(d: &mut Dispatcher) -> bool {
    let save = answer(d.request(r#"{"cmd":"saveXml"}"#), "typed save");
    let xml = save["ok"]["xml"].as_str().unwrap_or("");
    let Some(start) = xml.find("<ImportedBuffs name=\"Curse\">") else {
        return false;
    };
    let body = &xml[start..];
    let body = &body
        [body.find('>').map_or(0, |i| i + 1)..body.find("</ImportedBuffs>").unwrap_or(body.len())];
    let lines: Vec<&str> = body.lines().collect();
    let limit = lines
        .iter()
        .position(|l| l.trim() == "--- Curse Limit ---")
        .and_then(|i| lines.get(i + 1))
        .and_then(|l| l.trim().parse::<usize>().ok())
        .unwrap_or(1);
    // A curse is its name line after a "---" separator (or the limit)
    let curses = lines.iter().filter(|l| l.trim() == "---").count();
    // The party's curses take the slots the build's own leave free, so
    // with one of those, too, fewer of them may fit (marks and curses
    // also share the one mark slot)
    let own = engine::pat::gmatch(xml, "<Gem [^>]-enabled=\"true\"[^>]-skillId=\"([^\"]+)\"")
        .iter()
        .any(|c| {
            ALTERNATES
                .get()
                .is_some_and(|a| a.curse_skills.contains(&c[0]))
        });
    curses > limit || (curses > 1 && own)
}

/// The Party tab's controls (`party.*`) changed at random on corpus builds
/// with a party: import codes (other builds' exports, invalid text, a
/// link) to each destination, appended or replacing, Clear, Disable Party
/// Effects, Rebuild All, Show Advanced Info and the edit boxes' texts.
/// After each change the tab, the sidebar and the outputs, and at the end
/// the saved file, are the oracle's.
fn party_controls_match(
    d: &mut Dispatcher,
    builds: &[(String, String)],
    exports: &[Vec<(String, String)>],
    codes: &[String],
    failures: &mut Vec<String>,
    skipped: &mut Vec<String>,
) {
    if codes.is_empty() {
        return;
    }
    let steps_per_build: usize = std::env::var("SESSION_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let n = builds.len();
    let mut steps = 0;
    for (k, (id, xml)) in builds.iter().enumerate() {
        let buffs = &exports[(k + 1) % n];
        let xml = if buffs.is_empty() {
            xml.clone()
        } else {
            with_party(xml, buffs)
        };
        let id = format!("{id}-party-controls");
        at_build(d, &id);
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let mut rng = Lcg(seed(&id));
        let mut out = Vec::new();
        let mut ambiguous = false;
        let edits = [
            ("editPartyMemberStats", "PartyMemberStats"),
            ("editAuras", "Aura"),
            ("editCurses", "Curse"),
            ("editWarcries", "Warcry Skills"),
            ("editLinks", "Link Skills"),
            ("enemyCond", "EnemyConditions"),
            ("enemyMods", "EnemyMods"),
        ];
        for step in 0..steps_per_build {
            if !out.is_empty() {
                break;
            }
            let path = |name: &str| format!("party.{name}");
            let req = match rng.below(12) {
                0..=2 => {
                    let code = match rng.below(6) {
                        0 => "not a code".to_string(),
                        1 => String::new(),
                        2 => format!(" {}? ", codes[rng.below(codes.len())]),
                        _ => codes[rng.below(codes.len())].clone(),
                    };
                    json!({"cmd": "control", "path": path("importCodeIn"), "text": code})
                }
                3 => {
                    json!({"cmd": "control", "path": path("importCodeDestination"), "sel": rng.below(9) + 1})
                }
                4 => {
                    json!({"cmd": "control", "path": path("appendNotReplace"), "state": rng.below(2) == 0})
                }
                5 => {
                    json!({"cmd": "control", "path": path("ShowAdvanceTools"), "state": rng.below(2) == 0})
                }
                6 | 7 => json!({"cmd": "control", "path": path("importCodeGo"), "click": true}),
                8 => json!({"cmd": "control", "path": path("clear"), "click": true}),
                9 => json!({"cmd": "control", "path": path("removeEffects"), "click": true}),
                10 => json!({"cmd": "control", "path": path("rebuild"), "click": true}),
                _ => {
                    let (name, buf) = edits[rng.below(edits.len())];
                    let from = &exports[rng.below(n)];
                    let text = from
                        .iter()
                        .find(|(b, _)| b == buf)
                        .map(|(_, t)| t.clone())
                        .unwrap_or_default();
                    json!({"cmd": "control", "path": path(name), "text": text})
                }
            };
            let label = format!("step {step} {}", truncate(&req.to_string()));
            let r = req.to_string();
            let typed = answer(d.request(&r), "typed party edit");
            if !d.typed_active() {
                let e = d.typed_error.clone().unwrap_or_default();
                assert!(
                    e.starts_with("not ported") || e.contains("upstream fails"),
                    "{id}: {label}: {e}"
                );
                skipped.push(format!("{id}: {e}"));
                if e.contains("upstream fails") {
                    // Upstream's failure leaves its session broken: a
                    // fresh one for the builds after
                    at_build(d, &id);
                    *d = Dispatcher::new(session(), data());
                }
                break;
            }
            if typed.get("error").is_some() {
                let tr = answer(d.reference_request(&r), "oracle party edit");
                diff(&typed, &tr, &label, &mut out);
            }
            answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
            if party_curses_ambiguous(d) {
                skipped.push(format!(
                    "{id}: {label}: more party curses than the limit, which upstream picks in `pairs` order"
                ));
                ambiguous = true;
                break;
            }
            compare_views(d, &PARTY_VIEWS, &label, &mut out);
            // A control's hover tooltip
            let names = [
                "importCodeDestination",
                "importCodeGo",
                "rebuild",
                "editAuras",
                "simpleCurses",
            ];
            let q = json!({"cmd": "controlTooltip", "path": format!("party.{}", names[rng.below(names.len())])});
            let q = q.to_string();
            let t = answer(d.request(&q), "typed tooltip");
            let tr = answer(d.reference_request(&q), "oracle tooltip");
            diff(&t, &tr, &format!("{label} {q}"), &mut out);
            steps += 1;
        }
        if out.is_empty() && !ambiguous {
            compare_saves(d, &format!("{id} after the party edits"), &mut out);
        }
        if !out.is_empty() {
            let m = out.len();
            out.truncate(8);
            failures.push(format!("{id} ({m}):\n  {}", out.join("\n  ")));
        }
    }
    eprintln!("{steps} party control edits compared");
}

/// The Tree tab's controls that open no popup (`tree.*`): the search,
/// the heat map, its node power depth and the power report's toggle, the
/// drop-downs the tab fills when it draws, and the compare checkbox, at
/// random on every fourth corpus build. After each the sidebar (whose
/// unsaved flag counts the search), the outputs and a control's tooltip,
/// then node power within the depth chosen and the saved file, are the
/// oracle's.
fn tree_controls_match(d: &mut Dispatcher) {
    let (mut failures, mut steps, mut skipped) = (Vec::new(), 0, Vec::new());
    let names = [
        "specSelect",
        "compareCheck",
        "compareSelect",
        "versionText",
        "treeSearch",
        "treeHeatMap",
        "nodePowerMaxDepthSelect",
        "nodePowerMaxDepthCustom",
        "treeHeatMapStatSelect",
        "powerReport",
    ];
    for (id, path) in mine(corpus()).into_iter().step_by(every(4)) {
        let id = format!("{id}-tree-controls");
        at_build(d, &id);
        let xml = std::fs::read_to_string(&path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let mut rng = Lcg(seed(&id));
        let mut out = Vec::new();
        for step in 0..12 {
            if !out.is_empty() {
                break;
            }
            let path = |name: &str| format!("tree.{name}");
            let state = answer(d.request(r#"{"cmd":"state"}"#), "state");
            let popup = state["ok"]["popups"]
                .as_array()
                .and_then(|p| p.first())
                .cloned();
            let req = if let Some(p) = popup {
                // A button of the popup in front
                let names: Vec<&str> = p["buttons"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|b| b["name"].as_str())
                    .collect();
                json!({"cmd": "popupButton", "name": names[rng.below(names.len())]})
            } else if rng.below(3) == 0 {
                // Reset, the version drop-down and the conversions
                match rng.below(4) {
                    0 => json!({"cmd": "control", "path": path("reset"), "click": true}),
                    1 => {
                        json!({"cmd": "control", "path": path("versionSelect"), "sel": rng.below(41) + 1})
                    }
                    2 => json!({"cmd": "control", "path": path("specConvert"), "click": true}),
                    _ => json!({"cmd": "control", "path": path("specConvertAll"), "click": true}),
                }
            } else {
                match rng.below(9) {
                    0 | 1 => {
                        let s = ["", "fire", "Life", "(increased.fire.damage|area)", "%d+"]
                            [rng.below(5)];
                        json!({"cmd": "control", "path": path("treeSearch"), "text": s})
                    }
                    2 => {
                        json!({"cmd": "control", "path": path("treeHeatMap"), "state": rng.below(3) != 0})
                    }
                    3 | 4 => {
                        json!({"cmd": "control", "path": path("nodePowerMaxDepthSelect"), "sel": rng.below(6) + 1})
                    }
                    5 => {
                        let s = ["3", "", "12", "x"][rng.below(4)];
                        json!({"cmd": "control", "path": path("nodePowerMaxDepthCustom"), "text": s})
                    }
                    6 => json!({"cmd": "control", "path": path("powerReport"), "click": true}),
                    7 => {
                        let n =
                            ["specSelect", "compareSelect", "treeHeatMapStatSelect"][rng.below(3)];
                        json!({"cmd": "control", "path": path(n), "sel": rng.below(4) + 1})
                    }
                    _ => json!({"cmd": "control", "path": path("compareCheck"), "state": true}),
                }
            };
            let label = format!("step {step} {req}");
            if std::env::var("SESSION_DUMP").is_ok() {
                eprintln!("{id} {label}");
            }
            let r = req.to_string();
            let typed = answer(d.request(&r), "typed tree control");
            if !d.typed_active() {
                let e = d.typed_error.clone().unwrap_or_default();
                assert!(e.starts_with("not ported"), "{id}: {label}: {e}");
                skipped.push(format!("{id}: {e}"));
                break;
            }
            if typed.get("error").is_some() {
                let tr = answer(d.reference_request(&r), "oracle tree control");
                diff(&typed, &tr, &label, &mut out);
            }
            answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
            compare_views(
                d,
                &["state", "outputs", "treeSpecs", "treeState"],
                &label,
                &mut out,
            );
            let q = json!({"cmd": "controlTooltip", "path": path(names[rng.below(names.len())])})
                .to_string();
            let t = answer(d.request(&q), "typed tooltip");
            let tr = answer(d.reference_request(&q), "oracle tooltip");
            diff(&t, &tr, &format!("{label} {q}"), &mut out);
            steps += 1;
        }
        // Popups stay open over the next build's load in upstream: closed
        for _ in 0..4 {
            let state = answer(d.request(r#"{"cmd":"state"}"#), "state");
            if state["ok"]["popups"]
                .as_array()
                .is_none_or(|p| p.is_empty())
            {
                break;
            }
            answer(d.request(r#"{"cmd":"closePopup"}"#), "close");
        }
        if out.is_empty() {
            // Node power within the depth chosen
            compare_node_power(d, &mut out);
            compare_saves(d, &format!("{id} after the tree controls"), &mut out);
        }
        if !out.is_empty() {
            let m = out.len();
            out.truncate(8);
            failures.push(format!("{id} ({m}):\n  {}", out.join("\n  ")));
        }
    }
    eprintln!(
        "{steps} tree control edits compared; skipped {}:\n{}",
        skipped.len(),
        skipped.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// `nodePower` of the first power stat, typed against the oracle
fn compare_node_power(d: &mut Dispatcher, out: &mut Vec<String>) {
    let q = r#"{"cmd":"nodePower","index":1}"#;
    let t = answer(d.request(q), "typed nodePower");
    let tr = answer(d.reference_request(q), "oracle nodePower");
    diff(&t, &tr, "nodePower", out);
}

/// The first characters of a request, for a failure's label
fn truncate(s: &str) -> String {
    s.chars().take(160).collect()
}

/// The colour codes the sidebar uses are upstream's
#[test]
fn color_codes_match_upstream() {
    let src = gamedata::Source::load(Path::new(&src())).unwrap();
    let codes = src.global("colorCodes");
    let all = session::typed::display_stats::COLOR_CODES.iter();
    for (name, code) in all.chain(session::typed::tooltip::COLORS) {
        let v = codes.as_table().unwrap().get_str(name);
        assert_eq!(
            v.as_str().map(|s| s.to_str_lossy().into_owned()).as_deref(),
            Some(*code),
            "{name}"
        );
    }
}

/// Build codes decode as the import tab decodes them
#[test]
fn build_codes_decode() {
    let xml = "<PathOfBuilding><Build/></PathOfBuilding>";
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(xml.as_bytes(), 9);
    let b64: String = {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut s = String::new();
        for c in packed.chunks(3) {
            let n = c.iter().fold(0u32, |n, &b| n << 8 | b as u32) << (8 * (3 - c.len()));
            for i in 0..=c.len() {
                s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
        }
        s
    };
    assert_eq!(
        session::dispatch::decode_build_code(&b64).as_deref(),
        Some(xml)
    );
}

/// Node power, the heat map's command (`CalcsTab:PowerBuilder()`): the
/// powers of the spec's nodes, `powerMax` and the first three cluster
/// notables' powers, on every tenth corpus build with one of four power
/// stats in turn, nodes up to a depth of one point; with `POWER_FULL`
/// every cluster notable at the full depth
fn node_power_match(data: &TypedData, d: &mut Dispatcher) {
    use engine::power::{cluster_nodes, power_stats};
    let full = std::env::var_os("POWER_FULL").is_some();
    let stats: Vec<String> = power_stats()
        .into_iter()
        .filter(|s| !s.ignore_for_nodes)
        .map(|s| s.label.to_string())
        .collect();
    let labels = ["Offence/Defence", "Full DPS", "Life", "Taken Fire dmg"];
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 10 == 3)
        .map(|(_, b)| b)
        .collect();
    let (mut failures, mut compared, mut clusters) = (Vec::new(), 0, 0);
    for (n, (id, path)) in mine(builds).into_iter().enumerate() {
        at_build(d, &id);
        let xml = std::fs::read_to_string(&path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        if !full {
            for r in [
                json!({"cmd": "control", "path": "tree.nodePowerMaxDepthSelect", "sel": 5}),
                json!({"cmd": "control", "path": "tree.nodePowerMaxDepthCustom", "text": "1"}),
            ] {
                answer(d.request(&r.to_string()), "depth");
            }
        }
        let label = labels[n % labels.len()];
        let index = stats.iter().position(|s| s == label).map_or(1, |i| i + 1);
        let version = engine::pat::gmatch(&xml, "<Spec [^>]-treeVersion=\"([^\"]+)\"")
            .into_iter()
            .next()
            .and_then(|c| c.into_iter().next())
            .unwrap_or_else(|| data.game.latest_tree_version().to_string());
        let cluster: Vec<u32> = data
            .tree(&version)
            .map(cluster_nodes)
            .unwrap_or_default()
            .into_iter()
            .take(if full { usize::MAX } else { 3 })
            .collect();
        let req = json!({"cmd": "nodePower", "index": index, "cluster": cluster}).to_string();
        let typed = answer(d.request(&req), "typed nodePower");
        let tr = answer(d.reference_request(&req), "reference nodePower");
        clusters += typed["ok"]["cluster"].as_object().map_or(0, |c| c.len());
        let mut out = Vec::new();
        diff(&typed, &tr, &format!("nodePower {label}"), &mut out);
        if !out.is_empty() {
            out.truncate(8);
            failures.push(format!("{id}:\n  {}", out.join("\n  ")));
        }
        compared += 1;
    }
    eprintln!("{compared} builds' node powers compared, {clusters} cluster notables'");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The Calcs tab's cells, its controls and every cell's breakdown on the
/// dispatcher's build: where they differ, as paths
fn compare_calcs(
    data: &TypedData,
    d: &mut Dispatcher,
    id: &str,
    times: &mut [Duration; 2],
) -> (usize, Vec<String>, usize) {
    let latest = data.tree(data.game.latest_tree_version()).unwrap();
    let mut aligned = 0;
    let mut reqs = vec![json!({"cmd": "calcs"})];
    let mut paths = vec![json!("build.mainSkill"), json!("build.mainSocketGroup")];
    let typed = answer(d.request(r#"{"cmd":"calcs"}"#), "typed calcs");
    if let Some(e) = d.typed_error.take() {
        return (0, vec![format!("calcs fell back: {e}")], 0);
    }
    for s in typed["ok"]["sections"].as_array().into_iter().flatten() {
        for u in s["subs"].as_array().into_iter().flatten() {
            for r in u["rows"].as_array().into_iter().flatten() {
                for c in r["cells"].as_array().into_iter().flatten() {
                    if let Some(b) = c.get("breakdown") {
                        reqs.push(json!({"cmd": "breakdown", "cell": b}));
                    }
                    if let Some(p) = c.get("control") {
                        paths.push(p.clone());
                    }
                }
            }
        }
    }
    reqs.insert(1, json!({"cmd": "controls", "paths": paths}));
    let mut out = Vec::new();
    for req in &reqs {
        let req = req.to_string();
        let t = Instant::now();
        let typed = answer(d.request(&req), "typed");
        times[0] += t.elapsed();
        let t = Instant::now();
        let mut tr = answer(d.reference_request(&req), "oracle");
        times[1] += t.elapsed();
        aligned += align_keystone_sources(&typed, &mut tr, latest);
        let n = out.len();
        diff(&typed, &tr, &req, &mut out);
        if n == 0 && !out.is_empty() && std::env::var("SESSION_DUMP").is_ok() {
            eprintln!("{id} {req}:\ntyped {typed}\noracle {tr}");
        }
    }
    (reqs.len() - 2, out, aligned)
}

/// Upstream's tree keeps the source `modLib.mergeKeystones` last gave a
/// keystone's own mods, also from builds loaded before in the session: a
/// tree keystone's mod row that the oracle shows as another source's
/// (an item or a configuration of an earlier build that granted the
/// keystone) takes the typed source. The number of rows so aligned.
fn align_keystone_sources(typed: &J, tr: &mut J, tree: &engine::tree::PassiveTree) -> usize {
    let mut n = 0;
    let (Some(ts), Some(rs)) = (
        typed["ok"]["sections"].as_array(),
        tr["ok"]["sections"].as_array_mut(),
    ) else {
        return 0;
    };
    for (t, r) in ts.iter().zip(rs) {
        let (Some(trows), Some(rrows)) = (t["rows"].as_array(), r["rows"].as_array_mut()) else {
            continue;
        };
        for (a, b) in trows.iter().zip(rrows) {
            let keystone = a["sourceName"]
                .as_str()
                .is_some_and(|k| tree.keystone_map.contains_key(k));
            if a["source"] == "Tree" && b["source"] != "Tree" && keystone {
                b["source"] = a["source"].clone();
                b["sourceName"] = a["sourceName"].clone();
                n += 1;
            }
        }
    }
    n
}

/// The Calcs tab gives the oracle's JSON, for every corpus build
/// The corpus builds' text
fn corpus_xml() -> Vec<(String, String)> {
    corpus()
        .into_iter()
        .map(|(id, path)| (id, std::fs::read_to_string(&path).unwrap()))
        .collect()
}

/// The variant builds about breakdowns (`equivalence::variants`): the
/// skills whose functions write breakdowns in each of their parts, mirages
/// of minion skills, and the Calcs tab's inputs the corpus leaves at their
/// defaults
fn breakdown_variants() -> Vec<(String, String)> {
    use equivalence::variants;
    let mut data = equivalence::typed_build::TypedData::load();
    let filter = std::env::var("SESSION_FILTER").unwrap_or_default();
    let mut out = variants::breakdown_skill_variants(&mut data);
    out.extend(variants::mirage_variants(&mut data));
    out.extend(variants::calcs_input_variants(&mut data));
    out.retain(|(id, _)| id.contains(&filter));
    out
}

/// The variant builds about specs (`equivalence::variants`): jewels that
/// allocate unconnected nodes, tattoos and timeless jewels
fn spec_variants() -> Vec<(String, String)> {
    use equivalence::variants;
    let mut data = equivalence::typed_build::TypedData::load();
    let filter = std::env::var("SESSION_FILTER").unwrap_or_default();
    let mut out = variants::jewel_variants(&mut data);
    out.extend(variants::tattoo_variants(&mut data));
    out.extend(variants::timeless_variants(&mut data));
    out.retain(|(id, _)| id.contains(&filter));
    out
}

/// The Calcs tab's breakdowns of `builds`
fn calcs_match(data: &'static TypedData, d: &mut Dispatcher, builds: Vec<(String, String)>) {
    let (mut failures, mut compared, mut cells, mut aligned) = (Vec::new(), 0, 0, 0);
    let mut times = [Duration::ZERO; 2];
    for (id, xml) in mine(builds) {
        at_build(d, &id);
        let load = json!({"cmd": "loadXml", "xml": xml}).to_string();
        answer(d.request(&load), "load");
        if !d.typed_active() {
            continue;
        }
        let (n, mut out, a) = compare_calcs(data, d, &id, &mut times);
        aligned += a;
        cells += n;
        compared += 1;
        if !out.is_empty() {
            let n = out.len();
            out.truncate(6);
            failures.push(format!("{id} ({n}):\n  {}", out.join("\n  ")));
        }
    }
    eprintln!(
        "{compared} builds, {cells} breakdowns: typed {:.1?}, oracle {:.1?} (with its load); {aligned} keystone sources aligned",
        times[0], times[1]
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A build's seed, so that a filtered run takes its steps
fn seed(id: &str) -> u64 {
    id.bytes()
        .fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(b as u64))
}

/// A small deterministic random number generator for edit sequences
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// Random sequences of tree edits (clicks on allocated and unallocated
/// nodes, ascendancies and masteries with an effect chosen, a reset) give
/// the oracle's sidebar, outputs and tree state after each step
fn tree_edits_match(d: &mut Dispatcher, builds: Vec<(String, String)>) {
    let (mut failures, mut steps, mut times) = (Vec::new(), 0, [Duration::ZERO; 2]);
    let mut skipped = Vec::new();
    let steps_per_build: usize = std::env::var("SESSION_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    for (id, xml) in mine(builds) {
        at_build(d, &id);
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let tree = answer(d.reference_request(r#"{"cmd":"tree"}"#), "tree");
        let ids: Vec<u64> = tree["ok"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|n| n["id"].as_u64())
            .collect();
        // Large cluster sockets, whose edits rebuild the subgraphs
        let sockets: Vec<u64> = tree["ok"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["kind"] == "ClusterSocket")
            .filter_map(|n| n["id"].as_u64())
            .filter(|&i| i < 0x10000)
            .collect();
        let mut rng = Lcg(seed(&id) + 1);
        let mut out = Vec::new();
        let compare = |d: &mut Dispatcher, reqs: &[J], step: &str, out: &mut Vec<String>| {
            for req in reqs {
                let edit = req["cmd"] == "selectMastery";
                let req = req.to_string();
                let typed = answer(d.request(&req), "typed");
                if edit {
                    // The oracle replays the typed edit
                    answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
                    assert!(d.typed_active(), "{step} {req}: {:?}", d.typed_error);
                    continue;
                }
                let tr = answer(d.reference_request(&req), "oracle");
                diff(&typed, &tr, &format!("{step} {req}"), out);
            }
        };
        let mut socket_clicks = Vec::new();
        {
            let state = answer(d.request(r#"{"cmd":"treeState"}"#), "treeState");
            let alloc = &state["ok"]["alloc"];
            for s in &sockets {
                if alloc
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|a| a.as_u64() == Some(*s))
                {
                    socket_clicks.push(*s);
                    socket_clicks.push(*s);
                    break;
                }
            }
        }
        let total = steps_per_build + socket_clicks.len();
        for step in 0..=total {
            let state = answer(d.request(r#"{"cmd":"treeState"}"#), "treeState");
            let alloc: Vec<u64> = state["ok"]["alloc"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(J::as_u64)
                .collect();
            if step >= socket_clicks.len() && step < total && rng.below(10) == 0 {
                // Manage Passive Trees: specs copied, added, renamed,
                // deleted and switched between the edits (and their undo)
                let r = json!({"cmd": "control", "path": "items.specButton", "click": true});
                answer(d.request(&r.to_string()), "manage");
                let label = format!("step {step} trees");
                let (mut log, mut counts) = (Vec::new(), Default::default());
                if !d.typed_active()
                    || drive_popups(d, &mut rng, &label, &mut log, &mut out, &mut counts)
                {
                    let e = d.typed_error.clone().unwrap_or_default();
                    skipped.push(format!("{id}: {e}"));
                    break;
                }
                let follow = [
                    json!({"cmd": "treeState"}),
                    json!({"cmd": "treeSpecs"}),
                    json!({"cmd": "state"}),
                    json!({"cmd": "outputs"}),
                ];
                compare(d, &follow, &label, &mut out);
                steps += 1;
                if !out.is_empty() {
                    break;
                }
                continue;
            }
            let req = if let Some(s) = (step < socket_clicks.len()).then(|| socket_clicks[step]) {
                json!({"cmd": "clickNode", "id": s})
            } else if step == total {
                json!({"cmd": "resetTree"})
            } else if rng.below(5) == 0 {
                json!({"cmd": "undo"})
            } else if rng.below(2) == 0 && alloc.len() > 2 {
                json!({"cmd": "clickNode", "id": alloc[rng.below(alloc.len())]})
            } else {
                // A node next to the allocation more often than not
                let mut pick = ids[rng.below(ids.len())];
                for _ in 0..40 {
                    let p = answer(
                        d.request(&json!({"cmd": "nodePath", "id": pick}).to_string()),
                        "nodePath",
                    );
                    let n = p["ok"]["path"].as_array().map_or(0, Vec::len);
                    if (1..=4).contains(&n) {
                        break;
                    }
                    pick = ids[rng.below(ids.len())];
                }
                json!({"cmd": "clickNode", "id": pick})
            };
            let label = format!("step {step} {req}");
            if std::env::var("SESSION_DUMP").is_ok() {
                eprintln!("{id} {label}");
            }
            let r = req.to_string();
            let t = Instant::now();
            let typed = answer(d.request(&r), "typed edit");
            times[0] += t.elapsed();
            if !d.typed_active() {
                let e = d.typed_error.clone().unwrap_or_default();
                assert!(e.starts_with("not ported"), "{id}: {label}: {e}");
                skipped.push(format!("{id}: {e}"));
                break;
            }
            let t = Instant::now();
            let tr = answer(d.reference_request(r#"{"cmd":"treeState"}"#), "oracle edit");
            times[1] += t.elapsed();
            let _ = tr;
            let mut follow = vec![
                json!({"cmd": "treeState"}),
                json!({"cmd": "state"}),
                json!({"cmd": "outputs"}),
            ];
            if let Some(i) = req.get("id") {
                follow.push(json!({"cmd": "nodePath", "id": i}));
            }
            if step < socket_clicks.len() || req["cmd"] == "undo" {
                // The subgraphs taken off and built again
                follow.push(json!({"cmd": "tree"}));
            }
            if let Some(opts) = typed["ok"]["mastery"].as_array() {
                follow.push(json!({"cmd": "masteryOptions", "id": req["id"]}));
                if !opts.is_empty() {
                    let e = &opts[rng.below(opts.len())]["id"];
                    follow.push(json!({"cmd": "selectMastery", "id": req["id"], "effect": e}));
                    follow.push(json!({"cmd": "treeState"}));
                    follow.push(json!({"cmd": "state"}));
                    follow.push(json!({"cmd": "outputs"}));
                }
            }
            compare(d, &follow, &label, &mut out);
            steps += 1;
            if !out.is_empty() {
                break;
            }
        }
        if out.is_empty() && d.typed_active() {
            compare_saves(d, "after the edits", &mut out);
        }
        if !out.is_empty() {
            let n = out.len();
            out.truncate(8);
            failures.push(format!("{id} ({n}):\n  {}", out.join("\n  ")));
        }
    }
    eprintln!(
        "{steps} edits: typed {:.1?}, oracle {:.1?} (with its replays)\nskipped:\n{}",
        times[0],
        times[1],
        skipped.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Random sequences of Skills tab edits and skill selections (main socket
/// group, groups enabled, in Full DPS, slots, gems added, renamed,
/// levelled and removed, groups added and removed, the sidebar's and the
/// Calcs tab's skill controls) give the oracle's skills, sidebar,
/// outputs, Calcs tab and controls after each step
fn skills_edits_match(d: &mut Dispatcher) {
    let (mut failures, mut steps, mut times) = (Vec::new(), 0, [Duration::ZERO; 2]);
    let mut skipped = Vec::new();
    // 15 steps, as the nightly run: about a minute more on each shard
    let steps_per_build: usize = std::env::var("SESSION_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(15);
    let gems = answer(d.reference_request(r#"{"cmd":"gemList"}"#), "gemList");
    let gem_names: Vec<String> = gems["ok"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|g| g["name"].as_str().map(String::from))
        .collect();
    for (id, path) in mine(corpus()) {
        at_build(d, &id);
        let xml = std::fs::read_to_string(&path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        if !d.typed_active() {
            continue;
        }
        let mut rng = Lcg(seed(&id) + 7);
        let mut out = Vec::new();
        let compare = |d: &mut Dispatcher, req: &J, label: &str, out: &mut Vec<String>| {
            let r = req.to_string();
            let typed = answer(d.request(&r), "typed");
            let tr = answer(d.reference_request(&r), "oracle");
            let n = out.len();
            diff(&typed, &tr, &format!("{label} {r}"), out);
            if n == 0 && !out.is_empty() && std::env::var("SESSION_DUMP").is_ok() {
                eprintln!("{label} {r}:\ntyped {typed}\noracle {tr}");
            }
            typed
        };
        compare(d, &json!({"cmd": "skills"}), "start", &mut out);
        compare(d, &json!({"cmd": "gemList"}), "start", &mut out);
        for step in 0..steps_per_build {
            let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
            let groups = skills["ok"]["groups"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let slots = skills["ok"]["slots"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let n = groups.len().max(1);
            let g = rng.below(n) + 1;
            let gem_count = groups
                .get(g - 1)
                .map_or(0, |x| x["gems"].as_array().map_or(0, Vec::len));
            let pick_gem = |rng: &mut Lcg| json!(gem_names[rng.below(gem_names.len())]);
            let req = match rng.below(12) {
                0 => json!({"cmd": "setMainSocketGroup", "index": g}),
                1 => json!({"cmd": "setSocketGroup", "index": g, "enabled": rng.below(2) == 0}),
                2 => {
                    json!({"cmd": "setSocketGroup", "index": g, "includeInFullDPS": rng.below(2) == 0})
                }
                3 => {
                    let slot = if slots.is_empty() || rng.below(3) == 0 {
                        json!("")
                    } else {
                        slots[rng.below(slots.len())].clone()
                    };
                    json!({"cmd": "setSocketGroup", "index": g, "slot": slot})
                }
                4 => json!({"cmd": "setGem", "group": g, "gem": rng.below(gem_count.max(1)) + 1,
                    "level": rng.below(21) + 1, "quality": rng.below(24)}),
                5 => {
                    json!({"cmd": "setGem", "group": g, "gem": gem_count + 1, "name": pick_gem(&mut rng)})
                }
                6 => {
                    json!({"cmd": "setGem", "group": g, "gem": rng.below(gem_count.max(1)) + 1, "name": pick_gem(&mut rng)})
                }
                7 if gem_count > 0 => {
                    json!({"cmd": "removeGem", "group": g, "gem": rng.below(gem_count) + 1})
                }
                8 => {
                    json!({"cmd": "addSocketGroup", "label": if rng.below(2) == 0 { "" } else { "New" }})
                }
                9 if groups.len() > 1 && rng.below(2) == 0 => {
                    // A group dragged within the skills tab's list
                    json!({"cmd": "control", "path": "skills.groupList", "sel": g, "moveTo": rng.below(n + 1) + 1})
                }
                9 if groups.len() > 1 => json!({"cmd": "removeSocketGroup", "index": g}),
                10 => json!({"cmd": "control", "path": "build.mainSkill", "sel": rng.below(3) + 1}),
                _ => {
                    compare(d, &json!({"cmd": "calcs"}), "before", &mut out);
                    match rng.below(4) {
                        0 => json!({"cmd": "control", "path": "calcs.mainSocketGroup", "sel": g}),
                        1 => {
                            json!({"cmd": "control", "path": "calcs.mode", "sel": rng.below(4) + 1})
                        }
                        2 => {
                            json!({"cmd": "control", "path": "calcs.mainSkill", "sel": rng.below(3) + 1})
                        }
                        _ => {
                            json!({"cmd": "control", "path": "build.mainSkillPart", "sel": rng.below(3) + 1})
                        }
                    }
                }
            };
            let label = format!("step {step}");
            let r = req.to_string();
            let t = Instant::now();
            let typed = answer(d.request(&r), "typed edit");
            times[0] += t.elapsed();
            if !d.typed_active() {
                let e = d.typed_error.clone().unwrap_or_default();
                assert!(e.starts_with("not ported"), "{id}: {label} {r}: {e}");
                skipped.push(format!("{id}: {r}: {e}"));
                break;
            }
            let t = Instant::now();
            let tr = answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
            times[1] += t.elapsed();
            let _ = tr;
            // An edit upstream refuses: the oracle answers the same,
            // without changing its build
            if typed.get("error").is_some() {
                let tr = answer(d.reference_request(&r), "oracle edit");
                diff(&typed, &tr, &format!("{label} {r}"), &mut out);
            }
            for f in ["skills", "state", "outputs", "calcs"] {
                compare(d, &json!({"cmd": f}), &format!("{label} {r}"), &mut out);
            }
            let paths = [
                "calcs.mainSocketGroup",
                "calcs.mainSkill",
                "calcs.mode",
                "calcs.mainSkillPart",
                "build.mainSkill",
            ];
            compare(
                d,
                &json!({"cmd": "controls", "paths": paths}),
                &format!("{label} {r}"),
                &mut out,
            );
            steps += 1;
            if !out.is_empty() {
                break;
            }
        }
        if out.is_empty() && d.typed_active() {
            compare_saves(d, "after the edits", &mut out);
        }
        // Then every group in Full DPS, one after another
        let groups = answer(d.request(r#"{"cmd":"skills"}"#), "skills")["ok"]["groups"]
            .as_array()
            .map_or(0, Vec::len);
        for g in 1..=groups {
            if !out.is_empty() || !d.typed_active() {
                break;
            }
            let req = json!({"cmd": "setSocketGroup", "index": g, "includeInFullDPS": true});
            answer(d.request(&req.to_string()), "typed edit");
            if d.typed_active() {
                for f in ["state", "outputs"] {
                    compare(d, &json!({"cmd": f}), &format!("full dps {req}"), &mut out);
                }
            }
        }
        if out.is_empty() && d.typed_active() {
            compare_saves(d, "after the edits", &mut out);
        }
        // Then every group in Full DPS, one after another
        let groups = answer(d.request(r#"{"cmd":"skills"}"#), "skills")["ok"]["groups"]
            .as_array()
            .map_or(0, Vec::len);
        for g in 1..=groups {
            if !out.is_empty() || !d.typed_active() {
                break;
            }
            let req = json!({"cmd": "setSocketGroup", "index": g, "includeInFullDPS": true});
            answer(d.request(&req.to_string()), "typed edit");
            if d.typed_active() {
                for f in ["state", "outputs"] {
                    compare(d, &json!({"cmd": f}), &format!("full dps {req}"), &mut out);
                }
            }
        }
        if !out.is_empty() {
            let n = out.len();
            out.truncate(8);
            failures.push(format!("{id} ({n}):\n  {}", out.join("\n  ")));
        }
    }
    eprintln!(
        "{steps} skills edits: typed {:.1?}, oracle {:.1?} (with its replays)\nskipped:\n{}",
        times[0],
        times[1],
        skipped.join("\n")
    );
    assert!(
        failures.is_empty(),
        "{} builds differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Replays `SESSION_SEQ` (a JSON array of requests) on the builds of
/// `SESSION_FILTER`, comparing `skills`, `state` and `outputs` after each;
/// for narrowing down a difference
#[test]
#[ignore]
fn replay_sequence() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let seq: Vec<J> = serde_json::from_str(&std::env::var("SESSION_SEQ").unwrap()).unwrap();
    for (id, path) in mine(corpus()) {
        let xml = std::fs::read_to_string(&path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        for req in &seq {
            let r = req.to_string();
            eprintln!("{id} {r}: typed {}", answer(d.request(&r), "typed"));
            answer(d.reference_request(r#"{"cmd":"treeState"}"#), "replay");
            for f in ["skills", "state", "outputs", "treeState"] {
                let q = json!({ "cmd": f }).to_string();
                let (t, tr) = (answer(d.request(&q), f), answer(d.reference_request(&q), f));
                let mut out = Vec::new();
                diff(&t, &tr, f, &mut out);
                out.truncate(4);
                if !out.is_empty() {
                    eprintln!("  {}", out.join("\n  "));
                }
            }
        }
    }
}

/// The shared item list and item sets outlive a build the oracle held:
/// the next typed session reads them from it
#[test]
fn shared_lists_survive_a_fallback() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let builds: Vec<String> = corpus()
        .into_iter()
        .take(2)
        .map(|(_, p)| std::fs::read_to_string(p).unwrap())
        .collect();
    let load = |d: &mut Dispatcher, xml: &str| {
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "load: {:?}", d.typed_error);
    };
    load(&mut d, &builds[0]);
    for r in [
        json!({"cmd": "control", "path": "items.setManage", "click": true}),
        json!({"cmd": "control", "path": "popup.setList", "sel": 1, "dragTo": "popup.sharedList"}),
        json!({"cmd": "closePopup"}),
        json!({"cmd": "control", "path": "items.itemList", "sel": 1, "dragTo": "items.sharedItemList"}),
        json!({"cmd": "control", "path": "items.itemList", "sel": 2, "dragTo": "items.sharedItemList"}),
    ] {
        answer(d.request(&r.to_string()), "shared");
        assert!(d.typed_active(), "{r}: {:?}", d.typed_error);
    }
    let mut out = Vec::new();
    compare_views(&mut d, &["sharedLists"], "before the fallback", &mut out);
    // Trade is not ported: the oracle holds the build
    let r = json!({"cmd": "control", "path": "items.displayItemBuySimilar", "click": true});
    answer(d.request(&r.to_string()), "fallback");
    assert!(!d.typed_active());
    load(&mut d, &builds[1]);
    compare_views(&mut d, &["sharedLists"], "after the fallback", &mut out);
    let shared = json!({"cmd": "controls", "paths": ["items.sharedItemList"]}).to_string();
    let (t, tr) = (
        answer(d.request(&shared), "typed"),
        answer(d.reference_request(&shared), "oracle"),
    );
    assert!(
        t["ok"]["items.sharedItemList"]["list"]
            .as_array()
            .is_some_and(|l| l.len() == 2),
        "{t}"
    );
    diff(&t, &tr, "shared items", &mut out);
    for r in [
        json!({"cmd": "controlTooltip", "path": "items.sharedItemList", "index": 2}),
        json!({"cmd": "control", "path": "items.setManage", "click": true}),
        json!({"cmd": "control", "path": "popup.sharedList", "sel": 1, "dragTo": "popup.setList"}),
        json!({"cmd": "closePopup"}),
        json!({"cmd": "control", "path": "items.sharedItemList", "sel": 2, "dragTo": "items.itemList"}),
    ] {
        let t = answer(d.request(&r.to_string()), "typed");
        assert!(d.typed_active(), "{r}: {:?}", d.typed_error);
        if r["cmd"] == "controlTooltip" {
            let tr = answer(d.reference_request(&r.to_string()), "oracle");
            diff(&t, &tr, &r.to_string(), &mut out);
        }
        compare_views(&mut d, &["state", "items"], &r.to_string(), &mut out);
    }
    compare_saves(&mut d, "shared", &mut out);
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// Manage Passive Trees' Import Tree with links of each kind the popup
/// reads (and broken ones), and Export Tree, on a few builds
#[test]
fn tree_links_import_and_export() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    for (k, (id, path)) in corpus().into_iter().step_by(17).take(4).enumerate() {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let mut rng = Lcg(seed(&id) + 5);
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            compare_views(
                d,
                &["state", "treeSpecs", "treeState"],
                &format!("{id} {r}"),
                out,
            );
        };
        step(
            &mut d,
            json!({"cmd": "control", "path": "items.specButton", "click": true}),
            &mut out,
        );
        for i in 0..8 {
            step(
                &mut d,
                json!({"cmd": "control", "path": "popup.2", "click": true}),
                &mut out,
            );
            step(
                &mut d,
                json!({"cmd": "control", "path": "popup.name", "text": format!("Imported {i}")}),
                &mut out,
            );
            // First the build's own tree with its masteries, in both formats
            let link = match i {
                0 | 1 => own_tree_link(&mut d, i == 1),
                _ => tree_link(&mut d, &mut rng),
            };
            step(
                &mut d,
                json!({"cmd": "control", "path": "popup.edit", "text": link}),
                &mut out,
            );
            step(
                &mut d,
                json!({"cmd": "popupButton", "name": "import"}),
                &mut out,
            );
            let st = answer(d.request(r#"{"cmd":"state"}"#), "state");
            if st["ok"]["popups"][0]["title"] == "Import Tree" {
                step(
                    &mut d,
                    json!({"cmd": "popupButton", "name": "cancel"}),
                    &mut out,
                );
            }
        }
        compare_views(&mut d, &["outputs"], &format!("{id} imported"), &mut out);
        step(
            &mut d,
            json!({"cmd": "control", "path": "popup.3", "click": true}),
            &mut out,
        );
        step(
            &mut d,
            json!({"cmd": "popupButton", "name": "shrink"}),
            &mut out,
        );
        step(
            &mut d,
            json!({"cmd": "popupButton", "name": "copy"}),
            &mut out,
        );
        step(
            &mut d,
            json!({"cmd": "popupButton", "name": "done"}),
            &mut out,
        );
        step(
            &mut d,
            json!({"cmd": "control", "path": "popup.4", "click": true}),
            &mut out,
        );
        if k == 0 {
            step(&mut d, json!({"cmd": "undo"}), &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// Items dropped on the item slots and on the minion drop-down while it
/// shows an item set (Animate Guardian's Weapon's), from the item list,
/// the databases and the shared item list
#[test]
fn items_dropped_on_slots_and_minion_sets() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let Some((id, path)) = corpus().into_iter().find(|(id, _)| id == "gen-0006") else {
        return;
    };
    let xml = std::fs::read_to_string(path).unwrap();
    answer(
        d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
        "load",
    );
    let mut out = Vec::new();
    let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
        answer(d.request(&r.to_string()), "typed");
        assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
        compare_views(d, &["state", "items", "outputs"], &format!("{id} {r}"), out);
    };
    // A second item set, and the Animate Guardian's Weapon group as the
    // main one, its minion on the second set
    step(
        &mut d,
        json!({"cmd": "control", "path": "items.setManage", "click": true}),
        &mut out,
    );
    step(
        &mut d,
        json!({"cmd": "control", "path": "popup.setList.new", "click": true}),
        &mut out,
    );
    step(
        &mut d,
        json!({"cmd": "popupButton", "name": "save"}),
        &mut out,
    );
    step(&mut d, json!({"cmd": "closePopup"}), &mut out);
    // Back from the new set, which is active, to the weapon's
    step(
        &mut d,
        json!({"cmd": "control", "path": "items.setSelect", "sel": 1}),
        &mut out,
    );
    let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
    let group = skills["ok"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .position(|g| g.to_string().contains("Animate Guardian"))
        .expect("an Animate Guardian's Weapon group")
        + 1;
    step(
        &mut d,
        json!({"cmd": "setMainSocketGroup", "index": group}),
        &mut out,
    );
    let rows = |d: &mut Dispatcher, path: &str| {
        let c = answer(
            d.request(&json!({"cmd": "controls", "paths": [path]}).to_string()),
            "controls",
        );
        c["ok"][path]["list"].as_array().map_or(0, Vec::len)
    };
    for sel in [1, 2] {
        step(
            &mut d,
            json!({"cmd": "control", "path": "build.mainSkillMinion", "sel": sel}),
            &mut out,
        );
        // Each row of the item list, and some weapons of the databases
        for k in 1..=rows(&mut d, "items.itemList") {
            step(
                &mut d,
                json!({"cmd": "control", "path": "items.itemList", "sel": k, "dragTo": "build.mainSkillMinion"}),
                &mut out,
            );
        }
        step(
            &mut d,
            json!({"cmd": "control", "path": "items.uniqueDB.type", "sel": 4}),
            &mut out,
        );
        for k in [1, 5, 9] {
            step(
                &mut d,
                json!({"cmd": "control", "path": "items.uniqueDB", "sel": k, "dragTo": "build.mainSkillMinion"}),
                &mut out,
            );
        }
    }
    // Onto the slots: each shown slot gets a row of each list
    let items = answer(d.request(r#"{"cmd":"items"}"#), "items");
    let slots: Vec<String> = items["ok"]["slots"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["shown"] == true)
        .filter_map(|s| s["name"].as_str().map(String::from))
        .collect();
    step(
        &mut d,
        json!({"cmd": "control", "path": "items.itemList", "sel": 1, "dragTo": "items.sharedItemList"}),
        &mut out,
    );
    for (k, slot) in slots.iter().enumerate() {
        let src = [
            "items.itemList",
            "items.uniqueDB",
            "items.rareDB",
            "items.sharedItemList",
        ][k % 4];
        let n = rows(&mut d, src).max(1);
        step(
            &mut d,
            json!({"cmd": "control", "path": src, "sel": k % n + 1, "dragTo": format!("slots.{slot}")}),
            &mut out,
        );
    }
    compare_saves(&mut d, &id, &mut out);
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The Wickerman's items on a new build: every limb hovered in its database
/// and a few equipped, dropped on slots and in the editor, and a Putrid Seed
/// anointed with passives it grows from a Large Jewel Socket, not from a
/// socket of another size
#[test]
fn wickerman_items_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let views = [
        "treeState",
        "items",
        "state",
        "outputs",
        "tree",
        "displayItem",
    ];
    let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
        let a = answer(d.request(&r.to_string()), "typed");
        assert!(d.typed_active(), "{r}: {:?}", d.typed_error);
        assert!(a.get("error").is_none(), "{r}: {a}");
        compare_views(d, &views, &r.to_string(), out);
    };
    let hover = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
        let typed = answer(d.request(&r.to_string()), "typed");
        assert!(d.typed_active(), "{r}: {:?}", d.typed_error);
        let tr = answer(d.reference_request(&r.to_string()), "oracle");
        diff(&typed, &tr, &r.to_string(), out);
        typed
    };
    step(&mut d, json!({"cmd": "newBuild"}), &mut out);
    let db = hover(
        &mut d,
        json!({"cmd": "itemDb", "kind": "viscera"}),
        &mut out,
    );
    let limbs = db["ok"].as_array().unwrap().len();
    assert!(limbs > 0, "no viscera");
    for index in 1..=limbs {
        hover(
            &mut d,
            json!({"cmd": "controlTooltip", "path": "items.visceraDB", "index": index}),
            &mut out,
        );
    }
    for (k, slot) in ["Head", "Body", "Arm", "Leg"].into_iter().enumerate() {
        step(
            &mut d,
            json!({"cmd": "control", "path": "items.visceraDB.slot", "sel": 15 + k}),
            &mut out,
        );
        // Dropped on the slot, then another added and equipped by a click
        for r in [
            json!({"cmd": "control", "path": "items.visceraDB", "sel": 2, "dragTo": format!("slots.{slot}")}),
            json!({"cmd": "control", "path": "items.visceraDB", "sel": 1, "click": true, "ctrl": true}),
        ] {
            step(&mut d, r, &mut out);
        }
    }
    // Into the editor, as a template and as the game copies it
    let game_copy = "Item Class: Viscera\nScorched Arm\n--------\n30% chance to Ignite (implicit)";
    for text in [
        db["ok"][0]["raw"].as_str().unwrap().to_string(),
        game_copy.to_string(),
    ] {
        step(
            &mut d,
            json!({"cmd": "setDisplayItem", "text": text}),
            &mut out,
        );
        step(&mut d, json!({"cmd": "saveDisplayItem"}), &mut out);
    }

    // Each socket allocated with a Putrid Seed in it
    let tree = data.tree(data.game.latest_tree_version()).unwrap();
    let mut large: Vec<u32> = tree.blightcore_layouts.keys().copied().collect();
    large.sort();
    assert!(!large.is_empty(), "no Large Jewel Socket grows passives");
    let other = tree
        .nodes
        .iter()
        .find(|n| n.expansion_jewel.is_none() && n.kind == engine::tree::NodeType::Socket)
        .map(|n| n.id);
    step(
        &mut d,
        json!({"cmd": "setDisplayItem", "text": "Rarity: UNIQUE\nPutrid Seed\nMycelium Core\nImplicits: 0"}),
        &mut out,
    );
    for button in ["", "2", "3", "4"] {
        let path = format!("items.displayItemAnoint{button}");
        step(
            &mut d,
            json!({"cmd": "control", "path": path, "click": true}),
            &mut out,
        );
        let sel = 3 + button.len() * 4 + button.parse::<usize>().unwrap_or(1);
        step(
            &mut d,
            json!({"cmd": "control", "path": "popup.notableDB", "sel": sel}),
            &mut out,
        );
        hover(
            &mut d,
            json!({"cmd": "controlTooltip", "path": "popup.save"}),
            &mut out,
        );
        step(
            &mut d,
            json!({"cmd": "popupButton", "name": "save"}),
            &mut out,
        );
    }
    step(&mut d, json!({"cmd": "saveDisplayItem"}), &mut out);
    let items = answer(d.request(r#"{"cmd":"items"}"#), "items");
    let seed = items["ok"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| {
            i["name"]
                .as_str()
                .is_some_and(|n| n.starts_with("Putrid Seed"))
        })
        .map(|i| i["id"].clone())
        .expect("the Putrid Seed");
    for id in large.iter().take(3).copied().chain(other) {
        step(&mut d, json!({"cmd": "clickNode", "id": id}), &mut out);
        let slot = format!("Jewel {id}");
        step(
            &mut d,
            json!({"cmd": "equipItem", "slot": slot, "id": seed}),
            &mut out,
        );
        hover(
            &mut d,
            json!({"cmd": "itemTooltip", "id": seed, "slot": slot}),
            &mut out,
        );
        // What it grew: hovered, then one passive allocated
        let grown: Vec<u32> = tree
            .blightcore_layouts
            .get(&id)
            .cloned()
            .unwrap_or_default();
        for node in &grown {
            hover(&mut d, json!({"cmd": "nodeTooltip", "id": node}), &mut out);
        }
        let shown = answer(d.request(r#"{"cmd":"tree"}"#), "tree");
        let shown = shown["ok"]["nodes"].as_array().unwrap();
        let click = (grown.iter()).find(|n| shown.iter().any(|s| s["id"] == **n));
        if let Some(node) = click {
            step(&mut d, json!({"cmd": "clickNode", "id": node}), &mut out);
        }
        step(
            &mut d,
            json!({"cmd": "equipItem", "slot": slot, "id": 0}),
            &mut out,
        );
    }
    compare_saves(&mut d, "wickerman", &mut out);
    assert!(
        out.is_empty(),
        "{} differences\n{}",
        out.len(),
        out.join("\n")
    );
}

/// The Items tab's own controls on a few builds: their descriptions, the
/// set drop-down's tooltips, both weapon sets, a second item set and tree
/// picked from the drop-downs, Craft item... and Create custom...
#[test]
fn items_tab_controls_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let paths = [
        "items.setSelect",
        "items.specSelect",
        "items.weaponSwap1",
        "items.weaponSwap2",
        "items.craftDisplayItem",
        "items.newDisplayItem",
        "items.setManage",
        "items.specButton",
    ];
    for (id, path) in corpus().into_iter().step_by(11).take(5) {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {r} controls"), out);
            compare_views(d, &["state", "items", "outputs"], &format!("{id} {r}"), out);
        };
        for r in [
            json!({"cmd": "control", "path": "items.weaponSwap2", "click": true}),
            json!({"cmd": "control", "path": "items.weaponSwap2", "click": true}),
            json!({"cmd": "control", "path": "items.weaponSwap1", "click": true}),
            // A second set, then each picked
            json!({"cmd": "control", "path": "items.setManage", "click": true}),
            json!({"cmd": "control", "path": "popup.setList.new", "click": true}),
            json!({"cmd": "popupButton", "name": "save"}),
            json!({"cmd": "closePopup"}),
            json!({"cmd": "control", "path": "items.setSelect", "sel": 2}),
            json!({"cmd": "control", "path": "items.weaponSwap2", "click": true}),
            json!({"cmd": "control", "path": "items.setSelect", "sel": 9}),
            // A second tree, then each picked
            json!({"cmd": "control", "path": "items.specButton", "click": true}),
            json!({"cmd": "control", "path": "popup.1.new", "click": true}),
            json!({"cmd": "popupButton", "name": "save"}),
            json!({"cmd": "closePopup"}),
            json!({"cmd": "control", "path": "items.specSelect", "sel": 2}),
            json!({"cmd": "control", "path": "items.specSelect", "sel": 1}),
            // A crafted item, and a custom one
            json!({"cmd": "control", "path": "items.craftDisplayItem", "click": true}),
            json!({"cmd": "popupButton", "name": "save"}),
            json!({"cmd": "saveDisplayItem"}),
            json!({"cmd": "control", "path": "items.newDisplayItem", "click": true}),
            json!({"cmd": "control", "path": "popup.edit", "text": "Custom Band\nIron Ring"}),
            json!({"cmd": "popupButton", "name": "save"}),
            json!({"cmd": "control", "path": "items.newDisplayItem", "click": true}),
            json!({"cmd": "popupButton", "name": "cancel"}),
        ] {
            step(&mut d, r, &mut out);
        }
        for index in 1..=3 {
            let r = json!({"cmd": "controlTooltip", "path": "items.setSelect", "index": index});
            let (t, tr) = (
                answer(d.request(&r.to_string()), "typed"),
                answer(d.reference_request(&r.to_string()), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {r}"), &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// Timeless jewels put in a build loaded without one, two of them over
/// their limit: the second conquers its nodes until the calculation marks
/// it (`jewelData.limitDisabled`), from the next change of the tree on it
/// does not, and does again once the first is taken out
#[test]
fn timeless_jewels_over_their_limit_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let jewel = |name: &str, line: &str| {
        format!(
            "Rarity: UNIQUE\n{name}\nTimeless Jewel\nLimited to: 1 Historic\nRadius: Large\nImplicits: 0\n{line}\nHistoric"
        )
    };
    let first = jewel(
        "Lethal Pride",
        "Commanded leadership over 12345 warriors under Kaom\nPassives in radius are Conquered by the Karui",
    );
    let second = jewel(
        "Elegant Hubris",
        "Commissioned 80000 coins to commemorate Cadiro\nPassives in radius are Conquered by the Eternal Empire",
    );
    let mut compared = 0;
    for (id, path) in corpus() {
        if compared == 3 {
            break;
        }
        let xml = std::fs::read_to_string(path).unwrap();
        if !id.starts_with("gen-")
            || xml.contains("Timeless Jewel")
            || xml.contains("Conquered by the Abyssal")
        {
            continue;
        }
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let state = answer(d.request(r#"{"cmd":"treeState"}"#), "treeState");
        let alloc: Vec<u64> = state["ok"]["alloc"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(J::as_u64)
            .collect();
        let tree = answer(d.request(r#"{"cmd":"tree"}"#), "tree");
        let nodes: Vec<&J> = tree["ok"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["id"].as_u64().is_some_and(|i| alloc.contains(&i)))
            .collect();
        let sockets: Vec<&&J> = nodes.iter().filter(|n| n["kind"] == "Socket").collect();
        // Two Large radii (1800) apart: which of two jewels conquers a node
        // both reach follows the order `PopulateSlots` fills `spec.jewels`
        // in, `pairs` by slot name, which LuaJIT seeds per process
        let apart = |a: &J, b: &J| {
            let d = |k: &str| a[k].as_f64().unwrap() - b[k].as_f64().unwrap();
            d("x").hypot(d("y")) > 2.0 * 1800.0
        };
        let pair = sockets.iter().enumerate().find_map(|(i, a)| {
            let b = sockets[i + 1..].iter().find(|b| apart(a, b))?;
            Some((a, b))
        });
        let Some((a, b)) = pair else {
            continue;
        };
        let (a, b) = (format!("Jewel {}", a["id"]), format!("Jewel {}", b["id"]));
        // A node to take out and back in: a change of the tree
        let leaf = nodes
            .iter()
            .filter(|n| n["kind"] == "Normal" && n["ascendancy"].is_null())
            .find_map(|n| {
                let r = json!({"cmd": "nodePath", "id": n["id"]}).to_string();
                let path = answer(d.request(&r), "nodePath");
                let alone = path["ok"]["path"].as_array().is_some_and(|p| p.len() == 1);
                alone.then(|| n["id"].clone())
            });
        let Some(leaf) = leaf else {
            continue;
        };
        compared += 1;
        for r in [
            json!({"cmd": "addItem", "text": first, "slot": a}),
            json!({"cmd": "addItem", "text": second, "slot": b}),
            json!({"cmd": "clickNode", "id": leaf}),
            json!({"cmd": "clickNode", "id": leaf}),
            json!({"cmd": "equipItem", "slot": a, "id": 0}),
            json!({"cmd": "clickNode", "id": leaf}),
        ] {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            let label = format!("{id} {}", r["cmd"]);
            compare_views(&mut d, &["state", "treeState", "outputs"], &label, &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert_eq!(compared, 3, "builds with two allocated sockets apart");
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The build's own controls: their descriptions, the level box's, main
/// socket group's and minion drop-down's tooltips, level scaling, the view
/// modes, and each entry of the loadouts drop-down (Manage's New Loadout
/// saved), on a few builds and gen-0006's Animate Guardian's Weapon
#[test]
fn build_controls_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let mut paths: Vec<String> = [
        "buildLoadouts",
        "levelScalingButton",
        "back",
        "save",
        "saveAs",
        "mainSkillMinionLibrary",
        "modeImport",
        "modeNotes",
        "modeConfig",
        "modeTree",
        "modeSkills",
        "modeItems",
        "modeCalcs",
        "modeParty",
        "modeCompare",
    ]
    .iter()
    .map(|p| format!("build.{p}"))
    .collect();
    paths.push("build.mainSkillMinion".into());
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, (id, _))| i % 13 == 0 || id == "gen-0006")
        .map(|(_, b)| b)
        .take(6)
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(d, &["state", "outputs"], &format!("{id} {label}"), out);
            for (path, n) in [
                ("build.characterLevel", 1),
                ("build.mainSocketGroup", 12),
                ("build.mainSkillMinion", 3),
            ] {
                for index in 1..=n {
                    let r = json!({"cmd": "controlTooltip", "path": path, "index": index});
                    let (t, tr) = (
                        answer(d.request(&r.to_string()), "typed"),
                        answer(d.reference_request(&r.to_string()), "oracle"),
                    );
                    diff(&t, &tr, &format!("{id} {label} {r}"), out);
                }
            }
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        check(&mut d, "load", &mut out);
        if id == "gen-0006" {
            let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
            let group = skills["ok"]["groups"]
                .as_array()
                .unwrap()
                .iter()
                .position(|g| g.to_string().contains("Animate Guardian"))
                .unwrap()
                + 1;
            step(
                &mut d,
                json!({"cmd": "setMainSocketGroup", "index": group}),
                &mut out,
            );
        }
        for r in [
            json!({"cmd": "control", "path": "build.levelScalingButton", "click": true}),
            json!({"cmd": "control", "path": "build.levelScalingButton", "click": true}),
            json!({"cmd": "control", "path": "build.characterLevel", "text": "96"}),
            json!({"cmd": "control", "path": "build.levelScalingButton", "click": true}),
        ] {
            step(&mut d, r, &mut out);
        }
        for m in [
            "Import", "Notes", "Config", "Skills", "Items", "Calcs", "Party", "Compare", "Tree",
        ] {
            step(
                &mut d,
                json!({"cmd": "control", "path": format!("build.mode{m}"), "click": true}),
                &mut out,
            );
        }
        // Each loadout entry but Help, a new loadout saved in Manage's popup
        let c = answer(
            d.request(&json!({"cmd": "controls", "paths": ["build.buildLoadouts"]}).to_string()),
            "controls",
        );
        let list: Vec<String> = c["ok"]["build.buildLoadouts"]["list"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        for (k, entry) in list.iter().enumerate() {
            if entry.contains("Help") {
                continue;
            }
            step(
                &mut d,
                json!({"cmd": "control", "path": "build.buildLoadouts", "sel": k + 1}),
                &mut out,
            );
            if entry.contains("Manage") {
                step(
                    &mut d,
                    json!({"cmd": "control", "path": "popup.1.new", "click": true}),
                    &mut out,
                );
                step(
                    &mut d,
                    json!({"cmd": "control", "path": "popup.edit", "text": format!("Loadout {k}")}),
                    &mut out,
                );
                step(
                    &mut d,
                    json!({"cmd": "popupButton", "name": "save"}),
                    &mut out,
                );
                step(
                    &mut d,
                    json!({"cmd": "control", "path": "popup.2", "click": true}),
                    &mut out,
                );
                // The new loadout picked, if it is listed
                let c = answer(
                    d.request(
                        &json!({"cmd": "controls", "paths": ["build.buildLoadouts"]}).to_string(),
                    ),
                    "controls",
                );
                let name = format!("Loadout {k}");
                let at = c["ok"]["build.buildLoadouts"]["list"]
                    .as_array()
                    .and_then(|l| l.iter().position(|v| v.as_str() == Some(&name)));
                if let Some(at) = at {
                    step(
                        &mut d,
                        json!({"cmd": "control", "path": "build.buildLoadouts", "sel": at + 1}),
                        &mut out,
                    );
                }
            }
        }
        // Whatever popup is left, closed
        while answer(d.request(r#"{"cmd":"state"}"#), "state")["ok"]["popups"]
            .as_array()
            .is_some_and(|p| !p.is_empty())
        {
            step(&mut d, json!({"cmd": "closePopup"}), &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
        // The file saved with the level's auto mode on, loaded again
        let saved = answer(d.request(r#"{"cmd":"saveXml"}"#), "save");
        let xml = saved["ok"]["xml"].as_str().unwrap_or("").to_string();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "reload",
        );
        assert!(d.typed_active(), "{id} reload: {:?}", d.typed_error);
        compare_views(
            &mut d,
            &["state", "outputs"],
            &format!("{id} reloaded"),
            &mut out,
        );
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The Manage Loadouts popup in the typed session as in the oracle: a
/// loadout made, copied, renamed, reordered, custom made and deleted on
/// builds of one and of several sets, then its controls at random
#[test]
fn manage_loadouts_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let (mut out, mut fails) = (Vec::new(), Vec::new());
    let mut counts = Default::default();
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 11 == 3)
        .map(|(_, b)| b)
        .take(6)
        .collect();
    let manage = |d: &mut Dispatcher| {
        let r = json!({"cmd": "controls", "paths": ["build.buildLoadouts"]});
        let c = answer(d.request(&r.to_string()), "controls");
        let list = c["ok"]["build.buildLoadouts"]["list"].as_array().unwrap();
        let at = list.iter().position(|v| v == "^7^7Manage").unwrap();
        json!({"cmd": "control", "path": "build.buildLoadouts", "sel": at + 1})
    };
    for (n, (id, path)) in builds.into_iter().enumerate() {
        let xml = std::fs::read_to_string(path).unwrap();
        let load = json!({"cmd": "loadXml", "xml": xml}).to_string();
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": [
                "build.buildLoadouts", "build.mainSkillMinion", "items.setSelect",
                "items.specSelect", "skills.setSelect", "configTab.setSelect",
            ]});
            let (t, tr) = (
                answer(d.request(&views.to_string()), "typed"),
                answer(d.reference_request(&views.to_string()), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(
                d,
                &["state", "treeSpecs", "treeState", "outputs"],
                &format!("{id} {label}"),
                out,
            );
        };
        answer(d.request(&load), "load");
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let r = manage(&mut d);
        let button =
            |b: &str| json!({"cmd": "control", "path": format!("popup.1.{b}"), "click": true});
        let row =
            |sel: usize| json!({"cmd": "control", "path": "popup.1", "sel": sel, "click": true});
        let name = |t: &str| json!({"cmd": "control", "path": "popup.edit", "text": t});
        let save = json!({"cmd": "popupButton", "name": "save"});
        let steps = vec![
            r,
            button("new"),
            name("One"),
            save.clone(),
            row(1),
            button("copy"),
            name("One"),
            name("Two"),
            save.clone(),
            button("custom"),
            json!({"cmd": "control", "path": "popup.treeDropDown", "sel": 1}),
            json!({"cmd": "control", "path": "popup.itemDropDown", "sel": 2}),
            json!({"cmd": "control", "path": "popup.skillDropDown", "sel": 99}),
            json!({"cmd": "control", "path": "popup.configDropDown", "sel": 1}),
            name("Three"),
            save.clone(),
            json!({"cmd": "control", "path": "popup.1", "sel": 2, "moveTo": 1}),
            row(2),
            json!({"cmd": "control", "path": "popup.1", "key": "F2"}),
            name("Four"),
            save,
            json!({"cmd": "control", "path": "popup.1", "sel": 1, "click": true, "doubleClick": true}),
            json!({"cmd": "control", "path": "popup.1", "sel": 1, "moveTo": 3}),
            row(1),
            button("delete"),
            json!({"cmd": "popupButton", "name": "confirm"}),
            json!({"cmd": "control", "path": "popup.2", "click": true}),
        ];
        for r in steps {
            answer(d.request(&r.to_string()), "typed");
            if !d.typed_active() {
                let e = d.typed_error.clone().unwrap_or_default();
                assert!(e.contains("(upstream fails)"), "{id} {r}: {e}");
                fails.push(format!("{id} {r}: {e}"));
                break;
            }
            check(&mut d, &r.to_string(), &mut out);
        }
        // Then at random, from the build again where upstream fails
        let mut rng = Lcg(seed(&id) + 11 + n as u64);
        for k in 0..12 {
            if !d.typed_active() {
                answer(d.request(&load), "load");
            }
            let r = manage(&mut d);
            let mut log = vec![r.to_string()];
            answer(d.request(&log[0]), "manage");
            let label = format!("{id} {k}");
            let left = drive_popups(&mut d, &mut rng, &label, &mut log, &mut out, &mut counts);
            if left {
                let e = d.typed_error.clone().unwrap_or_default();
                assert!(
                    e.contains("(upstream fails)") || e.contains("a load with an item popup"),
                    "{id} {}: {e}",
                    log.join("\n")
                );
                fails.push(format!("{id} {}: {e}", log.last().unwrap()));
                continue;
            }
            check(&mut d, &log.join(" "), &mut out);
            compare_saves(&mut d, &label, &mut out);
            if !out.is_empty() {
                break;
            }
        }
    }
    eprintln!("{counts:?}\nupstream fails:\n{}", fails.join("\n"));
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The Skills tab's set drop-down and gem options, in the typed session
/// as in the oracle: their descriptions, the default level's
/// tooltips, the gem list they change, the save, and a reload
#[test]
fn skills_controls_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let paths: Vec<String> = [
        "setSelect",
        "setManage",
        "sortGemsByDPS",
        "sortGemsByDPSFieldControl",
        "defaultLevel",
        "defaultQuality",
        "showSupportGemTypes",
        "showLegacyGems",
    ]
    .iter()
    .map(|p| format!("skills.{p}"))
    .collect();
    let mut builds: Vec<(String, Option<PathBuf>)> = vec![("new".into(), None)];
    builds.extend(
        corpus()
            .into_iter()
            .enumerate()
            .filter(|(i, _)| i % 17 == 0)
            .map(|(_, (id, p))| (id, Some(p)))
            .take(4),
    );
    for (id, path) in builds {
        match path {
            Some(path) => {
                let xml = std::fs::read_to_string(path).unwrap();
                answer(
                    d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
                    "load",
                );
            }
            None => {
                answer(d.request(r#"{"cmd":"newBuild"}"#), "newBuild");
            }
        }
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(d, &["state", "skills"], &format!("{id} {label}"), out);
            for index in 0..=6 {
                let r =
                    json!({"cmd": "controlTooltip", "path": "skills.defaultLevel", "index": index});
                let (t, tr) = (
                    answer(d.request(&r.to_string()), "typed"),
                    answer(d.reference_request(&r.to_string()), "oracle"),
                );
                diff(&t, &tr, &format!("{id} {label} {r}"), out);
            }
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        // The gem list of the slot after the main group's last gem
        let gem_list = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
            let group = skills["ok"]["mainSocketGroup"].as_f64().unwrap_or(1.0);
            let Some(gems) = skills["ok"]["groups"][group as usize - 1]["gems"].as_array() else {
                return;
            };
            let r = json!({"cmd": "gemList", "group": group, "slot": gems.len() + 1});
            let (t, tr) = (
                answer(d.request(&r.to_string()), "typed"),
                answer(d.reference_request(&r.to_string()), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} {r}"), out);
        };
        check(&mut d, "load", &mut out);
        for r in [
            json!({"cmd": "control", "path": "skills.sortGemsByDPS", "state": false}),
            json!({"cmd": "control", "path": "skills.sortGemsByDPSFieldControl", "sel": 4}),
            json!({"cmd": "control", "path": "skills.showSupportGemTypes", "sel": 3}),
            json!({"cmd": "control", "path": "skills.showLegacyGems", "state": true}),
            json!({"cmd": "control", "path": "skills.defaultLevel", "sel": 4}),
            json!({"cmd": "control", "path": "skills.defaultQuality", "text": "15"}),
        ] {
            step(&mut d, r, &mut out);
        }
        // A gem list (its calculations leave selections on the gems), then
        // saved and loaded again
        gem_list(&mut d, "options", &mut out);
        compare_views(
            &mut d,
            &["state", "skills"],
            &format!("{id} gem list"),
            &mut out,
        );
        compare_saves(&mut d, &id, &mut out);
        let saved = answer(d.request(r#"{"cmd":"saveXml"}"#), "save");
        let xml = saved["ok"]["xml"].as_str().unwrap_or("").to_string();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "reload",
        );
        assert!(d.typed_active(), "{id} reload: {:?}", d.typed_error);
        check(&mut d, "reloaded", &mut out);
        for r in [
            json!({"cmd": "control", "path": "skills.sortGemsByDPS", "state": true}),
            json!({"cmd": "control", "path": "skills.sortGemsByDPSFieldControl", "sel": 20}),
            json!({"cmd": "control", "path": "skills.showSupportGemTypes", "sel": 2}),
            json!({"cmd": "control", "path": "skills.defaultLevel", "sel": 0}),
            json!({"cmd": "control", "path": "skills.defaultQuality", "text": "abc"}),
            json!({"cmd": "control", "path": "skills.defaultQuality", "text": "30"}),
            json!({"cmd": "control", "path": "skills.setSelect", "sel": 2}),
            json!({"cmd": "control", "path": "skills.setSelect", "sel": 1}),
        ] {
            step(&mut d, r, &mut out);
        }
        // Not saved: which gem the list calculates last (whose selections
        // stay) is `pairs` order over the slot's gem table, which keeps the
        // order of an earlier, wider fill (random in LuaJIT)
        gem_list(&mut d, "options changed", &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The Spectre Library (Manage Spectres...), in the typed session as in the
/// oracle: its lists, search, rows' tooltips, adding, dragging,
/// removing, Save and Cancel
#[test]
fn spectre_library_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, (id, _))| i % 23 == 0 || id == "gen-0006")
        .map(|(_, b)| b)
        .take(3)
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            compare_views(d, &["state", "outputs"], &format!("{id} {label}"), out);
            let popups = answer(d.request(r#"{"cmd":"state"}"#), "state")["ok"]["popups"].clone();
            if popups.as_array().is_none_or(|p| p.is_empty()) {
                return;
            }
            for (path, n) in [
                ("popup.list", 4),
                ("popup.source", 3),
                ("popup.spawnLocations", 3),
            ] {
                for index in 0..=n {
                    let r = json!({"cmd": "controlTooltip", "path": path, "index": index});
                    let (t, tr) = (
                        answer(d.request(&r.to_string()), "typed"),
                        answer(d.reference_request(&r.to_string()), "oracle"),
                    );
                    diff(&t, &tr, &format!("{id} {label} {r}"), out);
                }
            }
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        let c = |path: &str, v: J| {
            let mut r = json!({"cmd": "control", "path": path});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        for r in [
            c("build.mainSkillMinionLibrary", json!({"click": true})),
            c(
                "popup.source",
                json!({"sel": 2, "click": true, "doubleClick": true}),
            ),
            c("popup.source", json!({"sel": 5})),
            c("popup.source.add", json!({"click": true})),
            c("popup.source.add", json!({"click": true})),
            c("popup.source.searchText", json!({"text": "ze"})),
            c(
                "popup.source",
                json!({"sel": 2, "dragTo": "popup.list", "at": 1}),
            ),
            c("popup.source.searchModeDropDown", json!({"sel": 2})),
            c("popup.source.searchText", json!({"text": "fire"})),
            c("popup.source.searchModeDropDown", json!({"sel": 3})),
            c("popup.source", json!({"sel": 1, "dragTo": "popup.list"})),
            c("popup.source.searchText", json!({"text": "zzzz"})),
            c("popup.source.searchText", json!({"text": "("})),
            c("popup.source.searchText", json!({"text": ""})),
            c("popup.list", json!({"sel": 1, "moveTo": 4})),
            c("popup.list", json!({"sel": 2})),
            c("popup.list.delete", json!({"click": true})),
            c("popup.list", json!({"sel": 1})),
            c("popup.list", json!({"key": "DELETE"})),
            c("popup.list", json!({"sel": 9})),
            json!({"cmd": "popupButton", "name": "save"}),
            c("build.mainSkillMinionLibrary", json!({"click": true})),
            // The spectre last shown, at another gem level
            c("popup.minionGemLevel", json!({"text": "7"})),
            c("popup.minionGemLevel", json!({"text": "99"})),
            c("popup.source", json!({"sel": 7})),
            c("popup.spawnLocations", json!({"sel": 1})),
            c("popup.sortMonsterCheckboxShowAll", json!({"state": true})),
            c("popup.source.sortModeDropDown", json!({"sel": 2})),
            c("popup.source.sortModeDropDown", json!({"sel": 3})),
            c("popup.source.sortModeDropDown", json!({"sel": 4})),
            c("popup.source.searchText", json!({"text": "fi"})),
            c("popup.source.sortModeDropDown", json!({"sel": 5})),
            c("popup.source.sortModeDropDown", json!({"sel": 6})),
            c("popup.source.sortModeDropDown", json!({"sel": 7})),
            c("popup.source.searchText", json!({"text": ""})),
            c("popup.source.sortModeDropDown", json!({"sel": 8})),
            c("popup.source.sortModeDropDown", json!({"sel": 9})),
            c("popup.source.sortModeDropDown", json!({"sel": 10})),
            c("popup.sortMonsterCheckboxDemon", json!({"state": false})),
            c(
                "popup.sortMonsterCheckboxFilterCorpse",
                json!({"state": true}),
            ),
            c("popup.source.sortModeDropDown", json!({"sel": 11})),
            c("popup.source", json!({"sel": 2})),
            c("popup.source.sortModeDropDown", json!({"sel": 12})),
            c(
                "popup.sortMonsterCheckboxFilterCorpse",
                json!({"state": false}),
            ),
            c("popup.sortMonsterCheckboxBeast", json!({"state": false})),
            c("popup.sortMonsterCheckboxHumanoid", json!({"state": false})),
            c("popup.sortMonsterCheckboxEldritch", json!({"state": false})),
            c("popup.sortMonsterCheckboxUndead", json!({"state": false})),
            c("popup.source.searchText", json!({"text": "a"})),
            c(
                "popup.sortMonsterCheckboxConstruct",
                json!({"state": false}),
            ),
            c("popup.sortMonsterCheckboxShowAll", json!({"state": false})),
            c("popup.sortMonsterCheckboxBeast", json!({"state": true})),
            c("popup.list", json!({"sel": 1, "key": "DELETE"})),
            c("popup.list", json!({"key": "DELETE"})),
            json!({"cmd": "popupButton", "name": "cancel"}),
            c("build.mainSkillMinionLibrary", json!({"click": true})),
            json!({"cmd": "closePopup"}),
        ] {
            step(&mut d, r, &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// Find a Timeless Jewel in the typed session as in the oracle:
/// the popup's settings, the node lists the sliders and the node
/// drop-down write, the protected notables, the trade choices, Reset, the
/// tooltips, the build's `timelessData` saved and kept for the next opening
#[test]
fn find_timeless_jewel_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, (id, _))| i % 29 == 7 || id == "gen-0016")
        .map(|(_, b)| b)
        .take(3)
        .collect();
    let tooltips = [
        ("socketFilter", None),
        ("socketAllocate", None),
        ("socketFilterAdditionalDistance", None),
        ("nodeSlider", None),
        ("nodeSlider2", None),
        ("nodeSlider3", None),
        ("nodeSelect", Some(2)),
        ("nodeSelect", Some(7)),
        ("nodeSelect", None),
        ("fallbackWeightsButton", None),
        ("totalMinimumWeight", None),
        ("searchListButton", None),
        ("searchListFallbackButton", None),
        ("searchTradeButton", None),
        ("jewelSelect", Some(3)),
        ("conquerorSelect", Some(1)),
        // Conquerors with a keystone: its node's tooltip
        ("conquerorSelect", Some(2)),
        ("conquerorSelect", Some(3)),
        ("conquerorSelect", None),
        ("abyssAscendancySelect", Some(1)),
        // Abyss ascendancy notables: the legion node's tooltip
        ("abyssAscendancySelect", Some(2)),
        ("abyssAscendancySelect", Some(3)),
        ("abyssAscendancySelect", None),
    ];
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            compare_views(d, &["state"], &format!("{id} {label}"), out);
            let popups = answer(d.request(r#"{"cmd":"state"}"#), "state")["ok"]["popups"].clone();
            if popups.as_array().is_none_or(|p| p.is_empty()) {
                return;
            }
            // A protected notable's checkbox when the socket has one
            let protect = popups[0]["controls"]
                .as_array()
                .is_some_and(|c| c.iter().any(|c| c["path"] == "popup.protectAllocatedBox1"));
            let extra = protect.then_some(("protectAllocatedBox1", None));
            for (path, index) in tooltips.into_iter().chain(extra) {
                let mut r = json!({"cmd": "controlTooltip", "path": format!("popup.{path}")});
                if let Some(i) = index {
                    r["index"] = json!(i);
                }
                let (mut t, mut tr) = (
                    answer(d.request(&r.to_string()), "typed"),
                    answer(d.reference_request(&r.to_string()), "oracle"),
                );
                unordered(&mut t);
                unordered(&mut tr);
                diff(&t, &tr, &format!("{id} {label} {r}"), out);
            }
        };
        let c = |path: &str, v: J| {
            let mut r = json!({"cmd": "control", "path": format!("popup.{path}")});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        let open = json!({"cmd": "control", "path": "tree.findTimelessJewel", "click": true});
        let button = |name: &str| json!({"cmd": "popupButton", "name": name});
        let steps = [
            open.clone(),
            c("jewelSelect", json!({"sel": 2})),
            c("conquerorSelect", json!({"sel": 3})),
            c("nodeSelect", json!({"sel": 2})),
            c("nodeSlider", json!({"val": 0.5})),
            c("nodeSelect", json!({"sel": 5})),
            c("nodeSlider2", json!({"val": 0.3})),
            c("nodeSlider3", json!({"val": 0.2})),
            c("nodeSlider3", json!({"val": 1})),
            c("nodeSelect", json!({"sel": 2})),
            c("nodeSelect", json!({"sel": 9})),
            c("jewelSelect", json!({"sel": 4})),
            c("devotionSelect1", json!({"sel": 5})),
            c("devotionSelect2", json!({"sel": 17})),
            c("socketSelect", json!({"sel": 3})),
            c("socketFilter", json!({"state": true})),
            c("protectAllocatedBox1", json!({"state": true})),
            c("socketSelect", json!({"sel": 7})),
            c("socketFilterAdditionalDistance", json!({"val": 0.35})),
            c("socketAllocate", json!({"state": true})),
            c("fallbackWeightsList", json!({"sel": 3})),
            c("totalMinimumWeight", json!({"text": "12"})),
            button("searchListFallbackButton"),
            c("nodeSelect", json!({"sel": 7})),
            c("nodeSlider", json!({"val": 0.9})),
            c("nodeSelect", json!({"sel": 2})),
            c("searchListFallback", json!({"text": "a, 1, 2, 3\nb"})),
            button("searchListButton"),
            c(
                "searchList",
                json!({"text": "templar_notable_x, required, 0, required"}),
            ),
            c("nodeSlider3", json!({"val": 0.5})),
            c("jewelSelect", json!({"sel": 11})),
            c("abyssAscendancySelect", json!({"sel": 3})),
            c("nodeSelect", json!({"sel": 4})),
            c("abyssAscendancySelect", json!({"sel": 2})),
            c("socketSelect", json!({"sel": 2})),
            c("protectAllocatedBox1", json!({"state": true})),
            c("realmSelection", json!({"sel": 2})),
            c("tradeTypeSelection", json!({"sel": 4})),
            c("searchMore", json!({"state": true})),
            c("searchTradeLeagueSelect", json!({"sel": 2})),
            c("jewelSelect", json!({"sel": 7})),
            c("nodeSelect", json!({"sel": 3})),
            button("closeButton"),
            open.clone(),
            c("socketFilter", json!({"state": false})),
            button("resetButton"),
            c("jewelSelect", json!({"sel": 1})),
            c("nodeSelect", json!({"sel": 3})),
            json!({"cmd": "closePopup"}),
            open,
            json!({"cmd": "closePopup"}),
        ];
        for r in steps {
            // A protection checkbox only when the socket has one
            if r["path"] == "popup.protectAllocatedBox1" {
                let state = answer(d.request(r#"{"cmd":"state"}"#), "state");
                let shown = state["ok"]["popups"][0]["controls"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|c| c["path"] == r["path"]));
                if !shown {
                    continue;
                }
            }
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(&mut d, &r.to_string(), &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// Find a Timeless Jewel's Search in the typed session as in the
/// oracle: each non-Abyss jewel type on a socket, with desired and
/// fallback weights, required and minimum weights, protected notables, a
/// total minimum weight and All Sockets; the results' rows, selection and
/// the trade button, kept for the next opening
#[test]
fn timeless_search_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .filter(|(id, _)| id == "gen-0016" || id == "gen-0032")
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let c = |path: &str, v: J| {
            let mut r = json!({"cmd": "control", "path": format!("popup.{path}")});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        let open = json!({"cmd": "control", "path": "tree.findTimelessJewel", "click": true});
        let button = |name: &str| json!({"cmd": "popupButton", "name": name});
        let search = button("searchButton");
        let mut most = 0;
        let mut steps = vec![open.clone()];
        // Each jewel type on the fourth socket, a few nodes wanted
        for (jewel, nodes) in [
            (2, &[3, 8, 2][..]),
            (3, &[4, 9][..]),
            (5, &[5, 2, 12][..]),
            (6, &[3, 7][..]),
            (1, &[6, 15, 30][..]),
            (4, &[2, 6, 10][..]),
            (7, &[3, 9][..]),
            (8, &[4, 12][..]),
            (9, &[2, 6, 40][..]),
            (10, &[5, 8][..]),
        ] {
            steps.push(c("jewelSelect", json!({"sel": jewel})));
            steps.push(c("socketSelect", json!({"sel": 4})));
            if jewel == 4 {
                // Not "Any": the jewel's item would take random variants
                steps.push(c("devotionSelect1", json!({"sel": 3})));
                steps.push(c("devotionSelect2", json!({"sel": 9})));
            }
            for (k, n) in nodes.iter().enumerate() {
                steps.push(c("nodeSelect", json!({"sel": n})));
                steps.push(c("nodeSlider", json!({"val": 0.1 + 0.2 * k as f64})));
            }
            steps.push(search.clone());
            steps.push(c("searchResults", json!({"sel": 2})));
            steps.push(json!({"tips": true}));
        }
        // Reclaimed Malevolence: an ascendancy outcome required, on sockets
        // the class start's path may run through
        steps.push(c("jewelSelect", json!({"sel": 11})));
        steps.push(c("nodeSelect", json!({"sel": 3})));
        steps.push(c("nodeSlider", json!({"val": 0.4})));
        steps.push(c("nodeSelect", json!({"sel": 9})));
        steps.push(c("abyssAscendancySelect", json!({"sel": 2})));
        for socket in 2..=9 {
            steps.push(c("socketSelect", json!({"sel": socket})));
            steps.push(search.clone());
            steps.push(json!({"tips": true}));
        }
        steps.push(c("abyssAscendancySelect", json!({"sel": 1})));
        steps.push(search.clone());
        steps.push(json!({"tips": true}));
        steps.extend([
            // Militant Faith with the socket's notables protected
            c("socketFilter", json!({"state": true})),
            c("protectAllocatedBox1", json!({"state": true})),
            c("protectAllocatedBox2", json!({"state": true})),
            search.clone(),
            c("socketFilterAdditionalDistance", json!({"val": 0.3})),
            search.clone(),
            c("socketFilter", json!({"state": false})),
            // Lethal Pride: required and minimum weights, the fallback list
            c("jewelSelect", json!({"sel": 2})),
            c("searchList", json!({"text": "total_strength, 1, 0, 0\nkarui_notable_add_life, required, 0, 0"})),
            c("searchListFallback", json!({"text": "karui_notable_add_armour, 2, 0, 0\nkarui_notable_add_life, 9, 0, 0"})),
            search.clone(),
            c("searchList", json!({"text": "total_strength, 1, 0, 40"})),
            search.clone(),
            c("totalMinimumWeight", json!({"text": "60"})),
            search.clone(),
            c("totalMinimumWeight", json!({"text": ""})),
            c("searchResults", json!({"sel": 3, "click": true})),
            c("searchResults", json!({"sel": 99999})),
            // A jewel added, then one socketed
            c("searchResults", json!({"sel": 2, "click": true, "doubleClick": true})),
            json!({"tips": true}),
            c("socketAllocate", json!({"state": true})),
            json!({"tips": true}),
            c("searchResults", json!({"sel": 1, "click": true, "doubleClick": true})),
            c("searchResults", json!({"sel": 1, "click": true, "doubleClick": true})),
            json!({"tips": true}),
            // Fallback weights generated by stat, then searched with
            c("fallbackWeightsList", json!({"sel": 11})),
            button("fallbackWeightsButton"),
            c("jewelSelect", json!({"sel": 3})),
            button("fallbackWeightsButton"),
            c("fallbackWeightsList", json!({"sel": 1})),
            c("jewelSelect", json!({"sel": 4})),
            button("fallbackWeightsButton"),
            c("jewelSelect", json!({"sel": 6})),
            c("fallbackWeightsList", json!({"sel": 14})),
            button("fallbackWeightsButton"),
            c("jewelSelect", json!({"sel": 5})),
            c("fallbackWeightsList", json!({"sel": 3})),
            button("fallbackWeightsButton"),
            search.clone(),
            c("jewelSelect", json!({"sel": 2})),
            button("fallbackWeightsButton"),
            search.clone(),
            // Jewels with variable rolls, whose passives with several stats
            // get one weight per stat (`buildStatModLists`, `describeStats`)
            c("jewelSelect", json!({"sel": 1})),
            button("fallbackWeightsButton"),
            c("jewelSelect", json!({"sel": 9})),
            button("fallbackWeightsButton"),
            c("jewelSelect", json!({"sel": 2})),
            // All Sockets
            c("socketSelect", json!({"sel": 1})),
            search.clone(),
            c("searchResults", json!({"sel": 1})),
            button("closeButton"),
            open,
            c("searchResults", json!({"sel": 2})),
            button("resetButton"),
            json!({"cmd": "closePopup"}),
        ]);
        for r in steps {
            if r["tips"] == true {
                // The first rows' tooltips (and one past the list)
                for index in [1, 2, 3, 100000] {
                    let q = json!({"cmd": "controlTooltip", "path": "popup.searchResults", "index": index})
                        .to_string();
                    d.typed_error = None;
                    let (mut t, mut tr) = (
                        answer(d.request(&q), "typed"),
                        answer(d.reference_request(&q), "oracle"),
                    );
                    assert!(d.typed_error.is_none(), "{id} {q}: {:?}", d.typed_error);
                    unordered(&mut t);
                    unordered(&mut tr);
                    diff(&t, &tr, &format!("{id} {q}"), &mut out);
                }
                continue;
            }
            if r["path"]
                .as_str()
                .is_some_and(|p| p.starts_with("popup.protectAllocatedBox"))
            {
                let state = answer(d.request(r#"{"cmd":"state"}"#), "state");
                let shown = state["ok"]["popups"][0]["controls"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|c| c["path"] == r["path"]));
                if !shown {
                    continue;
                }
                // The protected notable's tooltip, typed
                let q = json!({"cmd": "controlTooltip", "path": r["path"]}).to_string();
                d.typed_error = None;
                let (t, tr) = (
                    answer(d.request(&q), "typed"),
                    answer(d.reference_request(&q), "oracle"),
                );
                assert!(d.typed_error.is_none(), "{id} {q}: {:?}", d.typed_error);
                diff(&t, &tr, &format!("{id} {q}"), &mut out);
            }
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            let views: &[&str] = if r["doubleClick"] == true {
                &["state", "items", "outputs"]
            } else {
                &["state"]
            };
            compare_views(&mut d, views, &format!("{id} {r}"), &mut out);
            let state = answer(d.request(r#"{"cmd":"state"}"#), "state");
            let rows = state["ok"]["popups"][0]["controls"]
                .as_array()
                .and_then(|c| c.iter().find(|c| c["path"] == "popup.searchResults"))
                .and_then(|c| c["list"].as_array())
                .map_or(0, Vec::len);
            most = most.max(rows);
        }
        assert!(most > 10, "{id}: the searches found {most} seeds");
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The Configuration tab's Mod Browser (a custom modifier group's Add
/// Mod) in the typed session as in the oracle: its list of
/// supported lines, the search's ranking, the rows' sources, Add and a
/// double click appending the line to the group
#[test]
fn mod_browser_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    for id in ["gen-0016", "gen-0032"] {
        let path = corpus().into_iter().find(|(i, _)| i == id).unwrap().1;
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        // The shown group's controls get new indices with each Add
        let open = json!({"open": true});
        let c = |path: &str, v: J| {
            let mut r = json!({"cmd": "control", "path": format!("popup.{path}")});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        let button = |name: &str| json!({"cmd": "popupButton", "name": name});
        let steps = [
            open.clone(),
            c("listControl", json!({"sel": 3})),
            c("search", json!({"text": "  Maximum LIFE "})),
            c("listControl", json!({"sel": 2, "click": true})),
            button("whatDoesItDo"),
            button("save"),
            open.clone(),
            c("search", json!({"text": "inc fire dam"})),
            c("search", json!({"text": "firedam"})),
            c(
                "listControl",
                json!({"sel": 4, "click": true, "doubleClick": true}),
            ),
            open.clone(),
            c("search", json!({"text": "zzzzqqqq"})),
            button("save"),
            open.clone(),
            c("search", json!({"text": "mana"})),
            c("listControl", json!({"sel": 99999})),
            button("close"),
        ];
        for mut r in steps {
            if r["open"] == true {
                let paths: Vec<String> = (1000..1300).map(|n| format!("configTab.{n}")).collect();
                let tr = answer(
                    d.reference_request(&json!({"cmd": "controls", "paths": paths}).to_string()),
                    "oracle controls",
                );
                let group = tr["ok"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .find(|(_, c)| {
                        c["shown"] == J::Bool(true) && c["class"] == "CustomModBlockControl"
                    })
                    .map(|(p, _)| p.clone())
                    .expect("a custom modifier group");
                r = json!({"cmd": "control", "path": format!("{group}.addModBtn"), "click": true});
            }
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            let label = format!("{id} {r}");
            compare_views(&mut d, &["state", "outputs"], &label, &mut out);
            let popups = answer(d.request(r#"{"cmd":"state"}"#), "state")["ok"]["popups"].clone();
            if popups.as_array().is_some_and(|p| !p.is_empty()) {
                for index in [1, 2, 7, 999999] {
                    let q = json!({"cmd": "controlTooltip", "path": "popup.listControl", "index": index})
                        .to_string();
                    d.typed_error = None;
                    let (mut t, mut tr) = (
                        answer(d.request(&q), "typed"),
                        answer(d.reference_request(&q), "oracle"),
                    );
                    assert!(d.typed_error.is_none(), "{label} {q}: {:?}", d.typed_error);
                    // A row's sources, in the `pairs` order of string keys
                    // (which LuaJIT seeds per process)
                    for v in [&mut t, &mut tr] {
                        if let Some(a) = v["ok"]["lines"].as_array_mut() {
                            a.sort_by_key(|l| l.to_string());
                        }
                    }
                    diff(&t, &tr, &format!("{label} {q}"), &mut out);
                }
            }
        }
        compare_saves(&mut d, id, &mut out);
    }
    out.truncate(30);
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The Skills tab's socket group list, in the typed session as in the
/// oracle: rows, selection, rows' tooltips, New, Delete with its
/// confirmation, the Delete key, Delete All and reordering
#[test]
fn skills_group_list_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let paths = [
        "skills.groupList",
        "skills.groupList.new",
        "skills.groupList.delete",
        "skills.groupList.deleteAll",
    ];
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 11 == 3)
        .map(|(_, b)| b)
        .take(4)
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(
                d,
                &["state", "skills", "outputs"],
                &format!("{id} {label}"),
                out,
            );
            let n = t["ok"]["skills.groupList"]["list"]
                .as_array()
                .map_or(0, Vec::len);
            for index in 0..=n + 1 {
                let r =
                    json!({"cmd": "controlTooltip", "path": "skills.groupList", "index": index});
                let (t, tr) = (
                    answer(d.request(&r.to_string()), "typed"),
                    answer(d.reference_request(&r.to_string()), "oracle"),
                );
                diff(&t, &tr, &format!("{id} {label} {r}"), out);
            }
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        let c = |v: J| {
            let mut r = json!({"cmd": "control", "path": "skills.groupList"});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        check(&mut d, "load", &mut out);
        for r in [
            c(json!({"sel": 2})),
            c(json!({"sel": 99})),
            c(json!({"key": "DELETE"})),
            c(json!({"path": "skills.groupList.new", "click": true})),
            c(json!({"key": "DELETE"})),
            c(json!({"path": "skills.groupList.new", "click": true})),
            c(json!({"sel": 1, "moveTo": 4})),
            c(json!({"sel": 3, "moveTo": 1})),
            c(json!({"sel": 2})),
            c(json!({"path": "skills.groupList.delete", "click": true})),
            json!({"cmd": "popupButton", "name": "confirm"}),
            c(json!({"sel": 1})),
            c(json!({"key": "DELETE"})),
            json!({"cmd": "closePopup"}),
            json!({"cmd": "pasteSocketGroup", "text": "Label: Pasted\r\nFireball 20/0 Default  1\r\n"}),
            c(json!({"sel": 1, "click": true})),
            c(json!({"path": "skills.groupList.deleteAll", "click": true})),
            json!({"cmd": "closePopup"}),
            c(json!({"path": "skills.groupList.deleteAll", "click": true})),
            json!({"cmd": "popupButton", "name": "confirm"}),
            c(json!({"path": "skills.groupList.new", "click": true})),
        ] {
            step(&mut d, r, &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The Skills tab's controls of the shown socket group, in the typed
/// session as in the oracle: each row shown in turn, the slot
/// drop-down's tooltips, and edits of the label, slot, enabled, Full DPS
/// and an item's group's count
#[test]
fn skills_group_detail_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let paths = [
        "skills.groupLabel",
        "skills.groupSlot",
        "skills.groupEnabled",
        "skills.includeInFullDPS",
        "skills.groupCount",
        "skills.sourceNote",
    ];
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, (id, _))| i % 11 == 3 || id.contains("mirage"))
        .map(|(_, b)| b)
        .take(4)
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(
                d,
                &["state", "skills", "outputs"],
                &format!("{id} {label}"),
                out,
            );
            for index in 0..=15 {
                let r =
                    json!({"cmd": "controlTooltip", "path": "skills.groupSlot", "index": index});
                let (t, tr) = (
                    answer(d.request(&r.to_string()), "typed"),
                    answer(d.reference_request(&r.to_string()), "oracle"),
                );
                diff(&t, &tr, &format!("{id} {label} {r}"), out);
            }
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        let c = |path: &str, v: J| {
            let mut r = json!({"cmd": "control", "path": format!("skills.{path}")});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        check(&mut d, "load", &mut out);
        let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
        let groups = skills["ok"]["groups"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for k in 1..=groups.len() {
            step(&mut d, c("groupList", json!({"sel": k})), &mut out);
        }
        // An item's group, if there is one
        if let Some(k) = groups.iter().position(|g| g["source"].is_string()) {
            for r in [
                c("groupList", json!({"sel": k + 1})),
                c("groupCount", json!({"text": "3"})),
                c("groupCount", json!({"text": "x"})),
                c("groupEnabled", json!({"state": false})),
            ] {
                step(&mut d, r, &mut out);
            }
        }
        for r in [
            c("groupList", json!({"sel": 2})),
            c("groupLabel", json!({"text": "Renamed"})),
            c("groupLabel", json!({"text": ""})),
            c("groupEnabled", json!({"state": false})),
            c("includeInFullDPS", json!({"state": true})),
            c("groupEnabled", json!({"state": true})),
            c("groupSlot", json!({"sel": 6})),
            c("groupSlot", json!({"sel": 99})),
            c("groupSlot", json!({"sel": 1})),
            c("groupList", json!({"sel": 1, "moveTo": 3})),
            c("groupLabel", json!({"text": "Moved"})),
            c("groupList.new", json!({"click": true})),
            c("groupSlot", json!({"sel": 11})),
            c("groupList", json!({"sel": 1})),
        ] {
            step(&mut d, r, &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The Skills tab's gem slots, in the typed session as in the oracle
/// one: their texts and states as groups are shown, the count's tooltip,
/// and edits of a gem's level, quality, enabled box, count and Vaal
/// skill boxes, and deleting gems
#[test]
fn skills_gem_slots_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let parts = [
        "Delete",
        "Name",
        "Level",
        "Quality",
        "Enable",
        "Count",
        "ErrMsg",
        "EnableGlobal1",
        "EnableGlobal2",
    ];
    let paths: Vec<String> = (1..=8)
        .flat_map(|i| parts.iter().map(move |p| format!("skills.gemSlot{i}{p}")))
        .collect();
    // gen-0030 has a Vaal gem
    let mut builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 11 == 5)
        .map(|(_, b)| b)
        .take(3)
        .collect();
    builds.extend(corpus().into_iter().filter(|(id, _)| id == "gen-0030"));
    assert_eq!(builds.len(), 4);
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(
                d,
                &["state", "skills", "outputs"],
                &format!("{id} {label}"),
                out,
            );
            for i in 1..=3 {
                let r = json!({"cmd": "controlTooltip", "path": format!("skills.gemSlot{i}Count")});
                let (t, tr) = (
                    answer(d.request(&r.to_string()), "typed"),
                    answer(d.reference_request(&r.to_string()), "oracle"),
                );
                diff(&t, &tr, &format!("{id} {label} {r}"), out);
            }
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        let c = |path: &str, v: J| {
            let mut r = json!({"cmd": "control", "path": format!("skills.{path}")});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        check(&mut d, "load", &mut out);
        let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
        let groups = skills["ok"]["groups"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for k in 1..=groups.len().min(6) {
            step(&mut d, c("groupList", json!({"sel": k})), &mut out);
        }
        // A Vaal gem's boxes
        let vaal = groups.iter().enumerate().find_map(|(k, g)| {
            g["gems"]
                .as_array()?
                .iter()
                .position(|gem| gem["name"].as_str().is_some_and(|n| n.starts_with("Vaal")))
                .map(|s| (k + 1, s + 1))
        });
        if let Some((k, s)) = vaal {
            for r in [
                c("groupList", json!({"sel": k})),
                c(&format!("gemSlot{s}EnableGlobal1"), json!({"state": false})),
                c(&format!("gemSlot{s}EnableGlobal2"), json!({"state": false})),
                c(&format!("gemSlot{s}Enable"), json!({"state": false})),
                c(&format!("gemSlot{s}EnableGlobal1"), json!({"state": true})),
            ] {
                step(&mut d, r, &mut out);
            }
        }
        // The largest group of linked gems
        let Some(k) = (0..groups.len())
            .filter(|&k| groups[k]["source"].is_null())
            .max_by_key(|&k| groups[k]["gems"].as_array().map_or(0, Vec::len))
        else {
            continue;
        };
        let n = groups[k]["gems"].as_array().map_or(0, Vec::len);
        for r in [
            c("groupList", json!({"sel": k + 1})),
            c("gemSlot1Level", json!({"text": "15"})),
            c("gemSlot1Level", json!({"text": "x"})),
            c("gemSlot2Quality", json!({"text": "7"})),
            c("gemSlot2Quality", json!({"text": ""})),
            c("gemSlot1Enable", json!({"state": false})),
            c("gemSlot1Enable", json!({"state": true})),
            c("gemSlot1Count", json!({"text": "3"})),
            c("gemSlot1Count", json!({"text": "abc"})),
            c(&format!("gemSlot{}Delete", n + 1), json!({"click": true})),
            c("gemSlot1Delete", json!({"click": true})),
            c("groupList", json!({"sel": 1})),
            c("groupList", json!({"sel": k + 1})),
        ] {
            step(&mut d, r, &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The Skills tab's sockets line, Optimise Sockets and the imbued support's
/// controls, in the typed session as in the oracle, as groups are
/// shown, slots selected, sockets rebuilt and imbued supports cleared
#[test]
fn skills_sockets_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let paths = [
        "skills.socketsLabel",
        "skills.optimiseSockets",
        "skills.imbuedSupportLabel",
        "skills.imbuedSupport",
        "skills.imbuedSupportClear",
    ];
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 9 == 4)
        .map(|(_, b)| b)
        .take(4)
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(
                d,
                &["state", "skills", "outputs", "items"],
                &format!("{id} {label}"),
                out,
            );
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        let c = |path: &str, v: J| {
            let mut r = json!({"cmd": "control", "path": format!("skills.{path}")});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        check(&mut d, "load", &mut out);
        let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
        let groups = skills["ok"]["groups"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for (k, g) in groups.iter().enumerate().take(6) {
            step(&mut d, c("groupList", json!({"sel": k + 1})), &mut out);
            if g["slot"].is_string() && g["source"].is_null() {
                step(
                    &mut d,
                    c("optimiseSockets", json!({"click": true})),
                    &mut out,
                );
                step(
                    &mut d,
                    c("imbuedSupportClear", json!({"click": true})),
                    &mut out,
                );
            }
        }
        // Another slot's item, and no slot
        for r in [
            c("groupList", json!({"sel": 1})),
            c("groupSlot", json!({"sel": 7})),
            c("optimiseSockets", json!({"click": true})),
            c("groupSlot", json!({"sel": 1})),
            c("optimiseSockets", json!({"click": true})),
            c("imbuedSupportClear", json!({"click": true})),
        ] {
            step(&mut d, r, &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// `gemList`s that fail upstream, by build: the candidate gem and the error.
/// Upstream's `hasGlobalEffect` of a skill is set the first time a stat of
/// the skill with a `GlobalEffect` mod is looked up in `data.skillStatMap`
/// (`skillStatMapMeta`), so a Vaal transfigured gem's base skill (Cleave of
/// Rage: `gain_x_rage_on_attack_hit`) is an active skill in the first
/// `initEnv` that sees it and no longer in later ones without
/// `enableGlobal2`. Here the base skill is the main skill, triggered by
/// General's Cry; `calcs.mirages` sets it up again in a new environment
/// (`calcs.buildActiveSkill`), which no longer has it, so nothing is
/// cached and `GlobalCache.cachedData[mode][uuid]` is indexed nil. In the
/// application the DPS sort's coroutine dies silently and leaves the gem
/// data in the slot. The typed engine has `hasGlobalEffect` as every
/// later calculation upstream sees it (`engine::data`), so the candidate's
/// group has no Cleave of Rage, and answers.
const UPSTREAM_GEM_LIST_FAILS: &[(&str, &str, &str)] = &[(
    "3.13-generals-perforate-zerker",
    "Vaal Cleave of Rage",
    "attempt to index a nil value",
)];

/// Choosing gems by name in the Skills tab's gem slots, in the typed session
/// as in the oracle: exact names, prefixes, initials, tags, no
/// match, the slot after the last gem, and a name after a gem list
#[test]
fn skills_gem_select_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let mut upstream_fails = Vec::new();
    let parts = ["Name", "Level", "Quality", "Enable", "Count", "ErrMsg"];
    let paths: Vec<String> = (1..=7)
        .flat_map(|i| parts.iter().map(move |p| format!("skills.gemSlot{i}{p}")))
        .collect();
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 13 == 2)
        .map(|(_, b)| b)
        .take(3)
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(
                d,
                &["state", "skills", "outputs"],
                &format!("{id} {label}"),
                out,
            );
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        let c = |path: &str, v: J| {
            let mut r = json!({"cmd": "control", "path": format!("skills.{path}")});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
        let groups = skills["ok"]["groups"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let Some(k) = (0..groups.len())
            .filter(|&k| groups[k]["source"].is_null())
            .max_by_key(|&k| groups[k]["gems"].as_array().map_or(0, Vec::len))
        else {
            continue;
        };
        let n = groups[k]["gems"].as_array().map_or(0, Vec::len);
        let name = |i: usize| format!("gemSlot{i}Name");
        for r in [
            c("groupList", json!({"sel": k + 1})),
            c(&name(1), json!({"text": "fireball"})),
            c(&name(1), json!({"text": "Arc"})),
            c(&name(2), json!({"text": "ctf"})),
            c(&name(2), json!({"text": "fire"})),
            c(&name(2), json!({"text": "added lig"})),
            c(&name(n + 1), json!({"text": "Faster Attacks"})),
            c("groupList", json!({"sel": 1})),
            c("groupList", json!({"sel": k + 1})),
            c(&name(n + 2), json!({"text": "melee"})),
        ] {
            step(&mut d, r, &mut out);
        }
        // A name chosen after the slot's gem list, sorted by DPS
        let r = json!({"cmd": "gemList", "group": k + 1, "slot": 3});
        let (t, tr) = (
            answer(d.request(&r.to_string()), "typed"),
            answer(d.reference_request(&r.to_string()), "oracle"),
        );
        if tr.get("error").is_some() {
            // Only the documented upstream failure: its calculation leaves
            // the candidate's gem data in the oracle's slot, so the
            // build's remaining steps cannot be compared
            match UPSTREAM_GEM_LIST_FAILS.iter().find(|(b, _, _)| *b == id) {
                Some(&(_, gem, error)) if tr["error"] == error => {
                    let has = t["ok"]["gems"]
                        .as_array()
                        .is_some_and(|g| g.iter().any(|x| x["name"] == gem));
                    if t.get("error").is_some() || !has {
                        out.push(format!("{id} {r}: typed {t} without {gem}"));
                    }
                    upstream_fails.push(id.clone());
                }
                _ => out.push(format!(
                    "{id} {r}: oracle {tr}, typed {}",
                    truncate(&t.to_string())
                )),
            }
            continue;
        }
        diff(&t, &tr, &format!("{id} {r}"), &mut out);
        check(&mut d, "gem list", &mut out);
        let before = out.len();
        for r in [
            c(&name(3), json!({"text": "support"})),
            c(&name(3), json!({"text": "a"})),
        ] {
            step(&mut d, r, &mut out);
        }
        // Neither text is a gem's name: the slot's gem changes without a
        // calculation, and the last outputs' requirements hold the gem
        // itself, by its new name in the oracle
        let names = out.split_off(before);
        out.extend(names.into_iter().filter(|l| {
            !["Str", "Dex", "Int"]
                .iter()
                .any(|a| l.contains(&format!("outputs.ok.player.Req{a}Item.sourceGem.$gem:")))
        }));
        compare_saves_with(&mut d, &id, &mut out, without_support_skill_parts);
    }
    let expected: Vec<String> = UPSTREAM_GEM_LIST_FAILS
        .iter()
        .map(|(b, _, _)| b.to_string())
        .collect();
    assert_eq!(upstream_fails, expected, "the gem lists that fail upstream");
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// A saved file without the `skillPart` of support gems. The gem list's
/// DPS sort calculates each candidate in the slot
/// (`GemSelectControl:CalcOutputWithThisGem`) and puts back the slot's
/// gem data and level but not the `skillPart` the calculation set on it,
/// so a support chosen in the slot afterwards keeps the part of whichever
/// candidate was calculated last: `pendingGems` follows `pairs(self.gems)`,
/// in an order LuaJIT seeds per process. Only active effects read it.
fn without_support_skill_parts(v: &mut J) {
    if let Some(xml) = v["ok"]["xml"].as_str() {
        let lines: Vec<String> = xml
            .split('\n')
            .map(|l| {
                if l.trim_start().starts_with("<Gem ")
                    && l.contains("gemId=\"Metadata/Items/Gems/SupportGem")
                {
                    engine::pat::gsub(l, " skillPart=\"%d+\"", "")
                } else {
                    l.to_string()
                }
            })
            .collect();
        v["ok"]["xml"] = J::String(lines.join("\n"));
    }
}

/// Keys over the Skills tab's socket group rows (`OnHoverKeyUp`) and the gem
/// slots' enabled boxes' tooltips, in the typed session as in the
/// oracle
#[test]
fn skills_hover_keys_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let paths = [
        "skills.groupList",
        "skills.groupEnabled",
        "skills.includeInFullDPS",
        "skills.gemSlot1Enable",
    ];
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 15 == 6)
        .map(|(_, b)| b)
        .take(3)
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(
                d,
                &["state", "skills", "outputs"],
                &format!("{id} {label}"),
                out,
            );
            for (i, part) in (1..=3).flat_map(|i| [(i, "Enable"), (i, "Quality")]) {
                let r =
                    json!({"cmd": "controlTooltip", "path": format!("skills.gemSlot{i}{part}")});
                let (t, tr) = (
                    answer(d.request(&r.to_string()), "typed"),
                    answer(d.reference_request(&r.to_string()), "oracle"),
                );
                diff(&t, &tr, &format!("{id} {label} {r}"), out);
            }
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        let key = |hover: usize, k: &str, ctrl: bool| json!({"cmd": "control", "path": "skills.groupList", "hover": hover, "hoverKey": k, "ctrl": ctrl});
        check(&mut d, "load", &mut out);
        for r in [
            key(1, "RIGHTBUTTON", true),
            key(2, "RIGHTBUTTON", false),
            key(1, "LEFTBUTTON", true),
            key(2, "LEFTBUTTON", true),
            key(1, "LEFTBUTTON", true),
            key(3, "F1", false),
            key(99, "RIGHTBUTTON", false),
            key(1, "LEFTBUTTON", false),
            json!({"cmd": "control", "path": "skills.groupList", "sel": 2}),
            key(2, "RIGHTBUTTON", true),
            key(2, "LEFTBUTTON", true),
            key(1, "RIGHTBUTTON", false),
        ] {
            step(&mut d, r, &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// Gem names with tags (`:`) in the Skills tab's gem slots, and imbued
/// supports chosen by name, in the typed session as in the oracle
#[test]
fn skills_gem_tags_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let paths = [
        "skills.gemSlot1Level",
        "skills.gemSlot2Level",
        "skills.imbuedSupport",
        "skills.imbuedSupportClear",
    ];
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 7 == 4)
        .map(|(_, b)| b)
        .take(4)
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let check = |d: &mut Dispatcher, label: &str, out: &mut Vec<String>| {
            let views = json!({"cmd": "controls", "paths": paths}).to_string();
            let (t, tr) = (
                answer(d.request(&views), "typed"),
                answer(d.reference_request(&views), "oracle"),
            );
            diff(&t, &tr, &format!("{id} {label} controls"), out);
            compare_views(
                d,
                &["state", "skills", "outputs"],
                &format!("{id} {label}"),
                out,
            );
        };
        let step = |d: &mut Dispatcher, r: J, out: &mut Vec<String>| {
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            check(d, &r.to_string(), out);
        };
        let c = |path: &str, v: J| {
            let mut r = json!({"cmd": "control", "path": format!("skills.{path}")});
            for (k, x) in v.as_object().unwrap() {
                r[k] = x.clone();
            }
            r
        };
        let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
        let groups = skills["ok"]["groups"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let Some(k) = (0..groups.len())
            .filter(|&k| groups[k]["source"].is_null() && groups[k]["slot"].is_string())
            .max_by_key(|&k| groups[k]["gems"].as_array().map_or(0, Vec::len))
        else {
            continue;
        };
        for r in [
            c("groupList", json!({"sel": k + 1})),
            c("gemSlot1Name", json!({"text": "fire:melee"})),
            c("gemSlot1Name", json!({"text": ":aura"})),
            c("gemSlot2Name", json!({"text": "a:-support:aoe"})),
            c("gemSlot2Name", json!({"text": "cold:active:int"})),
            c("gemSlot2Name", json!({"text": ":"})),
            c("imbuedSupport", json!({"text": "added fire damage"})),
            c("imbuedSupport", json!({"text": "Added Cold"})),
            c("imbuedSupport", json!({"text": "Faster Attacks"})),
            c("groupList", json!({"sel": 1})),
            c("groupList", json!({"sel": k + 1})),
            c("imbuedSupportClear", json!({"click": true})),
            c("imbuedSupport", json!({"text": "Faster Attacks"})),
        ] {
            step(&mut d, r, &mut out);
        }
        compare_saves(&mut d, &id, &mut out);
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The build's Back, Save, Save As and Help >>: Back with unsaved changes
/// asks as the oracle does (its Cancel and Don't Save too);
/// what the oracle cannot do (save files, leave the build, read the
/// help file) answers in the typed session alone: Save gives the build's
/// XML and counts the changes as saved, Back without changes and Don't
/// Save report the build closed, Help >> shows the help's Loadouts section
#[test]
fn build_buttons_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let builds: Vec<(String, PathBuf)> = corpus().into_iter().take(2).collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let typed = |d: &mut Dispatcher, r: J| {
            let a = answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            a
        };
        let state =
            |d: &mut Dispatcher| answer(d.request(r#"{"cmd":"state"}"#), "state")["ok"].clone();
        let back = json!({"cmd": "control", "path": "build.back", "click": true});
        // Saved, nothing changed: the build closes
        typed(
            &mut d,
            json!({"cmd": "control", "path": "build.save", "click": true}),
        );
        let a = typed(&mut d, back.clone());
        assert_eq!(a["ok"]["closed"], json!(true), "{id}: {a}");
        // A change: Back asks, Cancel and Don't Save
        typed(
            &mut d,
            json!({"cmd": "control", "path": "build.characterLevel", "text": "90"}),
        );
        for (button, closed) in [("close", false), ("noSave", true)] {
            typed(&mut d, back.clone());
            compare_views(&mut d, &["state"], &format!("{id} back unsaved"), &mut out);
            let a = typed(&mut d, json!({"cmd": "popupButton", "name": button}));
            assert_eq!(
                a["ok"]["closed"].as_bool() == Some(true),
                closed,
                "{id} {button}: {a}"
            );
            compare_views(
                &mut d,
                &["state", "outputs"],
                &format!("{id} {button}"),
                &mut out,
            );
        }
        // Save from the popup and from the button: the build's XML, saved
        typed(&mut d, back.clone());
        let a = typed(&mut d, json!({"cmd": "popupButton", "name": "save"}));
        let saved = answer(d.request(r#"{"cmd":"saveXml"}"#), "save")["ok"]["xml"].clone();
        assert_eq!(a["ok"]["xml"], saved, "{id}: the popup's save");
        assert_eq!(a["ok"]["closed"], json!(true));
        assert_eq!(state(&mut d)["unsaved"], json!(false), "{id}: saved");
        typed(
            &mut d,
            json!({"cmd": "control", "path": "build.characterLevel", "text": "91"}),
        );
        for button in ["build.save", "build.saveAs"] {
            let a = typed(
                &mut d,
                json!({"cmd": "control", "path": button, "click": true}),
            );
            let saved = answer(d.request(r#"{"cmd":"saveXml"}"#), "save")["ok"]["xml"].clone();
            assert_eq!(a["ok"]["xml"], saved, "{id}: {button}");
            assert_eq!(
                state(&mut d)["unsaved"],
                json!(false),
                "{id}: {button} saved"
            );
        }
        // Help >>
        let loadouts = |d: &mut Dispatcher| {
            let r = json!({"cmd": "controls", "paths": ["build.buildLoadouts"]});
            answer(d.request(&r.to_string()), "controls")["ok"]["build.buildLoadouts"].clone()
        };
        let n = loadouts(&mut d)["list"].as_array().map_or(0, Vec::len);
        typed(
            &mut d,
            json!({"cmd": "control", "path": "build.buildLoadouts", "sel": n}),
        );
        let s = state(&mut d);
        assert_eq!(
            s["popups"][0]["title"],
            json!("Loadouts"),
            "{id}: {}",
            s["popups"]
        );
        assert!(
            s["popups"][0]["lines"]
                .as_array()
                .is_some_and(|l| l.len() > 3)
        );
        assert_eq!(loadouts(&mut d)["sel"], json!(1));
        typed(&mut d, json!({"cmd": "popupButton", "name": "close"}));
        assert_eq!(state(&mut d)["popups"], json!([]));
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The gem slots' quality tooltips (the gems' quality stats described,
/// `describeStats`) of every gem of a few builds, in the typed session as
/// in the oracle
#[test]
fn skills_quality_tooltips_match() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let mut count = 0;
    let builds: Vec<(String, PathBuf)> = corpus()
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 6 == 1)
        .map(|(_, b)| b)
        .take(8)
        .collect();
    for (id, path) in builds {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let skills = answer(d.request(r#"{"cmd":"skills"}"#), "skills");
        let groups = skills["ok"]["groups"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for (k, g) in groups.iter().enumerate() {
            if !g["source"].is_null() {
                continue;
            }
            let r = json!({"cmd": "control", "path": "skills.groupList", "sel": k + 1});
            answer(d.request(&r.to_string()), "typed");
            assert!(d.typed_active(), "{id} {r}: {:?}", d.typed_error);
            let n = g["gems"].as_array().map_or(0, Vec::len);
            for i in 1..=n {
                let r =
                    json!({"cmd": "controlTooltip", "path": format!("skills.gemSlot{i}Quality")});
                let (t, tr) = (
                    answer(d.request(&r.to_string()), "typed"),
                    answer(d.reference_request(&r.to_string()), "oracle"),
                );
                if let Some(e) = d.typed_error.take() {
                    out.push(format!("{id} group {} {r}: fell back: {e}", k + 1));
                }
                let (mut t, mut tr) = (t, tr);
                vaal_righteous_fire_effect(&mut t);
                vaal_righteous_fire_effect(&mut tr);
                diff(&t, &tr, &format!("{id} group {} {r}", k + 1), &mut out);
                count += 1;
            }
        }
    }
    eprintln!("{count} quality tooltips compared");
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// A Vaal Righteous Fire's tooltip with its second effect named as the
/// plain gem's: `data.gemForSkill` names whichever alternate Vaal
/// Righteous Fire `pairs(data.gems)` sets up last (see [`unordered`]), and
/// with it the effect the tooltip lists, `Righteous Fire` or
/// `Righteous Fire of Arcane Devotion`
fn vaal_righteous_fire_effect(v: &mut J) {
    let Some(lines) = v["ok"]["lines"].as_array_mut() else {
        return;
    };
    let text = |l: &J| l["text"].as_str().unwrap_or("").to_string();
    if !lines
        .iter()
        .any(|l| text(l).contains("Vaal Righteous Fire"))
    {
        return;
    }
    for l in lines.iter_mut() {
        let t = text(l);
        if t.ends_with("Righteous Fire of Arcane Devotion") && !t.contains("Vaal ") {
            l["text"] = J::String(t.replace("Righteous Fire of Arcane Devotion", "Righteous Fire"));
        }
    }
}

/// A Vaal transfigured gem with its second effect disabled (Vaal Cleave of
/// Rage without Cleave of Rage) as the main skill group, its second skill
/// chosen. Cleave of Rage's `gain_x_rage_on_attack_hit` maps to a
/// `GlobalEffect` mod in `data.skillStatMap`, which upstream copies into the
/// skill's stat map, setting `hasGlobalEffect`, only when a calculation
/// first looks the stat up: the first calculation of a process still has
/// Cleave of Rage (the main skill, with no hit on these weapons), every later
/// one does not. The typed engine has the flag from the load, as every
/// calculation after the first: the typed session differs from a fresh
/// oracle only on the load, and agrees after an edit and on a
/// load again.
#[test]
fn vaal_global_effect_matches_after_the_first_calculation() {
    let (_, path) = corpus()
        .into_iter()
        .find(|(id, _)| id == "3.13-generals-perforate-zerker")
        .unwrap();
    let xml = std::fs::read_to_string(path).unwrap();
    let load = |d: &mut Dispatcher, xml: &str| {
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "load: {:?}", d.typed_error);
    };
    // The variant, saved
    let mut d = Dispatcher::new(session(), data());
    load(&mut d, &xml);
    let g = answer(d.request(r#"{"cmd":"addSocketGroup"}"#), "add")["ok"]["index"]
        .as_u64()
        .unwrap();
    for r in [
        json!({"cmd": "setGem", "group": g, "gem": 1, "name": "Vaal Cleave of Rage"}),
        json!({"cmd": "control", "path": "skills.groupList", "sel": g}),
        json!({"cmd": "control", "path": "skills.gemSlot1EnableGlobal2", "state": false}),
        json!({"cmd": "setMainSocketGroup", "index": g}),
    ] {
        answer(d.request(&r.to_string()), "variant");
    }
    let saved = answer(d.request(r#"{"cmd":"saveXml"}"#), "save");
    let saved = saved["ok"]
        .as_str()
        .or(saved["ok"]["xml"].as_str())
        .unwrap()
        .to_string();
    let gem = saved.find("nameSpec=\"Vaal Cleave of Rage\"").unwrap();
    let start = saved[..gem].rfind("<Skill ").unwrap();
    let end = start + saved[start..].find('>').unwrap();
    // Its second skill, Cleave of Rage, chosen
    let mut tag = saved[start..end].to_string();
    for attr in ["mainActiveSkill=\"", "mainActiveSkillCalcs=\""] {
        let a = tag.find(attr).unwrap() + attr.len();
        let b = a + tag[a..].find('"').unwrap();
        tag.replace_range(a..b, "2");
    }
    let variant = format!("{}{tag}{}", &saved[..start], &saved[end..]);
    assert!(variant.contains("enableGlobal2=\"false\""), "{variant}");

    // A fresh oracle session: its first calculation still has Cleave of Rage
    let mut d = Dispatcher::new(session(), data());
    load(&mut d, &variant);
    let mut first = Vec::new();
    compare_views(&mut d, &["outputs"], "load", &mut first);
    assert!(
        !first.is_empty(),
        "upstream's first calculation no longer differs: hasGlobalEffect may be set at load now"
    );
    let mut out = Vec::new();
    answer(
        d.request(r#"{"cmd":"setGem","group":3,"gem":1,"level":19}"#),
        "edit",
    );
    compare_views(&mut d, &["state", "skills", "outputs"], "edit", &mut out);
    load(&mut d, &variant);
    compare_views(
        &mut d,
        &["state", "skills", "outputs"],
        "load again",
        &mut out,
    );
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// Upstream's input goes to the front popup alone (`main:OnFrame`): a tab
/// control behind a popup, the class change popup or the item sets', is the
/// same error in both sessions and changes nothing
#[test]
fn tab_controls_behind_a_popup_fail() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let mut class_popups = 0;
    for (id, path) in corpus().into_iter().take(4) {
        let xml = std::fs::read_to_string(path).unwrap();
        answer(
            d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
            "load",
        );
        assert!(d.typed_active(), "{id} load: {:?}", d.typed_error);
        let popups = |d: &mut Dispatcher| {
            answer(d.request(r#"{"cmd":"state"}"#), "state")["ok"]["popups"]
                .as_array()
                .map_or(0, Vec::len)
        };
        let mut openers = vec![json!({"cmd": "control", "path": "items.setManage", "click": true})];
        for sel in 1..=7 {
            openers.push(json!({"cmd": "control", "path": "build.classDrop", "sel": sel}));
        }
        for opener in openers {
            answer(d.request(&opener.to_string()), "open");
            assert!(d.typed_active(), "{id} {opener}: {:?}", d.typed_error);
            if popups(&mut d) == 0 {
                continue;
            }
            if opener["path"] == "build.classDrop" {
                class_popups += 1;
            }
            compare_views(&mut d, &["state"], &format!("{id} {opener}"), &mut out);
            for r in [
                json!({"cmd": "control", "path": "items.setManage", "click": true}),
                json!({"cmd": "control", "path": "build.classDrop", "sel": 1}),
                json!({"cmd": "control", "path": "tree.specConvert", "click": true}),
                json!({"cmd": "control", "path": "configTab.setManage", "click": true}),
                json!({"cmd": "control", "path": "items.itemList", "sel": 1, "dragTo": "items.sharedItemList"}),
            ] {
                let label = format!("{id} {opener} then {r}");
                let t = answer(d.request(&r.to_string()), "typed");
                assert!(d.typed_active(), "{label}: {:?}", d.typed_error);
                let e = format!("control {} is behind a popup", r["path"].as_str().unwrap());
                assert_eq!(t, json!({ "error": e }), "{label}");
                let tr = answer(d.reference_request(&r.to_string()), "oracle");
                diff(&t, &tr, &label, &mut out);
                compare_views(&mut d, &["state", "items"], &label, &mut out);
            }
            answer(d.request(r#"{"cmd":"closePopup"}"#), "close");
            assert_eq!(popups(&mut d), 0, "{id} {opener}");
        }
    }
    assert!(class_popups > 0, "no class change popup opened");
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The scenarios of `tests/parity.txt`, each on a typed session and an
/// oracle of its own which get every request, failing ones too
#[test]
fn parity_scenarios_match() {
    let text = include_str!("parity.txt");
    let mut builds = std::collections::HashMap::new();
    let mut scenarios: Vec<(&str, Vec<J>)> = Vec::new();
    for l in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
    {
        if let Some(b) = l.strip_prefix("= ") {
            let (name, xml) = b.split_at(b.find('"').unwrap());
            let xml: String = serde_json::from_str(xml).unwrap();
            builds.insert(name.trim(), xml);
        } else if let Some(name) = l.strip_prefix("# ") {
            scenarios.push((name, Vec::new()));
        } else {
            let mut r: J = serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}"));
            if r["cmd"] == "loadXml" {
                let name = r["xml"].as_str().unwrap();
                r["xml"] = J::from(builds.get(name).cloned().unwrap_or_else(|| {
                    let p = root().join(format!("corpus/generated/{name}.xml"));
                    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{name}: {e}"))
                }));
            }
            scenarios.last_mut().unwrap().1.push(r);
        }
    }
    let filter = std::env::var("PARITY_FILTER").unwrap_or_default();
    scenarios.retain(|(n, _)| n.contains(&filter));
    let data = data();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let run = || {
        let mut out = Vec::new();
        while let Some((name, requests)) =
            scenarios.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        {
            let (mut typed, oracle) = (session::Dispatcher::typed(data), session());
            answer(typed.request(r#"{"cmd":"newBuild"}"#), "new build");
            for (i, r) in requests.iter().enumerate() {
                let text = r.to_string();
                let mut t = answer(typed.request(&text), "typed");
                let o = answer(oracle.request(&text), "oracle");
                // The typed session's own errors start with the command
                let own = t["error"].as_str().and_then(|e| {
                    let e = e.strip_prefix(r["cmd"].as_str()?)?.strip_prefix(": ")?;
                    Some(e.trim_end_matches(" with this input").to_string())
                });
                if let Some(e) = own {
                    t["error"] = J::from(match e.as_str() {
                        "no item in the editor" => "attempt to index a nil value",
                        e => e,
                    });
                }
                // Upstream shows some in an error popup around the text
                if let (Some(e), Some(u)) = (t["error"].as_str(), o["error"].as_str())
                    && u.contains(&format!(": {e}\n^8v"))
                {
                    continue;
                }
                diff(
                    &t,
                    &o,
                    &format!("{name}, {}: {}", i + 1, truncate(&text)),
                    &mut out,
                );
            }
        }
        out
    };
    let out: Vec<String> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..3).map(|_| s.spawn(run)).collect();
        threads
            .into_iter()
            .flat_map(|t| t.join().unwrap())
            .collect()
    });
    assert!(
        out.is_empty(),
        "{} differences:\n{}",
        out.len(),
        out.join("\n")
    );
}

/// The `ok` of a request a typed session alone answers
fn ask(s: &mut session::Dispatcher, r: J) -> J {
    let v = answer(s.request(&r.to_string()), "typed");
    assert!(v.get("error").is_none(), "{r}: {v}");
    v["ok"].clone()
}

/// The loadouts the drop-down lists, and the one chosen
fn loadouts(s: &mut session::Dispatcher) -> (Vec<String>, Option<String>) {
    let r = json!({"cmd": "controls", "paths": ["build.buildLoadouts"]});
    let c = ask(s, r)["build.buildLoadouts"].clone();
    let list: Vec<String> = serde_json::from_value(c["list"].clone()).unwrap();
    let names = list[1..list.len() - 4].to_vec();
    let sel = c["sel"].as_u64().unwrap() as usize;
    let chosen = sel.checked_sub(2).and_then(|i| names.get(i)).cloned();
    (names, chosen)
}

fn choose_loadout(s: &mut session::Dispatcher, name: &str) {
    let i = loadouts(s).0.iter().position(|n| n == name).unwrap();
    ask(
        s,
        json!({"cmd": "control", "path": "build.buildLoadouts", "sel": i + 2}),
    );
    assert_eq!(loadouts(s).1.as_deref(), Some(name));
}

/// What a loadout is: its tree, items worn, gems, options and stats
fn loadout_views(s: &mut session::Dispatcher) -> Vec<J> {
    let items = ask(s, json!({"cmd": "items"}));
    let mut views = vec![items["slots"].clone()];
    for cmd in ["treeState", "skills", "config", "outputs"] {
        views.push(ask(s, json!({ "cmd": cmd })));
    }
    // The sets' lists and ids are the build's
    for v in &mut views {
        if let J::Object(o) = v {
            o.retain(|k, _| {
                !k.ends_with("Sets") && !(k.starts_with("active") && k.ends_with("Set"))
            });
        }
    }
    views
}

/// The build saved opens in upstream with these loadouts, each as in the
/// typed engine
fn opens_in_upstream(
    d: &mut Dispatcher,
    s: &mut session::Dispatcher,
    names: &[&str],
    label: &str,
    out: &mut Vec<String>,
) {
    let xml = ask(s, json!({"cmd": "saveXml"}))["xml"].clone();
    answer(
        d.request(&json!({"cmd": "loadXml", "xml": xml}).to_string()),
        "load",
    );
    assert!(d.typed_active(), "{label} load: {:?}", d.typed_error);
    let r = json!({"cmd": "controls", "paths": ["build.buildLoadouts"]}).to_string();
    for (i, name) in names.iter().enumerate() {
        let tr = answer(d.reference_request(&r), "oracle");
        let list = &tr["ok"]["build.buildLoadouts"]["list"];
        assert_eq!(list.as_array().unwrap().len(), names.len() + 5, "{list}");
        assert_eq!(list[i + 1], json!(name), "{label}");
        let r = json!({"cmd": "control", "path": "build.buildLoadouts", "sel": i + 2});
        answer(d.request(&r.to_string()), "typed");
        compare_views(
            d,
            &["state", "treeSpecs", "treeState", "skills", "outputs"],
            &format!("{label} {name}"),
            out,
        );
    }
}

fn corpus_build(id: &str) -> String {
    std::fs::read_to_string(root().join(format!("corpus/generated/{id}.xml"))).unwrap()
}

/// Two loadouts' views are the same
fn same(now: &[J], was: &[J], what: &str, id: &str) {
    let mut out = Vec::new();
    diff(&json!(now), &json!(was), "", &mut out);
    let n = out.len();
    out.truncate(5);
    assert!(
        out.is_empty(),
        "{id}: {what}: {n} differ\n{}",
        out.join("\n")
    );
}

/// Duplicate Loadout, ours: the copy has everything the open loadout has,
/// the other loadouts stay listed and as they were, and upstream opens it
#[test]
fn loadouts_are_duplicated() {
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let duplicate = json!({"cmd": "control", "path": "build.duplicateLoadout", "click": true});
    let popup = |s: &mut session::Dispatcher| ask(s, json!({"cmd": "state"}))["popups"][0].clone();
    let can_save = |p: &J| p["buttons"][1]["enabled"].clone();
    let name = |t: &str| json!({"cmd": "control", "path": "popup.edit", "text": t});
    let save = || json!({"cmd": "popupButton", "name": "save"});
    // A build with jewels and one with a bloodline
    for id in ["gen-0001", "gen-0020"] {
        let mut s = session::Dispatcher::typed(data);
        ask(&mut s, json!({"cmd": "loadXml", "xml": corpus_build(id)}));
        let was = loadout_views(&mut s);
        ask(&mut s, duplicate.clone());
        let p = popup(&mut s);
        assert_eq!(p["title"], "Duplicate Loadout");
        assert_eq!(p["controls"][0]["text"], "Default copy");
        assert_eq!(
            p["lines"],
            json!(["Copies the tree, gear, gems, config of 'Default'."])
        );
        for bad in ["Default", " ", "", "Boss {1}"] {
            ask(&mut s, name(bad));
            assert_eq!(can_save(&popup(&mut s)), false, "{bad}");
        }
        ask(&mut s, name("Mapping"));
        assert_eq!(can_save(&popup(&mut s)), true);
        ask(&mut s, save());
        let now = (
            vec!["Default".into(), "Mapping".into()],
            Some("Mapping".into()),
        );
        assert_eq!(loadouts(&mut s), now);
        same(&loadout_views(&mut s), &was, "the copy", id);
        // A change to the copy, whose tree has undo states of its own
        let items = ask(&mut s, json!({"cmd": "items"}));
        let worn = (items["slots"].as_array().unwrap().iter())
            .find(|s| s["item"].as_f64().is_some_and(|i| i > 0.0));
        let slot = worn.unwrap_or_else(|| panic!("{items}"))["name"].clone();
        ask(&mut s, json!({"cmd": "equipItem", "slot": slot, "id": 0}));
        ask(&mut s, json!({"cmd": "resetTree"}));
        ask(&mut s, json!({"cmd": "undo"}));
        same(&loadout_views(&mut s)[1..2], &was[1..2], "undone", id);
        choose_loadout(&mut s, "Default");
        same(&loadout_views(&mut s), &was, "the original", id);
        opens_in_upstream(&mut d, &mut s, &["Default", "Mapping"], id, &mut out);
        // With one config set for both, a third one shares it too
        for r in [
            json!({"cmd": "control", "path": "configTab.setManage", "click": true}),
            json!({"cmd": "control", "path": "popup.1", "sel": 2, "click": true}),
            json!({"cmd": "control", "path": "popup.1.delete", "click": true}),
            json!({"cmd": "popupButton", "name": "confirm"}),
            json!({"cmd": "closePopup"}),
            duplicate.clone(),
        ] {
            ask(&mut s, r);
        }
        let lines = popup(&mut s)["lines"].to_string();
        assert!(
            lines.contains("All loadouts use the only config set"),
            "{lines}"
        );
        ask(&mut s, name("Bossing"));
        ask(&mut s, save());
        let names = ["Default", "Mapping", "Bossing"];
        assert_eq!(loadouts(&mut s).0, names);
        same(&loadout_views(&mut s), &was, "the second copy", id);
        opens_in_upstream(&mut d, &mut s, &names, &format!("{id} shared"), &mut out);
        // Loadouts by link ids, of which only the gems are one set
        let xml = ask(&mut s, json!({"cmd": "saveXml"}))["xml"].clone();
        let xml = (xml.as_str().unwrap())
            .replace("title=\"Mapping\"", "title=\"Mapping {1}\"")
            .replace("title=\"Bossing\"", "title=\"Bossing {2}\"");
        ask(&mut s, json!({"cmd": "loadXml", "xml": xml}));
        choose_loadout(&mut s, "Bossing {2}");
        ask(&mut s, duplicate.clone());
        assert_eq!(popup(&mut s)["controls"][0]["text"], "Bossing copy");
        ask(&mut s, save());
        let names = ["Default", "Bossing copy", "Mapping {1}", "Bossing {2}"];
        assert_eq!(loadouts(&mut s).0, names);
        same(&loadout_views(&mut s), &was, "the copy of a linked one", id);
        opens_in_upstream(&mut d, &mut s, &names, &format!("{id} linked"), &mut out);
    }
    // One tree of its own name beside sets without: the sets take the name.
    // An older tree is listed with its version, which its sets then have
    let mut s = session::Dispatcher::typed(data);
    ask(&mut s, json!({"cmd": "newBuild"}));
    let xml = ask(&mut s, json!({"cmd": "saveXml"}))["xml"].clone();
    let xml = xml.as_str().unwrap();
    let at = xml.find("treeVersion=\"").unwrap() + "treeVersion=\"".len();
    let old = format!(
        "{}3_25\" title=\"Old{}",
        &xml[..at],
        &xml[xml[at..].find('"').unwrap() + at..]
    );
    ask(&mut s, json!({"cmd": "loadXml", "xml": old}));
    choose_loadout(&mut s, "[3.25] Old");
    ask(&mut s, duplicate);
    let lines = popup(&mut s)["lines"].to_string();
    assert!(lines.contains("will be named '[3.25] Old'"), "{lines}");
    ask(&mut s, save());
    let names = ["[3.25] Old", "[3.25] Old copy"];
    assert_eq!(loadouts(&mut s).0, names);
    opens_in_upstream(&mut d, &mut s, &names, "older tree", &mut out);
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// Comparing with another loadout, ours: the views are those upstream's
/// Compare tab shows of the build saved with that loadout open, and follow
/// the edits of the build
#[test]
fn loadouts_are_compared() {
    let data = data();
    let oracle = session();
    let mut out = Vec::new();
    for id in ["gen-0001", "gen-0013"] {
        let s = &mut session::Dispatcher::typed(data);
        ask(s, json!({"cmd": "loadXml", "xml": corpus_build(id)}));
        let duplicate = json!({"cmd": "control", "path": "build.duplicateLoadout", "click": true});
        ask(s, duplicate);
        ask(
            s,
            json!({"cmd": "control", "path": "popup.edit", "text": "Mapping"}),
        );
        ask(s, json!({"cmd": "popupButton", "name": "save"}));
        // Of its own: another main skill's groups, an item less, options
        ask(s, json!({"cmd": "removeSocketGroup", "index": 2}));
        ask(
            s,
            json!({"cmd": "equipItem", "slot": "Body Armour", "id": 0}),
        );
        ask(
            s,
            json!({"cmd": "control", "path": "config.enemyIsBoss", "sel": 1}),
        );
        choose_loadout(s, "Default");
        let was = loadout_views(s);
        ask(s, json!({"cmd": "compareLoadout", "name": "Mapping"}));
        let views = |s: &mut session::Dispatcher, label: &str, out: &mut Vec<String>| {
            // The same comparison upstream makes: both files saved from the
            // build, one with each loadout open
            let saved =
                |s: &mut session::Dispatcher| ask(s, json!({"cmd": "saveXml"}))["xml"].clone();
            let mine = saved(s);
            let own = loadouts(s).1.unwrap();
            let mut copy = session::Dispatcher::typed(data);
            ask(&mut copy, json!({"cmd": "loadXml", "xml": mine}));
            choose_loadout(&mut copy, "Mapping");
            let theirs = saved(&mut copy);
            for r in [
                json!({"cmd": "loadXml", "xml": mine}),
                json!({"cmd": "compareImport", "xml": theirs, "label": "Loadout: Mapping"}),
            ] {
                let tr = answer(oracle.request(&r.to_string()), "oracle");
                assert!(tr.get("error").is_none(), "{label}: {tr}");
            }
            for r in [
                json!({"cmd": "compareSummary"}),
                json!({"cmd": "compareSkills"}),
                json!({"cmd": "compareItems"}),
                json!({"cmd": "compareConfig"}),
                json!({"cmd": "compareCalcs", "onlyDifferences": true}),
                json!({"cmd": "treeState", "compare": true}),
            ] {
                let typed = answer(s.request(&r.to_string()), "typed");
                assert!(typed.get("error").is_none(), "{id} {label} {r}: {typed}");
                let tr = answer(oracle.request(&r.to_string()), "oracle");
                diff(&typed, &tr, &format!("{id} {label} {r}"), out);
            }
            let c = ask(s, json!({"cmd": "compare"}));
            assert_eq!(c["loadout"], json!({"mine": own, "theirs": "Mapping"}));
            assert_eq!(c["builds"], json!(["Loadout: Mapping"]));
            assert!(c["controls"].get("compare.compareItemSetSelect").is_none());
        };
        views(s, "compared", &mut out);
        same(&loadout_views(s), &was, "comparing changes nothing", id);
        // The loadout changed elsewhere, then the build's level
        choose_loadout(s, "Mapping");
        ask(s, json!({"cmd": "equipItem", "slot": "Helmet", "id": 0}));
        choose_loadout(s, "Default");
        ask(
            s,
            json!({"cmd": "control", "path": "build.characterLevel", "text": "70"}),
        );
        views(s, "edited", &mut out);
        // Its skill selectors stay as chosen
        let main = |s: &mut session::Dispatcher| {
            ask(s, json!({"cmd": "compare"}))["controls"]["compare.cmpSocketGroup"]["sel"].clone()
        };
        let pick = |i: u32| json!({"cmd": "control", "path": "compare.cmpSocketGroup", "sel": i});
        for i in [2, 1, 2] {
            ask(s, pick(i));
        }
        assert_eq!(main(s), 2);
        ask(
            s,
            json!({"cmd": "control", "path": "build.characterLevel", "text": "71"}),
        );
        assert_eq!(main(s), 2, "{id}");
        // Changing it here is refused
        for r in [
            json!({"cmd": "control", "path": "compare.cfg_c_enemyIsBoss", "sel": 2}),
            json!({"cmd": "control", "path": "compare.compareSpecSelect", "sel": 1}),
            json!({"cmd": "clickNode", "id": 1, "compare": true}),
        ] {
            let v = answer(s.request(&r.to_string()), "typed");
            let e = v["error"].as_str().unwrap_or_default();
            assert!(e.contains("switch to the loadout 'Mapping'"), "{r}: {v}");
        }
        // Its item is worn here as the same one
        let items = |s: &mut session::Dispatcher| {
            let i = ask(s, json!({"cmd": "items"}));
            i["items"].as_array().unwrap().len()
        };
        let n = items(s);
        ask(s, json!({"cmd": "equipItem", "slot": "Boots", "id": 0}));
        ask(
            s,
            json!({"cmd": "compareCopyItem", "slot": "Boots", "use": true}),
        );
        assert_eq!(items(s), n);
        same(&loadout_views(s)[..1], &was[..1], "the boots back on", id);
        // Compared once; gone with its name
        ask(s, json!({"cmd": "compareLoadout", "name": "Mapping"}));
        assert_eq!(
            ask(s, json!({"cmd": "compare"}))["builds"],
            json!(["Loadout: Mapping"])
        );
        let xml = ask(s, json!({"cmd": "saveXml"}))["xml"].clone();
        let xml = xml.as_str().unwrap().replace("\"Mapping\"", "\"Bossing\"");
        ask(
            s,
            json!({"cmd": "loadXml", "xml": xml, "keepCompare": true}),
        );
        assert_eq!(ask(s, json!({"cmd": "compare"}))["builds"], json!([]));
        let r = json!({"cmd": "compareLoadout", "name": "Mapping"}).to_string();
        let v = answer(s.request(&r), "typed");
        assert!(
            v["error"].as_str().unwrap().contains("no loadout Mapping"),
            "{v}"
        );
    }
    assert!(
        out.is_empty(),
        "{} differ\n{}",
        out.len(),
        out[..out.len().min(40)].join("\n")
    );
}

/// The open tree, item, skill and config set as the build's file has them,
/// without their titles and ids
fn open_parts(s: &mut session::Dispatcher) -> [String; 4] {
    let xml = ask(s, json!({"cmd": "saveXml"}))["xml"].clone();
    let xml = xml.as_str().unwrap();
    let attr = |text: &str, name: &str| {
        let at = text.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(text[at..at + text[at..].find('"')?].to_string())
    };
    [
        ("Spec", "activeSpec"),
        ("ItemSet", "activeItemSet"),
        ("SkillSet", "activeSkillSet"),
        ("ConfigSet", "activeConfigSet"),
    ]
    .map(|(tag, active)| {
        let active = attr(xml, active).unwrap_or_else(|| panic!("no {active}"));
        let start = format!("<{tag} ");
        let blocks = xml.split(&start).skip(1).enumerate();
        let mut open = blocks.filter_map(|(i, b)| {
            let (head, body) = b.split_once('>')?;
            let head = format!(" {head}");
            let id = attr(&head, "id").unwrap_or_else(|| (i + 1).to_string());
            let mut kept = head.clone();
            for a in ["title", "id"] {
                if let Some(v) = attr(&head, a) {
                    kept = kept.replace(&format!(" {a}=\"{v}\""), "");
                }
            }
            let end = match kept.ends_with('/') {
                true => 0,
                false => body.find(&format!("</{tag}>"))?,
            };
            // An item set lists the sockets of the tree open with it too, and
            // a skill set the groups the items and nodes grant
            let mut granted = false;
            let lines = body[..end].lines().filter(|l| {
                granted |= l.contains(" source=\"Item:") || l.contains(" source=\"Tree:");
                let own = !granted && !l.contains("<SocketIdURL ");
                granted &= !(l.contains("</Skill>") || l.ends_with("/>") && l.contains("<Skill "));
                own
            });
            (id == active).then(|| format!("{kept}>{}", lines.collect::<Vec<_>>().join("\n")))
        });
        open.next().unwrap_or_else(|| panic!("no {tag} {active}"))
    })
}

/// Two loadouts' parts are the same, or the lines where they first differ
fn same_parts(now: &[String; 4], want: &[String; 4], what: &str) {
    for (i, (a, b)) in now.iter().zip(want).enumerate() {
        let mut lines = a.lines().zip(b.lines()).filter(|(x, y)| x != y);
        assert!(a == b, "{what}, part {i}: {:?}", lines.next());
    }
}

/// Bringing a part of another loadout over, ours: the open loadout has that
/// part and nothing else changed, no other loadout did either, one undo
/// takes it back, and upstream opens the build
#[test]
fn loadout_parts_are_brought_over() {
    const PARTS: [&str; 4] = ["tree", "gear", "gems", "config"];
    let data = data();
    let mut d = Dispatcher::new(session(), data);
    let mut out = Vec::new();
    let bring = |from: &str, part: &str| json!({"cmd": "bringOver", "from": from, "part": part});
    for id in ["gen-0001", "gen-0020"] {
        let s = &mut session::Dispatcher::typed(data);
        ask(s, json!({"cmd": "loadXml", "xml": corpus_build(id)}));
        for name in ["Mapping", "Bossing"] {
            let r = json!({"cmd": "control", "path": "build.duplicateLoadout", "click": true});
            ask(s, r);
            ask(
                s,
                json!({"cmd": "control", "path": "popup.edit", "text": name}),
            );
            ask(s, json!({"cmd": "popupButton", "name": "save"}));
        }
        // Bossing is different in every part
        ask(s, json!({"cmd": "resetTree"}));
        for slot in ["Boots", "Helmet", "Body Armour", "Weapon 1"] {
            ask(s, json!({"cmd": "equipItem", "slot": slot, "id": 0}));
        }
        ask(s, json!({"cmd": "addSocketGroup", "label": "Added"}));
        ask(
            s,
            json!({"cmd": "control", "path": "config.enemyIsBoss", "sel": 1}),
        );
        let bossing = open_parts(s);
        choose_loadout(s, "Mapping");
        let (mapping, views) = (open_parts(s), loadout_views(s));
        for (i, part) in PARTS.iter().enumerate() {
            assert_ne!(mapping[i], bossing[i], "{id}: {part}");
        }
        let plan = ask(s, json!({"cmd": "bringOverPlan", "from": "Bossing"}));
        assert_eq!(plan["to"], "Mapping");
        for (i, part) in PARTS.iter().enumerate() {
            let p = &plan["parts"][i];
            assert_eq!((&p["part"], &p["can"]), (&json!(part), &json!(true)), "{p}");
            assert_eq!(p["notes"][0], "Replaces 'Mapping'.");
            ask(s, bring("Bossing", part));
            let mut now = mapping.clone();
            now[i] = bossing[i].clone();
            same_parts(&open_parts(s), &now, &format!("{id}: {part}"));
            for (name, parts) in [("Default", &mapping), ("Bossing", &bossing)] {
                choose_loadout(s, name);
                same_parts(&open_parts(s), parts, &format!("{id}: {name} after {part}"));
            }
            choose_loadout(s, "Mapping");
            ask(s, bring("Default", part));
            same_parts(&open_parts(s), &mapping, &format!("{id}: {part} and back"));
            // One step each, until another edit
            ask(s, json!({"cmd": "undo"}));
            same_parts(&open_parts(s), &now, &format!("{id}: {part} undone"));
            ask(s, bring("Default", part));
        }
        ask(s, bring("Bossing", "gear"));
        ask(s, bring("Bossing", "gems"));
        ask(s, json!({"cmd": "undo"}));
        ask(s, json!({"cmd": "undo"}));
        same(&loadout_views(s), &views, "two undone", id);
        for part in PARTS {
            ask(s, bring("Bossing", part));
        }
        let now = loadout_views(s);
        same_parts(&open_parts(s), &bossing, id);
        choose_loadout(s, "Bossing");
        same(&loadout_views(s), &now, "all brought over", id);
        let names = ["Default", "Mapping", "Bossing"];
        opens_in_upstream(&mut d, s, &names, id, &mut out);

        // Two loadouts of the same sets, by their link ids: the other keeps
        // them
        choose_loadout(s, "Mapping");
        for part in PARTS {
            ask(s, bring("Default", part));
        }
        let xml = ask(s, json!({"cmd": "saveXml"}))["xml"].clone();
        let xml = (xml.as_str().unwrap())
            .replace("title=\"Mapping\"", "title=\"Boss {1,2}\"")
            .replace("title=\"Bossing\"", "title=\"Map {3}\"");
        let names = ["Default", "Boss {1}", "Boss {2}", "Map {3}"];
        for part in PARTS {
            ask(s, json!({"cmd": "loadXml", "xml": xml}));
            assert_eq!(loadouts(s).0, names);
            // As loaded, which fills in what the file had as nil
            let [mapping, bossing] = ["Boss {2}", "Map {3}"].map(|n| {
                choose_loadout(s, n);
                open_parts(s)
            });
            choose_loadout(s, "Boss {1}");
            let plan = ask(s, json!({"cmd": "bringOverPlan", "from": "Boss {2}"}));
            assert!((plan["parts"].as_array().unwrap().iter()).all(|p| p["can"] == false));
            let r = answer(s.request(&bring("Boss {2}", part).to_string()), "typed");
            assert!(
                r["error"].as_str().unwrap().contains("use the same one"),
                "{r}"
            );
            let plan = ask(s, json!({"cmd": "bringOverPlan", "from": "Map {3}"}));
            assert_eq!(
                plan["parts"][0]["notes"][0],
                "Boss {2} uses 'Boss {1,2}' too and will keep it, as 'Boss {2}'. 'Boss {1}' gets its own, 'Boss {1}'."
            );
            ask(s, bring("Map {3}", part));
            let i = PARTS.iter().position(|p| *p == part).unwrap();
            let mut one = mapping.clone();
            one[i] = bossing[i].clone();
            let mut listed = loadouts(s).0;
            listed.sort();
            let mut all = names.to_vec();
            all.sort();
            assert_eq!(listed, all, "{id}: {part}");
            for (name, parts) in [
                ("Boss {1}", &one),
                ("Boss {2}", &mapping),
                ("Map {3}", &bossing),
                ("Default", &mapping),
            ] {
                choose_loadout(s, name);
                same_parts(
                    &open_parts(s),
                    parts,
                    &format!("{id}: {name} after linked {part}"),
                );
            }
            let listed = loadouts(s).0;
            let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
            let label = format!("{id} linked {part}");
            opens_in_upstream(&mut d, s, &listed, &label, &mut out);
        }
    }
    assert!(out.is_empty(), "{}", out.join("\n"));
}
