//! Corpus builds mutated to reach parts of the calculations the corpus
//! does not: each trigger configuration of `CalcTriggers.lua`
//! (`configTable`), by the gems and uniques its keys name.

use crate::oracle::{J, parse};
use crate::typed_build::TypedData;
use crate::{corpus_builds, gem_variants, root, skill_variants, upstream_src, with_group};
use engine::skill_data::{Gem, GrantedEffect};
use std::sync::Arc;

/// A generated corpus build as a template: its id, XML and main gem
struct Template {
    id: String,
    xml: String,
    gem: Arc<Gem>,
}

/// A gem as a build's `<Gem>` element
pub fn gem_xml(gem: &Gem, attrs: &str) -> String {
    format!(
        "<Gem count=\"1\" enableGlobal1=\"true\" enableGlobal2=\"true\" enabled=\"true\" gemId=\"{}\" level=\"{}\" nameSpec=\"{}\" quality=\"20\" skillId=\"{}\" variantId=\"{}\" {attrs}/>",
        gem.game_id, gem.natural_max_level, gem.name, gem.id, gem.variant_id
    )
}

/// The first generated corpus build of each kind of main skill: melee,
/// bow, wand and spell
fn templates(data: &TypedData) -> Vec<Template> {
    let mut kinds: Vec<(&str, Template)> = Vec::new();
    for (id, xml) in corpus_builds() {
        if !id.starts_with("gen-") {
            continue;
        }
        let Some(gem) = crate::main_skill_id(&xml)
            .and_then(|s| data.skills.gem_for_skill(&s))
            .cloned()
        else {
            continue;
        };
        let ge = &gem.granted_effect;
        let kind = match &ge.weapon_types {
            Some(w) if w.iter().any(|t| t == "Bow") => "bow",
            Some(w) if w.iter().any(|t| t == "Wand") => "wand",
            Some(w) if w.iter().any(|t| t.starts_with("One Handed")) => "melee",
            None if ge.base_flags.iter().any(|f| f == "spell") && ge.minion_list.is_none() => {
                "spell"
            }
            _ => continue,
        };
        if !kinds.iter().any(|(k, _)| *k == kind) {
            kinds.push((kind, Template { id, xml, gem }));
        }
    }
    kinds.into_iter().map(|(_, t)| t).collect()
}

/// The lower case names a trigger configuration can be found by
fn trigger_key(ge: &GrantedEffect) -> Option<String> {
    let name = ge.name.to_lowercase();
    let name = name.strip_prefix("awakened ").unwrap_or(&name).to_string();
    let keys = engine::calc_offence::TRIGGER_CONFIGS;
    [ge.id.clone(), name]
        .into_iter()
        .find(|k| keys.contains(&k.as_str()))
}

/// The number of active skills a socket group of these gems has
fn active_count(gems: &[&Gem]) -> usize {
    gems.iter()
        .map(|g| {
            usize::from(!g.granted_effect.support)
                + usize::from(
                    g.secondary_granted_effect
                        .as_ref()
                        .is_some_and(|s| !s.support),
                )
        })
        .sum()
}

/// A build with an item added and equipped in `slot` of its active item
/// set; the item's id
fn with_item(xml: &str, text: &str, slot: &str) -> Option<(String, u32)> {
    let id = engine::pat::gmatch(xml, "<Item id=\"(%d+)\"")
        .iter()
        .filter_map(|c| c[0].parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let at = xml.find("<ItemSet ")?;
    let item = format!(
        "<Item id=\"{id}\">\nRarity: UNIQUE\n{}\n</Item>\n",
        text.trim()
    );
    let mut v = format!("{}{item}{}", &xml[..at], &xml[at..]);
    let set_start = v.find("<ItemSet ")?;
    let set_end = set_start + v[set_start..].find("</ItemSet>")?;
    let tag = format!("name=\"{slot}\"/>");
    let slot_at = set_start + v[set_start..set_end].find(&tag)?;
    let line_start = v[..slot_at].rfind("<Slot ")?;
    v.replace_range(
        line_start..slot_at + tag.len(),
        &format!("<Slot itemId=\"{id}\" itemPbURL=\"\" {tag}"),
    );
    Some((v, id))
}

/// Upstream's unique items (`Data/Uniques/*.lua`): each one's text
pub fn uniques() -> Vec<String> {
    let mut out = Vec::new();
    let dir = upstream_src().join("Data/Uniques");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "lua"))
        .collect();
    files.sort();
    for f in files {
        let text = std::fs::read_to_string(f).unwrap();
        let mut rest = text.as_str();
        while let Some(s) = rest.find("[[") {
            let Some(e) = rest[s..].find("]]") else { break };
            out.push(rest[s + 2..s + e].trim().to_string());
            rest = &rest[s + e + 2..];
        }
    }
    out
}

