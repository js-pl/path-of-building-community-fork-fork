//! The items of a character imported from JSON
//! (`ImportTab:ImportItem`, `ImportTab:ImportSocketedItems`): each `Item`
//! of GGG's API read into the engine's item, put in its slot, and the gems
//! in it made socket groups.
//!
//! The JSON is from outside: every text is bounded, and only a mod's text
//! can have more than one line. What an item grants comes from its lines
//! alone, as for a pasted item.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::{Result, TypedSession};
use engine::item::{INFLUENCES, Item, LineFlags, ModLine, Socket, sanitise_text};
use engine::mods::ModValue;
use engine::pat;
use engine::skills::{GemInstance, SocketGroup, process_socket_group};
use lua::ljtab::LjMap;
use serde_json::Value as J;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Most characters of a name or property
const MAX_TEXT: usize = 256;
/// Most characters of one mod's text
const MAX_MOD: usize = 4096;
/// Most entries of one list of an item (its mods, properties, sockets)
const MAX_LIST: usize = 256;

/// `slotMap`
const SLOTS: [(&str, &str); 19] = [
    ("Weapon", "Weapon 1"),
    ("Offhand", "Weapon 2"),
    ("Weapon2", "Weapon 1 Swap"),
    ("Offhand2", "Weapon 2 Swap"),
    ("Helm", "Helmet"),
    ("BodyArmour", "Body Armour"),
    ("Gloves", "Gloves"),
    ("Boots", "Boots"),
    ("Amulet", "Amulet"),
    ("Ring", "Ring 1"),
    ("Ring2", "Ring 2"),
    ("Ring3", "Ring 3"),
    ("Belt", "Belt"),
    ("BrequelGrafts", "Graft 1"),
    ("BrequelGrafts2", "Graft 2"),
    ("VisceraHead", "Head"),
    ("VisceraBody", "Body"),
    ("VisceraArm", "Arm"),
    ("VisceraLeg", "Leg"),
];

/// `catalystMap`
const CATALYST_MODS: [&str; 12] = [
    "Attack",
    "Speed",
    "Suffix",
    "Life and Mana",
    "Caster",
    "Attribute",
    "Physical and Chaos Damage",
    "Resistance",
    "Prefix",
    "Defense",
    "Elemental Damage",
    "Critical",
];

/// `foilVariants`
const FOILS: [&str; 12] = [
    "Amethyst",
    "Verdant",
    "Ruby",
    "Cobalt",
    "Sunset",
    "Aureate",
    "Celestial Quartz",
    "Celestial Ruby",
    "Celestial Emerald",
    "Celestial Aureate",
    "Celestial Pearl",
    "Celestial Amethyst",
];

const TWO_TONED: &str = "Two-Toned Boots";
const TWO_TONED_AR_ES: &str = "Two-Toned Boots (Armour/Energy Shield)";
const TWO_TONED_AR_EV: &str = "Two-Toned Boots (Armour/Evasion)";
const TWO_TONED_EV_ES: &str = "Two-Toned Boots (Evasion/Energy Shield)";

/// A field that may be missing: `null` is, too
pub(super) fn opt<'a>(o: &'a J, key: &str) -> Option<&'a J> {
    o.get(key).filter(|v| !v.is_null())
}

/// A text on one line: other line breaks and control characters, which
/// would end a line of the item's text, are spaces
pub(super) fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// A field's text, when it is there
pub(super) fn opt_text(o: &J, key: &str) -> Result<Option<String>> {
    let Some(v) = opt(o, key) else {
        return Ok(None);
    };
    let s = v.as_str().ok_or_else(|| format!("{key} is not a text"))?;
    if s.chars().count() > MAX_TEXT {
        return Err(format!("{key} is too long"));
    }
    Ok(Some(one_line(s)))
}

