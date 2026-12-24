//! The Spectre Library (`buildMode:OpenSpectreLibrary`, Manage
//! Spectres...): the build's spectres (`MinionListControl`, which takes
//! drops and removes rows), the spectres to choose from
//! (`MinionSearchListControl` with its search, search mode and sort mode)
//! by the check boxes' categories, the stats of the one selected at a gem
//! level and the areas it is found in (`SpawnListControl`), the rows'
//! tooltips (`AddValueTooltip`), and Save, which sets the build's spectre
//! list.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::item_popups::ItemPopup;
use super::tooltip::{Tooltip, cc, n, skill_color};
use super::{NOT_PORTED, Result, TypedSession, num};
use engine::breakdown::{Arg, lua_format};
use engine::calc_setup::MinionData;
use engine::pat::{captures, gsub, is_match, lower, match_or_pattern, to_number};
use serde_json::{Value as J, json};

/// A list's selection: `selIndex` stays when `selValue` goes
#[derive(Clone, Debug, Default)]
struct Sel {
    index: Option<usize>,
    value: Option<String>,
}

impl Sel {
    /// `SelectIndex(index)`: the row's value, nil past the list
    fn select(&mut self, list: &[String], index: f64) -> bool {
        let row = (index >= 1.0 && index.fract() == 0.0)
            .then(|| list.get(index as usize - 1))
            .flatten();
        self.value = row.cloned();
        if row.is_some() {
            self.index = Some(index as usize);
        }
        row.is_some()
    }

    /// `sel` as `controls` gives it: the index while there is a value
    fn json(&self) -> J {
        match (&self.value, self.index) {
            (Some(_), Some(i)) => num(i as f64),
            _ => J::Null,
        }
    }
}

/// The check boxes of `monsterTypeSort`, in the order they are laid out:
/// the control, what it lets through and its tooltip
const FILTERS: [(&str, &str, &str); 8] = [
    (
        "sortMonsterCheckboxFilterCorpse",
        "corpseList",
        "Hide Spectres found in Acts or Maps and only show\nItemised Corpses obtainable through trade or Rituals.",
    ),
    (
        "sortMonsterCheckboxShowAll",
        "recommendedList",
        "By default only recommended Spectres are shown.\nEnable this box to show all Spectres.",
    ),
    ("sortMonsterCheckboxBeast", "Beast", "Beast"),
    ("sortMonsterCheckboxHumanoid", "Humanoid", "Humanoid"),
    ("sortMonsterCheckboxEldritch", "Eldritch", "Eldritch"),
    ("sortMonsterCheckboxConstruct", "Construct", "Construct"),
    ("sortMonsterCheckboxDemon", "Demon", "Demon"),
    ("sortMonsterCheckboxUndead", "Undead", "Undead"),
];
const CORPSES: usize = 0;
const SHOW_ALL: usize = 1;
/// The first monster category of [`FILTERS`]
const CATEGORIES: usize = 2;

const SORT_MODES: [&str; 12] = [
    "Sort by Names",
    "Sort by Life + ES",
    "Sort by Life",
    "Sort by Energy Shield",
    "Sort by Attack Speed",
    "Sort by Base Damage",
    "Sort by Fire Resistance",
    "Sort by Cold Resistance",
    "Sort by Lightning Resistance",
    "Sort by Chaos Resistance",
    "Sort by Total Resistance",
    "Sort by Movement Speed",
];

#[derive(Clone, Debug)]
pub struct SpectreLibrary {
    /// The build's spectres, as they will be saved
    dest: Vec<String>,
    dest_sel: Sel,
    /// The spectres the check boxes let through
    unfiltered: Vec<String>,
    /// The ones the search lets through, or `None` for `unfiltered` itself,
    /// which upstream then sorts in place
    filtered: Option<Vec<String>>,
    source_sel: Sel,
    search: String,
    /// Names, Skills or Both
    search_mode: usize,
    /// The row of [`SORT_MODES`]
    sort_mode: usize,
    /// The states of the [`FILTERS`]
    filters: [bool; 8],
    /// The gem level the stats are for
    gem_level: String,
    /// The stats shown (`UpdateMinionDisplay`)
    stats: Option<J>,
    /// Where the spectre shown is found
    spawns: Vec<String>,
    spawn_sel: Sel,
}

