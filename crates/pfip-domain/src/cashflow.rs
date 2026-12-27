use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ledger::{EntryType, LedgerEntry};
use crate::money::{canonical_decimal, round_output_2};

/// User-recorded monthly cashflow figures (`cashflow_month`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CashflowMonthInput {
    pub month: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub income: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub expenses: Decimal,
    #[serde(default, with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub extraordinary_income: Decimal,
    #[serde(default, with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub extraordinary_expenses: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Monthly cashflow combined with ledger-derived net contribution and passive income.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CashflowMonthMetrics {
    pub month: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub income: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub expenses: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub extraordinary_income: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub extraordinary_expenses: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub savings: Decimal,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub savings_rate_pct: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net_contribution: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub difference: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub passive_income: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Trailing 12-month summary metrics for cashflow and passive income coverage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CashflowSummaryMetrics {
    pub months_recorded: usize,
    pub low_confidence_averages: bool,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub recurring_expenses_12m_avg: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub passive_income_12m_avg: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub expense_coverage_pct: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub avg_monthly_net_contribution_12m: Option<Decimal>,
}

/// Validates a `AAAA-MM` month string and all cashflow non-negativity / subset invariants.
pub fn validate_cashflow_month(input: &CashflowMonthInput) -> Result<(), DomainError> {
    if !is_valid_year_month(&input.month) {
        return Err(DomainError::validation(
            "month",
            format!("Mês inválido: '{}'.", input.month),
            "Use o formato AAAA-MM com mês entre 01 e 12 (por exemplo, '2026-12').",
        ));
    }

    if input.income < Decimal::ZERO {
        return Err(DomainError::validation(
            "income",
            format!(
                "A receita mensal não pode ser negativa ({}).",
                canonical_decimal(input.income)
            ),
            "Informe uma receita maior ou igual a zero.",
        ));
    }

    if input.expenses < Decimal::ZERO {
        return Err(DomainError::validation(
            "expenses",
            format!(
                "A despesa mensal não pode ser negativa ({}).",
                canonical_decimal(input.expenses)
            ),
            "Informe uma despesa maior ou igual a zero.",
        ));
    }

    if input.extraordinary_income < Decimal::ZERO {
        return Err(DomainError::validation(
            "extraordinary_income",
            format!(
                "A receita extraordinária não pode ser negativa ({}).",
                canonical_decimal(input.extraordinary_income)
            ),
            "Informe uma receita extraordinária maior ou igual a zero.",
        ));
    }

    if input.extraordinary_expenses < Decimal::ZERO {
        return Err(DomainError::validation(
            "extraordinary_expenses",
            format!(
                "A despesa extraordinária não pode ser negativa ({}).",
                canonical_decimal(input.extraordinary_expenses)
            ),
            "Informe uma despesa extraordinária maior ou igual a zero.",
        ));
    }

    if input.extraordinary_income > input.income {
        return Err(DomainError::validation(
            "extraordinary_income",
            format!(
                "A receita extraordinária ({}) não pode ser maior que a receita total ({}).",
                canonical_decimal(input.extraordinary_income),
                canonical_decimal(input.income)
            ),
            "A receita extraordinária é uma parcela da receita total do mês.",
        ));
    }

    if input.extraordinary_expenses > input.expenses {
        return Err(DomainError::validation(
            "extraordinary_expenses",
            format!(
                "A despesa extraordinária ({}) não pode ser maior que a despesa total ({}).",
                canonical_decimal(input.extraordinary_expenses),
                canonical_decimal(input.expenses)
            ),
            "A despesa extraordinária é uma parcela da despesa total do mês.",
        ));
    }

    Ok(())
}

fn is_valid_year_month(month: &str) -> bool {
    let bytes = month.as_bytes();
    if bytes.len() != 7 || bytes[4] != b'-' {
        return false;
    }
    let year_str = &month[0..4];
    let month_str = &month[5..7];
    if !year_str.bytes().all(|b| b.is_ascii_digit())
        || !month_str.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let Ok(year) = year_str.parse::<u16>() else {
        return false;
    };
    let Ok(m) = month_str.parse::<u8>() else {
        return false;
    };
    year >= 1900 && (1..=12).contains(&m)
}

/// Builds a [`CashflowMonthMetrics`] row from a recorded month input and ledger-derived flows.
pub fn compute_cashflow_month_metrics(
    input: &CashflowMonthInput,
    net_contribution: Decimal,
    passive_income: Decimal,
) -> CashflowMonthMetrics {
    let raw_savings = input.income - input.expenses;
    let savings = round_output_2(raw_savings);
    let savings_rate_pct = if input.income > Decimal::ZERO {
        Some(round_output_2(
            (raw_savings * Decimal::from(100)) / input.income,
        ))
    } else {
        None
    };
    let net_contrib_2 = round_output_2(net_contribution);
    let difference = round_output_2(raw_savings - net_contribution);
    let passive_2 = round_output_2(passive_income);

    CashflowMonthMetrics {
        month: input.month.clone(),
        income: round_output_2(input.income),
        expenses: round_output_2(input.expenses),
        extraordinary_income: round_output_2(input.extraordinary_income),
        extraordinary_expenses: round_output_2(input.extraordinary_expenses),
        savings,
        savings_rate_pct,
        net_contribution: net_contrib_2,
        difference,
        passive_income: passive_2,
        notes: input.notes.clone(),
    }
}