/// A field's list, empty when it is not there
pub(super) fn list<'a>(o: &'a J, key: &str, max: usize) -> Result<&'a [J]> {
    let Some(v) = opt(o, key) else {
        return Ok(&[]);
    };
    let l = v.as_array().ok_or_else(|| format!("{key} is not a list"))?;
    if l.len() > max {
        return Err(format!("{key} has more than {max} entries"));
    }
    Ok(l)
}

/// A field's number, when it is there
pub(super) fn opt_number(o: &J, key: &str) -> Result<Option<f64>> {
    opt(o, key)
        .map(|v| v.as_f64().ok_or_else(|| format!("{key} is not a number")))
        .transpose()
}

/// A field that is set: `true`
fn flag(o: &J, key: &str) -> bool {
    o[key] == true
}

/// `property.values[1][1]` of each value
fn values(property: &J) -> Vec<String> {
    let list = property["values"].as_array();
    list.into_iter()
        .flatten()
        .take(MAX_LIST)
        .filter_map(|v| v[0].as_str())
        .map(|s| one_line(s).chars().take(MAX_TEXT).collect())
        .collect()
}

/// `tonumber(text:match("%d+"))`
fn digits(text: &str) -> Option<f64> {
    pat::capture(text, "%d+").and_then(|n| pat::to_number(&n))
}

/// A list of mods, each a text or an `ItemMod`, as lines with the flags the
/// list gives them and, with `own`, the mod's
fn mod_lines(o: &J, key: &str, flags: LineFlags, own: bool) -> Result<Vec<ModLine>> {
    let mut out = Vec::new();
    for m in list(o, key, MAX_LIST)? {
        let text = opt(m, "description").unwrap_or(m);
        let text = text
            .as_str()
            .ok_or_else(|| format!("a mod of {key} has no text"))?;
        if text.chars().count() > MAX_MOD {
            return Err(format!("a mod of {key} is too long"));
        }
        let mut flags = flags.clone();
        if own {
            let f = opt(m, "flags").unwrap_or(m);
            flags.vestigial = flag(f, "vestigial");
            if key == "explicitMods" {
                flags.fractured = flag(f, "fractured");
                flags.crafted = flag(f, "crafted");
                flags.mutated = flag(f, "mutated");
            }
        }
        for line in text.split('\n').filter(|l| !l.is_empty()) {
            out.push(ModLine {
                line: one_line(line),
                flags: flags.clone(),
                ..ModLine::default()
            });
        }
    }
    Ok(out)
}

/// `rarityMap[frameType]`
fn rarity(item: &J) -> Option<&'static str> {
    Some(match item["frameType"].as_u64()? {
        0 | 15 => "NORMAL",
        1 => "MAGIC",
        2 => "RARE",
        3 => "UNIQUE",
        9 | 10 => "RELIC",
        _ => return None,
    })
}

/// What an import leaves out: the names of items and gems it doesn't know
pub(super) type Skipped = Vec<String>;