impl SpectreLibrary {
    /// The list of all spectres as shown
    fn source(&self) -> &Vec<String> {
        self.filtered.as_ref().unwrap_or(&self.unfiltered)
    }
}

impl<'d> TypedSession<'d> {
    fn minion_name(&self, id: &str) -> String {
        self.data
            .game
            .setup
            .minions
            .get(id)
            .and_then(|m| m.str("name"))
            .unwrap_or_default()
            .to_string()
    }

    /// Manage Spectres...: the build's spectres and all spectres
    pub(super) fn open_spectre_library(&mut self) {
        let mut p = SpectreLibrary {
            dest: self.build.info.spectre_list.clone(),
            dest_sel: Sel::default(),
            unfiltered: Vec::new(),
            filtered: None,
            source_sel: Sel::default(),
            search: String::new(),
            search_mode: 1,
            sort_mode: 1,
            // Recommended spectres of every category
            filters: std::array::from_fn(|i| i >= CATEGORIES),
            gem_level: "20".into(),
            stats: None,
            spawns: Vec::new(),
            spawn_sel: Sel::default(),
        };
        p.unfiltered = self.spectres_let_through(&p.filters);
        self.spectre_sort(&mut p);
        // The list is another table than the one it is filtered from, until
        // it is first filtered
        p.filtered = Some(p.unfiltered.clone());
        self.editor
            .popups
            .insert(0, ItemPopup::SpectreLibrary(Box::new(p)));
        self.refresh_item_popups();
    }

    /// `buildSourceList`: the spectres of the categories checked, one
    /// category after the other, each by id
    fn spectres_let_through(&self, filters: &[bool; 8]) -> Vec<String> {
        let minions = &self.data.game.setup.minions;
        let mut spectres: Vec<(&String, &MinionData)> = minions
            .iter()
            .filter(|(_, m)| m.str("limit") == Some("ActiveSpectreLimit"))
            .filter(|(_, m)| filters[SHOW_ALL] || m.recommended_spectre)
            .filter(|(_, m)| !filters[CORPSES] || m.flag("itemisedCorpse"))
            .collect();
        spectres.sort_by_key(|(id, _)| *id);
        (CATEGORIES..FILTERS.len())
            .filter(|&i| filters[i])
            .flat_map(|i| {
                spectres
                    .iter()
                    .filter(move |(_, m)| m.str("monsterCategory") == Some(FILTERS[i].1))
            })
            .map(|(id, _)| (*id).clone())
            .collect()
    }

    /// `sortSourceList()`: by the sort mode, then by name
    fn spectre_sort(&self, p: &mut SpectreLibrary) {
        let setup = &self.data.game.setup;
        let es_ratio = setup.game_constant("EnergyShieldRatioOfLife");
        let mode = p.sort_mode;
        // What the mode sorts by, ascending
        let value = |m: &MinionData| {
            let n = |k: &str| m.num(k).unwrap_or(0.0);
            match mode {
                1 => 0.0,
                2 => -(n("life") + n("energyShield") * es_ratio / 100.0 * n("life")),
                3 => -n("life"),
                4 => -(n("energyShield") * es_ratio / 100.0 * n("life")),
                5 => n("attackTime"),
                6 => -n("damage"),
                7 => -n("fireResist"),
                8 => -n("coldResist"),
                9 => -n("lightningResist"),
                10 => -n("chaosResist"),
                11 => {
                    -(n("fireResist") + n("coldResist") + n("lightningResist") + n("chaosResist"))
                }
                _ => -n("baseMovementSpeed"),
            }
        };
        let list = p.filtered.as_mut().unwrap_or(&mut p.unfiltered);
        let mut rows: Vec<(f64, &str, String)> = std::mem::take(list)
            .into_iter()
            .filter_map(|id| {
                let m = setup.minions.get(&id)?;
                Some((value(m), m.str("name").unwrap_or_default(), id))
            })
            .collect();
        engine::calcs::lua_sort(
            &mut rows,
            |a, b| {
                if a.0 == b.0 { a.1 < b.1 } else { a.0 < b.0 }
            },
        );
        *list = rows.into_iter().map(|(_, _, id)| id).collect();
    }

