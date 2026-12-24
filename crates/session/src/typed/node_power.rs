//! `nodePower`: `CalcsTab:PowerBuilder` with the tree tab's power stat, as
//! the heat map shows it, and the same search split over several sessions
//! of one build, as the browser's workers run it: each lists the search's
//! calculations (`nodePowerStart`) and makes some of them
//! (`nodePowerPart`), and one makes the answer from all their numbers
//! (`nodePowerFinish`). `nodePower`'s own answer is the same, bit for bit.
//!
//! In sync with upstream `a69391d6daaaea1aaf8054668a094aad88dd7eaa`.

use super::{Result, TypedSession, num, object};
use engine::calculator::{KeptCalculator, MiscCalculator};
use engine::power::{self, Job, NodePowers, PowerOptions, power_stats};
use serde_json::{Map, Value as J, json};
use std::sync::Arc;

/// A search, of the build as it was when it started
pub(super) struct PowerRun<'t> {
    calc: KeptCalculator<'t>,
    opts: PowerOptions,
    jobs: Vec<Job>,
    /// Whether the cluster notables were asked for
    cluster: bool,
}

impl TypedSession<'_> {
    /// The search of the tree tab's power stat of this index (1-based),
    /// and of the cluster notables `cluster` names (by id) when given
    fn power_options(&self, index: f64, cluster: &Option<Vec<u32>>) -> PowerOptions {
        PowerOptions {
            stat: power_stats()
                .into_iter()
                .filter(|s| !s.ignore_for_nodes)
                .nth((index as usize).wrapping_sub(1)),
            max_depth: self.tree_tab.max_depth,
            cluster_nodes: cluster.clone().unwrap_or_default(),
        }
    }

    /// `nodePower`: the powers `CalcsTab:PowerBuilder()` leaves on the
    /// spec's nodes and in `powerMax`, and on the cluster notables
    /// `cluster` names (by id) when given
    pub fn node_power(&self, index: f64, cluster: Option<Vec<u32>>) -> Result<J> {
        let data = self.data.calc_data();
        let calc = MiscCalculator::new(&self.build, &data)?;
        let opts = self.power_options(index, &cluster);
        let p = power::node_power(&calc, &opts)?;
        Ok(power_json(&p, &opts, cluster.is_some()))
    }

    /// `nodePowerStart`: lists the calculations of `nodePower`, for the
    /// parts; their count
    pub fn node_power_start(&mut self, index: f64, cluster: Option<Vec<u32>>) -> Result<J> {
        self.power_run = None;
        let data = self.data.calc_data();
        let calc = MiscCalculator::new(&self.build, &data)?;
        let opts = self.power_options(index, &cluster);
        let jobs = power::power_jobs(&calc, &opts)?;
        let count = jobs.len();
        self.power_run = Some(Arc::new(PowerRun {
            calc: KeptCalculator::new(calc),
            opts,
            jobs,
            cluster: cluster.is_some(),
        }));
        Ok(json!({ "jobs": count }))
    }

    fn power_run(&self) -> Result<&PowerRun<'_>> {
        Ok(self.power_run.as_ref().ok_or("no node power started")?)
    }

    /// `nodePowerPart`: the calculations `from` to `to` (0-based, `to`
    /// left out) of the search started. Their numbers are text to join in
    /// order: 16 hexadecimal digits each, the bits of the float, which a
    /// JSON number would not keep.
    pub fn node_power_part(&self, from: usize, to: usize) -> Result<J> {
        let run = self.power_run()?;
        let jobs = run.jobs.get(from..to).ok_or("no such calculations")?;
        let data = self.data.calc_data();
        let values = power::measure_jobs(&run.calc.calculator(&data), &run.opts, jobs)?;
        let text: String = values
            .iter()
            .map(|v| format!("{:016x}", v.to_bits()))
            .collect();
        Ok(json!({ "values": text }))
    }

    /// `nodePowerFinish`: `nodePower`'s answer, from the numbers of every
    /// part in order; the search is over
    pub fn node_power_finish(&mut self, values: &str) -> Result<J> {
        let run = self.power_run.take().ok_or("no node power started")?;
        let values = values
            .as_bytes()
            .chunks(16)
            .map(|c| {
                std::str::from_utf8(c)
                    .ok()
                    .filter(|t| t.len() == 16)
                    .and_then(|t| u64::from_str_radix(t, 16).ok())
                    .map(f64::from_bits)
            })
            .collect::<Option<Vec<f64>>>()
            .ok_or("not the parts' numbers")?;
        let data = self.data.calc_data();
        let calc = run.calc.calculator(&data);
        let p = power::node_power_from(&calc, &run.opts, &run.jobs, &values)?;
        Ok(power_json(&p, &run.opts, run.cluster))
    }
}

fn power_json(p: &NodePowers, opts: &PowerOptions, cluster: bool) -> J {
    let combined = opts.stat.as_ref().is_none_or(|s| s.stat.is_none());
    let opt = |v: Option<f64>| v.map_or(J::Null, num);
    let mut nodes = Map::new();
    for (id, n) in &p.nodes {
        let w = &n.power;
        if w.single_stat.is_none() && w.offence.is_none() && w.defence.is_none() {
            continue;
        }
        let mut o = Map::new();
        for (k, v) in [
            ("single", w.single_stat),
            ("offence", w.offence),
            ("defence", w.defence),
            ("path", w.path_power),
        ] {
            if let Some(v) = v {
                o.insert(k.into(), num(v));
            }
        }
        nodes.insert(id.to_string(), J::Object(o));
    }
    let m = &p.max;
    let max = [
        ("single", m.single_stat),
        ("offence", m.offence),
        ("defence", m.defence),
        ("offencePerPoint", m.offence_per_point),
        ("defencePerPoint", m.defence_per_point),
    ];
    let max: Map<String, J> = max
        .iter()
        .map(|(k, v)| (k.to_string(), opt(Some(*v))))
        .collect();
    let mut out = json!({ "combined": combined, "max": object(max), "nodes": object(nodes) });
    if cluster {
        let c: Map<String, J> = p
            .cluster
            .iter()
            .filter_map(|(id, w)| Some((id.to_string(), json!({ "single": num(w.single_stat?) }))))
            .collect();
        out["cluster"] = object(c);
    }
    out
}
