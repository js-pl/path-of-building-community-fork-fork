//! The Compare tab (`Classes/CompareTab.lua`): the builds imported to
//! compare the open one with (`Classes/CompareEntry.lua`), each a
//! [`TypedSession`] of its own without the Party tab, their set and skill
//! selectors (`compare.<control>`), and the summary of the stats
//! (`compareImport`, `compare`, `compareSummary` of `oracle/api.lua`).
//!
//! A build to compare with is calculated when it is imported or changed
//! itself, never by an edit of the open build.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::display_stats::{Ctx, Stat};
use super::item_sets::SetKind;
use super::sidebar::{Drop, display_stats};
use super::tooltip::cc;
use super::{NOT_PORTED, Result, TypedData, TypedSession, num};
use engine::actor::OutVal;
use engine::build::Build;
use engine::calcs::Output;
use engine::sf;
use engine::sidebar::SkillInfo;
use engine::xml::Node;
use serde_json::{Map, Value as J, json};

/// The builds to compare with
#[derive(Clone)]
pub(crate) struct CompareTab<'d> {
    pub entries: Vec<TypedSession<'d>>,
    /// `activeCompareIndex`, from 0
    pub active: usize,
}

/// `CompareEntry:SyncCalcsSkillSelection()` as its load calls it: before a
/// calculation made the groups' active skills, so only the group and its
/// active skill are taken over
pub(super) fn sync_calcs_skill(build: &mut Build) {
    let main = build.info.main_socket_group;
    build.calcs.skill_number = main;
    if let Some(g) = build
        .skills
        .as_mut()
        .and_then(|s| s.socket_group_list_mut())
        .and_then(|l| l.get_mut((main as usize).wrapping_sub(1)))
    {
        g.main_active_skill_calcs = g.main_active_skill;
    }
}

/// `CompareTab:GetShortBuildName`: a name after its first " - "
pub(super) fn short_name(name: &str) -> &str {
    name.find(" - ").map_or(name, |i| &name[i + 3..])
}

/// The selectors of the active build, which `compare` gives if they show
/// (upstream's hidden ones keep what another build left in them)
const CONTROLS: [&str; 12] = [
    "compareBuildSelect",
    "compareSpecSelect",
    "compareSkillSetSelect",
    "compareItemSetSelect",
    "compareConfigSetSelect",
    "cmpSocketGroup",
    "cmpMainSkill",
    "cmpSkillPart",
    "cmpStageCount",
    "cmpMineCount",
    "cmpMinion",
    "cmpMinionSkill",
];

/// The control of the build's own that a `cmp...` control stands for
fn own_control(name: &str) -> Option<String> {
    let (host, rest) = match name.strip_prefix("cmpCalcs") {
        Some(r) => ("calcs", r),
        None => ("build", name.strip_prefix("cmp")?),
    };
    let own = match rest {
        "SocketGroup" => "mainSocketGroup",
        "MainSkill" => "mainSkill",
        "SkillPart" => "mainSkillPart",
        "StageCount" => "mainSkillStageCount",
        "MineCount" => "mainSkillMineCount",
        "Minion" => "mainSkillMinion",
        "MinionSkill" => "mainSkillMinionSkill",
        "ShowMinion" if host == "calcs" => "showMinion",
        "Mode" if host == "calcs" => "mode",
        _ => return None,
    };
    Some(format!("{host}.{own}"))
}

/// `SetSel(sel)` on a list: the row, when it changes the selection
fn pick(sel: f64, len: usize, cur: usize) -> Option<usize> {
    let s = sel.min(len as f64).max(1.0) as usize;
    (s != cur && len > 0).then_some(s)
}

