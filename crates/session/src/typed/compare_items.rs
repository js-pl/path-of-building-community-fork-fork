//! The Compare tab's items (`CompareTab:DrawItems`): both builds' items
//! slot by slot with their lines and how those differ, the tooltips of an
//! item and of equipping the other build's, and copying it
//! (`compareItems`, `compareItemTooltip`, `compareEquipTooltip`,
//! `compareCopyItem` of `oracle/api.lua`). Of `Classes/TradeHelpers.lua`:
//! `getSlotDiffLabel`, `buildModMap`, `modLineTemplate`, `modLineValue`.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::tooltip::{Outputs, Tooltip, cc, color};
use super::{Result, TypedSession, num};
use engine::calc_override::Override;
use engine::calculator::MiscCalculator;
use engine::item::{Fields, Item, ModLine};
use engine::mods::ModValue;
use engine::sf;
use serde_json::{Map, Value as J, json};
use std::collections::{BTreeMap, BTreeSet};

/// The slots compared; "Ring 3" is before "Ring 1" when either build has it
const SLOTS: [&str; 17] = [
    "Weapon 1",
    "Weapon 2",
    "Weapon 1 Swap",
    "Weapon 2 Swap",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Amulet",
    "Ring 1",
    "Ring 2",
    "Belt",
    "Flask 1",
    "Flask 2",
    "Flask 3",
    "Flask 4",
    "Flask 5",
];

/// The slots whose items can have abyssal sockets
const ABYSSAL: [&str; 9] = [
    "Weapon 1",
    "Weapon 2",
    "Weapon 1 Swap",
    "Weapon 2 Swap",
    "Helmet",
    "Body Armour",
    "Gloves",
    "Boots",
    "Belt",
];

/// A mod line by its text with `#` for the numbers: its text and value
type ModMap = BTreeMap<String, (String, Option<f64>)>;

fn template(line: &str) -> String {
    engine::pat::gsub(line, "%-?[%d]+%.?[%d]*", "#")
}

/// `modLineValue`: a line's first number, or the middle of `# to #`
fn line_value(line: &str) -> Option<f64> {
    const RANGE: &str = "(%-?%d+%.?%d*) to (%-?%d+%.?%d*)";
    if let Some(c) = engine::pat::captures(line, RANGE)
        && let [low, high] = &c[..]
    {
        let n = |s: &str| engine::pat::to_number(s);
        return Some((n(low)? + n(high)?) / 2.0);
    }
    engine::pat::capture(line, "%-?[%d]+%.?[%d]*").and_then(|s| engine::pat::to_number(&s))
}

/// `getSlotDiffLabel`
fn diff_label(p: Option<&Item>, c: Option<&Item>) -> String {
    match (p, c) {
        (None, None) => "^8(both empty)".into(),
        (Some(a), Some(b)) if a.name == b.name => format!("{}(match)", cc("POSITIVE")),
        (None, _) => format!("{}(missing)", cc("NEGATIVE")),
        (_, None) => format!("{}(extra)", cc("TIP")),
        _ => format!("{}(different)", cc("WARNING")),
    }
}

fn mod_lines(item: &Item) -> [&[ModLine]; 5] {
    [
        &item.enchant_mod_lines,
        &item.scourge_mod_lines,
        &item.implicit_mod_lines,
        &item.explicit_mod_lines,
        &item.crucible_mod_lines,
    ]
}

