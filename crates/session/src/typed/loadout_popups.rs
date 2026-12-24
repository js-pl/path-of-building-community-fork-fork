//! The Manage Loadouts popup (`buildMode:OpenBuildSetManagePopup`,
//! `BuildSetListControl`, opened by Manage of the loadouts drop-down): the
//! loadouts' list with New, Rename, Copy, Delete and New/Copy Custom, the
//! name popup (`BasicLoadoutPopup`), Create Custom Loadout, the delete
//! confirmation, a double click to activate a loadout and rows dragged to
//! reorder. The list is passed unnamed: it is `popup.1`; Done, `popup.2`,
//! has no name either. What the buttons do is in `loadouts.rs`.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::item_popups::{Deletion, ItemPopup};
use super::item_sets::SetKind;
use super::loadouts::Origin;
use super::{NOT_PORTED, Result, TypedSession, UPSTREAM_ERROR, num};
use serde_json::{Value as J, json};

/// The popup's list and its selection
#[derive(Clone, Debug)]
pub struct ManageLoadouts {
    /// The specs (1-based) of the loadouts as the list last took them from
    /// `loadoutsList` (`ResetList`), and which `loadoutsList` that was
    list: Vec<usize>,
    generation: u64,
    /// `selIndex`, and `selValue`: the spec there
    sel: Option<usize>,
    value: Option<usize>,
}

/// What the name popup's Save does; the titles are `selValue.title`'s
#[derive(Clone, Debug)]
enum NameFor {
    New,
    Rename(String),
    Copy(String),
    /// Duplicate Loadout, which upstream does not have (`loadout_parts.rs`)
    Duplicate,
}

/// The name popup (`BasicLoadoutPopup`)
#[derive(Clone, Debug)]
pub struct LoadoutName {
    action: NameFor,
    buf: String,
    save_enabled: bool,
}

/// Create Custom Loadout: the name, and what each part is copied from
#[derive(Clone, Debug)]
pub struct CustomLoadout {
    buf: String,
    save_enabled: bool,
    /// The drop-downs: New, then the specs or sets, and their selections
    drops: [(Vec<String>, usize); 4],
}

/// The drop-downs of Create Custom Loadout from top to bottom, with their
/// labels
const DROPS: [(&str, &str); 4] = [
    ("treeDropDown", "^7Copy from Tree:"),
    ("skillDropDown", "^7Copy from Skill Set:"),
    ("itemDropDown", "^7Copy from Item Set:"),
    ("configDropDown", "^7Copy from Config Set:"),
];

/// The kinds of set of the last three
const DROP_SETS: [SetKind; 3] = [SetKind::Skill, SetKind::Item, SetKind::Config];

fn nil_index() -> String {
    format!("{UPSTREAM_ERROR}attempt to index a nil value")
}

impl<'d> TypedSession<'d> {
    /// `buildMode:OpenBuildSetManagePopup()`
    pub(super) fn open_manage_loadouts(&mut self) {
        let popup = ManageLoadouts {
            list: self.loadout.synced.specs.clone(),
            generation: self.loadout.generation,
            sel: None,
            value: None,
        };
        self.editor
            .popups
            .insert(0, ItemPopup::ManageLoadouts(Box::new(popup)));
        self.refresh_item_popups();
    }

    /// `describePopups` of Manage Loadouts
    pub(super) fn describe_manage_loadouts(&self, p: &ManageLoadouts) -> J {
        let rows: Vec<J> = p
            .list
            .iter()
            .enumerate()
            .map(|(i, spec)| {
                let current = if i + 1 == self.loadout.active {
                    "  ^9(Current)"
                } else {
                    ""
                };
                json!(format!("{}{current}", self.spec_row(*spec)))
            })
            .collect();
        let selected = p.value.is_some();
        let button = |name: &str, label: &str, enabled: bool| {
            json!({
                "class": "ButtonControl", "enabled": enabled, "label": label,
                "path": format!("popup.1.{name}"), "shown": true,
            })
        };
        let mut list = json!({
            "class": "BuildSetListControl", "enabled": true, "list": rows,
            "path": "popup.1", "shown": true,
        });
        if selected && let Some(i) = p.sel {
            list["sel"] = num(i as f64);
        }
        json!({
            "title": "Manage Loadouts",
            "lines": [],
            "buttons": [],
            "controls": [
                button("new", "New", true),
                button("rename", "Rename", selected),
                button("copy", "Copy", selected),
                button("delete", "Delete", selected && p.list.len() > 1),
                button("custom", "New/Copy Custom", true),
                list,
            ],
        })
    }

