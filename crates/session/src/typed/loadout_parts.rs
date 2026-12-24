//! Loadouts as wholes, beyond upstream's: Duplicate Loadout copies the open
//! loadout under a new name (`build.duplicateLoadout`), and `bringOver`
//! replaces the tree, gear, gems or options of the open loadout with a copy
//! of another's (`bringOverPlan` says what each would change).
//!
//! Upstream's Copy in Manage Loadouts copies all four sets. A set that is
//! the only one of its kind is every loadout's, so a second one of the kind
//! takes the loadouts that shared it off the list. Here such a set stays
//! shared, and the popup says so. Upstream's copy of a tree has no
//! bloodline; this one keeps it.
//!
//! Bringing a part over changes the open loadout alone. Where others use the
//! same set by its link ids (`{1,2}`), they keep it and the open one gets a
//! set of its own.
//!
//! What is made are sets named as upstream names a loadout's, so a build
//! with them opens there with the same loadouts.

use super::item_list::link_of;
use super::item_sets::SetKind;
use super::loadouts::LoadoutIds;
use super::{Result, TypedSession};
use engine::spec::PassiveSpec;
use serde_json::{Value as J, json};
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

/// The part of a loadout a request names, in the order they are listed;
/// `None` is the tree
const PARTS: [(&str, Option<SetKind>); 4] = [
    ("tree", None),
    ("gear", Some(SetKind::Item)),
    ("gems", Some(SetKind::Skill)),
    ("config", Some(SetKind::Config)),
];

/// What bringing a part over does
enum Bring {
    /// Both loadouts use it already
    Same,
    /// The open loadout's is replaced
    Replace { from: f64, to: f64 },
    /// It is these loadouts' too: they keep it under a title without the
    /// open one's link id, which a copy takes
    Split {
        from: f64,
        to: f64,
        others: Vec<String>,
        kept: String,
        own: String,
    },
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

    /// A part's set, or the tree's number
    fn part(l: &LoadoutIds, part: Option<SetKind>) -> Option<f64> {
        match part {
            None => l.spec.map(|i| i as f64),
            Some(k) => l.set(k),
        }
    }

    fn part_title(&self, part: Option<SetKind>, id: f64) -> String {
        match part {
            None => self.spec_title(id as usize),
            Some(k) => self.set_title(k, id),
        }
    }

    /// What bringing a part over from the loadout `from` to the open one
    /// `to` does
    fn bring(&self, from: &str, to: &str, part: Option<SetKind>) -> Result<Bring> {
        let find = |name: &str| -> Result<f64> {
            let l = self.loadout_by_name(name)?;
            l.and_then(|l| Self::part(&l, part))
                .ok_or_else(|| format!("no loadout {name}"))
        };
        let (source, target) = (find(from)?, find(to)?);
        if source == target {
            return Ok(Bring::Same);
        }
        let mut others = Vec::new();
        for name in &self.loadout.synced.list {
            if name != to && find(name)? == target {
                others.push(name.clone());
            }
        }
        if others.is_empty() {
            return Ok(Bring::Replace {
                from: source,
                to: target,
            });
        }
        // Only link ids put one set in several loadouts
        let title = self.part_title(part, target);
        let split = link_of(to).and_then(|(own, _)| {
            let (ids, _) = link_of(&title)?;
            let rest: Vec<&str> = (ids.split(','))
                .filter(|x| !x.is_empty() && *x != own)
                .collect();
            let old = format!("{{{ids}}}");
            let has = ids.split(',').any(|x| x == own) && !rest.is_empty();
            has.then(|| {
                (
                    title.replacen(&old, &format!("{{{}}}", rest.join(",")), 1),
                    title.replacen(&old, &format!("{{{own}}}"), 1),
                )
            })
        });
        let (kept, own) = split.ok_or_else(|| {
            format!(
                "'{title}' is used by {} too, and has no link id to part them by",
                others.join(", ")
            )
        })?;
        Ok(Bring::Split {
            from: source,
            to: target,
            others,
            kept,
            own,
        })
    }

    /// Whether a minion wears the item set, by its gem's choice
    fn worn_by_minion(&self, set: f64) -> bool {
        let sets = self.build.skills.iter().flat_map(|t| t.skill_sets.values());
        let gems = sets
            .flat_map(|s| &s.socket_group_list)
            .flat_map(|g| &g.gem_list);
        let mut worn = gems.flat_map(|g| [g.skill_minion_item_set, g.skill_minion_item_set_calcs]);
        worn.any(|id| id == Some(set))
    }

