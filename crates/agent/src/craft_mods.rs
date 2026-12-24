//! `craft` with a mod: the bench, eldritch implicits, enchantments, a
//! corruption, the affixes of a crafted item and the item editor's other
//! sources, as `session::typed::item_crafts` lists them for the item. The
//! mods' ids and lines are the game's, so answers may quote them.

use crate::craft::{Target, edit, editor, item_of};
use crate::text::{LINE_CAP, clean};
use crate::{R, cmd};
use engine::item::Item;
use engine::item_craft::AffixTable;
use serde_json::{Value as J, json};
use session::Dispatcher;
use session::typed::item_crafts::Craft;
use std::collections::{HashMap, HashSet};

/// The sources, with what each is
pub(crate) const SOURCES: &[(&str, &str)] = &[
    (
        "bench",
        "the crafting bench, in place of the item's crafted mod",
    ),
    (
        "exarch",
        "a Searing Exarch implicit, in place of the one it has",
    ),
    (
        "eater",
        "an Eater of Worlds implicit, in place of the one it has",
    ),
    ("enchant", "an enchantment, in place of the one it has"),
    (
        "corrupted",
        "corrupts the item with an implicit, in place of its implicits",
    ),
    (
        "prefix",
        "a prefix: in a free slot, or slot `index`, of an item the engine's editor crafted, else added",
    ),
    ("suffix", "a suffix, as `prefix`"),
    ("beastcraft", "a beastcrafted mod, added"),
    ("essence", "an essence's mod, added"),
    ("veiled", "a veiled mod, added"),
    ("fossil", "a fossil's mod, added"),
    ("delve", "a mod of Delve's drops, added"),
    ("incursion", "a mod of Incursion's drops, added"),
    ("necropolis", "a Necropolis mod, added"),
];

pub(crate) fn sources() -> String {
    let names: Vec<&str> = SOURCES.iter().map(|(s, _)| *s).collect();
    names.join(", ")
}

fn check_source(source: &str) -> R<()> {
    if SOURCES.iter().any(|(s, _)| *s == source) {
        return Ok(());
    }
    Err(format!(
        "no source {:?}; the sources: {}",
        clean(source, 40, false),
        sources()
    ))
}

/// A craft's lines as one, `+(10-15) to Strength / ...`
pub(crate) fn lines(c: &Craft) -> String {
    clean(&c.lines.join(" / "), LINE_CAP, false)
}

/// A craft as `search` lists it, as `craft` takes it
pub(crate) fn describe(c: &Craft) -> J {
    let mut o = json!({ "source": c.source, "mod": c.id, "lines": c.lines });
    for (k, v) in [("affix", &c.affix), ("skill", &c.skill)] {
        if let Some(v) = v {
            o[k] = json!(v);
        }
    }
    if let Some(l) = c.level {
        o["level"] = json!(l);
    }
    o
}

/// Why no craft can change an item
pub(crate) fn fixed(item: &Item) -> Option<&'static str> {
    if item.corrupted {
        Some("corrupted")
    } else if item.mirrored {
        Some("mirrored")
    } else {
        None
    }
}

/// The Remove buttons of the editor's list of custom modifiers that take
/// away the bench's mod; none where the item takes several
fn bench_buttons(item: &Item) -> Vec<usize> {
    let mods = || {
        item.explicit_mod_lines
            .iter()
            .filter(|l| l.flags.custom || l.flags.crafted)
    };
    if mods().any(|l| l.line.contains("Crafted Modifiers")) {
        return Vec::new();
    }
    // The last first: each button's removal renumbers those after it
    let mut buttons: Vec<usize> = mods()
        .enumerate()
        .filter(|(_, l)| l.flags.crafted && !l.flags.custom)
        .map(|(i, _)| i + 1)
        .collect();
    buttons.reverse();
    buttons
}

/// Takes the bench's mod off the editor's item; whether it had one
pub(crate) fn remove_bench(e: &mut Dispatcher) -> R<bool> {
    let buttons = bench_buttons(e.editor_item().ok_or("the editor lost the item")?);
    for b in &buttons {
        let path = format!("items.displayItemCustomModifierRemove{b}");
        cmd(e, json!({ "cmd": "control", "path": path, "click": true }))?;
    }
    Ok(!buttons.is_empty())
}

/// What can be crafted on an item of the build, by source; the bench's as
/// they are once its own mod is off
pub(crate) fn list(
    s: &mut Dispatcher,
    id: f64,
    source: Option<&str>,
    index: Option<usize>,
) -> R<Vec<Craft>> {
    if let Some(source) = source {
        check_source(source)?;
    }
    let mut e = editor(s, id)?;
    remove_bench(&mut e)?;
    let mut list = e.editor_crafts(index)?;
    list.retain(|c| source.is_none_or(|s| s == c.source));
    Ok(list)
}

