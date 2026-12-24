//! The Skills tab's controls of the shown socket group (`displayGroup`):
//! its label (`groupLabel`), the slot it is socketed in (`groupSlot`, with
//! its tooltip), whether it is enabled (`groupEnabled`) and in Full DPS
//! (`includeInFullDPS`), an item's group's count (`groupCount`) and the
//! note on where an item's or a node's group comes from (`sourceNote`).
//!
//! Upstream sets the controls' texts and states when it shows a group
//! (`SetDisplayGroup`) and when they are edited, so they keep what they
//! had while the group changes otherwise: [`DetailControls`] holds them.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::group_list::{find_group, no_group};
use super::tooltip::{Tooltip, cc, color};
use super::{NOT_PORTED, Result, TypedSession, num};
use engine::skills::{ExplodeSource, SocketGroup, process_socket_group};
use serde_json::{Value as J, json};

/// `groupSlotDropList`: label and slot
pub(super) const SLOTS: [(&str, Option<&str>); 14] = [
    ("None", None),
    ("Weapon 1", Some("Weapon 1")),
    ("Weapon 2", Some("Weapon 2")),
    ("Weapon 1 (Swap)", Some("Weapon 1 Swap")),
    ("Weapon 2 (Swap)", Some("Weapon 2 Swap")),
    ("Helmet", Some("Helmet")),
    ("Body Armour", Some("Body Armour")),
    ("Gloves", Some("Gloves")),
    ("Boots", Some("Boots")),
    ("Amulet", Some("Amulet")),
    ("Ring 1", Some("Ring 1")),
    ("Ring 2", Some("Ring 2")),
    ("Ring 3", Some("Ring 3")),
    ("Belt", Some("Belt")),
];

const PATHS: [&str; 6] = [
    "skills.groupLabel",
    "skills.groupSlot",
    "skills.groupEnabled",
    "skills.includeInFullDPS",
    "skills.groupCount",
    "skills.sourceNote",
];

/// The texts, selection and states of the controls
#[derive(Clone, Debug)]
pub struct DetailControls {
    label: String,
    pub(super) slot_sel: usize,
    enabled: bool,
    full_dps: bool,
    count: String,
    /// The gem slots' texts and states
    pub gem_slots: super::gem_slots::GemSlots,
    /// The imbued support box's list state
    pub imbued_box: super::gem_slots::SlotTexts,
}

impl Default for DetailControls {
    fn default() -> Self {
        DetailControls {
            label: String::new(),
            slot_sel: 1,
            enabled: false,
            full_dps: false,
            count: String::new(),
            gem_slots: Default::default(),
            imbued_box: Default::default(),
        }
    }
}

impl DetailControls {
    /// What `SetDisplayGroup(group)` sets them to; a slot no row has
    /// keeps the row selected (`SelByValue`)
    pub fn show(&mut self, g: &SocketGroup) {
        self.gem_slots.show(g);
        // `SetText(socketGroup.label)`: `tostring`, "nil" without one
        self.label = g.label.clone().unwrap_or_else(|| "nil".into());
        if let Some(i) = SLOTS.iter().position(|s| s.1 == g.slot.as_deref()) {
            self.slot_sel = i + 1;
        }
        self.enabled = g.enabled;
        self.full_dps = g.include_in_full_dps == Some(true) && g.enabled;
        self.count = engine::pat::num(g.group_count.unwrap_or(1.0));
    }
}

impl<'d> TypedSession<'d> {
    pub fn is_group_detail_control(path: &str) -> bool {
        PATHS.contains(&path)
    }

