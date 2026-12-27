//! Exact conversion of on-chain integers (wei, lamports, satoshis, token base
//! units) into decimals. No floating point, no bignum crate: a hexadecimal
//! word of up to 256 bits is turned into decimal digits by a small base
//! conversion, and the digits become a `rust_decimal::Decimal` only if they fit.

use rust_decimal::Decimal;

/// Largest scale `rust_decimal` represents.
const MAX_SCALE: u32 = 28;

/// Largest mantissa `rust_decimal` represents: 2^96 − 1.
const MAX_MANTISSA: u128 = (1u128 << 96) - 1;

/// Decimal digits of `MAX_MANTISSA` (79228162514264337593543950335).
const MAX_MANTISSA_DIGITS: usize = 29;

/// 256 bits are at most 64 hexadecimal digits.
const MAX_HEX_DIGITS: usize = 64;

/// Limb base for the hexadecimal to decimal conversion.
const LIMB_BASE: u64 = 1_000_000_000;

/// Why an on-chain integer could not become an exact decimal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnitsError {
    #[error("Valor inteiro da rede vazio.")]
    Empty,
    #[error("Valor inteiro da rede com caractere inválido.")]
    InvalidDigit,
    #[error(
        "Valor da rede fora do intervalo do decimal exato (mais de 28 casas decimais ou de 28 dígitos significativos)."
    )]
    OutOfRange,
}

/// Converts an integer in base units, written in decimal digits, into a
/// decimal with `decimals` places: `raw / 10^decimals`, exactly.
///
/// The result keeps the token's scale (1 ETH is `1.000000000000000000`). When
/// the value only fits `rust_decimal` without some trailing zeros, those zeros
/// are dropped; the value stays exact. Anything else that does not fit
/// (mantissa ≥ 2^96 or more than 28 places) is [`UnitsError::OutOfRange`].
pub fn units_to_decimal(raw: &str, decimals: u32) -> Result<Decimal, UnitsError> {
    if raw.is_empty() {
        return Err(UnitsError::Empty);
    }
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(UnitsError::InvalidDigit);
    }

    let mut digits = raw.trim_start_matches('0');
    if digits.is_empty() {
        return Ok(Decimal::new(0, decimals.min(MAX_SCALE)));
    }

    let mut scale = decimals;
    while (scale > MAX_SCALE || parse_mantissa(digits).is_none())
        && scale > 0
        && digits.ends_with('0')
    {
        digits = &digits[..digits.len() - 1];
        scale -= 1;
    }

    if scale > MAX_SCALE {
        return Err(UnitsError::OutOfRange);
    }
    let mantissa = parse_mantissa(digits).ok_or(UnitsError::OutOfRange)?;
    let mantissa = i128::try_from(mantissa).map_err(|_| UnitsError::OutOfRange)?;
    Decimal::try_from_i128_with_scale(mantissa, scale).map_err(|_| UnitsError::OutOfRange)
}

/// Converts a hexadecimal integer (`0x…` as JSON-RPC returns it, or a bare
/// 64-digit word as `eth_call` returns it) into a decimal with `decimals`
/// places. Accepts up to 256 bits; see [`units_to_decimal`] for the range.
pub fn hex_units_to_decimal(hex: &str, decimals: u32) -> Result<Decimal, UnitsError> {
    let digits = hex_to_decimal_string(hex)?;
    units_to_decimal(&digits, decimals)
}

/// Converts a hexadecimal integer of up to 256 bits into its decimal digits.
pub(crate) fn hex_to_decimal_string(hex: &str) -> Result<String, UnitsError> {
    let body = hex
        .strip_prefix("0x")
        .or_else(|| hex.strip_prefix("0X"))
        .unwrap_or(hex);
    if body.is_empty() {
        return Err(UnitsError::Empty);
    }
    if !body.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(UnitsError::InvalidDigit);
    }
    let significant = body.trim_start_matches('0');
    if significant.len() > MAX_HEX_DIGITS {
        return Err(UnitsError::OutOfRange);
    }

    // Little-endian limbs in base 10^9: value = Σ limbs[i] · 10^(9i).
    let mut limbs: Vec<u32> = Vec::new();
    for c in significant.chars() {
        let mut carry = u64::from(c.to_digit(16).unwrap_or(0));
        for limb in &mut limbs {
            let value = u64::from(*limb) * 16 + carry;
            *limb = (value % LIMB_BASE) as u32;
            carry = value / LIMB_BASE;
        }
        while carry > 0 {
            limbs.push((carry % LIMB_BASE) as u32);
            carry /= LIMB_BASE;
        }
    }

    let Some((most_significant, rest)) = limbs.split_last() else {
        return Ok("0".to_string());
    };
    let mut out = most_significant.to_string();
    for limb in rest.iter().rev() {
        out.push_str(&format!("{limb:09}"));
    }
    Ok(out)
}

