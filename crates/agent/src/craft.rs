//! `craft`: changes an item of the build as the item editor does. The
//! crafting runs on a copy of the session with the editor's own commands
//! (`setDisplayItem`, its buttons and popups), so an item or a popup the
//! user has open in the UI's editor stays as it is; the crafted item then
//! replaces the build's (`editItem`), as the editor's Save does.

use crate::text::{LINE_CAP, NAME_CAP, clean};
use crate::write::{check_slot, slot_item};
use crate::{R, cmd, opt_str, opt_u64};
use engine::item::Item;
use engine::tree::{Node, PassiveTree};
use serde_json::{Value as J, json};
use session::Dispatcher;

/// The fields `craft` takes
pub(crate) const FIELDS: &[&str] = &["slot", "item", "anoint", "source", "mod", "index"];

/// The item a craft changes
pub(crate) struct Target {
    pub id: f64,
    pub slot: Option<String>,
    pub base: String,
}

impl Target {
    /// `Amulet: Onyx Amulet`, or the base of an item named by its id
    pub fn label(&self) -> String {
        match &self.slot {
            Some(s) => format!("{s}: {}", self.base),
            None => self.base.clone(),
        }
    }
}

/// `craft`: the change's label and what it did
pub(crate) fn craft(s: &mut Dispatcher, c: &J) -> R<(String, J)> {
    let index = opt_u64(c, "index")?.map(|i| i as usize);
    match (c.get("anoint"), opt_str(c, "source")?, c.get("mod")) {
        (Some(anoint), None, None) => {
            let target = target(s, c)?;
            set_anoint(s, &target, anoint, index)
        }
        (None, Some(source), Some(m)) => {
            let target = target(s, c)?;
            crate::craft_mods::set_mod(s, &target, source, m, index)
        }
        _ => Err(format!(
            "craft takes anoint (a notable, or null to remove the anoint), or source and mod; the sources: {}",
            crate::craft_mods::sources()
        )),
    }
}

/// The item a craft names, by its slot or its id
pub(crate) fn target(s: &mut Dispatcher, c: &J) -> R<Target> {
    let slot = opt_str(c, "slot")?.map(String::from);
    let id = match (&slot, opt_u64(c, "item")?) {
        (Some(slot), None) => {
            check_slot(s, slot)?;
            slot_item(s, slot)?.ok_or_else(|| format!("{slot} is empty"))?
        }
        (None, Some(id)) => id as f64,
        _ => {
            return Err(
                "craft takes the item's slot (`slot`) or its id as `items` gives it (`item`)"
                    .into(),
            );
        }
    };
    let item = item_of(s, id)?;
    let base = item.base_name.as_deref().unwrap_or("an item");
    let base = clean(base, NAME_CAP, false);
    Ok(Target { id, slot, base })
}

pub(crate) fn item_of<'s>(s: &'s Dispatcher, id: f64) -> R<&'s Item> {
    s.typed_build()
        .and_then(|b| b.items.item(id))
        .filter(|_| id > 0.0)
        .ok_or_else(|| format!("no item {id}; `items` lists them"))
}

/// A copy of the session with an item of the build in its editor and no
/// popup open
pub(crate) fn editor<'d>(s: &Dispatcher<'d>, id: f64) -> R<Dispatcher<'d>> {
    let mut e = s.clone();
    while cmd(&mut e, json!({ "cmd": "state" }))?["popups"]
        .as_array()
        .is_some_and(|p| !p.is_empty())
    {
        cmd(&mut e, json!({ "cmd": "closePopup" }))?;
    }
    cmd(&mut e, json!({ "cmd": "setDisplayItem", "id": id }))?;
    Ok(e)
}

/// The item as an editor of its own makes it: `f` runs the editor's
/// commands, and gives the item's text where it isn't the editor's item
pub(crate) fn edit<'d>(
    s: &mut Dispatcher<'d>,
    id: f64,
    f: impl FnOnce(&mut Dispatcher<'d>) -> R<Option<String>>,
) -> R<()> {
    let mut e = editor(s, id)?;
    let text = match f(&mut e)? {
        Some(text) => text,
        None => e
            .editor_item()
            .ok_or("the editor lost the item")?
            .build_raw(),
    };
    cmd(s, json!({ "cmd": "editItem", "id": id, "text": text }))?;
    Ok(())
}

/// The notables an anoint can allocate, in the order of the popup's list
pub(crate) fn anointable(tree: &PassiveTree) -> Vec<&Node> {
    let mut list: Vec<&Node> = tree.nodes.iter().filter(|n| !n.recipe.is_empty()).collect();
    list.sort_by(|a, b| a.dn.cmp(&b.dn).then(a.id.cmp(&b.id)));
    list
}

/// `Name #id`, as answers name a node
pub(crate) fn notable_label(n: &Node) -> String {
    format!("{} #{}", clean(&n.dn, NAME_CAP, false), n.id)
}

