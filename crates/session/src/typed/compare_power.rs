//! The Compare tab's power report (`ComparePowerBuilder` of
//! `Classes/CompareTab.lua`, `Classes/ComparePowerReportListControl.lua`):
//! what each thing the other build has and the open one hasn't (passives,
//! items, jewels, skill gems, the main skill's supports, options) would
//! change of a stat (`comparePower` of `oracle/api.lua`).
//!
//! The changes are made to copies of the build, which upstream makes to the
//! open build itself and takes back. Taking back a skill an item of the
//! other build grants, upstream removes the open build's last group: its
//! calculation has already dropped the skill, which here changes nothing.
//! And an option that sets another one (a boss skill the damage type) does
//! so here only for its own row.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::compare_config::normal;
use super::config::{val_eq, val_text};
use super::sidebar::display_stats;
use super::tooltip::{Tooltip, cc, color};
use super::{Result, TypedSession, num};
use engine::build::Build;
use engine::calc_override::Override;
use engine::calculator::{CalcOutput, MiscCalculator};
use engine::config::Val;
use engine::config_tab::ConfigVar;
use engine::item::Item;
use engine::parallel::{Threads, map};
use engine::power::{PowerStat, power_stats, spec_mod_key};
use engine::sf;
use engine::skills::{GemInstance, SocketGroup};
use engine::tree::NodeType;
use lua::ljtab::LjMap;
use serde_json::{Map, Value as J, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// Nodes from here on are cluster jewels' (`CLUSTER_NODE_OFFSET`)
const CLUSTER_NODE_OFFSET: u32 = 65536;

/// `comparePowerStatSelect`'s stats
fn stats() -> Vec<PowerStat> {
    power_stats()
        .into_iter()
        .filter(|p| p.stat.is_some() && !p.ignore_for_nodes)
        .collect()
}

/// A calculation of the report
enum Job<'t> {
    /// The calculator's, with the override, on another build when given
    Override(Option<Box<Build<'t>>>, Box<Override>),
    /// The base calculation of a changed build; one that fails is left out
    Base(Box<Build<'t>>),
}

/// Something the open build hasn't, with its calculations, the best of
/// which counts
struct Candidate {
    row: Map<String, J>,
    jobs: Vec<usize>,
    /// The points a passive takes
    dist: Option<f64>,
}

/// `GetSocketGroupSignature` and `GetSocketGroupLabel` name gems so: only
/// a skill without a gem by its effect
fn gem_name(g: &GemInstance) -> &String {
    g.granted_effect.as_ref().map_or(&g.name_spec, |e| &e.name)
}

fn signature(g: &SocketGroup) -> String {
    let mut names: Vec<&str> = g.gem_list.iter().map(|g| gem_name(g).as_str()).collect();
    names.sort_unstable();
    names.join("+")
}

/// `GetSocketGroupLabel`
fn group_label(g: &SocketGroup) -> String {
    let support = |g: &GemInstance| g.granted_effect.as_ref().is_some_and(|e| e.support);
    let names = |all: bool| -> Vec<&str> {
        let gems = g.gem_list.iter().filter(|g| all || !support(g));
        gems.map(|g| gem_name(g).as_str()).collect()
    };
    let mut l = names(false);
    if l.is_empty() {
        l = names(true);
    }
    if l.is_empty() {
        return "(empty group)".into();
    }
    l.join(" + ")
}

/// The name of a support gem (`GetGemGrantedEffect`)
fn support_name(g: &GemInstance) -> Option<&String> {
    let own = g.gem.as_ref().map(|g| &g.granted_effect);
    let effect = own.or(g.granted_effect.as_ref())?;
    effect.support.then_some(&effect.name)
}

/// `FormatConfigValue` without its colours
fn config_value(v: &ConfigVar, val: Option<&Val>) -> String {
    let Some(val) = val else {
        return "(not set)".into();
    };
    match v.kind.as_deref() {
        Some("check") => if val.truthy() { "Yes" } else { "No" }.into(),
        Some("list") => {
            let mut entry = v.list.iter();
            let entry = entry.rfind(|(_, x)| x.as_ref().is_some_and(|x| val_eq(x, val)));
            let label = entry.map_or_else(|| val_text(val), |(l, _)| l.clone());
            super::config::strip_escapes(&label)
        }
        _ => val_text(val),
    }
}

fn main_group<'b>(b: &'b Build<'_>) -> Option<&'b SocketGroup> {
    let i = (b.info.main_socket_group as usize).checked_sub(1)?;
    b.skills.as_ref()?.socket_group_list().get(i)
}

/// A copy of the build with its socket groups changed
fn with_groups<'t>(b: &Build<'t>, f: impl FnOnce(&mut Vec<SocketGroup>)) -> Box<Build<'t>> {
    let mut b = Box::new(b.clone());
    if let Some(l) = b.skills.as_mut().and_then(|s| s.socket_group_list_mut()) {
        f(l);
    }
    b
}

