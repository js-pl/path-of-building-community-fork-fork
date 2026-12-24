//! The Compare tab's skills (`CompareTab:DrawSkills`): both builds' socket
//! groups paired by how alike their gems are, each pair's gems aligned
//! (`compareSkills` of `oracle/api.lua`).
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::tooltip::{cc, n, skill_color};
use super::{Result, TypedSession, num};
use engine::skills::SocketGroup;
use serde_json::{Map, Value as J, json};
use std::collections::{BTreeMap, BTreeSet};

/// A gem of a group, or its imbued support
struct Gem {
    name: String,
    /// The gem as a list shows it, before a mark
    text: String,
    /// Its place in the group's gems, `None` for the imbued support
    index: Option<usize>,
    /// Whether it is a support, `None` for a gem without data
    support: Option<bool>,
}

/// A row of a pair's list
struct Row<'g> {
    text: String,
    gem: Option<&'g Gem>,
}

/// A build's socket groups with their gems
struct Side<'s> {
    groups: &'s [SocketGroup],
    gems: Vec<Vec<Gem>>,
    names: Vec<BTreeSet<String>>,
    /// The supports of each gem's skills: group, support and supported gem
    links: BTreeSet<(usize, usize, usize)>,
}

impl TypedSession<'_> {
    fn compare_skills_side(&self) -> Result<Side<'_>> {
        let groups = self.groups();
        let mut gems = Vec::new();
        for g in groups {
            let mut list: Vec<Gem> = Vec::new();
            for (i, gem) in g.gem_list.iter().enumerate() {
                let effect = gem.effect();
                let name = effect.map_or(&gem.name_spec, |e| &e.name).clone();
                let color = if gem.color.is_empty() {
                    cc("GEM")
                } else {
                    &gem.color
                };
                let level = gem.level.map_or(String::new(), |l| format!(" {}", n(l)));
                let quality = gem.quality.map_or(String::new(), |q| format!("/{}", n(q)));
                list.push(Gem {
                    text: format!("{color}{name}^7{level}{quality}"),
                    name,
                    index: Some(i),
                    support: effect.map(|e| e.support),
                });
            }
            if let Some(support) = &g.imbued_support {
                let gem = self.data.game.skills.find_imbued_support(support);
                let effect = gem.map(|g| &g.granted_effect);
                let name = effect.map_or(support, |e| &e.name).clone();
                let color = effect
                    .and_then(|e| skill_color(e.color))
                    .unwrap_or(cc("GEM"));
                list.push(Gem {
                    text: format!("{color}{name}^7 1/0"),
                    name,
                    index: None,
                    support: Some(true),
                });
            }
            gems.push(list);
        }
        let names = gems
            .iter()
            .map(|l| l.iter().map(|g| g.name.clone()).collect())
            .collect();
        // `supportEffect.isSupporting`: the gems whose skills a support is
        // among the effects of; of a gem with two support effects, its
        // second
        let last_support = |g: usize, i: usize| {
            let gem = groups.get(g)?.gem_list.get(i)?;
            let second = gem.gem.as_ref()?.secondary_granted_effect.as_ref();
            let second = second.filter(|e| e.support);
            second.or(gem.effect()).map(|e| e.id.as_str())
        };
        let mut links = BTreeSet::new();
        for (gi, skills) in self.sidebar()?.groups.iter().enumerate() {
            for skill in skills {
                let Some((_, gem)) = skill.src else { continue };
                for e in &skill.effects {
                    if let Some((g, support)) = e.src
                        && g == gi
                        && support != gem
                        && last_support(g, support) == Some(e.id.as_str())
                    {
                        links.insert((gi, support, gem));
                    }
                }
            }
        }
        Ok(Side {
            groups,
            gems,
            names,
            links,
        })
    }

    /// `compareSkills`: the groups in pairs, `p` of the open build and `c`
    /// of the one compared with: the header and the gems as drawn, with
    /// the rows a hovered gem supports or is supported by (`links`)
    pub fn compare_skills(&self) -> Result<J> {
        let p = self.compare_skills_side()?;
        let c = self.compare_entry()?.compare_skills_side()?;
        // Every pair of groups with a gem in common, the most alike first
        let mut scores: Vec<(usize, usize, f64)> = Vec::new();
        for (pi, a) in p.names.iter().enumerate() {
            for (ci, b) in c.names.iter().enumerate() {
                let common = a.intersection(b).count();
                if common > 0 {
                    let score = common as f64 / a.union(b).count() as f64;
                    scores.push((pi, ci, score));
                }
            }
        }
        engine::calcs::lua_sort(&mut scores, |a, b| a.2 > b.2);
        let mut pairs: Vec<(Option<usize>, Option<usize>)> = Vec::new();
        for (pi, ci, _) in scores {
            if !pairs.iter().any(|x| x.0 == Some(pi) || x.1 == Some(ci)) {
                pairs.push((Some(pi), Some(ci)));
            }
        }
        for i in 0..p.groups.len() {
            if !pairs.iter().any(|x| x.0 == Some(i)) {
                pairs.push((Some(i), None));
            }
        }
        for i in 0..c.groups.len() {
            if !pairs.iter().any(|x| x.1 == Some(i)) {
                pairs.push((None, Some(i)));
            }
        }
        let out: Vec<J> = pairs
            .into_iter()
            .map(|(pi, ci)| {
                let (a, b) = aligned(&p, pi, &c, ci);
                let mut o = Map::new();
                for (k, side, i, rows) in [("p", &p, pi, a), ("c", &c, ci, b)] {
                    if let Some(i) = i {
                        o.insert(k.into(), side.group_json(i, &rows));
                    }
                }
                J::Object(o)
            })
            .collect();
        Ok(json!({ "pairs": out }))
    }
}

