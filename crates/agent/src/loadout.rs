//! Loadouts in a build's XML: which ones a change touched, so the history
//! can name them, and one taken back alone from another version.
//!
//! A loadout is a tree with an item, skill and config set, found by their
//! names (the session's `loadouts`). A set that is the only one of its kind
//! is every loadout's. The XML is read as the engine writes it: one element
//! a line, a section's parts indented with two tabs, `<` escaped in text.

use crate::version::content_hash;
use crate::{R, cmd};
use serde_json::{Value as J, json};
use session::Dispatcher;
use std::ops::Range;

/// The kinds of sets, each with its section and element
const SETS: [(&str, &str, &str, &str); 3] = [
    ("gear", "item", "Items", "ItemSet"),
    ("gems", "skill", "Skills", "SkillSet"),
    ("config", "config", "Config", "ConfigSet"),
];

/// A loadout's name, its tree (from 1) and the ids of its sets as the XML
/// writes them, in the order of [`SETS`]
#[derive(Clone, Debug)]
struct Loadout {
    name: String,
    spec: usize,
    sets: [Option<String>; 3],
}

fn list(s: &mut Dispatcher) -> R<Vec<Loadout>> {
    let v = cmd(s, json!({ "cmd": "loadouts" }))?;
    let id = |l: &J, k: &str| l[k].as_f64().map(|n| n.to_string());
    Ok(v["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| {
            Some(Loadout {
                name: l["name"].as_str()?.into(),
                spec: l["spec"].as_u64()? as usize,
                sets: SETS.map(|(_, k, _, _)| id(l, k)),
            })
        })
        .collect())
}

/// Where a section's parts of one kind are in the XML, in order
fn parts(xml: &str, section: &str, tag: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut here, mut open, mut at) = (false, None, 0);
    let (start, end) = (format!("\t\t<{tag}"), format!("\t\t</{tag}>"));
    for line in xml.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        if let Some(t) = text.strip_prefix("\t<") {
            here = t
                .strip_prefix(section)
                .is_some_and(|r| r.starts_with([' ', '>', '/']));
        } else if let Some(from) = open {
            if text == end {
                out.push(from..at + line.len());
                open = None;
            }
        } else if here
            && text
                .strip_prefix(&start)
                .is_some_and(|r| r.starts_with([' ', '>', '/']))
        {
            if text.ends_with("/>") {
                out.push(at..at + line.len());
            } else {
                open = Some(at);
            }
        }
        at += line.len();
    }
    out
}

/// Where an attribute's value is in an element's first line
fn attr_at(part: &str, name: &str) -> Option<Range<usize>> {
    let line = part.lines().next()?;
    let from = line.find(&format!(" {name}=\""))? + name.len() + 3;
    Some(from..from + line[from..].find('"')?)
}

fn attr<'a>(part: &'a str, name: &str) -> Option<&'a str> {
    attr_at(part, name).map(|r| &part[r])
}