    /// `controls` of one of the controls: they show with a group;
    /// `groupSlot`'s `enabled` reads the group, which fails without one
    pub fn group_detail_json(&self, path: &str) -> Option<J> {
        let g = self.shown_group();
        let shown = g.is_some();
        let c = &self.detail;
        let source = g.is_some_and(|g| g.source.is_some());
        Some(match path {
            "skills.groupLabel" => json!({
                "class": "EditControl", "shown": shown, "enabled": true,
                "text": c.label,
            }),
            "skills.groupSlot" => {
                let g = g?;
                json!({
                    "class": "DropDownControl", "shown": shown, "enabled": g.source.is_none(),
                    "list": SLOTS.map(|s| s.0), "sel": num(c.slot_sel as f64),
                })
            }
            "skills.groupEnabled" => json!({
                "class": "CheckBoxControl", "shown": shown, "enabled": true,
                "label": "Enabled:", "state": c.enabled,
            }),
            "skills.includeInFullDPS" => json!({
                "class": "CheckBoxControl", "shown": shown, "enabled": true,
                "label": "Include in Full DPS:", "state": c.full_dps,
            }),
            "skills.groupCount" => json!({
                "class": "EditControl", "shown": shown && source, "enabled": true,
                "text": c.count,
            }),
            "skills.sourceNote" => {
                // The label reads the shown group, which fails without one
                let label = self.source_note(g?).ok()?;
                // None for a skill custom modifiers grant
                let noted = source && g?.source.as_deref() != Some("Config");
                // Anchored to the sockets label, shown with an item in the
                // slot the drop-down selects
                let item = SLOTS[c.slot_sel - 1].1.is_some_and(|name| {
                    let tab = &self.build.items;
                    tab.ordered_slots
                        .iter()
                        .find(|s| s.slot_name == name)
                        .is_some_and(|s| tab.item(s.sel_item_id).is_some())
                });
                json!({ "class": "LabelControl", "shown": shown && item && noted, "enabled": true, "label": label })
            }
            _ => return None,
        })
    }

    /// `sourceNote.label`
    fn source_note(&self, g: &SocketGroup) -> Result<String> {
        let items = &self.build.items;
        let item_name = |id: f64| -> Result<String> {
            let item = items.item(id).ok_or("no source item")?;
            let c = color(&item.rarity).ok_or("no rarity colour")?;
            Ok(format!("{c}{}", item.name))
        };
        let node_name = |id: u32| -> Result<String> {
            let spec = &self.build.spec;
            let i = spec.index.get(&id).ok_or("no source node")?;
            Ok(spec.tree_node(*i).dn.to_string())
        };
        if !g.explode_sources.is_empty() {
            let mut label = "^7This is a special group created for the enemy explosion effect,\nwhich comes from the following sources:".to_string();
            for s in &g.explode_sources {
                let name = match s {
                    ExplodeSource::Item(id) => item_name(*id)?,
                    ExplodeSource::Node(id) => format!("{}{}", cc("NORMAL"), node_name(*id)?),
                };
                label += &format!("\n\t{name}");
            }
            label += "^7\nYou cannot delete this group, but it will disappear if you lose the above sources.";
            return Ok(label);
        }
        let gem = g
            .gem_list
            .first()
            .ok_or("attempt to index a nil value (activeGem)")?;
        let source_name = if let Some(id) = g.source_item {
            format!("'{}", item_name(id)?)
        } else if let Some(id) = g.source_node {
            format!("'{}{}", cc("NORMAL"), node_name(id)?)
        } else {
            format!("'{}?", cc("NORMAL"))
        } + "^7'";
        let skill = gem
            .effect()
            .map_or_else(|| gem.name_spec.clone(), |e| e.name.clone());
        let undo = if g.source_node.is_some() {
            "un-allocate the node."
        } else {
            "un-equip the item."
        };
        let mut label = format!(
            "^7This is a special group created for the '{}{skill}^7' skill,\nwhich is being provided by {source_name}.\nYou cannot delete this group, but it will disappear if you {undo}",
            gem.color
        );
        if !g.no_supports && g.source_node.is_none() {
            label += &format!(
                "\n\nYou cannot add support gems to this group, but support gems in\nany other group socketed into {source_name}will automatically apply to the skill."
            );
        }
        Ok(label)
    }

