//! The passive tree of the calculation with the items: the part of
//! `calcs.initEnv` (`Modules/CalcSetup.lua`) after the items, which merges
//! the item database into the player's, allocates the passives items grant
//! (anoints, Forbidden Flame and Flesh) and adds the mods of the allocated
//! nodes with the radius jewels. When that gives jewels more functions
//! (`ExtraJewelFunc`), upstream runs `initEnv` again with them, and
//! [`setup`] sets the items and the tree up again.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use crate::calc_items::{ItemsInput, ItemsSetup, setup_items};
use crate::calc_setup::{NodeMods, build_mod_list_for_node_list};
use crate::mods::list::{Precision, on_store};
use crate::mods::tag::TagKind;
use crate::mods::{Mod, ModType, ModValue, Mods, Store, Sym};
use crate::spec::{PassiveSpec, SpecNode};
use crate::tree::PassiveTree;
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

pub type Result<T> = std::result::Result<T, String>;

/// The allocated nodes and their mods
#[derive(Clone, Debug)]
pub struct TreeSetup {
    /// `env.grantedPassives`
    pub granted_passives: BTreeSet<u32>,
    /// The allocated nodes' mods, added to `env.modDB`
    pub mods: Vec<Mod>,
    /// Each allocated node's own mods
    pub node_mods: Vec<(u32, NodeMods)>,
}

/// `env.modDB` as the items and the tree leave it, with the items and the
/// tree
#[derive(Clone, Debug)]
pub struct EnvSetup {
    pub mod_db: Store,
    pub items: ItemsSetup,
    pub tree: TreeSetup,
}

/// `modDB:List(nil, name)`
fn db_list(db: &Store, name: &str) -> Result<Vec<ModValue>> {
    on_store(db.clone(), |q, id| q.list(id, None, &[Sym::new(name)]))
}

/// What the items add to `env.modDB`, then `mergeDB(env.modDB,
/// env.itemModDB)`
fn merge_items(db: &mut Store, items: &ItemsSetup) {
    for m in &items.player_mods {
        db.add(m.clone());
    }
    for (k, v) in &items.player_multipliers {
        db.multipliers.insert(*k, *v);
    }
    if let Mods::Db(by_name) = &items.item_db.mods {
        for list in by_name.values() {
            for m in list {
                db.add(m.clone());
            }
        }
    }
    for (k, v) in &items.item_db.conditions {
        db.conditions.insert(*k, *v);
    }
    for (k, v) in &items.item_db.multipliers {
        db.multipliers.insert(*k, *v);
    }
}

/// A tree's node as one of the spec's, after them: its index. A node
/// already allocated under the id is another.
fn push_tree_node<'t>(
    spec: &mut Cow<PassiveSpec<'t>>,
    tree: &PassiveTree,
    id: u32,
) -> Option<usize> {
    let node = SpecNode::synthetic(tree.node(id)?.clone(), vec![]);
    let spec = spec.to_mut();
    spec.nodes.push(node);
    Some(spec.nodes.len() - 1)
}