/// Every trigger configuration's gem as the main skill: a support with a
/// spell, hex, mark or warcry it can support, an active skill by itself,
/// each next to the main skill of a melee, bow, wand and spell build; and
/// every unique a configuration names or that triggers skills, equipped in
/// a build, with each socket group it grants and a spell socketed in its
/// slot as the main skill. Ids `trig-<gem or item>-<skill>-<template>`
pub fn trigger_variants(data: &mut TypedData) -> Vec<(String, String)> {
    let templates = templates(data);
    let by_name = |n: &str| data.skills.gems().iter().find(|g| g.name == n).cloned();
    let candidates: Vec<Arc<Gem>> = ["Fireball", "Frostbite", "Sniper's Mark", "Intimidating Cry"]
        .iter()
        .filter_map(|n| by_name(n))
        .collect();
    let cyclone = by_name("Cyclone");
    let mut out = Vec::new();
    for gem in data.skills.gems() {
        if gem.name.contains("Unknown") {
            continue;
        }
        let ge = &gem.granted_effect;
        let key = trigger_key(ge).or_else(|| {
            gem.secondary_granted_effect
                .as_deref()
                .and_then(trigger_key)
        });
        if key.is_none() {
            continue;
        }
        let mut groups: Vec<Vec<Arc<Gem>>> = Vec::new();
        if ge.support {
            for c in &candidates {
                let types = &c.granted_effect.skill_types;
                let m = |check: &[i64]| {
                    engine::calc_skills::type_expression_matches(check, types, None, &data.skills)
                };
                if (ge.require_skill_types.is_empty() || m(&ge.require_skill_types))
                    && !m(&ge.exclude_skill_types)
                {
                    let mut g = vec![gem.clone(), c.clone()];
                    if ge.name == "Cast while Channelling" {
                        g.extend(cyclone.clone());
                    }
                    groups.push(g);
                }
            }
            if groups.is_empty() {
                groups.push(vec![gem.clone()]);
            }
        } else {
            groups.push(vec![gem.clone()]);
        }
        for t in &templates {
            for g in &groups {
                let mut gems: Vec<&Gem> = vec![&t.gem];
                gems.extend(g.iter().map(|g| &**g));
                let xml: String = gems
                    .iter()
                    .map(|g| gem_xml(g, ""))
                    .collect::<Vec<_>>()
                    .join("\n");
                let last = g.last().map_or("", |g| g.id.as_str());
                for main in 1..=active_count(&gems) {
                    let attrs =
                        format!("mainActiveSkill=\"{main}\" mainActiveSkillCalcs=\"{main}\"");
                    if let Some(v) = with_group(&t.xml, &attrs, &xml) {
                        out.push((format!("trig-{}-{last}-{main}-{}", gem.id, t.id), v));
                    }
                }
            }
        }
    }
    let fireball = by_name("Fireball");
    let slam = by_name("Ground Slam");
    let ctx = engine::item::ItemContext {
        data: &data.items,
        parser: &data.parser,
        jewel_radius: &data.radius,
        default_affix_quality: 0.5,
    };
    let keys = engine::calc_offence::TRIGGER_CONFIGS;
    let mut items = Vec::new();
    for text in uniques() {
        let name = text.lines().next().unwrap_or("").to_lowercase();
        if !keys.contains(&name.as_str()) && !text.contains("rigger") {
            continue;
        }
        let Ok(item) = engine::item::Item::new(&ctx, &text, Some("UNIQUE"), false) else {
            continue;
        };
        let slot = item.primary_slot();
        if slot == "Jewel" || slot == "Flask 1" || slot == "Graft 1" {
            continue;
        }
        items.push((item.name.clone(), text, slot));
    }
    let Some(fireball) = fireball else {
        return out;
    };
    for (name, text, slot) in items {
        for t in &templates {
            let Some((xml, id)) = with_item(&t.xml, &text, &slot) else {
                continue;
            };
            let short: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            // A spell socketed in the item's slot
            let attrs = format!("slot=\"{slot}\" mainActiveSkill=\"1\" mainActiveSkillCalcs=\"1\"");
            if let Some(v) = with_group(&xml, &attrs, &gem_xml(&fireball, "")) {
                out.push((format!("trig-{short}-socketed-{}", t.id), v));
            }
            // Each socket group the item grants, next to a slam and a
            // spell of their own
            let Some(xml) = slam.as_ref().and_then(|g| {
                let gems = format!("{}\n{}", gem_xml(g, ""), gem_xml(&fireball, ""));
                with_group(
                    &xml,
                    "mainActiveSkill=\"1\" mainActiveSkillCalcs=\"1\"",
                    &gems,
                )
            }) else {
                continue;
            };
            let root = engine::xml::parse(&xml).unwrap();
            data.load_tree(&root);
            let Ok(mut build) = data.load_build(&root) else {
                continue;
            };
            let Ok(env) = engine::calc_env::init_env(
                &mut build,
                &data.calc_data(),
                engine::calc_env::CalcMode::Main,
            ) else {
                continue;
            };
            let source = format!("Item:{id}:");
            // Numbered among the item's own groups, so a group has the
            // same id in every template
            let mut granted = 0;
            for (k, g) in env.groups.iter().enumerate() {
                if g.source.as_deref().is_some_and(|s| s.starts_with(&source)) {
                    granted += 1;
                    let v = engine::pat::gsub(
                        &xml,
                        "mainSocketGroup=\"%d+\"",
                        &format!("mainSocketGroup=\"{}\"", k + 1),
                    );
                    out.push((format!("trig-{short}-granted{granted}-{}", t.id), v));
                }
            }
        }
    }
    out
}

