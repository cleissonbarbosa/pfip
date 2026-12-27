use jiff::civil::Date;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::account::{Account, TrackingMode};
use crate::asset::{Asset, AssetKind};
use crate::error::DomainError;
use crate::money::{Currency, canonical_decimal};

/// Complete catalog of ledger entry types from `docs/dominio/lancamentos.md`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EntryType {
    OpeningPosition,
    Buy,
    Sell,
    Subscription,
    Redemption,
    Dividend,
    Jcp,
    FundDistribution,
    Interest,
    LendingFee,
    Amortization,
    Reward,
    Split,
    ReverseSplit,
    BonusShares,
    SymbolChange,
    TransferOut,
    TransferIn,
    Deposit,
    Withdrawal,
    FxConversion,
    Fee,
    TaxWithheld,
    ComeCotas,
    Adjustment,
}

impl EntryType {
    /// Returns the canonical snake_case identifier for this entry type.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpeningPosition => "opening_position",
            Self::Buy => "buy",
            Self::Sell => "sell",
            Self::Subscription => "subscription",
            Self::Redemption => "redemption",
            Self::Dividend => "dividend",
            Self::Jcp => "jcp",
            Self::FundDistribution => "fund_distribution",
            Self::Interest => "interest",
            Self::LendingFee => "lending_fee",
            Self::Amortization => "amortization",
            Self::Reward => "reward",
            Self::Split => "split",
            Self::ReverseSplit => "reverse_split",
            Self::BonusShares => "bonus_shares",
            Self::SymbolChange => "symbol_change",
            Self::TransferOut => "transfer_out",
            Self::TransferIn => "transfer_in",
            Self::Deposit => "deposit",
            Self::Withdrawal => "withdrawal",
            Self::FxConversion => "fx_conversion",
            Self::Fee => "fee",
            Self::TaxWithheld => "tax_withheld",
            Self::ComeCotas => "come_cotas",
            Self::Adjustment => "adjustment",
        }
    }

    /// Returns `true` if this entry type is allowed on a `balance`-mode account.
    pub fn allowed_in_balance_account(self) -> bool {
        matches!(
            self,
            Self::OpeningPosition
                | Self::Deposit
                | Self::Withdrawal
                | Self::Interest
                | Self::Fee
                | Self::TaxWithheld
        )
    }
}

/// Origin of a ledger entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntrySource {
    Import,
    Ai,
    Manual,
}

/// Input payload representing a ledger entry prior to persistence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NewLedgerEntry {
    pub account_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub settlement_date: Option<Date>,
    #[serde(rename = "type")]
    pub entry_type: EntryType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<i64>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub quantity: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub unit_price: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub gross_amount: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub fees: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub tax_withheld: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net_amount: Decimal,
    pub currency: Currency,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub fx_rate: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterpart_account_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_entry_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    pub source: EntrySource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Persisted ledger entry (immutable source of truth; corrected via edits/voids).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LedgerEntry {
    pub id: i64,
    pub account_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub settlement_date: Option<Date>,
    pub sequence: i64,
    #[serde(rename = "type")]
    pub entry_type: EntryType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<i64>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub quantity: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub unit_price: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub gross_amount: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub fees: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub tax_withheld: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net_amount: Decimal,
    pub currency: Currency,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub fx_rate: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterpart_account_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_entry_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    pub fingerprint: String,
    pub source: EntrySource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voided_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voided_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub void_reason: Option<String>,
}

impl LedgerEntry {
    /// Returns `true` if this entry has been voided.
    pub fn is_voided(&self) -> bool {
        self.voided_at.is_some()
    }
}

/// Rounding tolerance for gross/net coherence checks (`0.02` in entry currency).
fn coherence_tolerance() -> Decimal {
    Decimal::new(2, 2)
}

