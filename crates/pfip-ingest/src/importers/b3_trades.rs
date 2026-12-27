use std::collections::{BTreeMap, BTreeSet};

use pfip_domain::{Currency, EntryType, round_output_2};
use rust_decimal::Decimal;

use crate::error::IngestError;
use crate::importers::{
    cell_at, extract_b3_symbol_and_name, find_header_row, first_non_empty_row_headers,
    infer_b3_asset_kind, record_new_asset, resolve_institution_account, update_period,
};
use crate::text::normalize_pt_text;
use crate::types::{
    Importer, IngestInput, ParsedEntry, ParsedImport, ParsedNewAsset, UnparsedLine,
};
use crate::xlsx::{
    cell_to_date, cell_to_decimal, cell_to_string, is_xlsx_bytes, read_xlsx_sheets, row_is_empty,
    row_raw_text,
};

const REQUIRED_GROUPS: &[&[&str]] = &[
    &["data do negocio"],
    &["tipo de movimentacao"],
    &["instituicao"],
    &["codigo de negociacao"],
    &["quantidade"],
    &["preco", "preco unitario"],
    &["valor", "valor da operacao"],
];

const FORBIDDEN_HEADERS: &[&str] = &["entrada/saida", "movimentacao"];

const EXPECTED_DESC: &str = "Planilha Negociação B3 (Data do Negócio, Tipo de Movimentação, Instituição, Código de Negociação, Quantidade, Preço, Valor)";

/// Deterministic importer for B3 Área do Investidor "Negociação" `.xlsx` workbooks.
#[derive(Debug, Default, Clone, Copy)]
pub struct B3TradesImporter;