/// Mirages of skills with minions: The Saviour's Reflection and Tawhoa's
/// Felling's Tawhoa's Chosen (Mirage Archer and Sacred Wisps support no
/// minion skill) as the main skill of each template, its weapon the
/// unique and Dominating Blow its only other skill; ids
/// `mirage-<item>-<template>`
pub fn mirage_variants(data: &mut TypedData) -> Vec<(String, String)> {
    let templates = templates(data);
    let Some(blow) = data.skills.gem_for_skill("DominatingBlow").cloned() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (name, short) in [("The Saviour", "saviour"), ("Tawhoa's Felling", "tawhoa")] {
        let Some(text) = uniques()
            .into_iter()
            .find(|t| t.lines().next() == Some(name))
        else {
            continue;
        };
        for t in &templates {
            let Some((xml, id)) = with_item(&t.xml, &text, "Weapon 1") else {
                continue;
            };
            // Dominating Blow the only attack the mirage can use
            let xml = xml.replace("<Skill enabled=\"true\"", "<Skill enabled=\"false\"");
            let Some(xml) = with_group(
                &xml,
                "mainActiveSkill=\"1\" mainActiveSkillCalcs=\"1\"",
                &gem_xml(&blow, ""),
            ) else {
                continue;
            };
            let root = engine::xml::parse(&xml).unwrap();
            data.load_tree(&root);
            let Ok(mut build) = data.load_build(&root) else {
                continue;
            };
            let Ok(env) = engine::calc_env::init_env(
                &mut build,
                &data.calc_data(),
                engine::calc_env::CalcMode::Main,
            ) else {
                continue;
            };
            let source = format!("Item:{id}:");
            if let Some(k) = env
                .groups
                .iter()
                .position(|g| g.source.as_deref().is_some_and(|s| s.starts_with(&source)))
            {
                // The sidebar's main skill and the Calcs tab's
                let v = engine::pat::gsub(
                    &xml,
                    "mainSocketGroup=\"%d+\"",
                    &format!("mainSocketGroup=\"{}\"", k + 1),
                );
                let v = engine::pat::gsub(
                    &v,
                    "<Input name=\"skill_number\" number=\"%d+\"/>",
                    &format!("<Input name=\"skill_number\" number=\"{}\"/>", k + 1),
                );
                out.push((format!("mirage-{short}-{}", t.id), v));
            }
        }
    }
    out
}

/// One build of each of [`trigger_variants`]' gems, items, socket groups
/// and main skills: its templates in turn, so every trigger configuration
/// runs and every template is used; the whole set takes long (the nightly
/// runs it, `TRIGGERS_FULL`)
pub fn trigger_sample(all: Vec<(String, String)>) -> Vec<(String, String)> {
    // An id without its template
    let key = |id: &str| id.rsplit_once("-gen-").map_or(id, |(k, _)| k).to_string();
    let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (id, xml) in all {
        let k = key(&id);
        match groups.iter_mut().find(|(g, _)| *g == k) {
            Some((_, v)) => v.push((id, xml)),
            None => groups.push((k, vec![(id, xml)])),
        }
    }
    groups
        .into_iter()
        .enumerate()
        .map(|(n, (_, mut v))| v.swap_remove(n % v.len()))
        .collect()
}

/// Mod lines the corpus does not reach, each given to a few generated
/// corpus builds as the Configuration tab's custom modifiers; ids
/// `mod-<k>-<template>`. `MODS_LINES=<file>` adds the lines of a file, such
/// as `corpus/synthetic_mod_lines.txt` or what a sync brought, each on two
/// builds.
pub fn mod_variants() -> Vec<(String, String)> {
    const LINES: [&str; 8] = [
        "Mana is increased by 50% of Overcapped Lightning Resistance&#10;+60% to Lightning Resistance",
        "Increases and Reductions to Mana Regeneration Rate also apply to Energy Shield Recharge Rate at 50% of their value",
        "5% increased Life Recovery Rate per 10% missing Unreserved Life",
        "Hits have 60% chance to treat Enemy Monster Cold Resistance values as inverted",
        "Curse Enemies with Despair on Hit if 1 Shaper Items are Equipped",
        "Socketed Gems deal 10% more Damage per Socketed Skill Gem",
        "Minions deal 30% increased Damage if you've Hit Recently&#10;Offerings you create also grant 20% increased Damage",
        "+30% chance to Suppress Spell Damage&#10;Your Minions gain your chance to Suppress Spell Damage",
    ];
    let generated: Vec<(String, String)> = corpus_builds()
        .into_iter()
        .filter(|(id, _)| id.starts_with("gen-"))
        .collect();
    // Builds with a minion, for the lines about minions
    let with_minion: Vec<(String, String)> = generated
        .iter()
        .filter(|(id, _)| {
            let path = root().join(format!("tests/oracle/{id}.json"));
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            matches!(parse(text.as_bytes(), &mut 0), J::Obj(o) if matches!(&o["MAIN"], J::Obj(m) if m.contains_key("minion")))
        })
        .cloned()
        .collect();
    let builds = |line: &str| match line.contains("inion") {
        true => &with_minion,
        false => &generated,
    };
    let mut jobs: Vec<(String, String, &(String, String))> = Vec::new();
    for (k, line) in LINES.iter().enumerate() {
        let from = builds(line);
        for b in from.iter().step_by(from.len().div_ceil(5)) {
            jobs.push((k.to_string(), line.to_string(), b));
        }
    }
    if let Ok(file) = std::env::var("MODS_LINES") {
        let lines = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file}: {e}"));
        let lines = lines
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'));
        for (k, line) in lines.enumerate() {
            for i in 0..2 {
                let from = builds(line);
                let b = &from[(k * 7 + i * 29) % from.len()];
                let line = line.replace('&', "&amp;").replace('"', "&quot;");
                let line = line.replace('<', "&lt;");
                jobs.push((format!("line{}", k + 1), line, b));
            }
        }
    }
    let mut out = Vec::new();
    for (k, line, (id, xml)) in &jobs {
        {
            let Some(at) = xml.find("<ConfigSet id=\"1\">") else {
                continue;
            };
            let at = at + "<ConfigSet id=\"1\">".len();
            let v = format!(
                "{}\n<Input name=\"customMods\" string=\"{line}\"/>{}",
                &xml[..at],
                &xml[at..]
            );
            out.push((format!("mod-{k}-{id}"), v));
        }
    }
    out
}