/// Computes `(net_contribution_brl, passive_income_brl)` for active (non-voided) ledger entries
/// occurring in `month` (`AAAA-MM`).
///
/// Foreign-currency entries are converted to BRL via `net_amount * fx_rate.unwrap_or(1)`.
///
/// - `net_contribution = buys + subscriptions + deposits - sells - redemptions - withdrawals
///   - amortizations - cash_income`
/// - `passive_income = dividends + jcp + fund_distributions + interest + lending fees`
pub fn compute_monthly_ledger_flows(entries: &[LedgerEntry], month: &str) -> (Decimal, Decimal) {
    let mut net_contribution = Decimal::ZERO;
    let mut passive_income = Decimal::ZERO;

    for entry in entries {
        if entry.is_voided() {
            continue;
        }
        let entry_month = format!("{:04}-{:02}", entry.date.year(), entry.date.month());
        if entry_month != month {
            continue;
        }

        let amount_brl = if entry.currency.is_brl() {
            entry.net_amount
        } else {
            entry.net_amount * entry.fx_rate.unwrap_or(Decimal::ONE)
        };

        match entry.entry_type {
            EntryType::Buy | EntryType::Subscription | EntryType::Deposit => {
                net_contribution += amount_brl;
            }
            EntryType::Sell
            | EntryType::Redemption
            | EntryType::Withdrawal
            | EntryType::Amortization => {
                net_contribution -= amount_brl;
            }
            EntryType::Dividend
            | EntryType::Jcp
            | EntryType::FundDistribution
            | EntryType::Interest
            | EntryType::LendingFee => {
                passive_income += amount_brl;
                net_contribution -= amount_brl;
            }
            EntryType::OpeningPosition
            | EntryType::Reward
            | EntryType::Split
            | EntryType::ReverseSplit
            | EntryType::BonusShares
            | EntryType::SymbolChange
            | EntryType::TransferOut
            | EntryType::TransferIn
            | EntryType::FxConversion
            | EntryType::Fee
            | EntryType::TaxWithheld
            | EntryType::ComeCotas
            | EntryType::Adjustment => {}
        }
    }

    (
        round_output_2(net_contribution),
        round_output_2(passive_income),
    )
}

/// Computes trailing 12-month averages for recurring expenses (`expenses - extraordinary_expenses`),
/// passive income, net contribution, and `expense_coverage_pct`.
///
/// Sets `low_confidence_averages = true` when fewer than 3 months are recorded.
pub fn compute_cashflow_summary(months: &[CashflowMonthMetrics]) -> CashflowSummaryMetrics {
    let months_recorded = months.len();
    let low_confidence_averages = months_recorded < 3;

    if months.is_empty() {
        return CashflowSummaryMetrics {
            months_recorded: 0,
            low_confidence_averages: true,
            recurring_expenses_12m_avg: None,
            passive_income_12m_avg: None,
            expense_coverage_pct: None,
            avg_monthly_net_contribution_12m: None,
        };
    }

    let mut ordered: Vec<&CashflowMonthMetrics> = months.iter().collect();
    ordered.sort_by(|a, b| a.month.cmp(&b.month));
    let start = ordered.len().saturating_sub(12);
    let trailing = &ordered[start..];
    let count = Decimal::from(trailing.len() as u64);

    let recurring_exp_sum: Decimal = trailing
        .iter()
        .map(|m| m.expenses - m.extraordinary_expenses)
        .sum();
    let passive_sum: Decimal = trailing.iter().map(|m| m.passive_income).sum();
    let net_contrib_sum: Decimal = trailing.iter().map(|m| m.net_contribution).sum();

    let recurring_expenses_12m_avg = Some(round_output_2(recurring_exp_sum / count));
    let passive_income_12m_avg = Some(round_output_2(passive_sum / count));
    let avg_monthly_net_contribution_12m = Some(round_output_2(net_contrib_sum / count));

    let expense_coverage_pct = if recurring_exp_sum > Decimal::ZERO {
        Some(round_output_2(
            (passive_sum * Decimal::from(100)) / recurring_exp_sum,
        ))
    } else {
        None
    };

    CashflowSummaryMetrics {
        months_recorded,
        low_confidence_averages,
        recurring_expenses_12m_avg,
        passive_income_12m_avg,
        expense_coverage_pct,
        avg_monthly_net_contribution_12m,
    }
}
