//! Simulation by random draws (`docs/dominio/projecoes-e-fluxo-de-caixa.md`, "Simulação com
//! incerteza").
//!
//! Each year of each run draws the real return of every class with a positive target from
//! a normal distribution (`expected_real_return`, `expected_volatility`), limited to −100%.
//! Classes are independent. The portfolio return of the year is the target-weighted mean
//! (rebalanced once a year), and within the year the projection follows the deterministic
//! rule with the monthly rate of that year.
//!
//! The generator is SplitMix64, written here, and the normal samples come from the
//! Box-Muller transform in decimal arithmetic: the same seed gives the same result.

use std::collections::BTreeMap;

use rust_decimal::{Decimal, MathematicalOps};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::allocation::PolicyTargetInput;
use crate::goal::ScopeBasis;
use crate::projection::{
    ProjectionParams, missing_classes, monthly_rate, project_with, weighted_by_targets,
};

pub const DEFAULT_RUNS: u32 = 1000;
pub const MIN_RUNS: u32 = 100;
pub const MAX_RUNS: u32 = 10_000;
pub const DEFAULT_SEED: u64 = 1;

/// SplitMix64 pseudo-random generator (Steele, Lea and Flood, 2014).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Uniform number in `(0, 1]` from the top 53 bits: `((x >> 11) + 1) / 2^53`.
pub fn unit_from_u64(x: u64) -> Decimal {
    Decimal::from((x >> 11) + 1) / Decimal::from(1u64 << 53)
}

/// Box-Muller: two independent standard normal samples from two uniforms in `(0, 1]`.
pub fn box_muller(u1: Decimal, u2: Decimal) -> (Decimal, Decimal) {
    let radius = (Decimal::from(-2) * u1.ln()).sqrt().unwrap_or_default();
    let angle = Decimal::TWO_PI * u2;
    (radius * angle.cos(), radius * angle.sin())
}

/// Standard normal samples, two per pair of uniforms.
#[derive(Debug, Clone)]
pub struct NormalSampler {
    rng: SplitMix64,
    spare: Option<Decimal>,
}

impl NormalSampler {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: SplitMix64::new(seed),
            spare: None,
        }
    }

    pub fn next_standard(&mut self) -> Decimal {
        if let Some(z) = self.spare.take() {
            return z;
        }
        let u1 = unit_from_u64(self.rng.next_u64());
        let u2 = unit_from_u64(self.rng.next_u64());
        let (z0, z1) = box_muller(u1, u2);
        self.spare = Some(z1);
        z0
    }
}

/// Value at rank `⌈p × n⌉` (1-based) of an ascending list, without interpolation.
pub fn percentile(sorted: &[Decimal], p_pct: u32) -> Decimal {
    if sorted.is_empty() {
        return Decimal::ZERO;
    }
    let n = sorted.len();
    let rank = (p_pct as usize * n).div_ceil(100).clamp(1, n);
    sorted[rank - 1]
}

/// A goal followed by the simulation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimGoal {
    pub goal_id: i64,
    pub basis: ScopeBasis,
    pub target: Decimal,
    /// Months from the start to the goal's desired date.
    pub by_month: Option<u32>,
}

/// Input of [`simulate`]. `params.annual_return_pct` is ignored: each year draws its own.
pub struct SimulationInput<'a> {
    pub params: &'a ProjectionParams,
    pub targets: &'a [PolicyTargetInput],
    pub returns: &'a BTreeMap<String, Decimal>,
    pub volatility: &'a BTreeMap<String, Decimal>,
    pub runs: u32,
    pub seed: u64,
    /// Months reported in the bands.
    pub output_months: &'a [u32],
    pub goals: &'a [SimGoal],
}

/// Percentiles of the real net worth in one month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Band {
    pub month: u32,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub p10: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub p50: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub p90: Decimal,
}

/// How often the runs reach a goal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SimGoalResult {
    pub goal_id: i64,
    /// Share of runs reaching it by the desired date; `None` without a date.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub reach_share_pct: Option<Decimal>,
    /// Median month of reaching it; `None` when fewer than half the runs reach it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_month: Option<u32>,
}

/// Result of [`simulate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulationResult {
    pub runs: u32,
    pub seed: u64,
    pub bands: Vec<Band>,
    pub goals: Vec<SimGoalResult>,
    pub notes: Vec<String>,
}

/// What one run produced: the real net worth at each reported slot, and the month each
/// goal was reached.
struct RunOutcome {
    values: Vec<(usize, Decimal)>,
    reached: Vec<Option<u32>>,
}

/// Shared, read-only state of the runs.
struct Runner<'a, 'b> {
    input: &'a SimulationInput<'b>,
    years: usize,
    contributions: Vec<Decimal>,
    goods: Vec<Decimal>,
    slot_of_month: Vec<Option<usize>>,
}