/// Curses and marks over their limits (`Custom Modifiers` curses, each a
/// group of its own), and passives only the latest tree has: notables of
/// today's ascendancies, allocated by "Allocates" and by Forbidden Flame
/// and Flesh in a build of an older tree; ids `granted-<what>-<build>`
pub fn granted_variants(data: &mut TypedData) -> Vec<(String, String)> {
    const CURSES: [&str; 8] = [
        "Despair",
        "Temporal Chains",
        "Flammability",
        "Assassin's Mark",
        "Enfeeble",
        "Sniper's Mark",
        "Vulnerability",
        "Frostbite",
    ];
    const LIMITS: [&str; 4] = [
        "You can apply an additional Curse",
        "You can apply 2 additional Curses",
        "You can apply one fewer Curse",
        "",
    ];
    let builds = corpus_builds();
    let mut out = Vec::new();
    let generated = builds.iter().filter(|(id, _)| id.starts_with("gen-"));
    for (n, (id, xml)) in generated.step_by(7).enumerate() {
        // The curses from another one on, with another limit
        let mut lines: Vec<String> = (0..5)
            .map(|k| CURSES[(n + k) % CURSES.len()])
            .map(|c| format!("Curse Enemies with {c} on Hit"))
            .collect();
        lines.push(LIMITS[n % LIMITS.len()].into());
        let v = with_config_input(xml, "customMods", "string", &lines.join("\n"));
        out.extend(v.map(|v| (format!("granted-curses{n}-{id}"), v)));
    }
    let latest = data.trees.latest().to_string();
    let source = gamedata::Source::load(&upstream_src()).unwrap_or_else(|e| panic!("{e}"));
    let latest = source.tree(&latest, &data.parser, true);
    let latest = latest.unwrap_or_else(|e| panic!("{e}"));
    for (id, xml) in builds.iter().filter(|(id, _)| !id.starts_with("gen-")) {
        let Ok(root) = engine::xml::parse(xml) else {
            continue;
        };
        data.load_tree(&root);
        let Ok(build) = data.load_build(&root) else {
            continue;
        };
        let spec = &build.spec;
        let tree = spec.tree;
        let mut names: Vec<&str> = latest
            .ascendancy_map
            .iter()
            .filter(|(name, _)| !tree.ascendancy_map.contains_key(*name))
            .filter_map(|(_, id)| latest.node(*id))
            .filter(|n| n.kind == engine::tree::NodeType::Notable)
            .map(|n| &*n.dn)
            .collect();
        names.sort_unstable();
        let class = spec.cur_class_id;
        let class = class.and_then(|c| tree.classes.iter().find(|(i, _)| *i == c));
        let sockets: Vec<u32> = tree
            .sockets
            .iter()
            .copied()
            .filter(|&s| spec.alloc_nodes.contains(s))
            .filter(|&s| tree.node(s).is_some_and(|t| t.expansion_jewel.is_none()))
            .collect();
        // Some saved builds write a socket's `nodeId` first
        let order = "<Socket nodeId=\"(%d+)\" itemId=\"(%d+)\"/>";
        let ordered = engine::pat::gsub_fn(xml, order, |c| {
            Some(format!("<Socket itemId=\"{}\" nodeId=\"{}\"/>", c[1], c[0]))
        });
        for (k, name) in names.iter().enumerate().skip(id.len() % 9).step_by(9) {
            let v = with_config_input(xml, "customMods", "string", &format!("Allocates {name}"));
            out.extend(v.map(|v| (format!("granted-passive{k}-{id}"), v)));
            if let (Some((_, class)), [flesh, flame, ..]) = (class, &sockets[..]) {
                let jewel = |side: &str, other: &str| {
                    format!(
                        "Forbidden {side}\nCobalt Jewel\nRequires Class {}\nImplicits: 0\nAllocates {name} if you have the matching modifier on Forbidden {other}",
                        class.name
                    )
                };
                let v = with_jewel(&ordered, &jewel("Flesh", "Flame"), None, *flesh, &[]);
                let v = v.and_then(|v| with_jewel(&v, &jewel("Flame", "Flesh"), None, *flame, &[]));
                out.extend(v.map(|v| (format!("granted-forbidden{k}-{id}"), v)));
            }
        }
    }
    out
}