/// The part with an attribute set to `value`, as XML writes it
fn with_attr(part: &str, name: &str, value: &str) -> String {
    let mut part = part.to_string();
    match attr_at(&part, name) {
        Some(at) => part.replace_range(at, value),
        None => {
            let line = part.lines().next().unwrap_or_default();
            let from = line.find('<').unwrap_or(0);
            let end = line[from..]
                .find([' ', '>', '/'])
                .map_or(line.len(), |i| from + i);
            part.insert_str(end, &format!(" {name}=\"{value}\""));
        }
    }
    part
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The items a tree's sockets or an item set refer to, by where their ids
/// are in the part
fn item_ids(part: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = part[at..].find(" itemId=\"") {
        let from = at + i + 9;
        let end = from + part[from..].find('"').unwrap_or(0);
        if &part[from..end] != "0" {
            out.push(from..end);
        }
        at = end;
    }
    out
}

/// The items by id, each without its id: two of the same text are equal
fn items(xml: &str) -> Vec<(&str, String)> {
    parts(xml, "Items", "Item")
        .into_iter()
        .filter_map(|r| {
            let part = &xml[r];
            Some((attr(part, "id")?, with_attr(part, "id", "")))
        })
        .collect()
}

/// A line of a part as compared; `None` for one that says nothing. What the
/// engine fills in once a set is shown is left out, so choosing another
/// loadout changes none.
fn telling(line: &str) -> Option<String> {
    let tag = line.trim_start();
    if tag.starts_with("<Placeholder ") || tag.starts_with("<SocketIdURL itemPbURL=\"\"") {
        return None;
    }
    if !tag.starts_with("<Gem ") {
        return Some(line.into());
    }
    let mut line = line.replace(" count=\"nil\"", " count=\"1\"");
    let mut filled = vec!["enableGlobal1", "enableGlobal2"];
    // The skill says which gem it is; one an item grants gets the rest
    if attr(&line, "skillId").is_some_and(|v| !v.is_empty() && v != "nil") {
        filled.extend(["nameSpec", "gemId", "variantId"]);
    }
    for name in filled {
        if let Some(r) = attr_at(&line, name) {
            // With ` name="` and `"`
            line.replace_range(r.start - name.len() - 3..r.end + 1, "");
        }
    }
    Some(line)
}

/// A part as compared: without what the engine works out itself, and each
/// item by its text, whatever its id
fn content(part: &str, items: &[(&str, String)]) -> String {
    let mut text: String = part
        .lines()
        .filter_map(telling)
        .flat_map(|l| [l, "\n".into()])
        .collect();
    for r in item_ids(&text).into_iter().rev() {
        let item = items.iter().find(|(id, _)| *id == &text[r.clone()]);
        let hash = item.map_or(0, |(_, i)| content_hash(i.as_bytes()));
        text.replace_range(r, &hash.to_string());
    }
    text
}

/// Each loadout with what stands for its content: its tree, its sets and
/// the items in them
pub(crate) fn contents(s: &mut Dispatcher, xml: &str) -> Vec<(String, u64)> {
    let Ok(list) = list(s) else { return vec![] };
    let items = items(xml);
    let content = |part: &str| content(part, &items);
    let specs = parts(xml, "Tree", "Spec");
    let sets = SETS.map(|(_, _, section, tag)| parts(xml, section, tag));
    list.into_iter()
        .map(|l| {
            let mut text = specs
                .get(l.spec.wrapping_sub(1))
                .map(|r| content(&xml[r.clone()]))
                .unwrap_or_default();
            for (id, sets) in l.sets.iter().zip(&sets) {
                let set = sets
                    .iter()
                    .find(|r| attr(&xml[(*r).clone()], "id") == id.as_deref());
                if let Some(r) = set {
                    text += &content(&xml[r.clone()]);
                }
            }
            (l.name, content_hash(text.as_bytes()))
        })
        .collect()
}

/// The loadouts that changed or are new; none for a build of one loadout,
/// which needs no telling apart
pub(crate) fn changed(before: &[(String, u64)], after: &[(String, u64)]) -> Vec<String> {
    if after.len() < 2 {
        return vec![];
    }
    after
        .iter()
        .filter(|l| !before.contains(l))
        .map(|(name, _)| name.clone())
        .collect()
}

/// The build `now` with the loadout `name` as it was in the build `old`,
/// and the parts left as they are because other loadouts use them too.
/// Everything else stays. Items it had that are gone are added again.
pub(crate) fn take_back(
    (now_s, now): (&mut Dispatcher, &str),
    (old_s, old): (&mut Dispatcher, &str),
    name: &str,
) -> R<(String, Vec<&'static str>)> {
    let old_list = list(old_s)?;
    let was = old_list
        .iter()
        .find(|l| l.name == name)
        .ok_or("that version has no loadout of this name")?;
    let now_list = list(now_s)?;
    let is = now_list.iter().find(|l| l.name == name);
    let mut out = now.to_string();

    // The part as `now` can take it: its items by their ids there
    let old_items = items(old);
    let there_items = items(now);
    // Whether two sets or trees are the same but for their names and ids
    let same = |from: &str, there: &str| {
        let bare = |p: &str| with_attr(&with_attr(p, "id", ""), "title", "");
        content(&bare(from), &old_items) == content(&bare(there), &there_items)
    };
    let mut now_items: Vec<(String, String)> = items(now)
        .into_iter()
        .map(|(id, text)| (id.to_string(), text))
        .collect();
    let mut added = Vec::new();
    let mut take = |part: &str| {
        let mut part = part.to_string();
        for r in item_ids(&part).into_iter().rev() {
            let item = old_items.iter().find(|(id, _)| *id == &part[r.clone()]);
            let id = match item {
                // One that was no item then either
                None => "0".to_string(),
                Some((_, text)) => match now_items.iter().find(|(_, t)| t == text) {
                    Some((id, _)) => id.clone(),
                    None => {
                        let id = free_id(now_items.iter().map(|(id, _)| id.as_str()));
                        added.push(with_attr(text, "id", &id));
                        now_items.push((id.clone(), text.clone()));
                        id
                    }
                },
            };
            part.replace_range(r, &id);
        }
        part
    };

    let mut kept = Vec::new();
    // From the last section to the first, so places found stay right
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for (i, (what, _, section, tag)) in SETS.into_iter().enumerate() {
        let old_sets = parts(old, section, tag);
        let now_sets = parts(now, section, tag);
        let by_id = |xml: &str, sets: &[Range<usize>], id: &Option<String>| {
            sets.iter()
                .find(|r| attr(&xml[(*r).clone()], "id") == id.as_deref())
                .cloned()
        };
        let Some(from) = by_id(old, &old_sets, &was.sets[i]) else {
            continue;
        };
        let from = &old[from];
        // The only set of its kind is every loadout's
        let id = match is {
            Some(is) => is.sets[i].clone(),
            None if now_sets.len() == 1 => {
                let only = &now[now_sets[0].clone()];
                let title = attr(only, "title").unwrap_or("Default");
                // Beside a second one the others need it by its name
                let named = now_list.iter().all(|l| escape(&l.name) == title);
                match named && old_sets.len() > 1 {
                    true => None,
                    false => attr(only, "id").map(String::from),
                }
            }
            None => None,
        };
        match by_id(now, &now_sets, &id) {
            Some(to) => {
                let there = &now[to.clone()];
                let shared = now_list
                    .iter()
                    .any(|l| l.name != name && l.sets[i].as_deref() == id.as_deref());
                if same(from, there) {
                    continue;
                }
                if shared {
                    kept.push(what);
                    continue;
                }
                let mut part = take(&with_attr(from, "id", id.as_deref().unwrap_or("1")));
                match attr(there, "title") {
                    Some(t) => part = with_attr(&part, "title", t),
                    // Without one it is `Default`
                    None if attr(&part, "title").is_some() => {
                        part = with_attr(&part, "title", "Default");
                    }
                    None => {}
                }
                edits.push((to, part));
            }
            None => {
                let ids = now_sets.iter().filter_map(|r| attr(&now[r.clone()], "id"));
                let part = take(&with_attr(from, "id", &free_id(ids)));
                let end = now_sets.last().ok_or("the build has no sets")?.end;
                edits.push((end..end, with_attr(&part, "title", &escape(name))));
            }
        }
    }
    let old_specs = parts(old, "Tree", "Spec");
    let now_specs = parts(now, "Tree", "Spec");
    let from = old_specs
        .get(was.spec.wrapping_sub(1))
        .ok_or("that version has no tree of this loadout")?;
    let from = &old[from.clone()];
    let shared = is.is_some_and(|is| {
        let mut others = now_list.iter().filter(|l| l.name != name);
        others.any(|l| l.spec == is.spec)
    });
    match is.and_then(|l| now_specs.get(l.spec.wrapping_sub(1))) {
        Some(to) if same(from, &now[to.clone()]) => {}
        Some(_) if shared => kept.push("tree"),
        Some(to) => edits.push((to.clone(), take(from))),
        None => {
            let end = now_specs.last().ok_or("the build has no tree")?.end;
            edits.push((end..end, take(from)));
        }
    }
    if !added.is_empty() {
        let at = match parts(now, "Items", "Item").last() {
            Some(r) => r.end,
            None => {
                parts(now, "Items", "ItemSet")
                    .first()
                    .ok_or("the build has no item set")?
                    .start
            }
        };
        edits.push((at..at, added.concat()));
    }
    edits.sort_by_key(|(r, _)| std::cmp::Reverse((r.start, r.end)));
    for (at, part) in edits {
        out.replace_range(at, &part);
    }
    Ok((out, kept))
}

fn free_id<'a>(ids: impl Iterator<Item = &'a str>) -> String {
    let max = ids.filter_map(|id| id.parse::<u64>().ok()).max();
    (max.unwrap_or(0) + 1).to_string()
}
