//! Exact decimal from the text of a JSON number (`fase-9-open-finance.md`, section 2.3).
//!
//! Some providers send money and quantities as JSON numbers declared `double`. The client
//! keeps the text of each number as it came, and this module turns that text into an exact
//! [`Decimal`], without going through floating point. A number with an exponent is converted
//! exactly; one that does not fit in a [`Decimal`] (more than 28 decimal places, or more than
//! 28 or 29 significant digits) is `OutOfRange`.

use rust_decimal::Decimal;

/// Why the text of a JSON number did not become a decimal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberTextError {
    /// The text is not a JSON number.
    Malformed,
    /// The number does not fit in an exact decimal.
    OutOfRange,
}

impl NumberTextError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::OutOfRange => "out_of_range",
        }
    }

    /// Short Portuguese description, for people and for the model.
    pub fn description(self) -> &'static str {
        match self {
            Self::Malformed => "O número não está no formato de número JSON.",
            Self::OutOfRange => {
                "O número não cabe em decimal exato (mais de 28 casas decimais ou dígitos significativos demais)."
            }
        }
    }
}

/// Largest scale a [`Decimal`] holds.
const MAX_SCALE: i64 = 28;

/// Most digits the 96-bit mantissa of a [`Decimal`] can need.
const MAX_DIGITS: usize = 29;

/// The exact decimal of the text of a JSON number: `-?(0|[1-9][0-9]*)(.[0-9]+)?([eE][+-]?[0-9]+)?`.
///
/// Surrounding whitespace is ignored. The result keeps no trailing zero of the fraction.
pub fn decimal_from_number_text(text: &str) -> Result<Decimal, NumberTextError> {
    let text = text.trim();
    let bytes = text.as_bytes();
    let mut pos = 0;

    let negative = bytes.first() == Some(&b'-');
    if negative {
        pos += 1;
    }

    // Integer part: `0` or a non-zero digit followed by digits.
    let int_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    let int_part = &text[int_start..pos];
    if int_part.is_empty() || (int_part.len() > 1 && int_part.starts_with('0')) {
        return Err(NumberTextError::Malformed);
    }

    // Fraction.
    let mut frac_part = "";
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        frac_part = &text[start..pos];
        if frac_part.is_empty() {
            return Err(NumberTextError::Malformed);
        }
    }

    // Exponent, kept as text until the mantissa says whether it matters.
    let mut exp_negative = false;
    let mut exp_digits = "";
    if matches!(bytes.get(pos), Some(b'e' | b'E')) {
        pos += 1;
        match bytes.get(pos) {
            Some(b'+') => pos += 1,
            Some(b'-') => {
                exp_negative = true;
                pos += 1;
            }
            _ => {}
        }
        let start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        exp_digits = &text[start..pos];
        if exp_digits.is_empty() {
            return Err(NumberTextError::Malformed);
        }
    }
    if pos != bytes.len() {
        return Err(NumberTextError::Malformed);
    }

    // Significant digits of the mantissa: integer and fraction, without leading zeros.
    let mut digits: String = format!("{int_part}{frac_part}")
        .trim_start_matches('0')
        .to_string();
    if digits.is_empty() {
        return Ok(Decimal::ZERO);
    }

    let exponent: i64 = {
        let trimmed = exp_digits.trim_start_matches('0');
        if trimmed.is_empty() {
            0
        } else if trimmed.len() > 6 {
            // A non-zero mantissa with a seven-digit exponent never fits.
            return Err(NumberTextError::OutOfRange);
        } else {
            let value: i64 = trimmed.parse().map_err(|_| NumberTextError::OutOfRange)?;
            if exp_negative { -value } else { value }
        }
    };
    let frac_len = i64::try_from(frac_part.len()).map_err(|_| NumberTextError::OutOfRange)?;
    let mut scale = frac_len - exponent;

    // Trailing zeros carry no value: drop them while there is a scale to absorb them.
    while scale > 0 && digits.ends_with('0') {
        digits.pop();
        scale -= 1;
    }
    if scale < 0 {
        let zeros = usize::try_from(-scale).map_err(|_| NumberTextError::OutOfRange)?;
        if digits.len() + zeros > MAX_DIGITS {
            return Err(NumberTextError::OutOfRange);
        }
        digits.push_str(&"0".repeat(zeros));
        scale = 0;
    }
    if scale > MAX_SCALE || digits.len() > MAX_DIGITS {
        return Err(NumberTextError::OutOfRange);
    }

    let mantissa: i128 = digits.parse().map_err(|_| NumberTextError::OutOfRange)?;
    let mantissa = if negative { -mantissa } else { mantissa };
    let scale = u32::try_from(scale).map_err(|_| NumberTextError::OutOfRange)?;
    Decimal::try_from_i128_with_scale(mantissa, scale).map_err(|_| NumberTextError::OutOfRange)
}