/// Every line of the mod parser's tables of radius jewel functions
/// (`jewelOtherFuncs`, `jewelSelfFuncs`, `jewelSelfUnallocFuncs`,
/// `jewelThresholdFuncs`), five to a jewel in the allocated socket with
/// the most allocated nodes in its radius, each jewel in two builds; ids
/// `func-<k>-<template>`
pub fn jewel_function_variants(data: &mut TypedData) -> Vec<(String, String)> {
    let parser = std::fs::read_to_string(upstream_src().join("Modules/ModParser.lua")).unwrap();
    let mut lines: Vec<String> = Vec::new();
    for table in ["Other", "Self", "SelfUnalloc", "Threshold"] {
        let open = format!("local jewel{table}Funcs = {{\n");
        let start = parser.find(&open).unwrap() + open.len();
        let body = &parser[start..start + parser[start..].find("\n}\n").unwrap()];
        for l in body.lines() {
            if let Some(l) = l.strip_prefix("\t[\"")
                && let Some(end) = l.find("\"]")
            {
                lines.push(matching(&l[..end]));
            }
        }
    }
    let mut sockets: Vec<(String, String, u32, usize)> = Vec::new();
    for (id, xml) in corpus_builds() {
        if !id.starts_with("gen-") {
            continue;
        }
        let root = engine::xml::parse(&xml).unwrap();
        data.load_tree(&root);
        let Ok(build) = data.load_build(&root) else {
            continue;
        };
        let spec = &build.spec;
        let in_radius = |s: u32| {
            let radii = spec.tree.node(s)?.nodes_in_radius.as_ref()?;
            let ids = radii.get(2)?.iter();
            Some(ids.filter(|&&i| spec.alloc_nodes.contains(i)).count())
        };
        let regular = |s: &u32| {
            let node = spec.tree.node(*s);
            spec.alloc_nodes.contains(*s) && node.is_some_and(|t| t.expansion_jewel.is_none())
        };
        let all = spec.tree.sockets.iter().copied().filter(regular);
        let best = all.filter_map(|s| Some((in_radius(s)?, s))).max();
        if let Some((count, s)) = best {
            sockets.push((id, xml, s, count));
        }
    }
    sockets.sort_by_key(|(.., count)| std::cmp::Reverse(*count));
    sockets.truncate(8);
    let mut out = Vec::new();
    for (k, lines) in lines.chunks(5).enumerate() {
        let text = format!(
            "Radius Functions\nCobalt Jewel\nRadius: Large\nImplicits: 0\n{}",
            lines.join("\n")
        );
        for i in 0..2 {
            let (id, xml, socket, _) = &sockets[(k + i * 3) % sockets.len()];
            let v = with_jewel(xml, &text, None, *socket, &[]);
            out.extend(v.map(|v| (format!("func-{k}-{id}"), v)));
        }
    }
    out
}

/// A line that a mod parser pattern matches: 25 for its captures of
/// numbers, its optional characters kept
fn matching(pattern: &str) -> String {
    let p = pattern.replace("(%d+)", "25").replace("([%d%.]+)", "2.5");
    let mut out = String::new();
    let mut chars = p.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => out.extend(chars.next()),
            '?' => {}
            c => out.push(c),
        }
    }
    out
}

/// Upstream's tattoos (`Data/TattooPassives.lua`): name and target type
fn tattoos() -> Vec<(String, String)> {
    let text = std::fs::read_to_string(upstream_src().join("Data/TattooPassives.lua")).unwrap();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        if let Some(c) = engine::pat::captures(line, "^\t\t%[\"(.-)\"%] = {") {
            name = Some(c[0].clone());
        } else if let Some(c) = engine::pat::captures(line, "%[\"targetType\"%] = \"(.-)\"")
            && let Some(n) = name.take()
            && !n.is_empty()
        {
            out.push((n, c[0].clone()));
        }
    }
    out.sort();
    out
}

/// Generated corpus builds with tattoos on allocated nodes of their active
/// spec: a keystone, small attribute nodes and a mastery; ids
/// `tattoo-<template>`
pub fn tattoo_variants(data: &mut TypedData) -> Vec<(String, String)> {
    use engine::tree::NodeType;
    let tattoos = tattoos();
    let mut out = Vec::new();
    for (n, (id, xml)) in corpus_builds().into_iter().enumerate() {
        if !id.starts_with("gen-") || n % 6 != 0 {
            continue;
        }
        let root = engine::xml::parse(&xml).unwrap();
        data.load_tree(&root);
        let Ok(build) = data.load_build(&root) else {
            continue;
        };
        let spec = &build.spec;
        let mut used = Vec::new();
        let mut overrides = String::new();
        for (target, pick) in [
            ("Keystone", None),
            ("Small Strength", Some("Strength")),
            ("Small Dexterity", Some("Dexterity")),
            ("Small Intelligence", Some("Intelligence")),
            ("Small Attribute", None),
            ("Mastery", None),
        ] {
            let choices: Vec<&String> = tattoos
                .iter()
                .filter(|(_, t)| t == target)
                .map(|(n, _)| n)
                .collect();
            let Some(tattoo) = choices.get(n % choices.len().max(1)) else {
                continue;
            };
            let node = spec.alloc_nodes.iter().map(|(_, &i)| i).find(|&i| {
                let t = spec.tree_node(i);
                !used.contains(&i)
                    && t.ascendancy_name.is_none()
                    && match target {
                        "Keystone" => t.kind == NodeType::Keystone,
                        "Mastery" => t.kind == NodeType::Mastery,
                        "Small Attribute" => {
                            t.kind == NodeType::Normal
                                && ["Strength", "Dexterity", "Intelligence"].contains(&&*t.dn)
                        }
                        _ => t.kind == NodeType::Normal && Some(&*t.dn) == pick,
                    }
            });
            if let Some(i) = node {
                used.push(i);
                overrides.push_str(&format!(
                    "<Override nodeId=\"{}\" dn=\"{tattoo}\"/>",
                    spec.nodes[i].id
                ));
            }
        }
        let Some(at) = xml.find("</Spec>") else {
            continue;
        };
        if overrides.is_empty() {
            continue;
        }
        let v = format!(
            "{}<Overrides>{overrides}</Overrides>\n{}",
            &xml[..at],
            &xml[at..]
        );
        out.push((format!("tattoo-{id}"), v));
    }
    out
}

