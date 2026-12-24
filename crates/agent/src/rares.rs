//! Rares the engine's item editor could craft: one from a base and its
//! affixes, as `add_item` takes it, and the best the generator finds for a
//! slot. Bases and affixes are the game's, so answers may quote them.

use crate::R;
use crate::text::{LINE_CAP, clean};
use crate::uniques::fits;
use engine::calc_override::Override;
use engine::calculator::{CalcOutput, MiscCalculator};
use engine::item::{AffixSlot, Item};
use engine::item_craft::AffixTable;
use engine::item_data::{Affix, Base};
use engine::item_tools::Range;
use engine::mod_weights::{StatWeight, weighted_ratio};
use engine::parallel::{self, Threads};
use session::Dispatcher;
use session::typed::TypedData;
use std::sync::Arc;

/// The bases tried in a slot for each ranking
const BASES: usize = 2;
/// Which tier of an affix the generator takes, counted from the highest
const TIER: usize = 2;

const TABLES: [(AffixTable, &str); 2] = [
    (AffixTable::Prefixes, "Prefix"),
    (AffixTable::Suffixes, "Suffix"),
];

/// The first free slot of a table, counted from 1
fn free(item: &Item, table: AffixTable) -> Option<usize> {
    let limit = item.affix_table_limit(table) as usize;
    item.affix_slots(table)
        .iter()
        .take(limit)
        .position(|s| s.mod_id == "None")
        .map(|i| i + 1)
}

fn set(item: &mut Item, table: AffixTable, at: usize, id: &str) {
    item.affix_slots_mut(table)[at - 1] = AffixSlot {
        mod_id: id.to_string(),
        range: Some(Range::One(0.5)),
        fractured: false,
    };
}

fn known<'a>(item: &'a Item, id: &str) -> Option<&'a Arc<Affix>> {
    item.affixes.as_ref()?.list.iter().find(|m| m.id == id)
}

/// A rare of a base with affixes by their ids; its label and its text
pub(crate) fn rare(
    data: &TypedData,
    s: &Dispatcher,
    base: &str,
    mods: &[&str],
) -> R<(String, String)> {
    let shown = clean(base, 80, false);
    let base = data
        .game
        .items
        .bases()
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case(base.trim()))
        .ok_or_else(|| format!("no base {shown:?}; search with kind bases finds them"))?;
    let mut item = s.new_rare(&base.name)?;
    if item.rarity != "RARE" || item.affixes.is_none() {
        return Err(format!("a {} can't be a rare", base.name));
    }
    let mut lines = Vec::new();
    for id in mods {
        let id = id.trim();
        let m = known(&item, id).cloned().ok_or_else(|| {
            format!(
                "no affix {:?} of a {}; `best` with the generator `rares` gives some, and search with kind crafts those of an item",
                clean(id, 80, false),
                base.name
            )
        })?;
        let (table, typ) = TABLES
            .into_iter()
            .find(|(_, t)| m.typ.as_deref() == Some(*t))
            .ok_or_else(|| format!("{id} is no prefix or suffix"))?;
        let at = free(&item, table)
            .ok_or_else(|| format!("{id} is one {} too many", typ.to_lowercase()))?;
        let (list, _) = item.affix_options(&data.game.items, Some(typ), table, at)?;
        if !list
            .iter()
            .flatten()
            .any(|x| x.mod_list.iter().any(|x| x == id))
        {
            return Err(format!(
                "{id} can't be on a {} with the affixes before it",
                base.name
            ));
        }
        lines.push(m.lines.join(" / "));
        set(&mut item, table, at, id);
    }
    item.craft(&data.item_context())?;
    let label = if lines.is_empty() {
        format!("rare {}", base.name)
    } else {
        format!("rare {} with {}", base.name, lines.join("; "))
    };
    Ok((clean(&label, LINE_CAP, false), item.build_raw()))
}

/// A rare the generator made for a slot
pub(crate) struct Found {
    pub base: String,
    pub mods: Vec<String>,
    pub item: Item,
}

/// The bases a character can use in a slot: of the armours and weapons, the
/// one of the highest level of each kind; in a weapon slot that holds a
/// weapon only that weapon's type
fn bases<'d>(
    data: &'d TypedData,
    s: &Dispatcher,
    slot: &str,
    worn: Option<&str>,
) -> R<Vec<&'d Arc<Base>>> {
    let build = s.typed_build().ok_or("no build is open")?;
    let out = s.typed_output().ok_or("no build is open")?;
    let level = build.info.character_level;
    let has = |k: &str| out.num(k).unwrap_or(0.0);
    let have = [has("Str"), has("Dex"), has("Int")];
    let mut list: Vec<&Arc<Base>> = Vec::new();
    for b in data.game.items.bases() {
        let r = &b.req;
        let sub = b.sub_type.as_deref();
        if matches!(b.typ.as_str(), "Flask" | "Tincture" | "Graft")
            || matches!(sub, Some("Cluster" | "Charm" | "Timeless" | "Talisman"))
            // Race rewards
            || b.tags.contains("demigods")
            || r.level.is_some_and(|l| l > level)
            || [r.str, r.dex, r.int]
                .iter()
                .zip(have)
                .any(|(r, h)| r.unwrap_or(0.0) > h)
            || worn.is_some_and(|w| b.weapon.is_some() && w != b.typ)
        {
            continue;
        }
        let shell = Item {
            typ: Some(b.typ.clone()),
            base: Some((*b).clone()),
            ..Item::default()
        };
        if !fits(data, s, &shell, slot) {
            continue;
        }
        let same = (b.armour.is_some() || b.weapon.is_some())
            .then(|| {
                list.iter()
                    .position(|x| x.typ == b.typ && x.sub_type == b.sub_type)
            })
            .flatten();
        match same {
            Some(i) if r.level > list[i].req.level => list[i] = b,
            Some(_) => {}
            None => list.push(b),
        }
    }
    Ok(list)
}

