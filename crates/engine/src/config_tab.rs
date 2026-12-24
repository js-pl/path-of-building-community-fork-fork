//! The Configuration tab's state (`Classes/ConfigTab.lua`) without its UI:
//! the config sets with their inputs, placeholders and custom modifier
//! blocks, as a build file loads them.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use crate::config::{CustomBlock, Inputs, Val};
use crate::mods::convert::{array, get};
use crate::pat;
use crate::xml::Element;
use lua::Value;
use std::collections::BTreeMap;

pub type Result<T> = std::result::Result<T, String>;

/// The value a new config set gives an option (`defaultState`, the
/// `defaultIndex` entry of its list) and its placeholder
/// (`defaultPlaceholderState`)
#[derive(Clone, Debug, PartialEq)]
pub struct OptionDefault {
    pub var: String,
    pub state: Option<Val>,
    pub placeholder: Option<Val>,
    /// `configTab.defaultState[var]`: the value a saved input is compared
    /// with
    pub saved: Option<Val>,
}

fn val(v: &Value) -> Option<Val> {
    match v {
        Value::Bool(b) => Some(Val::Bool(*b)),
        Value::Number(n) => Some(Val::Number(*n)),
        Value::Str(s) => Some(Val::Str(s.to_str_lossy().into())),
        _ => None,
    }
}

/// The defaults of the options of `Modules/ConfigOptions.lua` (`varList`)
pub fn option_defaults(var_list: &Value) -> Vec<OptionDefault> {
    let mut out = Vec::new();
    for v in array(var_list) {
        let Value::Str(var) = get(&v, "var") else {
            continue;
        };
        let default = val(&get(&v, "defaultState"));
        let mut state = default.clone();
        let index = get(&v, "defaultIndex").as_number();
        let list = array(&get(&v, "list"));
        if let Some(i) = index {
            state = list.get(i as usize - 1).and_then(|e| val(&get(e, "val")));
        }
        let typ = get(&v, "type");
        let saved = match typ
            .as_str()
            .map(|t| t.to_str_lossy().into_owned())
            .as_deref()
        {
            Some("check") => default.or(Some(Val::Bool(false))),
            Some("count" | "integer" | "countAllowZero" | "float") => {
                default.or(Some(Val::Number(0.0)))
            }
            Some("list") => list
                .get(index.map_or(0, |i| i as usize - 1))
                .and_then(|e| val(&get(e, "val"))),
            Some("text") => default.or(Some(Val::Str("".into()))),
            _ => default,
        };
        out.push(OptionDefault {
            var: var.to_str_lossy().into_owned(),
            state,
            placeholder: val(&get(&v, "defaultPlaceholderState")),
            saved,
        });
    }
    out
}

