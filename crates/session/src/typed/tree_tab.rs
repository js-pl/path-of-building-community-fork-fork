//! The Tree tab's controls (`tree.*`) that open no popup, as
//! `Classes/TreeTab.lua` handles them on a tab never drawn: the search
//! (saved as the tree view's `searchStr`; a search other than the saved
//! one leaves the build unsaved), the heat map and its node power depth
//! (which `nodePower` searches within), the power report's toggle and the
//! comparison's checkbox. The spec, compare and heat map stat drop-downs
//! get their lists only when the tab draws: headless they are empty, and
//! selecting in them changes nothing.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::item_popups::ItemPopup;
use super::tooltip::{Outputs, Tooltip};
use super::{NOT_PORTED, Result, TypedSession, UPSTREAM_ERROR};
use engine::calc_override::Override;
use engine::calculator::MiscCalculator;
use engine::spec::PassiveSpec;
use engine::tree::NodeType;
use serde_json::{Value as J, json};
use std::sync::Arc;

/// `nodePowerMaxDepthSelect`'s list
const DEPTHS: [Option<f64>; 5] = [None, Some(5.0), Some(10.0), Some(15.0), None];

/// The power report's `filterSelect`
const REPORT_FILTERS: [&str; 3] = [
    "Show Unallocated",
    "Show Unallocated & Clusters",
    "Show Allocated",
];

/// What the tab holds besides the specs
#[derive(Clone, Debug, Default)]
pub(super) struct TreeTab {
    /// `viewer.searchStr`, `searchStrSaved` and `searchFlag`
    pub search: String,
    pub search_saved: String,
    pub search_flag: bool,
    /// `viewer.showHeatMap`
    pub heat_map: bool,
    /// `nodePowerMaxDepthSelect.selIndex`, 1-based
    pub depth_sel: usize,
    /// `nodePowerMaxDepthCustom.buf`
    pub custom_depth: String,
    /// `calcsTab.nodePowerMaxDepth`
    pub max_depth: Option<f64>,
    /// `powerReportList.shown`
    pub power_report: bool,
    /// `powerReportList`'s `filterSelect` (1-based) and `masteryCheck`
    pub report_filter: usize,
    pub report_masteries: bool,
    /// `versionSelect.selIndex`, 1-based (the latest version at first)
    pub version_sel: usize,
    /// `build.timelessData`
    pub timeless: super::timeless_search::TimelessData,
    /// Find Timeless Jewel's trade choices the tab remembers:
    /// `selectedRealmIndex`, `tradeTypeIndex` and `lastSearchMore`
    pub realm: Option<usize>,
    pub trade_type: Option<usize>,
    pub search_more: bool,
    /// `allocatedNodesInRadiusCount`
    pub allocated_in_radius: std::cell::Cell<usize>,
}

impl TreeTab {
    /// The tab as a build's `<TreeView>` loads it
    pub fn load(root: &engine::xml::Element, versions: usize) -> TreeTab {
        let search = root
            .child("PathOfBuilding")
            .and_then(|p| p.child("TreeView"))
            .and_then(|v| v.attr("searchStr"))
            .unwrap_or("")
            .to_string();
        TreeTab {
            search_saved: search.clone(),
            search,
            depth_sel: 1,
            custom_depth: "0".into(),
            report_filter: 1,
            report_masteries: true,
            version_sel: versions,
            timeless: super::timeless_search::TimelessData::load(root),
            ..TreeTab::default()
        }
    }
}