/// The JSON text with every number literal turned into a JSON string holding the same text:
/// `{"balance": 1520.35}` becomes `{"balance": "1520.35"}`.
///
/// A provider's response passes through here before `serde_json` reads it, so no number is
/// ever held as floating point and each one keeps its original text for
/// [`decimal_from_number_text`]. Strings, `true`, `false` and `null` are copied as they are.
/// The function only rewrites number tokens; whether the result is valid JSON is left to the
/// parser that reads it. A number token that is not a JSON number is `Malformed`.
pub fn quote_json_numbers(raw: &str) -> Result<String, NumberTextError> {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len() + raw.len() / 8);
    let mut pos = 0;
    let mut copied = 0;
    while pos < bytes.len() {
        match bytes[pos] {
            b'"' => {
                // Skip the string, escapes included.
                pos += 1;
                while pos < bytes.len() {
                    match bytes[pos] {
                        b'\\' => pos += 2,
                        b'"' => {
                            pos += 1;
                            break;
                        }
                        _ => pos += 1,
                    }
                }
            }
            b'-' | b'0'..=b'9' => {
                let start = pos;
                while pos < bytes.len()
                    && matches!(bytes[pos], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                {
                    pos += 1;
                }
                let token = &raw[start..pos];
                decimal_from_number_text(token).map(|_| ()).or_else(|err| {
                    // A token too large for a decimal is still a number: keep its text, and
                    // let the field that reads it report `OutOfRange`.
                    if err == NumberTextError::OutOfRange {
                        Ok(())
                    } else {
                        Err(err)
                    }
                })?;
                out.push_str(&raw[copied..start]);
                out.push('"');
                out.push_str(token);
                out.push('"');
                copied = pos;
            }
            _ => pos += 1,
        }
    }
    out.push_str(&raw[copied.min(raw.len())..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    /// Cases checked by hand (spec section 5).
    #[test]
    fn spec_cases() {
        assert_eq!(decimal_from_number_text("0.1"), Ok(dec("0.1")));
        assert_eq!(decimal_from_number_text("-212.45"), Ok(dec("-212.45")));
        assert_eq!(decimal_from_number_text("1520.35"), Ok(dec("1520.35")));
        assert_eq!(decimal_from_number_text("100"), Ok(dec("100")));
        // 1 × 10^-7 = 0.0000001
        assert_eq!(decimal_from_number_text("1e-7"), Ok(dec("0.0000001")));
        // 1.5 × 10^3 = 1500
        assert_eq!(decimal_from_number_text("1.5E+3"), Ok(dec("1500")));
        // 10^29 has 30 digits: more than the 96-bit mantissa holds.
        assert_eq!(
            decimal_from_number_text("1e29"),
            Err(NumberTextError::OutOfRange)
        );
    }

    #[test]
    fn exact_values_never_pass_through_floating_point() {
        // 0.1 + 0.2 in binary floating point is 0.30000000000000004; here it stays exact.
        let sum =
            decimal_from_number_text("0.1").unwrap() + decimal_from_number_text("0.2").unwrap();
        assert_eq!(sum, dec("0.3"));
        assert_eq!(
            decimal_from_number_text("10432.180000000001"),
            Ok(dec("10432.180000000001"))
        );
        assert_eq!(
            decimal_from_number_text("0.1234567890123456789012345678"),
            Ok(dec("0.1234567890123456789012345678"))
        );
    }

    #[test]
    fn zeros_and_signs() {
        assert_eq!(decimal_from_number_text("0"), Ok(Decimal::ZERO));
        assert_eq!(decimal_from_number_text("-0"), Ok(Decimal::ZERO));
        assert_eq!(decimal_from_number_text("0.000"), Ok(Decimal::ZERO));
        assert_eq!(decimal_from_number_text("0e999999999"), Ok(Decimal::ZERO));
        assert_eq!(decimal_from_number_text("-1E2"), Ok(dec("-100")));
        assert_eq!(decimal_from_number_text("2.50"), Ok(dec("2.5")));
        assert_eq!(decimal_from_number_text("  7 "), Ok(dec("7")));
    }

    #[test]
    fn trailing_zeros_absorb_a_large_scale() {
        // 30 decimal places, but only zeros after the 1.
        assert_eq!(
            decimal_from_number_text("1.000000000000000000000000000000"),
            Ok(Decimal::ONE)
        );
        assert_eq!(decimal_from_number_text("1500e-3"), Ok(dec("1.5")));
    }

    #[test]
    fn out_of_range() {
        for text in [
            "1e-29",
            "0.00000000000000000000000000001",
            "123456789012345678901234567890",
            "1e1000000",
            "1e-1000000",
            "99999999999999999999999999999",
        ] {
            assert_eq!(
                decimal_from_number_text(text),
                Err(NumberTextError::OutOfRange),
                "{text}"
            );
        }
        // 28 places is the most a decimal holds.
        assert_eq!(decimal_from_number_text("1e-28"), Ok(Decimal::new(1, 28)));
        // The largest mantissa fits.
        assert_eq!(
            decimal_from_number_text("79228162514264337593543950335"),
            Ok(Decimal::MAX)
        );
    }

    #[test]
    fn malformed() {
        for text in [
            "", "-", "+1", "01", "1.", ".5", "1e", "1e+", "0x10", "1,5", "NaN", "Infinity", "1 2",
            "--1", "1.2.3", "\"1\"",
        ] {
            assert_eq!(
                decimal_from_number_text(text),
                Err(NumberTextError::Malformed),
                "{text:?}"
            );
        }
        assert_eq!(NumberTextError::Malformed.as_str(), "malformed");
        assert_eq!(NumberTextError::OutOfRange.as_str(), "out_of_range");
        assert!(NumberTextError::OutOfRange.description().contains("28"));
    }

    #[test]
    fn quote_json_numbers_keeps_the_text_of_every_number() {
        let raw = r#"{"a": 1520.35, "b": [-212.45, 1e-7, 1.5E+3, 0], "c": "x 1.5 \" 2", "d": true, "e": null, "f": 100000000000000000000000000000000}"#;
        let quoted = quote_json_numbers(raw).unwrap();
        assert_eq!(
            quoted,
            r#"{"a": "1520.35", "b": ["-212.45", "1e-7", "1.5E+3", "0"], "c": "x 1.5 \" 2", "d": true, "e": null, "f": "100000000000000000000000000000000"}"#
        );
        let value: serde_json::Value = serde_json::from_str(&quoted).unwrap();
        assert_eq!(value["a"], "1520.35");
        assert_eq!(value["c"], "x 1.5 \" 2");
        assert_eq!(
            decimal_from_number_text(value["f"].as_str().unwrap()),
            Err(NumberTextError::OutOfRange)
        );
    }

    #[test]
    fn quote_json_numbers_rejects_a_token_that_is_not_a_number() {
        assert_eq!(quote_json_numbers("[01]"), Err(NumberTextError::Malformed));
        assert_eq!(quote_json_numbers("[1.]"), Err(NumberTextError::Malformed));
        assert_eq!(quote_json_numbers("[-]"), Err(NumberTextError::Malformed));
        assert_eq!(quote_json_numbers("{}").unwrap(), "{}");
        assert_eq!(quote_json_numbers("").unwrap(), "");
    }
}
