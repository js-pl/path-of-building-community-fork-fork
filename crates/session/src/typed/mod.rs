//! The engine API on the typed engine: a build loaded with
//! `engine::build`, calculated with `engine::calcs`, and the commands
//! ported so far answered from it with the JSON upstream's session
//! (`oracle/api.lua`) gives.

mod build_controls;
mod calcs;
mod config;
mod control_info;
pub mod display_stats;
mod gem_select;
mod gem_slots;
mod geometry;
mod group_detail;
mod group_list;
mod item_add_implicit;
mod item_add_modifier;
mod item_anoint;
mod item_corrupt;
pub mod item_crafts;
mod item_crucible;
pub mod item_db;
mod item_db_list;
mod item_display;
mod item_editor;
mod item_editor_controls;
mod item_enchant;
mod item_list;
mod item_popup_tooltips;
mod item_popups;
mod item_sets;
mod item_tooltip;
mod items;
mod items_tab_controls;
mod list_order;
mod loadout_popups;
mod loadouts;
mod mod_browser;
mod node_tooltip;
mod notes;
mod party;
mod party_tab;
mod save;
mod sets;
mod shared_lists;
mod sidebar;
mod skills;
mod skills_controls;
mod skills_sockets;
mod slot_drops;
mod spec_sets;
mod spectre_library;
mod timeless_search;
mod timeless_seeds;
pub mod tooltip;
mod tree;
mod tree_import;
mod tree_tab;
mod undo;

pub use skills::{GemEdit, GroupEdit};

use engine::build::{Build, LoadContext};
use engine::calc_env::{CalcData, CalcMode};
use engine::calcs::BuildOutput;
use engine::game_data::GameData;
use engine::mod_parser::ModParser;
use engine::tree::{NodeType, PassiveTree};
use serde_json::{Map, Value as J, json};
use std::collections::HashMap;
use std::sync::Mutex;

pub use sidebar::Controls;

/// A command the typed engine cannot answer yet: the dispatcher's
/// error
pub const NOT_PORTED: &str = "not ported";

/// Starts an error upstream answers the same request with: the
/// dispatcher answers it as the request's error, keeping the typed build
pub const UPSTREAM_ERROR: &str = "upstream error: ";

pub type Result<T> = std::result::Result<T, String>;

/// Loads a tree version's passive tree
pub type TreeSource = dyn Fn(&str, &ModParser) -> Result<PassiveTree> + Send + Sync;

/// The typed engine's game data, mod parser and passive trees. Shared by
/// threads: sessions of their own on one data, as the agent's evaluations
/// run them.
pub struct TypedData {
    pub game: GameData,
    pub parser: ModParser,
    /// The jewel sockets of the latest tree
    socket_ids: Vec<u32>,
    trees: Mutex<HashMap<String, &'static PassiveTree>>,
    source: Box<TreeSource>,
    /// Makes the timeless jewels' data, once a build needs it
    timeless_source: Option<Box<TimelessSource>>,
    /// The timeless jewels' data, once made (a source that fails, as on
    /// a missing data file, is asked again next time)
    timeless: Mutex<Option<std::sync::Arc<engine::timeless::Timeless>>>,
    /// The unique, rare and viscera item databases, once asked for
    item_dbs: (
        std::sync::OnceLock<item_db::ItemDb>,
        std::sync::OnceLock<item_db::ItemDb>,
        std::sync::OnceLock<item_db::ItemDb>,
    ),
    /// `main.uniqueDB.byTitle`, once asked for
    unique_titles: std::sync::OnceLock<item_db::ItemDb>,
}

pub type TimelessSource = dyn Fn(&ModParser) -> Result<engine::timeless::Timeless> + Send + Sync;

