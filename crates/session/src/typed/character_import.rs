//! `importCharacter`: a character, as JSON in the form of GGG's documented
//! API (its `Character`), imported as upstream's Import tab does
//! (`ImportTab:ImportPassiveTreeAndJewels`,
//! `ImportTab:ImportItemsAndSkills`, `GuessMainSocketGroup` and the Animate
//! Guardian's item set). The items are read in
//! [`character_items`](super::character_items). Nothing here downloads
//! one: the caller has the JSON.
//!
//! The JSON is from outside: its size and lists are bounded, what it has of
//! the wrong kind is an error, and the import works on a copy of the build,
//! so one that fails changes nothing.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::character_items::{Skipped, list, one_line, opt, opt_number, opt_text};
use super::item_sets::SetKind;
use super::{Result, TypedSession};
use engine::config::Val;
use engine::pat;
use engine::skills::{GemInstance, SocketGroup, update_socket_groups};
use engine::spec::{ImportedGraphs, ImportedNode};
use serde_json::{Value as J, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

/// The largest JSON taken: a character with a full inventory has far less,
/// and one of this size fits in a request to the host
pub const MAX_JSON: usize = 4 << 20;
const MAX_ITEMS: usize = 256;
const MAX_NODES: usize = 4096;

const GUARD_ITEM_SET: &str = "Animate Guardian";

/// What to import, and what of the build it replaces: the check boxes of
/// upstream's Import tab, with their defaults
#[derive(Clone, Copy, Debug)]
pub struct ImportOptions {
    /// Passive Tree and Jewels
    pub tree: bool,
    /// Items and Skills
    pub items: bool,
    /// Delete all equipped jewels
    pub delete_jewels: bool,
    /// Delete all equipped items
    pub clear_items: bool,
    /// Delete all existing skills
    pub clear_skills: bool,
    /// Ignore items and skills in weapon swap
    pub ignore_weapon_swap: bool,
}

impl ImportOptions {
    /// The options of a request
    pub fn read(req: &J) -> Result<ImportOptions> {
        let get = |key: &str, default: bool| match opt(req, key) {
            None => Ok(default),
            Some(J::Bool(b)) => Ok(*b),
            Some(_) => Err(format!("{key} is true or false")),
        };
        let o = ImportOptions {
            tree: get("tree", true)?,
            items: get("items", true)?,
            delete_jewels: get("deleteJewels", true)?,
            clear_items: get("clearItems", true)?,
            clear_skills: get("clearSkills", true)?,
            ignore_weapon_swap: get("ignoreWeaponSwap", false)?,
        };
        if !o.tree && !o.items {
            return Err("nothing to import: the tree, the items or both".into());
        }
        Ok(o)
    }
}

/// A character's JSON, read as far as its frame
#[derive(Clone, Debug)]
pub struct Character {
    json: J,
    name: String,
    class: String,
    level: Option<f64>,
}

impl Character {
    /// Reads the JSON: the character, or the API's answer with it
    pub fn parse(text: &str) -> Result<Character> {
        if text.len() > MAX_JSON {
            return Err(format!(
                "the character's JSON is larger than {} MB",
                MAX_JSON >> 20
            ));
        }
        let mut json: J =
            serde_json::from_str(text).map_err(|e| format!("not a character's JSON: {e}"))?;
        if json["character"].is_object() {
            json = json["character"].take();
        }
        let class = opt_text(&json, "class")?.filter(|_| json.is_object());
        let Some(class) = class else {
            return Err("not a character's JSON: it has no class".into());
        };
        let level = opt_number(&json, "level")?;
        if level.is_some_and(|l| !(1.0..=100.0).contains(&l) || l.fract() != 0.0) {
            return Err("level is not a level from 1 to 100".into());
        }
        Ok(Character {
            name: opt_text(&json, "name")?.unwrap_or_default(),
            class,
            level,
            json,
        })
    }

    /// The character's name, on one line: text from outside
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The name when it is one the game could have given, so without
    /// spaces or punctuation: a label that agents read can have it
    pub fn plain_name(&self) -> Option<&str> {
        let ok = |c: char| c.is_alphanumeric() || c == '_';
        let n = self.name.chars().count();
        ((1..=23).contains(&n) && self.name.chars().all(ok)).then_some(&self.name)
    }

    /// Checks for the parts an import needs
    fn check(&self, o: &ImportOptions) -> Result<()> {
        if o.tree && !self.json["passives"]["hashes"].is_array() {
            return Err("the character has no passive tree (passives.hashes)".into());
        }
        if o.items && !self.json["equipment"].is_array() {
            return Err("the character has no items (equipment)".into());
        }
        Ok(())
    }
}

/// A dictionary's entries, none when it is not there. GGG's API writes an
/// empty one as an empty list
fn entries<'a>(o: &'a J, key: &str) -> Result<Vec<(&'a String, &'a J)>> {
    match opt(o, key) {
        None => Ok(vec![]),
        Some(J::Array(l)) if l.is_empty() => Ok(vec![]),
        Some(J::Object(m)) if m.len() <= MAX_NODES => Ok(m.iter().collect()),
        Some(J::Object(_)) => Err(format!("{key} has more than {MAX_NODES} entries")),
        Some(_) => Err(format!("{key} is not a dictionary")),
    }
}

