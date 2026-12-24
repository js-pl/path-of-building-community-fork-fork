//! What the item editor can craft on its item, as one list: the mods of the
//! Add Modifier, Add Implicit, Corrupt and Enchant popups and the affixes of
//! a crafted item, each with the item the popup's button makes of it. The
//! agent API lists, applies and ranks crafts with it.

use super::item_popups::ItemPopup;
use super::{Result, TypedSession};
use engine::item::{AffixSlot, Item};
use engine::item_craft::AffixTable;
use engine::item_data::Affix;
use engine::item_tools::Range;
use std::sync::Arc;

/// The first of `INFLUENCES` that is eldritch; the six before exclude them
const ELDRITCH: usize = 6;

/// A craft of the display item
#[derive(Clone, Debug)]
pub struct Craft {
    /// Where it comes from: `bench`, `essence`, `prefix`, `exarch`, ...
    pub source: &'static str,
    /// The mod's id (the bench's its number); an enchantment's text
    pub id: String,
    pub lines: Vec<String>,
    /// `Prefix` or `Suffix`
    pub affix: Option<String>,
    pub group: Option<String>,
    pub level: Option<f64>,
    /// An enchantment's skill, and whether the build uses it
    pub skill: Option<String>,
    pub used: bool,
    pub(super) make: Make,
}

/// How a craft makes its item
#[derive(Clone, Debug)]
pub(super) enum Make {
    /// Add Modifier; crafted on the bench or not
    Modifier(Arc<Affix>, bool),
    /// Add Implicit of a source; the influence it needs
    Implicit(Arc<Affix>, &'static str, Option<usize>),
    Corrupt(Arc<Affix>),
    Enchant(String),
    /// An affix of a crafted item, in a slot
    Affix(AffixTable, usize),
}

impl Craft {
    pub(super) fn of(source: &'static str, m: &Affix, make: Make) -> Craft {
        Craft {
            source,
            id: m.id.clone(),
            lines: m.lines.clone(),
            affix: m
                .typ
                .clone()
                .filter(|t| matches!(t.as_str(), "Prefix" | "Suffix")),
            group: m.group.clone(),
            level: m.level,
            skill: None,
            used: true,
            make,
        }
    }
}

impl<'d> TypedSession<'d> {
    /// Every craft the editor offers its item. The affixes of a crafted item
    /// are those for its first free prefix and suffix, or for the
    /// `index`-th ones.
    pub fn crafts(&mut self, index: Option<usize>) -> Result<Vec<Craft>> {
        let item = self.display_item.as_ref().ok_or("no item in the editor")?;
        let typ = item.typ.clone().unwrap_or_default();
        let armour = ["Helmet", "Body Armour", "Gloves", "Boots"].contains(&typ.as_str());
        let plain = ["NORMAL", "MAGIC", "RARE"].contains(&item.rarity.as_str());
        let implicits = !item.implicits_cannot_be_changed;
        // As the editor shows its buttons
        let modifiers = item.rarity == "MAGIC"
            || item.rarity == "RARE"
            || item
                .rare_like_unique
                .as_ref()
                .and_then(|r| self.data.game.items.rare_like_uniques.get(r))
                .is_some_and(|r| r.supports_custom_modifiers);
        let corruptible = item.corruptible;
        let crafted = item.crafted;
        let influenced = item.influences[..ELDRITCH].iter().any(|i| *i);
        let enchantable = self.has_enchantments(item);
        let mut out = Vec::new();
        if modifiers {
            out.extend(self.modifier_crafts()?);
        }
        if crafted {
            out.extend(self.affix_crafts(index)?);
        }
        if armour && plain && implicits && !influenced {
            for (i, source) in [(ELDRITCH, "exarch"), (ELDRITCH + 1, "eater")] {
                out.extend(self.eldritch_crafts(i, source)?);
            }
        }
        if corruptible && implicits {
            let popups = self.editor.popups.len();
            self.corrupt_display_item()?;
            let popup = self.editor.popups.remove(0);
            debug_assert_eq!(popups, self.editor.popups.len());
            if let ItemPopup::Corrupt(p) = popup {
                out.extend(p.crafts());
            }
        }
        if enchantable {
            self.enchant_display_item(1)?;
            if let ItemPopup::Enchant(p) = self.editor.popups.remove(0) {
                out.extend(self.enchant_crafts(&p)?);
            }
        }
        Ok(out)
    }

    /// The display item with a craft, as the popup's button makes it
    pub fn crafted(&self, c: &Craft) -> Result<Item> {
        match &c.make {
            Make::Modifier(m, bench) => self.item_with_modifier(m, *bench),
            Make::Implicit(m, source, influence) => {
                let item = self.with_influence(*influence)?;
                self.item_with_implicit(&item, m, source)
            }
            Make::Corrupt(m) => self.item_corrupted_with(m),
            Make::Enchant(line) => self.item_enchanted(line),
            Make::Affix(table, index) => {
                let mut item = self.display_item.clone().ok_or("no item in the editor")?;
                let slot = item
                    .affix_slots_mut(*table)
                    .get_mut(index - 1)
                    .ok_or("no such affix slot")?;
                *slot = AffixSlot {
                    mod_id: c.id.clone(),
                    range: Some(Range::One(0.5)),
                    fractured: false,
                };
                item.craft(&self.data.item_context())?;
                Ok(item)
            }
        }
    }

    /// The display item with an eldritch influence it lacks
    pub(super) fn with_influence(&self, influence: Option<usize>) -> Result<Item> {
        let display = self.display_item.as_ref().ok_or("no item in the editor")?;
        let mut item = Item::new(&self.data.item_context(), &display.build_raw(), None, false)?;
        item.id = display.id;
        if let Some(i) = influence {
            item.influences[i] = true;
            self.build_and_parse_raw(&mut item)?;
        }
        Ok(item)
    }

    /// The affixes a crafted item's slots can take: its first free prefix
    /// and suffix, or the `index`-th ones
    fn affix_crafts(&self, index: Option<usize>) -> Result<Vec<Craft>> {
        let item = self.display_item.as_ref().ok_or("no item in the editor")?;
        let mut out = Vec::new();
        let Some(affixes) = &item.affixes else {
            return Ok(out);
        };
        for (table, typ, source) in [
            (AffixTable::Prefixes, "Prefix", "prefix"),
            (AffixTable::Suffixes, "Suffix", "suffix"),
        ] {
            let limit = item.affix_table_limit(table) as usize;
            let slots = item.affix_slots(table);
            let at = match index {
                Some(i) => Some(i).filter(|i| (1..=limit.min(slots.len())).contains(i)),
                None => slots
                    .iter()
                    .take(limit)
                    .position(|s| s.mod_id == "None")
                    .map(|i| i + 1),
            };
            let Some(at) = at else { continue };
            let (list, _) = item.affix_options(&self.data.game.items, Some(typ), table, at)?;
            for id in list.iter().flatten().flat_map(|s| &s.mod_list) {
                if let Some(m) = affixes.get(id) {
                    out.push(Craft::of(source, m, Make::Affix(table, at)));
                }
            }
        }
        Ok(out)
    }
}
