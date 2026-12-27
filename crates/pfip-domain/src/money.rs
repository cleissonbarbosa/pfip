use std::fmt;

use rust_decimal::{Decimal, RoundingStrategy};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::DomainError;

/// Three-letter ISO 4217 currency code (e.g. `"BRL"`, `"USD"`).
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct Currency(String);

impl Currency {
    /// Creates a validated 3-letter uppercase currency code.
    pub fn new(code: impl AsRef<str>) -> Result<Self, DomainError> {
        let trimmed = code.as_ref().trim();
        if trimmed.len() != 3 || !trimmed.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(DomainError::validation(
                "currency",
                format!("Código de moeda inválido: '{trimmed}'."),
                "Use um código ISO 4217 de 3 letras maiúsculas, como 'BRL' ou 'USD'.",
            ));
        }
        Ok(Self(trimmed.to_string()))
    }

    /// Brazilian Real (`BRL`).
    pub fn brl() -> Self {
        Self("BRL".to_string())
    }

    /// US Dollar (`USD`).
    pub fn usd() -> Self {
        Self("USD".to_string())
    }

    /// Euro (`EUR`).
    pub fn eur() -> Self {
        Self("EUR".to_string())
    }

    /// Returns the currency code as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns `true` if this currency is `BRL`.
    pub fn is_brl(&self) -> bool {
        self.0 == "BRL"
    }
}