    /// `UpdateMinionDisplay(selected)`: the stats at the gem level's
    /// monster level and where the spectre is found
    fn spectre_display(&mut self, p: &mut SpectreLibrary, id: &str) -> Result<()> {
        self.last_minion = Some(id.to_string());
        let game = &self.data.game;
        let m = game.setup.minions.get(id).ok_or("no such minion")?;
        let gem_level = to_number(&p.gem_level)
            .ok_or_else(|| {
                format!(
                    "{}bad argument #1 to 'm_max' (number expected, got string)",
                    super::UPSTREAM_ERROR
                )
            })?
            .clamp(1.0, 40.0);
        let level = game
            .skills
            .skills
            .get("RaiseSpectre")
            .and_then(|s| s.level(gem_level))
            .and_then(|l| l.values.get(1))
            .ok_or_else(|| format!("{NOT_PORTED}: a gem level of {gem_level} (upstream fails)"))?
            .min(100.0);
        let base = |table: &str| {
            game.setup.tables[table]
                .get(&n(level))
                .copied()
                .unwrap_or(f64::NAN)
        };
        let num_of = |k: &str| m.num(k).unwrap_or(0.0);
        let life = base("monsterLifeTable") * num_of("life");
        let es_ratio = game.setup.game_constant("EnergyShieldRatioOfLife") / 100.0;
        let es = m
            .num("energyShield")
            .map_or(0.0, |es| life * (es * es_ratio));
        let armour = m.num("armour").unwrap_or(1.0) * base("monsterArmourTable");
        let evasion = m.num("evasion").unwrap_or(1.0) * base("monsterEvasionTable");
        let last_mod = |name: &str| {
            let last = m.mod_list.iter().rfind(|x| x.name.as_str() == name);
            last.and_then(|x| x.value.as_number()).unwrap_or(0.0)
        };
        let resist = |c: &str, k: &str| format!("{}{}", cc(c), n(num_of(k)));
        let resists = [
            resist("FIRE", "fireResist"),
            resist("COLD", "coldResist"),
            resist("LIGHTNING", "lightningResist"),
            resist("CHAOS", "chaosResist"),
        ]
        .join("^7 / ");
        p.stats = Some(json!({
            "name": format!("^7{}", m.str("name").unwrap_or_default()),
            "life": num(life.floor()),
            "energyShield": num(es.floor()),
            "armour": num((armour + 0.5).floor()),
            "evasion": num((evasion + 0.5).floor()),
            "block": format!(
                "{}% / {}%",
                n(last_mod("BlockChance")),
                n(last_mod("SpellBlockChance"))
            ),
            "resists": resists,
            "movementSpeed": format!("{} m/s", n(num_of("baseMovementSpeed") / 10.0)),
        }));
        p.spawns = m.spawn_location.clone();
        Ok(())
    }

    pub(super) fn describe_spectre_library(&self, p: &SpectreLibrary) -> J {
        let names = |l: &[String]| l.iter().map(|id| self.minion_name(id)).collect::<Vec<_>>();
        let add = p
            .source_sel
            .value
            .as_ref()
            .is_some_and(|v| !p.dest.contains(v));
        let mut popup = json!({
            "title": "Spectre Library",
            "lines": [],
            "buttons": [
                { "name": "cancel", "label": "Cancel", "enabled": true },
                { "name": "save", "label": "Save", "enabled": true },
            ],
            "controls": [
                {
                    "class": "ButtonControl", "enabled": p.dest_sel.value.is_some(),
                    "label": "Remove", "path": "popup.list.delete", "shown": true,
                },
                {
                    "class": "ButtonControl", "enabled": add, "label": "Add",
                    "path": "popup.source.add", "shown": true,
                },
                {
                    "class": "MinionListControl", "enabled": true,
                    "label": "^7Spectres in Build:", "list": names(&p.dest),
                    "path": "popup.list", "sel": p.dest_sel.json(), "shown": true,
                },
                {
                    "class": "DropDownControl", "enabled": true, "list": SORT_MODES,
                    "path": "popup.source.sortModeDropDown", "sel": num(p.sort_mode as f64),
                    "shown": true,
                },
                {
                    "class": "EditControl", "enabled": true, "path": "popup.source.searchText",
                    "shown": true, "text": p.search,
                },
                {
                    "class": "DropDownControl", "enabled": true, "list": ["Names", "Skills", "Both"],
                    "path": "popup.source.searchModeDropDown", "sel": num(p.search_mode as f64),
                    "shown": true,
                },
                {
                    "class": "MinionSearchListControl", "enabled": true,
                    "label": "^7Available Spectres:", "list": names(p.source()),
                    "path": "popup.source", "sel": p.source_sel.json(), "shown": true,
                },
                {
                    "class": "EditControl", "enabled": true, "label": "^7Gem Level:",
                    "path": "popup.minionGemLevel", "shown": true, "text": p.gem_level,
                },
                {
                    "class": "SpawnListControl", "enabled": true, "label": "^7Spawns:",
                    "list": p.spawns, "path": "popup.spawnLocations",
                    "sel": p.spawn_sel.json(), "shown": true,
                },
            ],
        });
        if let Some(controls) = popup["controls"].as_array_mut() {
            for c in controls.iter_mut().filter_map(J::as_object_mut) {
                // Nothing selected: no `sel`
                c.retain(|k, v| k != "sel" || !v.is_null());
            }
            for ((name, _, tooltip), state) in FILTERS.iter().zip(p.filters) {
                controls.push(json!({
                    "class": "CheckBoxControl", "enabled": true, "label": "",
                    "path": format!("popup.{name}"), "shown": true, "state": state,
                    "tooltip": tooltip,
                }));
            }
        }
        if let Some(stats) = &p.stats {
            popup["minion"] = stats.clone();
        }
        popup
    }

