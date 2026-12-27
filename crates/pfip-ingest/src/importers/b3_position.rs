use std::collections::{BTreeMap, BTreeSet};

use calamine::Data;
use jiff::civil::Date;
use pfip_domain::{Currency, EntryType, round_half_to_even, round_output_2};
use rust_decimal::Decimal;

use crate::error::IngestError;
use crate::importers::{
    cell_at, extract_b3_symbol_and_name, find_header_row, find_optional_col,
    first_non_empty_row_headers, infer_b3_asset_kind, record_new_asset,
    resolve_institution_account, unit_price_from_value, update_period,
};
use crate::text::normalize_pt_text;
use crate::types::{
    Importer, IngestInput, ParsedDeclaredPosition, ParsedEntry, ParsedImport, ParsedNewAsset,
    UnparsedLine,
};
use crate::xlsx::{
    cell_to_date, cell_to_decimal, cell_to_string, is_xlsx_bytes, parse_br_or_iso_date,
    read_xlsx_sheets, row_is_empty, row_raw_text,
};

const REQUIRED_GROUPS: &[&[&str]] = &[
    &["produto", "codigo de negociacao"],
    &["instituicao"],
    &["quantidade", "quantidade disponivel"],
    &[
        "preco de fechamento",
        "valor atualizado",
        "preco atualizado",
        "valor aplicado",
        "valor atualizado curva",
        "valor atualizado fechamento",
        "valor atualizado mtm",
    ],
];

/// Price and value columns, in the order the value of a row is taken: the first pair with a
/// filled cell wins. The share and fund sheets have the plain pair, and the Tesouro sheet its
/// value alone; the "Renda Fixa" sheet has three, taken curve first, the valuation method of
/// bank and credit bonds (docs/integracoes/importacao.md, "Aba Renda Fixa").
const PRICE_VALUE_COLUMNS: &[(&[&str], &[&str])] = &[
    (
        &["preco de fechamento", "preco atualizado", "preco unitario"],
        &["valor atualizado"],
    ),
    (&["preco atualizado curva"], &["valor atualizado curva"]),
    (
        &["preco atualizado fechamento"],
        &["valor atualizado fechamento"],
    ),
    (&["preco atualizado mtm"], &["valor atualizado mtm"]),
];

/// The cost of the application, in the Tesouro sheet left of the updated value. It is the value
/// only of a row with no price nor updated value, and the entry's note says so
/// (docs/integracoes/importacao.md, "Aba Tesouro Direto").
const COST_VALUE_COLUMN: &[&str] = &["valor aplicado"];

const OPENING_NOTE: &str =
    "Posição importada da planilha Posição B3 (preço de fechamento de referência).";
const OPENING_NOTE_FROM_COST: &str = "Posição importada da planilha Posição B3. A linha não traz valor atualizado: o valor é o Valor Aplicado, o custo da aplicação.";

const FORBIDDEN_HEADERS: &[&str] = &[
    "data do negocio",
    "tipo de movimentacao",
    "movimentacao",
    "entrada/saida",
];

const EXPECTED_DESC: &str = "Planilha Posição B3 (Produto/Código de Negociação, Instituição, Quantidade, Preço de Fechamento/Valor Atualizado)";

/// Deterministic importer for B3 Área do Investidor "Posição" `.xlsx` workbooks.
#[derive(Debug, Default, Clone, Copy)]
pub struct B3PositionImporter;

impl Importer for B3PositionImporter {
    fn name(&self) -> &'static str {
        "b3_position"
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

        let headers: Vec<Option<(usize, Vec<usize>)>> = sheets
            .iter()
            .map(|sheet| find_header_row(&sheet.rows, REQUIRED_GROUPS, FORBIDDEN_HEADERS, 10))
            .collect();
        // The date of the position: above the header of a sheet, else in the file name
        // (docs/integracoes/importacao.md, "Planilha de Posição").
        let workbook_date = sheets
            .iter()
            .zip(&headers)
            .find_map(|(sheet, header)| {
                header
                    .as_ref()
                    .and_then(|(idx, _)| find_sheet_preheader_date(&sheet.rows[..*idx]))
            })
            .or_else(|| find_date_in_text(&input.filename));

        let mut matched_any_sheet = false;
        let mut entries = Vec::new();
        let mut declared_positions = Vec::new();
        let mut new_assets: Vec<ParsedNewAsset> = Vec::new();
        let mut seen_assets = BTreeSet::new();
        let mut unparsed_lines = Vec::new();
        let mut unmapped_institutions = Vec::new();
        let mut period_start = None;
        let mut period_end = None;