/// Generated corpus builds with a timeless jewel of each kind and
/// conqueror (the Abyss jewels with them) socketed in the allocated socket with the most allocated
/// nodes in its radius, with a seed of their own; ids
/// `timeless-<jewel>-<variant>-<template>`
pub fn timeless_variants(data: &mut TypedData) -> Vec<(String, String)> {
    const JEWELS: [&str; 11] = [
        "Glorious Vanity",
        "Lethal Pride",
        "Brutal Restraint",
        "Militant Faith",
        "Elegant Hubris",
        "Heroic Tragedy",
        // The Abyss jewels: Tecrod, Ulaman, Kurgal, Amanamu, Zorath
        "Festering Vengeance",
        "Extinguishing Grasp",
        "Baleful Dominion",
        "Destructive Aspiration",
        "Reclaimed Malevolence",
    ];
    let texts: Vec<String> = uniques()
        .into_iter()
        .filter(|t| JEWELS.contains(&t.lines().next().unwrap_or("")))
        .collect();
    let (mut out, mut abyss_out) = (Vec::new(), Vec::new());
    for (n, (id, xml)) in corpus_builds().into_iter().enumerate() {
        // Every fifth build; the others only for their keystones below
        if !id.starts_with("gen-") {
            continue;
        }
        let sampled = n % 5 == 0;
        let root = engine::xml::parse(&xml).unwrap();
        data.load_tree(&root);
        let Ok(build) = data.load_build(&root) else {
            continue;
        };
        let spec = &build.spec;
        let tree = spec.tree;
        let in_radius = |s: u32| {
            tree.node(s)
                .and_then(|t| t.nodes_in_radius.as_ref())
                .and_then(|r| r.get(2))
                .map_or(0, |r| {
                    r.iter().filter(|&&i| spec.alloc_nodes.contains(i)).count()
                })
        };
        let keystones_in_radius = |s: u32| {
            tree.node(s)
                .and_then(|t| t.nodes_in_radius.as_ref())
                .and_then(|r| r.get(2))
                .map_or(0, |r| {
                    r.iter()
                        .filter(|&&i| {
                            spec.alloc_nodes.contains(i)
                                && tree
                                    .node(i)
                                    .is_some_and(|t| t.kind == engine::tree::NodeType::Keystone)
                        })
                        .count()
                })
        };
        let sockets: Vec<u32> = tree
            .sockets
            .iter()
            .copied()
            .filter(|&s| {
                spec.alloc_nodes.contains(s)
                    && tree.node(s).is_some_and(|t| t.expansion_jewel.is_none())
            })
            .collect();
        // The socket with the most allocated nodes in its radius, each
        // jewel in all its variants (the legacy ones in a third of the
        // sampled builds); and in every build each socket with
        // allocated keystones in its radius, whose conquest changes what
        // the build's other parts see (Necromantic Aegis), with one
        // legacy jewel in turn
        let Some(&socket) = sockets.iter().max_by_key(|&&s| in_radius(s)) else {
            continue;
        };
        // A build not sampled only with the legacy jewels conquering its
        // keystones
        let socket = sampled.then_some(socket);
        let keystone_sockets: Vec<u32> = sockets
            .iter()
            .copied()
            // where the legacy jewels are not placed already
            .filter(|&s| !(Some(s) == socket && n % 15 == 0) && keystones_in_radius(s) > 0)
            .collect();
        for text in &texts {
            let name = text.lines().next().unwrap_or("");
            let legacy = JEWELS[..6].contains(&name);
            let short: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            let variants = text
                .lines()
                .filter(|l| l.starts_with("Variant:"))
                .count()
                .max(1);
            let mut place = |v: usize, socket: u32, suffix: &str| {
                // A seed of its own within the range
                let text = engine::pat::gsub_fn(text, "%((%d+)%-(%d+)%)", |c| {
                    let (lo, hi): (u64, u64) = (c[0].parse().ok()?, c[1].parse().ok()?);
                    let step = if hi > 100_000 { 20 } else { 1 };
                    let k =
                        (n as u64 * 977 + v as u64 * 131 + u64::from(socket)) % ((hi - lo) / step);
                    Some((lo + k * step).to_string())
                });
                if let Some(x) = with_socketed(&xml, &text, v, socket) {
                    (if legacy { &mut out } else { &mut abyss_out })
                        .push((format!("timeless-{short}-{v}{suffix}-{id}"), x));
                }
            };
            if let Some(socket) = socket
                && (!legacy || n % 15 == 0)
            {
                for v in 1..=variants {
                    place(v, socket, "");
                }
            }
            // One legacy jewel in each socket with keystones, in turn
            if let Some(jx) = JEWELS[..6].iter().position(|j| *j == name) {
                for (j, &k) in keystone_sockets.iter().enumerate() {
                    if (j + n) % 6 == jx {
                        place(1 + n / 6 % variants, k, &format!("-{k}"));
                    }
                }
            }
        }
    }
    // The Abyss jewels last: a conquered node's `setSource` rewrites the
    // source of the mod parser's cached mods, which the legion keystones
    // share, so in a session that calculated them before a keystone
    // conquered by another jewel names another node
    out.extend(abyss_out);
    out
}

