use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read};
use std::str::FromStr;

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use pfip_domain::Currency;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::Value;

use crate::error::MarketError;
use crate::types::{
    MarketSource, QuotedFxRate, QuotedHoliday, QuotedIndexValue, QuotedPrice, TesouroQuote,
    index_code_for_sgs,
};

/// Strips leading UTF-8 BOM if present.
fn strip_bom(input: &str) -> &str {
    input.strip_prefix('\u{feff}').unwrap_or(input)
}

/// Extracts only ASCII digits from a CNPJ string so formatted and unformatted forms match identically.
pub fn normalize_cnpj(input: &str) -> String {
    input.chars().filter(char::is_ascii_digit).collect()
}

/// Parses a Brazilian-formatted decimal string (`.` thousands separator, `,` decimal separator)
/// into an exact [`Decimal`].
///
/// Examples:
/// - `"15.432,89"` -> `15432.89`
/// - `"6,12"` -> `6.12`
/// - `"-1.234,56"` -> `-1234.56`
/// - `"1.000"` -> `1000`
pub fn parse_br_decimal(input: &str) -> Result<Decimal, MarketError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(MarketError::parse_generic(
            "decimal_br",
            "Valor decimal brasileiro vazio.",
        ));
    }

    let (sign, rest) = if let Some(stripped) = trimmed.strip_prefix('-') {
        ("-", stripped)
    } else if let Some(stripped) = trimmed.strip_prefix('+') {
        ("", stripped)
    } else {
        ("", trimmed)
    };

    if rest.is_empty() {
        return Err(MarketError::parse_generic(
            "decimal_br",
            format!("Valor decimal brasileiro inválido: '{input}'."),
        ));
    }

    let comma_count = rest.bytes().filter(|&b| b == b',').count();
    if comma_count > 1 {
        return Err(MarketError::parse_generic(
            "decimal_br",
            format!("Múltiplos separadores decimais em '{input}'."),
        ));
    }

    let (int_part, frac_part) = match rest.split_once(',') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };

    if int_part.is_empty() {
        return Err(MarketError::parse_generic(
            "decimal_br",
            format!("Parte inteira ausente em '{input}'."),
        ));
    }

    // Validate dot grouping when thousands separators are present.
    let int_digits = if int_part.contains('.') {
        let mut groups = int_part.split('.');
        let first = groups.next().unwrap_or("");
        if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
            return Err(MarketError::parse_generic(
                "decimal_br",
                format!("Separador de milhar inválido em '{input}'."),
            ));
        }
        let mut buf = String::with_capacity(int_part.len());
        buf.push_str(first);
        for g in groups {
            if g.len() != 3 || !g.bytes().all(|b| b.is_ascii_digit()) {
                return Err(MarketError::parse_generic(
                    "decimal_br",
                    format!("Separador de milhar inválido em '{input}'."),
                ));
            }
            buf.push_str(g);
        }
        buf
    } else {
        if !int_part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(MarketError::parse_generic(
                "decimal_br",
                format!("Caracteres inválidos na parte inteira de '{input}'."),
            ));
        }
        int_part.to_string()
    };

    let canonical = match frac_part {
        Some(f) => {
            if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
                return Err(MarketError::parse_generic(
                    "decimal_br",
                    format!("Parte fracionária inválida em '{input}'."),
                ));
            }
            format!("{sign}{int_digits}.{f}")
        }
        None => format!("{sign}{int_digits}"),
    };

    Decimal::from_str_exact(&canonical).map_err(|e| {
        MarketError::parse_generic(
            "decimal_br",
            format!("Não foi possível converter '{input}' em decimal exato: {e}"),
        )
    })
}

/// Parses a standard dot-decimal string (falling back to Brazilian comma-decimal when a comma is present).
fn parse_flexible_decimal(source: MarketSource, input: &str) -> Result<Decimal, MarketError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(MarketError::parse(source, "Valor decimal vazio."));
    }
    if trimmed.contains(',') {
        return parse_br_decimal(trimmed).map_err(|e| MarketError::parse(source, e.to_string()));
    }
    Decimal::from_str(trimmed)
        .map_err(|e| MarketError::parse(source, format!("Valor decimal inválido '{trimmed}': {e}")))
}

