//! The generators: the single moves `best` ranks and `improve` combines,
//! each a list of changes as `apply` takes them. The searches of step 9
//! combine the same moves.
//!
//! Generators that make few moves make them all; those that can reach
//! hundreds first rank them with the misc calculator on all cores (the
//! tree's by node power, `engine::power`; items' by the objective) and
//! keep the best `candidates`. Every move kept is then evaluated exactly;
//! the answer says which were.

use crate::craft::{anointable, anointed};
use crate::{Names, R, cmd};
use engine::calc_override::Override;
use engine::calculator::MiscCalculator;
use engine::item::{Item, ModLine};
use engine::mod_weights::{StatWeight, weighted_ratio};
use engine::parallel::{self, Threads};
use engine::power::{PowerOptions, node_power};
use engine::tree::NodeType;
use serde_json::{Value as J, json};
use session::Dispatcher;
use session::typed::TypedData;

/// The generators, with what each makes
pub(crate) const GENERATORS: &[(&str, &str)] = &[
    (
        "tree",
        "allocates each node within `depth` points with its path; ranked by node power, the best `candidates` kept",
    ),
    (
        "tree_remove",
        "deallocates each allocated node with what depends on it; ranked by node power (least lost first), the best `candidates` kept",
    ),
    (
        "masteries",
        "each other effect of each allocated mastery, and each effect of a mastery next to an allocated node",
    ),
    (
        "supports",
        "each support gem the engine knows in place of each support of a group (`group`, default the main one; `gem` for one of its gems)",
    ),
    (
        "gem_levels",
        "each gem one level higher, and at 20 quality, one at a time",
    ),
    (
        "items_remove",
        "empties each slot of the active set that holds an item, one at a time: what each item is worth, the weakest (least lost) first",
    ),
    (
        "anoints",
        "anoints each notable not allocated or anointed yet on each equipped item that takes an anoint, in place of its anoint or beside it while there is room; ranked by the objective, the best `candidates` kept",
    ),
    (
        "crafts",
        "crafts on each equipped item: the bench mods it has room for (or in place of its crafted mod), eldritch implicits and enchantments, each in its highest tier; ranked by the objective, the best `candidates` kept",
    ),
    (
        "corruptions",
        "each equipped item corrupted with each implicit it can get, which is a gamble in game; ranked by the objective, the best `candidates` kept",
    ),
    (
        "rares",
        "rares made for each slot: on the best two bases the character can use, the affix that adds the most, one after the other, up to `affixes` (default 4)",
    ),
    (
        "uniques",
        "each unique that still drops, in each slot it fits and with each variant, that the character's level and attributes allow; ranked by the objective, the best `candidates` kept",
    ),
];

/// Why no generator changes the configuration
pub(crate) const NO_CONFIG: &str = "the configuration is no move: it sets up the conditions the numbers assume (the enemy, buffs, charges), and changing it makes any build look stronger without changing the build; no search changes it. `assumptions` with a `stat` shows how much a number depends on it";

/// What no generator makes
pub(crate) const NOT_YET: &str = "no generator makes influenced or cluster jewel rares, or mods of essences, fossils and the like; `add_item`, `craft` and `eval` take them, and evaluate_item evaluates a pasted item and its slot's mod weights";

/// A move: changes as `apply` takes them
#[derive(Clone, Debug)]
pub(crate) struct Move {
    pub changes: Vec<J>,
    /// The ranking's estimate of the move, where there is one
    pub estimate: Option<f64>,
    /// How many moves on the same thing and part combine (an item that
    /// takes several anoints); 1 where only one does
    pub room: usize,
}

impl Move {
    pub fn new(change: J, estimate: Option<f64>) -> Move {
        Move {
            changes: vec![change],
            estimate,
            room: 1,
        }
    }
}

/// What a generator made
#[derive(Clone, Debug, Default)]
pub(crate) struct Generated {
    pub moves: Vec<Move>,
    /// The moves it could make, before any ranking kept the best
    pub possible: usize,
    /// How the moves kept were chosen
    pub how: String,
}