    /// `DoesEntryMatchFilters`: a malformed pattern matches nothing
    fn spectre_matches(&self, search: &str, id: &str, mode: usize) -> bool {
        let found = |s: &str| match_or_pattern(&lower(s), search).unwrap_or(false);
        let Some(m) = self.data.game.setup.minions.get(id) else {
            return false;
        };
        if (mode == 1 || mode == 3) && found(m.str("name").unwrap_or_default()) {
            return true;
        }
        if mode == 2 || mode == 3 {
            let skills = &self.data.game.skills.skills;
            return m
                .skill_list
                .iter()
                .filter_map(|s| skills.get(s))
                .any(|s| found(&s.name));
        }
        false
    }

    /// `ListFilterChanged(buf, filterMode)`, then `sortSourceList()`: the
    /// first row the search lets through is selected before the sort
    fn spectre_filter(&mut self, p: &mut SpectreLibrary) -> Result<()> {
        let search = gsub(&lower(&p.search), "[%-%.%+%[%]%$%^%%%?%*]", "%%%0");
        if is_match(&search, "%S") {
            let found: Vec<String> = p
                .unfiltered
                .iter()
                .filter(|id| self.spectre_matches(&search, id, p.search_mode))
                .cloned()
                .collect();
            let first = p.source_sel.select(&found, 1.0);
            p.filtered = Some(found);
            if first {
                self.spectre_selected(p, false)?;
            }
        } else {
            p.filtered = None;
        }
        self.spectre_sort(p);
        Ok(())
    }

    /// `OnSelect` of the build's list or of all spectres
    fn spectre_selected(&mut self, p: &mut SpectreLibrary, dest: bool) -> Result<()> {
        let sel = if dest { &p.dest_sel } else { &p.source_sel };
        match sel.value.clone() {
            Some(id) => self.spectre_display(p, &id),
            None => Ok(()),
        }
    }

    /// `AddSel` of the spectres list: its selection joins the build's
    fn spectre_add_sel(p: &mut SpectreLibrary) {
        if let Some(v) = &p.source_sel.value
            && !p.dest.contains(v)
        {
            p.dest.push(v.clone());
        }
    }