impl TypedData {
    pub fn new(game: GameData, parser: ModParser, source: Box<TreeSource>) -> Result<TypedData> {
        let data = TypedData {
            game,
            parser,
            socket_ids: Vec::new(),
            trees: Mutex::default(),
            source,
            timeless_source: None,
            timeless: Default::default(),
            item_dbs: Default::default(),
            unique_titles: Default::default(),
        };
        let latest = data.tree(data.game.latest_tree_version())?;
        let socket_ids = latest
            .nodes
            .iter()
            .filter(|n| n.kind == NodeType::Socket)
            .map(|n| n.id)
            .collect();
        Ok(TypedData { socket_ids, ..data })
    }

    /// Reads the data from its binary form in a data bundle
    /// ([`crate::bundle`]): the game data, the mod parser and the latest
    /// tree must be there; other tree versions and the timeless jewels'
    /// data are read when a build first needs them, and a missing one is
    /// recorded in `files` so the caller can add it and retry.
    pub fn from_files(files: crate::Files) -> Result<TypedData> {
        use crate::bundle::{GAME_DATA, MOD_PARSER};
        let read = |path: &str| {
            files
                .get(path)
                .ok_or_else(|| format!("missing data file {path}"))
        };
        let game = GameData::decode(&read(GAME_DATA)?)?;
        let parser = ModParser::decode(&read(MOD_PARSER)?)?;
        let trees = files.clone();
        let source = move |v: &str, _: &ModParser| {
            let path = crate::bundle::tree_path(v);
            let bytes = trees
                .get(&path)
                .ok_or_else(|| format!("missing data file {path}"))?;
            let tree = crate::bundle::decode_tree(&bytes).map_err(|e| format!("{path}: {e}"))?;
            trees.remove(&path);
            Ok(tree)
        };
        let mut data = TypedData::new(game, parser, Box::new(source))?;
        files.remove(GAME_DATA);
        files.remove(MOD_PARSER);
        let timeless = files.clone();
        data.timeless_source = Some(Box::new(move |_: &ModParser| {
            crate::bundle::decode_timeless(&timeless)
        }));
        Ok(data)
    }

    /// Makes the data from upstream's source directory, as `gamedata`
    /// does at build time
    #[cfg(feature = "source")]
    pub fn from_source(src_dir: &std::path::Path) -> Result<TypedData> {
        let src = gamedata::Source::load(src_dir)?;
        let game = src.game_data()?;
        let parser = src.mod_parser()?;
        let latest = game.latest_tree_version().to_string();
        let trees = src.tree_loader()?;
        let source = move |v: &str, p: &ModParser| trees.tree(v, p, v == latest);
        let mut data = TypedData::new(game, parser, Box::new(source))?;
        let dir = src.src_dir.clone();
        data.timeless_source = Some(Box::new(move |p: &ModParser| gamedata::timeless(&dir, p)));
        Ok(data)
    }

    /// A tree version's passive tree, loaded once. Trees live as long as
    /// the process, as builds borrow them.
    pub fn tree(&self, version: &str) -> Result<&'static PassiveTree> {
        // Held while a tree loads, so each is loaded once
        let mut trees = self.trees.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = trees.get(version) {
            return Ok(t);
        }
        let tree: &'static PassiveTree = Box::leak(Box::new((self.source)(version, &self.parser)?));
        trees.insert(version.to_string(), tree);
        Ok(tree)
    }

    /// The timeless jewels' data, if the session has a source of it
    fn timeless(&self) -> Option<std::sync::Arc<engine::timeless::Timeless>> {
        let mut timeless = self.timeless.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = &*timeless {
            return Some(t.clone());
        }
        let f = self.timeless_source.as_ref()?;
        let t = std::sync::Arc::new(f(&self.parser).ok()?);
        *timeless = Some(t.clone());
        Some(t)
    }

    pub fn calc_data(&self) -> CalcData<'_> {
        CalcData {
            setup: &self.game.setup,
            items: &self.game.items,
            skills: &self.game.skills,
            parser: &self.parser,
            jewel_radius: &self.game.jewel_radius,
        }
    }

    pub fn item_context(&self) -> engine::item::ItemContext<'_> {
        engine::item::ItemContext {
            data: &self.game.items,
            parser: &self.parser,
            jewel_radius: &self.game.jewel_radius,
            default_affix_quality: 0.5,
        }
    }

    fn load_build<'d>(&'d self, root: &engine::xml::Element) -> Result<Build<'d>> {
        let tree = self.tree(&engine::build::tree_version(root))?;
        let one_hand = |t: &str| self.game.setup.weapon_type_info.get(t).map(|w| w.one_hand);
        let minions = |m: &str| self.game.setup.minions.contains_key(m);
        let ctx = LoadContext {
            items: engine::item::ItemContext {
                data: &self.game.items,
                parser: &self.parser,
                jewel_radius: &self.game.jewel_radius,
                default_affix_quality: 0.5,
            },
            skill_data: &self.game.skills,
            config_data: &self.game.config,
            option_defaults: &self.game.option_defaults,
            parser: &self.parser,
            socket_ids: &self.socket_ids,
            one_hand: &one_hand,
            minions: &minions,
            timeless: if engine::build::has_timeless_jewel(root) {
                self.timeless()
            } else {
                None
            },
            setup: &self.game.setup,
        };
        Build::load(root, &ctx, tree, &self.parser)
    }
}

