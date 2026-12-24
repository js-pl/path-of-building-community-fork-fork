//! The Compare tab's calcs (`DrawCalcs`, `DrawCalcsSkillHeader` and
//! `RefreshCalcsSkillControls` of `Classes/CompareTab.lua`,
//! `Classes/CompareCalcsHelpers.lua`): the Calcs tab's sections with the
//! values of both builds (`compareCalcs`), a row's tooltip
//! (`compareCalcsTooltip`) and the buffs or curses of a build
//! (`compareBuffs` of `oracle/api.lua`).
//!
//! Where upstream writes a table's address, a mod that gives another mod, the
//! value is the other mod's name, as the Calcs tab has it.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::*;
use crate::typed::compare::short_name;
use crate::typed::tooltip::{Tooltip, cc};
use engine::sf;
use std::collections::HashMap;
use std::rc::Rc;

/// The lines under the skill selection: an output of the player and the
/// breakdown it shows when hovered
const INFO: [(&str, &str, Option<&str>); 3] = [
    ("Aura/Buff Skills", "BuffList", Some("SkillBuffs")),
    ("Combat Buffs", "CombatList", None),
    ("Curses/Debuffs", "CurseList", Some("SkillDebuffs")),
];

/// The selectors of a side, `prim...` or `cmp...`, and the Calcs tab's own
const SELECTORS: [(&str, &str); 9] = [
    ("CalcsSocketGroup", "mainSocketGroup"),
    ("CalcsMainSkill", "mainSkill"),
    ("CalcsSkillPart", "mainSkillPart"),
    ("CalcsStageCount", "mainSkillStageCount"),
    ("CalcsMineCount", "mainSkillMineCount"),
    ("CalcsShowMinion", "showMinion"),
    ("CalcsMinion", "mainSkillMinion"),
    ("CalcsMinionSkill", "mainSkillMinionSkill"),
    ("CalcsMode", "mode"),
];

/// A build's `CALCS` calculation
struct Side<'a> {
    s: &'a TypedSession<'a>,
    /// The actor whose values show
    shown: Ctx<'a>,
    /// The player, whose breakdowns and mods the tooltips give
    player: Ctx<'a>,
    breakdown: Option<&'a Breakdowns>,
}

impl Side<'_> {
    /// `GetBreakdownLines(sectionData, build)`
    fn lines(&self, e: &J) -> &[String] {
        str_of(e, "breakdown")
            .and_then(|name| self.breakdown?.get(name))
            .map_or(&[], |b| &b.lines)
    }
}

/// `pcall(formatCalcStr, ...)`: `None` where upstream raises an error
fn try_format(ctx: &Ctx, s: &str, cell: Option<&J>) -> Result<Option<String>> {
    match ctx.format(s, cell) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.starts_with(NOT_PORTED) => Err(e),
        Err(_) => Ok(None),
    }
}

/// `TabulateMods(sectionData, actor)`
fn tabulate(ctx: &Ctx, e: &J) -> Result<Vec<ModRow>> {
    let (q, store, mut cfg) = ctx.store_cfg(e)?;
    cfg.source = str_of(e, "modSource").map(Into::into);
    cfg.actor = str_of(e, "actor").map(Sym::new);
    let names: Vec<Sym> = names_of(e, "modName").iter().map(|n| Sym::new(n)).collect();
    let typ = str_of(e, "modType").map(ModType::new);
    Ok(q.tabulate(store, typ, Some(&cfg), &names)?
        .into_iter()
        .map(|r| ModRow {
            m: r.m.clone(),
            value: r.value,
        })
        .collect())
}

/// `ModRowKey(row)`: an item's source without its number
fn row_key(r: &ModRow) -> String {
    let src = pat::gsub(r.m.source.as_deref().unwrap_or(""), "^(Item):%d+:", "%1:");
    format!("{src}|{}|{}", r.m.name.as_str(), r.m.typ.name())
}