/// Crafts a mod of a source on the item, or removes the source's
pub(crate) fn set_mod(
    s: &mut Dispatcher,
    t: &Target,
    source: &str,
    want: &J,
    index: Option<usize>,
) -> R<(String, J)> {
    check_source(source)?;
    let name = t.label();
    if let Some(why) = fixed(item_of(s, t.id)?) {
        return Err(format!("{name} is {why}: nothing can be crafted on it"));
    }
    let affix = matches!(source, "prefix" | "suffix");
    if index.is_some() && !(affix && item_of(s, t.id)?.crafted) {
        return Err(
            "index picks the prefix or suffix slot of an item the engine's editor crafted".into(),
        );
    }
    if want.is_null() {
        return remove(s, t, source);
    }
    let want = want
        .as_str()
        .ok_or("mod is a mod's id or text, as `search` with kind `crafts` gives it")?
        .trim();
    let offered = list(s, t.id, Some(source), index)?;
    if offered.is_empty() {
        return Err(match index {
            None if affix && item_of(s, t.id)?.crafted => {
                format!("{name} has no free {source}; `index` picks one to replace")
            }
            _ => format!("the editor offers no {source} mods for {name}"),
        });
    }
    let same: Vec<&Craft> = offered
        .iter()
        .filter(|c| c.id == want || lines(c).eq_ignore_ascii_case(want))
        .collect();
    let craft = match same.as_slice() {
        [c] => (*c).clone(),
        [] => {
            return Err(format!(
                "no {source} mod {:?} for {name}; `search` with kind `crafts` and the item's slot finds them",
                clean(want, 80, false)
            ));
        }
        many => many
            .iter()
            .find(|c| c.id == want)
            .map(|c| (*c).clone())
            .ok_or_else(|| {
                let ids: Vec<&str> = many.iter().map(|c| c.id.as_str()).collect();
                format!(
                    "several mods read so; name one by its id: {}",
                    ids.join(", ")
                )
            })?,
    };
    let mut replaced = false;
    edit(s, t.id, |e| {
        if source == "bench" {
            replaced = remove_bench(e)?;
        }
        Ok(Some(e.editor_crafted(&craft)?.build_raw()))
    })?;
    let mut did = json!({ "item": t.id as u64, "slot": t.slot, "base": t.base });
    for (k, v) in describe(&craft).as_object().into_iter().flatten() {
        did[k.as_str()] = v.clone();
    }
    if replaced {
        did["replaced"] = json!(true);
    }
    Ok((
        clean(
            &format!("craft {} on {name} ({source})", lines(&craft)),
            LINE_CAP,
            false,
        ),
        did,
    ))
}

/// Takes the bench's mod or the enchantment off
fn remove(s: &mut Dispatcher, t: &Target, source: &str) -> R<(String, J)> {
    let name = t.label();
    let mut had = false;
    edit(s, t.id, |e| {
        match source {
            "bench" => had = remove_bench(e)?,
            "enchant" => {
                had = e
                    .editor_item()
                    .is_some_and(|i| !i.enchant_mod_lines.is_empty());
                if had {
                    let path = "items.displayItemEnchant";
                    cmd(e, json!({ "cmd": "control", "path": path, "click": true }))?;
                    cmd(e, json!({ "cmd": "popupButton", "name": "remove" }))?;
                }
            }
            _ => {
                return Err(
                    "only the bench's mod and an enchantment can be removed (`mod`: null)".into(),
                );
            }
        }
        Ok(None)
    })?;
    let what = if source == "bench" {
        "crafted mod"
    } else {
        "enchantment"
    };
    let label = if had {
        format!("remove {what} of {name}")
    } else {
        format!("no {what} on {name}")
    };
    Ok((
        clean(&label, LINE_CAP, false),
        json!({ "item": t.id as u64, "slot": t.slot, "base": t.base, "source": source, "removed": had }),
    ))
}

/// A line without its numbers, to tell the mod it comes from
fn form(line: &str) -> String {
    let s = engine::pat::gsub(line, "%([%d%.]+%-[%d%.]+%)", "#");
    engine::pat::gsub(&s, "[%d%.]+", "#")
}

/// What an item's mods leave room for: free prefixes and suffixes, and the
/// mod groups it has. An item the engine's editor crafted says its affixes;
/// the lines of another, and the lines added to one, are told by the mods
/// the editor offers. Each line counts as a mod of its own and one no mod
/// tells as both a prefix and a suffix, so a mod of two lines counts twice:
/// room is rather missed than made up.
struct Room {
    prefixes: i64,
    suffixes: i64,
    groups: HashSet<String>,
}