    /// `control` of the popup's list or its buttons
    pub(super) fn manage_loadouts_control(
        &mut self,
        p: &mut ManageLoadouts,
        name: &str,
        req: &J,
    ) -> Result<()> {
        let click = req["click"].as_bool() == Some(true);
        match (name, click) {
            ("1", _) => {
                if let Some(sel) = req["sel"].as_f64() {
                    // `SelectIndex`: a missing row leaves `selIndex`
                    p.value = (sel >= 1.0 && sel.fract() == 0.0)
                        .then(|| p.list.get(sel as usize - 1).copied())
                        .flatten();
                    if p.value.is_none() {
                        return Ok(());
                    }
                    let i = sel as usize;
                    p.sel = Some(i);
                    if let Some(to) = super::list_order::move_to(req) {
                        let Some(m) = super::list_order::move_row(&mut p.list, i, to)? else {
                            return Ok(());
                        };
                        // `OnOrderChange`, then `ResetList`
                        let shared = p.generation == self.loadout.generation;
                        self.reorder_loadout(m.from, m.to, shared)?;
                        self.reset_loadout_list(p);
                        p.value = None;
                    } else if click
                        && req["doubleClick"].as_bool() == Some(true)
                        && i != self.loadout.active
                    {
                        // `OnSelClick`: a double click activates it
                        self.select_loadout(i as f64 + 1.0)?;
                    }
                } else if let Some(key) = req["key"].as_str() {
                    // The list has no `OnSelDelete` for the Delete key
                    if let ("F2", Some(spec)) = (key, p.value) {
                        let title = self.spec_title(spec);
                        self.open_loadout_name(NameFor::Rename(title));
                    }
                } else {
                    return Err(format!("{NOT_PORTED}: control popup.{name}"));
                }
            }
            ("1.new", true) => self.open_loadout_name(NameFor::New),
            ("1.rename", true) => {
                let title = self.spec_title(p.value.ok_or_else(nil_index)?);
                self.open_loadout_name(NameFor::Rename(title));
            }
            ("1.copy", true) => {
                let title = self.spec_title(p.value.ok_or_else(nil_index)?);
                self.open_loadout_name(NameFor::Copy(title));
            }
            ("1.delete", true) => {
                if p.list.len() > 1 {
                    let title = self.spec_title(p.value.ok_or_else(nil_index)?);
                    self.editor.popups.insert(
                        0,
                        ItemPopup::Confirm {
                            title: "Delete Loadout".into(),
                            lines: vec![format!("Are you sure you want to delete '{title}'?")],
                            action: Deletion::Loadout {
                                index: p.sel.unwrap_or(1),
                            },
                        },
                    );
                }
            }
            ("1.custom", true) => self.open_custom_loadout(p.value)?,
            _ => return Err(format!("{NOT_PORTED}: control popup.{name}")),
        }
        Ok(())
    }

    /// `ResetList()`
    fn reset_loadout_list(&self, p: &mut ManageLoadouts) {
        p.list = self.loadout.synced.specs.clone();
        p.generation = self.loadout.generation;
    }

    /// `ResetList()` of the popup behind the one that changed the loadouts,
    /// with `deselect` nothing selected in it
    fn reset_loadouts_popup(&mut self, deselect: bool) {
        let at = self
            .editor
            .popups
            .iter()
            .position(|p| matches!(p, ItemPopup::ManageLoadouts(_)));
        let Some(i) = at else { return };
        let ItemPopup::ManageLoadouts(mut p) = self.editor.popups[i].clone() else {
            return;
        };
        self.reset_loadout_list(&mut p);
        if deselect {
            (p.sel, p.value) = (None, None);
        }
        self.editor.popups[i] = ItemPopup::ManageLoadouts(p);
    }