/// What upstream's UI state holds that the build does not:
/// open popups, the unsaved flag and the output revision
#[derive(Clone, Debug)]
pub struct Ui {
    pub popups: J,
    pub unsaved: bool,
    pub output_revision: f64,
}

impl Default for Ui {
    fn default() -> Ui {
        Ui {
            popups: json!([]),
            unsaved: true,
            output_revision: 1.0,
        }
    }
}

/// A build on the typed engine
#[derive(Clone)]
pub struct TypedSession<'d> {
    data: &'d TypedData,
    build: Build<'d>,
    name: String,
    main: BuildOutput,
    /// The Calcs tab's calculation, once asked for
    calcs: Option<BuildOutput>,
    /// The Calcs tab's skill selection, and whether each of its control
    /// rows was shown when last drawn
    calcs_select: sidebar::SkillSelect,
    calcs_rows: Vec<(&'static str, bool)>,
    /// The tree tab's active spec and the specs' titles
    specs: (usize, Vec<String>),
    pub ui: Ui,
    controls: Controls,
    /// The loaded file, for what the typed build does not hold
    root: engine::xml::Element,
    /// `buildMode.viewMode`
    view_mode: String,
    /// Whether the Calcs tab's `showMinion` input was set
    show_minion_set: bool,
    /// The tree tab's specs; the build's is `None` here: the active one,
    /// but where upstream loses track of it (`spec_position`)
    other_specs: Vec<Option<std::sync::Arc<engine::spec::PassiveSpec<'d>>>>,
    /// `ItemsTab.items` as upstream's table: its ids in `pairs` order
    item_keys: lua::ljtab::LjMap<()>,
    /// The item, skill and config sets' ids as upstream's tables hold them
    set_keys: [lua::ljtab::LjMap<()>; 3],
    /// Items added since the slots' lists were last populated, which
    /// those lists (`slot.items`) do not offer yet
    unlisted_items: Vec<f64>,
    /// The shared item list and item sets (`None`: a reference session's)
    shared: Option<shared_lists::SharedLists>,
    /// The shared item list's selection
    shared_sel: shared_lists::ListSel,
    /// The build's loadouts drop-down
    loadout: loadouts::LoadoutState,
    /// `buildMode.lastSelectedMinion`: the spectre whose stats a change of
    /// the spectre library's gem level shows
    last_minion: Option<String>,
    /// The new or copied spec its name popup holds (`RenameSpec`)
    pending_spec: Option<std::sync::Arc<engine::spec::PassiveSpec<'d>>>,
    /// The jewel sockets' labels `UpdateSockets` last gave
    socket_labels: HashMap<u32, String>,
    /// The Notes tab's text
    notes: String,
    /// The Configuration tab's option controls
    config_controls: config::ConfigControls,
    /// The class each open class change popup selects, front first
    class_popups: Vec<i64>,
    /// Each spec's undo states, newest first, by the spec's index
    undo: HashMap<usize, Vec<undo::UndoState>>,
    /// A new build's skills tab, whose default gem quality is nil
    gem_quality_nil: bool,
    /// The Skills tab's gem options
    gem_options: skills_controls::GemOptions,
    /// `SkillsTab.displayGroup`, the group shown
    display_group: Option<u64>,
    /// The shown and the selected group as they were last in the list: the
    /// tab holds on to them ([`TypedSession::keep_groups`])
    kept_groups: Vec<engine::skills::SocketGroup>,
    /// `math.random`
    random: lua::random::Random,
    /// The socket group list's selection
    group_sel: group_list::GroupSel,
    /// The shown group's controls
    detail: group_detail::DetailControls,
    /// `ItemsTab.displayItem`: the item in the editor
    display_item: Option<engine::item::Item>,
    /// Whether the Party tab was laid out since the build loaded: its
    /// first layout wraps the notes label for good
    party_laid_out: std::cell::Cell<bool>,
    /// The Party tab once its controls changed it
    party_tab: Option<party_tab::PartyTab>,
    /// The Configuration tab's search and Show All Configurations
    config_ui: config::ConfigUi,
    /// The Tree tab's search, heat map and power report
    tree_tab: tree_tab::TreeTab,
    /// The item editor's controls
    editor: item_editor::Editor,
    /// The item database lists' inputs, by [`item_db::DbKind`]
    item_db_lists: [item_db_list::DbList; 3],
    /// `itemsTab.controls.selectDB`: the list shown, 1 uniques, 2 rares,
    /// 3 viscera
    select_db: usize,
}