impl<'d> TypedSession<'d> {
    /// A build the Compare tab compares with (`CompareEntry:LoadFromXML`),
    /// `None` of a text that is no build
    fn load_entry(data: &'d TypedData, xml: &str, label: &str) -> Result<Option<TypedSession<'d>>> {
        let Ok(mut root) = engine::xml::parse(xml) else {
            return Ok(None);
        };
        let pob = root.children.iter_mut().find_map(|c| match c {
            Node::Element(e) if e.elem == "PathOfBuilding" => Some(e),
            _ => None,
        });
        let Some(pob) = pob else { return Ok(None) };
        // Its Party tab is an empty stub
        pob.children.retain(
            |c| !matches!(c, Node::Element(e) if matches!(e.elem.as_str(), "Party" | "Import")),
        );
        Self::load_root(data, root, Some(label), true).map(Some)
    }

    /// `compareImport`: `CompareTab:ImportBuild(xml, label)`
    pub fn compare_import(&mut self, xml: &str, label: Option<&str>) -> Result<J> {
        let label = label.unwrap_or("Comparison Build");
        let Some(entry) = Self::load_entry(self.data, xml, label)? else {
            return Ok(json!({ "imported": false }));
        };
        let tab = self.compare.get_or_insert_with(|| {
            Box::new(CompareTab {
                entries: Vec::new(),
                active: 0,
            })
        });
        tab.entries.push(entry);
        tab.active = tab.entries.len() - 1;
        Ok(json!({ "imported": true }))
    }

    /// `GetActiveCompare()`
    pub(crate) fn compare_entry(&self) -> Result<&TypedSession<'d>> {
        self.compare
            .as_ref()
            .and_then(|t| t.entries.get(t.active))
            .ok_or_else(|| format!("{}no comparison build", super::UPSTREAM_ERROR))
    }

