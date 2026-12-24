//! The build's loadouts (`buildMode`'s): `SyncLoadouts()`, which upstream
//! calls whenever a set or spec is switched, renamed, added or deleted,
//! lists the loadouts in the drop-down (`controls.buildLoadouts`) and
//! selects the one of the active spec; a change of the selection activates
//! the spec, item, skill and config sets of that loadout (the drop-down's
//! `selFunc`), which syncs the loadouts again. `NewLoadout`, `CopyLoadout`,
//! `CustomLoadout`, `DeleteLoadout`, `RenameLoadout` and `ReorderLoadout`
//! are what the Manage Loadouts popup (`loadout_popups.rs`) does. The
//! calculation runs once after all of it, as upstream's next frame does.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::item_list::Loadouts;
use super::item_sets::SetKind;
use super::{NOT_PORTED, Result, TypedSession, UPSTREAM_ERROR};
use serde_json::{Value as J, json};
use std::sync::Arc;

pub(super) const META: [&str; 5] = [
    "^7^7Loadouts:",
    "^7^7-----",
    "^7^7Manage",
    "^7^7Sync",
    "^7^7Help >>",
];

/// The drop-down's state
#[derive(Clone, Debug)]
pub(super) struct LoadoutState {
    /// `selIndex`, 1-based
    pub sel: usize,
    /// The loadouts and the special links the last sync found; its specs
    /// are `loadoutsList`
    pub synced: Loadouts,
    /// How often `loadoutsList` was made anew: a Manage Loadouts popup that
    /// shows an older one reorders only its own
    pub generation: u64,
    /// `activeLoadout`, 1-based
    pub active: usize,
    /// Nested switches wait for one calculation
    pub depth: u32,
    pub rebuild_pending: bool,
}

impl Default for LoadoutState {
    fn default() -> Self {
        LoadoutState {
            sel: 1,
            synced: Loadouts::default(),
            generation: 0,
            active: 1,
            depth: 0,
            rebuild_pending: false,
        }
    }
}

/// What `GetLoadoutByName` finds: the spec's index and the sets' ids
#[derive(Clone, Copy, Debug)]
pub(super) struct LoadoutIds {
    pub spec: Option<usize>,
    pub item: Option<f64>,
    pub skill: Option<f64>,
    pub config: Option<f64>,
}

/// Where a new loadout's spec or set comes from (`CustomLoadout`'s -1, or
/// the one to copy)
#[derive(Clone, Copy, Debug)]
pub(super) enum Origin<T> {
    New,
    Copy(T),
}

/// The link id of a name (`string.match(name, "%{(%w+)%}")`)
fn link(name: &str) -> Option<String> {
    engine::pat::capture(name, "%{(%w+)%}")
}

fn nil_index() -> String {
    format!("{UPSTREAM_ERROR}attempt to index a nil value")
}

impl<'d> TypedSession<'d> {
    /// The drop-down's list: the loadouts between upstream's entries
    pub(super) fn loadout_list(&self) -> Vec<String> {
        let mut list = vec![META[0].to_string()];
        list.extend(self.loadout.synced.list.iter().cloned());
        list.extend(META[1..].iter().map(|s| s.to_string()));
        list
    }

    /// Runs `f`, whose switches are calculated once afterwards
    pub(super) fn deferred(&mut self, f: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        self.loadout.depth += 1;
        let r = f(self);
        self.loadout.depth -= 1;
        r?;
        if self.loadout.rebuild_pending {
            self.rebuild()?;
        }
        Ok(())
    }

    /// `buildMode:SyncLoadouts()`, its switches calculated once
    pub(super) fn sync_loadouts(&mut self) -> Result<()> {
        self.loadout.depth += 1;
        let r = self.sync_loadouts_inner();
        self.loadout.depth -= 1;
        r
    }

    /// What a request that synced the loadouts calculates afterwards
    pub(super) fn sync_loadouts_and_rebuild(&mut self) -> Result<()> {
        self.deferred(Self::sync_loadouts)
    }

    fn sync_loadouts_inner(&mut self) -> Result<()> {
        self.loadout.synced = self.compute_loadouts();
        self.loadout.generation += 1;
        let list = self.loadout_list();
        // The loadout of the active spec, when its sets match
        let spec_title = self
            .specs
            .1
            .get(self.specs.0.wrapping_sub(1))
            .cloned()
            .ok_or_else(nil_index)?;
        if let Some(i) = list.iter().position(|l| *l == spec_title) {
            let part = link(&spec_title).unwrap_or(spec_title);
            // The only set, or the active one's title with the name or link
            let matches = |kind: SetKind| {
                self.set_order(kind).len() == 1
                    || self.set_title(kind, self.active_set(kind)).contains(&part)
            };
            if matches(SetKind::Skill) && matches(SetKind::Item) && matches(SetKind::Config) {
                self.loadout_set_sel(i + 1)?;
                self.loadout.active = i;
                return Ok(());
            }
        }
        self.loadout.active = 1;
        self.loadout_set_sel(1)
    }

