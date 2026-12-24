//! The tree tab's Manage Passive Trees popup (`TreeTab:OpenSpecManagePopup`,
//! `PassiveSpecListControl`, opened by the Items tab's `specButton`): the
//! specs' list with Copy, Delete, Rename and New, the name popup
//! (`RenameSpec`), the delete confirmation and a double click to activate a
//! spec. The list is passed unnamed: it is `popup.1`; the Import Tree,
//! Export Tree and Done buttons have no name either.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::item_popups::{Deletion, ItemPopup};
use super::{NOT_PORTED, Result, TypedSession, num};
use engine::spec::PassiveSpec;
use engine::tree::NodeType;
use lua::ljtab::LjMap;
use serde_json::{Value as J, json};
use std::sync::Arc;

/// The popup's list selection (`selIndex`; `selValue` is the spec there)
#[derive(Clone, Debug, Default)]
pub struct ManageSpecs {
    sel: Option<usize>,
}

/// The name popup of a spec (`RenameSpec(spec, title, addOnName)`)
#[derive(Clone, Debug)]
pub struct RenameSpec {
    title: &'static str,
    /// The spec renamed, or `None` for the new one waiting in
    /// `pending_spec` (added to the list on Save)
    index: Option<usize>,
    buf: String,
    save_enabled: bool,
}

/// `treeVersions[v].display`
fn version_display(v: &str) -> String {
    let parts: Vec<&str> = v.split('_').collect();
    let base = parts.iter().take(2).copied().collect::<Vec<_>>().join(".");
    if parts.len() > 2 {
        format!("{base} ({})", parts[2..].join(" "))
    } else {
        base
    }
}

/// `PassiveSpec:CountAllocNodes()`'s points used
pub(super) fn points_used(spec: &PassiveSpec) -> usize {
    spec.alloc_nodes
        .iter()
        .filter(|(_, i)| {
            let n = spec.tree_node(**i);
            !matches!(n.kind, NodeType::ClassStart | NodeType::AscendClassStart)
                && n.ascendancy_name.is_none()
        })
        .count()
}

/// `curClassName` and `curAscendClassName`
pub(super) fn class_names(spec: &PassiveSpec) -> (String, String) {
    let class = spec
        .cur_class_id
        .and_then(|id| spec.tree.classes.iter().find(|(i, _)| *i == id))
        .map(|(_, c)| c);
    let ascend = class.and_then(|c| {
        let id = spec.cur_ascend_class_id.unwrap_or(0);
        c.ascendancies
            .iter()
            .find(|(i, _)| *i == id && id != 0)
            .map(|(_, a)| a.name.to_string())
    });
    (
        class.map(|c| c.name.to_string()).unwrap_or_default(),
        ascend.unwrap_or_else(|| "None".into()),
    )
}

/// `curClassName`, or `curAscendClassName` but "None"
fn class_label(spec: &PassiveSpec) -> String {
    let (class, ascend) = class_names(spec);
    if ascend == "None" { class } else { ascend }
}

impl<'d> TypedSession<'d> {
    pub fn is_spec_manage_control(path: &str) -> bool {
        path == "items.specButton"
    }

    /// `control` of the Items tab's Manage... button of the trees
    pub fn spec_manage_control(&mut self, req: &J) -> Result<J> {
        if req["click"].as_bool() != Some(true) {
            return Err(format!("{NOT_PORTED}: control items.specButton"));
        }
        self.editor
            .popups
            .insert(0, ItemPopup::ManageSpecs(Box::default()));
        self.refresh_item_popups();
        Ok(json!([]))
    }