    /// The open loadout and another one to bring something over from
    fn bring_names(&mut self, from: &str) -> Result<String> {
        self.loadout.synced = self.compute_loadouts();
        self.check_active_spec()?;
        if !self.loadout.synced.list.iter().any(|n| n == from) {
            return Err(format!("no loadout {from}"));
        }
        let to = self.open_loadout();
        to.ok_or_else(|| "the open sets are of no loadout: choose one first".to_string())
    }

    /// `bringOverPlan`: what bringing each part over from a loadout to the
    /// open one would do
    pub fn bring_over_plan(&mut self, from: &str) -> Result<J> {
        let to = self.bring_names(from)?;
        let mut parts = Vec::new();
        for (name, part) in PARTS {
            let mut notes = Vec::new();
            let mut can = true;
            match self.bring(from, &to, part) {
                Ok(Bring::Same) => {
                    can = false;
                    notes.push("Both loadouts use the same one.".to_string());
                }
                Ok(Bring::Replace { to: id, .. }) => {
                    notes.push(format!("Replaces '{}'.", self.part_title(part, id)));
                    if part == Some(SetKind::Item) && self.worn_by_minion(id) {
                        notes.push("Minions that wear this item set change with it.".into());
                    }
                }
                Ok(Bring::Split {
                    to: id,
                    others,
                    kept,
                    own,
                    ..
                }) => notes.push(format!(
                    "{} {} '{}' too and will keep it, as '{kept}'. '{to}' gets its own, '{own}'.",
                    others.join(", "),
                    if others.len() == 1 { "uses" } else { "use" },
                    self.part_title(part, id),
                )),
                Err(e) => {
                    can = false;
                    notes.push(format!("Can't be brought over: {e}."));
                }
            }
            parts.push(json!({ "part": name, "can": can, "notes": notes }));
        }
        Ok(json!({ "from": from, "to": to, "parts": parts }))
    }

    /// `bringOver`: the open loadout's part replaced by a copy of another's
    pub fn bring_over(&mut self, from: &str, part: &str) -> Result<J> {
        let to = self.bring_names(from)?;
        let named = PARTS.iter().find(|p| p.0 == part);
        let part = named
            .ok_or_else(|| format!("no part {part} of a loadout"))?
            .1;
        let bring = self.bring(from, &to, part)?;
        if matches!(bring, Bring::Same) {
            return Err("both loadouts use the same one".into());
        }
        self.change_loadouts(|s| {
            match part {
                None => s.bring_tree(&bring)?,
                Some(kind) => s.bring_set(kind, &bring)?,
            }
            s.sync_loadouts()
        })?;
        Ok(json!([]))
    }

    fn bring_tree(&mut self, bring: &Bring) -> Result<()> {
        match bring {
            Bring::Same => {}
            Bring::Replace { from, to } => {
                let to = *to as usize;
                let mut spec = self.whole_spec(*from as usize);
                spec.title = self.spec_at(to).title.clone();
                self.build.spec = Arc::new(spec);
                self.start_undo(to);
                self.spec_activated();
                self.rebuild()?;
            }
            Bring::Split {
                from,
                to,
                kept,
                own,
                ..
            } => {
                let mut spec = self.whole_spec(*from as usize);
                spec.title = Some(own.clone());
                self.write_spec_title(*to as usize, kept);
                self.push_spec(Arc::new(spec), own);
                let at = self.specs.1.len();
                self.start_undo(at);
                self.switch_spec(at)?;
                self.rebuild()?;
            }
        }
        Ok(())
    }

    fn bring_set(&mut self, kind: SetKind, bring: &Bring) -> Result<()> {
        let id = match bring {
            Bring::Same => return Ok(()),
            Bring::Replace { from, to } => {
                self.overwrite_set(kind, *from, *to)?;
                *to
            }
            Bring::Split {
                from,
                to,
                kept,
                own,
                ..
            } => {
                self.write_set_title(kind, *to, kept.clone());
                self.copy_set(kind, *from, own)?
            }
        };
        self.activate_set(kind, Some(id))
    }
}