        for (sheet, header) in sheets.iter().zip(headers) {
            let Some((header_idx, required_cols)) = header else {
                // A sheet the importer does not know never goes quietly.
                if let Some((idx, row)) = sheet
                    .rows
                    .iter()
                    .enumerate()
                    .find(|(_, row)| !row_is_empty(row))
                {
                    unparsed_lines.push(UnparsedLine {
                        line_no: (idx + 1) as i64,
                        raw: row_raw_text(row),
                        reason: format!(
                            "Aba '{}' com cabeçalho não reconhecido: nenhuma linha dela foi lida. Esperado: {EXPECTED_DESC}.",
                            sheet.name
                        ),
                    });
                }
                continue;
            };
            matched_any_sheet = true;

            let header_row = &sheet.rows[header_idx];
            let primary_col = required_cols[0];
            let institution_col = required_cols[1];
            let qty_col = required_cols[2];

            let product_col = find_optional_col(header_row, &["produto"]).unwrap_or(primary_col);
            let code_col =
                find_optional_col(header_row, &["codigo de negociacao", "codigo", "ticker"]);
            let price_value_cols: Vec<(Option<usize>, Option<usize>)> = PRICE_VALUE_COLUMNS
                .iter()
                .map(|(prices, values)| {
                    (
                        find_optional_col(header_row, prices),
                        find_optional_col(header_row, values),
                    )
                })
                .filter(|(price, value)| price.is_some() || value.is_some())
                .collect();
            let cost_col = find_optional_col(header_row, COST_VALUE_COLUMN);
            let date_col = find_optional_col(
                header_row,
                &[
                    "data",
                    "data de referencia",
                    "data da posicao",
                    "posicao em",
                ],
            );

            let sheet_date = find_sheet_preheader_date(&sheet.rows[..header_idx]).or(workbook_date);

            for (offset, row) in sheet.rows.iter().enumerate().skip(header_idx + 1) {
                if row_is_empty(row) {
                    continue;
                }

                let line_no = (offset + 1) as i64;
                let product_str = cell_to_string(cell_at(row, product_col));
                let code_str = code_col.map(|idx| cell_to_string(cell_at(row, idx)));

                // Skip B3 total/subtotal summary footer rows.
                let norm_prod = normalize_pt_text(&product_str);
                if matches!(norm_prod.as_str(), "total" | "subtotal" | "total geral") {
                    continue;
                }

                let Some((symbol, display_name, _)) =
                    extract_b3_symbol_and_name(&product_str, code_str.as_deref())
                else {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: row_raw_text(row),
                        reason: format!(
                            "Aba '{}': produto ou código de negociação ausente.",
                            sheet.name
                        ),
                    });
                    continue;
                };

                let row_date = if let Some(d_col) = date_col {
                    let cell = cell_at(row, d_col);
                    if cell_to_string(cell).is_empty() {
                        sheet_date.ok_or_else(|| missing_date(&input.filename))?
                    } else {
                        match cell_to_date(cell) {
                            Ok(d) => d,
                            Err(msg) => {
                                unparsed_lines.push(UnparsedLine {
                                    line_no,
                                    raw: row_raw_text(row),
                                    reason: format!("Aba '{}': {msg}", sheet.name),
                                });
                                continue;
                            }
                        }
                    }
                } else {
                    sheet_date.ok_or_else(|| missing_date(&input.filename))?
                };

