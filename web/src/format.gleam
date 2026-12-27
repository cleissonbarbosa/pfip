//// Pure string-based pt-BR formatting for money, percentages, quantities, and dates.
//// Instants are the one exception: they are shown in the `America/Sao_Paulo`
//// zone through `src/ffi/datetime.ffi.mjs`.
////
//// Money and quantities NEVER pass through IEEE 754 floats (AGENTS.md rule 3).
//// Rounding for display uses half-to-even ("metade para o par"), matching
//// `docs/dominio/calculos.md` and `rust_decimal::RoundingStrategy::MidpointNearestEven`.

import gleam/int
import gleam/list
import gleam/string

const discreet_mask = "•••"

/// Formats a canonical decimal amount string with its currency symbol in pt-BR.
/// When `discreet` is True, hides the value with `"•••"`.
pub fn format_money(
  amount: String,
  currency: String,
  discreet: Bool,
) -> String {
  case discreet {
    True -> discreet_mask
    False -> {
      let #(sign, symbol, integer_grouped, cents) =
        format_money_parts(amount, currency)
      sign <> symbol <> " " <> integer_grouped <> "," <> cents
    }
  }
}

/// Splits a canonical decimal money string into display parts:
/// `#(sign, symbol, integer_grouped, cents)` where:
/// - `sign` is `"-"` for negative non-zero values, `""` otherwise
/// - `symbol` is `"R$"`, `"US$"`, `"€"`, or the currency code
/// - `integer_grouped` is the pt-BR dot-grouped integer part (e.g. `"1.234.567"`)
/// - `cents` is the 2-digit fractional part (e.g. `"80"`)
///
/// Designed for `type_total`, where currency symbol and cents render at half
/// scale on the same baseline (`docs/interface/design/fundamentos-visuais.md`).
pub fn format_money_parts(
  amount: String,
  currency: String,
) -> #(String, String, String, String) {
  let rounded = round_decimal_string(amount, 2)
  let #(negative, int_part, frac_part) = split_rounded(rounded)
  let sign = case negative {
    True -> "-"
    False -> ""
  }
  let symbol = currency_symbol(currency)
  let integer_grouped = group_thousands(int_part)
  let cents = string.pad_end(frac_part, to: 2, with: "0")
  #(sign, symbol, integer_grouped, cents)
}

/// Rounds a canonical decimal string to `decimals` fractional digits using
/// half-to-even ("metade para o par") purely via string digit manipulation.
/// Normalizes negative zero (e.g. `"-0.001"` at 2dp -> `"0.00"`).
pub fn round_decimal_string(value: String, decimals: Int) -> String {
  let dp = int.max(decimals, 0)
  let trimmed = string.trim(value)
  let #(negative, unsigned) = extract_sign(trimmed)
  let #(raw_int, raw_frac) = case string.split_once(unsigned, ".") {
    Ok(parts) -> parts
    Error(Nil) -> #(unsigned, "")
  }

  case is_valid_digits(raw_int) && is_valid_digits(raw_frac) {
    False -> value
    True -> {
      let int_part = strip_leading_zeros(raw_int)
      let #(final_int, final_frac) = round_parts(int_part, raw_frac, dp)
      let is_zero = all_zeros(final_int) && all_zeros(final_frac)
      let sign = case negative && !is_zero {
        True -> "-"
        False -> ""
      }
      case dp {
        0 -> sign <> final_int
        _ -> sign <> final_int <> "." <> final_frac
      }
    }
  }
}

/// Formats a percentage string (already in percent units, e.g. `"39.52"`)
/// in pt-BR with 2 decimal places (`"39,52%"`).
pub fn format_percent(pct: String) -> String {
  let rounded = round_decimal_string(pct, 2)
  let #(negative, int_part, frac_part) = split_rounded(rounded)
  let sign = case negative {
    True -> "-"
    False -> ""
  }
  let cents = string.pad_end(frac_part, to: 2, with: "0")
  sign <> group_thousands(int_part) <> "," <> cents <> "%"
}