impl<'d> TypedSession<'d> {
    /// `loadXml`: the build, calculated
    pub fn load(data: &'d TypedData, xml: &str, name: Option<&str>) -> Result<TypedSession<'d>> {
        let root = engine::xml::parse(xml)?;
        let mut build = data.load_build(&root)?;
        let main =
            engine::calcs::build_output(&mut build, &data.calc_data(), CalcMode::Main, None)?;
        let mut s = TypedSession {
            data,
            build,
            name: name.unwrap_or("Imported build").to_string(),
            main,
            calcs: None,
            calcs_select: Default::default(),
            calcs_rows: Vec::new(),
            specs: tree::spec_titles(&root),
            ui: Ui::default(),
            controls: Controls::default(),
            view_mode: root
                .child("PathOfBuilding")
                .and_then(|p| p.child("Build"))
                .and_then(|b| b.attr("viewMode"))
                .unwrap_or("TREE")
                .to_string(),
            show_minion_set: false,
            other_specs: Vec::new(),
            item_keys: Default::default(),
            set_keys: Default::default(),
            unlisted_items: Vec::new(),
            shared: Some(Default::default()),
            shared_sel: Default::default(),
            loadout: Default::default(),
            last_minion: None,
            pending_spec: None,
            socket_labels: HashMap::new(),
            notes: notes::load_notes(&root),
            config_controls: config::ConfigControls::new(&data.game.config_vars),
            class_popups: Vec::new(),
            undo: HashMap::new(),
            gem_quality_nil: false,
            gem_options: skills_controls::GemOptions::load(None, None),
            display_group: None,
            kept_groups: Vec::new(),
            random: lua::random::Random::default(),
            group_sel: Default::default(),
            detail: Default::default(),
            display_item: None,
            party_laid_out: Default::default(),
            party_tab: None,
            tree_tab: tree_tab::TreeTab::load(&root, data.game.tree_versions.len()),
            config_ui: config::ConfigUi::new(&data.game.config_vars),
            editor: Default::default(),
            item_db_lists: Default::default(),
            select_db: 1,
            root,
        };
        // `ConfigTab:Load` shows the loaded set
        if s.root
            .child("PathOfBuilding")
            .and_then(|p| p.child("Config"))
            .is_some()
        {
            s.update_config_controls();
        }
        s.gem_options = skills_controls::GemOptions::load(
            s.section("Skills"),
            s.build.skills.as_ref().map(|k| k.default_gem_quality),
        );
        // `SetActiveSkillSet` shows the set's first group
        s.reset_display_group();
        s.config_mods_built();
        s.clamp_main_socket_group();
        s.load_specs()?;
        s.reset_undo();
        for id in &s.build.items.item_order_list {
            s.item_keys.insert(*id as u32, ());
        }
        s.load_set_keys();
        s.update_display_labels();
        s.estimate_progress()?;
        s.refresh_controls()?;
        // `buildMode:Init`'s last `SyncLoadouts()`
        s.sync_loadouts_and_rebuild()?;
        Ok(s)
    }

    /// `controls`: the descriptions of controls
    pub fn controls(&self, paths: &[&str]) -> Result<J> {
        self.controls_json(paths).ok_or_else(|| {
            // Most of the gem slots' controls and a few of the group's read
            // the shown group, which fails without one
            let no_group = self.display_group.is_none()
                && paths.iter().any(|p| {
                    (Self::is_group_detail_control(p) && self.group_detail_json(p).is_none())
                        || (Self::is_gem_slot_control(p)
                            && self.gem_slot_exists(p)
                            && self.gem_slot_json(p).is_none())
                });
            let no_gem = paths.contains(&"skills.sourceNote")
                && self.shown_group().is_some_and(|g| g.gem_list.is_empty());
            if no_group {
                group_list::no_group()
            } else if no_gem {
                format!("{UPSTREAM_ERROR}attempt to index local 'activeGem' (a nil value)")
            } else {
                format!("{NOT_PORTED}: controls")
            }
        })
    }

    fn controls_json(&self, paths: &[&str]) -> Option<J> {
        let state = self.state().ok()?;
        let mut out = Map::new();
        for p in paths {
            let c = match p.split_once('.')? {
                ("calcs", name) => self.calcs_control(name)?,
                ("build", _) if Self::is_build_control(p) => self.build_control_json(p)?,
                ("build", _) => match state["controls"].get(*p) {
                    Some(c) => c.clone(),
                    None => continue,
                },
                ("config", var) => self.config_control_json(var)?,
                ("configTab", name) if Self::is_custom_block(name) => {
                    match self.custom_block_json(name)? {
                        Some(c) => c,
                        None => continue,
                    }
                }
                ("skills", _) if Self::is_skills_control(p) => self.skills_control_json(p)?,
                ("skills", _) if Self::is_group_list_control(p) => self.group_list_json(p)?,
                ("skills", _) if Self::is_group_detail_control(p) => self.group_detail_json(p)?,
                ("skills", _) if Self::is_skills_sockets_control(p) => {
                    self.skills_sockets_json(p)?
                }
                // A slot the tab has not made is no control
                ("skills", _) if Self::is_gem_slot_control(p) && !self.gem_slot_exists(p) => {
                    continue;
                }
                ("skills", _) if Self::is_gem_slot_control(p) => self.gem_slot_json(p)?,
                ("items", _) if Self::is_item_db_control(p) => self.item_db_control_json(p).ok()?,
                ("items", _) if Self::is_items_tab_control(p) => self.items_tab_control_json(p)?,
                ("items", _) if Self::is_shared_list_control(p) => {
                    self.shared_list_control_json(p).ok()?
                }
                ("items", _) if Self::is_item_list_control(p) => {
                    self.item_list_control_json(p).ok()?
                }
                // One that is not there, or not shown, is left out
                _ => match self.other_control_json(p) {
                    Some(c) => c,
                    None => continue,
                },
            };
            out.insert(p.to_string(), c);
        }
        Some(object(out))
    }

    /// The typed build, for callers that run the engine on it directly
    /// (the agent API's mod weights)
    pub fn build(&self) -> &Build<'d> {
        &self.build
    }

