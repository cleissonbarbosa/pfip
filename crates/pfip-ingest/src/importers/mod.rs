pub mod b3_movement;
pub mod b3_position;
pub mod b3_trades;
pub mod coinbase_api;
pub mod coinbase_csv;
pub mod pluggy_api;

pub use b3_movement::B3MovementImporter;
pub use b3_position::B3PositionImporter;
pub use b3_trades::B3TradesImporter;
pub use coinbase_api::{COINBASE_API_FORMAT, CoinbaseApiImporter};
pub use coinbase_csv::CoinbaseCsvImporter;
pub use pluggy_api::PluggyApiImporter;

use std::collections::{BTreeMap, BTreeSet};

use calamine::Data;
use jiff::civil::Date;
use pfip_domain::{AssetKind, Currency, round_half_to_even};
use rust_decimal::Decimal;

use crate::text::normalize_pt_text;
use crate::types::ParsedNewAsset;
use crate::xlsx::{cell_to_string, row_is_empty};

/// Resolves an institution name from a statement row against the caller's mapping
/// (exact match first, then Portuguese accent-insensitive normalized match).
///
/// Any unmapped institution is recorded once in `unmapped_institutions` (never silently
/// forgotten), while falling back to `default_account_id` if provided.
pub(crate) fn resolve_institution_account(
    institution_name: Option<&str>,
    institution_to_account: &BTreeMap<String, i64>,
    default_account_id: Option<i64>,
    unmapped_institutions: &mut Vec<String>,
) -> Option<i64> {
    let raw = match institution_name.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => name,
        None => return default_account_id,
    };

    if let Some(id) = mapped_institution_account(raw, institution_to_account) {
        return Some(id);
    }

    let normalized_target = normalize_pt_text(raw);
    let already_recorded = unmapped_institutions
        .iter()
        .any(|existing| normalize_pt_text(existing) == normalized_target);
    if !already_recorded {
        unmapped_institutions.push(raw.to_string());
    }

    default_account_id
}

/// Unit price as the value divided by the quantity, when the value is what counts: the value
/// of a movement row is what the account paid or received, and the value of a position row
/// is over the real quantity, which the sheet shows truncated
/// (docs/integracoes/importacao.md, "o valor manda").
pub(crate) fn unit_price_from_value(value: Decimal, quantity: Decimal) -> Decimal {
    round_half_to_even(value / quantity, 10).normalize()
}

/// The account the institution map gives a name: the exact key, or one equal to it but for
/// case, accents and spacing. `None` when the name is not in the map.
pub(crate) fn mapped_institution_account(
    name: &str,
    institution_to_account: &BTreeMap<String, i64>,
) -> Option<i64> {
    let name = name.trim();
    if let Some(id) = institution_to_account.get(name) {
        return Some(*id);
    }
    let normalized_target = normalize_pt_text(name);
    institution_to_account
        .iter()
        .find(|(k, _)| normalize_pt_text(k) == normalized_target)
        .map(|(_, v)| *v)
}

/// Scans up to `max_scan_rows` rows in a sheet looking for a header row containing every
/// required column group (each group is a list of normalized alias names).
///
/// Returns `(header_row_idx, matched_column_indices)` where each entry in
/// `matched_column_indices` corresponds to the same index in `required_groups`.
pub(crate) fn find_header_row(
    rows: &[Vec<Data>],
    required_groups: &[&[&str]],
    forbidden_headers: &[&str],
    max_scan_rows: usize,
) -> Option<(usize, Vec<usize>)> {
    for (row_idx, row) in rows.iter().take(max_scan_rows).enumerate() {
        if row_is_empty(row) {
            continue;
        }
        let normalized_cells: Vec<String> = row
            .iter()
            .map(|cell| normalize_pt_text(&cell_to_string(cell)))
            .collect();

        if forbidden_headers
            .iter()
            .any(|bad| normalized_cells.iter().any(|c| c == bad))
        {
            continue;
        }

        let mut col_indices = Vec::with_capacity(required_groups.len());
        let mut all_found = true;
        for aliases in required_groups {
            if let Some(pos) = normalized_cells
                .iter()
                .position(|cell| aliases.iter().any(|alias| cell == alias))
            {
                col_indices.push(pos);
            } else {
                all_found = false;
                break;
            }
        }
        if all_found {
            return Some((row_idx, col_indices));
        }
    }
    None
}

/// Looks up an optional column index in an already-located header row by normalized aliases.
pub(crate) fn find_optional_col(header_row: &[Data], aliases: &[&str]) -> Option<usize> {
    header_row.iter().position(|cell| {
        let norm = normalize_pt_text(&cell_to_string(cell));
        aliases.iter().any(|alias| norm == *alias)
    })
}