impl Importer for B3TradesImporter {
    fn name(&self) -> &'static str {
        "b3_trades"
    }

    fn recognize(&self, input: &IngestInput) -> bool {
        if !is_xlsx_bytes(&input.content) {
            return false;
        }
        let Ok(sheets) = read_xlsx_sheets(&input.content) else {
            return false;
        };
        sheets.iter().any(|sheet| {
            find_header_row(&sheet.rows, REQUIRED_GROUPS, FORBIDDEN_HEADERS, 10).is_some()
        })
    }

    fn parse(
        &self,
        input: &IngestInput,
        institution_to_account: &BTreeMap<String, i64>,
        default_account_id: Option<i64>,
    ) -> Result<ParsedImport, IngestError> {
        let sheets = read_xlsx_sheets(&input.content)?;

        let mut matched_any_sheet = false;
        let mut entries = Vec::new();
        let mut new_assets: Vec<ParsedNewAsset> = Vec::new();
        let mut seen_assets = BTreeSet::new();
        let mut unparsed_lines = Vec::new();
        let mut unmapped_institutions = Vec::new();
        let mut period_start = None;
        let mut period_end = None;

        for sheet in &sheets {
            let Some((header_idx, cols)) =
                find_header_row(&sheet.rows, REQUIRED_GROUPS, FORBIDDEN_HEADERS, 10)
            else {
                continue;
            };
            matched_any_sheet = true;

            let date_col = cols[0];
            let type_col = cols[1];
            let institution_col = cols[2];
            let code_col = cols[3];
            let qty_col = cols[4];
            let price_col = cols[5];
            let value_col = cols[6];

            for (offset, row) in sheet.rows.iter().enumerate().skip(header_idx + 1) {
                if row_is_empty(row) {
                    continue;
                }

                let line_no = (offset + 1) as i64;
                let first_str = normalize_pt_text(&cell_to_string(cell_at(row, date_col)));
                if matches!(first_str.as_str(), "total" | "subtotal" | "total geral") {
                    continue;
                }

                let date = match cell_to_date(cell_at(row, date_col)) {
                    Ok(d) => d,
                    Err(msg) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!("Data do negócio inválida: {msg}"),
                        });
                        continue;
                    }
                };

                let raw_type = cell_to_string(cell_at(row, type_col));
                let entry_type = match normalize_pt_text(&raw_type).as_str() {
                    "compra" => EntryType::Buy,
                    "venda" => EntryType::Sell,
                    _ => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!(
                                "Tipo de movimentação de negociação B3 não reconhecido: '{raw_type}'."
                            ),
                        });
                        continue;
                    }
                };

                let raw_code = cell_to_string(cell_at(row, code_col));
                let Some((symbol, display_name, was_fractional)) =
                    extract_b3_symbol_and_name("", Some(&raw_code))
                else {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: row_raw_text(row),
                        reason: "Código de negociação ausente na linha.".to_string(),
                    });
                    continue;
                };

                let quantity = match cell_to_decimal(cell_at(row, qty_col)) {
                    Ok(Some(q)) if q > Decimal::ZERO => q,
                    Ok(_) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!("Quantidade ausente ou não positiva para '{symbol}'."),
                        });
                        continue;
                    }
                    Err(msg) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!("Quantidade inválida: {msg}"),
                        });
                        continue;
                    }
                };

                let unit_price = match cell_to_decimal(cell_at(row, price_col)) {
                    Ok(Some(p)) if p >= Decimal::ZERO => p,
                    Ok(_) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!("Preço unitário ausente ou negativo para '{symbol}'."),
                        });
                        continue;
                    }
                    Err(msg) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!("Preço unitário inválido: {msg}"),
                        });
                        continue;
                    }
                };

                let gross_amount = match cell_to_decimal(cell_at(row, value_col)) {
                    Ok(Some(v)) if v >= Decimal::ZERO => v,
                    Ok(None) => round_output_2(quantity * unit_price),
                    Ok(Some(_)) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!("Valor da operação negativo para '{symbol}'."),
                        });
                        continue;
                    }
                    Err(msg) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!("Valor da operação inválido: {msg}"),
                        });
                        continue;
                    }
                };

                let inst_raw = cell_to_string(cell_at(row, institution_col));
                let institution_name = if inst_raw.is_empty() || inst_raw == "-" {
                    None
                } else {
                    Some(inst_raw)
                };
                let account_id = resolve_institution_account(
                    institution_name.as_deref(),
                    institution_to_account,
                    default_account_id,
                    &mut unmapped_institutions,
                );

                let kind_guess = infer_b3_asset_kind(&sheet.name, &symbol, &display_name);
                let kind = kind_guess.0;
                record_new_asset(
                    &mut seen_assets,
                    &mut new_assets,
                    &symbol,
                    &display_name,
                    kind_guess,
                    Currency::brl(),
                );

                update_period(&mut period_start, &mut period_end, date);

                let notes = if was_fractional {
                    Some(format!(
                        "Negociação no mercado fracionário (código original: {raw_code})."
                    ))
                } else {
                    None
                };

                entries.push(ParsedEntry {
                    line_no,
                    source_ref: format!("planilha '{}', linha {line_no}", sheet.name),
                    institution_name,
                    account_id,
                    date,
                    entry_type,
                    asset_symbol: Some(symbol),
                    asset_kind_hint: Some(kind),
                    asset_name_hint: Some(display_name),
                    asset_id: None,
                    quantity: Some(quantity),
                    unit_price: Some(unit_price),
                    gross_amount: Some(gross_amount),
                    fees: None,
                    tax_withheld: None,
                    net_amount: gross_amount,
                    currency: Currency::brl(),
                    fx_rate: None,
                    counterpart_account_name: None,
                    external_id: None,
                    notes,
                    link_group: None,
                    event: None,
                });
            }
        }

        if !matched_any_sheet {
            let found = sheets
                .first()
                .map(|s| first_non_empty_row_headers(&s.rows))
                .unwrap_or_default();
            return Err(IngestError::unrecognized_header(
                self.name(),
                found,
                EXPECTED_DESC,
            ));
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
