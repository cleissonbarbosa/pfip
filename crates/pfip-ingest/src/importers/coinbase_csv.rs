use std::collections::{BTreeMap, BTreeSet};

use pfip_domain::{Currency, EntryType, round_half_to_even, round_output_2};
use rust_decimal::Decimal;

use crate::error::IngestError;
use crate::importers::{
    COINBASE_RECEIVE_NOTE, COINBASE_SEND_NOTE, infer_crypto_asset_kind, record_new_asset,
    resolve_coinbase_account, update_period,
};
use crate::types::{
    Importer, IngestInput, ParsedEntry, ParsedImport, ParsedNewAsset, UnparsedLine,
};
use crate::xlsx::{parse_br_or_iso_date, parse_us_decimal};

const EXPECTED_DESC: &str = "Histórico de transações CSV da Coinbase (Timestamp, Transaction Type, Asset, Quantity Transacted, Spot Price Currency, Spot Price at Transaction, Subtotal, Total (inclusive of fees and/or spread), Fees and/or Spread, Notes)";

#[derive(Debug, Clone, Copy)]
struct CoinbaseColumns {
    id: Option<usize>,
    timestamp: usize,
    tx_type: usize,
    asset: usize,
    quantity: usize,
    spot_currency: usize,
    spot_price: usize,
    subtotal: usize,
    total: usize,
    fees: usize,
    notes: usize,
}

/// Deterministic importer for Coinbase Transaction History `.csv` exports.
///
/// Automatically skips Coinbase metadata preamble lines before the CSV header and turns
/// `Convert` operations into linked `sell` + `buy` pairs using the CSV fiat `Subtotal`
/// for market value (Q-56).
#[derive(Debug, Default, Clone, Copy)]
pub struct CoinbaseCsvImporter;