fn row(category: &str, colors: [&str; 2], name: String) -> Map<String, J> {
    let mut o = Map::new();
    o.insert("category".into(), json!(category));
    o.insert("color".into(), json!(colors[0]));
    o.insert("name".into(), json!(format!("{}{name}", colors[1])));
    o
}

impl<'d> TypedSession<'d> {
    /// The other build's item made anew, as equipping it here has it
    pub(super) fn compared_copy(&self, item: &Item) -> Result<Item> {
        let mut new = Item::new(&self.data.item_context(), &item.raw, None, false)?;
        new.normalise_quality();
        Ok(new)
    }

    /// `comparePower`: the report of a stat, by the categories `req` has
    /// not switched off, each category in upstream's order (the passives by
    /// id); without `index`, the stats there are
    pub fn compare_power(&mut self, req: &J) -> Result<J> {
        let Some(index) = req["index"].as_f64() else {
            let labels: Vec<String> = stats().into_iter().map(|s| s.label).collect();
            return Ok(json!({ "stats": labels }));
        };
        let stat = stats().into_iter().nth((index as usize).wrapping_sub(1));
        let stat = stat.ok_or("no such power stat")?;
        self.compare_update_sockets()?;
        let on = |k: &str| req[k] != false;
        let (mut jobs, mut list) = (Vec::new(), Vec::new());
        if on("tree") {
            self.power_nodes(&mut jobs, &mut list)?;
        }
        if on("items") {
            self.power_items(&mut jobs, &mut list)?;
            self.power_jewels(&mut jobs, &mut list)?;
        }
        if on("skillGems") {
            self.power_groups(&mut jobs, &mut list)?;
        }
        if on("supportGems") {
            self.power_supports(&mut jobs, &mut list)?;
        }
        if on("config") {
            self.power_config(&mut jobs, &mut list)?;
        }
        if list.is_empty() {
            return Ok(json!({ "rows": [] }));
        }

        let data = self.data.calc_data();
        let calc = MiscCalculator::new(&self.build, &data)?;
        let full_dps = stat.stat.as_deref() == Some("FullDPS");
        let outs: Vec<Result<Option<CalcOutput>>> = map(jobs, Threads::available(), |j| match j {
            Job::Override(None, ovr) => calc.calculate(&ovr, full_dps).map(Some),
            Job::Override(Some(b), ovr) => calc.calculate_on(&b, &ovr, full_dps).map(Some),
            Job::Base(b) => Ok(MiscCalculator::new(&b, &data)
                .ok()
                .map(|c| c.base().clone())),
        });
        let mut impacts = Vec::with_capacity(outs.len());
        for out in outs {
            impacts.push(out?.map(|o| stat.power(&o, calc.base())));
        }

        let display = display_stats()
            .0
            .iter()
            .find(|s| s.stat == stat.stat.as_deref());
        let fmt = display.map_or(".1f", |s| s.fmt);
        let mult = display.map_or(1.0, |s| if s.pc || s.modifier { 100.0 } else { 1.0 });
        let lower = display.is_some_and(|s| s.lower_is_better);
        let base = stat.value(calc.base());
        // `formatImpact`: the text, that with the percentage, and whether
        // it shows as zero
        let format = |impact: f64| {
            let v = impact * mult;
            let text = sf!(&format!("%{fmt}"), v);
            let zero = engine::pat::to_number(&text) == Some(0.0);
            let color = match (v > 0.0, v < 0.0) {
                (true, _) if !lower => cc("POSITIVE"),
                (_, true) if lower => cc("POSITIVE"),
                (false, false) => "^7",
                _ => cc("NEGATIVE"),
            };
            let sign = if v > 0.0 { "+" } else { "" };
            let text = format!("{color}{sign}{}", engine::pat::format_num_sep(&text));
            let mut with_percent = text.clone();
            if base != 0.0 && impact != 0.0 {
                let p = sf!("%+.1f%%", impact / base.abs() * 100.0);
                with_percent.push_str(&format!(" ^7({color}{p}^7)"));
            }
            (text, with_percent, zero)
        };
        let mut rows = Vec::new();
        for c in list {
            let tried = c.jobs.iter().filter_map(|&j| impacts[j]);
            // The first of the best
            let best = tried.fold(None, |best: Option<f64>, x| match best {
                Some(b) if x > b => Some(x),
                None => Some(x),
                b => b,
            });
            let Some(impact) = best else { continue };
            let (_, text, zero) = format(impact);
            if zero {
                continue;
            }
            let mut o = c.row;
            o.insert("impact".into(), num(impact * mult));
            o.insert("text".into(), json!(text));
            if let Some(d) = c.dist {
                o.insert("points".into(), num(d));
                o.insert("perPoint".into(), num(impact / d * mult));
                o.insert("perPointText".into(), json!(format(impact / d).0));
            }
            rows.push(J::Object(o));
        }
        Ok(json!({ "rows": rows }))
    }