/// `buildAlignedGemLists`: the common gems in the open build's order, then
/// each side's own, then what each lacks of the other
fn aligned<'g>(
    p: &'g Side,
    pi: Option<usize>,
    c: &'g Side,
    ci: Option<usize>,
) -> (Vec<Row<'g>>, Vec<Row<'g>>) {
    let none = BTreeSet::new();
    let (pn, cn) = (
        pi.map_or(&none, |i| &p.names[i]),
        ci.map_or(&none, |i| &c.names[i]),
    );
    let pg = pi.map_or(&[][..], |i| &p.gems[i]);
    let cg = ci.map_or(&[][..], |i| &c.gems[i]);
    let mut first: BTreeMap<&str, &Gem> = BTreeMap::new();
    for g in cg {
        first.entry(&g.name).or_insert(g);
    }
    let row = |mark: &str, g: &'g Gem| Row {
        text: format!("{mark}{}", g.text),
        gem: Some(g),
    };
    let (mut a, mut b) = (Vec::new(), Vec::new());
    let mut done = BTreeSet::new();
    for g in pg {
        if let Some(other) = first.get(g.name.as_str())
            && done.insert(&g.name)
        {
            a.push(row("", g));
            b.push(row("", other));
        }
    }
    let plus = format!("{}+ ", cc("POSITIVE"));
    let own = |l: &'g [Gem], other: &BTreeSet<String>| -> Vec<Row<'g>> {
        l.iter()
            .filter(|g| !other.contains(&g.name))
            .map(|g| row(&plus, g))
            .collect()
    };
    a.extend(own(pg, cn));
    b.extend(own(cg, pn));
    if pi.is_some() && ci.is_some() {
        let missing = |x: &BTreeSet<String>, y: &BTreeSet<String>| -> Vec<Row<'g>> {
            x.difference(y)
                .map(|name| Row {
                    text: format!("{}- {name}^7", cc("NEGATIVE")),
                    gem: None,
                })
                .collect()
        };
        a.extend(missing(cn, pn));
        b.extend(missing(pn, cn));
    }
    (a, b)
}

impl Side<'_> {
    /// Whether a gem supports another of the group (`checkSupporting`)
    fn supports(&self, group: usize, a: &Gem, b: &Gem) -> bool {
        // Nor does it show the skill a support gem grants as supported
        if b.support != Some(false) {
            return false;
        }
        match (a.index, b.index) {
            // An imbued support supports every active gem
            (None, _) => true,
            (Some(x), Some(y)) => self.links.contains(&(group, x, y)),
            _ => false,
        }
    }

    fn group_json(&self, i: usize, rows: &[Row]) -> J {
        let g = &self.groups[i];
        let label = g
            .display_label
            .clone()
            .or_else(|| g.label.clone())
            .unwrap_or_else(|| format!("Group {}", i + 1));
        let slot = g.slot.as_ref();
        let slot = slot.map_or(String::new(), |s| format!(" ({s})"));
        let gems: Vec<J> = rows
            .iter()
            .map(|r| {
                let mut o = Map::new();
                o.insert("text".into(), json!(r.text));
                let links: Vec<J> = match r.gem {
                    Some(g) => rows
                        .iter()
                        .enumerate()
                        .filter(|(_, x)| {
                            x.gem
                                .is_some_and(|x| self.supports(i, g, x) || self.supports(i, x, g))
                        })
                        .map(|(k, _)| num((k + 1) as f64))
                        .collect(),
                    None => Vec::new(),
                };
                if !links.is_empty() {
                    o.insert("links".into(), J::Array(links));
                }
                J::Object(o)
            })
            .collect();
        json!({ "label": format!("^7{label}{slot}"), "gems": gems })
    }
}