impl<'d> TypedSession<'d> {
    /// `ImportItem`'s item: an `Item` of the API without its socketed
    /// items; `None` for a base or rarity upstream does not know
    fn read_character_item(&self, j: &J) -> Result<Option<Item>> {
        let bases = &self.data.game.items;
        let Some(rarity) = rarity(j) else {
            return Ok(None);
        };
        let mut item = Item {
            rarity: rarity.into(),
            ..Item::default()
        };
        let name = opt_text(j, "name")?.unwrap_or_default();
        let type_line = sanitise_text(&opt_text(j, "typeLine")?.ok_or("typeLine is missing")?);
        let mut energy_blade = false;
        if !name.is_empty() {
            let base = pat::gsub(&type_line, "Synthesised ", "");
            let base = pat::gsub(&base, "^Vestigial ", "");
            item.title = Some(sanitise_text(&name));
            item.base_name = Some(if base == TWO_TONED {
                TWO_TONED_AR_ES.into()
            } else {
                base
            });
        } else {
            let mut name = type_line;
            if name.contains("Energy Blade") {
                let info = &self.data.game.setup.weapon_type_info;
                let one_hand = list(j, "properties", MAX_LIST)?.iter().any(|p| {
                    (p["name"].as_str().and_then(|n| info.get(n))).is_some_and(|w| w.one_hand)
                });
                name = if one_hand {
                    "Energy Blade One Handed".into()
                } else {
                    "Energy Blade Two Handed".into()
                };
                item.rarity = "NORMAL".into();
                energy_blade = true;
            }
            // Upstream takes the first base in its table's order: the text it
            // writes, and reads the item from, is the same with any of them
            let base = (bases.bases().iter().map(|b| b.name.to_string()))
                .filter(|b| name.contains(b.as_str()))
                .max_by_key(String::len);
            let found = base
                .clone()
                .or_else(|| name.contains(TWO_TONED).then(|| TWO_TONED.into()));
            if let Some(found) = found {
                let at = name.find(&found).unwrap_or_default();
                item.name_prefix = name[..at].into();
                item.name_suffix = name[at + found.len()..].into();
                item.base_name = base.or(Some(TWO_TONED_AR_ES.into()));
            }
        }
        let base = |item: &Item| {
            item.base_name
                .as_deref()
                .and_then(|b| bases.base(b))
                .cloned()
        };
        let Some(b) = base(&item) else {
            return Ok(None);
        };

        item.unique_id = opt_text(j, "id")?;
        if let Some(inf) = opt(j, "influences") {
            for (i, (_, display)) in INFLUENCES.iter().enumerate() {
                item.influences[i] = flag(inf, &display.to_ascii_lowercase());
            }
        }
        let influence = |key: &str| INFLUENCES.iter().position(|(k, _)| *k == key);
        for (key, set) in [("cleansing", "searing"), ("tangle", "tangled")] {
            if flag(j, set)
                && let Some(i) = influence(key)
            {
                item.influences[i] = true;
            }
        }
        item.item_level = opt_number(j, "ilvl")?.filter(|l| *l > 0.0);
        if b.weapon.is_some() || b.armour.is_some() || b.flask.is_some() || b.tincture.is_some() {
            item.quality = Some(0.0);
        }
        self.read_properties(j, &mut item)?;
        item.split = flag(j, "split");
        item.mirrored = flag(j, "duplicated") || flag(j, "mirrored");
        item.corrupted = flag(j, "corrupted");
        item.fractured = flag(j, "fractured");
        item.synthesised = flag(j, "synthesised");
        item.vestigial = flag(j, "vestigial");
        for s in list(j, "sockets", MAX_LIST)? {
            let color = match s["sColour"].as_str() {
                Some("R") => 'R',
                Some("G") => 'G',
                Some("B") => 'B',
                Some("W") => 'W',
                Some("A") => 'A',
                _ => return Err("a socket has no known colour".into()),
            };
            item.sockets.push(Socket {
                color,
                group: opt_number(s, "group")?.ok_or("a socket has no group")?,
            });
        }
        // Requirements cannot be trusted with socketed gems, which may
        // override the item's own
        if list(j, "socketedItems", MAX_LIST)?.is_empty() {
            for r in list(j, "requirements", MAX_LIST)? {
                match (r["name"].as_str(), values(r).into_iter().next()) {
                    (Some("Level"), Some(v)) => item.requirements.level = pat::to_number(&v),
                    (Some("Class:"), Some(v)) => item.class_restriction = Some(v),
                    _ => {}
                }
            }
        }
        self.read_mods(j, &mut item, energy_blade)?;
        if let Some(foil) = opt(j, "foilVariation").map(J::as_u64) {
            let known = foil.and_then(|f| FOILS.get((f as usize).checked_sub(1)?));
            item.foil_type = Some(known.copied().unwrap_or("Rainbow").into());
        } else if flag(j, "isRelic") {
            item.foil_type = Some("Rainbow".into());
        }

        // `BuildAndParseRaw`
        let raw = item.build_raw();
        let mut item = Item::default();
        item.parse_raw(&self.data.item_context(), &raw, None, false)?;
        Ok(item.base.is_some().then_some(item))
    }

