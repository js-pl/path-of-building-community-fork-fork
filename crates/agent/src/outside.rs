//! Changes other programs make to a build's file while it is open. The
//! store finds them ([`Store::outside`]) and keeps each as a version of its
//! own; here the open session takes them over, or, when it can't, stays as
//! it is and says where the other version went.

use crate::write::{load, save};
use crate::{Agent, BuildId, Change, Edit, Event, Open, Outside, Store, UNDO_DEPTH, Undo};

/// The source of a change another program made
const SOURCE: &str = "outside";
/// A build closed while idle came back different
pub(crate) const WHILE_CLOSED: &str = "changed outside PoB while it was closed";

/// Whether a file holds a whole build: the session loads anything else as
/// an empty one, which would replace the build shown
fn is_build(xml: &str) -> bool {
    xml.contains("<PathOfBuilding") && xml.trim_end().ends_with("</PathOfBuilding>")
}

impl<'d, S: Store> Agent<'d, S> {
    /// Looks at the open builds' files for changes other programs made,
    /// loads them and makes their change events; call it often
    pub fn look_outside(&mut self) {
        for id in self.open_builds() {
            self.look(&id);
        }
    }

    /// Looks at one open build's file. One that can't be read now is left
    /// for the next look, or for the next save to complain about.
    pub(crate) fn look(&mut self, id: &BuildId) {
        let found = self.store.outside(id);
        if let Some(mut o) = self.open.remove(id) {
            // The user's edits may have been committed before it
            self.committed(id, &mut o, true);
            if let Ok(Some(found)) = found {
                self.take_over(id, &mut o, found);
            }
            self.open.insert(id.clone(), o);
        }
    }

    fn take_over(&mut self, id: &BuildId, o: &mut Open<'d>, found: Outside) {
        let why = if found.waiting {
            "your edits were still waiting to be committed"
        } else {
            // Put back when the file doesn't load, open popups with it
            let as_it_was = o.session.clone();
            let loaded = match &found.xml {
                Some(xml) if is_build(xml) => {
                    load(&mut o.session, xml, &id.name).and_then(|()| save(&mut o.session))
                }
                _ => Err("not a build".into()),
            };
            match loaded {
                Ok(xml) => {
                    // Written anew with nothing changed
                    if xml != o.xml {
                        o.loadouts = crate::loadout::contents(&mut o.session, &xml);
                        let label = "changed outside PoB".to_string();
                        o.undo.push(Undo {
                            xml: std::mem::replace(&mut o.xml, xml),
                            label: label.clone(),
                            source: SOURCE.into(),
                        });
                        if o.undo.len() > UNDO_DEPTH {
                            o.undo.remove(0);
                        }
                        o.redo.clear();
                        self.changed_outside(id, o, label, found.commit, true);
                    }
                    return;
                }
                Err(_) => {
                    o.session = as_it_was;
                    "it can't be loaded"
                }
            }
        };
        let kept = self
            .store
            .keep_outside(id)
            .unwrap_or_else(|e| format!("only in the build's file ({e})"));
        if found.waiting {
            // The user's version goes on top again
            let kept = Edit {
                label: "kept over a change made outside PoB",
                ..Edit::default()
            };
            let _ = self.store.user_edit(id, &o.xml, &kept);
        }
        let label = format!("changed outside PoB, but not loaded ({why}): that version is {kept}");
        self.changed_outside(id, o, label, found.commit, false);
    }

    /// Notes a change another program made, as `changes_since` and the
    /// change events give it; `loaded`: the build is now what the program
    /// wrote
    pub(crate) fn changed_outside(
        &mut self,
        id: &BuildId,
        o: &mut Open<'d>,
        label: String,
        commit: Option<String>,
        loaded: bool,
    ) {
        o.version.change(&o.xml);
        if let Some(c) = &commit
            && loaded
        {
            o.version.at_commit(c);
        }
        self.events.push(Event {
            build: id.clone(),
            version: o.version.count(),
            name: o.version.name(),
            label: label.clone(),
            source: SOURCE.into(),
            commit: commit.clone(),
        });
        o.changes.push(Change {
            version: o.version.count(),
            label,
            source: SOURCE.into(),
            commit,
        });
    }
}