    /// The active build to compare with, to change it
    pub(crate) fn compare_entry_mut(&mut self) -> Result<&mut TypedSession<'d>> {
        self.compare
            .as_mut()
            .and_then(|t| t.entries.get_mut(t.active))
            .ok_or_else(|| format!("{}no comparison build", super::UPSTREAM_ERROR))
    }

    /// `compare`: the builds to compare with and the active one's selectors
    pub fn compare(&self) -> Result<J> {
        let mut o = Map::new();
        o.insert("name".into(), json!(short_name(&self.name)));
        let Some(tab) = self.compare.as_ref().filter(|t| !t.entries.is_empty()) else {
            o.insert("builds".into(), json!([]));
            return Ok(J::Object(o));
        };
        let labels: Vec<&str> = tab.entries.iter().map(|e| e.name.as_str()).collect();
        o.insert("builds".into(), json!(labels));
        o.insert("active".into(), num((tab.active + 1) as f64));
        // Another loadout of the build itself, whose sets are chosen by it
        let loadout = self.compare_entry()?.compared.as_ref();
        if let Some(l) = loadout {
            let mine = self.open_loadout().unwrap_or_else(|| "Now".into());
            o.insert("loadout".into(), json!({ "mine": mine, "theirs": l.name }));
        }
        let controls: Map<String, J> = CONTROLS
            .iter()
            .filter_map(|c| Some((format!("compare.{c}"), self.compare_control_json(c)?)))
            .filter(|(k, c)| c["shown"] == true && !(loadout.is_some() && k.ends_with("SetSelect")))
            .filter(|(k, _)| loadout.is_none() || k != "compare.compareSpecSelect")
            .collect();
        o.insert("controls".into(), J::Object(controls));
        Ok(J::Object(o))
    }

    /// A set selector's list and selection (`PopulateSetDropdown`)
    fn compare_set_list(&self, kind: SetKind) -> (Vec<String>, usize) {
        let order = self.set_order(kind);
        let active = self.active_set(kind);
        let sel = order.iter().position(|id| *id == active).unwrap_or(0) + 1;
        let list = order.iter().map(|id| self.set_title(kind, *id)).collect();
        (list, sel)
    }

    /// `controls` of `compare.<name>`; `None` for one that is not there
    pub(super) fn compare_control_json(&self, name: &str) -> Option<J> {
        let e = self.compare_entry().ok()?;
        let drop = |(list, sel): (Vec<String>, usize)| {
            let sel = sel as f64;
            let d = Drop {
                list,
                sel,
                ..Drop::default()
            };
            Some(d.json())
        };
        match name {
            _ if name.contains("Calcs") => self.compare_calcs_control(name),
            "compareBuildSelect" => {
                let tab = self.compare.as_ref()?;
                let list = tab.entries.iter().map(|e| e.name.clone()).collect();
                drop((list, tab.active + 1))
            }
            "compareSpecSelect" => drop((e.items_spec_list(), e.specs.0)),
            "compareSkillSetSelect" => drop(e.compare_set_list(SetKind::Skill)),
            "compareItemSetSelect" => drop(e.compare_set_list(SetKind::Item)),
            "compareConfigSetSelect" => drop(e.compare_set_list(SetKind::Config)),
            _ => {
                let own = own_control(name)?;
                let c = &e.controls.skill_select;
                Some(match own.as_str() {
                    "build.mainSocketGroup" => c.socket_group.json(),
                    "build.mainSkill" => c.skill.json(),
                    "build.mainSkillPart" => c.part.json(),
                    "build.mainSkillStageCount" => c.stage.json(),
                    "build.mainSkillMineCount" => c.mine.json(),
                    "build.mainSkillMinion" => c.minion.json(),
                    "build.mainSkillMinionSkill" => c.minion_skill.json(),
                    _ => return None,
                })
            }
        }
    }

    /// `control` of `compare.<name>`
    pub fn compare_control(&mut self, req: &J) -> Result<J> {
        let path = req["path"].as_str().unwrap_or_default();
        let name = path.strip_prefix("compare.").unwrap_or_default();
        let sel = req["sel"].as_f64();
        let click = req["click"].as_bool() == Some(true);
        let done = Ok(json!([]));
        match (name, sel) {
            ("compareBuildSelect", Some(sel)) => {
                self.compare_entry()?;
                let tab = self.compare.as_mut().ok_or("no comparison build")?;
                if let Some(i) = pick(sel, tab.entries.len(), tab.active + 1) {
                    tab.active = i - 1;
                }
            }
            ("removeBtn", None) if click => {
                self.compare_entry()?;
                let tab = self.compare.as_mut().ok_or("no comparison build")?;
                tab.entries.remove(tab.active);
                tab.active = tab.active.min(tab.entries.len().saturating_sub(1));
            }
            ("copyConfigBtn", None) if click => self.copy_compare_config()?,
            ("copySpecBtn" | "copySpecUseBtn", None) if click => {
                self.copy_compare_spec(name == "copySpecUseBtn")?;
            }
            (_, _) if name.starts_with("cfg_p_") => {
                self.compare_entry()?;
                self.compare_option_control(&name["cfg_p_".len()..], req)?;
            }
            (_, _) if name.starts_with("cfg_c_") => {
                let e = self.compare_entry_mut()?;
                e.check_not_compared()?;
                e.compare_option_control(&name["cfg_c_".len()..], req)?;
            }
            ("compareSpecSelect", Some(sel)) => {
                let e = self.compare_entry_mut()?;
                e.check_not_compared()?;
                if let Some(i) = pick(sel, e.specs.1.len(), e.specs.0) {
                    e.switch_spec(i)?;
                    e.rebuild()?;
                }
            }
            (
                "compareSkillSetSelect" | "compareItemSetSelect" | "compareConfigSetSelect",
                Some(sel),
            ) => {
                let kind = match name {
                    "compareSkillSetSelect" => SetKind::Skill,
                    "compareItemSetSelect" => SetKind::Item,
                    _ => SetKind::Config,
                };
                let e = self.compare_entry_mut()?;
                e.check_not_compared()?;
                let (list, cur) = e.compare_set_list(kind);
                if let Some(i) = pick(sel, list.len(), cur) {
                    let id = e.set_order(kind)[i - 1];
                    e.activate_set(kind, Some(id))?;
                }
            }
            _ => {
                if let Some(rest) = name.strip_prefix("primCalcs") {
                    self.compare_entry()?;
                    let own = own_control(&format!("cmpCalcs{rest}"))
                        .ok_or_else(|| format!("{NOT_PORTED}: control {path}"))?;
                    let mut req = req.clone();
                    req["path"] = json!(own);
                    self.refresh_calcs_select()?;
                    return self.control(&req);
                }
                let own =
                    own_control(name).ok_or_else(|| format!("{NOT_PORTED}: control {path}"))?;
                let mut req = req.clone();
                req["path"] = json!(own);
                let e = self.compare_entry_mut()?;
                if own.starts_with("calcs.") {
                    e.refresh_calcs_select()?;
                }
                let r = e.control(&req)?;
                e.keep_compared_pick(&req);
                return Ok(r);
            }
        }
        done
    }

    /// `CopyCompareSpecToPrimary(use)`: the other build's tree, without its
    /// jewels, as a new one of the open build
    fn copy_compare_spec(&mut self, activate: bool) -> Result<()> {
        let entry = self.compare_entry()?;
        let mut spec = self.restored_spec(&entry.build.spec, Default::default())?;
        let title = spec.title.as_deref().unwrap_or("Default");
        let title = format!("{title} (Compared)");
        spec.title = Some(title.clone());
        self.push_spec(std::sync::Arc::new(spec), &title);
        if activate {
            self.select_tree_spec(self.specs.1.len() as f64)?;
            return Ok(());
        }
        self.rebuild()
    }

    /// `compareSummary`: the stats of both builds
    /// (`CompareTab:DrawSummary`'s `DrawStatList`): a row's label, both
    /// values and the difference as drawn
    pub fn compare_summary(&self) -> Result<J> {
        let entry = self.compare_entry()?;
        // A main skill of minions shows the minion's stats
        let minion = |s: &'_ TypedSession| s.main.minion.is_some();
        let (p_minion, c_minion) = (minion(self), minion(entry));
        let (stats, minion_stats) = display_stats();
        let stats = if p_minion || c_minion {
            minion_stats
        } else {
            stats
        };
        let (p, pf) = self.compare_actor(p_minion)?;
        let (c, cf) = entry.compare_actor(c_minion)?;
        let cap = (self.data.game.setup.misc)
            .get("DotDpsCap")
            .copied()
            .unwrap_or(f64::NAN);
        Ok(json!({ "stats": stat_rows(stats, (p, pf), (c, cf), cap) }))
    }

    /// The output and main skill a side's stats are of
    fn compare_actor(&self, minion: bool) -> Result<(&Output, &SkillInfo)> {
        let sb = self.sidebar()?;
        Ok(match (&self.main.minion, &sb.minion_skill) {
            (Some(o), Some(s)) if minion => (o, s),
            _ => (&self.main.player, &sb.main_skill),
        })
    }
}