fn by_value(rows: &mut [ModRow]) {
    lua_sort(rows, |a, b| match (&a.value, &b.value) {
        (ModValue::Number(x), ModValue::Number(y)) => x > y,
        _ => false,
    });
}

/// `calcRowMatchesBetweenBuilds(colData, ...)`
fn row_matches(p: &Side, c: &Side, col: &J) -> Result<bool> {
    let f = str_of(col, "format").unwrap_or_default();
    match (
        try_format(&p.shown, f, Some(col))?,
        try_format(&c.shown, f, Some(col))?,
    ) {
        (Some(a), Some(b)) if a == b => {}
        _ => return Ok(false),
    }
    for e in seq(col) {
        if e.get("modName").is_some_and(truthy) {
            let (a, b) = (tabulate(&p.shown, e)?, tabulate(&c.shown, e)?);
            if a.len() != b.len() {
                return Ok(false);
            }
            let mut counts: HashMap<String, i32> = HashMap::new();
            // Tables are never the same one in two builds
            let key = |r: &ModRow| Some(format!("{}|{}", row_key(r), value_text(&r.value).ok()?));
            for r in &a {
                let Some(k) = key(r) else { return Ok(false) };
                *counts.entry(k).or_default() += 1;
            }
            for r in &b {
                match key(r).and_then(|k| counts.get_mut(&k)) {
                    Some(n) if *n > 0 => *n -= 1,
                    _ => return Ok(false),
                }
            }
        }
        if p.lines(e) != c.lines(e) {
            return Ok(false);
        }
    }
    Ok(true)
}

impl<'d> TypedSession<'d> {
    /// Runs `f` on the Calcs tab's calculation of this build
    fn with_side<R>(&mut self, f: impl FnOnce(&Side) -> Result<R>) -> Result<R> {
        self.calcs_output()?;
        let mut out = self.calcs.take().unwrap();
        let r = (|| {
            let view = out.view.as_mut().ok_or("no Calcs tab view")?;
            let show_minion = self.build.calcs.show_minion;
            let data = self.data.calc_data();
            let breakdown = out.breakdown.as_ref();
            view.with(&self.build.items, &data, |r| {
                let player = &r.view.player;
                let shown = r.view.minion.as_ref().filter(|_| show_minion);
                let ctx = |actor| Ctx { r, actor, player };
                f(&Side {
                    s: self,
                    shown: ctx(shown.unwrap_or(player)),
                    player: ctx(player),
                    breakdown,
                })
            })
        })();
        self.calcs = Some(out);
        r
    }

    /// Runs `f` on both builds' calculations, the open one's first
    fn with_sides<R>(&mut self, f: impl FnOnce(&Side, &Side) -> Result<R>) -> Result<R> {
        self.compare_entry()?;
        let mut tab = self.compare.take().unwrap();
        let entry = Rc::make_mut(&mut tab.entries[tab.active]);
        let r = entry.with_side(|c| self.with_side(|p| f(p, c)));
        self.compare = Some(tab);
        r
    }

    /// `compareCalcs`: the skill selectors of both builds, the buffs and
    /// curses, and the sections with both builds' values, with
    /// `only_differences` those that are not the same
    pub fn compare_calcs(&mut self, only_differences: bool) -> Result<J> {
        self.refresh_calcs_select()?;
        self.compare_entry_mut()?.refresh_calcs_select()?;
        let mut o = Map::new();
        let mut controls = Map::new();
        for side in ["prim", "cmp"] {
            for (name, _) in SELECTORS {
                let name = format!("{side}{name}");
                if let Some(c) = self.compare_calcs_control(&name)
                    && c["shown"] == true
                {
                    controls.insert(format!("compare.{name}"), c);
                }
            }
        }
        o.insert("controls".into(), J::Object(controls));
        self.with_sides(|p, c| {
            let mut info = Vec::new();
            for (label, key, breakdown) in INFO {
                let mut line = Map::new();
                for (k, s) in [("p", p), ("c", c)] {
                    match s.player.output().get(&Sym::new(key)) {
                        Some(OutVal::Str(t)) if !t.is_empty() => {
                            line.insert(k.into(), json!(&**t));
                        }
                        _ => {}
                    }
                }
                if line.is_empty() {
                    continue;
                }
                line.insert("label".into(), json!(label));
                if let Some(b) = breakdown {
                    line.insert("breakdown".into(), json!(b));
                }
                info.push(J::Object(line));
            }
            o.insert("info".into(), J::Array(info));
            let mut out = Vec::new();
            for (si, section) in sections()[1..].iter().enumerate() {
                if let Some(s) = compare_section(p, c, section, si + 1, only_differences)? {
                    out.push(s);
                }
            }
            o.insert("sections".into(), J::Array(out));
            Ok(J::Object(o))
        })
    }