/// A passive node's id
fn node_id(v: &J, key: &str) -> Result<u32> {
    (v.as_u64().and_then(|n| u32::try_from(n).ok()))
        .ok_or_else(|| format!("{key} has something else than a node's id"))
}

/// A dictionary's entries by node id, in order
fn by_node<'a>(o: &'a J, key: &str) -> Result<BTreeMap<u32, &'a J>> {
    let read = |(k, v): (&String, &'a J)| {
        let id = k.parse::<u32>();
        id.map(|id| (id, v))
            .map_err(|_| format!("{key} has something else than a node's id"))
    };
    entries(o, key)?.into_iter().map(read).collect()
}

fn nodes(o: &J, key: &str) -> Result<Vec<u32>> {
    let l = list(o, key, MAX_NODES)?;
    l.iter().map(|v| node_id(v, key)).collect()
}

/// `jewel_data` and `hashes_ex`: the cluster jewels' nodes
fn imported_graphs(passives: &J) -> Result<ImportedGraphs> {
    let mut graphs = ImportedGraphs {
        allocated: nodes(passives, "hashes_ex")?,
        ..ImportedGraphs::default()
    };
    let text = |v: &J| (v.as_str().map(String::from)).or_else(|| v.as_u64().map(|n| n.to_string()));
    for (_, jewel) in entries(passives, "jewel_data")? {
        let Some(graph) = opt(jewel, "subgraph") else {
            continue;
        };
        for (id, g) in entries(graph, "groups")? {
            let nodes = list(g, "nodes", MAX_NODES)?;
            graphs.groups.push((
                id.clone(),
                text(&g["proxy"]).unwrap_or_default(),
                nodes.iter().filter_map(text).collect(),
            ));
        }
        for (id, n) in entries(graph, "nodes")? {
            graphs.nodes.push(ImportedNode {
                id: id.clone(),
                group: text(&n["group"]).unwrap_or_default(),
                orbit_index: opt_number(n, "orbitIndex")?,
                is_mastery: n["isMastery"] == true,
                is_keystone: n["isKeystone"] == true,
            });
        }
    }
    Ok(graphs)
}

/// `getSocketGroupReimportKey`: the groups that are the same when imported
/// again
fn reimport_key(g: &SocketGroup) -> (String, String, Vec<String>) {
    (
        g.slot.clone().unwrap_or_default(),
        g.source.clone().unwrap_or_default(),
        g.gem_list
            .iter()
            .map(|g| g.name_spec.to_lowercase())
            .collect(),
    )
}

/// `applySocketGroupReimportState`: the user's choices of the group before
fn restore_group(g: &mut SocketGroup, old: &SocketGroup) {
    g.enabled = old.enabled;
    g.include_in_full_dps = old.include_in_full_dps;
    g.group_count = old.group_count;
    g.label = old.label.clone();
    g.main_active_skill = old.main_active_skill;
    g.main_active_skill_calcs = old.main_active_skill_calcs;
    for (gem, o) in g.gem_list.iter_mut().zip(&old.gem_list) {
        *gem = GemInstance {
            enabled: o.enabled,
            count: o.count,
            skill_part: o.skill_part,
            skill_part_calcs: o.skill_part_calcs,
            skill_stage_count: o.skill_stage_count,
            skill_stage_count_calcs: o.skill_stage_count_calcs,
            skill_mine_count: o.skill_mine_count,
            skill_mine_count_calcs: o.skill_mine_count_calcs,
            skill_minion: o.skill_minion.clone(),
            skill_minion_calcs: o.skill_minion_calcs.clone(),
            skill_minion_item_set: o.skill_minion_item_set,
            skill_minion_item_set_calcs: o.skill_minion_item_set_calcs,
            skill_minion_skill: o.skill_minion_skill,
            skill_minion_skill_calcs: o.skill_minion_skill_calcs,
            enable_global1: o.enable_global1,
            enable_global2: o.enable_global2,
            global2_unset: o.global2_unset,
            ..gem.clone()
        };
    }
}