/// Parses a Brazilian date formatted as `DD/MM/YYYY` into a [`jiff::civil::Date`].
pub fn parse_br_date(input: &str) -> Result<Date, MarketError> {
    let trimmed = input.trim();
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() != 3 || parts[0].len() != 2 || parts[1].len() != 2 || parts[2].len() != 4 {
        return Err(MarketError::parse_generic(
            "date_br",
            format!("Data fora do formato DD/MM/AAAA: '{input}'."),
        ));
    }
    let day: i8 = parts[0].parse().map_err(|_| {
        MarketError::parse_generic("date_br", format!("Dia inválido em '{input}'."))
    })?;
    let month: i8 = parts[1].parse().map_err(|_| {
        MarketError::parse_generic("date_br", format!("Mês inválido em '{input}'."))
    })?;
    let year: i16 = parts[2].parse().map_err(|_| {
        MarketError::parse_generic("date_br", format!("Ano inválido em '{input}'."))
    })?;
    Date::new(year, month, day).map_err(|e| {
        MarketError::parse_generic("date_br", format!("Data civil inválida '{input}': {e}"))
    })
}

/// Parses an ISO date prefix `YYYY-MM-DD` (tolerating trailing time components such as ` 13:05:12` or `T20:00:00Z`).
fn parse_iso_date_prefix(source: MarketSource, input: &str) -> Result<Date, MarketError> {
    let trimmed = input.trim();
    if trimmed.len() < 10 {
        return Err(MarketError::parse(
            source,
            format!("Data ISO inválida: '{input}'."),
        ));
    }
    let prefix = &trimmed[..10];
    Date::from_str(prefix)
        .map_err(|e| MarketError::parse(source, format!("Data ISO inválida '{input}': {e}")))
}

/// Formats a [`Date`] as `DD/MM/YYYY` for BCB SGS query parameters.
pub fn format_br_date(date: Date) -> String {
    format!("{:02}/{:02}/{:04}", date.day(), date.month(), date.year())
}

/// Formats a [`Date`] as `MM-DD-YYYY` for BCB PTAX OData query parameters.
pub fn format_ptax_date(date: Date) -> String {
    format!("{:02}-{:02}-{:04}", date.month(), date.day(), date.year())
}

/// Converts a Unix timestamp in seconds to a UTC civil [`Date`].
fn unix_seconds_to_utc_date(source: MarketSource, secs: i64) -> Result<Date, MarketError> {
    let ts = Timestamp::from_second(secs).map_err(|e| {
        MarketError::parse(source, format!("Timestamp Unix inválido ({secs}s): {e}"))
    })?;
    Ok(TimeZone::UTC.to_datetime(ts).date())
}

/// Converts a Unix timestamp in milliseconds to a UTC civil [`Date`].
fn unix_millis_to_utc_date(source: MarketSource, millis: i64) -> Result<Date, MarketError> {
    let ts = Timestamp::from_millisecond(millis).map_err(|e| {
        MarketError::parse(
            source,
            format!("Timestamp Unix em milissegundos inválido ({millis}ms): {e}"),
        )
    })?;
    Ok(TimeZone::UTC.to_datetime(ts).date())
}

// ============================================================================
// 1. BCB SGS JSON parser
// ============================================================================

#[derive(Deserialize)]
struct BcbSgsRow {
    data: String,
    valor: String,
}

