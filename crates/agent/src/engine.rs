//! The UI's side of a build on a host: the engine API's commands (the
//! session's JSON requests, which the web app speaks) run on the same open
//! session as the agents' verbs, so a build has one owner. A command that
//! changes the build's XML is one undo step made by the user, saved
//! through [`Store::user_edit`] (coalesced into commits), with a change
//! event like an agent's step.

use crate::read::short;
use crate::text::{LINE_CAP, clean};
use crate::write::stats;
use crate::{Agent, BuildId, Committed, Event, R, Store, Who, cmd};
use serde_json::{Value as J, json};
use session::dispatch::READ_ONLY;
use session::typed::character_import::Character;

/// Commands that replace the session's build: a host opens a new build
/// for them instead ([`Agent::import_by_user`] replaces a build's
/// content, as a step)
pub fn opens_a_build(req: &J) -> bool {
    match req["cmd"].as_str() {
        Some("loadXml" | "loadCode" | "newBuild") => true,
        Some("importCharacter") => req["new"] == true,
        _ => false,
    }
}

impl<'d, S: Store> Agent<'d, S> {
    /// Answers the UI's engine API request `{"cmd": ...}` on a build:
    /// the session's answer, `{"ok": ...}` or `{"error": "..."}`. `undo`
    /// undoes the build's last step, whoever made it, and `redo` applies
    /// the last undone step again.
    pub fn engine(&mut self, id: &BuildId, req: &J) -> J {
        match self.engine_answer(id, req) {
            Ok(v) => v,
            Err(e) => json!({ "error": e }),
        }
    }

    fn engine_answer(&mut self, id: &BuildId, req: &J) -> R<J> {
        let c = req["cmd"]
            .as_str()
            .ok_or("a request names its command: {\"cmd\": ...}")?;
        if c == "undo" {
            let r = self.undo(Who::User, id, id.name.clone(), None)?;
            return Ok(json!({ "ok": r }));
        }
        if c == "redo" {
            let r = self.redo(Who::User, id, id.name.clone(), None)?;
            return Ok(json!({ "ok": r }));
        }
        if opens_a_build(req) {
            return Err(format!("{c} opens a new build on the host"));
        }
        self.with_open(id, |agent, o| {
            if READ_ONLY.contains(&c) {
                let text = o.session.request(&req.to_string())?;
                return serde_json::from_str(&text).map_err(|e| e.to_string());
            }
            let before = stats(&mut o.session)?;
            let alloc = if c == "clickNode" {
                allocated(&mut o.session)
            } else {
                0
            };
            let text = o.session.request(&req.to_string())?;
            let answer: J = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let label = if c == "clickNode" {
                let now = allocated(&mut o.session);
                let n = req["id"].as_u64().unwrap_or_default();
                match now.cmp(&alloc) {
                    std::cmp::Ordering::Greater => {
                        format!("allocate #{n} ({} points)", now - alloc)
                    }
                    std::cmp::Ordering::Less => format!("deallocate #{n} ({} points)", alloc - now),
                    _ => format!("node #{n}"),
                }
            } else {
                label_of(req)
            };
            // An import over the build is a version of its own, as
            // [`Agent::import_by_user`]'s
            let kind = match c {
                "importCharacter" if answer.get("error").is_none() => crate::write::Kind::Import,
                _ => crate::write::Kind::Step,
            };
            agent.finish(
                Who::User,
                id,
                id.name.clone(),
                o,
                before,
                label,
                vec![],
                kind,
            )?;
            Ok(answer)
        })
    }