impl Importer for CoinbaseCsvImporter {
    fn name(&self) -> &'static str {
        "coinbase_csv"
    }

    fn recognize(&self, input: &IngestInput) -> bool {
        let Ok(text) = std::str::from_utf8(&input.content) else {
            return false;
        };
        find_coinbase_header(text).is_some()
    }

    fn parse(
        &self,
        input: &IngestInput,
        institution_to_account: &BTreeMap<String, i64>,
        default_account_id: Option<i64>,
    ) -> Result<ParsedImport, IngestError> {
        let text = std::str::from_utf8(&input.content).map_err(|_| {
            IngestError::CorruptFile(
                "O arquivo CSV da Coinbase não está em UTF-8 válido.".to_string(),
            )
        })?;
        let cleaned = text.strip_prefix('\u{feff}').unwrap_or(text);

        let Some((header_line_idx, cols)) = find_coinbase_header(cleaned) else {
            let found = cleaned
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|l| l.split(',').map(|c| c.trim().to_string()).collect())
                .unwrap_or_default();
            return Err(IngestError::unrecognized_header(
                self.name(),
                found,
                EXPECTED_DESC,
            ));
        };

        let mut unmapped_institutions = Vec::new();
        let account_id = resolve_coinbase_account(
            institution_to_account,
            default_account_id,
            &mut unmapped_institutions,
        );

        let data_slice = slice_after_line(cleaned, header_line_idx);
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(data_slice.as_bytes());

        let mut entries = Vec::new();
        let mut new_assets: Vec<ParsedNewAsset> = Vec::new();
        let mut seen_assets = BTreeSet::new();
        let mut unparsed_lines = Vec::new();
        let mut period_start = None;
        let mut period_end = None;

        let base_line_no = (header_line_idx + 1) as i64; // 1-based line number of header

        for (rec_idx, result) in reader.records().enumerate() {
            let fallback_line_no = base_line_no + 1 + (rec_idx as i64);
            let record = match result {
                Ok(rec) => rec,
                Err(err) => {
                    unparsed_lines.push(UnparsedLine {
                        line_no: fallback_line_no,
                        raw: err.to_string(),
                        reason: format!("Erro de sintaxe CSV na linha {fallback_line_no}: {err}"),
                    });
                    continue;
                }
            };

            let line_no = record
                .position()
                .map(|pos| base_line_no + (pos.line() as i64))
                .unwrap_or(fallback_line_no);

            if record.iter().all(|f| f.trim().is_empty()) {
                continue;
            }

            let raw_line = record.iter().collect::<Vec<_>>().join(",");
            let field = |idx: usize| record.get(idx).map(str::trim).unwrap_or("");

            let ts_str = field(cols.timestamp);
            let date = match parse_br_or_iso_date(ts_str) {
                Ok(d) => d,
                Err(msg) => {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: raw_line,
                        reason: format!("Data/hora inválida na linha Coinbase: {msg}"),
                    });
                    continue;
                }
            };

            let tx_type = field(cols.tx_type);
            let asset_symbol = field(cols.asset).to_ascii_uppercase();
            if asset_symbol.is_empty() {
                unparsed_lines.push(UnparsedLine {
                    line_no,
                    raw: raw_line,
                    reason: "Ativo ausente na linha Coinbase.".to_string(),
                });
                continue;
            }

            let qty = match parse_us_decimal(field(cols.quantity)) {
                Ok(Some(q)) if !q.is_zero() => q.abs(),
                Ok(_) => {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: raw_line,
                        reason: format!(
                            "Quantidade ausente ou igual a zero para '{asset_symbol}'."
                        ),
                    });
                    continue;
                }
                Err(msg) => {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: raw_line,
                        reason: format!("Quantidade inválida: {msg}"),
                    });
                    continue;
                }
            };

            let currency_raw = field(cols.spot_currency);
            let currency = if currency_raw.is_empty() {
                Currency::usd()
            } else {
                match Currency::new(currency_raw.to_ascii_uppercase()) {
                    Ok(c) => c,
                    Err(_) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: raw_line,
                            reason: format!(
                                "Moeda de referência inválida na Coinbase: '{currency_raw}'."
                            ),
                        });
                        continue;
                    }
                }
            };

            let spot_price = match parse_us_decimal(field(cols.spot_price)) {
                Ok(v) => v.map(|d| d.abs()),
                Err(msg) => {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: raw_line,
                        reason: format!("Preço spot inválido: {msg}"),
                    });
                    continue;
                }
            };

            let subtotal = match parse_us_decimal(field(cols.subtotal)) {
                Ok(v) => v.map(|d| d.abs()),
                Err(msg) => {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: raw_line,
                        reason: format!("Subtotal inválido: {msg}"),
                    });
                    continue;
                }
            };

            let total = match parse_us_decimal(field(cols.total)) {
                Ok(v) => v.map(|d| d.abs()),
                Err(msg) => {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: raw_line,
                        reason: format!("Valor total inválido: {msg}"),
                    });
                    continue;
                }
            };

            let fees = match parse_us_decimal(field(cols.fees)) {
                Ok(v) => v.map(|d| d.abs()).filter(|f| *f > Decimal::ZERO),
                Err(msg) => {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: raw_line,
                        reason: format!("Taxas/spread inválidos: {msg}"),
                    });
                    continue;
                }
            };

            let notes_str = field(cols.notes);
            let notes_opt = if notes_str.is_empty() {
                None
            } else {
                Some(notes_str.to_string())
            };
            let external_id = cols
                .id
                .map(field)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            let source_kind = infer_crypto_asset_kind(&asset_symbol);

            match tx_type.to_ascii_lowercase().as_str() {
                "buy" | "advanced trade buy" | "recurring buy" => {
                    let gross = subtotal
                        .or_else(|| spot_price.map(|p| round_output_2(qty * p)))
                        .or(total)
                        .unwrap_or(Decimal::ZERO);
                    let unit_price = spot_price
                        .unwrap_or_else(|| round_half_to_even(gross / qty, 8).normalize());
                    let net = total.unwrap_or_else(|| gross + fees.unwrap_or(Decimal::ZERO));

                    record_new_asset(
                        &mut seen_assets,
                        &mut new_assets,
                        &asset_symbol,
                        &asset_symbol,
                        (source_kind, false),
                        currency.clone(),
                    );
                    update_period(&mut period_start, &mut period_end, date);

                    entries.push(ParsedEntry {
                        line_no,
                        source_ref: format!("linha {line_no}"),
                        institution_name: Some("Coinbase".to_string()),
                        account_id,
                        date,
                        entry_type: EntryType::Buy,
                        asset_symbol: Some(asset_symbol),
                        asset_kind_hint: Some(source_kind),
                        asset_name_hint: None,
                        asset_id: None,
                        quantity: Some(qty),
                        unit_price: Some(unit_price),
                        gross_amount: Some(gross),
                        fees,
                        tax_withheld: None,
                        net_amount: net,
                        currency,
                        fx_rate: None,
                        counterpart_account_name: None,
                        external_id,
                        notes: notes_opt,
                        link_group: None,
                        event: None,
                    });
                }
                "sell" | "advanced trade sell" => {
                    let gross = subtotal
                        .or_else(|| spot_price.map(|p| round_output_2(qty * p)))
                        .or(total)
                        .unwrap_or(Decimal::ZERO);
                    let unit_price = spot_price
                        .unwrap_or_else(|| round_half_to_even(gross / qty, 8).normalize());
                    let net = total.unwrap_or_else(|| {
                        (gross - fees.unwrap_or(Decimal::ZERO)).max(Decimal::ZERO)
                    });

                    record_new_asset(
                        &mut seen_assets,
                        &mut new_assets,
                        &asset_symbol,
                        &asset_symbol,
                        (source_kind, false),
                        currency.clone(),
                    );
                    update_period(&mut period_start, &mut period_end, date);

                    entries.push(ParsedEntry {
                        line_no,
                        source_ref: format!("linha {line_no}"),
                        institution_name: Some("Coinbase".to_string()),
                        account_id,
                        date,
                        entry_type: EntryType::Sell,
                        asset_symbol: Some(asset_symbol),
                        asset_kind_hint: Some(source_kind),
                        asset_name_hint: None,
                        asset_id: None,
                        quantity: Some(qty),
                        unit_price: Some(unit_price),
                        gross_amount: Some(gross),
                        fees,
                        tax_withheld: None,
                        net_amount: net,
                        currency,
                        fx_rate: None,
                        counterpart_account_name: None,
                        external_id,
                        notes: notes_opt,
                        link_group: None,
                        event: None,
                    });
                }
                "convert" => {
                    let Some((target_qty, target_symbol)) = parse_convert_notes(notes_str) else {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: raw_line,
                            reason: format!(
                                "Não foi possível extrair ativo e quantidade de destino da troca em Notes: '{notes_str}'."
                            ),
                        });
                        continue;
                    };

                    // Q-56: use CSV fiat Subtotal as market value; fallback to qty * spot_price.
                    let market_value = subtotal
                        .filter(|v| *v > Decimal::ZERO)
                        .or_else(|| spot_price.map(|p| round_output_2(qty * p)))
                        .filter(|v| *v > Decimal::ZERO);

                    let Some(market_value) = market_value else {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: raw_line,
                            reason: "Troca (Convert) sem Subtotal em moeda fiduciária nem preço spot para determinar o valor de mercado.".to_string(),
                        });
                        continue;
                    };

                    let sell_price = spot_price
                        .unwrap_or_else(|| round_half_to_even(market_value / qty, 8).normalize());
                    let buy_price = round_half_to_even(market_value / target_qty, 8).normalize();
                    let sell_net =
                        (market_value - fees.unwrap_or(Decimal::ZERO)).max(Decimal::ZERO);
                    let group_id = format!("coinbase_convert_line_{line_no}");

                    let target_kind = infer_crypto_asset_kind(&target_symbol);
                    record_new_asset(
                        &mut seen_assets,
                        &mut new_assets,
                        &asset_symbol,
                        &asset_symbol,
                        (source_kind, false),
                        currency.clone(),
                    );
                    record_new_asset(
                        &mut seen_assets,
                        &mut new_assets,
                        &target_symbol,
                        &target_symbol,
                        (target_kind, false),
                        currency.clone(),
                    );
                    update_period(&mut period_start, &mut period_end, date);

                    entries.push(ParsedEntry {
                        line_no,
                        source_ref: format!("linha {line_no} (venda da troca)"),
                        institution_name: Some("Coinbase".to_string()),
                        account_id,
                        date,
                        entry_type: EntryType::Sell,
                        asset_symbol: Some(asset_symbol),
                        asset_kind_hint: Some(source_kind),
                        asset_name_hint: None,
                        asset_id: None,
                        quantity: Some(qty),
                        unit_price: Some(sell_price),
                        gross_amount: Some(market_value),
                        fees,
                        tax_withheld: None,
                        net_amount: sell_net,
                        currency: currency.clone(),
                        fx_rate: None,
                        counterpart_account_name: None,
                        external_id: external_id.as_ref().map(|id| format!("{id}:sell")),
                        notes: notes_opt.clone(),
                        link_group: Some(group_id.clone()),
                        event: None,
                    });

                    entries.push(ParsedEntry {
                        line_no,
                        source_ref: format!("linha {line_no} (compra da troca)"),
                        institution_name: Some("Coinbase".to_string()),
                        account_id,
                        date,
                        entry_type: EntryType::Buy,
                        asset_symbol: Some(target_symbol),
                        asset_kind_hint: Some(target_kind),
                        asset_name_hint: None,
                        asset_id: None,
                        quantity: Some(target_qty),
                        unit_price: Some(buy_price),
                        gross_amount: Some(market_value),
                        fees: None,
                        tax_withheld: None,
                        net_amount: market_value,
                        currency,
                        fx_rate: None,
                        counterpart_account_name: None,
                        external_id: external_id.map(|id| format!("{id}:buy")),
                        notes: notes_opt,
                        link_group: Some(group_id),
                        event: None,
                    });
                }
                "rewards income" | "staking income" | "coinbase earn" | "learning reward" => {
                    let gross = subtotal
                        .or_else(|| spot_price.map(|p| round_output_2(qty * p)))
                        .or(total);

                    record_new_asset(
                        &mut seen_assets,
                        &mut new_assets,
                        &asset_symbol,
                        &asset_symbol,
                        (source_kind, false),
                        currency.clone(),
                    );
                    update_period(&mut period_start, &mut period_end, date);

                    entries.push(ParsedEntry {
                        line_no,
                        source_ref: format!("linha {line_no}"),
                        institution_name: Some("Coinbase".to_string()),
                        account_id,
                        date,
                        entry_type: EntryType::Reward,
                        asset_symbol: Some(asset_symbol),
                        asset_kind_hint: Some(source_kind),
                        asset_name_hint: None,
                        asset_id: None,
                        quantity: Some(qty),
                        unit_price: spot_price,
                        gross_amount: gross,
                        fees,
                        tax_withheld: None,
                        net_amount: Decimal::ZERO,
                        currency,
                        fx_rate: None,
                        counterpart_account_name: None,
                        external_id,
                        notes: notes_opt,
                        link_group: None,
                        event: None,
                    });
                }
                "send" => {
                    record_new_asset(
                        &mut seen_assets,
                        &mut new_assets,
                        &asset_symbol,
                        &asset_symbol,
                        (source_kind, false),
                        currency.clone(),
                    );
                    update_period(&mut period_start, &mut period_end, date);

                    entries.push(ParsedEntry {
                        line_no,
                        source_ref: format!("linha {line_no}"),
                        institution_name: Some("Coinbase".to_string()),
                        account_id,
                        date,
                        entry_type: EntryType::TransferOut,
                        asset_symbol: Some(asset_symbol),
                        asset_kind_hint: Some(source_kind),
                        asset_name_hint: None,
                        asset_id: None,
                        quantity: Some(qty),
                        unit_price: spot_price,
                        gross_amount: subtotal,
                        fees,
                        tax_withheld: None,
                        net_amount: Decimal::ZERO,
                        currency,
                        fx_rate: None,
                        counterpart_account_name: None,
                        external_id,
                        notes: notes_opt.or_else(|| Some(COINBASE_SEND_NOTE.to_string())),
                        link_group: None,
                        event: None,
                    });
                }
                "receive" => {
                    record_new_asset(
                        &mut seen_assets,
                        &mut new_assets,
                        &asset_symbol,
                        &asset_symbol,
                        (source_kind, false),
                        currency.clone(),
                    );
                    update_period(&mut period_start, &mut period_end, date);

                    entries.push(ParsedEntry {
                        line_no,
                        source_ref: format!("linha {line_no}"),
                        institution_name: Some("Coinbase".to_string()),
                        account_id,
                        date,
                        entry_type: EntryType::TransferIn,
                        asset_symbol: Some(asset_symbol),
                        asset_kind_hint: Some(source_kind),
                        asset_name_hint: None,
                        asset_id: None,
                        quantity: Some(qty),
                        unit_price: spot_price,
                        gross_amount: subtotal,
                        fees,
                        tax_withheld: None,
                        net_amount: Decimal::ZERO,
                        currency,
                        fx_rate: None,
                        counterpart_account_name: None,
                        external_id,
                        notes: notes_opt.or_else(|| Some(COINBASE_RECEIVE_NOTE.to_string())),
                        link_group: None,
                        event: None,
                    });
                }
                _ => {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: raw_line,
                        reason: format!("Tipo de transação Coinbase não reconhecido: '{tx_type}'."),
                    });
                }
            }
        }

        Ok(ParsedImport {
            importer: self.name().to_string(),
            period_start,
            period_end,
            entries,
            declared_positions: Vec::new(),
            new_assets,
            unparsed_lines,
            unmapped_institutions,
            skipped_lines: Vec::new(),
        })
    }
}