/// Parses BCB SGS JSON (`[{"data":"04/12/2026","valor":"0.043739"}, ...]`).
///
/// SGS publishes the rate series in percent; each value is divided by 100 and
/// returned as a decimal fraction (`"0.043739"` becomes `0.00043739`).
pub fn parse_bcb_sgs(body: &str, series_code: u32) -> Result<Vec<QuotedIndexValue>, MarketError> {
    let raw_rows: Vec<BcbSgsRow> = serde_json::from_str(body).map_err(|e| {
        MarketError::parse(
            MarketSource::BcbSgs,
            format!("JSON inválido da série SGS {series_code}: {e}"),
        )
    })?;

    let index_code = index_code_for_sgs(series_code);
    let mut by_date: BTreeMap<Date, QuotedIndexValue> = BTreeMap::new();

    for row in raw_rows {
        let date = parse_br_date(&row.data)
            .map_err(|e| MarketError::parse(MarketSource::BcbSgs, e.to_string()))?;
        let percent = parse_flexible_decimal(MarketSource::BcbSgs, &row.valor)?;
        // The rate series fetched from SGS (CDI, Selic, Selic target, IPCA, IGP-M)
        // are published in percent; the platform stores decimal fractions.
        let value = percent
            .checked_div(Decimal::ONE_HUNDRED)
            .map(|v| v.normalize())
            .ok_or_else(|| {
                MarketError::parse(
                    MarketSource::BcbSgs,
                    format!(
                        "Valor fora do intervalo na série SGS {series_code}: {}",
                        row.valor
                    ),
                )
            })?;
        by_date.insert(
            date,
            QuotedIndexValue {
                index_code: index_code.clone(),
                date,
                value,
                source: MarketSource::BcbSgs,
            },
        );
    }

    Ok(by_date.into_values().collect())
}

// ============================================================================
// 2. BCB PTAX OData JSON parser
// ============================================================================

#[derive(Deserialize)]
struct BcbPtaxEnvelope {
    value: Vec<BcbPtaxRow>,
}

#[derive(Deserialize)]
struct BcbPtaxRow {
    #[serde(rename = "cotacaoCompra")]
    cotacao_compra: Decimal,
    #[serde(rename = "cotacaoVenda")]
    cotacao_venda: Decimal,
    #[serde(rename = "dataHoraCotacao")]
    data_hora_cotacao: String,
}

/// Parses BCB PTAX OData JSON (`{"value":[{"cotacaoCompra":5.4120,"cotacaoVenda":5.4126,"dataHoraCotacao":"2026-12-04 13:05:12.345"}]}`).
///
/// When multiple intraday quotes exist for the same civil date, keeps the latest timestamp.
pub fn parse_bcb_ptax(body: &str, currency: Currency) -> Result<Vec<QuotedFxRate>, MarketError> {
    let envelope: BcbPtaxEnvelope = serde_json::from_str(body).map_err(|e| {
        MarketError::parse(
            MarketSource::BcbPtax,
            format!("JSON inválido da API PTAX: {e}"),
        )
    })?;

    let mut by_date: BTreeMap<Date, (String, QuotedFxRate)> = BTreeMap::new();

    for row in envelope.value {
        let date = parse_iso_date_prefix(MarketSource::BcbPtax, &row.data_hora_cotacao)?;
        if row.cotacao_compra <= Decimal::ZERO || row.cotacao_venda <= Decimal::ZERO {
            return Err(MarketError::parse(
                MarketSource::BcbPtax,
                format!(
                    "Taxa PTAX não positiva em {date}: compra={}, venda={}",
                    row.cotacao_compra, row.cotacao_venda
                ),
            ));
        }

        let replace = match by_date.get(&date) {
            Some((existing_ts, _)) => row.data_hora_cotacao >= *existing_ts,
            None => true,
        };
        if replace {
            by_date.insert(
                date,
                (
                    row.data_hora_cotacao,
                    QuotedFxRate {
                        currency: currency.clone(),
                        date,
                        buy: row.cotacao_compra,
                        sell: row.cotacao_venda,
                        source: MarketSource::BcbPtax,
                    },
                ),
            );
        }
    }

    Ok(by_date.into_values().map(|(_, rate)| rate).collect())
}

// ============================================================================
// 3. Tesouro Transparente CSV parser
// ============================================================================