    /// `itemData.properties`
    fn read_properties(&self, j: &J, item: &mut Item) -> Result<()> {
        for p in list(j, "properties", MAX_LIST)? {
            let name = p["name"].as_str().unwrap_or_default();
            let values = values(p);
            let first = values.first().map(String::as_str);
            let base = item.base_name.as_deref();
            match name {
                "Quality" => item.quality = first.and_then(digits),
                _ if name.contains("Quality (") => {
                    let mods = pat::capture(name, "Quality %((.*) Modifiers%)");
                    item.catalyst =
                        mods.and_then(|m| Some(CATALYST_MODS.iter().position(|c| *c == m)? + 1));
                    item.catalyst_quality = first.and_then(digits);
                }
                "Radius" => item.jewel_radius_label = first.map(String::from),
                "Limited to" => item.limit = first.and_then(pat::to_number),
                "Evasion Rating" if base == Some(TWO_TONED_AR_ES) => {
                    item.base_name = Some(TWO_TONED_AR_EV.into());
                }
                "Energy Shield" if base == Some(TWO_TONED_AR_EV) => {
                    item.base_name = Some(TWO_TONED_EV_ES.into());
                }
                _ if name.contains("Intangibility") => {
                    item.intangibility = first.and_then(digits);
                }
                "Memory Strands" => item.memory_strands = first.and_then(pat::to_number),
                _ => {}
            }
            let key = match name {
                "Energy Shield" => "EnergyShield",
                "Ward" => "Ward",
                "Armour" => "Armour",
                "Evasion Rating" => "Evasion",
                _ => continue,
            };
            let sum: f64 = values.iter().filter_map(|v| pat::to_number(v)).sum();
            let data = item.armour_data.get_or_insert_with(BTreeMap::new);
            let before = data.get(key).and_then(ModValue::as_number).unwrap_or(0.0);
            data.insert(key.into(), ModValue::Number(before + sum));
        }
        Ok(())
    }

    /// The item's mod lists, and the lines of its flavour text that are mods
    fn read_mods(&self, j: &J, item: &mut Item, energy_blade: bool) -> Result<()> {
        let with = |set: fn(&mut LineFlags)| {
            let mut f = LineFlags::default();
            set(&mut f);
            f
        };
        let none = LineFlags::default;
        item.enchant_mod_lines = mod_lines(j, "enchantMods", with(|f| f.crafted = true), false)?;
        item.scourge_mod_lines = mod_lines(j, "scourgeMods", with(|f| f.scourge = true), false)?;
        let explicit = &mut item.explicit_mod_lines;
        // The lists of one kind of mod are gone from the API since 3.29
        *explicit = mod_lines(j, "fracturedMods", with(|f| f.fractured = true), false)?;
        if energy_blade {
            // The gem's own mods are left out
            if item.sockets.iter().any(|s| s.color == 'A') {
                explicit.push(ModLine {
                    // Upstream counts no further than one
                    line: "Has 1 Abyssal Sockets".into(),
                    ..ModLine::default()
                });
            }
        } else {
            item.implicit_mod_lines = mod_lines(j, "implicitMods", none(), true)?;
            explicit.extend(mod_lines(j, "explicitMods", none(), true)?);
        }
        item.crucible_mod_lines = mod_lines(j, "crucibleMods", with(|f| f.crucible = true), false)?;
        explicit.extend(mod_lines(
            j,
            "craftedMods",
            with(|f| f.crafted = true),
            false,
        )?);
        explicit.extend(mod_lines(
            j,
            "mutatedMods",
            with(|f| f.mutated = true),
            false,
        )?);
        // Flavour text can have mods, such as "This item can be anointed by
        // Cassia", in markup's braces
        for mut line in mod_lines(j, "flavourText", none(), false)? {
            if let (Some(open), Some(close)) = (line.line.find('{'), line.line.find('}'))
                && open < close
            {
                line.line = line.line[open + 1..close].to_string();
            }
            if self.data.parser.parse(line.line.as_bytes()).0.is_some() {
                explicit.push(line);
            }
        }
        Ok(())
    }