impl TypedSession<'_> {
    /// A `tree.<name>` control changed as `api.control` changes it
    pub(super) fn tree_control(&mut self, name: &str, req: &J) -> Result<J> {
        let sel = req.get("sel").and_then(J::as_f64);
        let text = req.get("text").and_then(J::as_str);
        let state = req.get("state").and_then(J::as_bool);
        let mut power_calc = false;
        let t = &mut self.tree_tab;
        match (name, sel, text, state) {
            ("treeSearch", None, Some(s), None) => {
                t.search = s.to_string();
                t.search_flag = t.search != t.search_saved;
            }
            // Drop-downs whose lists the tab sets when it draws
            ("specSelect" | "compareSelect" | "treeHeatMapStatSelect", Some(_), None, None) => {}
            // `isComparing` and `SetCompareSpec`, which only the tab's
            // drawing reads
            ("compareCheck", None, None, Some(_)) => {}
            ("treeHeatMap", None, None, Some(s)) => {
                t.heat_map = s;
                if !s {
                    t.power_report = false;
                }
            }
            ("nodePowerMaxDepthSelect", Some(s), None, None) => {
                // `DropDownControl:SetSel`: clamped, and only a change
                // calls the handler
                let s = s.min(DEPTHS.len() as f64).max(1.0) as usize;
                if s != t.depth_sel {
                    t.depth_sel = s;
                    if s != DEPTHS.len() {
                        let old = t.max_depth;
                        t.max_depth = DEPTHS[s - 1];
                        // `oldMax ~= value`: the old depth against the
                        // entry, a number or "All"
                        let deeper =
                            old.is_some() && t.max_depth.is_none_or(|d| old.is_some_and(|o| d > o));
                        power_calc = t.heat_map && old != DEPTHS[s - 1] && deeper;
                    }
                }
            }
            ("nodePowerMaxDepthCustom", None, Some(s), None) => {
                t.max_depth = engine::pat::to_number(s);
                t.custom_depth = s.to_string();
                power_calc = t.heat_map;
            }
            ("powerReport", None, None, None) if req["click"].as_bool() == Some(true) => {
                t.power_report = !t.power_report;
            }
            ("versionSelect", Some(s), None, None) => {
                let n = self.data.game.tree_versions.len();
                let s = s.min(n as f64).max(1.0) as usize;
                if s != self.tree_tab.version_sel {
                    self.tree_tab.version_sel = s;
                    let v = self.data.game.tree_versions[s - 1].clone();
                    if *v != *self.build.spec.tree.version {
                        self.open_tree_popup(ItemPopup::ConvertVersion(v))?;
                    }
                }
            }
            ("reset", None, None, None) if req["click"].as_bool() == Some(true) => {
                self.open_tree_popup(ItemPopup::ResetTree)?;
            }
            ("specConvert", None, None, None) if req["click"].as_bool() == Some(true) => {
                let latest = self.latest_for_spec();
                self.convert_to_version(&latest, false, true, false)?;
            }
            ("findTimelessJewel", None, None, None) if req["click"].as_bool() == Some(true) => {
                self.open_find_timeless()?;
            }
            ("specConvertAll", None, None, None) if req["click"].as_bool() == Some(true) => {
                let latest = self.latest_for_spec();
                self.open_tree_popup(ItemPopup::ConvertAll(latest))?;
            }
            // The power report's own inputs, which its list alone reads
            ("powerReportList.filterSelect", Some(s), None, None) => {
                t.report_filter = s.clamp(1.0, REPORT_FILTERS.len() as f64) as usize;
            }
            ("powerReportList.masteryCheck", None, None, Some(s)) => t.report_masteries = s,
            _ => return Err(format!("{NOT_PORTED}: control tree.{name}")),
        }
        if power_calc {
            // `SetPowerCalc`: the heat map shown, and a calculation
            self.tree_tab.heat_map = true;
            self.rebuild()?;
        }
        Ok(json!([]))
    }

    /// `controls` of a `tree.<name>` control. The lists the tab sets when
    /// it is drawn are empty until then, as upstream's: `treeSpecs` and
    /// `powerStats` have them.
    pub(super) fn tree_control_json(&self, name: &str) -> Option<J> {
        let t = &self.tree_tab;
        let button = |label: String, shown: bool| json!({ "class": "ButtonControl", "enabled": true, "label": label, "shown": shown });
        let latest = self.data.game.latest_tree_version();
        // `showConvert`, and the version Convert converts to
        let old = !self.build.spec.tree.version.starts_with(latest);
        let to = || self.tree_display(&self.latest_for_spec());
        Some(match name {
            "specSelect" | "treeHeatMapStatSelect" => json!({
                "class": "DropDownControl", "enabled": true, "list": [], "sel": 1,
                "shown": true,
            }),
            "reset" => button("Reset Tree/Tattoos".into(), true),
            "findTimelessJewel" => button("Find Timeless Jewel".into(), true),
            "powerReport" if t.power_report => button("Hide Power Report".into(), true),
            "powerReport" => button("Show Power Report".into(), true),
            "specConvert" => button(format!("^x33FF77Convert to {}", to()), old),
            "specConvertAll" => button(format!("^x33FF77Convert all trees to {}", to()), old),
            "versionSelect" => {
                let versions = &self.data.game.tree_versions;
                let list: Vec<String> = versions.iter().map(|v| self.tree_display(v)).collect();
                json!({
                    "class": "DropDownControl", "enabled": true, "list": list,
                    "sel": t.version_sel, "shown": true,
                })
            }
            "treeSearch" => json!({
                "class": "EditControl", "enabled": true, "shown": true, "text": t.search,
                "tooltip": "Uses Lua pattern matching for complex searches.\nPrefix your search with \"oil:\" to search by anoint recipe.\nTo search for multiple terms: (increased.fire.damage|increased.area.of.effect|etc)",
            }),
            "treeHeatMap" => json!({
                "class": "CheckBoxControl", "enabled": true, "label": "Show Node Power:",
                "shown": true, "state": t.heat_map,
                "tooltip": "When enabled, an estimate of the offensive and defensive strength of\neach unallocated passive is calculated and displayed visually.\nOffensive power shows as red, defensive power as blue.",
            }),
            "nodePowerMaxDepthSelect" => json!({
                "class": "DropDownControl", "enabled": true,
                "list": ["All", "5", "10", "15", "Custom"], "sel": t.depth_sel, "shown": true,
                "tooltip": "Limit of Node distance to search (lower = faster)",
            }),
            "nodePowerMaxDepthCustom" if t.depth_sel == DEPTHS.len() => json!({
                "class": "EditControl", "enabled": true, "shown": true, "text": t.custom_depth,
            }),
            "powerReportList.filterSelect" if t.power_report => json!({
                "class": "DropDownControl", "enabled": true, "list": REPORT_FILTERS,
                "sel": t.report_filter, "shown": true,
            }),
            "powerReportList.masteryCheck" if t.power_report => json!({
                "class": "CheckBoxControl", "enabled": true, "label": "Show Masteries:",
                "shown": true, "state": t.report_masteries,
            }),
            _ => return None,
        })
    }

    /// `controlTooltip` of a tree of the drop-down (`specSelect`): what it
    /// has, and what switching to it changes
    pub fn tree_spec_tooltip(&self, index: f64) -> Result<J> {
        let mut tip = Tooltip::default();
        let specs = self.spec_list();
        let at = (index >= 1.0 && index.fract() == 0.0).then_some(index as usize);
        let Some(spec) = at.and_then(|i| specs.get(i - 1).copied()) else {
            return Ok(tip.json());
        };
        let at = index as usize;
        let current = &*self.build.spec;
        let (class, ascend) = super::spec_sets::class_names(spec);
        tip.add_line(16.0, &format!("Class: {class}"));
        tip.add_line(16.0, &format!("Ascendancy: {ascend}"));
        let used = super::spec_sets::points_used(spec);
        tip.add_line(16.0, &format!("Points used: {used}"));
        let allocated = || spec.alloc_nodes.iter().map(|(_, i)| spec.tree_node(*i));
        let sockets = allocated().filter(|n| n.kind == NodeType::Socket).count();
        if sockets > 0 {
            tip.add_line(16.0, &format!("Jewel sockets: {sockets}"));
        }
        if at != self.specs.0 {
            let data = self.data.calc_data();
            let calc = MiscCalculator::new(&self.build, &data)?;
            // The other tree with the jewels in its sockets
            let mut build = self.build.clone();
            for s in &mut build.items.ordered_slots {
                if let Some(node) = s.node_id {
                    s.sel_item_id = spec.jewels.get(node).copied().unwrap_or(0.0);
                }
            }
            build.spec = std::sync::Arc::new(spec.clone());
            let out = calc.calculate_on(&build, &Override::default(), true)?;
            let base = calc.base();
            self.add_stat_compares(
                &mut tip,
                &Outputs {
                    player: &base.player,
                    minion: base.minion.as_ref(),
                },
                &Outputs {
                    player: &out.player,
                    minion: out.minion.as_ref(),
                },
                "^7Switching to this tree will give you:",
                None,
            )?;
            if spec.cur_class_id == current.cur_class_id {
                self.add_respec_cost(&mut tip, current, spec)?;
            }
        }
        let version = self.tree_display(&spec.tree.version);
        tip.add_line(16.0, &format!("^7Game Version: {version}"));
        Ok(tip.json())
    }

    /// The gold it takes to unallocate the current tree's passives the
    /// other one does not have
    fn add_respec_cost(
        &self,
        tip: &mut Tooltip,
        current: &PassiveSpec,
        spec: &PassiveSpec,
    ) -> Result<()> {
        let (mut respec, mut ascend) = (0.0, 0.0);
        for (id, &i) in current.alloc_nodes.iter() {
            let n = current.tree_node(i);
            // Ids from 65536 on are small cluster passives
            let counts = !matches!(n.kind, NodeType::ClassStart | NodeType::AscendClassStart)
                && (!current.tree.cluster_node_map.contains_key(&n.dn)
                    || matches!(n.kind, NodeType::Keystone | NodeType::Socket))
                && id < 65536
                && !spec.alloc_nodes.contains(id);
            if counts && n.ascendancy_name.is_some() {
                ascend += 1.0;
            } else if counts {
                respec += 1.0;
            }
        }
        if respec == 0.0 && ascend == 0.0 {
            return Ok(());
        }
        let level = self.build.info.character_level;
        let gold =
            super::node_tooltip::gold_respec_price(level).ok_or("no gold price for the level")?;
        let total =
            engine::pat::format_num_sep(&super::tooltip::n(respec * gold + ascend * gold * 5.0));
        tip.add_line(
            16.0,
            &format!("^xFFD700{total} Gold ^7required to switch to this tree."),
        );
        for (n, what) in [(respec, "Passive"), (ascend, "Ascendancy")] {
            if n > 0.0 {
                let nodes = if n == 1.0 { "node" } else { "nodes" };
                tip.add_line(16.0, &format!("^7\t{n} {what} {nodes} to be refunded."));
            }
        }
        Ok(())
    }
}