impl Room {
    fn of(item: &Item, offered: &[Craft]) -> Room {
        let mut known: HashMap<String, (bool, bool, HashSet<&str>)> = HashMap::new();
        for c in offered {
            let Some(affix) = &c.affix else { continue };
            for l in &c.lines {
                let k = known.entry(form(l)).or_default();
                k.0 |= affix == "Prefix";
                k.1 |= affix == "Suffix";
                k.2.extend(c.group.as_deref());
            }
        }
        let half = match item.rarity.as_str() {
            "RARE" => 3,
            "MAGIC" => 1,
            _ => 0,
        };
        let mut room = Room {
            prefixes: half,
            suffixes: half,
            groups: HashSet::new(),
        };
        if item.crafted {
            for (table, free) in [
                (AffixTable::Prefixes, &mut room.prefixes),
                (AffixTable::Suffixes, &mut room.suffixes),
            ] {
                *free = item.affix_table_limit(table) as i64;
                for slot in item
                    .affix_slots(table)
                    .iter()
                    .filter(|s| s.mod_id != "None")
                {
                    *free -= 1;
                    let m = item.affixes.as_ref().and_then(|a| a.get(&slot.mod_id));
                    room.groups.extend(m.and_then(|m| m.group.clone()));
                }
            }
        }
        for l in &item.explicit_mod_lines {
            if item.crafted && !l.flags.custom && !l.flags.crafted {
                continue;
            }
            let (prefix, suffix) = match known.get(&form(&l.line)) {
                Some((p, s, groups)) => {
                    room.groups.extend(groups.iter().map(|g| g.to_string()));
                    (*p, *s)
                }
                None => (true, true),
            };
            room.prefixes -= i64::from(prefix);
            room.suffixes -= i64::from(suffix);
        }
        room
    }

    fn takes(&self, c: &Craft) -> bool {
        let free = match c.affix.as_deref() {
            Some("Prefix") => self.prefixes,
            Some("Suffix") => self.suffixes,
            _ => 1,
        };
        free > 0 && c.group.as_ref().is_none_or(|g| !self.groups.contains(g))
    }
}

/// The crafts worth trying on an equipped item, each with the item it
/// makes: the bench's mods it has room for, the eldritch implicits and the
/// enchantments (of the skills the build uses), each in its highest tier;
/// or, with `corrupt`, the corruptions' implicits
pub(crate) fn worthwhile(s: &Dispatcher, id: f64, corrupt: bool) -> R<Vec<(Craft, Item)>> {
    if fixed(item_of(s, id)?).is_some() {
        return Ok(Vec::new());
    }
    let mut as_is = editor(s, id)?;
    let mut offered = as_is.editor_crafts(None)?;
    if corrupt {
        offered.retain(|c| c.source == "corrupted");
    } else {
        offered
            .retain(|c| matches!(c.source, "exarch" | "eater") || c.source == "enchant" && c.used);
        let mut out = bench(s, id)?;
        out.extend(made(&as_is, highest(offered))?);
        return Ok(out);
    }
    made(&as_is, highest(offered))
}

/// The bench's of [`worthwhile`], which depend on nothing but the item
pub(crate) fn bench(s: &Dispatcher, id: f64) -> R<Vec<(Craft, Item)>> {
    if fixed(item_of(s, id)?).is_some() {
        return Ok(Vec::new());
    }
    // They go on the item without the mod they replace
    let mut bare = editor(s, id)?;
    remove_bench(&mut bare)?;
    let mut offered = bare.editor_crafts(None)?;
    let room = Room::of(
        bare.editor_item().ok_or("the editor lost the item")?,
        &offered,
    );
    offered.retain(|c| c.source == "bench" && room.takes(c));
    made(&bare, highest(offered))
}

fn made(e: &Dispatcher, crafts: Vec<Craft>) -> R<Vec<(Craft, Item)>> {
    crafts
        .into_iter()
        .map(|c| e.editor_crafted(&c).map(|i| (c, i)))
        .collect()
}

/// The highest tier of each mod: of those of a source and group that read
/// the same but for their numbers, the one of the highest level, the last
/// of a level (the sources list a mod's tiers upwards, but enchantments
/// from the highest)
fn highest(crafts: Vec<Craft>) -> Vec<Craft> {
    let mut at: HashMap<Vec<String>, usize> = HashMap::new();
    let mut out: Vec<Craft> = Vec::new();
    for c in crafts {
        let of = [Some(c.source), c.group.as_deref(), c.skill.as_deref()];
        let mut key: Vec<String> = of.map(|k| k.unwrap_or_default().to_string()).to_vec();
        key.extend(c.lines.iter().map(|l| form(l)));
        match at.get(&key) {
            None => {
                at.insert(key, out.len());
                out.push(c);
            }
            Some(&i) => {
                if c.source != "enchant" && c.level >= out[i].level {
                    out[i] = c;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn forms() {
        for l in ["+(10-15) to Strength", "+12 to Strength"] {
            assert_eq!(super::form(l), "+# to Strength");
        }
    }
}