/// The stats of a weapon, armour or flask
fn base_lines(item: &Item) -> Vec<String> {
    let mut out = Vec::new();
    let Some(base) = &item.base else { return out };
    let magic = cc("MAGIC");
    let get = |f: &Fields, k: &str| f.get(k).and_then(ModValue::as_number);
    let line = |label: &str, fmt: &str, v: f64| sf!(&format!("^x7F7F7F{label}: {magic}{fmt}"), v);
    if base.weapon.is_some() {
        if let Some(w) = item.weapon_data.as_ref().and_then(|w| w.get(&1)) {
            for (k, label, fmt) in [
                ("PhysicalDPS", "Phys DPS", "%.1f"),
                ("ElementalDPS", "Ele DPS", "%.1f"),
                ("ChaosDPS", "Chaos DPS", "%.1f"),
                ("TotalDPS", "Total DPS", "%.1f"),
                ("CritChance", "Crit", "%.2f%%"),
                ("AttackRate", "APS", "%.2f"),
            ] {
                if let Some(v) = get(w, k) {
                    out.push(line(label, fmt, v));
                }
            }
        }
    } else if base.armour.is_some() {
        if let Some(a) = &item.armour_data {
            for (k, label, fmt) in [
                ("Armour", "Armour", "%d"),
                ("Evasion", "Evasion", "%d"),
                ("EnergyShield", "ES", "%d"),
                ("Ward", "Ward", "%d"),
                ("BlockChance", "Block", "%d%%"),
            ] {
                if let Some(v) = get(a, k).filter(|v| *v > 0.0) {
                    out.push(line(label, fmt, v));
                }
            }
        }
    } else if base.flask.is_some()
        && let Some(f) = &item.flask_data
    {
        let duration = get(f, "duration");
        let (life, mana) = (get(f, "lifeTotal"), get(f, "manaTotal"));
        for (v, label) in [(life, "Life"), (mana, "Mana")] {
            if let Some(v) = v {
                out.push(sf!(
                    &format!("^x7F7F7F{label}: {magic}%d ^x7F7F7F(%.1fs)"),
                    v,
                    duration.unwrap_or(0.0)
                ));
            }
        }
        if let (None, None, Some(d)) = (life, mana, duration) {
            out.push(line("Duration", "%.2fs", d));
        }
        if let (Some(used), Some(max)) = (get(f, "chargesUsed"), get(f, "chargesMax")) {
            out.push(sf!(&format!("^x7F7F7FCharges: {magic}%d/%d"), used, max));
        }
        for ml in &item.buff_mod_lines {
            let color = if ml.extra.is_some() {
                cc("UNSUPPORTED")
            } else {
                magic
            };
            out.push(format!("{color}{}", ml.line));
        }
    }
    let typed = base.weapon.is_some() || base.armour.is_some() || base.flask.is_some();
    if let Some(q) = item.quality.filter(|q| *q > 0.0 && !typed) {
        out.push(line("Quality", "+%d%%", q));
    }
    out
}

/// One slot compared
pub(super) struct Row<'a> {
    pub label: String,
    pub slot: String,
    node: Option<u32>,
    pub p: Option<&'a Item>,
    pub c: Option<&'a Item>,
    /// Whether each side's tree has the jewel's socket allocated
    pub alloc: [bool; 2],
    missing: bool,
}

