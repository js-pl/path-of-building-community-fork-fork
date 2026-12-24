//! The tree compared with another (`compareSpec` of
//! `Classes/PassiveTreeView.lua`): with the active build of the Compare
//! tab, as its tree view draws it over the open one's, or with another of
//! the build's own trees, as the Tree tab's Compare does. The colours of
//! nodes and connectors, what only the other tree has (`compareTree` of
//! `oracle/api.lua`), and the tooltips of its jewels and nodes.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use super::geometry::{connector_json, node_json};
use super::tooltip::{Tooltip, cc};
use super::{Result, TypedSession};
use engine::item::Item;
use engine::spec::PassiveSpec;
use engine::tree::NodeType;
use serde_json::{Map, Value as J, json};
use std::collections::HashSet;

/// The tree compared with: `compareSpec`, and its build
#[derive(Clone, Copy)]
pub(super) struct Against<'a, 'd> {
    pub s: &'a TypedSession<'d>,
    pub spec: &'a PassiveSpec<'d>,
}

impl<'a> Against<'a, '_> {
    /// The node of the other tree
    pub fn node(&self, id: u32) -> Option<usize> {
        self.spec.index.get(&id).copied()
    }

    pub fn allocated(&self, id: u32) -> bool {
        self.node(id).is_some_and(|i| self.spec.nodes[i].alloc)
    }

    /// `GetCompareJewel(nodeId)`: in the sockets of the build, which show
    /// its active tree's jewels
    pub fn jewel(&self, id: u32) -> Option<&'a Item> {
        self.s.socketed(id)
    }
}

/// `compareJewelsEqual(a, b)`
pub(super) fn same_jewel(a: Option<&Item>, b: Option<&Item>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.build_raw() == b.build_raw(),
        (None, None) => true,
        _ => false,
    }
}

impl<'d> TypedSession<'d> {
    /// The jewel in the active tree's socket
    fn socketed(&self, id: u32) -> Option<&Item> {
        self.build.items.item(*self.build.spec.jewels.get(&id)?)
    }

    /// The tree a request's `against` names: `"build"`, or the number of one
    /// of the build's own
    pub(super) fn against(&self, req: &J) -> Result<Option<Against<'_, 'd>>> {
        Ok(match &req["against"] {
            J::Null => None,
            J::Number(n) => {
                let n = n.as_f64().unwrap_or(1.0).max(1.0) as usize;
                Some(Against {
                    s: self,
                    spec: self.spec_at(n.min(self.specs.1.len())),
                })
            }
            _ => {
                let s = self.compare_entry()?;
                Some(Against {
                    s,
                    spec: &s.build.spec,
                })
            }
        })
    }