    /// A selector of `compareCalcs` by its name, `primCalcs...` or
    /// `cmpCalcs...`
    pub(crate) fn compare_calcs_control(&self, name: &str) -> Option<J> {
        let (s, name) = match name.strip_prefix("prim") {
            Some(n) => (self, n),
            None => (self.compare_entry().ok()?, name.strip_prefix("cmp")?),
        };
        let (_, own) = SELECTORS.iter().find(|(n, _)| *n == name)?;
        let mut c = s.calcs_control(own)?;
        let shown = match *own {
            "mainSocketGroup" | "mode" => true,
            "showMinion" => s.calcs_select.minion.shown,
            _ => return Some(c),
        };
        c["shown"] = json!(shown);
        if *own == "mode" {
            c.as_object_mut()?.remove("tooltip");
        }
        Some(c)
    }

    /// `compareCalcsTooltip`: `DrawCalcsTooltip` of a row of `compareCalcs`
    pub fn compare_calcs_tooltip(&mut self, cell: &[usize]) -> Result<J> {
        let row = match cell {
            [si, ui, ri] => (|| {
                let s = sections().get(*si).filter(|_| *si > 0)?;
                let sub = seq(seq(s).get(4)?).get(ui.checked_sub(1)?)?;
                seq(sub.get("data")?).get(ri.checked_sub(1)?)
            })(),
            _ => None,
        };
        let row = row.ok_or("no calcs row")?;
        let col = seq(row).first().ok_or("no calcs row")?;
        self.with_sides(|p, c| {
            let labels = [short_name(&p.s.name), c.s.name.as_str()];
            let mut t = Tooltip::default();
            t.add_line(
                16.0,
                &format!("^7{}", str_of(row, "label").unwrap_or_default()),
            );
            t.add_separator(10.0);
            for e in seq(col) {
                let (a, b) = (p.lines(e), c.lines(e));
                for (lines, color, label) in [(a, "POSITIVE", labels[0]), (b, "WARNING", labels[1])]
                {
                    if lines.is_empty() {
                        continue;
                    }
                    t.add_line(14.0, &format!("{}{label}:", cc(color)));
                    for l in lines {
                        t.add_line(14.0, &format!("^7  {l}"));
                    }
                }
                if !a.is_empty() || !b.is_empty() {
                    t.add_separator(10.0);
                }
                if e.get("modName").is_some_and(truthy) {
                    mod_lines(&mut t, p, c, e, labels)?;
                }
            }
            Ok(t.json())
        })
    }