    /// The passives of the tree only the other build has allocated
    fn power_nodes(&self, jobs: &mut Vec<Job<'d>>, list: &mut Vec<Candidate>) -> Result<()> {
        let spec = &self.build.spec;
        let other = &self.compare_entry()?.build.spec;
        // The first node with a `modKey` is calculated for all of them:
        // upstream's by `pairs`, here with the ids filled in in order
        let mut order: LjMap<()> = LjMap::default();
        for id in other
            .alloc_nodes
            .iter()
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>()
        {
            order.insert(id, ());
        }
        let mut by_key: HashMap<String, usize> = HashMap::new();
        let mut found = Vec::new();
        for (id, _) in order.iter() {
            if id >= CLUSTER_NODE_OFFSET || spec.alloc_nodes.contains(id) {
                continue;
            }
            let Some(&i) = spec.order.get(id) else {
                continue;
            };
            let node = spec.tree_node(i);
            let kind = matches!(
                node.kind,
                NodeType::Normal | NodeType::Notable | NodeType::Keystone
            );
            let key = spec_mod_key(spec, i);
            if !kind || node.ascendancy_name.is_some() || key.is_empty() {
                continue;
            }
            let job = *by_key.entry(key).or_insert_with(|| {
                jobs.push(Job::Override(
                    None,
                    Box::new(Override::default().add_node(i)),
                ));
                jobs.len() - 1
            });
            let mut dist = spec.nodes[i].path_dist;
            if dist == 0.0 {
                dist = spec.path(i).map_or(0, |p| p.len()).max(1) as f64;
            }
            let mut row = row("Tree", ["^7"; 2], node.dn.to_string());
            row.insert("node".into(), num(id as f64));
            found.push((id, row, job, dist));
        }
        found.sort_by_key(|f| f.0);
        list.extend(found.into_iter().map(|(_, row, job, dist)| Candidate {
            row,
            jobs: vec![job],
            dist: Some(dist),
        }));
        Ok(())
    }