    /// `control` of the drop-down: `SetSel(sel)`, then one calculation
    pub(super) fn select_loadout(&mut self, sel: f64) -> Result<()> {
        let n = self.loadout_list().len();
        let sel = sel.min(n as f64).max(1.0) as usize;
        self.deferred(|s| s.loadout_set_sel(sel))
    }

    /// `buildLoadouts:SetSel(sel)`: its `selFunc` on a change
    fn loadout_set_sel(&mut self, sel: usize) -> Result<()> {
        let list = self.loadout_list();
        let sel = sel.clamp(1, list.len());
        if sel == self.loadout.sel {
            return Ok(());
        }
        self.loadout.sel = sel;
        let value = list[sel - 1].clone();
        self.loadout_selected(&value)
    }

    /// The drop-down's `selFunc(index, value)`
    fn loadout_selected(&mut self, value: &str) -> Result<()> {
        if value == META[0] || value == META[1] {
            return self.loadout_set_sel(1);
        }
        if value == META[3] {
            self.sync_loadouts()?;
            return self.loadout_set_sel(1);
        }
        if value == META[4] {
            self.open_help();
            return self.loadout_set_sel(1);
        }
        if value == META[2] {
            // The popup; no loadout has this name, so the drop-down stays
            // on Manage until Done
            self.open_manage_loadouts();
        }
        let loadout = self.loadout_by_name(value)?;
        self.set_active_loadout(loadout)?;
        // `SelByValue(value)` in the list as it is now
        if let Some(i) = self.loadout_list().iter().position(|l| l == value) {
            self.loadout.sel = i + 1;
        }
        Ok(())
    }

    /// `buildMode:GetLoadoutByName(loadoutName)`: the first spec and sets of
    /// that name (the specs' as `GetSpecList` names them, an older tree's
    /// with its version), or of its link id as the last sync found them; an
    /// only set is every loadout's
    pub(super) fn loadout_by_name(&self, name: &str) -> Result<Option<LoadoutIds>> {
        let link = link(name);
        let synced = &self.loadout.synced;
        let linked = |links: &[(String, f64)], l: &str| {
            let found = links.iter().find(|(x, _)| x == l);
            found.map(|(_, id)| *id).ok_or_else(nil_index)
        };
        // `findNamedSetId`: the first spec has the name, or the link's is
        // looked up at once
        let names = self.items_spec_list();
        let spec = match &link {
            Some(l) if names.first().is_some_and(|n| n != name) => {
                let found = synced.tree_links.iter().find(|(x, _)| x == l);
                Some(found.ok_or_else(nil_index)?.1)
            }
            _ => names.iter().position(|n| n == name).map(|i| i + 1),
        };
        // `findSetId`, the same for the sets
        let set = |kind: SetKind, links: &[(String, f64)]| -> Result<Option<f64>> {
            let order = self.set_order(kind);
            if let [only] = order[..] {
                return Ok(Some(only));
            }
            match (&link, order.first()) {
                (Some(l), Some(&first)) if self.set_title(kind, first) != name => {
                    linked(links, l).map(Some)
                }
                _ => Ok(order
                    .into_iter()
                    .find(|id| self.set_title(kind, *id) == name)),
            }
        };
        let ids = LoadoutIds {
            spec,
            item: set(SetKind::Item, &synced.item_links)?,
            skill: set(SetKind::Skill, &synced.skill_links)?,
            config: set(SetKind::Config, &synced.config_links)?,
        };
        let none =
            ids.spec.is_none() && ids.item.is_none() && ids.skill.is_none() && ids.config.is_none();
        Ok((!none).then_some(ids))
    }

    /// The loadouts of the list, each with its tree (from 1) and its sets'
    /// ids, for the history of each (ours, not upstream's)
    pub fn loadouts(&self) -> J {
        let list = self.loadout.synced.list.iter().filter_map(|name| {
            let l = self.loadout_by_name(name).ok()??;
            Some(json!({
                "name": name, "spec": l.spec?,
                "item": l.item, "skill": l.skill, "config": l.config,
            }))
        });
        json!({ "list": list.collect::<Vec<_>>() })
    }

