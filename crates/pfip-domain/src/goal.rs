//! Goals (`docs/dominio/projecoes-e-fluxo-de-caixa.md`, "Metas").

use jiff::Unit;
use jiff::civil::Date;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::allocation::PolicyTargetInput;
use crate::error::DomainError;
use crate::money::Currency;
use crate::projection::ProjectionPoint;

/// Fewer recorded months than this make the independence value low confidence.
pub const FI_MIN_CONFIDENT_MONTHS: usize = 3;
/// Months of cash flow averaged for the independence value.
pub const FI_MONTHS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalKind {
    Amount,
    FinancialIndependence,
}

impl GoalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Amount => "amount",
            Self::FinancialIndependence => "financial_independence",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        match value.trim() {
            "amount" => Ok(Self::Amount),
            "financial_independence" => Ok(Self::FinancialIndependence),
            other => Err(DomainError::validation(
                "kind",
                format!("Tipo de meta inválido: '{other}'."),
                "Use amount ou financial_independence.",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    #[default]
    Active,
    Achieved,
    Archived,
}

impl GoalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Achieved => "achieved",
            Self::Archived => "archived",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        match value.trim() {
            "active" => Ok(Self::Active),
            "achieved" => Ok(Self::Achieved),
            "archived" => Ok(Self::Archived),
            other => Err(DomainError::validation(
                "status",
                format!("Situação de meta inválida: '{other}'."),
                "Use active, achieved ou archived.",
            )),
        }
    }
}

/// What a goal is measured on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GoalScope {
    NetWorth,
    Investable,
    /// An allocation class, by code: its value in the investable portfolio.
    Class(String),
}

impl GoalScope {
    pub fn parse(value: &str) -> Result<Self, DomainError> {
        let value = value.trim();
        match value {
            "net_worth" => Ok(Self::NetWorth),
            "investable" => Ok(Self::Investable),
            _ => match value.strip_prefix("class:").map(str::trim) {
                Some(code) if !code.is_empty() => Ok(Self::Class(code.to_string())),
                _ => Err(DomainError::validation(
                    "scope",
                    format!("Escopo de meta inválido: '{value}'."),
                    "Use net_worth, investable ou class:<código da classe>.",
                )),
            },
        }
    }

    pub fn as_string(&self) -> String {
        match self {
            Self::NetWorth => "net_worth".to_string(),
            Self::Investable => "investable".to_string(),
            Self::Class(code) => format!("class:{code}"),
        }
    }

    /// How the scope is read from a projection, or why it cannot be.
    pub fn basis(
        &self,
        targets: &[PolicyTargetInput],
        include_goods: bool,
    ) -> Result<ScopeBasis, ScopeUnavailable> {
        match self {
            Self::Investable => Ok(ScopeBasis::Investable),
            Self::NetWorth if include_goods => Ok(ScopeBasis::NetWorth),
            Self::NetWorth => Err(ScopeUnavailable::GoodsNotIncluded),
            Self::Class(code) => {
                let total: Decimal = targets
                    .iter()
                    .filter(|t| t.target_pct > Decimal::ZERO)
                    .map(|t| t.target_pct)
                    .sum();
                match targets.iter().find(|t| &t.class_code == code) {
                    Some(t) if t.target_pct > Decimal::ZERO && total > Decimal::ZERO => {
                        Ok(ScopeBasis::ClassShare(t.target_pct / total))
                    }
                    _ => Err(ScopeUnavailable::ClassWithoutTarget),
                }
            }
        }
    }
}

/// Why a goal has no projected date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScopeUnavailable {
    /// A net-worth goal needs the projection to include goods.
    GoodsNotIncluded,
    /// The class has no positive target in the policy, so the projection does not hold it.
    ClassWithoutTarget,
}

impl ScopeUnavailable {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GoodsNotIncluded => "goods_not_included",
            Self::ClassWithoutTarget => "class_without_target",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::GoodsNotIncluded => {
                "Meta sobre o patrimônio total só tem data projetada quando a projeção inclui os bens (include_goods, com goods_real_growth)."
            }
            Self::ClassWithoutTarget => {
                "A classe não tem alvo maior que zero na política, e a projeção supõe a carteira no alvo."
            }
        }
    }
}

