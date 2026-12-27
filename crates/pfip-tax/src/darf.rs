//! DARFs (`fase-7-impostos.md`, section 2.6). A DARF is a pair of period and tax. It is
//! never stored: it comes out of the assessments and of the recorded payments.

use jiff::civil::Date;
use pfip_domain::BusinessCalendar;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::context::TaxContext;
use crate::monthly::MonthAssessment;
use crate::period::Month;
use crate::rules::{TaxRuleSet, tax_rules_for, tax_rules_for_month};

/// The tax a DARF pays.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DarfTax {
    /// Renda variável na bolsa brasileira: ações, ETFs, BDRs, FIIs e Fiagros.
    Exchange,
    /// Ganho de capital com criptoativos em custódia brasileira.
    Crypto,
}

impl DarfTax {
    pub const ALL: [DarfTax; 2] = [DarfTax::Exchange, DarfTax::Crypto];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exchange => "exchange",
            Self::Crypto => "crypto",
        }
    }

    /// Name shown to the person.
    pub fn label(self) -> &'static str {
        match self {
            Self::Exchange => "Renda variável na bolsa",
            Self::Crypto => "Ganho de capital com criptoativos",
        }
    }
}

/// Situation of a DARF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DarfStatus {
    /// Abaixo do valor mínimo: não é pago, e o valor passa ao período seguinte.
    Waived,
    /// A pagar.
    Due,
    /// Pago.
    Paid,
}

impl DarfStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waived => "waived",
            Self::Due => "due",
            Self::Paid => "paid",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Waived, Self::Due, Self::Paid]
            .into_iter()
            .find(|s| s.as_str() == text)
    }
}

/// A payment matched to a DARF.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DarfPayment {
    pub id: i64,
    #[schemars(with = "String")]
    pub paid_on: Date,
    pub revenue_code: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount_brl: Decimal,
}

/// One DARF: what a period owes of one tax.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Darf {
    /// Período de apuração, `AAAA-MM`.
    #[schemars(with = "String")]
    pub period: Month,
    pub tax: DarfTax,
    /// Código de receita. Num DARF a pagar, o código em vigor hoje; nos demais, o do período.
    pub revenue_code: String,
    pub label: String,
    /// Imposto do período.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount_brl: Decimal,
    /// Soma dos períodos anteriores que ficaram abaixo do mínimo e não foram pagos.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub carried_in_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub paid_brl: Decimal,
    /// O que falta pagar. Zero num DARF dispensado ou pago.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub balance_brl: Decimal,
    #[schemars(with = "String")]
    pub due_date: Date,
    pub status: DarfStatus,
    /// Passou do vencimento com saldo. Há multa e juros, que a plataforma não calcula.
    pub overdue: bool,
    pub payments: Vec<DarfPayment>,
}

/// Due date of the DARF of a period: the last business day of the following month. When
/// that month is December, the last business day of the year does not count.
pub fn darf_due_date(period: Month, rules: &TaxRuleSet, calendar: &BusinessCalendar) -> Date {
    let due_month = period.next();
    let last = calendar.business_day_on_or_before(due_month.last_day());
    if due_month.month == 12 && rules.darf.skip_last_business_day_of_year {
        calendar.previous_business_day(last)
    } else {
        last
    }
}

/// The DARFs of the assessed months, oldest first. `months` must start at the first month
/// with rules, so that the amounts below the minimum accumulate from the beginning.
pub fn derive_darfs(
    ctx: &TaxContext<'_>,
    months: &[MonthAssessment],
    calendar: &BusinessCalendar,
    today: Date,
) -> Vec<Darf> {
    let mut darfs = Vec::new();
    for tax in DarfTax::ALL {
        let mut carried = Decimal::ZERO;
        for month in months {
            let Some(rules) = tax_rules_for_month(month.month) else {
                continue;
            };
            let amount = match tax {
                DarfTax::Exchange => month.exchange_tax_due_brl,
                DarfTax::Crypto => month.crypto_tax_due_brl,
            };
            let payments: Vec<DarfPayment> = ctx
                .payments
                .iter()
                .filter(|p| p.period == month.month && p.tax == tax)
                .map(|p| DarfPayment {
                    id: p.id,
                    paid_on: p.paid_on,
                    revenue_code: p.revenue_code.clone(),
                    amount_brl: p.amount,
                })
                .collect();
            if amount <= Decimal::ZERO && payments.is_empty() {
                continue;
            }

            let carried_in = carried;
            let total = amount + carried_in;
            let paid: Decimal = payments.iter().map(|p| p.amount_brl).sum();
            let open = (total - paid).max(Decimal::ZERO);
            let (status, balance) = if open.is_zero() {
                carried = Decimal::ZERO;
                (DarfStatus::Paid, Decimal::ZERO)
            } else if total < rules.darf.minimum {
                carried = open;
                (DarfStatus::Waived, Decimal::ZERO)
            } else {
                carried = Decimal::ZERO;
                (DarfStatus::Due, open)
            };
            let due_date = darf_due_date(month.month, rules, calendar);
            let code_rules = if status == DarfStatus::Due {
                tax_rules_for(today).unwrap_or(rules)
            } else {
                rules
            };
            darfs.push(Darf {
                period: month.month,
                tax,
                revenue_code: code_rules.darf_code(tax).to_string(),
                label: tax.label().to_string(),
                amount_brl: amount,
                carried_in_brl: carried_in,
                total_brl: total,
                paid_brl: paid,
                balance_brl: balance,
                due_date,
                status,
                overdue: status == DarfStatus::Due && today > due_date,
                payments,
            });
        }
    }
    darfs.sort_by_key(|d| (d.period, d.tax));
    darfs
}