    /// `buildMode:SetActiveLoadout(loadout)`: what differs switched, then
    /// one sync; nothing without a spec. A set it has none of falls back as
    /// `SetActive...Set(nil)` does
    pub(super) fn set_active_loadout(&mut self, loadout: Option<LoadoutIds>) -> Result<()> {
        let Some(LoadoutIds {
            spec: Some(spec),
            item,
            skill,
            config,
        }) = loadout
        else {
            return Ok(());
        };
        if spec != self.specs.0 {
            self.switch_spec(spec.min(self.specs.1.len()))?;
            self.rebuild()?;
        }
        for (kind, id) in [
            (SetKind::Item, item),
            (SetKind::Skill, skill),
            (SetKind::Config, config),
        ] {
            if id != Some(self.active_set(kind)) {
                self.activate_set(kind, id)?;
            }
        }
        self.sync_loadouts()
    }

    /// The end of a loadout's change: the build unsaved, one calculation if
    /// something was switched, else the next frame's
    /// `RefreshSkillSelectControls` (the minion drop-down lists the item
    /// sets)
    pub(super) fn change_loadouts(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.deferred(f)?;
        self.ui.unsaved = true;
        self.refresh_controls()
    }

    /// `buildMode:NewLoadout(name)`: a spec of the latest tree and an item,
    /// skill and config set of that name, then active
    pub(super) fn new_loadout(&mut self, name: &str) -> Result<()> {
        self.change_loadouts(|s| {
            s.add_loadout_parts(name, Origin::New, Origin::New, Origin::New, Origin::New)?;
            s.sync_loadouts()?;
            let loadout = s.loadout_by_name(name)?;
            s.set_active_loadout(loadout)
        })
    }

    /// `buildMode:CopyLoadout(copyLoadoutName, loadoutName)`
    pub(super) fn copy_loadout(&mut self, source: &str, name: &str) -> Result<()> {
        let Some(l) = self.loadout_by_name(source)? else {
            return Ok(());
        };
        // `CopyTree(nil)` indexes the missing spec
        let spec = l.spec.ok_or_else(nil_index)?;
        let copy = |id: Option<f64>| Origin::Copy(id.unwrap_or(1.0));
        self.add_loadout(
            Origin::Copy(spec),
            copy(l.item),
            copy(l.skill),
            copy(l.config),
            name,
        )
    }

    /// `buildMode:CustomLoadout(...)`, and the end of `CopyLoadout`: the new
    /// parts are not synced before they are looked up
    pub(super) fn add_loadout(
        &mut self,
        spec: Origin<usize>,
        item: Origin<f64>,
        skill: Origin<f64>,
        config: Origin<f64>,
        name: &str,
    ) -> Result<()> {
        self.check_unsynced_link(name)?;
        self.change_loadouts(|s| {
            s.add_loadout_parts(name, spec, item, skill, config)?;
            let loadout = s.loadout_by_name(name)?;
            s.set_active_loadout(loadout)
        })
    }

    /// Looking a name with a new link id up before a sync fails upstream,
    /// with the loadout's parts already added
    fn check_unsynced_link(&self, name: &str) -> Result<()> {
        let Some(l) = link(name) else { return Ok(()) };
        let synced = &self.loadout.synced;
        let known = |links: &[(String, f64)]| links.iter().any(|(x, _)| *x == l);
        // The first set of the name is found before its link is looked up
        let set = |kind: SetKind, links: &[(String, f64)]| {
            known(links)
                || self
                    .set_order(kind)
                    .first()
                    .is_some_and(|id| self.set_title(kind, *id) == name)
        };
        let tree = synced.tree_links.iter().any(|(x, _)| *x == l)
            || self.items_spec_list().first().is_some_and(|n| n == name);
        if tree
            && set(SetKind::Item, &synced.item_links)
            && set(SetKind::Skill, &synced.skill_links)
            && set(SetKind::Config, &synced.config_links)
        {
            return Ok(());
        }
        Err(format!(
            "{NOT_PORTED}: copying a loadout to a name with a new link id (upstream fails)"
        ))
    }