    /// `ImportItem(itemData, slotName, ignoreWeaponSwap, itemSetId)`
    pub(super) fn import_item(
        &mut self,
        j: &J,
        slot: Option<String>,
        ignore_weapon_swap: bool,
        item_set: Option<f64>,
        skipped: &mut Skipped,
    ) -> Result<()> {
        let inventory = j["inventoryId"].as_str().unwrap_or_default();
        let x = || {
            (j["x"].as_u64())
                .map(|x| x as usize)
                .ok_or("x is not a place")
        };
        let slot = match (slot, inventory) {
            (Some(s), _) => s,
            (None, "PassiveJewels") => {
                let x = x()?;
                let socket = (self.data.latest_tree.jewel_slots.get(x))
                    .ok_or_else(|| format!("no jewel socket {x} on the passive tree"))?;
                format!("Jewel {socket}")
            }
            (None, "Flask") => format!("Flask {}", x()?.saturating_add(1)),
            (None, "Weapon2" | "Offhand2") if ignore_weapon_swap => return Ok(()),
            (None, id) => match SLOTS.iter().find(|(k, _)| *k == id) {
                Some((_, s)) => s.to_string(),
                // Items that go in no slot
                None => return Ok(()),
            },
        };
        let name = |j: &J| {
            let part = |k: &str| opt_text(j, k).ok().flatten().unwrap_or_default();
            let (name, base) = (part("name"), part("typeLine"));
            sanitise_text(format!("{name} {base}").trim())
        };
        let read =
            (self.read_character_item(j)).map_err(|e| format!("{slot} ({}): {e}", name(j)))?;
        let Some(mut item) = read else {
            skipped.push(name(j));
            return Ok(());
        };
        let place = (self.build.items.ordered_slots.iter())
            .position(|s| s.slot_name == slot)
            .ok_or_else(|| format!("no slot {slot}"))?;
        // Before the item, whose jewels and gems take their ids and groups
        // first
        let socketed = list(j, "socketedItems", MAX_LIST)?;
        if !socketed.is_empty() {
            let sockets = list(j, "sockets", MAX_LIST)?;
            self.import_socketed_items(sockets, socketed, &slot, skipped)
                .map_err(|e| format!("{slot}: {e}"))?;
        }

        // An item with this id is replaced. Without one, which the
        // documented API always has, it is another item
        let same = item.unique_id.as_ref().and_then(|unique| {
            (self.item_keys.iter().map(|(id, _)| id as f64)).find(|id| {
                (self.build.items.item(*id)).is_some_and(|i| i.unique_id.as_ref() == Some(unique))
            })
        });
        let id = match same {
            Some(id) => {
                item.id = Some(id);
                item.build_mod_list(&self.data.item_context())?;
                self.build.items.items.insert(id as i64, Arc::new(item));
                id
            }
            None => self.add_item(item, true)?,
        };
        match item_set.filter(|s| *s != self.build.items.active_item_set_id) {
            Some(set) => {
                let set = self.build.items.item_sets.get_mut(&(set as i64));
                let s = (set.and_then(|s| s.slots.get_mut(&slot)))
                    .ok_or_else(|| format!("no slot {slot} in the item set"))?;
                s.sel_item_id = id;
            }
            None => self.set_sel_item(place, id)?,
        }
        Ok(())
    }