    pub(super) fn spectre_library_control(
        &mut self,
        p: &mut SpectreLibrary,
        name: &str,
        req: &J,
    ) -> Result<()> {
        let click = req["click"].as_bool() == Some(true);
        let sel = req["sel"].as_f64();
        match name {
            "list.delete" if click => {
                // `OnSelDelete(selIndex, selValue)`, enabled or not
                // `t_remove(list, nil)` takes the last one
                let at = p.dest_sel.index.unwrap_or(p.dest.len());
                if (1..=p.dest.len()).contains(&at) {
                    p.dest.remove(at - 1);
                }
                p.dest_sel = Sel::default();
            }
            "source.add" if click => Self::spectre_add_sel(p),
            "source.searchText" => {
                let text = req["text"].as_str().ok_or("no text")?;
                p.search = text.to_string();
                self.spectre_filter(p)?;
            }
            "source.searchModeDropDown" => {
                // `SetSel`: clamped, a change filters
                let sel = sel.ok_or("no sel")?.clamp(1.0, 3.0) as usize;
                if sel != p.search_mode {
                    p.search_mode = sel;
                    self.spectre_filter(p)?;
                }
            }
            "source.sortModeDropDown" => {
                let last = SORT_MODES.len() as f64;
                let sel = sel.ok_or("no sel")?.clamp(1.0, last) as usize;
                if sel != p.sort_mode {
                    p.sort_mode = sel;
                    self.spectre_sort(p);
                }
            }
            "minionGemLevel" => {
                p.gem_level = req["text"].as_str().ok_or("no text")?.to_string();
                if let Some(id) = self.last_minion.clone() {
                    self.spectre_display(p, &id)?;
                }
            }
            _ if req["state"].is_boolean() && FILTERS.iter().any(|f| f.0 == name) => {
                let at = FILTERS.iter().position(|f| f.0 == name).unwrap_or(0);
                p.filters[at] = req["state"].as_bool() == Some(true);
                p.unfiltered = self.spectres_let_through(&p.filters);
                self.spectre_filter(p)?;
            }
            "list" if super::list_order::move_to(req).is_some() => {
                // A row dragged within the list
                if p.dest_sel.select(&p.dest, sel.unwrap_or(0.0)) {
                    self.spectre_selected(p, true)?;
                    let at = p.dest_sel.index.unwrap_or(1);
                    let to = super::list_order::move_to(req).unwrap_or(0.0);
                    if super::list_order::move_row(&mut p.dest, at, to)?.is_some() {
                        p.dest_sel.value = None;
                    }
                }
            }
            "source" if req["dragTo"].is_string() => {
                // A spectre dropped on the build's, before row `at`
                if req["dragTo"].as_str() != Some("popup.list") {
                    return Err(format!("no drag target {}", req["dragTo"]));
                }
                if p.source_sel.select(
                    p.filtered.as_ref().unwrap_or(&p.unfiltered),
                    sel.unwrap_or(0.0),
                ) {
                    self.spectre_selected(p, false)?;
                    let v = p.source_sel.value.clone().unwrap_or_default();
                    if !p.dest.contains(&v) {
                        let at = req["at"].as_f64().unwrap_or(p.dest.len() as f64 + 1.0);
                        if at < 1.0 || at.fract() != 0.0 || at as usize > p.dest.len() + 1 {
                            return Err(format!("no row {at}"));
                        }
                        p.dest.insert(at as usize - 1, v);
                    }
                    p.source_sel.value = None;
                }
            }
            "list" | "source" | "spawnLocations" if req["dragTo"].is_string() => {
                return Err(format!("no drag target {}", req["dragTo"]));
            }
            "list" | "source" if sel.is_some() => {
                let sel = sel.unwrap_or(0.0);
                if name == "list" {
                    if p.dest_sel.select(&p.dest, sel) {
                        self.spectre_selected(p, true)?;
                    }
                } else if p
                    .source_sel
                    .select(p.filtered.as_ref().unwrap_or(&p.unfiltered), sel)
                {
                    self.spectre_selected(p, false)?;
                    if click && req["doubleClick"].as_bool() == Some(true) {
                        Self::spectre_add_sel(p);
                    }
                }
            }
            "spawnLocations" if sel.is_some() => {
                p.spawn_sel.select(&p.spawns, sel.unwrap_or(0.0));
            }
            "list" if req["key"].as_str() == Some("DELETE") => {
                if let Some(i) = p.dest_sel.index.filter(|_| p.dest_sel.value.is_some()) {
                    p.dest.remove(i - 1);
                    p.dest_sel = Sel::default();
                }
            }
            "source" | "spawnLocations" if req["key"].is_string() => {}
            _ => return Err(format!("{NOT_PORTED}: control popup.{name}")),
        }
        Ok(())
    }

    /// Save: the build's spectre list, and a calculation
    pub(super) fn spectre_library_save(&mut self, p: &SpectreLibrary) -> Result<()> {
        self.build.info.spectre_list = p.dest.clone();
        self.ui.unsaved = true;
        self.rebuild()?;
        self.refresh_controls()
    }