    /// The items in the slots but the swapped weapons', each with its
    /// abyss jewels
    fn power_items(&self, jobs: &mut Vec<Job<'d>>, list: &mut Vec<Candidate>) -> Result<()> {
        let entry = self.compare_entry()?;
        let mut slots = self.compare_slots(true)?;
        slots.retain(|s| s != "Weapon 1 Swap" && s != "Weapon 2 Swap");
        // Here "Ring 3" comes after the other rings
        if let Some(i) = slots.iter().position(|s| s == "Ring 3") {
            let ring = slots.remove(i);
            let belt = slots.iter().position(|s| s == "Belt").unwrap_or(i);
            slots.insert(belt, ring);
        }
        for slot in slots {
            let Some(item) = entry.slot_item(&slot) else {
                continue;
            };
            if self.slot_item(&slot).is_some_and(|p| p.name == item.name) {
                continue;
            }
            let new = self.compared_copy(item)?;
            let (mut build, mut jewels) = (None, 0);
            if new.abyssal_socket_count > 0.0 {
                let mut own = self.clone();
                for i in 1..=new.abyssal_socket_count as usize {
                    let name = format!("{slot} Abyssal Socket {i}");
                    let all = &own.build.items.ordered_slots;
                    let Some(at) = all.iter().position(|s| s.slot_name == name) else {
                        continue;
                    };
                    own.set_sel_item(at, 0.0)?;
                    if let Some(jewel) = entry.slot_item(&name) {
                        let ctx = self.data.item_context();
                        let copy = Item::new(&ctx, &jewel.build_raw(), None, false)?;
                        let id = own.add_item(copy, true)?;
                        own.set_sel_item(at, id)?;
                        jewels += 1;
                    }
                }
                build = Some(Box::new(own.build));
            }
            let rarity = color(&item.rarity).unwrap_or(cc("NORMAL"));
            let with = match jewels {
                0 => String::new(),
                1 => ", 1 Jewel".into(),
                n => format!(", {n} Jewels"),
            };
            let name = format!("{}, {slot}{with}", item.name);
            let mut row = row("Item", [rarity; 2], name);
            row.insert("slot".into(), json!(slot));
            jobs.push(Job::Override(
                build,
                Box::new(Override {
                    rep_item: Some((slot, Some(new))),
                    ..Override::default()
                }),
            ));
            list.push(Candidate {
                row,
                jobs: vec![jobs.len() - 1],
                dist: None,
            });
        }
        Ok(())
    }

    /// The jewels in the tree: in their socket, or if the open build has
    /// it not allocated, in the best of all of its sockets
    fn power_jewels(&self, jobs: &mut Vec<Job<'d>>, list: &mut Vec<Candidate>) -> Result<()> {
        let entry = self.compare_entry()?;
        let spec = &self.build.spec;
        let mut sockets = Vec::new();
        for s in &self.build.items.ordered_slots {
            if let Some(id) = s.node_id
                && let Some(&i) = spec.order.get(id)
            {
                let add = (!spec.alloc_nodes.contains(id)).then_some(i);
                sockets.push((s.slot_name.clone(), add));
            }
        }
        for r in self.compare_jewels(entry) {
            let Some(item) = r.c else { continue };
            if r.p.is_some_and(|p| p.name == item.name) {
                continue;
            }
            let new = self.compared_copy(item)?;
            let mut at = |slot: &str, add: Option<usize>| {
                let mut ovr = Override {
                    rep_item: Some((slot.to_string(), Some(new.clone()))),
                    ..Override::default()
                };
                if let Some(i) = add {
                    ovr = ovr.add_node(i);
                }
                jobs.push(Job::Override(None, Box::new(ovr)));
                jobs.len() - 1
            };
            let (tried, best) = if r.alloc[0] {
                (vec![at(&r.slot, None)], "")
            } else {
                let tried = sockets.iter().map(|(slot, add)| at(slot, *add));
                (tried.collect(), " (best socket)")
            };
            let rarity = color(&item.rarity).unwrap_or(cc("NORMAL"));
            let name = format!("{}, {}{best}", item.name, r.label);
            let mut row = row("Item", [rarity; 2], name);
            row.insert("slot".into(), json!(r.slot));
            list.push(Candidate {
                row,
                jobs: tried,
                dist: None,
            });
        }
        Ok(())
    }

