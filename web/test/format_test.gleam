import format

pub fn format_money_brl_test() {
  assert format.format_money("1234567.8", "BRL", False) == "R$ 1.234.567,80"
  assert format.format_money("0", "BRL", False) == "R$ 0,00"
  assert format.format_money("0.00", "BRL", False) == "R$ 0,00"
  assert format.format_money("42", "BRL", False) == "R$ 42,00"
  assert format.format_money("1000", "BRL", False) == "R$ 1.000,00"
  assert format.format_money("1234567.89", "BRL", False) == "R$ 1.234.567,89"
}

pub fn format_money_foreign_currencies_test() {
  assert format.format_money("-250", "USD", False) == "-US$ 250,00"
  assert format.format_money("1500.5", "USD", False) == "US$ 1.500,50"
  assert format.format_money("999.99", "EUR", False) == "€ 999,99"
  assert format.format_money("-1234.56", "EUR", False) == "-€ 1.234,56"
  assert format.format_money("500", "GBP", False) == "GBP 500,00"
  assert format.format_money("-10.25", "CHF", False) == "-CHF 10,25"
}

pub fn format_money_discreet_test() {
  assert format.format_money("1234.56", "BRL", True) == "•••"
  assert format.format_money("-250", "USD", True) == "•••"
  assert format.format_money("0", "BRL", True) == "•••"
}

pub fn format_money_negative_zero_normalized_test() {
  assert format.format_money("-0", "BRL", False) == "R$ 0,00"
  assert format.format_money("-0.00", "BRL", False) == "R$ 0,00"
  assert format.format_money("-0.004", "BRL", False) == "R$ 0,00"
  assert format.format_money("-0.005", "BRL", False) == "R$ 0,00"
  assert format.format_money("-0.006", "BRL", False) == "-R$ 0,01"
}

pub fn format_money_half_to_even_rounding_test() {
  // Exact half ties round to nearest even digit (calculos.md)
  assert format.format_money("1.005", "BRL", False) == "R$ 1,00"
  assert format.format_money("1.015", "BRL", False) == "R$ 1,02"
  assert format.format_money("1.025", "BRL", False) == "R$ 1,02"
  assert format.format_money("1.035", "BRL", False) == "R$ 1,04"
  assert format.format_money("12.345", "BRL", False) == "R$ 12,34"
  assert format.format_money("12.355", "BRL", False) == "R$ 12,36"
  // Strictly greater than half always rounds up
  assert format.format_money("1.00500001", "BRL", False) == "R$ 1,01"
  assert format.format_money("12.3451", "BRL", False) == "R$ 12,35"
  // Carry propagation across 9s
  assert format.format_money("9.995", "BRL", False) == "R$ 10,00"
  assert format.format_money("999.999", "BRL", False) == "R$ 1.000,00"
  assert format.format_money("-1.015", "USD", False) == "-US$ 1,02"
}

pub fn format_money_huge_precision_test() {
  // Beyond IEEE 754 float64 53-bit integer precision (2^53 = 9007199254740992)
  assert format.format_money("9007199254740993.12", "BRL", False)
    == "R$ 9.007.199.254.740.993,12"
  assert format.format_money("12345678901234567890123456.785", "BRL", False)
    == "R$ 12.345.678.901.234.567.890.123.456,78"
  assert format.format_money("12345678901234567890123456.795", "BRL", False)
    == "R$ 12.345.678.901.234.567.890.123.456,80"
}

pub fn format_money_parts_test() {
  assert format.format_money_parts("1234567.8", "BRL")
    == #("", "R$", "1.234.567", "80")
  assert format.format_money_parts("-250", "USD") == #("-", "US$", "250", "00")
  assert format.format_money_parts("0", "EUR") == #("", "€", "0", "00")
  assert format.format_money_parts("-0.001", "BRL") == #("", "R$", "0", "00")
}

pub fn round_decimal_string_test() {
  assert format.round_decimal_string("1.005", 2) == "1.00"
  assert format.round_decimal_string("1.015", 2) == "1.02"
  assert format.round_decimal_string("0.5", 0) == "0"
  assert format.round_decimal_string("1.5", 0) == "2"
  assert format.round_decimal_string("2.5", 0) == "2"
  assert format.round_decimal_string("00012.3", 2) == "12.30"
  assert format.round_decimal_string(".5", 2) == "0.50"
}

pub fn format_percent_test() {
  assert format.format_percent("39.52") == "39,52%"
  assert format.format_percent("-2.5") == "-2,50%"
  assert format.format_percent("0") == "0,00%"
  assert format.format_percent("100") == "100,00%"
  assert format.format_percent("12.345") == "12,34%"
  assert format.format_percent("12.3451") == "12,35%"
  assert format.format_percent("1234.5") == "1.234,50%"
}