fn require_asset<'a>(
    entry: &NewLedgerEntry,
    asset: Option<&'a Asset>,
) -> Result<&'a Asset, DomainError> {
    if entry.asset_id.is_none() {
        return Err(DomainError::validation(
            "asset_id",
            format!(
                "O lançamento do tipo '{}' exige um ativo informado.",
                entry.entry_type.as_str()
            ),
            "Informe o identificador do ativo em asset_id.",
        ));
    }
    asset.ok_or_else(|| {
        DomainError::not_found("O ativo informado no lançamento não foi encontrado.")
    })
}

fn require_positive(field: &str, value: Option<Decimal>) -> Result<Decimal, DomainError> {
    match value {
        Some(v) if v > Decimal::ZERO => Ok(v),
        _ => Err(DomainError::validation(
            field,
            format!("O campo '{field}' é obrigatório e deve ser maior que zero."),
            format!("Informe um valor positivo para '{field}'."),
        )),
    }
}

fn require_non_negative(field: &str, value: Option<Decimal>) -> Result<Decimal, DomainError> {
    match value {
        Some(v) if v >= Decimal::ZERO => Ok(v),
        _ => Err(DomainError::validation(
            field,
            format!("O campo '{field}' é obrigatório e não pode ser negativo."),
            format!("Informe um valor maior ou igual a zero para '{field}'."),
        )),
    }
}

fn check_close(field: &str, actual: Decimal, expected: Decimal) -> Result<(), DomainError> {
    if (actual - expected).abs() > coherence_tolerance() {
        return Err(DomainError::validation(
            field,
            format!(
                "O valor de '{field}' ({}) não é coerente com o valor esperado ({}).",
                canonical_decimal(actual),
                canonical_decimal(expected)
            ),
            "Confira quantidade, preço unitário, valor bruto, custos e imposto retido.",
        ));
    }
    Ok(())
}

/// A network fee paid in the asset itself (`fase-8-conexoes-automaticas.md`, section 2.5):
/// `asset_id` and `quantity` together, on a `crypto` or `stablecoin` asset, with
/// `net_amount` zero. `gross_amount`, when present, is the market value, for information.
fn validate_fee_in_kind(entry: &NewLedgerEntry, asset: Option<&Asset>) -> Result<(), DomainError> {
    if entry.asset_id.is_none() {
        return Err(DomainError::validation(
            "asset_id",
            "A taxa com quantidade é paga no próprio ativo e exige o ativo informado.",
            "Informe asset_id junto com quantity, ou retire quantity para registrar uma taxa em dinheiro.",
        ));
    }
    let qty = entry.quantity.ok_or_else(|| {
        DomainError::validation(
            "quantity",
            "A taxa com ativo é paga no próprio ativo e exige a quantidade consumida.",
            "Informe quantity junto com asset_id, ou retire asset_id para registrar uma taxa em dinheiro.",
        )
    })?;
    let resolved = require_asset(entry, asset)?;
    if !resolved.kind.accepts_fee_in_kind() {
        return Err(DomainError::not_supported(
            "asset_id",
            format!(
                "A taxa paga no próprio ativo não é aceita para ativos do tipo '{}'.",
                resolved.kind.as_str()
            ),
            "A taxa em quantidade vale só para 'crypto' e 'stablecoin'. Para outros ativos, registre a taxa em dinheiro, sem asset_id e quantity.",
        ));
    }
    if !entry.net_amount.is_zero() {
        return Err(DomainError::validation(
            "net_amount",
            "Na taxa paga no próprio ativo, nenhum dinheiro sai da conta: net_amount é zero.",
            "Informe net_amount igual a 0 e, se quiser, o valor de mercado da quantidade em gross_amount.",
        ));
    }
    if let (Some(price), Some(gross)) = (entry.unit_price, entry.gross_amount) {
        check_close("gross_amount", gross, qty * price)?;
    }
    Ok(())
}