    /// Restores a version from the history as a new version, for the UI:
    /// committed at once (`Source: restore`)
    pub fn restore_by_user(&mut self, id: &BuildId, version: &str) -> J {
        match self.restore(Who::User, id, id.name.clone(), None, version) {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "error": e }),
        }
    }

    /// Restores one loadout of a version, for the UI, as a new version
    pub fn restore_loadout_by_user(&mut self, id: &BuildId, version: &str, name: &str) -> J {
        match self.restore_loadout(id, version, name) {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "error": e }),
        }
    }

    /// Imports a build code (`code`) or XML (`xml`) over a build, for the
    /// UI. The build as it was is committed first, then the import, at
    /// once (`Source: user`); it is one step, which `undo` takes back
    pub fn import_by_user(&mut self, id: &BuildId, req: &J) -> J {
        let xml = match (req["code"].as_str(), req["xml"].as_str()) {
            (Some(code), None) => session::dispatch::decode_build_code(code.trim())
                .ok_or_else(|| "not a build code".to_string()),
            (None, Some(xml)) => Ok(xml.to_string()),
            _ => Err("import takes a build code (`code`) or XML (`xml`)".into()),
        };
        match xml.and_then(|xml| self.import_over(id, &xml)) {
            Ok(v) => json!({ "ok": v }),
            Err(e) => json!({ "error": e }),
        }
    }

    /// A build's version, its undo list (the steps `undo` takes back,
    /// newest first), its redo list (the steps `redo` applies again, next
    /// first) and every change since it was opened (newest first), each
    /// with its label and who made it
    pub fn steps(&mut self, id: &BuildId) -> R<J> {
        let o = self.open(id)?;
        let steps: Vec<J> = o
            .undo
            .iter()
            .rev()
            .map(|u| json!({ "label": u.label, "source": u.source }))
            .collect();
        let redo: Vec<J> = o
            .redo
            .iter()
            .rev()
            .map(|u| json!({ "label": u.label, "source": u.source }))
            .collect();
        let changes: Vec<J> = o
            .changes
            .iter()
            .rev()
            .map(|c| {
                json!({
                    "version": c.version,
                    "name": o.version.name_of(c.version),
                    "label": c.label,
                    "source": c.source,
                    "commit": c.commit.as_deref().map(short),
                })
            })
            .collect();
        Ok(json!({
            "build": id.name,
            "version": o.version.count(),
            "name": o.version.name(),
            "steps": steps,
            "redo": redo,
            "changes": changes,
        }))
    }

    /// A build's version, counted since the host opened it, and its name
    /// (`1a2b3c4d5e+2.4k2p9x`); opens it
    pub fn version(&mut self, id: &BuildId) -> R<(u64, String)> {
        let v = &self.open(id)?.version;
        Ok((v.count(), v.name()))
    }

    /// Whether a build is open
    pub fn is_open(&self, id: &BuildId) -> bool {
        self.open.contains_key(id)
    }

    /// Closes a build's session (its file is moved, say); its undo list
    /// and changes go with it
    pub fn close(&mut self, id: &BuildId) {
        self.open.remove(id);
        self.parked.remove(id);
    }

    /// The changes made since the last call, oldest first: what a host
    /// sends its clients as change events
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// The versions committed after they were made, since the last call
    pub fn take_commits(&mut self) -> Vec<Committed> {
        std::mem::take(&mut self.commits)
    }
}

/// How many points the tree has allocated
fn allocated(s: &mut session::Dispatcher) -> usize {
    cmd(s, json!({ "cmd": "treeState" }))
        .ok()
        .and_then(|t| t["alloc"].as_array().map(Vec::len))
        .unwrap_or_default()
}

/// An undo step's label for a UI command
pub fn label_of(req: &J) -> String {
    let c = req["cmd"].as_str().unwrap_or_default();
    let label = match c {
        "control" => {
            let path = req["path"].as_str().unwrap_or_default();
            // Numbers and switches only: free text stays out of labels,
            // which agents read
            let value = ["text", "sel", "state", "val"]
                .iter()
                .find_map(|k| req.get(*k))
                .and_then(|v| match v {
                    J::String(s) => s.trim().parse::<f64>().ok().map(|_| s.trim().to_string()),
                    J::Number(_) | J::Bool(_) => Some(v.to_string()),
                    _ => None,
                });
            match value {
                Some(v) => format!("{path}: {v}"),
                None => path.to_string(),
            }
        }
        "setGem" => format!(
            "gem {} in group {}",
            req["gem"].as_u64().unwrap_or_default(),
            req["group"].as_u64().unwrap_or_default()
        ),
        "removeGem" => "remove gem".into(),
        "setSocketGroup" => "socket group".into(),
        "removeSocketGroup" => "remove socket group".into(),
        "pasteSocketGroup" => "paste socket group".into(),
        "setMainSocketGroup" => "main skill".into(),
        "selectMastery" => "mastery".into(),
        "resetTree" => "reset tree".into(),
        "equipItem" => format!("equip {}", req["slot"].as_str().unwrap_or_default()),
        "addItem" | "saveDisplayItem" | "craftItem" => "add item".into(),
        "editItem" => "edit item".into(),
        "deleteItem" => "delete item".into(),
        "setNotes" => "notes".into(),
        // The name is from outside: only one the game could have given
        "importCharacter" => {
            let text = req["character"].as_str().unwrap_or_default();
            let character = Character::parse(text).ok();
            match character.as_ref().and_then(Character::plain_name) {
                Some(name) => format!("import character {name}"),
                None => "import character".into(),
            }
        }
        "bringOver" => {
            let part = req["part"].as_str().unwrap_or_default();
            let parts = ["tree", "gear", "gems", "config"];
            let part = parts.iter().find(|p| **p == part).unwrap_or(&"part");
            format!("bring over the {part} of another loadout")
        }
        "selectTreeSpec" => "tree set".into(),
        "selectSkillSet" => "skill set".into(),
        "selectItemSet" => "item set".into(),
        "selectConfigSet" => "config set".into(),
        other => other.to_string(),
    };
    clean(&label, LINE_CAP, false)
}

/// A commit of changes made before as JSON, for the clients: the version
/// has another name
pub fn committed_json(c: &Committed, build: &str) -> J {
    json!({ "event": "commit", "build": build, "version": c.version, "name": c.name })
}

/// A change event as JSON, for the clients
pub fn event_json(e: &Event, build: &str) -> J {
    json!({
        "event": "change",
        "build": build,
        "version": e.version,
        "name": e.name,
        "label": e.label,
        "source": e.source,
        "commit": e.commit.as_deref().map(short),
    })
}