    /// `compareBuffs`: `DrawSkillBreakdownPanel` of a build's `SkillBuffs`
    /// or `SkillDebuffs`
    pub fn compare_buffs(&mut self, key: &str, compare: bool) -> Result<J> {
        self.with_sides(|p, c| {
            let side = if compare { c } else { p };
            let mods = side
                .breakdown
                .and_then(|b| b.get(key)?.mod_list.as_deref())
                .unwrap_or(&[]);
            let mut rows: Vec<ModRow> = (mods.iter())
                .map(|m| ModRow {
                    m: m.m.clone(),
                    value: m.value.clone(),
                })
                .collect();
            lua_sort(&mut rows, |a, b| {
                let (x, y) = (a.m.name.as_str(), b.m.name.as_str());
                let gt = match (&a.value, &b.value) {
                    (ModValue::Number(x), ModValue::Number(y)) => x > y,
                    _ => false,
                };
                x > y || (x == y && gt)
            });
            let rows = rows
                .iter()
                .map(|r| {
                    let (kind, source) = side.s.compare_source(&r.m);
                    Ok(json!([
                        mod_value(&r.value, r.m.typ)?,
                        mod_name(r.m.name.as_str()),
                        kind,
                        source,
                    ]))
                })
                .collect::<Result<Vec<J>>>()?;
            Ok(json!({ "rows": rows }))
        })
    }

    /// The kind and the name of a mod's source (`ResolveSourceName`)
    fn compare_source(&self, m: &Mod) -> (String, String) {
        let Some(source) = m.source.as_deref() else {
            return ("?".into(), String::new());
        };
        let kind = pat::capture(source, "([^:]+)").unwrap_or_else(|| "?".into());
        // What the Calcs tab names and this view does not
        let named = match kind.as_str() {
            "Custom" => false,
            "Tree" => pat::is_match(source, "Tree:%d+"),
            _ => true,
        };
        let name = named
            .then(|| self.source_name(&kind, source).ok().flatten())
            .flatten();
        (kind, name.unwrap_or_default())
    }
}

/// A section's rows that show for either build, `None` without any
fn compare_section(
    p: &Side,
    c: &Side,
    section: &J,
    si: usize,
    only_differences: bool,
) -> Result<Option<J>> {
    let s = seq(section);
    let subs_data = s.get(4).map(seq).unwrap_or(&[]);
    let first = subs_data.first().and_then(|u| u.get("data"));
    if !p.shown.check(first.unwrap_or(&J::Null))? {
        return Ok(None);
    }
    let mut subs = Vec::new();
    for (ui, sub) in subs_data.iter().enumerate() {
        let data = sub.get("data").unwrap_or(&J::Null);
        let mut rows = Vec::new();
        for (ri, row) in seq(data).iter().enumerate() {
            let Some(label) = str_of(row, "label") else {
                continue;
            };
            let Some(col) = seq(row).first() else {
                continue;
            };
            let Some(f) = str_of(col, "format") else {
                continue;
            };
            let (a, b) = (p.shown.check(row)?, c.shown.check(row)?);
            if !(a || b) || (only_differences && a && b && row_matches(p, c, col)?) {
                continue;
            }
            let mut r = Map::new();
            r.insert("label".into(), json!(label));
            for (k, from) in [("color", "color"), ("bg", "bgCol")] {
                if let Some(v) = str_of(row, from) {
                    r.insert(k.into(), json!(v));
                }
            }
            for (k, side) in [("p", p), ("c", c)] {
                if let Some(t) = try_format(&side.shown, f, Some(col))? {
                    r.insert(k.into(), json!(t));
                }
            }
            r.insert("cell".into(), json!([si, ui + 1, ri + 1]));
            rows.push(J::Object(r));
        }
        let extra = match str_of(data, "extra") {
            Some(x) => Some((
                try_format(&p.shown, x, None)?,
                try_format(&c.shown, x, None)?,
            )),
            None => None,
        };
        let same = match &extra {
            Some((a, b)) => a.is_some() && a == b,
            None => true,
        };
        if rows.is_empty() && !(only_differences && !same) {
            continue;
        }
        let mut u = Map::new();
        u.insert("label".into(), json!(str_of(sub, "label")));
        if let Some((Some(a), Some(b))) = extra {
            u.insert("extra".into(), json!([a, b]));
        }
        u.insert("rows".into(), J::Array(rows));
        subs.push(J::Object(u));
    }
    if subs.is_empty() {
        return Ok(None);
    }
    let mut o = Map::new();
    for (k, i) in [("id", 1), ("group", 2), ("color", 3)] {
        match s.get(i) {
            Some(J::Number(n)) => o.insert(k.into(), num(n.as_f64().unwrap_or(0.0))),
            Some(v @ J::String(_)) => o.insert(k.into(), v.clone()),
            _ => None,
        };
    }
    o.insert("subs".into(), J::Array(subs));
    Ok(Some(J::Object(o)))
}