/// A notable a request names: its id, `#id`, `Name #id` or its name
fn notable<'t>(tree: &'t PassiveTree, r: &J) -> R<&'t Node> {
    let list = anointable(tree);
    let id = match r {
        J::Number(n) => Some(n.as_u64().ok_or("a node's id is a whole number")?),
        J::String(s) => s
            .rsplit_once('#')
            .and_then(|(_, id)| id.trim().parse::<u64>().ok()),
        _ => return Err("anoint is a notable's name or id, or null to remove the anoint".into()),
    };
    let found = match id {
        Some(id) => list.iter().find(|n| u64::from(n.id) == id),
        None => {
            let name = r.as_str().unwrap_or_default().trim();
            list.iter().find(|n| n.dn.eq_ignore_ascii_case(name))
        }
    };
    found.copied().ok_or_else(|| {
        format!(
            "no notable {} can be anointed; `search` with kind `anoints` finds them",
            clean(&r.to_string(), NAME_CAP, false)
        )
    })
}

/// The notable an enchantment line allocates (or grows, on a Putrid
/// Seed), if it is an anoint: its name as the game has it, so the item's
/// own text is never quoted
pub(crate) fn anointed<'t>(tree: &'t PassiveTree, line: &str) -> Option<&'t Node> {
    let name = line
        .strip_prefix("Allocates ")
        .or_else(|| line.strip_prefix("1 Added Passive Skill is "))?;
    anointable(tree)
        .into_iter()
        .find(|n| n.dn.eq_ignore_ascii_case(name.trim()))
}

/// Anoints the item with a notable, or removes its anoint. Without an
/// index the anoint replaces the one of an item that takes one, and on an
/// item that takes several is added beside those it has.
fn set_anoint(s: &mut Dispatcher, t: &Target, want: &J, index: Option<usize>) -> R<(String, J)> {
    let tree = s.typed_build().ok_or("no build is open")?.spec.tree;
    let item = item_of(s, t.id)?;
    let slots = item.anoint_slots();
    let name = t.label();
    if slots == 0 {
        return Err(format!("{name} can't be anointed"));
    }
    let lines: Vec<&str> = item
        .enchant_mod_lines
        .iter()
        .map(|l| l.line.as_str())
        .collect();
    let node = if want.is_null() {
        None
    } else {
        let node = notable(tree, want)?;
        if let Some(i) = lines
            .iter()
            .position(|l| anointed(tree, l).is_some_and(|n| n.dn == node.dn))
        {
            return Ok((
                format!("{} is anointed on {name}", clean(&node.dn, NAME_CAP, false)),
                json!({ "item": t.id as u64, "slot": t.slot, "index": i + 1, "already": true }),
            ));
        }
        Some(node)
    };
    let has = lines.len();
    let index = match index {
        Some(i) => i,
        None if slots == 1 || has <= 1 && node.is_none() => 1,
        None if has < slots && node.is_some() => has + 1,
        None => {
            return Err(format!(
                "{name} has {has} anoints; name the one to change by `index`, 1 to {has}"
            ));
        }
    };
    if index == 0 || index > slots {
        return Err(format!(
            "{name} takes {slots} anoint{}; index is 1 to {slots}",
            if slots == 1 { "" } else { "s" }
        ));
    }
    let now = lines.get(index - 1).map(|l| {
        anointed(tree, l).map_or("an enchantment".to_string(), |n| {
            clean(&n.dn, NAME_CAP, false)
        })
    });
    if node.is_none() && now.is_none() {
        return Ok((
            format!("no anoint {index} on {name}"),
            json!({ "item": t.id as u64, "slot": t.slot, "already": true }),
        ));
    }
    if index > has + 1 {
        return Err(format!(
            "{name} has {has} anoint{}; index {} adds one",
            if has == 1 { "" } else { "s" },
            has + 1
        ));
    }
    let row = node.map(|n| {
        let list = anointable(tree);
        list.iter().position(|x| x.id == n.id).unwrap_or(0) + 1
    });
    edit(s, t.id, |e| {
        let button = match index {
            1 => "items.displayItemAnoint".to_string(),
            i => format!("items.displayItemAnoint{i}"),
        };
        cmd(
            e,
            json!({ "cmd": "control", "path": button, "click": true }),
        )?;
        if let Some(row) = row {
            cmd(
                e,
                json!({ "cmd": "control", "path": "popup.notableDB", "sel": row }),
            )?;
        }
        cmd(e, json!({ "cmd": "popupButton", "name": "save" })).map(|_| None)
    })?;
    // The popup's list is by name as this module's; the item says which
    // notable it took
    let done = item_of(s, t.id)?
        .enchant_mod_lines
        .get(index - 1)
        .and_then(|l| anointed(tree, &l.line));
    if let Some(n) = node
        && done.is_none_or(|d| d.dn != n.dn)
    {
        return Err(format!("{} could not be anointed", notable_label(n)));
    }
    let was = now.map_or(String::new(), |w| format!(" (was {w})"));
    let label = match node {
        Some(n) => format!("anoint {} on {name}{was}", clean(&n.dn, NAME_CAP, false)),
        None => format!("remove anoint of {name}{was}"),
    };
    Ok((
        clean(&label, LINE_CAP, false),
        json!({
            "item": t.id as u64,
            "slot": t.slot,
            "base": t.base,
            "index": index,
            "anoint": node.map(notable_label),
        }),
    ))
}