/// Parses Tesouro Transparente semicolon-delimited CSV (`Tipo Titulo;Data Vencimento;Data Base;...`).
///
/// If `filter_titles` is `Some` and non-empty, keeps rows whose title type or `"{Tipo Titulo} {YYYY}"`
/// key matches any filter entry (case-insensitively).
pub fn parse_tesouro_csv(
    body: &str,
    filter_titles: Option<&[String]>,
) -> Result<Vec<TesouroQuote>, MarketError> {
    let cleaned = strip_bom(body);
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(b';')
        .trim(csv::Trim::All)
        .from_reader(cleaned.as_bytes());

    let headers = reader
        .headers()
        .map_err(|e| {
            MarketError::parse(
                MarketSource::TesouroTransparente,
                format!("Cabeçalho CSV inválido do Tesouro Direto: {e}"),
            )
        })?
        .clone();

    let col = |name: &str| -> Result<usize, MarketError> {
        headers
            .iter()
            .position(|h| h.trim().eq_ignore_ascii_case(name))
            .ok_or_else(|| {
                MarketError::parse(
                    MarketSource::TesouroTransparente,
                    format!("Coluna obrigatória '{name}' ausente no CSV do Tesouro Direto."),
                )
            })
    };

    let idx_type = col("Tipo Titulo")?;
    let idx_maturity = col("Data Vencimento")?;
    let idx_base_date = col("Data Base")?;
    let idx_rate_buy = col("Taxa Compra Manha")?;
    let idx_rate_sell = col("Taxa Venda Manha")?;
    let idx_pu_buy = col("PU Compra Manha")?;
    let idx_pu_sell = col("PU Venda Manha")?;
    let idx_pu_base = col("PU Base Manha")?;

    let normalized_filters: Option<Vec<String>> = filter_titles
        .filter(|list| !list.is_empty())
        .map(|list| list.iter().map(|s| s.trim().to_ascii_lowercase()).collect());

    let mut quotes = Vec::new();
    for (row_idx, record_res) in reader.records().enumerate() {
        let record = record_res.map_err(|e| {
            MarketError::parse(
                MarketSource::TesouroTransparente,
                format!(
                    "Linha {} inválida no CSV do Tesouro Direto: {e}",
                    row_idx + 2
                ),
            )
        })?;

        let field = |idx: usize| -> Result<&str, MarketError> {
            record.get(idx).ok_or_else(|| {
                MarketError::parse(
                    MarketSource::TesouroTransparente,
                    format!(
                        "Coluna {idx} ausente na linha {} do CSV do Tesouro Direto.",
                        row_idx + 2
                    ),
                )
            })
        };

        let title_type = field(idx_type)?.trim().to_string();
        let maturity_date = parse_br_date(field(idx_maturity)?)
            .map_err(|e| MarketError::parse(MarketSource::TesouroTransparente, e.to_string()))?;
        let base_date = parse_br_date(field(idx_base_date)?)
            .map_err(|e| MarketError::parse(MarketSource::TesouroTransparente, e.to_string()))?;

        let title_key = format!("{} {}", title_type, maturity_date.year());
        let title_full = format!("{title_type} {maturity_date}");

        if let Some(filters) = &normalized_filters {
            let t_lower = title_type.to_ascii_lowercase();
            let k_lower = title_key.to_ascii_lowercase();
            let f_lower = title_full.to_ascii_lowercase();
            if !filters
                .iter()
                .any(|f| f == &t_lower || f == &k_lower || f == &f_lower)
            {
                continue;
            }
        }

        let parse_dec = |idx: usize| -> Result<Decimal, MarketError> {
            parse_br_decimal(field(idx)?)
                .map_err(|e| MarketError::parse(MarketSource::TesouroTransparente, e.to_string()))
        };

        quotes.push(TesouroQuote {
            title_type,
            maturity_date,
            base_date,
            rate_buy: parse_dec(idx_rate_buy)?,
            rate_sell: parse_dec(idx_rate_sell)?,
            pu_buy: parse_dec(idx_pu_buy)?,
            pu_sell: parse_dec(idx_pu_sell)?,
            pu_base: parse_dec(idx_pu_base)?,
        });
    }

    quotes.sort_by(|a, b| {
        a.title_key()
            .cmp(&b.title_key())
            .then_with(|| a.base_date.cmp(&b.base_date))
    });

    Ok(quotes)
}

/// Convenience helper returning mark-to-market [`QuotedPrice`] values from Tesouro Transparente CSV.
pub fn parse_tesouro_prices(
    body: &str,
    filter_titles: Option<&[String]>,
) -> Result<Vec<QuotedPrice>, MarketError> {
    Ok(parse_tesouro_csv(body, filter_titles)?
        .into_iter()
        .map(|q| q.to_quoted_price())
        .collect())
}

// ============================================================================
// 4. CVM INF_DIARIO CSV (RCVM 175 v4.0 + legacy fallback) and ZIP parser
// ============================================================================