/// Formats a signed percentage variation in pt-BR (`"+0,56%"`, `"-0,56%"`, `"0,00%"`).
/// Always shows `+` for strictly positive values and `-` for strictly negative
/// values so color is never the sole indicator.
pub fn format_signed_percent(pct: String) -> String {
  let rounded = round_decimal_string(pct, 2)
  let #(negative, int_part, frac_part) = split_rounded(rounded)
  let is_zero = all_zeros(int_part) && all_zeros(frac_part)
  let sign = case negative, is_zero {
    True, False -> "-"
    False, False -> "+"
    _, True -> ""
  }
  let cents = string.pad_end(frac_part, to: 2, with: "0")
  sign <> group_thousands(int_part) <> "," <> cents <> "%"
}

/// Formats an asset quantity string in pt-BR preserving arbitrary significant
/// decimal precision (up to 18+ decimals) while trimming redundant trailing
/// fractional zeros. Returns `"•••"` when `discreet` is True.
pub fn format_quantity(qty: String, discreet: Bool) -> String {
  case discreet {
    True -> discreet_mask
    False -> {
      let trimmed = string.trim(qty)
      let #(negative, unsigned) = extract_sign(trimmed)
      let #(raw_int, raw_frac) = case string.split_once(unsigned, ".") {
        Ok(parts) -> parts
        Error(Nil) -> #(unsigned, "")
      }

      case is_valid_digits(raw_int) && is_valid_digits(raw_frac) {
        False -> qty
        True -> {
          let int_part = strip_leading_zeros(raw_int)
          let frac_part = strip_trailing_zeros(raw_frac)
          let is_zero = all_zeros(int_part) && all_zeros(frac_part)
          let sign = case negative && !is_zero {
            True -> "-"
            False -> ""
          }
          let grouped = group_thousands(int_part)
          case frac_part {
            "" -> sign <> grouped
            _ -> sign <> grouped <> "," <> frac_part
          }
        }
      }
    }
  }
}

/// Formats an ISO-8601 date `"YYYY-MM-DD"` as `"DD/MM/YYYY"`.
pub fn format_date(iso_date: String) -> String {
  case string.split(string.trim(iso_date), "-") {
    [year, month, day] ->
      case
        string.length(year) == 4
        && string.length(month) == 2
        && string.length(day) == 2
        && is_valid_digits(year)
        && is_valid_digits(month)
        && is_valid_digits(day)
      {
        True -> day <> "/" <> month <> "/" <> year
        False -> iso_date
      }
    _ -> iso_date
  }
}

/// The platform's reference time zone (`docs/arquitetura/backend.md`). Every
/// instant is shown in it.
const reference_time_zone = "America/Sao_Paulo"

/// Formats an ISO-8601 UTC instant (`"2026-12-07T14:03:11Z"`) as
/// `"DD/MM/YYYY HH:MM"` in the reference time zone (`"07/12/2026 11:03"`).
///
/// The zone conversion is delegated to the browser's `Intl.DateTimeFormat`;
/// no offset is hard-coded. A value without a zone designator is read as UTC.
/// Text that is not a valid instant is returned unchanged.
pub fn format_datetime(iso_utc: String) -> String {
  case format_instant_in_zone(iso_utc, reference_time_zone) {
    "" -> iso_utc
    formatted -> formatted
  }
}

@external(javascript, "./ffi/datetime.ffi.mjs", "formatInstantInZone")
fn format_instant_in_zone(iso_instant: String, time_zone: String) -> String

fn currency_symbol(currency: String) -> String {
  case currency {
    "BRL" -> "R$"
    "USD" -> "US$"
    "EUR" -> "€"
    other -> other
  }
}

fn extract_sign(s: String) -> #(Bool, String) {
  case s {
    "-" <> rest -> #(True, rest)
    "+" <> rest -> #(False, rest)
    _ -> #(False, s)
  }
}

fn split_rounded(rounded: String) -> #(Bool, String, String) {
  let #(negative, unsigned) = extract_sign(rounded)
  case string.split_once(unsigned, ".") {
    Ok(#(i, f)) -> #(negative, i, f)
    Error(Nil) -> #(negative, unsigned, "")
  }
}