/// A build with a unique jewel of variant `variant` socketed in an
/// allocated socket of its active spec
fn with_socketed(xml: &str, text: &str, variant: usize, socket: u32) -> Option<String> {
    let id = engine::pat::gmatch(xml, "<Item id=\"(%d+)\"")
        .iter()
        .filter_map(|c| c[0].parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let at = xml.find("<ItemSet ")?;
    let mut x = format!(
        "{}<Item id=\"{id}\" variant=\"{variant}\">\nRarity: UNIQUE\n{text}\n</Item>\n{}",
        &xml[..at],
        &xml[at..]
    );
    let spec = x.find("<Spec ")?;
    let spec_end = spec + x[spec..].find("</Spec>")?;
    let tag = format!("nodeId=\"{socket}\"/>");
    match x[spec..spec_end].find(&tag) {
        Some(k) => {
            let k = spec + k;
            let start = x[..k].rfind("<Socket ")?;
            x.replace_range(
                start..k + tag.len(),
                &format!("<Socket itemId=\"{id}\" {tag}"),
            );
        }
        None => {
            let s_at = spec + x[spec..spec_end].find("<Sockets>")? + 9;
            x.insert_str(s_at, &format!("\n<Socket itemId=\"{id}\" {tag}"));
        }
    }
    Some(x)
}

/// Jewels that let nodes be allocated without a connection (Intuitive
/// Leap, Thread of Hope, Impossible Escape) and Unnatural Instinct, each
/// socketed in an allocated socket of every fourth generated corpus build
/// with unconnected nodes in its radius allocated; ids `<build>-<jewel>`
pub fn jewel_variants(data: &mut TypedData) -> Vec<(String, String)> {
    let jewels: [(&str, &str, Option<u32>); 4] = [
        (
            "il",
            "Intuitive Leap\nViridian Jewel\nRadius: Small\nPassive Skills in Radius can be Allocated without being connected to your tree",
            None,
        ),
        (
            "toh",
            "Thread of Hope\nCrimson Jewel\nVariant: Small Ring\nVariant: Medium Ring\nVariant: Large Ring\nVariant: Very Large Ring\nVariant: Massive Ring (Uber)\nRadius: Variable\nImplicits: 0\n{variant:1}Only affects Passives in Small Ring\n{variant:2}Only affects Passives in Medium Ring\n{variant:3}Only affects Passives in Large Ring\n{variant:4}Only affects Passives in Very Large Ring\n{variant:5}Only affects Passives in Massive Ring\nPassive Skills in Radius can be Allocated without being connected to your tree",
            Some(3),
        ),
        (
            "ie",
            "Impossible Escape\nViridian Jewel\nLimited to: 1\nRadius: Small\nPassives in Radius of Iron Reflexes can be Allocated without being connected to your tree",
            None,
        ),
        (
            "kl",
            "Unnatural Instinct\nViridian Jewel\nRadius: Small\nAllocated Small Passive Skills in Radius grant nothing\nGrants all bonuses of Unallocated Small Passive Skills in Radius",
            None,
        ),
    ];
    let mut out = Vec::new();
    for (n, (bid, xml)) in corpus_builds().into_iter().enumerate() {
        if !bid.starts_with("gen-") || n % 4 != 0 {
            continue;
        }
        let root = engine::xml::parse(&xml).unwrap();
        data.load_tree(&root);
        let Ok(build) = data.load_build(&root) else {
            continue;
        };
        let spec = &build.spec;
        let tree = spec.tree;
        // An allocated, non-cluster socket
        let Some(socket) = tree.sockets.iter().copied().find(|&s| {
            spec.alloc_nodes.contains(s)
                && tree.node(s).is_some_and(|t| t.expansion_jewel.is_none())
        }) else {
            continue;
        };
        for (k, (name, text, variant)) in jewels.iter().enumerate() {
            let id = format!("{bid}-{name}");
            // Unallocated nodes in the radius: the socket's, or the keystone's
            let centre = if *name == "ie" {
                tree.keystone_map.get("Iron Reflexes").copied().unwrap()
            } else {
                socket
            };
            let ring = if *name == "toh" { 7 } else { 0 };
            let extra: Vec<u32> = tree
                .node(centre)
                .and_then(|c| c.nodes_in_radius.as_ref())
                .map(|r| r[ring].clone())
                .unwrap_or_default()
                .into_iter()
                .filter(|&i| {
                    !spec.alloc_nodes.contains(i)
                        && tree.node(i).is_some_and(|t| {
                            matches!(
                                t.kind,
                                engine::tree::NodeType::Normal | engine::tree::NodeType::Notable
                            ) && t.ascendancy_name.is_none()
                        })
                })
                .skip(k)
                .step_by(3)
                .take(4)
                .collect();
            let Some(v) = with_jewel(&xml, text, *variant, socket, &extra) else {
                continue;
            };
            out.push((id, v));
        }
    }
    out
}

/// A build with a jewel socketed in an allocated socket of its active spec
/// and `extra` nodes allocated
pub fn with_jewel(
    xml: &str,
    text: &str,
    variant: Option<u32>,
    socket: u32,
    extra: &[u32],
) -> Option<String> {
    let id = engine::pat::gmatch(xml, "<Item id=\"(%d+)\"")
        .iter()
        .filter_map(|c| c[0].parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let at = xml.find("<ItemSet ")?;
    let v = variant.map_or(String::new(), |v| format!(" variant=\"{v}\""));
    let mut x = format!(
        "{}<Item id=\"{id}\"{v}>\nRarity: UNIQUE\n{text}\n</Item>\n{}",
        &xml[..at],
        &xml[at..]
    );
    let spec = x.find("<Spec ")?;
    let nodes = spec + x[spec..].find("nodes=\"")? + 7;
    let extra: String = extra.iter().map(|n| format!("{n},")).collect();
    x.insert_str(nodes, &extra);
    let spec_end = spec + x[spec..].find("</Spec>")?;
    let socket_tag = format!("nodeId=\"{socket}\"/>");
    match x[spec..spec_end].find(&socket_tag) {
        Some(k) => {
            let k = spec + k;
            let start = x[..k].rfind("<Socket ")?;
            x.replace_range(
                start..k + socket_tag.len(),
                &format!("<Socket itemId=\"{id}\" {socket_tag}"),
            );
        }
        None => {
            let s_at = spec + x[spec..spec_end].find("<Sockets>")? + 9;
            x.insert_str(s_at, &format!("\n<Socket itemId=\"{id}\" {socket_tag}"));
        }
    }
    Some(x)
}

/// The Calcs tab's inputs the corpus leaves at their defaults: its other
/// buff modes and main socket groups, and the gems' own selections of
/// skill part and active skill
pub fn calcs_input_variants(data: &mut TypedData) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (id, xml) in corpus_builds()
        .into_iter()
        .filter(|(id, _)| id.starts_with("gen-"))
        .take(8)
    {
        let effective = "<Input name=\"misc_buffMode\" string=\"EFFECTIVE\"/>";
        for mode in ["COMBAT", "BUFFED", "UNBUFFED"] {
            let v = xml.replace(
                effective,
                &format!("<Input name=\"misc_buffMode\" string=\"{mode}\"/>"),
            );
            out.push((format!("{id}-{mode}"), v));
        }
        if xml.matches("<Skill ").count() >= 2 {
            let v = xml.replace(
                "<Input name=\"skill_number\" number=\"1\"/>",
                "<Input name=\"skill_number\" number=\"2\"/>",
            );
            out.push((format!("{id}-skill2"), v));
        }
    }
    let parts = |g: &Gem| g.granted_effect.parts.as_ref().map_or(0, Vec::len);
    let main = "mainActiveSkill=\"1\" mainActiveSkillCalcs=\"1\"".to_string();
    let part = gem_variants(
        &data.skills,
        |g| parts(g) >= 2,
        |g| {
            vec![(
                format!("part-{}", g.id),
                main.clone(),
                format!("skillPart=\"1\" skillPartCalcs=\"{}\"", parts(g)),
            )]
        },
    );
    out.extend(part.into_iter().take(8));
    let active = gem_variants(
        &data.skills,
        |g| g.secondary_granted_effect.is_some(),
        |g| {
            vec![(
                format!("active2-{}", g.id),
                "mainActiveSkill=\"1\" mainActiveSkillCalcs=\"2\"".to_string(),
                String::new(),
            )]
        },
    );
    out.extend(active.into_iter().take(6));
    out
}

/// The skills whose functions write breakdowns, in each of their parts
/// (`skill_variants`)
pub fn breakdown_skill_variants(data: &mut TypedData) -> Vec<(String, String)> {
    const WRITERS: [&str; 8] = [
        "BallLightning",
        "ExplosiveTrap",
        "FlamethrowerTrap",
        "ForbiddenRite",
        "KineticFusillade",
        "LightningSpireTrap",
        "MoltenStrike",
        "SeismicTrap",
    ];
    skill_variants(&data.skills, |ge| {
        !ge.funcs.is_empty() && WRITERS.iter().any(|w| ge.id.starts_with(w))
    })
}

/// Every Configuration tab option set to each of a few values, in the
/// active config set of a generated corpus build: checks on, each entry
/// of a list, numbers 3, 12 and -2 (as `every_option_matches_upstream`
/// tried them); ids `config-<var>-<value>-<template>`
pub fn config_variants() -> Vec<(String, String)> {
    use engine::config::Val;
    let src = gamedata::Source::load(&upstream_src()).unwrap_or_else(|e| panic!("{e}"));
    let vars = src.config_vars().unwrap_or_else(|e| panic!("{e}"));
    let Some((tid, xml)) = corpus_builds()
        .into_iter()
        .find(|(id, x)| id.starts_with("gen-") && x.contains("<ConfigSet "))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for v in &vars {
        let (Some(var), Some(kind)) = (&v.var, &v.kind) else {
            continue;
        };
        let values: Vec<Val> = match kind.as_str() {
            "check" => vec![Val::Bool(true)],
            "list" => v.list.iter().filter_map(|(_, val)| val.clone()).collect(),
            "text" => continue,
            _ => vec![Val::Number(3.0), Val::Number(12.0), Val::Number(-2.0)],
        };
        for val in values {
            let (attr, text) = match &val {
                Val::Bool(b) => ("boolean", b.to_string()),
                Val::Number(n) if n.fract() == 0.0 => ("number", format!("{}", *n as i64)),
                Val::Number(n) => ("number", n.to_string()),
                Val::Str(s) => ("string", s.to_string()),
            };
            let Some(x) = with_config_input(&xml, var, attr, &text) else {
                continue;
            };
            out.push((format!("config-{var}-{text}-{tid}"), x));
        }
    }
    out
}

/// A build with `<Input name="var" attr="value"/>` in its active config
/// set, in place of the input it had
fn with_config_input(xml: &str, var: &str, attr: &str, value: &str) -> Option<String> {
    let active = engine::pat::gmatch(xml, "<Config activeConfigSet=\"(%d+)\"")
        .into_iter()
        .next()?
        .into_iter()
        .next()?;
    let open = format!("<ConfigSet id=\"{active}\"");
    let start = xml.find(&open)?;
    let body = start + xml[start..].find('>')? + 1;
    let end = body + xml[body..].find("</ConfigSet>")?;
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
    };
    let input = format!("<Input name=\"{var}\" {attr}=\"{}\"/>", esc(value));
    let kept: String = xml[body..end]
        .lines()
        .filter(|l| {
            !l.trim_start()
                .starts_with(&format!("<Input name=\"{var}\" "))
        })
        .map(|l| format!("{l}\n"))
        .collect();
    Some(format!(
        "{}\n{input}\n{}{}",
        &xml[..body],
        kept.trim_start_matches('\n'),
        &xml[end..]
    ))
}