    /// `control` of one of the controls; without a group shown their
    /// handlers fail after the control changed
    pub fn group_detail_control(&mut self, req: &J) -> Result<J> {
        let path = req["path"].as_str().unwrap_or("");
        let text = req["text"].as_str();
        let state = req["state"].as_bool();
        let sel = req["sel"].as_f64();
        let data = &self.data.game.skills;
        let detail = &mut self.detail;
        let tab = self.build.skills.as_mut().ok_or("no skills tab")?;
        let imbued = &mut tab.imbued_support_by_slot;
        let g = find_group(
            &mut tab.skill_sets,
            tab.active_skill_set_id,
            &mut self.kept_groups,
            self.display_group,
        )
        .ok_or_else(no_group);
        match (path, text, state, sel) {
            ("skills.groupLabel", Some(t), _, _) => {
                detail.label = t.to_string();
                let g = g?;
                g.label = Some(t.to_string());
                process_socket_group(g, data);
            }
            ("skills.groupEnabled", _, Some(s), _) => {
                detail.enabled = s;
                g?.enabled = s;
            }
            ("skills.includeInFullDPS", _, Some(s), _) => {
                detail.full_dps = s;
                g?.include_in_full_dps = Some(s);
            }
            ("skills.groupCount", Some(t), _, _) => {
                detail.count = t.to_string();
                g?.group_count = Some(engine::pat::to_number(t).unwrap_or(1.0));
            }
            ("skills.groupSlot", _, _, Some(sel)) => {
                // `SetSel`: clamped, only a change calls it
                let sel = sel.clamp(1.0, SLOTS.len() as f64) as usize;
                if sel == detail.slot_sel {
                    return Ok(json!([]));
                }
                detail.slot_sel = sel;
                let new = SLOTS[sel - 1].1.map(String::from);
                let g = g?;
                let old = std::mem::replace(&mut g.slot, new.clone());
                // The imbued support moves with the group, if the new slot
                // has none
                if g.imbued_support.is_some()
                    && let Some(old) = old
                    && let Some(support) = imbued.get(&old).cloned()
                {
                    match new {
                        Some(new) if !imbued.contains_key(&new) => {
                            imbued.insert(new, support);
                        }
                        _ => g.imbued_support = None,
                    }
                    imbued.remove(&old);
                }
            }
            _ => return Err(format!("{NOT_PORTED}: control {path}")),
        }
        // `AddUndoState()`, a calculation
        self.ui.unsaved = true;
        self.rebuild()?;
        Ok(json!([]))
    }

    /// `controlTooltip` of the slot drop-down: what it is for, or the
    /// entry's equipped item (indexing a missing entry fails upstream)
    pub fn group_slot_tooltip(&mut self, index: Option<f64>) -> Result<J> {
        let mut tip = Tooltip::default();
        let row = index
            .filter(|i| *i >= 1.0 && i.fract() == 0.0)
            .and_then(|i| SLOTS.get(i as usize - 1));
        match row {
            None if index != Some(1.0) => {
                return Err(format!(
                    "{}attempt to index a nil value",
                    super::UPSTREAM_ERROR
                ));
            }
            Some((_, None)) | None => {
                tip.add_line(16.0, "Select the item in which this skill is socketed.");
                tip.add_line(
                    16.0,
                    "This will allow the skill to benefit from modifiers on the item that affect socketed gems.",
                );
            }
            Some((_, Some(slot_name))) => {
                self.update_sockets();
                let tab = &self.build.items;
                let slot = tab.ordered_slots.iter().find(|s| s.slot_name == *slot_name);
                let item = slot.and_then(|s| tab.item(s.sel_item_id)).cloned();
                match (item, slot.cloned()) {
                    (Some(item), Some(slot)) => {
                        self.add_item_tooltip(&mut tip, &item, Some(&slot))?
                    }
                    _ => tip.add_line(16.0, "No item is equipped in this slot."),
                }
            }
        }
        Ok(tip.json())
    }
}