    /// `outputs`: the sidebar calculation's player and minion outputs
    /// The sidebar calculation's outputs, the player's and the minion's
    pub fn output(&self) -> engine::calculator::CalcOutput {
        engine::calculator::CalcOutput {
            player: self.main.player.clone(),
            minion: self.main.minion.clone(),
        }
    }

    pub fn outputs(&self) -> J {
        let mut o = Map::new();
        let mut player = output(&self.main.player);
        if let Some(m) = &self.main.minion {
            let m = output(m);
            // `output.Minion` is the minion's output
            if let J::Object(p) = &mut player {
                p.insert("Minion".into(), m.clone());
            }
            o.insert("minion".into(), m);
        }
        o.insert("player".into(), player);
        J::Object(o)
    }
}

/// A number as `dkjson` writes it: `tostring`, `%.14g`; NaN and the
/// infinities as `null`
pub fn num(n: f64) -> J {
    if !n.is_finite() {
        return J::Null;
    }
    serde_json::from_str(&lua::value::format_number(n)).unwrap_or(J::Null)
}

/// An empty table: `dkjson` writes it as an array
fn object(m: Map<String, J>) -> J {
    if m.is_empty() {
        json!([])
    } else {
        J::Object(m)
    }
}

/// The length `dkjson` writes a table with these keys as an array with,
/// if it does: keys from 1 on, without too many holes
fn array_len<'a>(keys: impl Iterator<Item = &'a String>) -> Option<usize> {
    let (mut max, mut n) = (0, 0);
    for k in keys {
        let i: usize = k
            .parse()
            .ok()
            .filter(|&i| i >= 1 && k.as_bytes()[0] != b'0')?;
        max = max.max(i);
        n += 1;
    }
    (n > 0 && !(max > 10 && max > n * 2)).then_some(max)
}