/// Parses a CVM `INF_DIARIO` CSV (supporting RCVM 175 v4.0 `CNPJ_FUNDO_CLASSE` and legacy `CNPJ_FUNDO`).
pub fn parse_cvm_csv(
    body: &str,
    filter_cnpjs: Option<&[String]>,
) -> Result<Vec<QuotedPrice>, MarketError> {
    let cleaned = strip_bom(body);
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(b';')
        .trim(csv::Trim::All)
        .from_reader(cleaned.as_bytes());

    let headers = reader
        .headers()
        .map_err(|e| {
            MarketError::parse(
                MarketSource::Cvm,
                format!("Cabeçalho CSV inválido da CVM: {e}"),
            )
        })?
        .clone();

    let idx_cnpj = headers
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case("CNPJ_FUNDO_CLASSE"))
        .or_else(|| {
            headers
                .iter()
                .position(|h| h.trim().eq_ignore_ascii_case("CNPJ_FUNDO"))
        })
        .ok_or_else(|| {
            MarketError::parse(
                MarketSource::Cvm,
                "Coluna de CNPJ ('CNPJ_FUNDO_CLASSE' ou 'CNPJ_FUNDO') ausente no CSV da CVM.",
            )
        })?;

    let idx_date = headers
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case("DT_COMPTC"))
        .ok_or_else(|| {
            MarketError::parse(
                MarketSource::Cvm,
                "Coluna 'DT_COMPTC' ausente no CSV da CVM.",
            )
        })?;

    let idx_quota = headers
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case("VL_QUOTA"))
        .ok_or_else(|| {
            MarketError::parse(
                MarketSource::Cvm,
                "Coluna 'VL_QUOTA' ausente no CSV da CVM.",
            )
        })?;

    let filter_set: Option<HashSet<String>> = filter_cnpjs
        .filter(|list| !list.is_empty())
        .map(|list| list.iter().map(|c| normalize_cnpj(c)).collect());

    let mut by_key: BTreeMap<(String, Date), QuotedPrice> = BTreeMap::new();

    for (row_idx, record_res) in reader.records().enumerate() {
        let record = record_res.map_err(|e| {
            MarketError::parse(
                MarketSource::Cvm,
                format!("Linha {} inválida no CSV da CVM: {e}", row_idx + 2),
            )
        })?;

        let raw_cnpj = record
            .get(idx_cnpj)
            .ok_or_else(|| {
                MarketError::parse(
                    MarketSource::Cvm,
                    format!("CNPJ ausente na linha {} do CSV da CVM.", row_idx + 2),
                )
            })?
            .trim();

        if let Some(allowed) = &filter_set
            && !allowed.contains(&normalize_cnpj(raw_cnpj))
        {
            continue;
        }

        let raw_date = record.get(idx_date).ok_or_else(|| {
            MarketError::parse(
                MarketSource::Cvm,
                format!("Data ausente na linha {} do CSV da CVM.", row_idx + 2),
            )
        })?;
        let date = parse_iso_date_prefix(MarketSource::Cvm, raw_date)?;

        let raw_quota = record.get(idx_quota).ok_or_else(|| {
            MarketError::parse(
                MarketSource::Cvm,
                format!("Cota ausente na linha {} do CSV da CVM.", row_idx + 2),
            )
        })?;
        let close = parse_flexible_decimal(MarketSource::Cvm, raw_quota)?;

        by_key.insert(
            (raw_cnpj.to_string(), date),
            QuotedPrice {
                symbol: raw_cnpj.to_string(),
                date,
                close,
                currency: Currency::brl(),
                source: MarketSource::Cvm,
                suspect: false,
            },
        );
    }

    Ok(by_key.into_values().collect())
}