                let quantity = match cell_to_decimal(cell_at(row, qty_col)) {
                    Ok(Some(q)) if q > Decimal::ZERO => q,
                    Ok(Some(_)) | Ok(None) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!(
                                "Aba '{}': quantidade ausente ou não positiva para '{symbol}'.",
                                sheet.name
                            ),
                        });
                        continue;
                    }
                    Err(msg) => {
                        unparsed_lines.push(UnparsedLine {
                            line_no,
                            raw: row_raw_text(row),
                            reason: format!("Aba '{}': quantidade inválida ({msg}).", sheet.name),
                        });
                        continue;
                    }
                };

                // The first pair of price and value with a filled cell.
                let mut price_value = (None, None);
                let mut bad_cell = None;
                for &(price_col, value_col) in &price_value_cols {
                    let price = price_col.map(|idx| cell_to_decimal(cell_at(row, idx)));
                    let value = value_col.map(|idx| cell_to_decimal(cell_at(row, idx)));
                    let (price, value) = match (price.transpose(), value.transpose()) {
                        (Ok(p), Ok(v)) => (p.flatten(), v.flatten()),
                        (Err(msg), _) => {
                            bad_cell = Some(format!("preço inválido ({msg})"));
                            break;
                        }
                        (_, Err(msg)) => {
                            bad_cell = Some(format!("valor atualizado inválido ({msg})"));
                            break;
                        }
                    };
                    if price.is_some() || value.is_some() {
                        price_value = (price, value);
                        break;
                    }
                }
                // No price nor updated value: the cost, as the last resort.
                let mut from_cost = false;
                if bad_cell.is_none()
                    && price_value == (None, None)
                    && let Some(idx) = cost_col
                {
                    match cell_to_decimal(cell_at(row, idx)) {
                        Ok(value) => {
                            from_cost = value.is_some();
                            price_value = (None, value);
                        }
                        Err(msg) => bad_cell = Some(format!("valor aplicado inválido ({msg})")),
                    }
                }
                if let Some(problem) = bad_cell {
                    unparsed_lines.push(UnparsedLine {
                        line_no,
                        raw: row_raw_text(row),
                        reason: format!("Aba '{}': {problem}.", sheet.name),
                    });
                    continue;
                }
                let (parsed_price, parsed_value) = price_value;

                let (unit_price, gross_amount) = match (parsed_price, parsed_value) {
                    // The sheet shows the quantity truncated, and the value is over the real
                    // quantity: when they disagree, the value sets the price.
                    (Some(p), Some(v)) if round_output_2(quantity * p) != round_output_2(v) => {
                        (unit_price_from_value(v, quantity), v)
                    }
                    (Some(p), Some(v)) => (p, v),
                    (Some(p), None) => (p, round_output_2(quantity * p)),
                    (None, Some(v)) => (round_half_to_even(v / quantity, 6).normalize(), v),
                    (None, None) => (Decimal::ZERO, Decimal::ZERO),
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

                update_period(&mut period_start, &mut period_end, row_date);

                declared_positions.push(ParsedDeclaredPosition {
                    line_no,
                    institution_name: institution_name.clone(),
                    account_id,
                    asset_symbol: symbol.clone(),
                    asset_kind_hint: Some(kind),
                    asset_id: None,
                    date: row_date,
                    quantity,
                });

                entries.push(ParsedEntry {
                    line_no,
                    source_ref: format!("planilha '{}', linha {line_no}", sheet.name),
                    institution_name,
                    account_id,
                    date: row_date,
                    entry_type: EntryType::OpeningPosition,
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
                    notes: Some(
                        if from_cost {
                            OPENING_NOTE_FROM_COST
                        } else {
                            OPENING_NOTE
                        }
                        .to_string(),
                    ),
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
            declared_positions,
            new_assets,
            unparsed_lines,
            unmapped_institutions,
            skipped_lines: Vec::new(),
        })
    }
}

/// The date in the rows above a sheet's header: a date cell, or a date written in a text
/// cell. A bare number is never a date here: a quantity would read as a day in 1900.
fn find_sheet_preheader_date(rows: &[Vec<Data>]) -> Option<Date> {
    rows.iter().flatten().find_map(|cell| match cell {
        Data::DateTime(_) => cell_to_date(cell).ok(),
        Data::DateTimeIso(text) | Data::String(text) => find_date_in_text(text),
        _ => None,
    })
}

/// The first "dd/mm/aaaa" or "aaaa-mm-dd" written inside `text`, not glued to other digits:
/// "Posição em 06/05/2031", "posicao-2031-05-06-10-00-00.xlsx".
fn find_date_in_text(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(9)).find_map(|start| {
        let end = start + 10;
        let glued = (start > 0 && bytes[start - 1].is_ascii_digit())
            || bytes.get(end).is_some_and(u8::is_ascii_digit);
        if glued || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            return None;
        }
        parse_br_or_iso_date(&text[start..end]).ok()
    })
}

fn missing_date(filename: &str) -> IngestError {
    IngestError::ParseFailed(format!(
        "A planilha de Posição não traz a data da posição: nem numa coluna de data, nem acima do cabeçalho, nem no nome do arquivo ('{filename}'). Renomeie o arquivo com a data da posição, como 'posicao-AAAA-MM-DD.xlsx', e registre-o de novo."
    ))
}