/// The passives the player's mods grant, and the tree's mods with them
pub fn setup_tree(
    input: &ItemsInput,
    db: &Store,
    items: &mut ItemsSetup,
    precision: &dyn Precision,
) -> Result<TreeSetup> {
    let mut spec = Cow::Borrowed(input.spec);
    let tree = spec.tree;
    let latest = input.latest_tree;
    // `env.allocNodes`: each node's index in the spec, by id
    let mut alloc = input.alloc.clone();
    let removed = |id: u32| input.ovr.remove_granted.contains(&id);
    let mut granted_passives = BTreeSet::new();
    // Anoints and the like
    let from_nodes = crate::mods::list::list(input.node_mods, "GrantedPassive")?;
    for passive in db_list(db, "GrantedPassive")?.into_iter().chain(from_nodes) {
        let ModValue::Str(name) = passive else {
            continue;
        };
        let own = tree
            .notable_map
            .get(&*name)
            .or_else(|| tree.ascendancy_map.get(&*name));
        let (from, id) = match (own, latest.ascendancy_map.get(&*name)) {
            (Some(&id), _) => (tree, id),
            (None, Some(&id)) => (latest, id),
            (None, None) => continue,
        };
        if removed(id) {
            continue;
        }
        // The spec's node, which a jewel may have conquered, else the tree's
        let i = match spec.index.get(&id).filter(|_| own.is_some()) {
            Some(&i) => i,
            None => match push_tree_node(&mut spec, from, id) {
                Some(i) => i,
                None => continue,
            },
        };
        alloc.insert(id, i);
        granted_passives.insert(id);
        items.extra_radius_nodes.remove(id);
    }
    // An ascendancy node both Forbidden Flame and Flesh name, for the
    // class they are both for
    let class_name = spec
        .cur_class_id
        .and_then(|c| tree.classes.iter().find(|(id, _)| *id == c))
        .map(|(_, c)| c.name.to_string());
    let restricted = |k: &str| items.class_restrictions.get(k).cloned();
    let both_for_class = class_name.is_some()
        && restricted("ForbiddenFlesh") == class_name
        && restricted("ForbiddenFlame") == class_name;
    let mut matched: HashMap<String, (Option<ModValue>, bool)> = HashMap::new();
    for v in db_list(db, "GrantedAscendancyNode")? {
        let ModValue::Record(r) = &v else {
            continue;
        };
        let name = match r.get("name") {
            Some(ModValue::Str(s)) => s.to_string(),
            _ => String::new(),
        };
        let side = r.get("side").cloned();
        match matched.get_mut(&name) {
            Some((s, done)) if *s != side && !*done => {
                *done = true;
                let node = match tree.ascendancy_map.get(&*name) {
                    Some(&id) => Some((tree, id)),
                    None => latest.ascendancy_map.get(&*name).map(|&id| (latest, id)),
                };
                // The tree's node, also where the spec's is another
                if let Some((from, id)) = node
                    && !removed(id)
                    && both_for_class
                    && let Some(i) = push_tree_node(&mut spec, from, id)
                {
                    alloc.insert(id, i);
                    granted_passives.insert(id);
                }
            }
            _ => {
                matched.insert(name, (side, false));
            }
        }
    }
    let nodes: Vec<usize> = alloc.iter().map(|(_, &i)| i).collect();
    let extra: Vec<usize> = items
        .extra_radius_nodes
        .iter()
        .filter_map(|(id, _)| spec.index.get(&id).copied())
        .collect();
    let (mods, node_mods) = build_mod_list_for_node_list(
        &spec,
        &nodes,
        &alloc,
        &mut items.radius_jewels,
        &extra,
        true,
        precision,
    )?;
    Ok(TreeSetup {
        granted_passives,
        mods,
        node_mods,
    })
}

/// `override.extraJewelFuncs`: the mods of `env.modDB:Tabulate("LIST", nil,
/// "ExtraJewelFunc")`. Their conditions are that the jewel is not unique,
/// which hold without a jewel.
fn extra_jewel_funcs(db: &Store) -> Result<Vec<Mod>> {
    let Mods::Db(by_name) = &db.mods else {
        return Ok(vec![]);
    };
    let mut out = Vec::new();
    for m in by_name
        .get(&Sym::new("ExtraJewelFunc"))
        .into_iter()
        .flatten()
    {
        if m.typ != ModType::List {
            continue;
        }
        for t in &m.tags {
            match &t.kind {
                TagKind::ItemCondition(c) if c.neg && !c.all_slots && !c.both_slots => {}
                _ => return Err(format!("extra jewel function tag {t:?}")),
            }
        }
        out.push(m.clone());
    }
    Ok(out)
}

/// The items and the tree on the player's database before them
pub fn setup(base: &Store, input: &ItemsInput, precision: &dyn Precision) -> Result<EnvSetup> {
    let mut items = setup_items(input)?;
    let mut db = base.clone();
    merge_items(&mut db, &items);
    let tree = setup_tree(input, &db, &mut items, precision)?;
    for m in &tree.mods {
        db.add(m.clone());
    }
    if input.extra_jewel_funcs.is_empty() {
        let extra = extra_jewel_funcs(&db)?;
        if !extra.is_empty() {
            let again = ItemsInput {
                extra_jewel_funcs: &extra,
                ..*input
            };
            return setup(base, &again, precision);
        }
    }
    Ok(EnvSetup {
        mod_db: db,
        items,
        tree,
    })
}
