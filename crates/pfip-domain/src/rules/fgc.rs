//! FGC (Fundo Garantidor de Créditos) guarantee rules (`docs/dominio/risco.md`).
//!
//! Verified on 2026-12-08 at the FGC pages listed in [`FgcRuleSet::sources`]:
//! R$ 250,000.00 per person, per institution or conglomerate (principal and income up to
//! the special regime), and a global cap of R$ 1,000,000.00 per person for guarantees
//! paid in each four-year period; investments made up to 2017-12-21 do not count toward
//! the global cap, so this rule set starts on 2017-12-22.

use std::sync::LazyLock;

use jiff::civil::{Date, date};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One dated FGC rule set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FgcRuleSet {
    pub id: String,
    #[schemars(with = "String")]
    pub valid_from: Date,
    /// Limit per person, per institution or conglomerate.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub per_institution_limit: Decimal,
    /// Global cap per person for guarantees paid in each period.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub global_cap: Decimal,
    pub global_cap_period_years: u8,
    /// Date the facts were checked at the sources.
    #[schemars(with = "String")]
    pub verified_on: Date,
    pub sources: Vec<String>,
}

static RULE_SETS: LazyLock<Vec<FgcRuleSet>> = LazyLock::new(|| {
    vec![FgcRuleSet {
        id: "fgc-2017-12-22".to_string(),
        valid_from: date(2017, 12, 22),
        per_institution_limit: Decimal::from(250_000),
        global_cap: Decimal::from(1_000_000),
        global_cap_period_years: 4,
        verified_on: date(2026, 12, 8),
        sources: vec![
            "https://www.fgc.org.br/en/sobre-garantia-fgc".to_string(),
            "https://www.fgc.org.br/en/faq".to_string(),
        ],
    }]
});

/// Every FGC rule set, oldest first.
pub fn fgc_rule_sets() -> &'static [FgcRuleSet] {
    &RULE_SETS
}

/// The rule set in force on `on`, if any.
pub fn fgc_rules_for(on: Date) -> Option<&'static FgcRuleSet> {
    RULE_SETS.iter().rev().find(|r| r.valid_from <= on)
}