impl Generated {
    /// Whether every move the generator could make was kept
    pub fn exhaustive(&self) -> bool {
        self.moves.len() == self.possible
    }
}

/// What a generator takes
#[derive(Clone, Debug)]
pub(crate) struct Options {
    pub depth: f64,
    pub candidates: usize,
    pub group: Option<u64>,
    pub gem: Option<u64>,
    /// How many affixes the rares made get
    pub affixes: usize,
    /// The one slot the generators of items change
    pub slot: Option<String>,
    /// The power stat the tree is ranked by, and whether lower is wanted
    pub rank: StatWeight,
    /// What the generators of item changes rank by: the best of each are
    /// kept in turn
    pub rankings: Vec<Vec<StatWeight>>,
}

/// The moves of a generator on the build the session holds
pub(crate) fn generate(
    kind: &str,
    data: &TypedData,
    names: &mut Names,
    s: &mut Dispatcher,
    o: &Options,
) -> R<Generated> {
    match kind {
        "tree" | "tree_remove" => tree(kind == "tree", data, s, o),
        "masteries" => masteries(s),
        "supports" => supports(names, s, o),
        "gem_levels" => gem_levels(s),
        "items_remove" => items_remove(s, o),
        "anoints" => anoints(data, s, o),
        "crafts" | "corruptions" => crafts(kind == "corruptions", data, s, o),
        "uniques" => uniques(data, s, o),
        "rares" => rares(data, s, o),
        "config" => Err(NO_CONFIG.into()),
        k => Err(format!(
            "no generator {:?}; the generators: {}",
            crate::text::clean(k, 60, false),
            GENERATORS
                .iter()
                .map(|(g, _)| *g)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn tree(add: bool, data: &TypedData, s: &mut Dispatcher, o: &Options) -> R<Generated> {
    let build = s.typed_build().ok_or("no build is open")?;
    let calc_data = data.calc_data();
    let calc = MiscCalculator::new(build, &calc_data)?;
    let powers = node_power(
        &calc,
        &PowerOptions {
            stat: Some(o.rank.stat.clone()),
            // Allocated nodes are at distance 0
            max_depth: Some(if add { o.depth } else { 0.0 }),
            cluster_nodes: Vec::new(),
        },
    )?;
    let spec = &build.spec;
    let sign = if o.rank.weight < 0.0 { -1.0 } else { 1.0 };
    let mut ranked: Vec<(f64, u32)> = Vec::new();
    for (id, p) in &powers.nodes {
        let Some(&i) = spec.index.get(id) else {
            continue;
        };
        let (n, tn) = (&spec.nodes[i], spec.tree_node(i));
        if tn.ascendancy_name.is_some()
            || matches!(
                tn.kind,
                NodeType::ClassStart | NodeType::AscendClassStart | NodeType::Mastery
            )
            || n.alloc != !add
        {
            continue;
        }
        if add && p.distance.is_none_or(|d| d > o.depth) {
            continue;
        }
        let Some(power) = p.power.path_power.or(p.power.single_stat) else {
            continue;
        };
        ranked.push((sign * power, *id));
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let possible = ranked.len();
    let verb = if add { "allocate" } else { "deallocate" };
    let moves = ranked
        .into_iter()
        .take(o.candidates)
        .map(|(p, id)| {
            Move::new(
                json!({ "verb": verb, "nodes": [format!("#{id}")] }),
                Some(sign * p),
            )
        })
        .collect::<Vec<_>>();
    let what = if add {
        format!("{possible} nodes within {} points", o.depth)
    } else {
        format!("{possible} allocated nodes (starts and ascendancy nodes left out)")
    };
    let how = format!(
        "{what}, ranked by node power of {} (the misc calculator, an estimate); the best {} evaluated exactly",
        o.rank.stat.label,
        moves.len()
    );
    Ok(Generated {
        moves,
        possible,
        how,
    })
}

fn masteries(s: &mut Dispatcher) -> R<Generated> {
    let build = s.typed_build().ok_or("no build is open")?;
    let spec = &build.spec;
    let mut moves = Vec::new();
    for (i, n) in spec.nodes.iter().enumerate() {
        let tn = spec.tree_node(i);
        if tn.kind != NodeType::Mastery || !(n.alloc || n.path_dist == 1.0) {
            continue;
        }
        let current = spec.mastery_selections.get(n.id).copied();
        for &effect in &tn.mastery_effects {
            if Some(effect) == current || !spec.tree.mastery_effects.contains_key(&effect.to_bits())
            {
                continue;
            }
            // One mastery's effect is not another's
            let taken = spec
                .mastery_selections
                .iter()
                .any(|(id, e)| *e == effect && id != n.id);
            if taken {
                continue;
            }
            moves.push(Move::new(
                json!({
                    "verb": "set_mastery",
                    "node": format!("#{}", n.id),
                    "effect": effect as u64,
                }),
                None,
            ));
        }
    }
    let possible = moves.len();
    Ok(Generated {
        moves,
        possible,
        how: "every effect of each allocated mastery and of each mastery next to an allocated node, all evaluated exactly".into(),
    })
}

fn supports(names: &mut Names, s: &mut Dispatcher, o: &Options) -> R<Generated> {
    let skills = cmd(s, json!({ "cmd": "skills" }))?;
    let g = o
        .group
        .or_else(|| skills["mainSocketGroup"].as_u64())
        .unwrap_or(1);
    let gems = skills["groups"]
        .get(g.saturating_sub(1) as usize)
        .and_then(|x| x["gems"].as_array())
        .ok_or_else(|| format!("no group {g}; `skills` lists them"))?
        .clone();
    let known = names.gems(s)?.clone();
    let list = cmd(s, json!({ "cmd": "gemList" }))?;
    let in_group: Vec<&str> = gems.iter().filter_map(|x| x["name"].as_str()).collect();
    let supports: Vec<String> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| x["support"] == true)
        .filter_map(|x| x["name"].as_str())
        .filter(|n| known.contains(*n) && !in_group.contains(n))
        .map(String::from)
        .collect();
    let mut moves = Vec::new();
    for (k, gem) in gems.iter().enumerate() {
        let k = k as u64 + 1;
        if gem["support"] != true || o.gem.is_some_and(|w| w != k) {
            continue;
        }
        for name in &supports {
            moves.push(Move::new(
                json!({ "verb": "set_gem", "group": g, "gem": k, "name": name }),
                None,
            ));
        }
    }
    if moves.is_empty() {
        return Err(match o.gem {
            Some(k) => format!("gem {k} of group {g} is no support gem"),
            None => format!("group {g} has no support gems"),
        });
    }
    let possible = moves.len();
    moves.truncate(o.candidates);
    let how = if moves.len() == possible {
        format!(
            "each of {} supports in place of each support of group {g}, all evaluated exactly",
            supports.len()
        )
    } else {
        format!(
            "each of {} supports in place of each support of group {g}: {possible} moves, the first {} (by slot, then name) evaluated; raise `candidates` or name a `gem` for the rest",
            supports.len(),
            moves.len()
        )
    };
    Ok(Generated {
        moves,
        possible,
        how,
    })
}

fn gem_levels(s: &mut Dispatcher) -> R<Generated> {
    let skills = cmd(s, json!({ "cmd": "skills" }))?;
    let mut moves = Vec::new();
    for (g, group) in skills["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if group["enabled"] == false {
            continue;
        }
        for (k, gem) in group["gems"].as_array().into_iter().flatten().enumerate() {
            if gem["enabled"] == false {
                continue;
            }
            let set = |field: &str, v: u64| {
                Move::new(
                    json!({ "verb": "set_gem", "group": g + 1, "gem": k + 1, field: v }),
                    None,
                )
            };
            if let Some(l) = gem["level"].as_u64()
                && l < 21
            {
                moves.push(set("level", l + 1));
            }
            if let Some(q) = gem["quality"].as_u64()
                && q < 20
            {
                moves.push(set("quality", 20));
            }
        }
    }
    let possible = moves.len();
    Ok(Generated {
        moves,
        possible,
        how: "each enabled gem one level higher (up to 21) and at 20 quality, one at a time, all evaluated exactly".into(),
    })
}

fn items_remove(s: &mut Dispatcher, o: &Options) -> R<Generated> {
    let moves: Vec<Move> = equipped(s, o)?
        .into_iter()
        .map(|(slot, _)| Move::new(json!({ "verb": "equip", "slot": slot, "item": null }), None))
        .collect();
    if moves.is_empty() {
        return Err("no item is equipped".into());
    }
    let possible = moves.len();
    Ok(Generated {
        moves,
        possible,
        how: "each equipped slot of the active item set emptied, one at a time, all evaluated exactly: a row's change is what that item adds, so the first rows are the weakest items, the upgrades to look at first; evaluate_item gives a slot's mod weights and checks a replacement".into(),
    })
}

/// Moves that each replace a slot's item, as the misc calculator sees
/// them. When there are more than `candidates`, they are ranked by it: by
/// each of the options' rankings, the best of each kept in turn, so a
/// search over several objectives gets moves for all of them. Ties keep the
/// moves' order.
fn keep_best(
    data: &TypedData,
    s: &Dispatcher,
    o: &Options,
    mut moves: Vec<(Move, String, Item)>,
) -> R<Vec<Move>> {
    if moves.len() <= o.candidates {
        return Ok(moves.into_iter().map(|(m, _, _)| m).collect());
    }
    let build = s.typed_build().ok_or("no build is open")?;
    let calc_data = data.calc_data();
    let calc = MiscCalculator::new(build, &calc_data)?;
    let full_dps = uses_full_dps(o);
    let base = calc.calculate(&Override::default(), full_dps)?;
    let overrides: Vec<Override> = moves
        .iter_mut()
        .map(|(_, slot, item)| Override {
            rep_item: Some((std::mem::take(slot), Some(std::mem::take(item)))),
            ..Override::default()
        })
        .collect();
    // Each ranking's gain; a move the calculator can't do comes last
    let gains: Vec<Vec<f64>> = parallel::map(overrides, Threads::available(), |ovr| {
        let out = calc.calculate(&ovr, full_dps).ok();
        o.rankings
            .iter()
            .map(|w| {
                out.as_ref()
                    .map(|out| weighted_ratio(&base, out, w) - weighted_ratio(&base, &base, w))
                    .filter(|g| !g.is_nan())
                    .unwrap_or(f64::NEG_INFINITY)
            })
            .collect()
    });
    let mut orders: Vec<std::vec::IntoIter<usize>> = (0..o.rankings.len())
        .map(|r| {
            let mut order: Vec<usize> = (0..moves.len()).collect();
            order.sort_by(|&a, &b| gains[b][r].total_cmp(&gains[a][r]).then(a.cmp(&b)));
            order.into_iter()
        })
        .collect();
    let mut kept: Vec<usize> = Vec::new();
    let mut taken = vec![false; moves.len()];
    while kept.len() < o.candidates {
        let before = kept.len();
        for order in &mut orders {
            if kept.len() < o.candidates
                && let Some(i) = order.find(|&i| !taken[i])
            {
                taken[i] = true;
                kept.push(i);
            }
        }
        if kept.len() == before {
            break;
        }
    }
    Ok(kept
        .into_iter()
        .map(|i| {
            let mut m = moves[i].0.clone();
            // With several rankings no one number estimates the move
            if let [g] = gains[i].as_slice() {
                m.estimate = Some(*g);
            }
            m
        })
        .collect())
}

/// How [`keep_best`] chose, for the answer
fn how_kept(what: &str, possible: usize, kept: usize, o: &Options) -> String {
    if kept == possible {
        return format!("{what}: {possible} moves, all evaluated exactly");
    }
    let by = if o.rankings.len() > 1 {
        "each objective in turn"
    } else {
        "the objective"
    };
    format!(
        "{what}: {possible} moves, ranked by {by} with the misc calculator (an estimate); the best {kept} evaluated exactly"
    )
}

fn anoints(data: &TypedData, s: &mut Dispatcher, o: &Options) -> R<Generated> {
    let slots = equipped(s, o)?;
    let build = s.typed_build().ok_or("no build is open")?;
    let ctx = data.item_context();
    let notables = anointable(build.spec.tree);
    let mut moves = Vec::new();
    let mut on = Vec::new();
    for (slot, id) in slots {
        let Some(item) = build.items.item(id) else {
            continue;
        };
        let room = item.anoint_slots();
        let lines = &item.enchant_mod_lines;
        let now: Vec<Option<u32>> = lines
            .iter()
            .map(|l| anointed(build.spec.tree, &l.line).map(|n| n.id))
            .collect();
        // Each anoint of the item (an enchantment that is none stays), and
        // one more while there is room
        let mut at: Vec<usize> = (0..lines.len().min(room))
            .filter(|&i| now[i].is_some())
            .collect();
        if lines.len() < room {
            at.push(lines.len());
        }
        if at.is_empty() {
            continue;
        }
        on.push(slot.clone());
        for n in &notables {
            if build.spec.alloc_nodes.contains(n.id) || now.contains(&Some(n.id)) {
                continue;
            }
            for &i in &at {
                let mut m = Move::new(
                    json!({ "verb": "craft", "slot": slot, "anoint": format!("#{}", n.id) }),
                    None,
                );
                let mut new = item.clone();
                let mut line = ModLine {
                    line: format!("Allocates {}", n.dn),
                    ..ModLine::default()
                };
                line.flags.crafted = true;
                if i < lines.len() {
                    m.changes[0]["index"] = json!(i + 1);
                    new.enchant_mod_lines[i] = line;
                } else {
                    m.room = room - lines.len();
                    new.enchant_mod_lines.push(line);
                }
                moves.push((m, slot.clone(), new));
            }
        }
    }
    if on.is_empty() {
        return Err("no equipped item takes an anoint".into());
    }
    let possible = moves.len();
    if possible > o.candidates {
        // As the editor reads the anointed item
        for (_, _, item) in &mut moves {
            *item = Item::new(&ctx, &item.build_raw(), None, false)?;
        }
    }
    let moves = keep_best(data, s, o, moves)?;
    let how = how_kept(
        &format!(
            "each notable not allocated or anointed yet on {}",
            on.join(", ")
        ),
        possible,
        moves.len(),
        o,
    );
    Ok(Generated {
        moves,
        possible,
        how,
    })
}

/// The crafts of `craft` on each equipped item
fn crafts(corrupt: bool, data: &TypedData, s: &mut Dispatcher, o: &Options) -> R<Generated> {
    let mut moves = Vec::new();
    for (slot, id) in equipped(s, o)? {
        for (c, item) in crate::craft_mods::worthwhile(s, id, corrupt)? {
            let change = json!({ "verb": "craft", "slot": slot, "source": c.source, "mod": c.id });
            moves.push((Move::new(change, None), slot.clone(), item));
        }
    }
    if moves.is_empty() {
        return Err(if corrupt {
            "no equipped item can be corrupted".into()
        } else {
            "no equipped item can be crafted on".into()
        });
    }
    let possible = moves.len();
    let moves = keep_best(data, s, o, moves)?;
    let what = if corrupt {
        "each implicit a corruption can give each equipped item, rolled in the middle; a corruption is a gamble in game, so a row says what one is worth, not that it will come"
    } else {
        "on each equipped item that isn't corrupted or mirrored, the bench mods it has room for (a pasted item's affixes are counted by its lines, so some room may be missed), eldritch implicits, and enchantments of the skills used, each in its highest tier and rolled in the middle; which implicit or enchantment comes is chance in game"
    };
    let how = how_kept(what, possible, moves.len(), o);
    Ok(Generated {
        moves,
        possible,
        how,
    })
}

/// Each unique the character can use in each slot it fits, but not over
/// the same one
fn uniques(data: &TypedData, s: &mut Dispatcher, o: &Options) -> R<Generated> {
    let slots = slots(s, o)?;
    let names: Vec<&str> = slots.iter().map(|(n, _)| n.as_str()).collect();
    let usable = crate::uniques::usable(data, s, &names)?;
    let build = s.typed_build().ok_or("no build is open")?;
    let mut moves = Vec::new();
    for (slot, id) in slots {
        let worn = id
            .and_then(|id| build.items.item(id))
            .and_then(|i| i.title.clone());
        for u in &usable {
            if (worn.is_some() && u.title == worn) || !crate::uniques::fits(data, s, &u.item, &slot)
            {
                continue;
            }
            let mut change = json!({ "verb": "add_item", "unique": u.name, "slot": slot });
            if let Some(v) = u.variant {
                change["variant"] = json!(v);
            }
            moves.push((Move::new(change, None), slot.clone(), u.item.clone()));
        }
    }
    if moves.is_empty() {
        return Err("no unique the character can use fits".into());
    }
    let possible = moves.len();
    let moves = keep_best(data, s, o, moves)?;
    let what = "each unique that still drops, with rolls in the middle and each variant of now (the first choice, where it has several), in each slot it fits, that the character's level and attributes allow now";
    let how = how_kept(what, possible, moves.len(), o);
    Ok(Generated {
        moves,
        possible,
        how,
    })
}

/// Rares put together for each slot
fn rares(data: &TypedData, s: &mut Dispatcher, o: &Options) -> R<Generated> {
    let slots = slots(s, o)?;
    let build = s.typed_build().ok_or("no build is open")?;
    let calc_data = data.calc_data();
    let calc = MiscCalculator::new(build, &calc_data)?;
    let full_dps = uses_full_dps(o);
    let now = calc.calculate(&Override::default(), full_dps)?;
    let mut moves = Vec::new();
    let mut possible = 0;
    for (slot, id) in slots {
        let worn = id
            .and_then(|id| build.items.item(id))
            .and_then(|i| i.base.as_ref())
            .filter(|b| b.weapon.is_some())
            .map(|b| b.typ.as_str());
        let (found, tries) = crate::rares::best(
            data,
            s,
            &calc,
            &now,
            &slot,
            worn,
            &o.rankings,
            o.affixes,
            full_dps,
        )?;
        // Those tried on the way too: a rare not kept may be better
        possible += tries;
        for f in found {
            let change =
                json!({ "verb": "add_item", "base": f.base, "mods": f.mods, "slot": slot });
            moves.push((Move::new(change, None), slot.clone(), f.item));
        }
    }
    if moves.is_empty() {
        return Err("no rare the character can use adds to the objective".into());
    }
    let moves = keep_best(data, s, o, moves)?;
    let what = format!(
        "rares with up to {} affixes, put together for each slot one affix at a time by the misc calculator, on the two best bases the character can use now, each affix in its second-highest tier and rolled in the middle, no influence or crafted mods: what to look for, not every rare there is",
        o.affixes
    );
    let how = how_kept(&what, possible, moves.len(), o);
    Ok(Generated {
        moves,
        possible,
        how,
    })
}

fn uses_full_dps(o: &Options) -> bool {
    o.rankings
        .iter()
        .flatten()
        .any(|w| w.stat.stat.as_deref() == Some("FullDPS"))
}

/// The slots shown of the active item set, or the one asked for, with the
/// id of the item each holds
fn slots(s: &mut Dispatcher, o: &Options) -> R<Vec<(String, Option<f64>)>> {
    if let Some(slot) = &o.slot {
        crate::write::check_slot(s, slot)?;
    }
    let items = cmd(s, json!({ "cmd": "items" }))?;
    Ok(items["slots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| x["shown"] == true)
        .filter_map(|x| Some((x["name"].as_str()?.to_string(), x["item"].as_f64())))
        .filter(|(n, _)| o.slot.as_ref().is_none_or(|w| w == n))
        .collect())
}

/// Those that hold an item
pub(crate) fn equipped(s: &mut Dispatcher, o: &Options) -> R<Vec<(String, f64)>> {
    Ok(slots(s, o)?
        .into_iter()
        .filter_map(|(n, id)| Some((n, id?)))
        .collect())
}
