//! The engine's unique templates: one by name, as `add_item` takes it, and
//! those a character can use in a slot, as the generator makes them. The
//! names and texts are the game's, so answers may quote them.

use crate::R;
use crate::text::clean;
use engine::item::{Item, ModLine};
use serde_json::Value as J;
use session::Dispatcher;
use session::typed::TypedData;

/// Whether a variant is an item as it was before a patch, which no longer
/// drops: `Pre 3.16.0`, `One Abyssal Socket (Pre 3.21.0)`
fn legacy(variant: &str) -> bool {
    variant
        .split("Pre ")
        .skip(1)
        .any(|after| after.trim_start().starts_with(|c: char| c.is_ascii_digit()))
}

/// A template with one of its variants: its item text, as the editor
/// makes it when the variant is picked
fn text_of(item: &Item, variant: Option<usize>) -> String {
    match variant {
        Some(v) if item.variant != Some(v as f64) => {
            let mut item = item.clone();
            item.variant = Some(v as f64);
            item.build_raw()
        }
        _ => item.raw.clone(),
    }
}

/// [`text_of`] without the lines of other variants: the same item to the
/// calculator, for templates of hundreds of variants
fn lines_of(t: &Item, variant: Option<usize>) -> String {
    // Variants of the base, or counted twice, need the whole template
    if t.variant_list.is_none()
        || t.uses_variant_groups
        || t.allow_duplicate_variants
        || t.base_lines.len() > 1
    {
        return text_of(t, variant);
    }
    let mut item = t.clone();
    if let Some(v) = variant {
        item.variant = Some(v as f64);
    }
    let of = |lines: &[ModLine]| {
        lines
            .iter()
            .filter(|l| item.check_mod_line_variant(l))
            .map(|l| ModLine {
                variant_list: None,
                ..l.clone()
            })
            .collect::<Vec<_>>()
    };
    let (enchants, implicits, explicits) = (
        of(&t.enchant_mod_lines),
        of(&t.implicit_mod_lines),
        of(&t.explicit_mod_lines),
    );
    item.enchant_mod_lines = enchants;
    item.implicit_mod_lines = implicits;
    item.explicit_mod_lines = explicits;
    item.variant_list = None;
    item.variant = None;
    item.has_alt_variant = [false; 5];
    item.build_raw()
}

/// A unique by its name (`search` with kind `uniques` lists them), or by
/// its title when one base has it, with a variant by number or name; its
/// name with the variant's, and its text
pub(crate) fn unique(data: &TypedData, name: &str, variant: Option<&J>) -> R<(String, String)> {
    let db = data.unique_db()?;
    let shown = clean(name, 80, false);
    let item = match db.get(name) {
        Some(i) => i,
        None => {
            let is = |x: &str| x.eq_ignore_ascii_case(name.trim());
            let found: Vec<_> = db
                .values()
                .filter(|i| is(&i.name) || i.title.as_deref().is_some_and(is))
                .collect();
            match found.as_slice() {
                [i] => *i,
                [] => {
                    return Err(format!(
                        "no unique {shown:?}; search with kind uniques finds them"
                    ));
                }
                many => {
                    let names: Vec<&str> = many.iter().map(|i| i.name.as_str()).collect();
                    return Err(format!("{shown:?} is one of: {}", names.join("; ")));
                }
            }
        }
    };
    let none = Vec::new();
    let variants = item.variant_list.as_ref().unwrap_or(&none);
    let v = match variant {
        None | Some(J::Null) => None,
        Some(want) => {
            if item.uses_variant_groups {
                return Err(format!(
                    "{} picks its variants in groups, which `variant` can't; it comes with the template's",
                    item.name
                ));
            }
            let i = match (want.as_u64(), want.as_str()) {
                (Some(i), _) => (1..=variants.len() as u64)
                    .contains(&i)
                    .then_some(i as usize),
                (_, Some(s)) => variants
                    .iter()
                    .position(|v| v.eq_ignore_ascii_case(s.trim()))
                    .map(|i| i + 1),
                _ => return Err("variant is a variant's number or name".into()),
            };
            Some(i.ok_or_else(|| {
                let list: Vec<String> = variants
                    .iter()
                    .enumerate()
                    .map(|(i, v)| format!("{} {v}", i + 1))
                    .collect();
                if list.is_empty() {
                    format!("{} has no variants", item.name)
                } else {
                    format!("{} has the variants: {}", item.name, list.join(", "))
                }
            })?)
        }
    };
    let label = match v {
        Some(v) => format!("{} ({})", item.name, variants[v - 1]),
        None => item.name.clone(),
    };
    Ok((label, text_of(item, v)))
}

