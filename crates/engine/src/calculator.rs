//! Calculators: `calcs.getMiscCalculator` (`Modules/Calcs.lua`), the
//! calculation of a build with an override (allocated or deallocated
//! nodes, another item in a slot, a flask toggled, ...), which node power
//! and the item, gem and config comparisons compare with the build's own.
//!
//! In sync with upstream `440bbac6f362c08eaa53d3488f64f2a9e95ee645`.

use crate::actor::OutVal;
use crate::build::Build;
use crate::calc_cache::{Cache, Recalculator};
use crate::calc_env::{CalcData, CalcMode, init_env_with};
use crate::calc_override::Override;
use crate::calc_perform::{PerformInput, Result, perform};
use crate::calcs::{FullDps, FullDpsSkill, Output, calc_full_dps_with};
use crate::mods::Sym;
use std::collections::BTreeSet;
use std::sync::Arc;

/// A calculator's results: `env.player.output`, and the main skill's
/// minion's (`output.Minion`)
#[derive(Clone, Debug)]
pub struct CalcOutput {
    pub player: Output,
    pub minion: Option<Output>,
}

impl CalcOutput {
    pub fn num(&self, k: &str) -> Option<f64> {
        self.player.get(&Sym::new(k)).and_then(OutVal::num)
    }

    pub fn minion_num(&self, k: &str) -> Option<f64> {
        self.minion
            .as_ref()?
            .get(&Sym::new(k))
            .and_then(OutVal::num)
    }

    /// The Full DPS results as upstream sets them on the output
    fn set_full_dps(&mut self, full: &FullDps) {
        let skills = full.skills.iter().map(FullDpsSkill::out_val).collect();
        let mut set = |k: &str, v| {
            self.player.insert(Sym::new(k), v);
        };
        set("SkillDPS", OutVal::List(Arc::new(skills)));
        set("FullDPS", OutVal::Num(full.combined_dps));
        set("FullDotDPS", OutVal::Num(full.total_dot_dps));
    }
}

/// `calcs.initEnv(build, "CALCULATOR", override)` and `calcs.perform(env)`
/// on the calculator's cache, which it gives back with the passives items
/// grant (`env.grantedPassives`)
fn calculate(
    build: &Build,
    data: &CalcData,
    ovr: &Override,
    cache: Cache,
) -> Result<(CalcOutput, Cache, BTreeSet<u32>)> {
    let mut b = build.clone();
    let mode = CalcMode::Calculator;
    let base = mode.buff_mode(&b);
    let env = init_env_with(&mut b, data, mode, base, ovr)?;
    let granted = env.setup.tree.granted_passives.clone();
    let recalc = Recalculator::new(&b, data, mode)
        .with_override(ovr)
        .with_cache(cache);
    let mut input = PerformInput::new(&b, data, false)?;
    input.recalc = Some(&recalc);
    let (player, minion) = perform(env, input)?.finish_owned()?;
    Ok((CalcOutput { player, minion }, recalc.into_cache(), granted))
}

/// `calcs.getMiscCalculator(build)`.
///
/// Upstream's calculators share the results of other skills' calculations
/// (`GlobalCache`), and some lookups (Saviour's mirages, ...) take a
/// cached result without calculating it again: each calculation here
/// starts from the cache of the build's own calculation, so calculations
/// are independent of each other.
pub struct MiscCalculator<'a, 't> {
    build: Build<'t>,
    data: &'a CalcData<'a>,
    base: CalcOutput,
    cache: Cache,
    used_full_dps: bool,
    granted_passives: BTreeSet<u32>,
}

impl<'a, 't> MiscCalculator<'a, 't> {
    /// The calculator of a build after its sidebar's and Calcs tab's
    /// calculations, with the build's own calculation
    pub fn new(build: &Build<'t>, data: &'a CalcData<'a>) -> Result<Self> {
        let none = Override::default();
        let (mut base, cache, granted_passives) = calculate(build, data, &none, Cache::new())?;
        let mode = CalcMode::Calculator.buff_mode(build);
        let (full, cache) = calc_full_dps_with(build, data, mode, &none, cache)?;
        let used_full_dps = !full.skills.is_empty();
        if used_full_dps {
            base.set_full_dps(&full);
        }
        Ok(MiscCalculator {
            build: build.clone(),
            data,
            base,
            cache,
            used_full_dps,
            granted_passives,
        })
    }

    /// The build's own calculation (`calcBase`)
    pub fn base(&self) -> &CalcOutput {
        &self.base
    }

    pub fn build(&self) -> &Build<'t> {
        &self.build
    }

    /// The passives items grant (`env.grantedPassives`)
    pub fn granted_passives(&self) -> &BTreeSet<u32> {
        &self.granted_passives
    }

    /// `calcFunc(override, useFullDPS)`: with `full_dps` (`useFullDPS ~=
    /// false or build.viewMode == "TREE"`), the Full DPS is calculated again
    /// when the build has Full DPS skills
    pub fn calculate(&self, ovr: &Override, full_dps: bool) -> Result<CalcOutput> {
        self.calculate_on(&self.build, ovr, full_dps)
    }

    /// `calcFunc` with `override.spec`: the calculation on another spec
    /// of the build, from the calculator's cache
    pub fn calculate_on_spec(
        &self,
        spec: std::sync::Arc<crate::spec::PassiveSpec<'t>>,
        ovr: &Override,
        full_dps: bool,
    ) -> Result<CalcOutput> {
        let mut build = self.build.clone();
        build.spec = spec;
        self.calculate_on(&build, ovr, full_dps)
    }

    /// `calcFunc` on a copy of the build changed in ways [`Override`] does
    /// not hold (an item outside the items tab), from the calculator's cache
    pub fn calculate_on(
        &self,
        build: &Build<'t>,
        ovr: &Override,
        full_dps: bool,
    ) -> Result<CalcOutput> {
        let (mut out, cache, _) = calculate(build, self.data, ovr, self.cache.clone())?;
        if full_dps && self.used_full_dps {
            let mode = CalcMode::Calculator.buff_mode(build);
            let (full, _) = calc_full_dps_with(build, self.data, mode, ovr, cache)?;
            out.set_full_dps(&full);
        }
        Ok(out)
    }
}

/// A calculator apart from the game data it borrows, to keep between
/// requests: the build as it was, its own calculation and cache
#[derive(Clone)]
pub struct KeptCalculator<'t> {
    build: Build<'t>,
    base: CalcOutput,
    cache: Cache,
    used_full_dps: bool,
    granted_passives: BTreeSet<u32>,
}

impl<'t> KeptCalculator<'t> {
    pub fn new(calc: MiscCalculator<'_, 't>) -> Self {
        KeptCalculator {
            build: calc.build,
            base: calc.base,
            cache: calc.cache,
            used_full_dps: calc.used_full_dps,
            granted_passives: calc.granted_passives,
        }
    }

    /// The calculator again, on the same game data
    pub fn calculator<'a>(&self, data: &'a CalcData<'a>) -> MiscCalculator<'a, 't> {
        let kept = self.clone();
        MiscCalculator {
            build: kept.build,
            data,
            base: kept.base,
            cache: kept.cache,
            used_full_dps: kept.used_full_dps,
            granted_passives: kept.granted_passives,
        }
    }
}