impl<'d> TypedSession<'d> {
    /// The import: the items and skills first, as upstream imports both.
    /// Run on a copy of the build, as an error leaves this one half done
    pub fn import_character(&mut self, c: &Character, o: &ImportOptions) -> Result<J> {
        c.check(o)?;
        let mut skipped = Skipped::new();
        self.deferred(|s| {
            if o.items {
                s.import_items_and_skills(c, o, &mut skipped)?;
            }
            if o.tree {
                s.import_tree_and_jewels(c, o, &mut skipped)?;
            }
            // Upstream leaves what the configuration takes from the level
            // (the enemies') until an option changes
            s.build
                .build_config_mods(&s.data.game.config, &s.data.parser)?;
            s.config_mods_built();
            s.rebuild()
        })?;
        Ok(json!({ "name": c.name, "skipped": skipped }))
    }

    /// `configTab:UpdateLevel()` and the level box's text; the options that
    /// use the level are built at the import's end
    fn set_imported_level(&mut self, level: f64) {
        self.build.info.character_level = level;
        self.controls.level.text = pat::num(level);
    }

    /// Deletes the items the slots hold
    fn delete_equipped(&mut self, jewels: bool) -> Result<()> {
        let equipped: Vec<f64> = (self.build.items.ordered_slots.iter())
            .filter(|s| s.sel_item_id != 0.0 && s.node_id.is_some() == jewels)
            .map(|s| s.sel_item_id)
            .collect();
        for id in equipped {
            if self.build.items.item(id).is_none() {
                continue;
            }
            if jewels {
                Arc::make_mut(&mut self.build.spec).ignore_allocating_subgraph = true;
            }
            self.delete_item(id)?;
        }
        Ok(())
    }