/// The tooltip's lines of an entry's mods: those of both builds, then each
/// build's own
fn mod_lines(t: &mut Tooltip, p: &Side, c: &Side, e: &J, labels: [&str; 2]) -> Result<()> {
    let p_rows = tabulate(&p.player, e)?;
    let c_rows = tabulate(&c.player, e)?;
    if p_rows.is_empty() && c_rows.is_empty() {
        return Ok(());
    }
    let round = str_of(e, "modType").is_some();
    let multiple = matches!(e.get("modName"), Some(J::Object(_)));
    let value = |r: &ModRow| -> Result<String> {
        if !round {
            return mod_value(&r.value, r.m.typ);
        }
        let v = (r.value.as_number()).ok_or("attempt to perform arithmetic on a value")?;
        Ok(pat::num((v * 10f64.powi(2) + 0.5).floor() / 10f64.powi(2)))
    };
    // `FormatModRow(row, sectionData, build)` after the value
    let source = |r: &ModRow, s: &Side| {
        let (kind, name) = s.s.compare_source(&r.m);
        let stat = if multiple {
            format!("  {}", mod_name(r.m.name.as_str()))
        } else {
            String::new()
        };
        sf!("^7%-6s ^7%s%s", kind.as_str(), name.as_str(), stat.as_str())
    };
    // The last row of a key is the one matched
    let by_key: HashMap<String, usize> = c_rows
        .iter()
        .enumerate()
        .map(|(i, r)| (row_key(r), i))
        .collect();
    let mut common = Vec::new();
    let mut p_only = Vec::new();
    let mut matched = std::collections::HashSet::new();
    for r in p_rows {
        let key = row_key(&r);
        match by_key.get(&key) {
            Some(&i) => {
                common.push((r, i));
                matched.insert(key);
            }
            None => p_only.push(r),
        }
    }
    let label = str_of(e, "label").unwrap_or("Player modifiers");
    t.add_line(14.0, &format!("^7{label}:"));
    if !common.is_empty() {
        lua_sort(&mut common, |a, b| match (&a.0.value, &b.0.value) {
            (ModValue::Number(x), ModValue::Number(y)) => x > y,
            _ => false,
        });
        t.add_line(12.0, "^x808080  Common:");
        for (r, i) in &common {
            let (a, b) = (value(r)?, value(&c_rows[*i])?);
            let v = if a == b {
                sf!("^7%-10s", a.as_str())
            } else {
                let (pos, warn) = (cc("POSITIVE"), cc("WARNING"));
                sf!("%s%-5s^7/%s%-5s", pos, a.as_str(), warn, b.as_str())
            };
            t.add_line(12.0, &format!("    {v} {}", source(r, p)));
        }
    }
    let c_only: Vec<ModRow> = c_rows
        .into_iter()
        .filter(|r| !matched.contains(&row_key(r)))
        .collect();
    for (mut rows, side, color, label) in [
        (p_only, p, "POSITIVE", labels[0]),
        (c_only, c, "WARNING", labels[1]),
    ] {
        if rows.is_empty() {
            continue;
        }
        by_value(&mut rows);
        t.add_line(12.0, &format!("{}  {label} only:", cc(color)));
        for r in &rows {
            let v = sf!("    ^7%-10s ", value(r)?.as_str());
            t.add_line(12.0, &format!("{v}{}", source(r, side)));
        }
    }
    t.add_separator(6.0);
    Ok(())
}