impl TypedSession<'_> {
    /// The item in a slot
    pub(super) fn slot_item(&self, slot: &str) -> Option<&Item> {
        let tab = &self.build.items;
        let s = tab.ordered_slots.iter().find(|s| s.slot_name == slot)?;
        tab.item(s.sel_item_id)
    }

    fn slot_name_shown(&self, name: &str) -> bool {
        let ring3 = self.sidebar().is_ok_and(|s| s.additional_ring_slot);
        let slots = &self.build.items.ordered_slots;
        let i = slots.iter().position(|s| s.slot_name == name);
        i.is_some_and(|i| self.slot_shown(i, ring3))
    }

    /// The slots compared but the jewel sockets: `DrawItems`' `baseSlots`,
    /// with the abyssal sockets of either build, or of both
    pub(super) fn compare_slots(&self, both: bool) -> Result<Vec<String>> {
        let entry = self.compare_entry()?;
        let ring3 = self.sidebar()?.additional_ring_slot || entry.sidebar()?.additional_ring_slot;
        let mut slots: Vec<String> = SLOTS.iter().map(|s| s.to_string()).collect();
        if ring3 {
            slots.insert(9, "Ring 3".into());
        }
        for parent in ABYSSAL {
            for i in 1..=6 {
                let name = format!("{parent} Abyssal Socket {i}");
                let (p, c) = (self.slot_name_shown(&name), entry.slot_name_shown(&name));
                if if both { p && c } else { p || c } {
                    slots.push(name);
                }
            }
        }
        Ok(slots)
    }

    /// `GetJewelComparisonSlots`: the sockets with a jewel in either build
    pub(super) fn compare_jewels<'a>(&'a self, entry: &'a Self) -> Vec<Row<'a>> {
        let (ps, cs) = (&self.build.spec, &entry.build.spec);
        let jewels = ps.jewels.iter().chain(cs.jewels.iter());
        let ids: BTreeSet<u32> = jewels.filter(|(_, i)| **i > 0.0).map(|(n, _)| n).collect();
        let mut rows = Vec::new();
        for id in ids {
            let item = |s: &'a Self| {
                let i = s.build.spec.jewels.get(id)?;
                s.build.items.item(*i)
            };
            let (p, c) = (item(self), item(entry));
            if p.is_none() && c.is_none() {
                continue;
            }
            let slot = format!("Jewel {id}");
            let label = self
                .socket_slot(id)
                .map(|s| self.slot_label(s))
                .or_else(|| entry.socket_slot(id).map(|s| entry.slot_label(s)));
            rows.push(Row {
                label: label.unwrap_or_else(|| slot.clone()),
                slot,
                node: Some(id),
                p,
                c,
                alloc: [ps.alloc_nodes.contains(id), cs.alloc_nodes.contains(id)],
                missing: false,
            });
        }
        rows
    }

    fn mod_map(&self, item: Option<&Item>) -> Result<ModMap> {
        let mut map = ModMap::new();
        let Some(item) = item else { return Ok(map) };
        for ml in mod_lines(item).into_iter().flatten() {
            if item.check_mod_line_variant(ml) && self.format_mod_line(ml)?.is_some() {
                map.insert(template(&ml.line), (ml.line.clone(), line_value(&ml.line)));
            }
        }
        Ok(map)
    }

    /// `DrawItemExpanded`: an item's lines, marked where the other's
    /// differ
    fn compare_item_lines(&self, item: &Item, other: &ModMap) -> Result<Vec<String>> {
        let mut out = base_lines(item);
        let (better, worse) = (cc("POSITIVE"), cc("NEGATIVE"));
        for ml in mod_lines(item).into_iter().flatten() {
            if !item.check_mod_line_variant(ml) {
                continue;
            }
            let Some(text) = self.format_mod_line(ml)? else {
                continue;
            };
            out.push(match other.get(&template(&ml.line)) {
                None => format!("{better}+ {text}"),
                Some((line, _)) if *line == ml.line => text,
                Some((_, value)) => match (line_value(&ml.line), value) {
                    (Some(a), Some(b)) if a > *b => format!("{better}> {text}"),
                    (Some(a), Some(b)) if a < *b => format!("{worse}< {text}"),
                    _ => text,
                },
            });
        }
        for (set, text) in [
            (item.corrupted, "Corrupted"),
            (item.split, "Split"),
            (item.mirrored, "Mirrored"),
        ] {
            if set {
                out.push(format!("{worse}{text}"));
            }
        }
        Ok(out)
    }

    /// `compareItems`: the slots compared with each build's item: its name
    /// as drawn and its lines
    pub fn compare_items(&mut self) -> Result<J> {
        self.compare_update_sockets()?;
        let entry = self.compare_entry()?;
        let has_ring3 = self.sidebar()?.additional_ring_slot;
        let mut rows: Vec<Row> = self
            .compare_slots(false)?
            .into_iter()
            .map(|slot| Row {
                label: slot.clone(),
                p: self.slot_item(&slot),
                c: entry.slot_item(&slot),
                node: None,
                alloc: [true; 2],
                missing: slot == "Ring 3" && !has_ring3,
                slot,
            })
            .collect();
        rows.extend(self.compare_jewels(entry));
        let mut out = Vec::new();
        for r in rows {
            let maps = [self.mod_map(r.p)?, entry.mod_map(r.c)?];
            let mut o = Map::new();
            o.insert("label".into(), json!(r.label));
            o.insert("slot".into(), json!(r.slot));
            if let Some(n) = r.node {
                o.insert("node".into(), num(n as f64));
            }
            if r.missing && r.c.is_some() {
                o.insert("missing".into(), json!(true));
            }
            o.insert("diff".into(), json!(diff_label(r.p, r.c)));
            for (k, side, item, other, alloc) in [
                ("p", &*self, r.p, &maps[1], r.alloc[0]),
                ("c", entry, r.c, &maps[0], r.alloc[1]),
            ] {
                let Some(item) = item else { continue };
                let mut d = Map::new();
                let rarity = color(&item.rarity).unwrap_or("^7");
                d.insert("name".into(), json!(format!("{rarity}{}", item.name)));
                if !alloc {
                    d.insert("unallocated".into(), json!(true));
                }
                let lines = side.compare_item_lines(item, other)?;
                d.insert("lines".into(), json!(lines));
                o.insert(k.into(), J::Object(d));
            }
            out.push(J::Object(o));
        }
        Ok(json!({ "slots": out }))
    }

    /// `ItemsTab:UpdateSockets()` of both builds
    pub(super) fn compare_update_sockets(&mut self) -> Result<()> {
        self.compare_entry_mut()?.update_sockets();
        self.update_sockets();
        Ok(())
    }

    /// `compareItemTooltip`: an item's tooltip in its own build
    /// (`compare`: in the one compared with)
    pub fn compare_item_tooltip(&mut self, slot: &str, compare: bool) -> Result<J> {
        self.compare_update_sockets()?;
        let entry = self.compare_entry()?;
        let side = if compare { entry } else { self };
        let item = side
            .slot_item(slot)
            .ok_or_else(|| format!("no item in {slot}"))?;
        let mut tip = Tooltip::default();
        side.add_item_tooltip(&mut tip, item, None)?;
        Ok(tip.json())
    }

    /// The other build's item in a slot, as copying it makes it
    pub(super) fn compared_item(&self, slot: &str) -> Result<Item> {
        let item = self.compare_entry()?.slot_item(slot);
        self.compared_copy(item.ok_or_else(|| format!("no item in {slot}"))?)
    }

    /// `compareEquipTooltip`: what equipping the other build's item in the
    /// slot gives
    pub fn compare_equip_tooltip(&mut self, slot: &str) -> Result<J> {
        self.compare_update_sockets()?;
        let new = self.compared_item(slot)?;
        let tab = &self.build.items;
        let own = tab.ordered_slots.iter().find(|s| s.slot_name == slot);
        let mut ovr = Override {
            rep_item: Some((slot.to_string(), Some(new))),
            ..Override::default()
        };
        // A jewel socket not allocated is, with the jewel
        let spec = &self.build.spec;
        if let Some(node) = own.and_then(|s| s.node_id)
            && !spec.alloc_nodes.contains(node)
            && let Some(i) = spec.nodes.iter().position(|n| n.id == node)
        {
            ovr = ovr.add_node(i);
        }
        let label = own.map_or_else(|| slot.to_string(), |s| self.slot_label(s));
        let mut header = format!("^7Equipping this item in {label} will give you:");
        if let Some(sel) = own.and_then(|s| tab.item(s.sel_item_id)) {
            let rarity = color(&sel.rarity).unwrap_or("^7");
            header.push_str(&format!("\n(replacing {rarity}{}^7)", sel.name));
        }
        let data = self.data.calc_data();
        let calc = MiscCalculator::new(&self.build, &data)?;
        let (base, out) = (calc.base(), calc.calculate(&ovr, true)?);
        let mut tip = Tooltip::default();
        let count = self.add_stat_compares(
            &mut tip,
            &Outputs {
                player: &base.player,
                minion: base.minion.as_ref(),
            },
            &Outputs {
                player: &out.player,
                minion: out.minion.as_ref(),
            },
            &header,
            None,
        )?;
        if count == 0 {
            tip.add_line(14.0, &header);
            tip.add_line(14.0, "^7No changes.");
        }
        Ok(tip.json())
    }

    /// `compareCopyItem`: `CopyCompareItemToPrimary(slot, entry, use)`
    pub fn compare_copy_item(&mut self, slot: &str, equip: bool) -> Result<J> {
        let entry = self.compare_entry()?;
        // Another loadout's item is in the build already
        let own = entry.compared.as_ref().and_then(|_| {
            let mut slots = entry.build.items.ordered_slots.iter();
            let id = slots.find(|s| s.slot_name == slot)?.sel_item_id;
            self.build.items.item(id).map(|_| id)
        });
        let id = match own {
            Some(id) => id,
            None => {
                let new = self.compared_item(slot)?;
                self.add_item(new, true)?
            }
        };
        let slots = &self.build.items.ordered_slots;
        if let Some(i) = slots.iter().position(|s| s.slot_name == slot)
            && equip
        {
            self.set_sel_item(i, id)?;
        }
        self.populate_slots();
        self.rebuild()?;
        Ok(json!([]))
    }
}
