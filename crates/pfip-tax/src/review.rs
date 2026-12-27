//! Reasons that mark an assessment "a conferir" (`fase-7-impostos.md`, section 2.11).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One reason why a result must be checked before it is used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewReason {
    /// Código estável do motivo (`incomplete_history`, `irrf_not_recorded`...).
    pub code: String,
    /// Explicação para a pessoa.
    pub message: String,
    /// A que o motivo se refere: contas, lançamentos ou a questão em aberto.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refers_to: Vec<String>,
}

impl ReviewReason {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            refers_to: Vec::new(),
        }
    }

    pub fn referring_to(mut self, refers_to: Vec<String>) -> Self {
        self.refers_to = refers_to;
        self
    }
}

pub const INCOMPLETE_HISTORY: &str = "incomplete_history";
pub const RULES_NOT_REVERIFIED: &str = "rules_not_reverified";
pub const RULE_UNVERIFIED: &str = "rule_unverified";
pub const LOSS_BEFORE_RULES_UNKNOWN: &str = "loss_before_rules_unknown";
pub const IRRF_NOT_RECORDED: &str = "irrf_not_recorded";
pub const REDEMPTION_NOT_ASSESSED: &str = "redemption_not_assessed";
pub const STOCK_LIMIT_DAY_TRADE: &str = "stock_limit_day_trade";
pub const SETTLEMENT_NEXT_MONTH: &str = "settlement_next_month";
pub const HIGHER_BRACKET: &str = "higher_bracket";
pub const CRYPTO_LIMIT_FOREIGN_SALES: &str = "crypto_limit_foreign_sales";
pub const REWARD_NOT_ASSESSED: &str = "reward_not_assessed";
pub const FOREIGN_TAX_CREDIT: &str = "foreign_tax_credit";
pub const FX_BUY_RATE_MISSING: &str = "fx_buy_rate_missing";
pub const ADJUSTMENT_IN_PERIOD: &str = "adjustment_in_period";
pub const CODE_UNVERIFIED: &str = "code_unverified";
pub const WITHHOLDING_MISMATCH: &str = "withholding_mismatch";
/// A network fee paid in the crypto asset itself (`fase-8-conexoes-automaticas.md`,
/// section 2.5), whose tax treatment is the open question Q-82.
pub const CRYPTO_FEE_IN_KIND: &str = "crypto_fee_in_kind";

/// The open question behind [`CRYPTO_FEE_IN_KIND`].
pub const CRYPTO_FEE_IN_KIND_QUESTION: &str = "Q-82";

/// The reason of a period with network fees paid in a crypto asset: the question, then the
/// fee entries.
pub fn crypto_fee_in_kind(entry_ids: impl IntoIterator<Item = i64>) -> ReviewReason {
    let mut refers_to = vec![CRYPTO_FEE_IN_KIND_QUESTION.to_string()];
    refers_to.extend(entry_ids.into_iter().map(|id| format!("entry:{id}")));
    ReviewReason::new(
        CRYPTO_FEE_IN_KIND,
        "Há taxa de rede paga no próprio criptoativo no período. Ela reduz a quantidade sem gerar resultado, e não se confirmou em fonte oficial se é alienação para o imposto, nem com que custo.",
    )
    .referring_to(refers_to)
}

/// Adds `reason` unless the list already has one with the same code and references.
pub fn push_unique(list: &mut Vec<ReviewReason>, reason: ReviewReason) {
    if !list
        .iter()
        .any(|r| r.code == reason.code && r.refers_to == reason.refers_to)
    {
        list.push(reason);
    }
}

/// Adds every reason of `more` that `list` does not have yet.
pub fn merge(list: &mut Vec<ReviewReason>, more: &[ReviewReason]) {
    for reason in more {
        push_unique(list, reason.clone());
    }
}