/// An actor's output as upstream's session writes it: gems and items
/// by name
fn output(out: &engine::calcs::Output) -> J {
    object(
        out.iter()
            .map(|(k, v)| (k.as_str().to_string(), out_val(v)))
            .collect(),
    )
}

fn out_val(v: &engine::actor::OutVal) -> J {
    use engine::actor::OutVal;
    match v {
        OutVal::Num(n) => num(*n),
        OutVal::Bool(b) => J::Bool(*b),
        OutVal::Str(s) => J::from(&**s),
        OutVal::Table(t) => match array_len(t.keys()) {
            Some(n) => {
                let mut a = vec![J::Null; n];
                for (k, v) in t.iter() {
                    a[k.parse::<usize>().unwrap() - 1] = out_val(v);
                }
                J::Array(a)
            }
            None => object(t.iter().map(|(k, v)| (k.clone(), out_val(v))).collect()),
        },
        OutVal::List(l) => J::Array(l.iter().map(out_val).collect()),
        OutVal::Gem(n) => json!({ "$gem": &**n }),
        OutVal::Item(n) => json!({ "$item": &**n }),
    }
}

impl<'d> TypedSession<'d> {
    /// A new spec of `tree` (`new("PassiveSpec", build, treeVersion)`),
    /// with the timeless jewels' data the build's spec has: its conquests
    /// need it, as upstream's every spec reads `data.timelessJewel...`
    fn new_spec(
        &self,
        tree: &'d engine::tree::PassiveTree,
    ) -> Result<engine::spec::PassiveSpec<'d>> {
        let mut spec = engine::spec::PassiveSpec::new(tree, &self.data.parser)?;
        spec.timeless = self.build.spec.timeless.clone();
        Ok(spec)
    }

    /// Every spec of the tree tab (`TreeTab:Load`, then `PostLoad`)
    fn load_specs(&mut self) -> Result<()> {
        let saved: Vec<engine::xml::Element> = self
            .root
            .child("PathOfBuilding")
            .and_then(|p| p.child("Tree"))
            .map(|t| t.elements().filter(|e| e.elem == "Spec").cloned().collect())
            .unwrap_or_default();
        let active = self.specs.0;
        for (i, e) in saved.iter().enumerate() {
            if i + 1 == active {
                self.other_specs.push(None);
                continue;
            }
            let tree = self.data.tree(e.attr("treeVersion").unwrap_or("2_6"))?;
            let mut spec = self.new_spec(tree)?;
            spec.load(e).map_err(|e| format!("{NOT_PORTED}: {e}"))?;
            spec.build_cluster_jewel_graphs(&self.build.items, &self.data.game.items)?;
            self.other_specs.push(Some(std::sync::Arc::new(spec)));
        }
        Ok(())
    }

    /// `nodePower`: `CalcsTab:PowerBuilder` with the tree tab's power stat
    /// of this index (1-based), as the heat map shows it
    /// `nodePower`: the powers `CalcsTab:PowerBuilder()` leaves on the
    /// spec's nodes and in `powerMax`, and on the cluster notables
    /// `cluster` names (by id) when given
    pub fn node_power(&self, index: f64, cluster: Option<Vec<u32>>) -> Result<J> {
        use engine::power::{PowerOptions, node_power, power_stats};
        let stat = power_stats()
            .into_iter()
            .filter(|s| !s.ignore_for_nodes)
            .nth((index as usize).wrapping_sub(1));
        let combined = stat.as_ref().is_none_or(|s| s.stat.is_none());
        let data = self.data.calc_data();
        let calc = engine::calculator::MiscCalculator::new(&self.build, &data)?;
        let opts = PowerOptions {
            stat,
            max_depth: self.tree_tab.max_depth,
            cluster_nodes: cluster.clone().unwrap_or_default(),
        };
        let p = node_power(&calc, &opts)?;
        let opt = |v: Option<f64>| v.map_or(J::Null, num);
        let mut nodes = Map::new();
        for (id, n) in &p.nodes {
            let w = &n.power;
            if w.single_stat.is_none() && w.offence.is_none() && w.defence.is_none() {
                continue;
            }
            let mut o = Map::new();
            for (k, v) in [
                ("single", w.single_stat),
                ("offence", w.offence),
                ("defence", w.defence),
                ("path", w.path_power),
            ] {
                if let Some(v) = v {
                    o.insert(k.into(), num(v));
                }
            }
            nodes.insert(id.to_string(), J::Object(o));
        }
        let m = &p.max;
        let max = [
            ("single", m.single_stat),
            ("offence", m.offence),
            ("defence", m.defence),
            ("offencePerPoint", m.offence_per_point),
            ("defencePerPoint", m.defence_per_point),
        ];
        let max: Map<String, J> = max
            .iter()
            .map(|(k, v)| (k.to_string(), opt(Some(*v))))
            .collect();
        let mut out = json!({ "combined": combined, "max": object(max), "nodes": object(nodes) });
        if cluster.is_some() {
            let c: Map<String, J> = p
                .cluster
                .iter()
                .filter_map(|(id, w)| {
                    Some((id.to_string(), json!({ "single": num(w.single_stat?) })))
                })
                .collect();
            out["cluster"] = object(c);
        }
        Ok(out)
    }
}

/// Whether a path is a gem slot's count (`skills.gemSlot<i>Count`)
pub fn gem_slots_count_path(path: &str) -> bool {
    gem_slots::parse(path).is_some_and(|(_, part)| part == "Count")
}

/// Whether a path is a gem slot's enabled box (`skills.gemSlot<i>Enable`)
pub fn gem_slots_enable_path(path: &str) -> bool {
    gem_slots::parse(path).is_some_and(|(_, part)| part == "Enable")
}

/// Whether a path is a gem slot's quality box (`skills.gemSlot<i>Quality`)
pub fn gem_slots_quality_path(path: &str) -> bool {
    gem_slots::parse(path).is_some_and(|(_, part)| part == "Quality")
}

/// The data is shared by threads
const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<TypedData>();
};