/// Parses decimal digits (no leading zeros) into a mantissa that fits `rust_decimal`.
fn parse_mantissa(digits: &str) -> Option<u128> {
    if digits.len() > MAX_MANTISSA_DIGITS {
        return None;
    }
    let value: u128 = digits.parse().ok()?;
    (value <= MAX_MANTISSA).then_some(value)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use proptest::prelude::*;

    use super::*;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    // Hand-checked: 1.5 ETH = 1 500 000 000 000 000 000 wei.
    #[test]
    fn eighteen_decimals() {
        let d = units_to_decimal("1500000000000000000", 18).unwrap();
        assert_eq!(d, dec("1.5"));
        assert_eq!(d.to_string(), "1.500000000000000000");
        assert_eq!(d.scale(), 18);
    }

    #[test]
    fn one_wei() {
        let d = units_to_decimal("1", 18).unwrap();
        assert_eq!(d.to_string(), "0.000000000000000001");
    }

    // Hand-checked: 2.5 SOL = 2 500 000 000 lamports.
    #[test]
    fn nine_decimals() {
        let d = units_to_decimal("2500000000", 9).unwrap();
        assert_eq!(d.to_string(), "2.500000000");
    }

    // Hand-checked: 123 456 789 satoshis = 1.23456789 BTC.
    #[test]
    fn eight_decimals() {
        let d = units_to_decimal("123456789", 8).unwrap();
        assert_eq!(d.to_string(), "1.23456789");
    }

    // Hand-checked: 1 000 000 base units of a 6-decimal stablecoin = 1.
    #[test]
    fn six_decimals() {
        let d = units_to_decimal("1000000", 6).unwrap();
        assert_eq!(d.to_string(), "1.000000");
        let d = units_to_decimal("1", 6).unwrap();
        assert_eq!(d.to_string(), "0.000001");
    }

    #[test]
    fn zero_keeps_scale_and_equals_zero() {
        let d = units_to_decimal("0", 18).unwrap();
        assert_eq!(d, Decimal::ZERO);
        assert_eq!(d.to_string(), "0.000000000000000000");
        assert_eq!(units_to_decimal("0000", 8).unwrap(), Decimal::ZERO);
        assert_eq!(units_to_decimal("0", 40).unwrap(), Decimal::ZERO);
    }

    #[test]
    fn leading_zeros_are_ignored() {
        assert_eq!(
            units_to_decimal("000123456789", 8).unwrap().to_string(),
            "1.23456789"
        );
    }

    // 2^96 − 1 = 79228162514264337593543950335 is the largest mantissa.
    #[test]
    fn largest_value_that_fits() {
        let d = units_to_decimal("79228162514264337593543950335", 18).unwrap();
        assert_eq!(d.to_string(), "79228162514.264337593543950335");
        let d = units_to_decimal("79228162514264337593543950335", 0).unwrap();
        assert_eq!(d, Decimal::MAX);
    }

    #[test]
    fn one_above_the_largest_is_out_of_range() {
        assert_eq!(
            units_to_decimal("79228162514264337593543950336", 18),
            Err(UnitsError::OutOfRange)
        );
        assert_eq!(
            units_to_decimal("79228162514264337593543950336", 0),
            Err(UnitsError::OutOfRange)
        );
    }

    // 79228162514264337593543950340 / 10^18 = 79228162514.264337593543950340;
    // the trailing zero is dropped to fit, and the value stays exact.
    #[test]
    fn trailing_zero_dropped_only_when_needed() {
        let d = units_to_decimal("79228162514264337593543950340", 18).unwrap();
        assert_eq!(d.to_string(), "79228162514.26433759354395034");
        assert_eq!(d.scale(), 17);
    }

    #[test]
    fn more_than_28_places() {
        // 1000 / 10^30 = 10^-27: two zeros are dropped to reach scale 28
        // (mantissa 10), and no more than needed.
        let d = units_to_decimal("1000", 30).unwrap();
        assert_eq!(d.to_string(), "0.0000000000000000000000000010");
        assert_eq!(d.scale(), 28);
        assert_eq!(d, dec("0.000000000000000000000000001"));
        // 1 / 10^30 does not fit.
        assert_eq!(units_to_decimal("1", 30), Err(UnitsError::OutOfRange));
    }

    #[test]
    fn invalid_inputs() {
        assert_eq!(units_to_decimal("", 18), Err(UnitsError::Empty));
        assert_eq!(units_to_decimal("-1", 18), Err(UnitsError::InvalidDigit));
        assert_eq!(units_to_decimal("1.5", 18), Err(UnitsError::InvalidDigit));
        assert_eq!(units_to_decimal(" 1", 18), Err(UnitsError::InvalidDigit));
        assert_eq!(units_to_decimal("0x10", 18), Err(UnitsError::InvalidDigit));
    }

    // 0x14d1120d7b160000 = 1 500 000 000 000 000 000.
    #[test]
    fn hex_quantity() {
        let d = hex_units_to_decimal("0x14d1120d7b160000", 18).unwrap();
        assert_eq!(d.to_string(), "1.500000000000000000");
        assert_eq!(hex_units_to_decimal("0x0", 18).unwrap(), Decimal::ZERO);
        assert_eq!(
            hex_units_to_decimal("0x1", 18).unwrap().to_string(),
            "0.000000000000000001"
        );
    }

    // eth_call returns a 32-byte word: 0x0de0b6b3a7640000 = 10^18.
    #[test]
    fn hex_word() {
        let word = "0x0000000000000000000000000000000000000000000000000de0b6b3a7640000";
        assert_eq!(
            hex_units_to_decimal(word, 18).unwrap().to_string(),
            "1.000000000000000000"
        );
        let bare = &word[2..];
        assert_eq!(
            hex_units_to_decimal(bare, 6).unwrap().to_string(),
            "1000000000000.000000"
        );
    }

    #[test]
    fn hex_limits() {
        // 2^96 − 1 = 0xffffffffffffffffffffffff (24 digits).
        assert_eq!(
            hex_units_to_decimal("0xffffffffffffffffffffffff", 0).unwrap(),
            Decimal::MAX
        );
        assert_eq!(
            hex_units_to_decimal("0x1000000000000000000000000", 0),
            Err(UnitsError::OutOfRange)
        );
        // 2^256 − 1, the largest uint256.
        let max = format!("0x{}", "f".repeat(64));
        assert_eq!(
            hex_to_decimal_string(&max).unwrap(),
            "115792089237316195423570985008687907853269984665640564039457584007913129639935"
        );
        assert_eq!(hex_units_to_decimal(&max, 18), Err(UnitsError::OutOfRange));
        // 65 significant digits are more than 256 bits.
        let too_long = format!("0x1{}", "0".repeat(64));
        assert_eq!(
            hex_units_to_decimal(&too_long, 18),
            Err(UnitsError::OutOfRange)
        );
        // Leading zeros beyond 64 digits are fine.
        let padded = format!("0x{}1", "0".repeat(70));
        assert_eq!(hex_units_to_decimal(&padded, 0).unwrap(), Decimal::ONE);
    }

    #[test]
    fn hex_invalid() {
        assert_eq!(hex_units_to_decimal("0x", 18), Err(UnitsError::Empty));
        assert_eq!(hex_units_to_decimal("", 18), Err(UnitsError::Empty));
        assert_eq!(
            hex_units_to_decimal("0xzz", 18),
            Err(UnitsError::InvalidDigit)
        );
        assert_eq!(
            hex_units_to_decimal("-0x1", 18),
            Err(UnitsError::InvalidDigit)
        );
    }

    proptest! {
        #[test]
        fn round_trip_preserves_value(mantissa in 0u128..=MAX_MANTISSA, decimals in 0u32..=28) {
            let d = units_to_decimal(&mantissa.to_string(), decimals).unwrap();
            prop_assert_eq!(d.mantissa(), i128::try_from(mantissa).unwrap());
            prop_assert_eq!(d.scale(), decimals);

            let from_hex = hex_units_to_decimal(&format!("0x{mantissa:x}"), decimals).unwrap();
            prop_assert_eq!(from_hex.mantissa(), d.mantissa());
            prop_assert_eq!(from_hex.scale(), d.scale());

            let word = hex_units_to_decimal(&format!("{mantissa:064x}"), decimals).unwrap();
            prop_assert_eq!(word, d);
        }

        #[test]
        fn hex_to_decimal_matches_u128(value in any::<u128>()) {
            prop_assert_eq!(hex_to_decimal_string(&format!("0x{value:x}")).unwrap(), value.to_string());
        }
    }
}