/// Validates a new ledger entry against account tracking mode, asset kind,
/// required fields, numerical coherence, FX requirements, and plausible date (`<= as_of`).
pub fn validate_entry(
    entry: &NewLedgerEntry,
    account: &Account,
    asset: Option<&Asset>,
    as_of: Date,
) -> Result<(), DomainError> {
    // 1. Account tracking mode compatibility
    if account.tracking_mode == TrackingMode::Balance
        && !entry.entry_type.allowed_in_balance_account()
    {
        return Err(DomainError::not_supported(
            "type",
            format!(
                "O tipo de lançamento '{}' não é aceito em contas acompanhadas por saldo.",
                entry.entry_type.as_str()
            ),
            "Use uma conta no modo 'ledger' ou um tipo aceito para conta de saldo (opening_position, deposit, withdrawal, interest, fee, tax_withheld).",
        ));
    }

    // 2. Date plausibility
    if entry.date > as_of {
        return Err(DomainError::validation(
            "date",
            format!(
                "A data do lançamento ({}) está no futuro em relação à data de referência ({}).",
                entry.date, as_of
            ),
            "Informe uma data igual ou anterior à data atual.",
        ));
    }
    if let Some(settlement) = entry.settlement_date
        && settlement < entry.date
    {
        return Err(DomainError::validation(
            "settlement_date",
            format!(
                "A data de liquidação ({settlement}) não pode ser anterior à data do lançamento ({}).",
                entry.date
            ),
            "Informe uma data de liquidação igual ou posterior à data da operação.",
        ));
    }

    // 3. Currency and FX rate
    Currency::new(entry.currency.as_str())?;
    if !entry.currency.is_brl() {
        match entry.fx_rate {
            Some(rate) if rate > Decimal::ZERO => {}
            _ => {
                return Err(DomainError::validation(
                    "fx_rate",
                    format!(
                        "Lançamento em moeda estrangeira ({}) exige taxa de câmbio PTAX positiva.",
                        entry.currency
                    ),
                    "Informe a taxa PTAX de venda da data do lançamento em fx_rate.",
                ));
            }
        }
    } else if let Some(rate) = entry.fx_rate
        && rate <= Decimal::ZERO
    {
        return Err(DomainError::validation(
            "fx_rate",
            "A taxa de câmbio deve ser positiva.",
            "Remova fx_rate para lançamentos em BRL ou informe uma taxa positiva.",
        ));
    }

    // 4. Non-negative sign rule for all non-adjustment types
    if entry.entry_type != EntryType::Adjustment {
        if let Some(q) = entry.quantity
            && q <= Decimal::ZERO
        {
            return Err(DomainError::validation(
                "quantity",
                "A quantidade deve ser sempre positiva; o sentido é definido pelo tipo do lançamento.",
                "Informe a quantidade sem sinal negativo.",
            ));
        }
        if let Some(p) = entry.unit_price
            && p < Decimal::ZERO
        {
            return Err(DomainError::validation(
                "unit_price",
                "O preço unitário não pode ser negativo.",
                "Informe um preço unitário maior ou igual a zero.",
            ));
        }
        if let Some(g) = entry.gross_amount
            && g < Decimal::ZERO
        {
            return Err(DomainError::validation(
                "gross_amount",
                "O valor bruto não pode ser negativo.",
                "Informe o valor bruto sem sinal negativo.",
            ));
        }
        if let Some(f) = entry.fees
            && f < Decimal::ZERO
        {
            return Err(DomainError::validation(
                "fees",
                "Os custos não podem ser negativos.",
                "Informe os custos como valor maior ou igual a zero.",
            ));
        }
        if let Some(t) = entry.tax_withheld
            && t < Decimal::ZERO
        {
            return Err(DomainError::validation(
                "tax_withheld",
                "O imposto retido não pode ser negativo.",
                "Informe o imposto retido como valor maior ou igual a zero.",
            ));
        }
        if entry.net_amount < Decimal::ZERO {
            return Err(DomainError::validation(
                "net_amount",
                "O valor líquido não pode ser negativo; o sentido é definido pelo tipo do lançamento.",
                "Informe o valor líquido sem sinal negativo.",
            ));
        }
    }

    let fees = entry.fees.unwrap_or(Decimal::ZERO);
    let tax = entry.tax_withheld.unwrap_or(Decimal::ZERO);

    // 5. Type-specific required fields, asset compatibility, and numeric coherence
    match entry.entry_type {
        EntryType::OpeningPosition => {
            require_asset(entry, asset)?;
            let qty = require_positive("quantity", entry.quantity)?;
            let price = require_non_negative("unit_price", entry.unit_price)?;
            if let Some(gross) = entry.gross_amount {
                check_close("gross_amount", gross, qty * price)?;
            }
        }
        EntryType::Buy | EntryType::Subscription => {
            require_asset(entry, asset)?;
            let qty = require_positive("quantity", entry.quantity)?;
            let price = require_non_negative("unit_price", entry.unit_price)?;
            let gross = require_non_negative("gross_amount", entry.gross_amount)?;
            check_close("gross_amount", gross, qty * price)?;
            check_close("net_amount", entry.net_amount, gross + fees + tax)?;
        }
        EntryType::Sell | EntryType::Redemption => {
            require_asset(entry, asset)?;
            let qty = require_positive("quantity", entry.quantity)?;
            let price = require_non_negative("unit_price", entry.unit_price)?;
            let gross = require_non_negative("gross_amount", entry.gross_amount)?;
            check_close("gross_amount", gross, qty * price)?;
            check_close("net_amount", entry.net_amount, gross - fees - tax)?;
        }
        EntryType::Dividend
        | EntryType::Jcp
        | EntryType::FundDistribution
        | EntryType::LendingFee
        | EntryType::Amortization => {
            require_asset(entry, asset)?;
            let gross = require_positive("gross_amount", entry.gross_amount)?;
            check_close("net_amount", entry.net_amount, gross - fees - tax)?;
        }
        EntryType::Interest => {
            let gross = require_positive("gross_amount", entry.gross_amount)?;
            check_close("net_amount", entry.net_amount, gross - fees - tax)?;
        }
        EntryType::Reward => {
            require_asset(entry, asset)?;
            let qty = require_positive("quantity", entry.quantity)?;
            if let (Some(price), Some(gross)) = (entry.unit_price, entry.gross_amount) {
                check_close("gross_amount", gross, qty * price)?;
            } else if entry.unit_price.is_none() && entry.gross_amount.is_none() {
                return Err(DomainError::validation(
                    "gross_amount",
                    "Lançamento do tipo 'reward' exige valor de mercado (unit_price ou gross_amount).",
                    "Informe unit_price e/ou gross_amount na data do recebimento.",
                ));
            }
        }
        EntryType::Split | EntryType::ReverseSplit => {
            require_asset(entry, asset)?;
            require_positive("quantity", entry.quantity)?;
        }
        EntryType::BonusShares => {
            require_asset(entry, asset)?;
            let qty = require_positive("quantity", entry.quantity)?;
            let price = require_non_negative("unit_price", entry.unit_price)?;
            if let Some(gross) = entry.gross_amount {
                check_close("gross_amount", gross, qty * price)?;
            }
        }
        EntryType::SymbolChange => {
            require_asset(entry, asset)?;
            require_positive("quantity", entry.quantity)?;
        }
        EntryType::TransferOut | EntryType::TransferIn => {
            require_asset(entry, asset)?;
            require_positive("quantity", entry.quantity)?;
            if entry.counterpart_account_id.is_none() {
                return Err(DomainError::validation(
                    "counterpart_account_id",
                    "Transferências exigem a conta de contraparte informada.",
                    "Informe o identificador da outra conta em counterpart_account_id.",
                ));
            }
        }
        EntryType::ComeCotas => {
            let resolved = require_asset(entry, asset)?;
            if resolved.kind != AssetKind::Fund {
                return Err(DomainError::not_supported(
                    "type",
                    format!(
                        "O lançamento 'come_cotas' não é permitido para ativos do tipo '{}'.",
                        resolved.kind.as_str()
                    ),
                    "O tipo 'come_cotas' aplica-se apenas a fundos de investimento ('fund').",
                ));
            }
            require_positive("quantity", entry.quantity)?;
        }
        EntryType::Fee if entry.asset_id.is_some() || entry.quantity.is_some() => {
            validate_fee_in_kind(entry, asset)?;
        }
        EntryType::Deposit | EntryType::Withdrawal | EntryType::Fee | EntryType::TaxWithheld => {
            if entry.net_amount <= Decimal::ZERO {
                return Err(DomainError::validation(
                    "net_amount",
                    format!(
                        "O lançamento do tipo '{}' exige net_amount maior que zero.",
                        entry.entry_type.as_str()
                    ),
                    "Informe um valor positivo em net_amount.",
                ));
            }
        }
        EntryType::FxConversion => {
            require_positive("fx_rate", entry.fx_rate)?;
        }
        EntryType::Adjustment => {
            let has_notes = entry
                .notes
                .as_deref()
                .is_some_and(|text| !text.trim().is_empty());
            if !has_notes {
                return Err(DomainError::validation(
                    "notes",
                    "Lançamentos do tipo 'adjustment' exigem uma observação explicando o motivo.",
                    "Preencha o campo 'notes' descrevendo a razão do ajuste.",
                ));
            }
        }
    }

    Ok(())
}