/// Extracts the first non-empty row's cell strings for diagnostic reporting in
/// `IngestError::UnrecognizedHeader`.
pub(crate) fn first_non_empty_row_headers(rows: &[Vec<Data>]) -> Vec<String> {
    for row in rows.iter().take(10) {
        if !row_is_empty(row) {
            return row
                .iter()
                .map(cell_to_string)
                .filter(|s| !s.is_empty())
                .collect();
        }
    }
    Vec::new()
}

/// Strips the B3 fractional market `'F'` suffix (e.g. `"SOLR4F"` -> `"SOLR4"`) only when
/// the symbol matches a standard B3 stock ticker shape (`4 ASCII letters + 1-2 digits + 'F'`).
pub(crate) fn normalize_b3_symbol(raw: &str) -> (String, bool) {
    let trimmed = raw.trim().to_ascii_uppercase();
    let bytes = trimmed.as_bytes();
    if (bytes.len() == 6 || bytes.len() == 7)
        && bytes.last() == Some(&b'F')
        && bytes[0..4].iter().all(|b| b.is_ascii_alphabetic())
        && bytes[4..bytes.len() - 1].iter().all(|b| b.is_ascii_digit())
    {
        return (trimmed[..trimmed.len() - 1].to_string(), true);
    }
    (trimmed, false)
}

/// Fixed-income instrument types that B3 writes before the asset code in `Produto`
/// (`docs/integracoes/importacao.md`, "Renda fixa").
const FIXED_INCOME_PREFIXES: &[&str] = &[
    "CDB", "RDB", "LC", "LCI", "LCA", "LIG", "LF", "CRI", "CRA", "DEB",
];

/// Extracts `(symbol, display_name)` from B3 `Produto` and optional `Código de Negociação` cells.
pub(crate) fn extract_b3_symbol_and_name(
    product_cell: &str,
    code_cell: Option<&str>,
) -> Option<(String, String, bool)> {
    let product = product_cell.trim();
    let code = code_cell
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "-");

    if let Some(raw_code) = code {
        // A fixed income product with the code in its own column, as in the "Renda Fixa"
        // sheet of the position: "CDB - BANCO FICTICIO S.A." and "CDBFICT0011". The code, as
        // it is, is the asset, and the name takes the form of the movement sheet.
        let parts: Vec<&str> = product.split(" - ").map(str::trim).collect();
        if FIXED_INCOME_PREFIXES.contains(&parts[0].to_ascii_uppercase().as_str()) {
            let sym = raw_code.to_ascii_uppercase();
            let name = if parts.iter().any(|p| p.eq_ignore_ascii_case(&sym)) {
                product.to_string()
            } else {
                std::iter::once(parts[0])
                    .chain(std::iter::once(sym.as_str()))
                    .chain(parts[1..].iter().copied())
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" - ")
            };
            return Some((sym, name, false));
        }
        let (sym, was_fractional) = normalize_b3_symbol(raw_code);
        let name = if product.is_empty() || product == "-" {
            sym.clone()
        } else {
            product.to_string()
        };
        return Some((sym, name, was_fractional));
    }

    if product.is_empty() || product == "-" {
        return None;
    }

    // Fixed income: "CDB - <código> - <emissor>", or "CDB - <código>" in some rows (the
    // application at some institutions). The code identifies the asset in both forms; the
    // instrument type alone ("CDB") would merge every CDB into one asset.
    let parts: Vec<&str> = product.split(" - ").map(str::trim).collect();
    if parts.len() >= 2
        && FIXED_INCOME_PREFIXES.contains(&parts[0].to_ascii_uppercase().as_str())
        && !parts[1].is_empty()
        && !parts[1].contains(char::is_whitespace)
    {
        return Some((parts[1].to_ascii_uppercase(), product.to_string(), false));
    }

    if let Some((lhs, rhs)) = product.split_once(" - ") {
        let candidate = lhs.trim();
        if !candidate.is_empty() && !candidate.contains(' ') && candidate.len() <= 20 {
            let (sym, was_fractional) = normalize_b3_symbol(candidate);
            let name = rhs.trim();
            let display = if name.is_empty() {
                sym.clone()
            } else {
                name.to_string()
            };
            return Some((sym, display, was_fractional));
        }
    }

    // Handle Treasury / fixed-income product strings such as "TD-SELIC-2029" or "Tesouro Selic 2029".
    let norm = normalize_pt_text(product);
    if norm.starts_with("tesouro ") {
        let slug = norm
            .strip_prefix("tesouro ")
            .unwrap_or(&norm)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_uppercase();
        return Some((format!("TD-{slug}"), product.to_string(), false));
    }

    let (sym, was_fractional) = normalize_b3_symbol(product);
    Some((sym, product.to_string(), was_fractional))
}