impl TypedSession<'_> {
    /// `treeVersions[v].display`
    pub(super) fn tree_display(&self, v: &str) -> String {
        self.data
            .game
            .tree_version(v)
            .map_or_else(|| v.to_string(), |t| t.display.clone())
    }

    /// `getLatestTreeVersion()`: the latest version, with the active
    /// spec's variant of it (`_ruthless`, ...)
    fn latest_for_spec(&self) -> String {
        let latest = self.data.game.latest_tree_version();
        let suffix = engine::pat::capture(
            &self.build.spec.tree.version,
            &format!("^{}(.*)", engine::pat::escape(latest)),
        )
        .unwrap_or_default();
        format!("{latest}{suffix}")
    }

    /// `main:OpenPopup` of one of the tab's popups, in front
    pub(super) fn open_tree_popup(&mut self, popup: ItemPopup) -> Result<()> {
        self.editor.popups.insert(0, popup);
        self.refresh_item_popups();
        Ok(())
    }

    /// The version drop-down back on the active spec's version
    /// (`SelByValue`, which keeps the selection for one it does not have)
    pub(super) fn select_current_version(&mut self) {
        let v = &self.build.spec.tree.version;
        if let Some(i) = self
            .data
            .game
            .tree_versions
            .iter()
            .position(|x| x.as_str() == &**v)
        {
            self.tree_tab.version_sel = i + 1;
        }
    }

    /// Remove All Tattoos: `RemoveTattooFromNode` of each tattooed node
    /// (its override dropped, the tree's node back, `allMasteryOptions`
    /// false), then the tab's `modFlag` and `buildFlag`
    pub(super) fn remove_all_tattoos(&mut self) -> Result<()> {
        // `ReplaceNode` empties the tattoo's own reminder text, which other
        // specs' nodes with the tattoo share, only when the tree node has
        // none: as `BuildAllDependsAndPaths` did when they loaded
        let spec = Arc::make_mut(&mut self.build.spec);
        let ids: Vec<u32> = spec
            .hash_overrides
            .iter()
            .filter(|(_, o)| o.is_tattoo)
            .map(|(id, _)| *id)
            .collect();
        if ids.iter().any(|id| !spec.index.contains_key(id)) {
            // `RemoveTattooFromNode(nil)`
            return Err(format!("{UPSTREAM_ERROR}attempt to index a nil value"));
        }
        for id in &ids {
            // `ReplaceNode(node, tree.nodes[id])` brings the tree node's
            // reminder text, which the tattoo emptied when it had none
            if spec
                .hash_overrides
                .get(id)
                .is_some_and(|o| o.reminder_text.is_none())
            {
                let i = spec.index[id];
                spec.nodes[i].reminder_wiped = true;
            }
            spec.hash_overrides.remove(id);
        }
        if !ids.is_empty() {
            spec.build_all_depends_and_paths()?;
        }
        for id in &ids {
            let i = spec.index[id];
            spec.nodes[i].all_mastery_options = Some(false);
        }
        self.ui.unsaved = true;
        self.rebuild()
    }

    /// `ConvertToVersion(version, remove, success, ignoreTreeSubType)`
    pub(super) fn convert_to_version(
        &mut self,
        version: &str,
        remove: bool,
        success: bool,
        ignore_sub: bool,
    ) -> Result<()> {
        let version = self.convert_spec(version, remove, ignore_sub)?;
        self.ui.unsaved = true;
        self.rebuild()?;
        if success {
            let msg = format!(
                "The tree has been converted to {}.\nNote that some or all of the passives may have been de-allocated due to changes in the tree.\n\nYou can switch back to the old tree using the tree selector at the bottom left.",
                self.tree_display(&version)
            );
            self.open_tree_popup(ItemPopup::Message {
                title: "Tree Converted".into(),
                lines: msg.split('\n').map(String::from).collect(),
            })?;
        }
        Ok(())
    }

    /// `ConvertAllToVersion(version)`: every spec on another version
    /// converted in its place, then the active one again
    pub(super) fn convert_all_to_version(&mut self, version: &str) -> Result<()> {
        let current = self.specs.0;
        let versions: Vec<String> = self
            .spec_list()
            .iter()
            .map(|s| s.tree.version.to_string())
            .collect();
        for (i, v) in versions.iter().enumerate() {
            if v != version {
                self.switch_spec(i + 1)?;
                self.sync_loadouts()?;
                self.convert_spec(version, true, false)?;
            }
        }
        self.switch_spec(current)?;
        self.sync_loadouts()?;
        self.ui.unsaved = true;
        self.rebuild()
    }

    /// The new spec of `ConvertToVersion`, inserted after the active one
    /// and made active (the old one removed with `remove`), without the
    /// calculation; its version
    fn convert_spec(&mut self, version: &str, remove: bool, ignore_sub: bool) -> Result<String> {
        self.check_active_spec()?;
        let mut version = version.to_string();
        let cur = self.build.spec.tree.version.to_string();
        if !ignore_sub
            && let Some(sub) = engine::pat::capture(&cur, "(_%l+_?%l*)")
            && !engine::pat::is_match(&version, &sub)
        {
            let v = format!("{version}{sub}");
            if self.data.game.tree_versions.contains(&v) {
                version = v;
            }
        }
        // `RestoreUndoState(CreateUndoState(), version)`: no bloodline
        let src = &self.build.spec;
        // `PassiveSpec::new` selects class 0, as upstream's constructor
        let (Some(class), Some(ascend)) = (src.cur_class_id, src.cur_ascend_class_id) else {
            return Err("invariant: a spec without a class".into());
        };
        let hash_list: Vec<u32> = src.alloc_nodes.iter().map(|(k, _)| k).collect();
        let masteries: Vec<(u32, f64)> = src
            .mastery_selections
            .iter()
            .map(|(k, v)| (k, *v))
            .collect();
        let (title, jewels, overrides) = (
            src.title.clone(),
            src.jewels.copied(),
            src.hash_overrides.clone(),
        );
        let tree = self.data.tree(&version)?;
        let mut spec = self.new_spec(tree)?;
        spec.title = title;
        spec.jewels = jewels;
        // The undo state's `hashOverrides`, the same tattoos: those on nodes
        // the other version has replace them, the others are kept and saved
        spec.hash_overrides = overrides;
        spec.import_from_node_list(class, ascend, None, &hash_list, &masteries)?;
        spec.build_cluster_jewel_graphs(&self.build.items, &self.data.game.items)?;
        let active = self.specs.0;
        if self.other_specs.is_empty() {
            // The list held the active spec alone
            self.other_specs.push(None);
        }
        let label = self.specs.1.get(active - 1).cloned().unwrap_or_default();
        self.other_specs.insert(active, Some(Arc::new(spec)));
        self.specs.1.insert(active, label);
        // The undo states of the specs after the active one move down
        let undo = std::mem::take(&mut self.undo);
        self.undo = undo
            .into_iter()
            .map(|(k, v)| (if k > active { k + 1 } else { k }, v))
            .collect();
        if remove {
            // `t_remove(specList, activeSpec)`, then `SetActiveSpec` of the
            // same index: the new spec
            self.other_specs.remove(active - 1);
            self.specs.1.remove(active - 1);
            let undo = std::mem::take(&mut self.undo);
            self.undo = undo
                .into_iter()
                .filter(|(k, _)| *k != active)
                .map(|(k, v)| (if k > active { k - 1 } else { k }, v))
                .collect();
            let new = self.other_specs[active - 1].take().ok_or("no spec")?;
            self.build.spec = new;
            self.spec_activated();
        } else {
            self.switch_spec(active + 1)?;
        }
        self.sync_loadouts()?;
        Ok(version)
    }
}