/// Extracts all `.csv` entries from a monthly CVM `INF_DIARIO` ZIP archive and parses fund quotas.
pub fn parse_cvm_zip(
    bytes: &[u8],
    filter_cnpjs: Option<&[String]>,
) -> Result<Vec<QuotedPrice>, MarketError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| {
        MarketError::parse(
            MarketSource::Cvm,
            format!("Arquivo ZIP inválido da CVM: {e}"),
        )
    })?;

    let mut found_csv = false;
    let mut all_prices = Vec::new();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| {
            MarketError::parse(
                MarketSource::Cvm,
                format!("Falha ao ler entrada {i} do ZIP da CVM: {e}"),
            )
        })?;
        let entry_name = entry
            .name()
            .map_err(|e| {
                MarketError::parse(
                    MarketSource::Cvm,
                    format!("Falha ao ler nome da entrada {i} do ZIP da CVM: {e}"),
                )
            })?
            .into_owned();
        if !entry_name.to_ascii_lowercase().ends_with(".csv") {
            continue;
        }
        found_csv = true;
        let mut raw_bytes = Vec::new();
        entry.read_to_end(&mut raw_bytes).map_err(|e| {
            MarketError::parse(
                MarketSource::Cvm,
                format!("Falha ao descompactar '{entry_name}' do ZIP da CVM: {e}"),
            )
        })?;
        let text = String::from_utf8(raw_bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        let mut parsed = parse_cvm_csv(&text, filter_cnpjs)?;
        all_prices.append(&mut parsed);
    }

    if !found_csv {
        return Err(MarketError::parse(
            MarketSource::Cvm,
            "Nenhum arquivo .csv encontrado dentro do ZIP da CVM.",
        ));
    }

    all_prices.sort_by(|a, b| a.symbol.cmp(&b.symbol).then_with(|| a.date.cmp(&b.date)));
    Ok(all_prices)
}

// ============================================================================
// 5. brapi JSON parser
// ============================================================================

#[derive(Deserialize)]
struct BrapiEnvelope {
    #[serde(default)]
    error: Option<bool>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    results: Vec<BrapiResult>,
}

#[derive(Deserialize)]
struct BrapiResult {
    symbol: String,
    #[serde(default)]
    currency: Option<String>,
    #[serde(rename = "regularMarketPrice", default)]
    regular_market_price: Option<Decimal>,
    #[serde(rename = "regularMarketTime", default)]
    regular_market_time: Option<String>,
    #[serde(rename = "historicalDataPrice", default)]
    historical_data_price: Vec<BrapiHistoricalPoint>,
}

#[derive(Deserialize)]
struct BrapiHistoricalPoint {
    date: i64,
    close: Option<Decimal>,
}

/// Parses brapi `/api/quote/{symbol}` JSON into daily [`QuotedPrice`] points.
pub fn parse_brapi_quote(body: &str) -> Result<Vec<QuotedPrice>, MarketError> {
    let envelope: BrapiEnvelope = serde_json::from_str(body).map_err(|e| {
        MarketError::parse(MarketSource::Brapi, format!("JSON inválido da brapi: {e}"))
    })?;

    if envelope.error == Some(true) {
        let msg = envelope
            .message
            .unwrap_or_else(|| "Erro desconhecido da brapi".to_string());
        return Err(MarketError::not_found(MarketSource::Brapi, msg));
    }

    if envelope.results.is_empty() {
        return Err(MarketError::not_found(
            MarketSource::Brapi,
            "Nenhum ativo retornado na resposta da brapi.",
        ));
    }

    let mut by_key: BTreeMap<(String, Date), QuotedPrice> = BTreeMap::new();

    for result in envelope.results {
        let currency = match result.currency.as_deref() {
            Some(c) if !c.trim().is_empty() => Currency::new(c.trim().to_ascii_uppercase())
                .map_err(|e| MarketError::parse(MarketSource::Brapi, e.to_string()))?,
            _ => Currency::brl(),
        };

        for point in result.historical_data_price {
            let Some(close) = point.close else {
                continue;
            };
            let date = unix_seconds_to_utc_date(MarketSource::Brapi, point.date)?;
            by_key.insert(
                (result.symbol.clone(), date),
                QuotedPrice {
                    symbol: result.symbol.clone(),
                    date,
                    close,
                    currency: currency.clone(),
                    source: MarketSource::Brapi,
                    suspect: false,
                },
            );
        }

        if let (Some(price), Some(time_str)) = (
            result.regular_market_price,
            result.regular_market_time.as_deref(),
        ) {
            let date = parse_iso_date_prefix(MarketSource::Brapi, time_str)?;
            by_key
                .entry((result.symbol.clone(), date))
                .or_insert_with(|| QuotedPrice {
                    symbol: result.symbol.clone(),
                    date,
                    close: price,
                    currency: currency.clone(),
                    source: MarketSource::Brapi,
                    suspect: false,
                });
        }
    }

    if by_key.is_empty() {
        return Err(MarketError::parse(
            MarketSource::Brapi,
            "Resposta da brapi não contém nenhum preço utilizável.",
        ));
    }

    Ok(by_key.into_values().collect())
}