/// Infers the `AssetKind` of a B3 asset from the sheet name, trading code and product
/// description (docs/integracoes/importacao.md, "Classe do ativo").
///
/// Returns the kind and whether it is uncertain: true only when a code ending in 11 (used by
/// FIIs, Fiagros, ETFs and units alike) comes without a product name that settles the class.
pub(crate) fn infer_b3_asset_kind(
    sheet_name: &str,
    symbol: &str,
    product: &str,
) -> (AssetKind, bool) {
    let norm_sheet = normalize_pt_text(sheet_name);
    let norm_prod = normalize_pt_text(product);
    let upper_sym = symbol.to_ascii_uppercase();

    if norm_sheet.contains("tesouro")
        || upper_sym.starts_with("TD-")
        || norm_prod.contains("tesouro")
    {
        return (AssetKind::Treasury, false);
    }
    if norm_sheet.contains("renda fixa") {
        if norm_prod.contains("lci")
            || norm_prod.contains("lca")
            || norm_prod.contains("cri")
            || norm_prod.contains("cra")
            || norm_prod.contains("lig")
            || norm_prod.contains("incentivada")
        {
            return (AssetKind::ExemptBond, false);
        }
        if norm_prod.contains("debenture") {
            return (AssetKind::CorporateBond, false);
        }
        return (AssetKind::BankBond, false);
    }
    if norm_sheet.contains("fiagro") || norm_prod.contains("fiagro") {
        return (AssetKind::Fiagro, false);
    }
    if norm_sheet.contains("fii") || norm_sheet.contains("imobiliario") {
        return (AssetKind::Fii, false);
    }
    if norm_sheet.contains("etf") {
        if norm_sheet.contains("renda fixa") || norm_prod.contains("renda fixa") {
            return (AssetKind::EtfFixedIncomeBr, false);
        }
        return (AssetKind::EtfBr, false);
    }
    if norm_sheet.contains("bdr") {
        return (AssetKind::Bdr, false);
    }
    if norm_sheet
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| matches!(word, "acoes" | "acao"))
    {
        return (AssetKind::StockBr, false);
    }

    // Fallback heuristics by product description & B3 ticker suffix.
    if norm_prod.starts_with("lci")
        || norm_prod.starts_with("lca")
        || norm_prod.starts_with("cri")
        || norm_prod.starts_with("cra")
        || norm_prod.starts_with("lig")
    {
        return (AssetKind::ExemptBond, false);
    }
    if norm_prod.starts_with("cdb") || norm_prod.starts_with("rdb") || norm_prod.starts_with("lc ")
    {
        return (AssetKind::BankBond, false);
    }
    if norm_prod.contains("debenture") {
        return (AssetKind::CorporateBond, false);
    }
    if upper_sym.ends_with("34")
        || upper_sym.ends_with("35")
        || upper_sym.ends_with("39")
        || upper_sym.ends_with("32")
        || upper_sym.ends_with("33")
    {
        return (AssetKind::Bdr, false);
    }
    if upper_sym.ends_with("11") {
        return infer_kind_for_code_ending_in_11(&norm_prod);
    }

    (AssetKind::StockBr, false)
}

/// Kind of a code ending in 11, decided by the product name. Without a decisive name the
/// kind is `fii`, flagged as uncertain.
fn infer_kind_for_code_ending_in_11(norm_prod: &str) -> (AssetKind, bool) {
    let has_word = |word: &str| {
        norm_prod
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == word)
    };
    // ETF wins over FII: Brazilian-listed ETFs may also carry "FII" in the name.
    if norm_prod.contains("indice") || has_word("etf") {
        if norm_prod.contains("renda fixa") {
            return (AssetKind::EtfFixedIncomeBr, false);
        }
        return (AssetKind::EtfBr, false);
    }
    if norm_prod.contains("imobiliario") || has_word("fii") {
        return (AssetKind::Fii, false);
    }
    // A company name (S.A. or S/A) means a unit, traded and taxed as a stock.
    if norm_prod.contains(" s.a") || norm_prod.contains(" s/a") || norm_prod.ends_with(" sa") {
        return (AssetKind::StockBr, false);
    }
    (AssetKind::Fii, true)
}

/// Institution name the Coinbase importers write on every row.
pub(crate) const COINBASE_INSTITUTION: &str = "Coinbase";

/// Note on a Coinbase send: the destination wallet is not in the file.
pub(crate) const COINBASE_SEND_NOTE: &str =
    "Envio de criptoativo: identifique a carteira de destino para parear a transferência.";

/// Note on a Coinbase receive: the origin wallet is not in the file.
pub(crate) const COINBASE_RECEIVE_NOTE: &str =
    "Recebimento de criptoativo: identifique a carteira de origem para parear a transferência.";

