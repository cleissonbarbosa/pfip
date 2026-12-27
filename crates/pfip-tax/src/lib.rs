//! Tax assessment for PFIP (`docs/dominio/impostos.md`,
//! `docs/roadmap/especificacoes/fase-7-impostos.md`).
//!
//! Pure and deterministic: every function receives the ledger entries, the realized gains
//! of the reprocessing and the dated rule sets, and returns numbers. Nothing here reads a
//! clock, a database or the network. Rates, limits and codes come only from
//! [`rules::TaxRuleSet`].
//!
//! The result supports the person's own check and the conversation with the accountant.
//! It is never a filed return.

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

pub mod annual;
pub mod category;
pub mod context;
pub mod darf;
pub mod estimate;
pub mod foreign;
pub mod income;
pub mod monthly;
pub mod output;
pub mod period;
pub mod review;
pub mod rules;

pub use annual::{
    AnnualExtras, AssetItem, BalanceAccountResult, CryptoMonthRow, DeclaredValue, IncomeBlock,
    IncomeBlockItem, LossBalance, MinimumTaxComponents, PositionAt, TaxYearReport,
    VariableIncomeCategory, VariableIncomeRow, annual_report, balance_account_result, positions_at,
};
pub use category::{
    ExchangeLine, TaxCategory, classify_sale, is_crypto_fee_in_kind, is_crypto_kind,
    is_exchange_kind, is_regressive_fixed_income,
};
pub use context::{LossCarryforward, TaxContext, TaxError, TaxPayment, truncate_cents};
pub use darf::{Darf, DarfPayment, DarfStatus, DarfTax, darf_due_date, derive_darfs};
pub use estimate::{
    EstimateRegime, MonthEffect, SaleEstimate, SaleRequest, SalesEstimate, SalesEstimateItem,
    estimate_sale, estimate_sales,
};
pub use foreign::{
    ForeignCreditItem, ForeignYearAssessment, assess_foreign_years, foreign_assessment_row,
};
pub use income::{
    ComeCotasItem, IncomeBlockKind, IncomeClassification, IncomeItem, WithholdingCheck,
    classify_income,
};
pub use monthly::{
    AssessmentRow, CategoryAssessment, CryptoReporting, Exemption, IrrfAssessment, LineAssessment,
    MonthAssessment, TaxOperation, assess_months, assessment_rows,
};
pub use output::RoundOutput;
pub use period::{Month, Period, months_between, parse_year};
pub use review::ReviewReason;
pub use rules::{
    AssetCodeRule, CodeStatus, TaxRuleSet, first_rules_date, known_revenue_codes,
    tax_of_revenue_code, tax_rule_sets, tax_rules_for, tax_rules_for_month, tax_rules_for_year,
};

/// The fixed notice every assessment carries.
pub const DISCLAIMER: &str = "Apuração de apoio, calculada a partir dos lançamentos registrados. Confira com os informes de rendimentos, as notas de corretagem e o seu contador antes de pagar ou declarar. A plataforma não entrega declaração nem emite DARF.";
