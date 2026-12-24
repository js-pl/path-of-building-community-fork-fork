//! The Compare tab's configuration (`LayoutConfigView`, `DrawConfig`,
//! `makeConfigControl`, `CopyCompareConfig` of `Classes/CompareTab.lua`):
//! the options of both builds by section, those that differ first
//! (`compareConfig` of `oracle/api.lua`), and changing either's.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::config::{show_all_excluded, val_eq, val_text};
use super::{NOT_PORTED, Result, TypedSession, num};
use engine::config::Val;
use engine::config_tab::ConfigVar;
use serde_json::{Map, Value as J, json};
use std::sync::Arc;

/// Sections the view leaves out
const LEFT_OUT: [&str; 2] = ["Custom Modifiers", "Map Modifiers and Player Debuffs"];

/// An option's kind of control: a check box, an edit box, a drop-down
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Check,
    Edit,
    List,
}

fn kind(v: &ConfigVar) -> Option<Kind> {
    match v.kind.as_deref()? {
        "check" => Some(Kind::Check),
        "count" | "integer" | "countAllowZero" | "float" => Some(Kind::Edit),
        "list" => Some(Kind::List),
        _ => None,
    }
}

/// `NormalizeConfigVals`, then `tostring`: values that mean the same are
/// the same text
pub(super) fn normal(v: &ConfigVar, val: Option<&Val>) -> String {
    let val = val.filter(|v| v.truthy());
    let none = match v.kind.as_deref() {
        Some("check") => "false",
        Some("count" | "integer" | "float") => "0",
        _ => "nil",
    };
    val.map_or_else(|| none.into(), val_text)
}

/// The drop-down's selection: the value's, or the first entry's
fn list_sel(v: &ConfigVar, val: Option<&Val>) -> usize {
    let val = val.filter(|v| v.truthy());
    val.and_then(|val| {
        v.list
            .iter()
            .position(|(_, x)| x.as_ref().is_some_and(|x| val_eq(x, val)))
    })
    .map_or(1, |i| i + 1)
}

/// An option in the order the view shows it
struct Row<'v> {
    var: &'v ConfigVar,
    diff: bool,
}