/// A config set: options' inputs and placeholders, and custom mods
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigSet {
    pub id: f64,
    pub title: Option<String>,
    pub input: Inputs,
    pub placeholder: Inputs,
    pub custom_mods: Vec<CustomBlock>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfigTab {
    pub config_sets: BTreeMap<i64, ConfigSet>,
    pub config_set_order_list: Vec<f64>,
    pub active_config_set_id: f64,
}

fn key(id: f64) -> i64 {
    id as i64
}

fn default_block() -> CustomBlock {
    CustomBlock {
        title: Some("Default".into()),
        enabled: true,
        text: String::new(),
    }
}

impl ConfigTab {
    /// `NewConfigSet(id, title)`
    pub fn new_set(&mut self, id: f64, title: Option<&str>, defaults: &[OptionDefault]) {
        let mut set = ConfigSet {
            id,
            title: title.map(String::from),
            input: Inputs::new(),
            placeholder: Inputs::new(),
            custom_mods: vec![default_block()],
        };
        for d in defaults {
            if let Some(v) = &d.state {
                set.input.insert(d.var.clone(), v.clone());
            }
            if let Some(v) = &d.placeholder {
                set.placeholder.insert(d.var.clone(), v.clone());
            }
        }
        self.config_sets.insert(key(id), set);
    }

    /// A new tab: set 1, active
    pub fn new(defaults: &[OptionDefault]) -> ConfigTab {
        let mut tab = ConfigTab {
            config_sets: BTreeMap::new(),
            config_set_order_list: vec![1.0],
            active_config_set_id: 1.0,
        };
        tab.new_set(1.0, None, defaults);
        tab
    }

    pub fn active(&self) -> &ConfigSet {
        &self.config_sets[&key(self.active_config_set_id)]
    }

    pub fn active_mut(&mut self) -> &mut ConfigSet {
        self.config_sets
            .get_mut(&key(self.active_config_set_id))
            .unwrap()
    }

    /// An `<Input>` or `<Placeholder>` element of a set
    fn set_input(&mut self, node: &Element, id: f64) -> Result<()> {
        let set = self
            .config_sets
            .get_mut(&key(id))
            .ok_or_else(|| format!("no config set {id}"))?;
        let name = node.attr("name");
        match node.elem.as_str() {
            "Input" => {
                let name = name
                    .ok_or("'Input' element missing name attribute")?
                    .to_string();
                let v = if let Some(n) = node.attr("number") {
                    Val::Number(pat::to_number(n).unwrap_or(f64::NAN))
                } else if let Some(s) = node.attr("string") {
                    let s = match name.as_str() {
                        "enemyIsBoss" => {
                            let titled = pat::gsub_fn(&pat::lower(s), "(%l)(%w*)", |c| {
                                Some(c[0].to_uppercase() + &c[1])
                            });
                            let s = pat::gsub(&titled, "Uber Atziri", "Boss");
                            let s = pat::gsub(&s, "Shaper", "Pinnacle");
                            pat::gsub(&s, "Sirus", "Pinnacle")
                        }
                        "presetBossSkills" => pat::gsub(s, "^Uber ", ""),
                        _ => s.to_string(),
                    };
                    Val::Str(s.as_str().into())
                } else if let Some(b) = node.attr("boolean") {
                    Val::Bool(b == "true")
                } else {
                    return Err(
                        "'Input' element missing number, string or boolean attribute".into(),
                    );
                };
                set.input.insert(name, v);
            }
            "Placeholder" => {
                let name = name
                    .ok_or("'Placeholder' element missing name attribute")?
                    .to_string();
                if let Some(n) = node.attr("number") {
                    set.placeholder
                        .insert(name, Val::Number(pat::to_number(n).unwrap_or(f64::NAN)));
                } else if let Some(s) = node.attr("string") {
                    // Upstream puts a string placeholder in the inputs
                    set.input.insert(name, Val::Str(s.into()));
                } else {
                    return Err("'Placeholder' element missing number".into());
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn block(node: &Element) -> CustomBlock {
        CustomBlock {
            title: Some(node.attr("title").unwrap_or("Default").to_string()),
            enabled: node.attr("enabled").is_none_or(|e| e == "true"),
            text: node.text().unwrap_or_default().to_string(),
        }
    }

    /// `ConfigTabClass:Load(xml)`
    pub fn load(xml: &Element, defaults: &[OptionDefault]) -> Result<ConfigTab> {
        let mut tab = ConfigTab {
            config_sets: BTreeMap::new(),
            config_set_order_list: vec![1.0],
            active_config_set_id: 1.0,
        };
        if xml.empty {
            tab.new_set(1.0, Some("Default"), defaults);
        }
        // Places count every child, as `ipairs(xml)` does
        let children = xml
            .children
            .iter()
            .enumerate()
            .filter_map(|(i, c)| match c {
                crate::xml::Node::Element(e) => Some((i, e)),
                crate::xml::Node::Text(_) => None,
            });
        for (index, node) in children {
            if node.elem != "ConfigSet" {
                if !tab.config_sets.contains_key(&1) {
                    tab.new_set(1.0, Some("Default"), defaults);
                }
                if node.elem == "CustomModifierBlock" {
                    let b = Self::block(node);
                    tab.config_sets.get_mut(&1).unwrap().custom_mods.push(b);
                } else {
                    tab.set_input(node, 1.0)?;
                }
            } else {
                let id = node
                    .attr("id")
                    .and_then(pat::to_number)
                    .ok_or("config set without an id")?;
                tab.new_set(id, Some(node.attr("title").unwrap_or("Default")), defaults);
                // `configSetOrderList[index] = id`
                while tab.config_set_order_list.len() < index + 1 {
                    tab.config_set_order_list.push(f64::NAN);
                }
                tab.config_set_order_list[index] = id;
                tab.config_sets
                    .get_mut(&key(id))
                    .unwrap()
                    .custom_mods
                    .clear();
                for child in node.elements() {
                    if child.elem == "CustomModifierBlock" {
                        let b = Self::block(child);
                        tab.config_sets
                            .get_mut(&key(id))
                            .unwrap()
                            .custom_mods
                            .push(b);
                    } else {
                        tab.set_input(child, id)?;
                    }
                }
            }
        }
        // `ipairs` stops at the first hole
        if let Some(n) = tab.config_set_order_list.iter().position(|x| x.is_nan()) {
            tab.config_set_order_list.truncate(n);
        }
        // Legacy custom mods
        for &id in &tab.config_set_order_list.clone() {
            let Some(set) = tab.config_sets.get_mut(&key(id)) else {
                continue;
            };
            let legacy = match set.input.get("customMods") {
                Some(v) => v.text(),
                None => String::new(),
            };
            let empty = set.custom_mods.is_empty()
                || (set.custom_mods.len() == 1 && set.custom_mods[0].text.is_empty());
            if !legacy.is_empty() && empty {
                set.custom_mods = vec![CustomBlock {
                    text: legacy,
                    ..default_block()
                }];
            } else if set.custom_mods.is_empty() {
                set.custom_mods = vec![default_block()];
            }
            set.input.remove("customMods");
        }
        // `SetActiveConfigSet(id)`
        let mut id = xml
            .attr("activeConfigSet")
            .and_then(pat::to_number)
            .unwrap_or(1.0);
        if tab.config_set_order_list.is_empty() {
            tab.config_set_order_list.push(1.0);
            tab.new_set(1.0, None, defaults);
        }
        if !tab.config_sets.contains_key(&key(id)) || id.fract() != 0.0 {
            id = tab.config_set_order_list[0];
        }
        tab.active_config_set_id = id;
        Ok(tab)
    }
}

crate::codec_struct!(OptionDefault {
    var,
    state,
    placeholder,
    saved
});

/// An entry of `Modules/ConfigOptions.lua` as the Configuration tab's
/// controls show it: a section, or an option with its control, label,
/// tooltip and the rules that show it
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigVar {
    /// A section's label (`section`) and column
    pub section: Option<String>,
    pub col: Option<f64>,
    pub var: Option<String>,
    /// `type`: `check`, `count`, `list`, ...
    pub kind: Option<String>,
    pub label: Option<String>,
    /// A text `tooltip`
    pub tooltip: Option<String>,
    /// Whether `tooltip` is a function, which the typed session ports by
    /// the option's name
    pub tooltip_fn: bool,
    /// A list's entries: the label the drop-down shows and the value
    pub list: Vec<(String, Option<Val>)>,
    /// The lines of `tooltipFunc` for each entry of the list, a separator
    /// without a text: empty for a list without one
    pub entry_tooltips: Vec<Vec<(f64, Option<String>)>>,
    pub default_index: Option<f64>,
    pub default_state: Option<Val>,
    pub default_placeholder: Option<Val>,
    /// The `ifCond`, `ifSkill`, ... rules in upstream's order, with their
    /// names (one or a list)
    pub rules: Vec<(String, Vec<String>)>,
    pub imply_cond: Option<String>,
    pub imply_cond_list: Vec<String>,
    pub imply_minion_cond: Option<String>,
    pub imply_enemy_cond: Option<String>,
    /// Whether it has an `apply` function
    pub apply: bool,
    pub hide_if_invalid: bool,
    pub include_transfigured: bool,
    pub resizable: bool,
    /// `legacy`: hidden even when all options are shown
    pub legacy: bool,
}

/// The rules `ConfigTab` checks, in the order it adds them
pub const CONFIG_RULES: [&str; 16] = [
    "ifNode",
    "ifOption",
    "ifCond",
    "ifMinionCond",
    "ifEnemyCond",
    "ifCondTrue",
    "ifMult",
    "ifEnemyMult",
    "ifStat",
    "ifEnemyStat",
    "ifTagType",
    "ifFlag",
    "ifMod",
    "ifSkill",
    "ifSkillFlag",
    "ifSkillData",
];

fn text(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_str_lossy().into_owned()),
        Value::Number(n) => Some(pat::num(*n)),
        _ => None,
    }
}

type EntryTooltip = Vec<(f64, Option<String>)>;

/// `applyPantheonDescription`: a god's souls with their mods
fn pantheon_tooltip(val: &str, data: &Value) -> EntryTooltip {
    let mut out = Vec::new();
    if val == "None" {
        return out;
    }
    for soul in array(&get(&get(&get(data, "pantheons"), val), "souls")) {
        let lines: Vec<String> = array(&get(&soul, "mods"))
            .iter()
            .filter_map(|m| text(&get(m, "line")))
            .collect();
        let name = text(&get(&soul, "name")).unwrap_or_default();
        out.push((20.0, Some(format!("^8{name}"))));
        out.push((14.0, Some(format!("^6{}", lines.join("\n")))));
        out.push((10.0, None));
    }
    out
}

/// `banditTooltip`
fn bandit_tooltip(val: &str) -> EntryTooltip {
    let benefit = match val {
        "Oak" => "+40 to Maximum ^xE05030Life",
        "Kraityn" => "8% increased Movement Speed",
        "Alira" => "+15% to all Elemental Resistances",
        _ => "Grants 1 Passive Skill Point",
    };
    vec![(14.0, Some(format!("^8{benefit}")))]
}

/// `bossSkillsTooltip`
fn boss_skill_tooltip(val: &str, data: &Value) -> EntryTooltip {
    let mut out = vec![(
        14.0,
        Some(
            "^7Used to fill in defaults for specific boss skills if the boss config is not set\n\n\
             Bosses' damage is modified by roll range configuration, defaulted at a 70% roll, \
             at the normal monster level for your character level (capped at 85)\n\
             Fill in the exact damage numbers if more precision is needed"
                .to_string(),
        ),
    )];
    if val != "None" {
        let t = text(&get(&get(&get(data, "bossSkills"), val), "tooltip")).unwrap_or_default();
        out.push((14.0, Some(format!("\n^7{val}: {t}"))));
    }
    out
}

/// `mapAffixTooltip`: the map mod's lines, by tier if its values are
fn map_affix_tooltip(val: &str, data: &Value) -> EntryTooltip {
    // `s_format` of a line: `%d` and `%%`
    let fill = |line: &str, values: &[Value]| {
        let mut values = values.iter();
        let mut out = String::new();
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match (c, if c == '%' { chars.next() } else { None }) {
                ('%', Some('d')) => {
                    let v = values.next().and_then(Value::as_number).unwrap_or(0.0);
                    out.push_str(&format!("{}", v.trunc()));
                }
                ('%', Some(x)) => out.push(x),
                _ => out.push(c),
            }
        }
        out
    };
    let mut out = Vec::new();
    if val == "NONE" {
        return out;
    }
    out.push((14.0, Some(format!("^7{val}"))));
    let affix = get(&get(&get(data, "mapMods"), "AffixData"), val);
    let lines: Vec<String> = array(&get(&affix, "tooltipLines"))
        .iter()
        .filter_map(text)
        .collect();
    let kind = text(&get(&affix, "type")).unwrap_or_default();
    if kind == "check" {
        out.extend(lines.iter().map(|l| (14.0, Some(format!("^7{l}")))));
        return out;
    }
    let values = array(&get(&affix, "values"));
    let at = |v: &Value, i: usize| array(v).get(i).cloned().unwrap_or_default();
    for (i, tier) in ["Low", "Med", "High"].iter().enumerate() {
        if lines.is_empty() {
            break;
        }
        out.push((16.0, Some(format!("^7{tier}: "))));
        let tier = values.get(i).cloned().unwrap_or_default();
        for (j, line) in lines.iter().enumerate() {
            let own = (lines.len() > 1).then(|| at(&tier, j));
            // `(#lines > 1) and values[i][j] or values[i]`
            let args = if kind == "list" {
                let v = own.filter(Value::truthy).unwrap_or(tier.clone());
                if v.as_number() == Some(0.0) {
                    continue;
                }
                (!v.is_nil()).then(|| vec![v])
            } else {
                let part = |n: usize| {
                    let v = own.as_ref().map(|v| at(v, n)).filter(Value::truthy);
                    v.unwrap_or_else(|| at(&tier, n))
                };
                let (low, high) = (part(0), part(1));
                if high.as_number() == Some(0.0) {
                    continue;
                }
                (!high.is_nil()).then(|| vec![low, high])
            };
            let line = match args {
                Some(args) => fill(line, &args),
                None => line.clone(),
            };
            out.push((14.0, Some(format!("   ^7{line}"))));
        }
    }
    out
}

/// `Modules/ConfigOptions.lua` (`varList`) as the Configuration tab's
/// controls read it, with the tooltips `data` gives its lists' entries
pub fn config_vars(var_list: &Value, data: &Value) -> Vec<ConfigVar> {
    let mut out = Vec::new();
    for v in array(var_list) {
        let g = |k: &str| get(&v, k);
        let names = |x: &Value| -> Vec<String> {
            match x {
                Value::Table(_) => array(x).iter().filter_map(text).collect(),
                x => text(x).into_iter().collect(),
            }
        };
        let tooltip = g("tooltip");
        let tooltip_fn = matches!(
            &tooltip,
            Value::Function(_) | Value::Func(_) | Value::Closure(_)
        );
        let list: Vec<(String, Option<Val>)> = array(&g("list"))
            .iter()
            .map(|e| match e {
                Value::Table(_) => (
                    text(&get(e, "label")).unwrap_or_default(),
                    val(&get(e, "val")),
                ),
                e => (lua::to_string(e).to_str_lossy().into_owned(), val(e)),
            })
            .collect();
        let var = text(&g("var")).unwrap_or_default();
        let entry_tooltips = if g("tooltipFunc").is_nil() {
            Vec::new()
        } else {
            list.iter()
                .map(|(_, v)| {
                    let v = v.as_ref().map(Val::text).unwrap_or_default();
                    match var.as_str() {
                        "bandit" => bandit_tooltip(&v),
                        "presetBossSkills" => boss_skill_tooltip(&v, data),
                        var if var.starts_with("pantheon") => pantheon_tooltip(&v, data),
                        _ => map_affix_tooltip(&v, data),
                    }
                })
                .collect()
        };
        out.push(ConfigVar {
            section: text(&g("section")),
            col: g("col").as_number(),
            var: text(&g("var")),
            kind: text(&g("type")),
            label: text(&g("label")),
            tooltip: text(&tooltip),
            tooltip_fn,
            list,
            entry_tooltips,
            default_index: g("defaultIndex").as_number(),
            default_state: val(&g("defaultState")),
            default_placeholder: val(&g("defaultPlaceholderState")),
            rules: CONFIG_RULES
                .iter()
                .filter(|r| g(r).truthy())
                .map(|r| (r.to_string(), names(&g(r))))
                .collect(),
            imply_cond: text(&g("implyCond")),
            imply_cond_list: names(&g("implyCondList")),
            imply_minion_cond: text(&g("implyMinionCond")),
            imply_enemy_cond: text(&g("implyEnemyCond")),
            apply: g("apply").truthy(),
            hide_if_invalid: g("hideIfInvalid").truthy(),
            include_transfigured: g("includeTransfigured").truthy(),
            resizable: g("resizable").truthy(),
            legacy: g("legacy").truthy(),
        });
    }
    out
}

crate::codec_struct!(ConfigVar {
    section,
    col,
    var,
    kind,
    label,
    tooltip,
    tooltip_fn,
    list,
    entry_tooltips,
    default_index,
    default_state,
    default_placeholder,
    rules,
    imply_cond,
    imply_cond_list,
    imply_minion_cond,
    imply_enemy_cond,
    apply,
    hide_if_invalid,
    include_transfigured,
    resizable,
    legacy,
});