    /// The confirmation's Delete of the loadout at a row
    pub(super) fn confirm_delete_loadout(&mut self, index: usize) -> Result<()> {
        let popup = self.editor.popups.iter().find_map(|p| match p {
            ItemPopup::ManageLoadouts(m) => Some((m.list.clone(), m.value)),
            _ => None,
        });
        let (list, value) = popup.ok_or("invariant: no Manage Loadouts popup")?;
        let spec = value.ok_or_else(nil_index)?;
        self.delete_loadout(index, &list, spec)?;
        self.reset_loadouts_popup(true);
        Ok(())
    }

    /// `control` of `build.duplicateLoadout`: the name popup of a copy of
    /// the open loadout
    pub(super) fn open_duplicate_loadout(&mut self) -> Result<()> {
        // A tree or set renamed since the last sync
        self.loadout.synced = self.compute_loadouts();
        self.open_loadout().ok_or("no loadout is open")?;
        self.open_loadout_name(NameFor::Duplicate);
        self.refresh_item_popups();
        Ok(())
    }

    /// `BasicLoadoutPopup(options)`
    fn open_loadout_name(&mut self, action: NameFor) {
        let buf = match &action {
            NameFor::New => "New Loadout".to_string(),
            NameFor::Rename(title) | NameFor::Copy(title) => title.clone(),
            NameFor::Duplicate => self.duplicate_name(),
        };
        // Upstream's names wait for a change
        let save_enabled = matches!(action, NameFor::Duplicate);
        self.editor.popups.insert(
            0,
            ItemPopup::LoadoutName(Box::new(LoadoutName {
                action,
                buf,
                save_enabled,
            })),
        );
    }

    pub(super) fn describe_loadout_name(&self, p: &LoadoutName) -> J {
        json!({
            "title": match p.action {
                NameFor::New => "New Loadout",
                NameFor::Rename(_) => "Rename Loadout",
                NameFor::Copy(_) => "Copy Loadout",
                NameFor::Duplicate => "Duplicate Loadout",
            },
            "lines": match p.action {
                NameFor::Duplicate => self.duplicate_lines(),
                _ => vec![],
            },
            "buttons": save_cancel(p.save_enabled),
            "controls": [name_edit(&p.buf)],
        })
    }

    /// `save.enabled = specNameLookup[buf] == nil and buf:match("%S")`: false
    /// for a spec's name, else a string or nil, which reads as enabled
    fn loadout_name_free(&self, name: &str) -> bool {
        !self.items_spec_list().iter().any(|n| n == name)
    }

    /// `control` of the name popup's edit
    pub(super) fn loadout_name_control(
        &self,
        p: &mut LoadoutName,
        name: &str,
        req: &J,
    ) -> Result<()> {
        match (name, req["text"].as_str()) {
            ("edit", Some(t)) => {
                p.buf = t.to_string();
                p.save_enabled = match p.action {
                    NameFor::Duplicate => self.duplicate_name_free(t),
                    _ => self.loadout_name_free(t),
                };
                Ok(())
            }
            _ => Err(format!("{NOT_PORTED}: control popup.{name}")),
        }
    }

    /// The name popup's Save
    pub(super) fn loadout_name_save(&mut self, p: &LoadoutName) -> Result<()> {
        match &p.action {
            NameFor::New => self.new_loadout(&p.buf)?,
            NameFor::Rename(old) => self.rename_loadout(old, &p.buf)?,
            NameFor::Copy(source) => self.copy_loadout(source, &p.buf)?,
            NameFor::Duplicate => self.duplicate_loadout(&p.buf)?,
        }
        self.reset_loadouts_popup(false);
        Ok(())
    }

