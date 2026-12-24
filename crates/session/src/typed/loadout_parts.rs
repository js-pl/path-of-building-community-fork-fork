//! Loadouts as wholes, beyond upstream's: Duplicate Loadout copies the open
//! loadout under a new name (`build.duplicateLoadout`).
//!
//! Upstream's Copy in Manage Loadouts copies all four sets. A set that is
//! the only one of its kind is every loadout's, so a second one of the kind
//! takes the loadouts that shared it off the list. Here such a set stays
//! shared, and the popup says so. Upstream's copy of a tree has no
//! bloodline; this one keeps it.
//!
//! What is made are sets named as upstream names a loadout's, so a build
//! with them opens there with the same loadouts.

use super::item_list::link_of;
use super::item_sets::SetKind;
use super::loadouts::LoadoutIds;
use super::{Result, TypedSession};
use engine::spec::PassiveSpec;
use std::sync::Arc;

pub(super) const SETS: [SetKind; 3] = [SetKind::Item, SetKind::Skill, SetKind::Config];

/// A kind of set as the web app names it
pub(super) fn part_name(kind: SetKind) -> &'static str {
    match kind {
        SetKind::Item => "gear",
        SetKind::Skill => "gems",
        SetKind::Config => "config",
    }
}

impl LoadoutIds {
    pub(super) fn set(&self, kind: SetKind) -> Option<f64> {
        match kind {
            SetKind::Item => self.item,
            SetKind::Skill => self.skill,
            SetKind::Config => self.config,
        }
    }
}

impl<'d> TypedSession<'d> {
    /// The loadout of the open tree and sets: its name in the drop-down
    pub(super) fn open_loadout(&self) -> Option<String> {
        let open = |name: &String| {
            let Ok(Some(l)) = self.loadout_by_name(name) else {
                return false;
            };
            l.spec == Some(self.specs.0)
                && SETS.iter().all(|k| l.set(*k) == Some(self.active_set(*k)))
        };
        let list = &self.loadout.synced.list;
        // Loadouts that share every set: the one chosen
        let chosen = list.get(self.loadout.sel.wrapping_sub(2));
        chosen
            .filter(|n| open(n))
            .or_else(|| list.iter().find(|n| open(n)))
            .cloned()
    }

    /// The spec at `i` as it is now, with the jewels in its sockets
    pub(super) fn whole_spec(&self, i: usize) -> PassiveSpec<'d> {
        let mut spec = self.spec_at(i).clone();
        if self.spec_position() == Some(i) {
            for s in &self.build.items.ordered_slots {
                if let Some(node) = s.node_id {
                    spec.jewels.insert(node, s.sel_item_id);
                }
            }
        }
        spec
    }

    /// The sets a copy of the open loadout shares with it: the only one of
    /// its kind, while there are other loadouts it belongs to
    fn duplicate_shares(&self) -> Vec<SetKind> {
        let others = self.loadout.synced.list.len() > 1;
        let only = |k: &SetKind| others && self.set_order(*k).len() == 1;
        SETS.into_iter().filter(only).collect()
    }

    /// The name a set of the loadout `name` needs to stay its set beside
    /// others of the kind, if it has another one
    fn own_set_title(&self, kind: SetKind, name: &str) -> Option<String> {
        let title = self.set_title(kind, self.active_set(kind));
        let new = match link_of(name) {
            Some((id, _)) => {
                let has = link_of(&title).is_some_and(|(l, _)| l.split(',').any(|x| x == id));
                if has {
                    return None;
                }
                format!("{title} {{{id}}}")
            }
            None => name.to_string(),
        };
        (new != title).then_some(new)
    }

    /// The name offered for a copy of the open loadout
    pub(super) fn duplicate_name(&self) -> String {
        let title = self.spec_title(self.specs.0);
        let title = link_of(&title).map_or(title, |(_, name)| name);
        (1..)
            .map(|i| match i {
                1 => format!("{title} copy"),
                i => format!("{title} copy {i}"),
            })
            .find(|n| self.duplicate_name_free(n))
            .unwrap_or_default()
    }

    /// What the copy's sets are named for a tree of this name: as the
    /// drop-down lists the tree, an older one with its version
    fn listed_name(&self, name: &str) -> String {
        format!("{}{name}", self.version_prefix(&self.build.spec))
    }

    /// Whether a copy named so is found by its name, and nothing else is:
    /// no tree or set has it, and it is no link
    pub(super) fn duplicate_name_free(&self, name: &str) -> bool {
        let listed = self.listed_name(name);
        let taken = |k: &SetKind| {
            let mut ids = self.set_order(*k).into_iter();
            ids.any(|id| self.set_title(*k, id) == listed)
        };
        !name.trim().is_empty()
            && !name.contains(['{', '}'])
            && !self.items_spec_list().contains(&listed)
            && !SETS.iter().any(taken)
    }

    /// What the popup says the copy will be
    pub(super) fn duplicate_lines(&self) -> Vec<String> {
        let Some(name) = self.open_loadout() else {
            return vec!["No loadout is open.".into()];
        };
        let shared = self.duplicate_shares();
        let mut parts = vec!["tree"];
        parts.extend(
            SETS.iter()
                .filter(|k| !shared.contains(k))
                .map(|k| part_name(*k)),
        );
        let mut lines = vec![format!("Copies the {} of '{name}'.", parts.join(", "))];
        for k in SETS {
            let title = self.set_title(k, self.active_set(k));
            if shared.contains(&k) {
                lines.push(format!(
                    "All loadouts use the only {} set, '{title}'. The copy will use it too: a change to it changes them all.",
                    part_name(k)
                ));
            } else if self.set_order(k).len() == 1
                && let Some(new) = self.own_set_title(k, &name)
            {
                lines.push(format!(
                    "The {} set '{title}' will be named '{new}', so that it stays the set of '{name}'.",
                    part_name(k)
                ));
            }
        }
        lines
    }

    /// Duplicate Loadout's Save: the copy, then open
    pub(super) fn duplicate_loadout(&mut self, name: &str) -> Result<()> {
        let source = self.open_loadout().ok_or("no loadout is open")?;
        if !self.duplicate_name_free(name) {
            return Err(format!("a loadout can't be named '{name}'"));
        }
        let shared = self.duplicate_shares();
        let listed = self.listed_name(name);
        self.change_loadouts(|s| {
            let mut spec = s.whole_spec(s.specs.0);
            spec.title = Some(name.to_string());
            s.push_spec(Arc::new(spec), name);
            let at = s.specs.1.len();
            s.start_undo(at);
            let mut ids = [None; 3];
            for (k, id) in SETS.into_iter().zip(&mut ids) {
                let own = s.active_set(k);
                *id = Some(own);
                if shared.contains(&k) {
                    continue;
                }
                if s.set_order(k).len() == 1
                    && let Some(title) = s.own_set_title(k, &source)
                {
                    s.write_set_title(k, own, title);
                }
                *id = Some(s.copy_set(k, own, &listed)?);
            }
            let [item, skill, config] = ids;
            s.set_active_loadout(Some(LoadoutIds {
                spec: Some(at),
                item,
                skill,
                config,
            }))
        })
    }
}
