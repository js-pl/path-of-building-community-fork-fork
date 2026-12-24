//! Comparing with another loadout of the open build, beyond upstream's
//! Compare tab: `compareLoadout` puts it beside the build as
//! `compareImport` does an imported one.
//!
//! The entry is a copy of the build switched to the loadout, so it shows
//! what switching would. It is made again when something is asked of the
//! Compare tab after an edit of the build ([`TypedSession::refresh_compared`]),
//! never by the edit itself. Its skill selectors stay as chosen; its tree
//! and options are changed by switching to the loadout.

use super::compare::CompareTab;
use super::{Result, TypedSession};
use serde_json::{Value as J, json};

/// What makes a build to compare with a loadout of the open one
#[derive(Clone, Debug)]
pub(crate) struct ComparedLoadout {
    /// Its name in the drop-down
    pub name: String,
    /// The changes of its skill selectors, made again on a new copy
    picks: Vec<J>,
}

impl<'d> TypedSession<'d> {
    /// `compareLoadout`: the loadout beside the build, once
    pub fn compare_loadout(&mut self, name: &str) -> Result<J> {
        let open = self.compare.as_ref().and_then(|t| {
            let is = |e: &TypedSession| e.compared.as_ref().is_some_and(|l| l.name == name);
            t.entries.iter().position(is)
        });
        let entry = match open {
            Some(_) => None,
            None => {
                self.loadout.synced = self.compute_loadouts();
                let new = ComparedLoadout {
                    name: name.to_string(),
                    picks: Vec::new(),
                };
                let entry = self.switched_to(&new)?;
                Some(entry.ok_or_else(|| format!("no loadout {name}"))?)
            }
        };
        let tab = self.compare.get_or_insert_with(|| {
            Box::new(CompareTab {
                entries: Vec::new(),
                active: 0,
            })
        });
        tab.entries.extend(entry);
        tab.active = open.unwrap_or(tab.entries.len() - 1);
        Ok(json!([]))
    }

    /// A copy of the build switched to a loadout; `None` when there is none
    /// of the name
    fn switched_to(&self, l: &ComparedLoadout) -> Result<Option<TypedSession<'d>>> {
        if !self.loadout.synced.list.contains(&l.name) {
            return Ok(None);
        }
        let mut s = self.clone();
        s.compare = None;
        s.power_run = None;
        s.editor.popups.clear();
        s.class_popups.clear();
        s.name = format!("Loadout: {}", l.name);
        s.deferred(|s| {
            let ids = s.loadout_by_name(&l.name)?;
            s.set_active_loadout(ids)
        })?;
        super::compare::sync_calcs_skill(&mut s.build);
        s.calcs = None;
        for pick in &l.picks {
            if pick["path"]
                .as_str()
                .is_some_and(|p| p.starts_with("calcs."))
            {
                s.refresh_calcs_select()?;
            }
            // One the build no longer has a choice for is left out
            match s.control(pick) {
                Err(e) if e.contains("missing data file") => return Err(e),
                _ => {}
            }
        }
        s.compared = Some(l.clone());
        Ok(Some(s))
    }

    /// The loadouts compared with, as the build has them now: one deleted or
    /// renamed since is compared with no longer
    pub fn refresh_compared(&mut self) -> Result<()> {
        if !self.compared_stale {
            return Ok(());
        }
        let Some(tab) = &self.compare else {
            self.compared_stale = false;
            return Ok(());
        };
        if tab.entries.iter().any(|e| e.compared.is_some()) {
            self.loadout.synced = self.compute_loadouts();
            let mut made = Vec::new();
            for e in &tab.entries {
                made.push(match &e.compared {
                    Some(l) => Some(self.switched_to(l)?),
                    None => None,
                });
            }
            let Some(tab) = &mut self.compare else {
                return Ok(());
            };
            let mut active = tab.active;
            for (i, new) in made.into_iter().enumerate().rev() {
                match new {
                    None => {}
                    Some(Some(e)) => tab.entries[i] = e,
                    Some(None) => {
                        tab.entries.remove(i);
                        if i < active {
                            active -= 1;
                        }
                    }
                }
            }
            tab.active = active.min(tab.entries.len().saturating_sub(1));
        }
        self.compared_stale = false;
        Ok(())
    }

    /// Keeps a change of the loadout's skill selectors: the last of each,
    /// without what a new group or skill resets
    pub(super) fn keep_compared_pick(&mut self, req: &J) {
        let Some(l) = &mut self.compared else { return };
        let path = |r: &J| r["path"].as_str().unwrap_or_default().to_string();
        let new = path(req);
        let host = new.split('.').next().unwrap_or_default().to_string() + ".";
        let resets = match &new[host.len()..] {
            "mainSocketGroup" => 2,
            "mainSkill" => 1,
            _ => 0,
        };
        l.picks.retain(|r| {
            let p = path(r);
            let reset = match p.strip_prefix(&host) {
                None | Some("mode" | "showMinion") => 0,
                Some("mainSocketGroup") => 3,
                Some("mainSkill") => 2,
                Some(_) => 1,
            };
            p != new && !(reset > 0 && reset <= resets)
        });
        l.picks.push(req.clone());
    }

    /// The loadout compared with is changed by switching to it: here a
    /// change would last until the next edit of the build
    pub(crate) fn check_not_compared(&self) -> Result<()> {
        match &self.compared {
            None => Ok(()),
            Some(l) => Err(format!("switch to the loadout '{}' to change it", l.name)),
        }
    }
}