    /// `CustomLoadout(build)`: Create Custom Loadout with the selected
    /// loadout's spec and sets, or New for each
    fn open_custom_loadout(&mut self, spec: Option<usize>) -> Result<()> {
        let loadout = match spec {
            Some(i) => Some(
                self.loadout_by_name(&self.spec_title(i))?
                    .ok_or_else(nil_index)?,
            ),
            None => None,
        };
        let spec = match &loadout {
            // `build.specId > 0` compares nil for one of an older tree
            Some(l) => l
                .spec
                .ok_or_else(|| format!("{UPSTREAM_ERROR}attempt to compare number with nil"))?,
            None => 0,
        };
        let title = (spec > 0).then(|| self.spec_at(spec).title.clone());
        let buf = title.flatten().unwrap_or_else(|| "New Loadout".into());
        let mut trees = vec!["^7New".to_string()];
        trees.extend(self.items_spec_list());
        let ids = loadout.map_or([None; 3], |l| [l.skill, l.item, l.config]);
        let sets = |i: usize| {
            let kind = DROP_SETS[i];
            let mut list = vec!["^7New".to_string()];
            let mut sel = 1;
            for id in self.set_order(kind) {
                list.push(self.set_title(kind, id));
                if ids[i] == Some(id) {
                    sel = list.len();
                }
            }
            (list, sel)
        };
        let popup = CustomLoadout {
            buf,
            save_enabled: false,
            drops: [(trees, spec + 1), sets(0), sets(1), sets(2)],
        };
        self.editor
            .popups
            .insert(0, ItemPopup::CustomLoadout(Box::new(popup)));
        Ok(())
    }

    pub(super) fn describe_custom_loadout(&self, p: &CustomLoadout) -> J {
        let mut controls = vec![name_edit(&p.buf)];
        for ((name, label), (list, sel)) in DROPS.iter().zip(&p.drops) {
            controls.push(json!({
                "class": "DropDownControl", "enabled": true, "label": label, "list": list,
                "path": format!("popup.{name}"), "sel": num(*sel as f64), "shown": true,
            }));
        }
        json!({
            "title": "Create Custom Loadout",
            "lines": [],
            "buttons": save_cancel(p.save_enabled),
            "controls": controls,
        })
    }

    /// `control` of the edit or a drop-down of Create Custom Loadout
    pub(super) fn custom_loadout_control(
        &self,
        p: &mut CustomLoadout,
        name: &str,
        req: &J,
    ) -> Result<()> {
        let drop = DROPS.iter().position(|d| d.0 == name);
        match (drop, req["sel"].as_f64(), req["text"].as_str()) {
            (Some(i), Some(sel), _) => {
                let (list, cur) = &mut p.drops[i];
                *cur = sel.min(list.len() as f64).max(1.0) as usize;
                Ok(())
            }
            (None, _, Some(t)) if name == "edit" => {
                p.buf = t.to_string();
                p.save_enabled = self.loadout_name_free(t);
                Ok(())
            }
            _ => Err(format!("{NOT_PORTED}: control popup.{name}")),
        }
    }

    /// Create Custom Loadout's Save
    pub(super) fn custom_loadout_save(&mut self, p: &CustomLoadout) -> Result<()> {
        let spec = match p.drops[0].1 {
            1 => Origin::New,
            i => Origin::Copy(i - 1),
        };
        let set = |i: usize| match p.drops[i + 1].1 {
            1 => Origin::New,
            sel => Origin::Copy(self.set_order(DROP_SETS[i])[sel - 2]),
        };
        let (skill, item, config) = (set(0), set(1), set(2));
        self.add_loadout(spec, item, skill, config, &p.buf)?;
        self.reset_loadouts_popup(false);
        Ok(())
    }
}

/// The name popups' buttons
fn save_cancel(save_enabled: bool) -> J {
    json!([
        { "name": "cancel", "label": "Cancel", "enabled": true },
        { "name": "save", "label": "Save", "enabled": save_enabled },
    ])
}

fn name_edit(text: &str) -> J {
    json!({
        "class": "EditControl", "enabled": true, "path": "popup.edit",
        "shown": true, "text": text,
    })
}