// ============================================================================
// 6. CoinGecko JSON parsers (`simple/price` and `market_chart`)
// ============================================================================

/// Parses CoinGecko `/api/v3/simple/price` JSON into [`QuotedPrice`] entries (one per coin and currency).
pub fn parse_coingecko_simple_price(
    body: &str,
    fallback_date: Date,
) -> Result<Vec<QuotedPrice>, MarketError> {
    let root: BTreeMap<String, BTreeMap<String, Value>> =
        serde_json::from_str(body).map_err(|e| {
            MarketError::parse(
                MarketSource::CoinGecko,
                format!("JSON inválido do CoinGecko (simple/price): {e}"),
            )
        })?;

    if root.is_empty() {
        return Err(MarketError::not_found(
            MarketSource::CoinGecko,
            "Nenhum criptoativo retornado pelo CoinGecko.",
        ));
    }

    let mut prices = Vec::new();
    for (coin_id, fields) in root {
        let date = match fields.get("last_updated_at").and_then(Value::as_i64) {
            Some(ts) => unix_seconds_to_utc_date(MarketSource::CoinGecko, ts)?,
            None => fallback_date,
        };

        for (key, value) in &fields {
            if key == "last_updated_at"
                || key.ends_with("_24h_vol")
                || key.ends_with("_24h_change")
                || key.ends_with("_market_cap")
            {
                continue;
            }
            if key.len() != 3 || !key.bytes().all(|b| b.is_ascii_alphabetic()) {
                continue;
            }
            let currency = Currency::new(key.to_ascii_uppercase())
                .map_err(|e| MarketError::parse(MarketSource::CoinGecko, e.to_string()))?;
            let close: Decimal = serde_json::from_value(value.clone()).map_err(|e| {
                MarketError::parse(
                    MarketSource::CoinGecko,
                    format!("Preço inválido para '{coin_id}' em '{key}': {e}"),
                )
            })?;
            prices.push(QuotedPrice {
                symbol: coin_id.clone(),
                date,
                close,
                currency,
                source: MarketSource::CoinGecko,
                suspect: false,
            });
        }
    }

    prices.sort_by(|a, b| {
        a.symbol
            .cmp(&b.symbol)
            .then_with(|| a.currency.cmp(&b.currency))
            .then_with(|| a.date.cmp(&b.date))
    });

    Ok(prices)
}

#[derive(Deserialize)]
struct CoinGeckoMarketChart {
    prices: Vec<(i64, Decimal)>,
}

/// Parses CoinGecko `/api/v3/coins/{id}/market_chart` JSON (`{"prices":[[ts_ms, price], ...]}`).
///
/// Deduplicates multiple points on the same UTC date by retaining the latest timestamp for that day.
pub fn parse_coingecko_market_chart(
    body: &str,
    coin_id: &str,
    currency: Currency,
) -> Result<Vec<QuotedPrice>, MarketError> {
    let chart: CoinGeckoMarketChart = serde_json::from_str(body).map_err(|e| {
        MarketError::parse(
            MarketSource::CoinGecko,
            format!("JSON inválido do CoinGecko (market_chart): {e}"),
        )
    })?;

    let mut by_date: BTreeMap<Date, (i64, QuotedPrice)> = BTreeMap::new();
    for (ts_ms, close) in chart.prices {
        let date = unix_millis_to_utc_date(MarketSource::CoinGecko, ts_ms)?;
        let replace = match by_date.get(&date) {
            Some((existing_ts, _)) => ts_ms >= *existing_ts,
            None => true,
        };
        if replace {
            by_date.insert(
                date,
                (
                    ts_ms,
                    QuotedPrice {
                        symbol: coin_id.to_string(),
                        date,
                        close,
                        currency: currency.clone(),
                        source: MarketSource::CoinGecko,
                        suspect: false,
                    },
                ),
            );
        }
    }

    Ok(by_date.into_values().map(|(_, p)| p).collect())
}