fn round_parts(
  int_part: String,
  frac_part: String,
  dp: Int,
) -> #(String, String) {
  let frac_len = string.length(frac_part)
  case frac_len <= dp {
    True -> #(int_part, string.pad_end(frac_part, to: dp, with: "0"))
    False -> {
      let kept_frac = string.slice(frac_part, at_index: 0, length: dp)
      let dropped = string.drop_start(frac_part, up_to: dp)
      let combined = int_part <> kept_frac
      let should_round_up = decide_half_to_even(combined, dropped)
      case should_round_up {
        False -> #(int_part, kept_frac)
        True -> {
          let incremented =
            combined
            |> string.to_graphemes
            |> increment_digits
            |> string.concat
          case dp {
            0 -> #(incremented, "")
            _ -> {
              let total_len = string.length(incremented)
              let int_len = total_len - dp
              let new_int =
                string.slice(incremented, at_index: 0, length: int_len)
              let new_frac = string.drop_start(incremented, up_to: int_len)
              #(new_int, new_frac)
            }
          }
        }
      }
    }
  }
}

fn decide_half_to_even(kept_digits: String, dropped_digits: String) -> Bool {
  case string.pop_grapheme(dropped_digits) {
    Error(Nil) -> False
    Ok(#(first, tail)) ->
      case first {
        "6" | "7" | "8" | "9" -> True
        "0" | "1" | "2" | "3" | "4" -> False
        "5" ->
          case all_zeros(tail) {
            False -> True
            True -> is_last_digit_odd(kept_digits)
          }
        _ -> False
      }
  }
}

fn is_last_digit_odd(digits: String) -> Bool {
  case string.last(digits) {
    Ok("1") | Ok("3") | Ok("5") | Ok("7") | Ok("9") -> True
    _ -> False
  }
}

fn increment_digits(digits: List(String)) -> List(String) {
  increment_reversed(list.reverse(digits), True, [])
}

fn increment_reversed(
  reversed: List(String),
  carry: Bool,
  acc: List(String),
) -> List(String) {
  case reversed, carry {
    [], True -> ["1", ..acc]
    [], False -> acc
    [d, ..rest], False -> increment_reversed(rest, False, [d, ..acc])
    [d, ..rest], True ->
      case d {
        "0" -> increment_reversed(rest, False, ["1", ..acc])
        "1" -> increment_reversed(rest, False, ["2", ..acc])
        "2" -> increment_reversed(rest, False, ["3", ..acc])
        "3" -> increment_reversed(rest, False, ["4", ..acc])
        "4" -> increment_reversed(rest, False, ["5", ..acc])
        "5" -> increment_reversed(rest, False, ["6", ..acc])
        "6" -> increment_reversed(rest, False, ["7", ..acc])
        "7" -> increment_reversed(rest, False, ["8", ..acc])
        "8" -> increment_reversed(rest, False, ["9", ..acc])
        "9" -> increment_reversed(rest, True, ["0", ..acc])
        _ -> increment_reversed(rest, False, [d, ..acc])
      }
  }
}

fn group_thousands(digits: String) -> String {
  digits
  |> string.to_graphemes
  |> list.reverse
  |> list.sized_chunk(into: 3)
  |> list.map(fn(chunk) { chunk |> list.reverse |> string.concat })
  |> list.reverse
  |> string.join(with: ".")
}

fn strip_leading_zeros(digits: String) -> String {
  let stripped =
    digits
    |> string.to_graphemes
    |> list.drop_while(fn(c) { c == "0" })
    |> string.concat
  case stripped {
    "" -> "0"
    _ -> stripped
  }
}

fn strip_trailing_zeros(digits: String) -> String {
  digits
  |> string.to_graphemes
  |> list.reverse
  |> list.drop_while(fn(c) { c == "0" })
  |> list.reverse
  |> string.concat
}

fn all_zeros(digits: String) -> Bool {
  digits
  |> string.to_graphemes
  |> list.all(fn(c) { c == "0" })
}

fn is_valid_digits(s: String) -> Bool {
  s
  |> string.to_graphemes
  |> list.all(fn(c) {
    case c {
      "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" -> True
      _ -> False
    }
  })
}