    /// `ImportSocketedItems(item, socketedItems, slotName)`: Abyss Jewels
    /// into the slot's abyssal sockets, gems as socket groups by link
    fn import_socketed_items(
        &mut self,
        sockets: &[J],
        socketed: &[J],
        slot: &str,
        skipped: &mut Skipped,
    ) -> Result<()> {
        let data = &self.data.game.skills;
        // `itemSocketGroupList`, by the sockets' group
        let mut groups: LjMap<SocketGroup> = LjMap::default();
        let mut abyssal = 0;
        for j in socketed {
            if flag(j, "abyssJewel") {
                abyssal += 1;
                let slot = format!("{slot} Abyssal Socket {abyssal}");
                self.import_item(j, Some(slot), false, None, skipped)?;
                continue;
            }
            let type_line = opt_text(j, "typeLine")?.ok_or("a socketed item has no typeLine")?;
            let by_name = |name: &str| data.gem_for_base_name(&sanitise_text(name).to_lowercase());
            let gem = match opt(j, "hybrid") {
                None => by_name(&type_line),
                // Transfigured and Vaal gems, by their active skill's name
                Some(h) => {
                    let base = opt_text(h, "baseTypeName")?.unwrap_or_default();
                    let gem = by_name(&base);
                    if flag(h, "isVaalGem") {
                        gem.and_then(|g| data.vaal_gem_of(g))
                    } else {
                        gem
                    }
                }
            };
            let Some(gem) = gem.cloned() else {
                skipped.push(sanitise_text(&type_line));
                continue;
            };
            let mut instance = GemInstance {
                name_spec: gem.name.clone(),
                gem_id: Some(gem.id.clone()),
                level: Some(20.0),
                quality: Some(0.0),
                enabled: true,
                enable_global1: true,
                global2_unset: true,
                ..GemInstance::default()
            };
            for p in list(j, "properties", MAX_LIST)? {
                let value = values(p).first().and_then(|v| digits(v));
                match p["name"].as_str() {
                    Some("Level") => instance.level = value.or(instance.level),
                    Some("Quality") => instance.quality = value.or(instance.quality),
                    _ => {}
                }
            }
            let group = (j["socket"].as_u64())
                .and_then(|s| sockets.get(s as usize))
                .and_then(|s| s["group"].as_u64())
                .and_then(|g| u32::try_from(g).ok())
                .ok_or_else(|| format!("{} is in no socket of the item", gem.name))?;
            if !groups.contains(group) {
                let new = SocketGroup {
                    label: Some(String::new()),
                    enabled: true,
                    slot: Some(slot.into()),
                    ..SocketGroup::default()
                };
                groups.insert(group, new);
            }
            let mut g = groups.get(group).cloned().unwrap_or_default();
            g.gem_list.push(instance);
            if let Some(s) = opt_text(j, "builtInSupport")? {
                let name = engine::item::escape_ggg(&s).replace("Supported by Level 1 ", "");
                let support = data.find_imbued_support(&name).map(|g| g.name.clone());
                g.imbued_support = Some(support.unwrap_or(name));
            }
            groups.insert(group, g);
        }

        let groups: Vec<SocketGroup> = groups.iter().map(|(_, g)| g.clone()).collect();
        for mut new in groups {
            let list = (self.skills_tab()?.socket_group_list_mut()).ok_or("no skill set")?;
            // The group that has these gems is updated
            let same = list.iter_mut().find(|g| {
                let names = |g: &SocketGroup| -> Vec<String> {
                    let l = g.gem_list.iter();
                    l.map(|g| g.name_spec.to_lowercase()).collect()
                };
                g.slot.as_deref().is_none_or(|s| s == slot) && names(g) == names(&new)
            });
            match same {
                Some(g) => {
                    g.imbued_support = new.imbued_support.filter(|_| g.slot.is_some());
                    for (gem, by) in g.gem_list.iter_mut().zip(&new.gem_list) {
                        gem.level = by.level;
                        gem.quality = by.quality;
                    }
                    process_socket_group(g, data);
                }
                None => {
                    process_socket_group(&mut new, data);
                    list.push(new);
                }
            }
        }
        self.skills_tab()?.rebuild_imbued_support(data);
        Ok(())
    }
}