/// The account of every Coinbase row: the document's account, else the institution map
/// entry named "Coinbase". Without either, "Coinbase" is reported as unmapped.
pub(crate) fn resolve_coinbase_account(
    institution_to_account: &BTreeMap<String, i64>,
    default_account_id: Option<i64>,
    unmapped_institutions: &mut Vec<String>,
) -> Option<i64> {
    if let Some(id) = default_account_id {
        return Some(id);
    }
    for (k, v) in institution_to_account {
        if k.trim().eq_ignore_ascii_case("coinbase") {
            return Some(*v);
        }
    }
    unmapped_institutions.push(COINBASE_INSTITUTION.to_string());
    None
}

/// Unit price of a Coinbase row derived from its fiat value: value / quantity, rounded
/// half-to-even to 8 places.
pub(crate) fn coinbase_unit_price(value: Decimal, quantity: Decimal) -> Decimal {
    round_half_to_even(value / quantity, 8).normalize()
}

/// Infers `AssetKind` for crypto assets (distinguishing USD/fiat-pegged stablecoins).
pub(crate) fn infer_crypto_asset_kind(symbol: &str) -> AssetKind {
    match symbol.trim().to_ascii_uppercase().as_str() {
        "USDC" | "USDT" | "DAI" | "USDDEMO" | "BUSD" | "TUSD" | "PYUSD" | "FDUSD" | "EURC"
        | "USDP" => AssetKind::Stablecoin,
        _ => AssetKind::Crypto,
    }
}

/// CoinGecko id of a crypto code that leaves no doubt at a broker: the closed table of
/// `docs/integracoes/dados-de-mercado.md` ("Códigos conhecidos"), checked at CoinGecko on
/// 2026-12-10. A code enters with that check and its date, never by deduction.
pub fn known_coingecko_id(symbol: &str) -> Option<&'static str> {
    let id = match symbol.trim().to_ascii_uppercase().as_str() {
        "BTC" => "bitcoin",
        "ETH" => "ethereum",
        "SOL" => "solana",
        "USDC" => "usd-coin",
        "USDT" => "tether",
        "DAI" => "dai",
        "XRP" => "ripple",
        "ADA" => "cardano",
        "DOGE" => "dogecoin",
        "POL" => "polygon-ecosystem-token",
        "LTC" => "litecoin",
        "DOT" => "polkadot",
        "LINK" => "chainlink",
        "AVAX" => "avalanche-2",
        "BCH" => "bitcoin-cash",
        "XLM" => "stellar",
        "ATOM" => "cosmos",
        "UNI" => "uniswap",
        "BNB" => "binancecoin",
        _ => return None,
    };
    Some(id)
}

/// Expands `(period_start, period_end)` to include `date`.
pub(crate) fn update_period(
    period_start: &mut Option<Date>,
    period_end: &mut Option<Date>,
    date: Date,
) {
    *period_start = Some(match *period_start {
        Some(prev) if prev <= date => prev,
        _ => date,
    });
    *period_end = Some(match *period_end {
        Some(prev) if prev >= date => prev,
        _ => date,
    });
}

/// Adds a discovered asset to `new_assets` once per unique `(symbol, currency)` pair.
///
/// A later row that settles the kind replaces an earlier uncertain guess for the same asset.
pub(crate) fn record_new_asset(
    seen: &mut BTreeSet<String>,
    new_assets: &mut Vec<ParsedNewAsset>,
    symbol: &str,
    name: &str,
    (kind, kind_uncertain): (AssetKind, bool),
    currency: Currency,
) {
    let key = format!("{}|{}", symbol.to_ascii_uppercase(), currency.as_str());
    if seen.insert(key) {
        new_assets.push(ParsedNewAsset {
            symbol: symbol.to_string(),
            name: name.to_string(),
            kind,
            currency,
            kind_uncertain,
            identifiers: serde_json::json!({}),
            terms: serde_json::json!({}),
            ref_only: false,
        });
    } else if let Some(existing) = new_assets
        .iter_mut()
        .find(|a| a.symbol.eq_ignore_ascii_case(symbol) && a.currency == currency)
    {
        if !kind_uncertain && existing.kind_uncertain {
            existing.kind = kind;
            existing.name = name.to_string();
            existing.kind_uncertain = false;
        } else if name.len() > existing.name.len() && name.starts_with(existing.name.as_str()) {
            // "CDB - <código>" then "CDB - <código> - <emissor>": keep the name with the issuer.
            existing.name = name.to_string();
        }
    }
}

/// Safely reads a cell at `index` from a row, returning `&Data::Empty` if out of bounds.
pub(crate) fn cell_at(row: &[Data], index: usize) -> &Data {
    row.get(index).unwrap_or(&Data::Empty)
}