// ============================================================================
// 7. Twelve Data JSON parser
// ============================================================================

#[derive(Deserialize)]
struct TwelveDataEnvelope {
    status: String,
    #[serde(default)]
    code: Option<u16>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    meta: Option<TwelveDataMeta>,
    #[serde(default)]
    values: Vec<TwelveDataPoint>,
}

#[derive(Deserialize)]
struct TwelveDataMeta {
    symbol: String,
    #[serde(default)]
    currency: Option<String>,
}

#[derive(Deserialize)]
struct TwelveDataPoint {
    datetime: String,
    close: String,
}

/// Parses Twelve Data `/time_series` JSON into daily [`QuotedPrice`] entries sorted by date ascending.
pub fn parse_twelvedata_timeseries(body: &str) -> Result<Vec<QuotedPrice>, MarketError> {
    let envelope: TwelveDataEnvelope = serde_json::from_str(body).map_err(|e| {
        MarketError::parse(
            MarketSource::TwelveData,
            format!("JSON inválido da Twelve Data: {e}"),
        )
    })?;

    if !envelope.status.eq_ignore_ascii_case("ok") {
        let msg = envelope
            .message
            .unwrap_or_else(|| "Erro retornado pela Twelve Data.".to_string());
        return match envelope.code {
            Some(429) => Err(MarketError::rate_limited(MarketSource::TwelveData, None)),
            Some(401 | 403) => Err(MarketError::missing_api_key(
                MarketSource::TwelveData,
                "twelvedata_api_key",
            )),
            Some(400 | 404) => Err(MarketError::not_found(MarketSource::TwelveData, msg)),
            other => Err(MarketError::http(MarketSource::TwelveData, other, msg)),
        };
    }

    let meta = envelope.meta.ok_or_else(|| {
        MarketError::parse(
            MarketSource::TwelveData,
            "Campo 'meta' ausente na resposta da Twelve Data.",
        )
    })?;

    let currency = match meta.currency.as_deref() {
        Some(c) if !c.trim().is_empty() => Currency::new(c.trim().to_ascii_uppercase())
            .map_err(|e| MarketError::parse(MarketSource::TwelveData, e.to_string()))?,
        _ => Currency::usd(),
    };

    let mut by_date: BTreeMap<Date, QuotedPrice> = BTreeMap::new();
    for point in envelope.values {
        let date = parse_iso_date_prefix(MarketSource::TwelveData, &point.datetime)?;
        let close = parse_flexible_decimal(MarketSource::TwelveData, &point.close)?;
        by_date.insert(
            date,
            QuotedPrice {
                symbol: meta.symbol.clone(),
                date,
                close,
                currency: currency.clone(),
                source: MarketSource::TwelveData,
                suspect: false,
            },
        );
    }

    Ok(by_date.into_values().collect())
}

// ============================================================================
// 8. BrasilAPI Holidays JSON parser
// ============================================================================

#[derive(Deserialize)]
struct BrasilApiHolidayRow {
    date: String,
    name: String,
    #[serde(rename = "type")]
    holiday_type: String,
}

/// Parses BrasilAPI `/api/feriados/v1/{year}` JSON into [`QuotedHoliday`] entries sorted by date ascending.
pub fn parse_brasilapi_holidays(body: &str) -> Result<Vec<QuotedHoliday>, MarketError> {
    let rows: Vec<BrasilApiHolidayRow> = serde_json::from_str(body).map_err(|e| {
        MarketError::parse(
            MarketSource::BrasilApi,
            format!("JSON inválido da BrasilAPI (feriados): {e}"),
        )
    })?;

    let mut by_date: BTreeMap<Date, QuotedHoliday> = BTreeMap::new();
    for row in rows {
        let date = parse_iso_date_prefix(MarketSource::BrasilApi, &row.date)?;
        by_date.insert(
            date,
            QuotedHoliday {
                calendar: "BR".to_string(),
                date,
                name: row.name,
                holiday_type: row.holiday_type,
            },
        );
    }

    Ok(by_date.into_values().collect())
}