    /// `ImportPassiveTreeAndJewels(charData, deleteJewels)`
    fn import_tree_and_jewels(
        &mut self,
        c: &Character,
        o: &ImportOptions,
        skipped: &mut Skipped,
    ) -> Result<()> {
        let passives = &c.json["passives"];
        let hashes = nodes(passives, "hashes")?;
        let masteries: Vec<(u32, f64)> = by_node(passives, "mastery_effects")?
            .into_iter()
            .map(|(id, v)| v.as_f64().map(|v| (id, v)))
            .collect::<Option<_>>()
            .ok_or("mastery_effects has something else than an effect's id")?;
        let graphs = Arc::new(imported_graphs(passives)?);

        // The character's tree: the latest, or a league's variant of it. An
        // alternate tree has no name of its own, only other classes
        let latest = self.data.latest_tree;
        let league = opt_text(&c.json, "league")?.unwrap_or_default();
        let ruthless = league.contains("Ruthless") || c.json["ruthless"] == true;
        let version = format!(
            "{}{}{}",
            latest.version,
            if ruthless { "_ruthless" } else { "" },
            if latest.class_by_name(&c.class).is_some() {
                ""
            } else {
                "_alternate"
            }
        );
        if !self.data.game.tree_versions.contains(&version) {
            return Err(format!(
                "no passive tree for the class {:?} in this league",
                c.class
            ));
        }
        let tree = self.data.tree(&version)?;
        let (class, ascend) = (tree.class_by_name(&c.class))
            .ok_or_else(|| format!("no class {:?} on the passive tree", c.class))?;
        let bloodline = match opt(passives, "alternate_ascendancy") {
            None => Some(0),
            Some(J::String(s)) => latest.bloodline_by_id(s),
            Some(v) => Some(v.as_i64().ok_or("alternate_ascendancy is not a name")?),
        };
        let mut tattoos = BTreeMap::new();
        for (id, t) in by_node(passives, "skill_overrides")? {
            let name = opt_text(t, "name")?.unwrap_or_default();
            let tattoo = (tree.tattoos.get(name.as_str()))
                .ok_or_else(|| format!("no tattoo {name:?} for the passive {id}"))?;
            tattoos.insert(id, tattoo.clone());
        }

        self.check_active_spec()?;
        Arc::make_mut(&mut self.build.spec).imported_graphs = Some(graphs.clone());
        if o.delete_jewels {
            self.delete_equipped(true)?;
        }
        for j in list(&c.json, "jewels", MAX_ITEMS)? {
            self.import_item(j, None, false, None, skipped)?;
        }
        self.populate_slots();

        if *self.build.spec.tree.version != *version {
            // `spec:Init(treeVersion)`: the spec's place and title stay
            let mut spec = self.new_spec(tree)?;
            spec.title = self.build.spec.title.clone();
            spec.imported_graphs = Some(graphs);
            self.build.spec = Arc::new(spec);
        }
        let b = &mut self.build;
        let spec = Arc::make_mut(&mut b.spec);
        spec.cluster_hash_format_version = 2.0;
        spec.hash_overrides = tattoos;
        spec.import_from_node_list(class, ascend, bloodline, &hashes, &masteries)?;
        // `SetActiveSpec` of the same spec: it takes the sockets' jewels
        for s in &b.items.ordered_slots {
            if let Some(node) = s.node_id {
                spec.jewels.insert(node, s.sel_item_id);
            }
        }
        self.spec_activated();
        let b = &mut self.build;
        let spec = Arc::make_mut(&mut b.spec);
        spec.rebuild_cluster_jewel_graphs(&b.items, &self.data.game.items)?;
        // Upstream keeps the character's cluster nodes, and allocates them
        // again whenever the subgraphs are rebuilt
        spec.imported_graphs = None;
        self.sync_loadouts()?;
        self.add_undo_state();

        self.build.info.character_level_auto_mode = false;
        self.controls.level_scaling_label = Some("Manual");
        self.set_imported_level(c.level.unwrap_or(100.0));
        // The resistance penalty of the act the points used are of
        let penalty = match self.estimated_act() {
            Some(act) if act < 5 => 1,
            Some(act) if act > 5 && act < 11 => 2,
            _ => 3,
        };
        self.config_control("resistancePenalty", &json!({ "sel": penalty }))?;
        let choice = |key: &str| -> Result<String> {
            Ok(opt_text(passives, key)?.unwrap_or_else(|| "None".into()))
        };
        let bandit = match choice("bandit_choice")? {
            b if b == "Eramir" => "None".into(),
            b => b,
        };
        self.select_config("bandit", &bandit)?;
        self.select_config("pantheonMajorGod", &choice("pantheon_major")?)?;
        self.select_config("pantheonMinorGod", &choice("pantheon_minor")?)
    }

    /// `setSelByVal(dropdown, val)`: a value the option doesn't have
    /// changes nothing
    fn select_config(&mut self, var: &str, value: &str) -> Result<()> {
        let v = self.data.game.config_vars.iter();
        let v = v.rev().find(|v| v.var.as_deref() == Some(var));
        let at = v.and_then(|v| {
            (v.list.iter()).position(|(_, x)| matches!(x, Some(Val::Str(s)) if **s == *value))
        });
        if let Some(i) = at {
            self.config_control(var, &json!({ "sel": i + 1 }))?;
        }
        Ok(())
    }