/// The best rares for a slot: for each ranking, on each of its best bases,
/// the affix that adds the most, one after the other, up to `affixes`; and
/// how many rares were tried for them
#[allow(clippy::too_many_arguments)]
pub(crate) fn best(
    data: &TypedData,
    s: &Dispatcher,
    calc: &MiscCalculator,
    now: &CalcOutput,
    slot: &str,
    worn: Option<&str>,
    rankings: &[Vec<StatWeight>],
    affixes: usize,
    full_dps: bool,
) -> R<(Vec<Found>, usize)> {
    let ctx = data.item_context();
    let mut blanks: Vec<Item> = Vec::new();
    for b in bases(data, s, slot, worn)? {
        let new = s.new_rare(&b.name)?;
        if new.rarity != "RARE" || new.affixes.is_none() {
            continue;
        }
        // With the anoint and implicits it takes over, as when it is added
        blanks.extend(s.read_item(&new.build_raw())?);
    }
    let outputs = |items: Vec<Item>| -> Vec<Option<CalcOutput>> {
        parallel::map(items, Threads::available(), |item| {
            let ovr = Override {
                rep_item: Some((slot.to_string(), Some(item))),
                ..Override::default()
            };
            calc.calculate(&ovr, full_dps).ok()
        })
    };
    // The objective, then the same against the item as it is: the ratios
    // are capped at twice the build's, where only the second still tells
    let score = |out: &Option<CalcOutput>, of: &CalcOutput, w: &[StatWeight]| -> (f64, f64) {
        let ratio = |base| {
            out.as_ref()
                .map(|out| weighted_ratio(base, out, w))
                .filter(|g| !g.is_nan())
                .unwrap_or(f64::NEG_INFINITY)
        };
        (ratio(now), ratio(of))
    };
    let blank_outs = outputs(blanks.clone());
    let mut tries = blanks.len();
    let mut found: Vec<Found> = Vec::new();
    for w in rankings {
        let scores: Vec<(f64, f64)> = blank_outs.iter().map(|o| score(o, now, w)).collect();
        let mut order: Vec<usize> = (0..blanks.len()).collect();
        order.sort_by(|&a, &b| scores[b].0.total_cmp(&scores[a].0).then(a.cmp(&b)));
        for i in order.into_iter().take(BASES) {
            let Some(mut out) = blank_outs[i].clone() else {
                continue;
            };
            let mut item = blanks[i].clone();
            let mut mods = Vec::new();
            while mods.len() < affixes {
                let mut tried: Vec<(String, Item)> = Vec::new();
                for (table, typ) in TABLES {
                    let Some(at) = free(&item, table) else {
                        continue;
                    };
                    let (list, _) = item.affix_options(&data.game.items, Some(typ), table, at)?;
                    for series in list.iter().flatten() {
                        let n = series.mod_list.len();
                        let id = &series.mod_list[n.saturating_sub(TIER)];
                        let mut new = item.clone();
                        set(&mut new, table, at, id);
                        new.craft(&ctx)?;
                        tried.push((id.clone(), new));
                    }
                }
                tries += tried.len();
                let mut outs = outputs(tried.iter().map(|(_, i)| i.clone()).collect());
                let mut at_best = score(&Some(out.clone()), &out, w);
                let mut best: Option<usize> = None;
                for (k, o) in outs.iter().enumerate() {
                    let g = score(o, &out, w);
                    if g.0 > at_best.0 + 1e-9 || g.0 > at_best.0 - 1e-9 && g.1 > at_best.1 + 1e-9 {
                        (at_best, best) = (g, Some(k));
                    }
                }
                // Nothing left that adds
                let Some(k) = best else { break };
                let Some(new_out) = outs.swap_remove(k) else {
                    break;
                };
                let (id, new) = tried.swap_remove(k);
                (item, out) = (new, new_out);
                mods.push(id);
            }
            let base = item.base_name.clone().unwrap_or_default();
            if !mods.is_empty() && !found.iter().any(|f| f.base == base && f.mods == mods) {
                found.push(Found { base, mods, item });
            }
        }
    }
    Ok((found, tries))
}