    /// `GetCompareNodeColor`: how a node differs, `None` where it does not
    fn node_change(&self, i: usize, other: &Against) -> Option<&'static str> {
        let (spec, c) = (&self.build.spec, other.spec);
        let id = spec.nodes[i].id;
        let k = other.node(id)?;
        let kind = spec.kind(i);
        match (spec.nodes[i].alloc, c.nodes[k].alloc) {
            (false, true) => Some("added"),
            (true, false) => Some("removed"),
            (true, true) if kind == NodeType::Mastery => {
                let dn = |s: &PassiveSpec, i: usize| s.is_tattoo(i).then(|| s.dn(i).to_string());
                let same = spec.mastery_selections.get(id) == c.mastery_selections.get(id)
                    && dn(spec, i) == dn(c, k);
                (!same).then_some("changed")
            }
            (true, true) if kind == NodeType::Socket => {
                (!same_jewel(self.socketed(id), other.jewel(id))).then_some("changed")
            }
            _ => None,
        }
    }

    /// `compareTree`: the nodes and connectors that differ, `added` where
    /// only the other tree has them allocated, `removed` where only this
    /// one, `changed` for another mastery effect or jewel; and the nodes and
    /// connectors allocated there that this tree does not have at all
    pub fn compare_tree(&self, req: &J) -> Result<J> {
        let other = self.against(req)?.ok_or("nothing to compare with")?;
        let (spec, c) = (&*self.build.spec, other.spec);
        let mut nodes = Map::new();
        for (id, &i) in spec.order.iter() {
            if let Some(change) = self.node_change(i, &other) {
                nodes.insert(id.to_string(), json!(change));
            }
        }
        let mut connectors = Vec::new();
        let mut seen = HashSet::new();
        let subs = spec.sub_graphs.iter().flat_map(|(_, sg)| &sg.connectors);
        for &(a, b) in spec.tree.connectors.iter().chain(subs) {
            let (Some(&i1), Some(&i2)) = (spec.index.get(&a), spec.index.get(&b)) else {
                continue;
            };
            let (Some(k1), Some(k2)) = (other.node(a), other.node(b)) else {
                continue;
            };
            let ours = spec.nodes[i1].alloc && spec.nodes[i2].alloc;
            let theirs = c.nodes[k1].alloc && c.nodes[k2].alloc;
            if ours != theirs && seen.insert((a.min(b), a.max(b))) {
                let change = if theirs { "added" } else { "removed" };
                connectors.push((a, b, change));
            }
        }
        connectors.sort_unstable();
        // The other's cluster jewels
        let mut only: Vec<(u32, usize)> = (c.order.iter())
            .map(|(id, &i)| (id, i))
            .filter(|&(id, i)| {
                !spec.index.contains_key(&id)
                    && c.nodes[i].alloc
                    && !matches!(c.kind(i), NodeType::ClassStart | NodeType::AscendClassStart)
            })
            .collect();
        only.sort_by_key(|&(id, _)| id);
        let mut links: Vec<(u32, u32)> = (c.sub_graphs.iter())
            .filter(|(id, _)| spec.sub_graphs.get(*id).is_none())
            .flat_map(|(_, sg)| sg.connectors.iter().copied())
            .filter(|&(a, b)| other.allocated(a) && other.allocated(b))
            .collect();
        links.sort_unstable();
        links.dedup();
        Ok(json!({
            "nodes": super::object(nodes),
            "connectors": connectors,
            "only": {
                "nodes": only.iter().filter_map(|&(_, i)| node_json(c, i)).collect::<Vec<_>>(),
                "connectors": (links.iter())
                    .filter_map(|&(a, b)| connector_json(c, a, b, None))
                    .collect::<Vec<_>>(),
            },
        }))
    }

    /// `addCompareJewelSection` of `AddNodeTooltip`: the other build's
    /// jewel in a socket, `false` without one
    pub(super) fn add_compare_jewel(
        &self,
        tip: &mut Tooltip,
        id: u32,
        other: &Against,
        label: bool,
    ) -> Result<bool> {
        let Some(jewel) = other.jewel(id).filter(|_| other.allocated(id)) else {
            return Ok(false);
        };
        if label {
            tip.add_separator(14.0);
            tip.add_line(14.0, &format!("{}Compared build:", cc("DEXTERITY")));
        }
        // In the other build, but in this one's slot with its label
        let mut own = other.s.clone();
        own.socket_labels.clone_from(&self.socket_labels);
        own.add_item_tooltip(tip, jewel, self.socket_slot(id))?;
        Ok(true)
    }

    /// `AddCompareNodeTooltip`: of a node only the other tree has
    pub(super) fn compare_node_tooltip(&self, id: u32, other: &Against) -> Result<Tooltip> {
        let c = other.spec;
        let i = (other.node(id)).ok_or_else(|| format!("{}no node {id}", super::UPSTREAM_ERROR))?;
        let mut tip = Tooltip::default();
        let name = |tip: &mut Tooltip| {
            tip.header = true;
            tip.add_line(24.0, &format!("^xF8E6CA{}", c.dn(i)));
        };
        if c.kind(i) == NodeType::Socket && c.nodes[i].alloc {
            match other.jewel(id) {
                Some(j) => other.s.add_item_tooltip(&mut tip, j, None)?,
                None => name(&mut tip),
            }
        } else {
            name(&mut tip);
            let sd = c.sd(i);
            if !sd.is_empty() {
                tip.add_line(16.0, "");
            }
            let mods = super::node_tooltip::node_mods(c, i);
            for (k, line) in sd.iter().enumerate() {
                let unsupported = &**line != " "
                    && (mods.get(k)).is_some_and(|m| m.extra.is_some() || m.list.is_none());
                let color = if unsupported { "UNSUPPORTED" } else { "MAGIC" };
                tip.add_line(18.0, &format!("{}{line}", cc(color)));
            }
            if let Some(r) = super::node_tooltip::reminder_text(c, i) {
                tip.add_separator(14.0);
                for line in r {
                    tip.add_line(14.0, &format!("^xA0A080{line}"));
                }
            }
            if let Some(f) = &c.tree_node(i).flavour_text {
                tip.add_separator(14.0);
                for line in f {
                    tip.add_line(18.0, &format!("{}{line}", cc("UNIQUE")));
                }
            }
        }
        tip.add_separator(14.0);
        let line = "This node is only in the compared build";
        tip.add_line(14.0, &format!("{}{line}", cc("DEXTERITY")));
        Ok(tip)
    }
}