fn find_coinbase_header(text: &str) -> Option<(usize, CoinbaseColumns)> {
    let cleaned = text.strip_prefix('\u{feff}').unwrap_or(text);
    for (idx, line) in cleaned.lines().take(12).enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains(',') {
            continue;
        }
        let mut rdr = csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(trimmed.as_bytes());
        let Ok(Some(rec)) = rdr.records().next().transpose() else {
            continue;
        };
        let cols: Vec<String> = rec.iter().map(|s| s.trim().to_ascii_lowercase()).collect();
        let find = |aliases: &[&str]| -> Option<usize> {
            cols.iter()
                .position(|c| aliases.iter().any(|alias| c == alias))
        };

        let Some(timestamp) = find(&["timestamp"]) else {
            continue;
        };
        let Some(tx_type) = find(&["transaction type"]) else {
            continue;
        };
        let Some(asset) = find(&["asset"]) else {
            continue;
        };
        let Some(quantity) = find(&["quantity transacted"]) else {
            continue;
        };
        let Some(spot_currency) = find(&["spot price currency", "price currency"]) else {
            continue;
        };
        let Some(spot_price) = find(&["spot price at transaction", "price at transaction"]) else {
            continue;
        };
        let Some(subtotal) = find(&["subtotal"]) else {
            continue;
        };
        let Some(total) = find(&["total (inclusive of fees and/or spread)"]) else {
            continue;
        };
        let Some(fees) = find(&["fees and/or spread"]) else {
            continue;
        };
        let Some(notes) = find(&["notes"]) else {
            continue;
        };
        let id = find(&["id"]);

        return Some((
            idx,
            CoinbaseColumns {
                id,
                timestamp,
                tx_type,
                asset,
                quantity,
                spot_currency,
                spot_price,
                subtotal,
                total,
                fees,
                notes,
            },
        ));
    }
    None
}