    /// The socket groups with other gems than any of the open build's
    fn power_groups(&self, jobs: &mut Vec<Job<'d>>, list: &mut Vec<Candidate>) -> Result<()> {
        let own: BTreeSet<String> = self.groups().iter().map(signature).collect();
        for g in self.compare_entry()?.groups() {
            let sig = signature(g);
            if sig.is_empty() || own.contains(&sig) {
                continue;
            }
            jobs.push(Job::Base(with_groups(&self.build, |l| l.push(g.clone()))));
            list.push(Candidate {
                row: row("Skill gem", [cc("GEM"); 2], group_label(g)),
                jobs: vec![jobs.len() - 1],
                dist: None,
            });
        }
        Ok(())
    }

    /// The supports of the other build's main skill in the open one's
    fn power_supports(&self, jobs: &mut Vec<Job<'d>>, list: &mut Vec<Candidate>) -> Result<()> {
        let theirs = main_group(&self.compare_entry()?.build);
        let (Some(theirs), Some(ours)) = (theirs, main_group(&self.build)) else {
            return Ok(());
        };
        let own: BTreeSet<&String> = ours.gem_list.iter().filter_map(support_name).collect();
        let main = self.build.info.main_socket_group as usize - 1;
        for gem in &theirs.gem_list {
            let Some(name) = support_name(gem).filter(|n| !own.contains(n)) else {
                continue;
            };
            let build = with_groups(&self.build, |l| l[main].gem_list.push(gem.clone()));
            jobs.push(Job::Base(build));
            list.push(Candidate {
                row: row("Support gem", [cc("GEM"); 2], name.clone()),
                jobs: vec![jobs.len() - 1],
                dist: None,
            });
        }
        Ok(())
    }

    /// The options that differ, but those the calculations read themselves
    fn power_config(&self, jobs: &mut Vec<Job<'d>>, list: &mut Vec<Candidate>) -> Result<()> {
        let entry = self.compare_entry()?;
        for v in &self.data.game.config_vars {
            let Some(var) = v.var.as_deref() else {
                continue;
            };
            let (p, c) = (self.input(v), entry.input(v));
            if !v.apply || v.kind.as_deref() == Some("text") || normal(v, p) == normal(v, c) {
                continue;
            }
            let mut build = Box::new(self.build.clone());
            let input = &mut Arc::make_mut(&mut build.config).active_mut().input;
            match c {
                Some(c) => input.insert(var.into(), c.clone()),
                None => input.remove(var),
            };
            // An option that cannot be applied is left out
            if (build.build_config_mods(&self.data.game.config, &self.data.parser)).is_err() {
                continue;
            }
            let label = v.label.as_deref().unwrap_or(var);
            let label = label.strip_suffix(':').unwrap_or(label);
            let name = format!(
                "{label}  ({} -> {})",
                config_value(v, p),
                config_value(v, c)
            );
            jobs.push(Job::Base(build));
            list.push(Candidate {
                row: row("Config", [cc("FRACTURED"), "^7"], name),
                jobs: vec![jobs.len() - 1],
                dist: None,
            });
        }
        Ok(())
    }

    /// `comparePowerTooltip`: the tooltip of an item of the report
    pub fn compare_power_tooltip(&mut self, slot: &str) -> Result<J> {
        self.compare_update_sockets()?;
        let new = self.compared_item(slot)?;
        let mut tip = Tooltip::default();
        self.add_item_tooltip(&mut tip, &new, None)?;
        Ok(tip.json())
    }
}