impl Runner<'_, '_> {
    fn run(&self, seed: u64) -> RunOutcome {
        let input = self.input;
        let hundred = Decimal::ONE_HUNDRED;
        let mut sampler = NormalSampler::new(seed);
        let growth: Vec<Decimal> = (0..self.years)
            .map(|_| {
                let annual = weighted_by_targets(input.targets, |code| {
                    let mean = input.returns.get(code).copied().unwrap_or_default();
                    let volatility = input.volatility.get(code).copied().unwrap_or_default();
                    let z = sampler.next_standard();
                    if volatility.is_zero() {
                        mean
                    } else {
                        (mean + volatility * z).max(-hundred)
                    }
                });
                Decimal::ONE + monthly_rate(annual)
            })
            .collect();
        let mut values = Vec::with_capacity(input.output_months.len());
        let mut reached: Vec<Option<u32>> = vec![None; input.goals.len()];
        let mut investable = input.params.start_investable;
        for (month, goods) in self.goods.iter().enumerate() {
            if month > 0 {
                investable = investable
                    .saturating_mul(growth[(month - 1) / 12])
                    .saturating_add(self.contributions[month - 1]);
            }
            let real = investable.saturating_add(*goods);
            if let Some(slot) = self.slot_of_month[month] {
                values.push((slot, real));
            }
            for (reach, goal) in reached.iter_mut().zip(input.goals) {
                if reach.is_none() && goal.basis.value_of(investable, real) >= goal.target {
                    *reach = Some(month as u32);
                }
            }
        }
        RunOutcome { values, reached }
    }
}

/// Runs the simulation. `Err` lists the classes with a target and no return or volatility.
pub fn simulate(input: &SimulationInput<'_>) -> Result<SimulationResult, Vec<String>> {
    let mut missing = missing_classes(input.targets, input.returns);
    for code in missing_classes(input.targets, input.volatility) {
        if !missing.contains(&code) {
            missing.push(code);
        }
    }
    if !missing.is_empty() {
        return Err(missing);
    }
    let p = input.params;
    let months = p.months as usize;

    // Contributions and goods do not depend on the draws: one deterministic pass gives
    // both, with the same arithmetic as the deterministic projection.
    let base = project_with(p, |_| Decimal::ZERO);
    let mut slot_of_month: Vec<Option<usize>> = vec![None; months + 1];
    for (slot, month) in input.output_months.iter().enumerate() {
        if let Some(entry) = slot_of_month.get_mut(*month as usize) {
            *entry = Some(slot);
        }
    }
    let runner = Runner {
        input,
        years: p.months.div_ceil(12) as usize,
        contributions: base
            .windows(2)
            .map(|w| w[1].contributed - w[0].contributed)
            .collect(),
        goods: base.iter().map(|point| point.goods).collect(),
        slot_of_month,
    };

    // Each run has its own seed, taken in order from a master generator, so the result
    // does not depend on how the runs are split among threads.
    let mut master = SplitMix64::new(input.seed);
    let run_seeds: Vec<u64> = (0..input.runs).map(|_| master.next_u64()).collect();
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, run_seeds.len().max(1));
    let chunk = run_seeds.len().div_ceil(threads).max(1);
    let outcomes: Vec<RunOutcome> = std::thread::scope(|scope| {
        let handles: Vec<_> = run_seeds
            .chunks(chunk)
            .map(|seeds| {
                let runner = &runner;
                scope.spawn(move || {
                    seeds
                        .iter()
                        .map(|seed| runner.run(*seed))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| {
                h.join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });

    let mut values: Vec<Vec<Decimal>> =
        vec![Vec::with_capacity(outcomes.len()); input.output_months.len()];
    let mut reached: Vec<Vec<Option<u32>>> =
        vec![Vec::with_capacity(outcomes.len()); input.goals.len()];
    for outcome in outcomes {
        for (slot, value) in outcome.values {
            values[slot].push(value);
        }
        for (slot, reach) in reached.iter_mut().zip(outcome.reached) {
            slot.push(reach);
        }
    }
    let hundred = Decimal::ONE_HUNDRED;

    let bands = values
        .into_iter()
        .zip(input.output_months)
        .filter(|(v, _)| !v.is_empty())
        .map(|(mut v, month)| {
            v.sort();
            Band {
                month: *month,
                p10: percentile(&v, 10),
                p50: percentile(&v, 50),
                p90: percentile(&v, 90),
            }
        })
        .collect();

    let runs = Decimal::from(input.runs.max(1));
    let goals = reached
        .into_iter()
        .zip(input.goals)
        .map(|(mut months, goal)| {
            let reach_share_pct = goal.by_month.map(|by| {
                let count = months.iter().filter(|m| m.is_some_and(|m| m <= by)).count();
                Decimal::from(count) * hundred / runs
            });
            // Not reaching sorts after every month, so the median rank lands on `None`
            // when fewer than half the runs reach the goal.
            months.sort_by_key(|m| m.unwrap_or(u32::MAX));
            let rank = months.len().div_ceil(2).max(1);
            let median_month = months.get(rank - 1).copied().flatten();
            SimGoalResult {
                goal_id: goal.goal_id,
                reach_share_pct,
                median_month,
            }
        })
        .collect();

    Ok(SimulationResult {
        runs: input.runs,
        seed: input.seed,
        bands,
        goals,
        notes: vec![
            "As classes são sorteadas de forma independente, sem correlação entre elas.".to_string(),
            "A cada ano, o retorno real de cada classe sai de uma distribuição normal com o retorno esperado e a volatilidade das premissas, limitado a −100%, e a carteira é reequilibrada para o alvo uma vez por ano.".to_string(),
        ],
    })
}