    /// The parts of a new loadout, at the end of their lists
    fn add_loadout_parts(
        &mut self,
        name: &str,
        spec: Origin<usize>,
        item: Origin<f64>,
        skill: Origin<f64>,
        config: Origin<f64>,
    ) -> Result<()> {
        let mut spec = match spec {
            Origin::New => {
                let latest = self.data.game.latest_tree_version().to_string();
                let mut spec = self.new_spec(self.data.tree(&latest)?)?;
                spec.select_class(0)?;
                spec
            }
            Origin::Copy(i) => self.copied_spec(i)?,
        };
        spec.title = Some(name.to_string());
        self.push_spec(Arc::new(spec), name);
        for (kind, origin) in [
            (SetKind::Item, item),
            (SetKind::Skill, skill),
            (SetKind::Config, config),
        ] {
            match origin {
                Origin::New => {
                    // `#sets + 1`, for the item set too
                    let id = self.next_set_id(kind);
                    self.new_set(kind, id, name)?;
                }
                Origin::Copy(id) => {
                    self.copy_set(kind, id, name)?;
                }
            }
        }
        Ok(())
    }

    /// `BuildSetService:DeleteLoadout(index, list, spec)` and
    /// `buildMode:DeleteLoadout(loadoutName, nextLoadoutName)`: `list` holds
    /// the popup's specs, `spec` the one at `index` to delete
    pub(super) fn delete_loadout(
        &mut self,
        index: usize,
        list: &[usize],
        spec: usize,
    ) -> Result<()> {
        let active = self.loadout.active;
        let next = match (index == active, index > 1) {
            (true, true) => index - 1,
            (true, false) => index + 1,
            _ => active,
        };
        let next = *list.get(next.wrapping_sub(1)).ok_or_else(nil_index)?;
        let (name, next) = (self.spec_title(spec), self.spec_title(next));
        let l = self.loadout_by_name(&name)?.ok_or_else(nil_index)?;
        if l.spec.is_some()
            && self
                .loadout_by_name(&next)?
                .is_none_or(|n| n.spec.is_none())
        {
            // The next one is of an older tree, whose name has its version:
            // the active index stays, on no spec or the wrong one
            return Err(format!(
                "{NOT_PORTED}: deleting a loadout beside one of an older tree (upstream fails)"
            ));
        }
        self.change_loadouts(|s| {
            if let Some(i) = l.spec {
                s.remove_spec(i);
            }
            for (kind, id) in [
                (SetKind::Item, l.item),
                (SetKind::Skill, l.skill),
                (SetKind::Config, l.config),
            ] {
                let order = s.set_order(kind);
                if let Some(id) = id
                    && order.len() > 1
                    && let Some(i) = order.iter().position(|x| *x == id)
                {
                    s.remove_set(kind, id, i + 1)?;
                }
            }
            let loadout = s.loadout_by_name(&next)?;
            s.set_active_loadout(loadout)
        })
    }

    /// `BuildSetService:RenameLoadout(oldName, newName)`
    pub(super) fn rename_loadout(&mut self, old: &str, new: &str) -> Result<()> {
        let l = self.loadout_by_name(old)?.ok_or_else(nil_index)?;
        self.change_loadouts(|s| {
            if let Some(i) = l.spec {
                s.write_spec_title(i, new);
            }
            for (kind, id) in [
                (SetKind::Item, l.item),
                (SetKind::Skill, l.skill),
                (SetKind::Config, l.config),
            ] {
                if let Some(id) = id {
                    s.write_set_title(kind, id, new.to_string());
                }
            }
            s.sync_loadouts()
        })
    }

    /// `buildMode:ReorderLoadout(oldIndex, newIndex)` after the popup's list
    /// moved the row; `shared` while that list is still `loadoutsList`
    pub(super) fn reorder_loadout(&mut self, old: usize, new: usize, shared: bool) -> Result<()> {
        if shared {
            let specs = &mut self.loadout.synced.specs;
            let moved = specs.remove(old - 1);
            specs.insert(new - 1, moved);
        }
        if old == new {
            return Ok(());
        }
        let active = self.spec_title(self.specs.0);
        let n = self.specs.1.len();
        let mut order: Vec<usize> = (1..=n).collect();
        let loadouts = &self.loadout.synced.specs;
        if loadouts.len() == n {
            let moved = order.remove(old - 1);
            order.insert(new - 1, moved);
        } else {
            // The specs that are no loadouts stay where they are
            let mut next = loadouts.iter();
            for slot in &mut order {
                if loadouts.contains(slot) {
                    *slot = *next.next().ok_or("invariant: a loadout listed twice")?;
                }
            }
        }
        self.permute_specs(&order);
        self.change_loadouts(|s| {
            // The active index still is the old one: an older tree's title
            // is not found, and leaves it on another spec
            let loadout = s.loadout_by_name(&active)?;
            s.set_active_loadout(loadout)
        })
    }
}