impl TypedSession<'_> {
    pub(super) fn input(&self, v: &ConfigVar) -> Option<&Val> {
        self.build.config.active().input.get(v.var.as_deref()?)
    }

    /// The control of an option: its value and tooltip
    fn compare_option(&self, v: &ConfigVar) -> Result<J> {
        let val = self.input(v);
        let mut o = Map::new();
        match kind(v) {
            Some(Kind::Check) => {
                o.insert("state".into(), json!(val.is_some_and(Val::truthy)));
            }
            Some(Kind::Edit) => {
                let text = val.filter(|v| v.truthy());
                let text = text.map_or_else(String::new, val_text);
                o.insert("text".into(), json!(text));
            }
            _ => {
                let list: Vec<&str> = v.list.iter().map(|(l, _)| l.as_str()).collect();
                o.insert("list".into(), json!(list));
                o.insert("sel".into(), num(list_sel(v, val) as f64));
            }
        }
        if let Some(t) = self.config_tooltip(v)? {
            o.insert("tooltip".into(), json!(t));
        }
        Ok(J::Object(o))
    }

    /// `compareConfig`: the sections with the options that differ, then
    /// the others either build uses, or with `show_all` all but those Show
    /// All Configurations leaves hidden
    pub fn compare_config(&self, show_all: bool, search: &str) -> Result<J> {
        let entry = self.compare_entry()?;
        let search = engine::pat::gsub(
            &engine::pat::lower(search),
            "[%-%.%+%[%]%$%^%%%?%*]",
            "%%%0",
        );
        let any = !engine::pat::is_match(&search, "%S");
        let mut sections = Vec::new();
        let mut at = None;
        for v in &self.data.game.config_vars {
            if let Some(name) = v.section.as_deref() {
                at = (!LEFT_OUT.contains(&name)).then_some(sections.len());
                if at.is_some() {
                    sections.push((v, Vec::new()));
                }
                continue;
            }
            let (Some(i), Some(_), Some(_)) = (at, &v.var, kind(v)) else {
                continue;
            };
            let label = engine::pat::lower(v.label.as_deref().unwrap_or(""));
            if !any && !engine::pat::match_or_pattern(&label, &search).unwrap_or(false) {
                continue;
            }
            let diff = normal(v, self.input(v)) != normal(v, entry.input(v));
            if diff
                || self.config_rules_pass(v)?
                || entry.config_rules_pass(v)?
                || (show_all && !show_all_excluded(v))
            {
                sections[i].1.push(Row { var: v, diff });
            }
        }
        let mut out = Vec::new();
        for (section, mut rows) in sections {
            if rows.is_empty() {
                continue;
            }
            rows.sort_by_key(|r| !r.diff);
            let diffs = rows.iter().filter(|r| r.diff).count();
            let rows: Vec<J> = rows
                .iter()
                .map(|r| {
                    let mut o = Map::new();
                    let var = r.var.var.as_deref().unwrap_or_default();
                    o.insert("var".into(), json!(var));
                    let label = r.var.label.as_deref().unwrap_or(var);
                    o.insert("label".into(), json!(label));
                    if r.diff {
                        o.insert("diff".into(), json!(true));
                    }
                    o.insert("p".into(), self.compare_option(r.var)?);
                    o.insert("c".into(), entry.compare_option(r.var)?);
                    Ok(J::Object(o))
                })
                .collect::<Result<_>>()?;
            let mut o = Map::new();
            o.insert("label".into(), json!(section.section));
            if let Some(c) = section.col {
                o.insert("col".into(), num(c));
            }
            o.insert("diffs".into(), num(diffs as f64));
            o.insert("rows".into(), J::Array(rows));
            out.push(J::Object(o));
        }
        Ok(json!({ "sections": out }))
    }

    /// The change function of an option's control in the view, `control`
    /// of `compare.cfg_p_<var>` on the open build or `cfg_c_<var>` on the
    /// other
    pub(super) fn compare_option_control(&mut self, var: &str, req: &J) -> Result<()> {
        let v = self
            .data
            .game
            .config_vars
            .iter()
            .rfind(|v| v.var.as_deref() == Some(var) && kind(v).is_some())
            .ok_or_else(|| format!("no control for the option {var}"))?;
        let (sel, text) = (req["sel"].as_f64(), req["text"].as_str());
        let value = match (kind(v), sel, text, req["state"].as_bool()) {
            (Some(Kind::Check), None, None, Some(state)) => Some(Val::Bool(state)),
            (Some(Kind::Edit), None, Some(t), None) => engine::pat::to_number(t).map(Val::Number),
            (Some(Kind::List), Some(sel), None, None) => {
                // `SetSel`: clamped, and only a change calls the function
                let sel = sel.min(v.list.len() as f64).max(1.0) as usize;
                if v.list.is_empty() || sel == list_sel(v, self.input(v)) {
                    return Ok(());
                }
                v.list[sel - 1].1.clone()
            }
            _ => return Err(format!("{NOT_PORTED}: control of the option {var}")),
        };
        let input = &mut Arc::make_mut(&mut self.build.config).active_mut().input;
        match value {
            Some(x) => input.insert(var.into(), x),
            None => input.remove(var),
        };
        self.config_input_changed()
    }

    /// `UpdateControls`, `BuildModList` and `buildFlag`
    fn config_input_changed(&mut self) -> Result<()> {
        self.update_config_controls();
        self.build
            .build_config_mods(&self.data.game.config, &self.data.parser)?;
        self.config_mods_built();
        self.rebuild()
    }

    /// `CopyCompareConfig()`: the other build's options over the open one's
    pub(super) fn copy_compare_config(&mut self) -> Result<()> {
        let other = self.compare_entry()?.build.config.active().input.clone();
        let input = &mut Arc::make_mut(&mut self.build.config).active_mut().input;
        for (k, v) in other {
            input.insert(k, v);
        }
        self.config_input_changed()
    }
}