    /// `ImportItemsAndSkills(charData, clearItems, clearSkills,
    /// ignoreWeaponSwap)`
    fn import_items_and_skills(
        &mut self,
        c: &Character,
        o: &ImportOptions,
        skipped: &mut Skipped,
    ) -> Result<()> {
        if o.clear_items {
            self.delete_equipped(false)?;
        }
        let had_skills = !self.groups().is_empty();
        let mut before: Vec<SocketGroup> = Vec::new();
        if o.clear_skills {
            let skills = &self.data.game.skills;
            let tab = self.skills_tab()?;
            before = std::mem::take(tab.socket_group_list_mut().ok_or("no skill set")?);
            tab.rebuild_imbued_support(skills);
            self.group_sel = Default::default();
            self.set_display_group(None);
        }
        for j in list(&c.json, "equipment", MAX_ITEMS)? {
            self.import_item(j, None, o.ignore_weapon_swap, None, skipped)?;
        }
        let guardian = list(&c.json, "guardian", MAX_ITEMS)?;
        if !guardian.is_empty() {
            let set = self.guardian_item_set()?;
            for j in guardian {
                self.import_item(j, None, o.ignore_weapon_swap, Some(set), skipped)?;
            }
            self.assign_guardian_item_set(set)?;
        }
        for j in list(&c.json, "wickerman", MAX_ITEMS)? {
            self.import_item(j, None, false, None, skipped)?;
        }

        if o.clear_skills {
            self.restore_skills(&before)?;
        }
        if !had_skills {
            // `GuessMainSocketGroup`: the first with the most gems
            let sizes: Vec<usize> = self.groups().iter().map(|g| g.gem_list.len()).collect();
            let largest = sizes.iter().max().copied().unwrap_or(0);
            let at = sizes.iter().position(|n| *n == largest).unwrap_or(0);
            self.build.info.main_socket_group = (at + 1) as f64;
        }
        self.populate_slots();
        let b = &mut self.build;
        if let Some(list) = b.skills.as_mut().and_then(|s| s.socket_group_list_mut()) {
            update_socket_groups(list, &b.items);
        }
        if let Some(level) = c.level {
            self.set_imported_level(level);
        }
        Ok(())
    }

    /// The settings of the groups before for the same groups imported again,
    /// and the main one. Upstream also means to keep the groups' order, but
    /// looks for it where only items' skills have their effect, so the order
    /// is the character's
    fn restore_skills(&mut self, before: &[SocketGroup]) -> Result<()> {
        let main = self.build.info.main_socket_group;
        let mut old: HashMap<_, VecDeque<usize>> = HashMap::new();
        for (i, g) in before.iter().enumerate() {
            old.entry(reimport_key(g)).or_default().push_back(i);
        }
        let list = (self.skills_tab()?.socket_group_list_mut()).ok_or("no skill set")?;
        let mut new_main = None;
        for (i, g) in list.iter_mut().enumerate() {
            let same = old.get_mut(&reimport_key(g)).and_then(VecDeque::pop_front);
            if let Some(k) = same {
                restore_group(g, &before[k]);
                if (k + 1) as f64 == main {
                    new_main = Some((i + 1) as f64);
                }
            }
        }
        if let Some(i) = new_main {
            self.build.info.main_socket_group = i;
        }
        Ok(())
    }

    /// `GetOrCreateGuardianItemSet()`: the item set of the Animate Guardian
    fn guardian_item_set(&mut self) -> Result<f64> {
        let tab = &self.build.items;
        let found = tab.item_set_order_list.iter().copied().find(|id| {
            let set = tab.item_sets.get(&(*id as i64));
            set.is_some_and(|s| s.title.as_deref() == Some(GUARD_ITEM_SET))
        });
        if let Some(id) = found {
            return Ok(id);
        }
        let id = self.free_item_set_id();
        self.new_set(SetKind::Item, id, GUARD_ITEM_SET)?;
        Ok(id)
    }

    /// `AssignGuardianItemSet(itemSetId)`: for the skills whose minion has no
    /// other set. As in upstream, which looks for the effect only items'
    /// skills keep, a gem's set is left for the user to choose
    fn assign_guardian_item_set(&mut self, set: f64) -> Result<()> {
        let sets = &self.build.items.item_sets;
        let guard: Vec<f64> = (sets.values())
            .filter(|s| s.title.as_deref() == Some(GUARD_ITEM_SET))
            .map(|s| s.id)
            .collect();
        let list = (self.skills_tab()?.socket_group_list_mut()).ok_or("no skill set")?;
        for gem in list.iter_mut().flat_map(|g| &mut g.gem_list) {
            if (gem.granted_effect.as_ref()).is_none_or(|e| e.name != GUARD_ITEM_SET) {
                continue;
            }
            for s in [
                &mut gem.skill_minion_item_set,
                &mut gem.skill_minion_item_set_calcs,
            ] {
                if s.is_none_or(|s| guard.contains(&s)) {
                    *s = Some(set);
                }
            }
        }
        Ok(())
    }
}

/// The name a new build gets of a character's
pub fn build_name(req: &J, c: &Character) -> String {
    let given = req["name"].as_str().map(one_line);
    let name = given.unwrap_or_else(|| c.name.clone());
    match name.trim() {
        "" => "Imported character".into(),
        n => n.chars().take(100).collect(),
    }
}