/// Computes a deterministic SHA-256 hex fingerprint over the key fields of an entry
/// for duplicate detection.
pub fn compute_fingerprint(entry: &NewLedgerEntry) -> String {
    let mut hasher = Sha256::new();
    let opt_dec = |v: Option<Decimal>| v.map(canonical_decimal).unwrap_or_default();
    let opt_i64 = |v: Option<i64>| v.map(|n| n.to_string()).unwrap_or_default();

    let payload = [
        entry.account_id.to_string(),
        entry.date.to_string(),
        entry.entry_type.as_str().to_string(),
        opt_i64(entry.asset_id),
        opt_dec(entry.quantity),
        opt_dec(entry.unit_price),
        opt_dec(entry.gross_amount),
        opt_dec(entry.fees),
        opt_dec(entry.tax_withheld),
        canonical_decimal(entry.net_amount),
        entry.currency.as_str().to_string(),
        opt_dec(entry.fx_rate),
        opt_i64(entry.counterpart_account_id),
    ]
    .join("|");

    hasher.update(payload.as_bytes());
    hex::encode(hasher.finalize())
}

/// Returns the deterministic intra-day processing priority for an entry type so that
/// inflows are ordered before outflows on the same date.
pub fn assign_sequence_priority(entry_type: EntryType) -> i32 {
    match entry_type {
        EntryType::OpeningPosition => 10,
        EntryType::Split
        | EntryType::ReverseSplit
        | EntryType::SymbolChange
        | EntryType::BonusShares => 20,
        EntryType::Deposit
        | EntryType::Buy
        | EntryType::Subscription
        | EntryType::TransferIn
        | EntryType::Reward => 30,
        EntryType::Dividend
        | EntryType::Jcp
        | EntryType::FundDistribution
        | EntryType::Interest
        | EntryType::LendingFee
        | EntryType::Amortization => 40,
        EntryType::Sell | EntryType::Redemption | EntryType::TransferOut | EntryType::ComeCotas => {
            50
        }
        EntryType::Withdrawal
        | EntryType::Fee
        | EntryType::TaxWithheld
        | EntryType::FxConversion => 60,
        EntryType::Adjustment => 70,
    }
}