pub fn format_signed_percent_test() {
  assert format.format_signed_percent("0.56") == "+0,56%"
  assert format.format_signed_percent("-0.56") == "-0,56%"
  assert format.format_signed_percent("0.00") == "0,00%"
  assert format.format_signed_percent("0") == "0,00%"
  assert format.format_signed_percent("-0.001") == "0,00%"
  assert format.format_signed_percent("0.001") == "0,00%"
  assert format.format_signed_percent("12.3") == "+12,30%"
}

pub fn format_quantity_test() {
  assert format.format_quantity("100", False) == "100"
  assert format.format_quantity("1000", False) == "1.000"
  assert format.format_quantity("100.0000", False) == "100"
  assert format.format_quantity("0.01234567", False) == "0,01234567"
  assert format.format_quantity("0.012345670000000000", False) == "0,01234567"
  assert format.format_quantity("0.000000000000000001", False)
    == "0,000000000000000001"
  assert format.format_quantity("1234.500000", False) == "1.234,5"
  assert format.format_quantity("-0.000000", False) == "0"
  assert format.format_quantity("-12.3400", False) == "-12,34"
  assert format.format_quantity("0.01234567", True) == "•••"
}

pub fn format_date_test() {
  assert format.format_date("2026-12-07") == "07/12/2026"
  assert format.format_date("2025-08-12") == "12/08/2025"
  assert format.format_date("2026-01-01") == "01/01/2026"
  assert format.format_date("invalid") == "invalid"
}

// Instants arrive in UTC and are shown in America/Sao_Paulo
// (docs/arquitetura/frontend.md). Checked by hand: since 2019 São Paulo has no
// daylight saving time and sits at UTC−3; in the 2018/2019 summer
// (04/11/2018 to 17/02/2019) it sat at UTC−2.
pub fn format_datetime_test() {
  // 14:03 UTC − 3 h = 11:03.
  assert format.format_datetime("2026-12-07T14:03:11Z") == "07/12/2026 11:03"
  // Fractional seconds are ignored: 09:05 UTC − 3 h = 06:05.
  assert format.format_datetime("2026-01-05T09:05:00.123Z")
    == "05/01/2026 06:05"
  assert format.format_datetime("2026-12-07T14:03:11+00:00")
    == "07/12/2026 11:03"
  // The same instant written with the São Paulo offset.
  assert format.format_datetime("2026-12-07T11:03:11-03:00")
    == "07/12/2026 11:03"
  // A value without a zone designator is read as UTC: 23:59 − 3 h = 20:59.
  assert format.format_datetime("2026-12-07 23:59:59") == "07/12/2026 20:59"
  assert format.format_datetime(" 2026-12-07T14:03:11Z ") == "07/12/2026 11:03"
}

pub fn format_datetime_crosses_midnight_test() {
  // 01:30 UTC on the 8th is 22:30 on the 7th in São Paulo.
  assert format.format_datetime("2026-12-08T01:30:00Z") == "07/12/2026 22:30"
  // 02:59 UTC on 1 January is still 31 December in São Paulo.
  assert format.format_datetime("2027-01-01T02:59:59Z") == "31/12/2026 23:59"
  // 03:00 UTC is São Paulo midnight, shown as 00:00, never 24:00.
  assert format.format_datetime("2027-01-01T03:00:00Z") == "01/01/2027 00:00"
}

pub fn format_datetime_uses_zone_rules_not_fixed_offset_test() {
  // 15/01/2019 was in daylight saving time (UTC−2): 12:00 UTC = 10:00.
  assert format.format_datetime("2019-01-15T12:00:00Z") == "15/01/2019 10:00"
  // 15/07/2019, after DST was abolished (UTC−3): 12:00 UTC = 09:00.
  assert format.format_datetime("2019-07-15T12:00:00Z") == "15/07/2019 09:00"
}

pub fn format_datetime_invalid_input_test() {
  assert format.format_datetime("invalid") == "invalid"
  assert format.format_datetime("") == ""
  // A civil date has no time and no zone: it is not an instant.
  assert format.format_datetime("2026-12-07") == "2026-12-07"
  assert format.format_datetime("2026-02-30T10:00:00Z")
    == "2026-02-30T10:00:00Z"
  assert format.format_datetime("2026-12-07T24:00:00Z")
    == "2026-12-07T24:00:00Z"
  assert format.format_datetime("2026-13-07T10:00:00Z")
    == "2026-13-07T10:00:00Z"
  assert format.format_datetime("07/12/2026 14:03") == "07/12/2026 14:03"
}

pub fn format_edge_cases_test() {
  assert format.format_money("+123.45", "BRL", False) == "R$ 123,45"
  assert format.format_money("  1234.5  ", "BRL", False) == "R$ 1.234,50"
  assert format.format_percent("-0.004") == "0,00%"
  assert format.format_quantity("1000000.000000000000000001", False)
    == "1.000.000,000000000000000001"
  assert format.format_quantity(".2500", False) == "0,25"
  assert format.format_quantity("0.0", False) == "0"
}