/// Whether an item goes in a slot of the active set
pub(crate) fn fits(data: &TypedData, s: &Dispatcher, item: &Item, slot: &str) -> bool {
    let info = &data.game.setup.weapon_type_info;
    let one_hand = |t: &str| info.get(t).map(|w| w.one_hand);
    s.typed_build()
        .is_some_and(|b| b.items.valid_for_slot(item, slot, b.spec.tree, &one_hand))
}

/// A unique a character can use, with one variant
pub(crate) struct Usable {
    pub name: String,
    pub title: Option<String>,
    /// The variant's number, where it isn't the template's own
    pub variant: Option<usize>,
    /// As the editor reads it for this build, with the anoint it takes over
    pub item: Item,
}

/// The uniques that go in one of the slots, still drop and whose level and attributes the
/// character has now (the unique list's own filters), each with each
/// variant that isn't of an older patch. An item with several variant
/// choices varies the first and keeps the template's others.
pub(crate) fn usable(data: &TypedData, s: &Dispatcher, slots: &[&str]) -> R<Vec<Usable>> {
    let build = s.typed_build().ok_or("no build is open")?;
    let level = build.info.character_level;
    let out = s.typed_output().ok_or("no build is open")?;
    let has = |k: &str| out.num(k).unwrap_or(0.0);
    let (strength, dex, int) = (has("Str"), has("Dex"), has("Int"));
    let mut found = Vec::new();
    for t in data.unique_db()?.values() {
        let gone = t.source.as_deref() == Some("No longer obtainable")
            || t.league.as_deref() == Some("Race Events");
        // The Forbidden jewels do nothing but as a matching pair
        let pair = matches!(
            t.title.as_deref(),
            Some("Forbidden Flame" | "Forbidden Flesh")
        );
        if gone || pair || !slots.iter().any(|slot| fits(data, s, t, slot)) {
            continue;
        }
        let own = t.variant.map(|v| v as usize);
        let variants: Vec<Option<usize>> = match &t.variant_list {
            Some(list) if !t.uses_variant_groups => (1..=list.len())
                .filter(|&v| {
                    let name = &list[v - 1];
                    let other =
                        (0..5).any(|i| t.has_alt_variant[i] && t.variant_alt[i] == Some(v as f64));
                    !legacy(name) && !name.contains("Test Variant") && !other
                })
                .map(|v| (Some(v) != own).then_some(v))
                .collect(),
            _ => vec![None],
        };
        for variant in variants {
            let Some(item) = s.read_item(&lines_of(t, variant))? else {
                continue;
            };
            let r = &item.requirements;
            if r.level.is_some_and(|l| l > level)
                || r.str_mod > strength
                || r.dex_mod > dex
                || r.int_mod > int
            {
                continue;
            }
            found.push(Usable {
                name: t.name.clone(),
                title: t.title.clone(),
                variant,
                item,
            });
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    #[test]
    fn legacy_variants() {
        for v in ["Pre 3.16.0", "One Abyssal Socket (Pre 3.21.0)"] {
            assert!(super::legacy(v), "{v}");
        }
        for v in [
            "Current",
            "Precise Technique",
            "Two Abyssal Sockets (Current)",
        ] {
            assert!(!super::legacy(v), "{v}");
        }
    }
}