fn slice_after_line(text: &str, line_idx: usize) -> &str {
    let mut offset = 0usize;
    for (current, chunk) in text.split_inclusive('\n').enumerate() {
        offset += chunk.len();
        if current == line_idx {
            return &text[offset..];
        }
    }
    ""
}

/// Parses Coinbase Convert `Notes` strings such as:
/// `"Converted 0.05000000 BTCD to 1.25000000 ETHD"`
/// returning `(target_quantity, target_asset_symbol)`.
fn parse_convert_notes(notes: &str) -> Option<(Decimal, String)> {
    let lower = notes.to_ascii_lowercase();
    let to_pos = lower.find(" to ")?;
    let after_to = notes[to_pos + 4..].trim();
    let mut parts = after_to.split_whitespace();
    let qty_token = parts.next()?;
    let asset_token = parts.next()?;

    let qty = parse_us_decimal(qty_token).ok()??.abs();
    if qty <= Decimal::ZERO {
        return None;
    }
    let clean_asset = asset_token
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .to_ascii_uppercase();
    if clean_asset.is_empty() {
        return None;
    }
    Some((qty, clean_asset))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_convert_notes_extracts_target_quantity_and_symbol() {
        let (qty, sym) =
            parse_convert_notes("Converted 0.05000000 BTCD to 1.25000000 ETHD").unwrap();
        assert_eq!(qty, Decimal::from_str_exact("1.25").unwrap());
        assert_eq!(sym, "ETHD");

        let (qty2, sym2) =
            parse_convert_notes("Converted 1,000.00 USDDEMO to 0.01500000 BTCD.").unwrap();
        assert_eq!(qty2, Decimal::from_str_exact("0.015").unwrap());
        assert_eq!(sym2, "BTCD");

        assert!(parse_convert_notes("Invalid note without destination").is_none());
    }
}