    /// The specs in the list's order (`treeTab.specList`)
    pub(super) fn spec_list(&self) -> Vec<&PassiveSpec<'d>> {
        if self.other_specs.is_empty() {
            return vec![&*self.build.spec];
        }
        self.other_specs
            .iter()
            .map(|s| s.as_deref().unwrap_or(&*self.build.spec))
            .collect()
    }

    /// The spec at index `i` (1-based) of the list
    pub(super) fn spec_at(&self, i: usize) -> &PassiveSpec<'d> {
        match self.other_specs.get(i.wrapping_sub(1)) {
            Some(Some(s)) => s,
            _ => &self.build.spec,
        }
    }

    /// Where the list holds the build's spec: at the active index, but after
    /// loadouts were deleted or reordered (upstream's `DeleteLoadout` and
    /// `ReorderLoadout` keep `activeSpec` as it was), and nowhere if it was
    /// deleted while active
    pub(super) fn spec_position(&self) -> Option<usize> {
        if self.other_specs.is_empty() {
            return Some(1);
        }
        let at = self.other_specs.iter().position(Option::is_none);
        at.map(|i| i + 1)
    }

    /// The active index holds the build's spec, or upstream's lists of it
    /// would fail or change another one
    pub(super) fn check_active_spec(&self) -> Result<()> {
        if self.spec_position() == Some(self.specs.0) {
            return Ok(());
        }
        Err(format!(
            "{NOT_PORTED}: changing the trees while the active one is another than the build's (upstream fails)"
        ))
    }

    /// `spec.title or "Default"`
    pub(super) fn spec_title(&self, i: usize) -> String {
        let title = self.specs.1.get(i.wrapping_sub(1));
        title.cloned().unwrap_or_else(|| "Default".into())
    }

    pub(super) fn write_spec_title(&mut self, i: usize, title: &str) {
        let spec = match self.other_specs.get_mut(i.wrapping_sub(1)) {
            Some(Some(s)) => s,
            _ => &mut self.build.spec,
        };
        Arc::make_mut(spec).title = Some(title.to_string());
        if let Some(t) = self.specs.1.get_mut(i.wrapping_sub(1)) {
            *t = title.to_string();
        }
    }

    /// `t_insert(specList, spec)`
    pub(super) fn push_spec(&mut self, spec: Arc<PassiveSpec<'d>>, title: &str) {
        if self.other_specs.is_empty() {
            // The list held the active spec alone
            self.other_specs.push(None);
        }
        self.other_specs.push(Some(spec));
        self.specs.1.push(title.to_string());
    }

    /// `t_remove(specList, index)`: the undo states of the specs after it
    /// move up; the active index stays
    pub(super) fn remove_spec(&mut self, index: usize) {
        if self.other_specs.is_empty() {
            self.other_specs.push(None);
        }
        let removed = self.other_specs.remove(index - 1);
        self.specs.1.remove(index - 1);
        // The build's spec keeps its undo states while it is active
        let own = removed.is_none().then(|| self.undo.remove(&index));
        self.undo.remove(&index);
        let undo = std::mem::take(&mut self.undo);
        self.undo = undo
            .into_iter()
            .map(|(k, v)| (if k > index { k - 1 } else { k }, v))
            .collect();
        if let Some(Some(states)) = own {
            self.undo.insert(0, states);
        }
    }

    /// The specs in a new order, `order[new - 1]` the old index of the one
    /// now at `new`; the active index stays
    pub(super) fn permute_specs(&mut self, order: &[usize]) {
        if self.other_specs.is_empty() {
            return;
        }
        let moved = |old: usize| order.iter().position(|&o| o == old).map(|i| i + 1);
        let mut specs: Vec<_> = std::mem::take(&mut self.other_specs);
        self.other_specs = order.iter().map(|&old| specs[old - 1].take()).collect();
        let titles = std::mem::take(&mut self.specs.1);
        self.specs.1 = order.iter().map(|&old| titles[old - 1].clone()).collect();
        let undo = std::mem::take(&mut self.undo);
        self.undo = undo
            .into_iter()
            .filter_map(|(k, v)| Some((if k == 0 { 0 } else { moved(k)? }, v)))
            .collect();
        for i in &mut self.loadout.synced.specs {
            *i = moved(*i).unwrap_or(*i);
        }
    }

    /// `TreeTab:CopyTree`'s spec, and Copy's: a new spec restored from the
    /// undo state of the one at `i`, which reads no bloodline, so the copy
    /// has none
    pub(super) fn copied_spec(&self, i: usize) -> Result<PassiveSpec<'d>> {
        let src = self.spec_at(i);
        self.restored_spec(src, src.jewels.copied())
    }

    /// `RestoreUndoState` of another spec's undo state on a new spec with
    /// these jewels, titled as it
    pub(super) fn restored_spec(
        &self,
        src: &PassiveSpec<'d>,
        jewels: LjMap<f64>,
    ) -> Result<PassiveSpec<'d>> {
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
        let mut spec = self.new_spec(self.data.tree(&src.tree.version)?)?;
        spec.title = src.title.clone();
        spec.jewels = jewels;
        // The undo state's `hashOverrides`, the same tattoos
        spec.hash_overrides = src.hash_overrides.clone();
        spec.import_from_node_list(class, ascend, None, &hash_list, &masteries)?;
        spec.build_cluster_jewel_graphs(&self.build.items, &self.data.game.items)?;
        Ok(spec)
    }

    /// What lists show before the name of a spec of an older tree
    pub(super) fn version_prefix(&self, s: &PassiveSpec<'d>) -> String {
        if &*s.tree.version != self.data.game.latest_tree_version() {
            format!("[{}] ", version_display(&s.tree.version))
        } else {
            String::new()
        }
    }

    /// A spec's row (`GetRowValue`), without its mark
    pub(super) fn spec_row(&self, i: usize) -> String {
        let s = self.spec_at(i);
        let version = self.version_prefix(s);
        format!(
            "{version}{} ({}, {} points)",
            s.title.as_deref().unwrap_or("Default"),
            class_label(s),
            points_used(s)
        )
    }

    /// `describePopups` of Manage Passive Trees
    pub(super) fn describe_manage_specs(&self, p: &ManageSpecs) -> J {
        let count = self.specs.1.len();
        let rows: Vec<J> = (1..=count)
            .map(|i| {
                let current = if i == self.specs.0 {
                    "  ^9(Current)"
                } else {
                    ""
                };
                json!(format!("{}{current}", self.spec_row(i)))
            })
            .collect();
        let selected = p.sel.is_some();
        let button = |name: &str, label: &str, enabled: bool| {
            json!({
                "class": "ButtonControl", "enabled": enabled, "label": label,
                "path": format!("popup.1.{name}"), "shown": true,
            })
        };
        let mut list = json!({
            "class": "PassiveSpecListControl", "enabled": true, "list": rows,
            "path": "popup.1", "shown": true,
        });
        if let Some(i) = p.sel {
            list["sel"] = num(i as f64);
        }
        json!({
            "title": "Manage Passive Trees",
            "lines": [],
            "buttons": [],
            "controls": [
                button("new", "New", true),
                button("rename", "Rename", selected),
                button("copy", "Copy", selected),
                button("delete", "Delete", selected && count > 1),
                list,
            ],
        })
    }

    /// `describePopups` of the name popup
    pub(super) fn describe_rename_spec(&self, p: &RenameSpec) -> J {
        json!({
            "title": p.title,
            "lines": [],
            "buttons": [
                { "name": "cancel", "label": "Cancel", "enabled": true },
                { "name": "save", "label": "Save", "enabled": p.save_enabled },
            ],
            "controls": [{
                "class": "EditControl", "enabled": true, "path": "popup.edit",
                "shown": true, "text": p.buf,
            }],
        })
    }

    /// `RenameSpec(spec, title, addOnName)`
    fn open_rename_spec(&mut self, title: &'static str, index: Option<usize>) {
        let spec_title = match index {
            Some(i) => self.spec_list().get(i - 1).and_then(|s| s.title.clone()),
            None => self.pending_spec.as_ref().and_then(|s| s.title.clone()),
        };
        self.editor.popups.insert(
            0,
            ItemPopup::RenameSpec(Box::new(RenameSpec {
                title,
                index,
                buf: spec_title.unwrap_or_else(|| "Default".into()),
                save_enabled: false,
            })),
        );
    }

    /// `control` of the popup's list or its buttons
    pub(super) fn manage_specs_control(
        &mut self,
        p: &mut ManageSpecs,
        name: &str,
        req: &J,
    ) -> Result<()> {
        let click = req["click"].as_bool() == Some(true);
        let count = self.spec_list().len();
        let missing = || "attempt to index a nil value".to_string();
        match (name, click) {
            ("1", _) => {
                if let (Some(sel), Some(to)) =
                    (req["sel"].as_f64(), super::list_order::move_to(req))
                {
                    if !(sel >= 1.0 && sel.fract() == 0.0 && (sel as usize) <= count) {
                        return Ok(());
                    }
                    p.sel = Some(sel as usize);
                    if self.move_spec(sel as usize, to)? {
                        p.sel = None;
                    }
                } else if let Some(sel) = req["sel"].as_f64() {
                    // `SelectIndex`: a missing row leaves `selIndex`
                    if !(sel >= 1.0 && sel.fract() == 0.0 && (sel as usize) <= count) {
                        return Ok(());
                    }
                    let i = sel as usize;
                    p.sel = Some(i);
                    // `OnSelClick`: a double click activates the spec
                    if click && req["doubleClick"].as_bool() == Some(true) && i != self.specs.0 {
                        self.select_tree_spec(i as f64)?;
                    }
                } else if let Some(key) = req["key"].as_str() {
                    match (key, p.sel) {
                        ("DELETE", Some(i)) => self.delete_spec(i),
                        ("F2", Some(i)) => self.open_rename_spec("Rename Tree", Some(i)),
                        _ => {}
                    }
                } else {
                    return Err(format!("{NOT_PORTED}: control popup.{name}"));
                }
            }
            ("1.new", true) => {
                // A spec of the latest tree with the build's class
                let latest = self.data.game.latest_tree_version().to_string();
                let tree = self.data.tree(&latest)?;
                let mut spec = self.new_spec(tree)?;
                let cur = &self.build.spec;
                let (class, ascend, secondary) = (
                    cur.cur_class_id.ok_or(missing())?,
                    cur.cur_ascend_class_id.ok_or(missing())?,
                    cur.cur_secondary_ascend_class_id,
                );
                spec.select_class(class)?;
                spec.select_ascend_class(ascend)?;
                spec.select_secondary(secondary)?;
                spec.title = Some("New Tree".into());
                self.pending_spec = Some(Arc::new(spec));
                self.open_rename_spec("New Tree", None);
            }
            ("1.copy", true) => {
                let i = p.sel.ok_or_else(missing)?;
                self.pending_spec = Some(Arc::new(self.copied_spec(i)?));
                self.open_rename_spec("Copy Tree", None);
            }
            ("1.rename", true) => {
                let i = p.sel.ok_or_else(missing)?;
                self.open_rename_spec("Rename Tree", Some(i));
            }
            ("1.delete", true) => {
                // `OnSelDelete(nil, nil)` with nothing selected
                let i = p.sel.ok_or_else(missing)?;
                self.delete_spec(i);
            }
            _ => return Err(format!("{NOT_PORTED}: control popup.{name}")),
        }
        Ok(())
    }

    /// `OnSelDelete`: a confirmation, while there is another spec
    fn delete_spec(&mut self, index: usize) {
        let specs = self.spec_list();
        if specs.len() < 2 {
            return;
        }
        let title = specs[index - 1]
            .title
            .clone()
            .unwrap_or_else(|| "Default".into());
        self.editor.popups.insert(
            0,
            ItemPopup::Confirm {
                title: "Delete Tree".into(),
                lines: vec![format!("Are you sure you want to delete '{title}'?")],
                action: Deletion::Spec { index },
            },
        );
    }

    /// Spec `sel` dragged to before row `to`; `OnOrderChange` finds the
    /// active spec again and syncs the loadouts. Whether the order changed
    fn move_spec(&mut self, sel: usize, to: f64) -> Result<bool> {
        let mut order: Vec<usize> = (1..=self.specs.1.len()).collect();
        if super::list_order::move_row(&mut order, sel, to)?.is_none() {
            return Ok(false);
        }
        self.check_active_spec()?;
        self.permute_specs(&order);
        self.specs.0 = self.spec_position().ok_or("no active spec")?;
        self.ui.unsaved = true;
        self.sync_loadouts_and_rebuild()?;
        Ok(true)
    }

    /// The confirmation's Delete: the spec out of the list, and the one
    /// before it active if it was
    pub(super) fn confirm_delete_spec(&mut self, index: usize) -> Result<()> {
        if index < 1 || index > self.specs.1.len() || self.other_specs.is_empty() {
            return Err(format!("{NOT_PORTED}: deleting a missing tree"));
        }
        self.check_active_spec()?;
        self.remove_spec(index);
        if index == self.specs.0 {
            // `SetActiveSpec(m_max(1, index - 1))` of the list without
            // it: the deleted spec's jewels go nowhere
            self.deferred(|s| {
                s.switch_spec(index.saturating_sub(1).max(1))?;
                s.rebuild()?;
                s.sync_loadouts()
            })?;
        } else {
            self.specs.0 = self.spec_position().ok_or("no active spec")?;
        }
        if let Some(m) = self.editor.popups.iter_mut().find_map(|p| match p {
            ItemPopup::ManageSpecs(m) => Some(m),
            _ => None,
        }) {
            m.sel = None;
        }
        self.ui.unsaved = true;
        Ok(())
    }

    /// `control` of the name popup's edit
    pub(super) fn rename_spec_control(
        &mut self,
        p: &mut RenameSpec,
        name: &str,
        req: &J,
    ) -> Result<()> {
        match (name, req["text"].as_str()) {
            ("edit", Some(t)) => {
                p.buf = t.to_string();
                // `buf:match("%S")` or nil: never `false`
                p.save_enabled = true;
                Ok(())
            }
            _ => Err(format!("{NOT_PORTED}: control popup.{name}")),
        }
    }

    /// The name popup's Save
    pub(super) fn rename_spec_save(&mut self, p: &RenameSpec) -> Result<()> {
        self.ui.unsaved = true;
        match p.index {
            Some(i) => self.write_spec_title(i, &p.buf),
            None => {
                let mut spec = self.pending_spec.take().ok_or("no tree")?;
                Arc::make_mut(&mut spec).title = Some(p.buf.clone());
                self.push_spec(spec, &p.buf);
                let n = self.other_specs.len();
                if let Some(m) = self.editor.popups.iter_mut().find_map(|p| match p {
                    ItemPopup::ManageSpecs(m) => Some(m),
                    _ => None,
                }) {
                    m.sel = Some(n);
                }
            }
        }
        Ok(())
    }

    /// The name popup's Cancel: a new spec is never added
    pub(super) fn rename_spec_cancel(&mut self, p: &RenameSpec) {
        if p.index.is_none() {
            self.pending_spec = None;
        }
    }
}