/// How a scope is read from a projection point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeBasis {
    Investable,
    NetWorth,
    /// Share of the investable portfolio (the class target as a fraction of the targets):
    /// the projection supposes the portfolio kept at target.
    ClassShare(Decimal),
}

impl ScopeBasis {
    pub fn value_at(&self, point: &ProjectionPoint) -> Decimal {
        self.value_of(point.investable, point.real)
    }

    /// The scope value from the investable portfolio and the real net worth.
    pub fn value_of(&self, investable: Decimal, real: Decimal) -> Decimal {
        match self {
            Self::Investable => investable,
            Self::NetWorth => real,
            Self::ClassShare(share) => investable * share,
        }
    }
}

/// A goal as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Goal {
    pub id: i64,
    pub name: String,
    pub kind: GoalKind,
    pub scope: String,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub target_amount: Option<Decimal>,
    pub currency: Currency,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub target_date: Option<Date>,
    pub priority: i64,
    #[serde(default)]
    pub params: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub status: GoalStatus,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

/// An `amount` goal needs a positive value; an independence goal derives its own.
pub fn validate_goal_target(
    kind: GoalKind,
    target_amount: Option<Decimal>,
) -> Result<(), DomainError> {
    match (kind, target_amount) {
        (GoalKind::Amount, Some(v)) if v > Decimal::ZERO => Ok(()),
        (GoalKind::Amount, _) => Err(DomainError::validation(
            "target_amount",
            "Uma meta de valor precisa de target_amount maior que zero, em reais de hoje.",
            "Informe o valor como texto decimal, como \"500000\".",
        )),
        (GoalKind::FinancialIndependence, None) => Ok(()),
        (GoalKind::FinancialIndependence, Some(_)) => Err(DomainError::validation(
            "target_amount",
            "A meta de independência financeira não recebe valor: ele vem da despesa recorrente e da taxa de retirada.",
            "Retire target_amount e defina withdrawal_rate nas premissas da política.",
        )),
    }
}

/// Validates a goal name.
pub fn validate_goal_name(name: &str) -> Result<String, DomainError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(DomainError::validation(
            "name",
            "O nome da meta precisa ter de 1 a 120 caracteres.",
            "Use um nome curto, como \"Reserva para a casa\".",
        ));
    }
    Ok(name.to_string())
}

/// Whole months from `from` to `to` (negative when `to` comes first).
pub fn months_between(from: Date, to: Date) -> i64 {
    from.until((Unit::Month, to))
        .map(|span| i64::from(span.get_months()))
        .unwrap_or_default()
}

/// The derived value of a financial-independence goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiTarget {
    pub amount: Decimal,
    pub annual_expense: Decimal,
    pub months_used: usize,
    pub low_confidence: bool,
}

/// Why the independence value is unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FiUnavailable {
    NoCashflow,
    NoWithdrawalRate,
}

impl FiUnavailable {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoCashflow => "no_cashflow",
            Self::NoWithdrawalRate => "no_withdrawal_rate",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::NoCashflow => {
                "Sem fluxo de caixa registrado, não há despesa recorrente para calcular o valor da independência financeira."
            }
            Self::NoWithdrawalRate => {
                "Sem withdrawal_rate nas premissas, não há como calcular o valor da independência financeira."
            }
        }
    }
}

/// `12 × average monthly recurring expense ÷ withdrawal rate`, over the last
/// [`FI_MONTHS`] of `monthly_recurring_expenses` (oldest first).
pub fn fi_target(
    monthly_recurring_expenses: &[Decimal],
    withdrawal_rate_pct: Option<Decimal>,
) -> Result<FiTarget, FiUnavailable> {
    if monthly_recurring_expenses.is_empty() {
        return Err(FiUnavailable::NoCashflow);
    }
    let rate = withdrawal_rate_pct
        .filter(|r| *r > Decimal::ZERO)
        .ok_or(FiUnavailable::NoWithdrawalRate)?;
    let start = monthly_recurring_expenses.len().saturating_sub(FI_MONTHS);
    let used = &monthly_recurring_expenses[start..];
    let average = used.iter().copied().sum::<Decimal>() / Decimal::from(used.len());
    let annual_expense = average * Decimal::from(12);
    Ok(FiTarget {
        amount: annual_expense * Decimal::ONE_HUNDRED / rate,
        annual_expense,
        months_used: used.len(),
        low_confidence: used.len() < FI_MIN_CONFIDENT_MONTHS,
    })
}
