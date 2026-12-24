//! Enchanting an item, as `ItemsTab:EnchantDisplayItem` does
//! (`Classes/ItemsTab.lua`): the enchantment sources of
//! `data.enchantmentSource` (`Modules/Data.lua`) and an enchantment
//! line put in an enchantment slot.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use crate::item::{Item, ModLine};
use lua::ljtab::LjMap;

/// `data.enchantmentSource`: name and label
pub const ENCHANTMENT_SOURCES: [(&str, &str); 10] = [
    ("ENKINDLING", "Enkindling Orb"),
    ("INSTILLING", "Instilling Orb"),
    ("RUNESMITH", "Runecraft Bench"),
    ("HEIST", "Heist"),
    ("HARVEST", "Harvest"),
    ("DEDICATION", "Dedication to the Goddess"),
    ("ENDGAME", "Eternal Labyrinth"),
    ("MERCILESS", "Merciless Labyrinth"),
    ("CRUEL", "Cruel Labyrinth"),
    ("NORMAL", "Normal Labyrinth"),
];

fn crafted(line: &str) -> ModLine {
    let mut m = ModLine {
        line: line.to_string(),
        ..ModLine::default()
    };
    m.flags.crafted = true;
    m
}

impl Item {
    /// `t_insert(item.enchantModLines, slot, line)`: past the list's end the
    /// line is lost to `ipairs`, but `#enchantModLines` may count to it,
    /// which depends on LuaJIT's table layout
    pub fn insert_enchant_line(&mut self, slot: usize, line: ModLine) {
        let lines = &mut self.enchant_mod_lines;
        let n = lines.len();
        if slot <= n + 1 {
            lines.insert(slot.max(1) - 1, line);
            return;
        }
        let mut table = LjMap::default();
        for i in (1..=n).chain([slot]) {
            table.insert(i as u32, ());
        }
        self.lost_enchant_lines = table.border() as usize - n;
    }
}

/// The enchantment lines of `enchantItem`: `line` (two lines when
/// joined by "/") put in `slot` (1-based), or the slot's line removed, or
/// all of them of an item with a single enchantment (it can span several
/// lines); the item is to be built and parsed again after
pub fn enchant(
    item: &mut Item,
    slot: usize,
    line: Option<&str>,
    remove: bool,
) -> Result<(), String> {
    let lines = &mut item.enchant_mod_lines;
    if remove {
        if !item.can_have_two_enchants {
            lines.clear();
        // `t_remove(t, pos)` removes nothing past the list's end
        } else if slot >= 1 && slot <= lines.len() {
            lines.remove(slot - 1);
        }
        return Ok(());
    }
    let Some(line) = line else { return Ok(()) };
    if let Some(c) = crate::pat::captures(line, "([^/]+)/([^/]+)") {
        *lines = vec![crafted(&c[0]), crafted(&c[1])];
        return Ok(());
    }
    if !item.can_have_two_enchants && lines.len() > 1 {
        lines.truncate(1);
    }
    if lines.len() >= slot {
        lines.remove(slot - 1);
    }
    item.insert_enchant_line(slot, crafted(line));
    Ok(())
}