impl Default for Currency {
    fn default() -> Self {
        Self::brl()
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for Currency {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Exact monetary value paired with its currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Money {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
    pub currency: Currency,
}

impl Money {
    pub fn new(amount: Decimal, currency: Currency) -> Self {
        Self { amount, currency }
    }

    pub fn brl(amount: Decimal) -> Self {
        Self::new(amount, Currency::brl())
    }

    pub fn usd(amount: Decimal) -> Self {
        Self::new(amount, Currency::usd())
    }

    pub fn zero(currency: Currency) -> Self {
        Self::new(Decimal::ZERO, currency)
    }

    /// Adds two monetary values, failing if their currencies differ or on overflow.
    pub fn checked_add(&self, rhs: &Self) -> Result<Self, DomainError> {
        if self.currency != rhs.currency {
            return Err(DomainError::currency_mismatch(
                self.currency.as_str(),
                rhs.currency.as_str(),
            ));
        }
        let sum = self.amount.checked_add(rhs.amount).ok_or_else(|| {
            DomainError::validation(
                "amount",
                "Estouro aritmético ao somar valores monetários.",
                "Verifique os valores informados.",
            )
        })?;
        Ok(Self::new(sum, self.currency.clone()))
    }

    /// Subtracts `rhs` from `self`, failing if their currencies differ or on overflow.
    pub fn checked_sub(&self, rhs: &Self) -> Result<Self, DomainError> {
        if self.currency != rhs.currency {
            return Err(DomainError::currency_mismatch(
                self.currency.as_str(),
                rhs.currency.as_str(),
            ));
        }
        let diff = self.amount.checked_sub(rhs.amount).ok_or_else(|| {
            DomainError::validation(
                "amount",
                "Estouro aritmético ao subtrair valores monetários.",
                "Verifique os valores informados.",
            )
        })?;
        Ok(Self::new(diff, self.currency.clone()))
    }

    /// Multiplies this monetary value by an exact decimal factor.
    pub fn checked_mul(&self, factor: Decimal) -> Result<Self, DomainError> {
        let product = self.amount.checked_mul(factor).ok_or_else(|| {
            DomainError::validation(
                "amount",
                "Estouro aritmético ao multiplicar valor monetário.",
                "Verifique os valores informados.",
            )
        })?;
        Ok(Self::new(product, self.currency.clone()))
    }

    /// Divides this monetary value by a non-zero exact decimal divisor.
    pub fn checked_div(&self, divisor: Decimal) -> Result<Self, DomainError> {
        if divisor.is_zero() {
            return Err(DomainError::validation(
                "divisor",
                "Divisão por zero não é permitida.",
                "Informe um divisor diferente de zero.",
            ));
        }
        let quotient = self.amount.checked_div(divisor).ok_or_else(|| {
            DomainError::validation(
                "amount",
                "Estouro aritmético ao dividir valor monetário.",
                "Verifique os valores informados.",
            )
        })?;
        Ok(Self::new(quotient, self.currency.clone()))
    }

    /// Converts this monetary value to `target` currency using `fx_rate`
    /// (`target_amount = self.amount * fx_rate`).
    pub fn convert_to(&self, target: Currency, fx_rate: Rate) -> Result<Self, DomainError> {
        if fx_rate.value() <= Decimal::ZERO {
            return Err(DomainError::validation(
                "fx_rate",
                "A taxa de câmbio deve ser positiva.",
                "Informe uma taxa de câmbio maior que zero.",
            ));
        }
        let converted = self.amount.checked_mul(fx_rate.value()).ok_or_else(|| {
            DomainError::validation(
                "fx_rate",
                "Estouro aritmético na conversão cambial.",
                "Verifique o valor e a taxa de câmbio informados.",
            )
        })?;
        Ok(Self::new(converted, target))
    }

    /// Returns a copy of this monetary value rounded to 2 decimal places
    /// using midpoint nearest-even (half-to-even) rounding.
    pub fn rounded_2(&self) -> Self {
        Self::new(round_output_2(self.amount), self.currency.clone())
    }
}

/// Exact asset quantity (up to 18 decimal places for cryptoassets).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(transparent)]
pub struct Quantity(
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub Decimal,
);

impl Quantity {
    pub fn new(value: Decimal) -> Self {
        Self(value)
    }

    pub fn zero() -> Self {
        Self(Decimal::ZERO)
    }

    pub fn value(self) -> Decimal {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }

    pub fn is_positive(self) -> bool {
        self.0.is_sign_positive() && !self.0.is_zero()
    }

    pub fn is_negative(self) -> bool {
        self.0.is_sign_negative() && !self.0.is_zero()
    }
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Exact rate, percentage fraction, or FX exchange rate.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(transparent)]
pub struct Rate(
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub Decimal,
);

impl Rate {
    pub fn new(value: Decimal) -> Self {
        Self(value)
    }

    pub fn value(self) -> Decimal {
        self.0
    }

    /// Converts a decimal fraction (e.g. `0.125`) into a percentage with 2 decimal places (`12.50`).
    pub fn to_percent_2(self) -> Decimal {
        round_output_2(self.0 * Decimal::from(100))
    }
}

impl fmt::Display for Rate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Formats an exact decimal into PFIP canonical string form:
/// digits, `.` decimal separator, optional leading `-`, no thousands separator,
/// no scientific notation, no trailing fractional zeros, `-0` normalized to `"0"`.
pub fn canonical_decimal(value: Decimal) -> String {
    if value.is_zero() {
        return "0".to_string();
    }
    value.normalize().to_string()
}

/// Parses a canonical decimal string (rejecting scientific notation, thousands separators,
/// whitespace, or invalid syntax).
pub fn parse_canonical_decimal(input: &str) -> Result<Decimal, DomainError> {
    if !is_valid_decimal_syntax(input) {
        return Err(DomainError::validation(
            "amount",
            format!("Valor decimal fora do formato canônico: '{input}'."),
            "Use apenas dígitos, sinal '-' opcional e '.' como separador decimal, sem separador de milhar nem notação científica.",
        ));
    }
    Decimal::from_str_exact(input).map_err(|_| {
        DomainError::validation(
            "amount",
            format!("Valor decimal inválido ou fora dos limites: '{input}'."),
            "Verifique a precisão e a magnitude do valor informado.",
        )
    })
}

fn is_valid_decimal_syntax(input: &str) -> bool {
    let rest = input.strip_prefix('-').unwrap_or(input);
    if rest.is_empty() {
        return false;
    }
    match rest.split_once('.') {
        Some((int_part, frac_part)) => {
            !int_part.is_empty()
                && !frac_part.is_empty()
                && int_part.bytes().all(|b| b.is_ascii_digit())
                && frac_part.bytes().all(|b| b.is_ascii_digit())
        }
        None => rest.bytes().all(|b| b.is_ascii_digit()),
    }
}

/// Rounds an exact decimal to `scale` fractional digits using midpoint nearest-even
/// (half-to-even / banker's rounding).
pub fn round_half_to_even(value: Decimal, scale: u32) -> Decimal {
    value.round_dp_with_strategy(scale, RoundingStrategy::MidpointNearestEven)
}

/// Rounds an exact decimal to 2 fractional digits for tool/UI output using half-to-even.
pub fn round_output_2(value: Decimal) -> Decimal {
    round_half_to_even(value, 2)
}