    /// `controlTooltip` of a row: `AddValueTooltip`
    pub(super) fn spectre_row_tooltip(
        &self,
        p: &SpectreLibrary,
        name: &str,
        index: Option<usize>,
    ) -> Result<J> {
        let list = match name {
            "list" => &p.dest,
            "source" => p.source(),
            "spawnLocations" => {
                let area = index.and_then(|i| i.checked_sub(1));
                return Ok(self.area_tooltip(area.and_then(|i| p.spawns.get(i))));
            }
            _ => return Err(format!("{NOT_PORTED}: the tooltip of popup.{name}")),
        };
        let mut tip = Tooltip::default();
        let id = index
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| list.get(i));
        if let Some(m) = id.and_then(|id| self.data.game.setup.minions.get(id)) {
            let n = |k: &str| m.num(k).unwrap_or(0.0);
            let f = |fmt: &str, v: f64| lua_format(fmt, &[Arg::Num(v)]);
            tip.add_line(20.0, &format!("^7{}", m.str("name").unwrap_or_default()));
            tip.add_separator(2.0);
            tip.add_line(14.0, &f("^7Life Multiplier: x%.2f", n("life")));
            if let Some(es) = m.num("energyShield") {
                tip.add_line(14.0, &f("^7Energy Shield: %d%% of base Life", es * 100.0));
            }
            if let Some(a) = m.num("armour") {
                tip.add_line(14.0, &f("^7Armour Multiplier: x%.2f", 1.0 + a));
            }
            if let Some(e) = m.num("evasion") {
                tip.add_line(14.0, &f("^7Evasion Multiplier: x%.2f", 1.0 + e));
            }
            tip.add_line(
                14.0,
                &lua_format(
                    "^7Resistances: %s%d ^7/ %s%d ^7/ %s%d ^7/ %s%d",
                    &[
                        Arg::Str(cc("FIRE")),
                        Arg::Num(n("fireResist")),
                        Arg::Str(cc("COLD")),
                        Arg::Num(n("coldResist")),
                        Arg::Str(cc("LIGHTNING")),
                        Arg::Num(n("lightningResist")),
                        Arg::Str(cc("CHAOS")),
                        Arg::Num(n("chaosResist")),
                    ],
                ),
            );
            tip.add_line(14.0, &f("^7Base Damage: x%.2f", n("damage")));
            tip.add_line(14.0, &f("^7Base Attack Speed: %.2f", 1.0 / n("attackTime")));
            tip.add_line(
                14.0,
                &f("^7Base Movement Speed: %.2f", n("baseMovementSpeed") / 10.0),
            );
            if !m.skill_list.is_empty() {
                tip.add_separator(10.0);
                let skills = &self.data.game.skills.skills;
                for s in m.skill_list.iter().filter_map(|s| skills.get(s)) {
                    let color = skill_color(s.color).unwrap_or(cc("NORMAL"));
                    tip.add_line(14.0, &format!("^7Skill: {color}{}", s.name));
                }
            }
            tip.add_separator(10.0);
            // The area in one colour, its act or `(Map)` in white, the
            // areas lined up below each other
            for (i, area) in m.spawn_location.iter().enumerate() {
                let c = cc("RELIC");
                let spawn = match captures(area, "^(.-)%s*(%b())%s*$").as_deref() {
                    Some([name, bracket]) => format!("{c}{name} ^7{bracket}"),
                    _ => format!("{c}{area}"),
                };
                let before = if i == 0 { "Spawn: " } else { "            " };
                tip.add_line(14.0, &format!("^7{before}{spawn}"));
            }
        }
        Ok(tip.json())
    }

    /// `SpawnListClass:AddValueTooltip`: the area of a row
    fn area_tooltip(&self, name: Option<&String>) -> J {
        let mut tip = Tooltip::default();
        let Some(name) = name else {
            return tip.json();
        };
        let areas = &self.data.game.world_areas;
        let Some(area) = areas.iter().find(|a| a.name == *name) else {
            tip.add_line(14.0, &format!("^7World area not found: {name}"));
            return tip.json();
        };
        tip.add_line(18.0, &area.name);
        for line in &area.description {
            tip.add_line(14.0, &format!("{}\"{line}\"", cc("CURRENCY")));
        }
        if !area.bosses.is_empty() {
            let bosses = area.bosses.join(", ");
            tip.add_line(14.0, &format!("{}Bosses: ^7{bosses}", cc("UNIQUE")));
        }
        tip.add_line(14.0, &format!("^7Area Level: {}", n(area.level)));
        tip.add_separator(10.0);
        tip.add_line(14.0, "^7Spectres:");
        for monster in &area.monsters {
            tip.add_line(14.0, &format!(" - {monster}"));
        }
        tip.json()
    }
}