/// `CompareTab:DrawStatList`
fn stat_rows(
    stats: &[Stat],
    (p, p_skill): (&Output, &SkillInfo),
    (c, c_skill): (&Output, &SkillInfo),
    cap: f64,
) -> Vec<J> {
    let mut rows: Vec<J> = Vec::new();
    let mut gap = false;
    let (p, c) = (Ctx { o: p, cap }, Ctx { o: c, cap });
    for s in stats {
        let Some(stat) = s.stat else {
            gap = true;
            continue;
        };
        if stat == "SkillDPS"
            || s.hide
            || !(super::sidebar::match_flags(s, p_skill) || super::sidebar::match_flags(s, c_skill))
        {
            continue;
        }
        // A table counts as nothing, and so does the other side then
        let val = |x: &Ctx| match (x.get(stat), s.child) {
            (Some(OutVal::Table(t)), Some(k)) => {
                Some(t.get(k).and_then(OutVal::num).unwrap_or(0.0))
            }
            (_, Some(_)) => Some(0.0),
            (Some(OutVal::Table(_) | OutVal::List(_)), None) => None,
            (v, None) => Some(v.and_then(OutVal::num).unwrap_or(0.0)),
        };
        let (a, b) = match (val(&p), val(&c)) {
            (Some(a), Some(b)) => (a, b),
            _ => (0.0, 0.0),
        };
        if (a == 0.0 && b == 0.0) || s.cond.is_some_and(|f| !f(a, &p) && !f(b, &c)) {
            continue;
        }
        let mult = if s.pc || s.modifier { 100.0 } else { 1.0 };
        let text = |v: f64| engine::pat::format_num_sep(&sf!(&format!("%{}", s.fmt), v * mult));
        let mut row = vec![
            format!("{}{}", s.color.unwrap_or("^7"), s.label),
            format!("^7{}", text(a)),
            format!("{}{}", cc("SPLITPERSONALITY"), text(b)),
        ];
        let diff = b - a;
        if !(-0.001..=0.001).contains(&diff) {
            let better = (diff < 0.0) == s.lower_is_better;
            let color = cc(if better { "POSITIVE" } else { "NEGATIVE" });
            let d = sf!(&format!("%+{}", s.fmt), diff * mult);
            let mut d = format!("{color}{}", engine::pat::format_num_sep(&d));
            if a != 0.0 {
                d.push_str(&sf!(" (%+.1f%%)", b / a * 100.0 - 100.0));
            }
            row.push(d);
        }
        if std::mem::take(&mut gap) {
            rows.push(json!({ "gap": true }));
        }
        rows.push(json!(row));
    }
    rows
}
