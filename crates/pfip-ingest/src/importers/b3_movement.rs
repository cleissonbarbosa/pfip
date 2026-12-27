use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use pfip_app::ImportEntryEvent;
use pfip_domain::{AssetKind, Currency, EntryType, round_half_to_even, round_output_2};
use rust_decimal::Decimal;

use crate::error::IngestError;
use crate::importers::{
    cell_at, extract_b3_symbol_and_name, find_header_row, first_non_empty_row_headers,
    infer_b3_asset_kind, mapped_institution_account, record_new_asset, resolve_institution_account,
    unit_price_from_value, update_period,
};
use crate::text::normalize_pt_text;
use crate::types::{
    Importer, IngestInput, ParsedEntry, ParsedImport, ParsedNewAsset, SkippedLine, UnparsedLine,
};
use crate::xlsx::{
    cell_to_date, cell_to_decimal, cell_to_string, is_xlsx_bytes, read_xlsx_sheets, row_is_empty,
    row_raw_text,
};

const REQUIRED_GROUPS: &[&[&str]] = &[
    &["entrada/saida"],
    &["data"],
    &["movimentacao"],
    &["produto"],
    &["instituicao"],
    &["quantidade"],
    &["preco unitario"],
    &["valor da operacao"],
];

const FORBIDDEN_HEADERS: &[&str] = &["data do negocio"];

const EXPECTED_DESC: &str = "Planilha Movimentação B3 (Entrada/Saída, Data, Movimentação, Produto, Instituição, Quantidade, Preço unitário, Valor da Operação)";

/// Deterministic importer for B3 Área do Investidor "Movimentação" `.xlsx` workbooks.
#[derive(Debug, Default, Clone, Copy)]
pub struct B3MovementImporter;

impl Importer for B3MovementImporter {
    fn name(&self) -> &'static str {
        "b3_movement"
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
        let mut rows: Vec<MovementRow> = Vec::new();
        let mut unparsed_lines = Vec::new();
        let mut skipped_lines = Vec::new();

        for sheet in &sheets {
            let Some((header_idx, cols)) =
                find_header_row(&sheet.rows, REQUIRED_GROUPS, FORBIDDEN_HEADERS, 10)
            else {
                continue;
            };
            matched_any_sheet = true;
            for (offset, row) in sheet.rows.iter().enumerate().skip(header_idx + 1) {
                if row_is_empty(row) {
                    continue;
                }
                let line_no = (offset + 1) as i64;
                match read_movement_row(row, &cols, line_no, &sheet.name) {
                    RowRead::Row(movement) => rows.push(*movement),
                    RowRead::Skipped(skipped) => skipped_lines.push(skipped),
                    RowRead::Unparsed(unparsed) => unparsed_lines.push(unparsed),
                    RowRead::Ignored => {}
                }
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

        for row in &mut rows {
            row.institution =
                InstitutionKey::new(row.institution_name.as_deref(), institution_to_account);
        }
        let context = FileContext::new(&rows);
        let mut entries = Vec::new();
        let mut entry_raws: Vec<String> = Vec::new();
        let mut new_assets: Vec<ParsedNewAsset> = Vec::new();
        let mut seen_assets = BTreeSet::new();
        let mut unmapped_institutions = Vec::new();
        let mut period_start = None;
        let mut period_end = None;

        for (idx, row) in rows.iter().enumerate() {
            let planned = match plan_row(idx, row, &context) {
                Planned::Entry(planned) => planned,
                Planned::Skipped(reason) => {
                    skipped_lines.push(SkippedLine {
                        line_no: row.line_no,
                        raw: row.raw.clone(),
                        reason,
                    });
                    continue;
                }
                Planned::Unparsed(reason) => {
                    unparsed_lines.push(UnparsedLine {
                        line_no: row.line_no,
                        raw: row.raw.clone(),
                        reason,
                    });
                    continue;
                }
            };

            let account_id = resolve_institution_account(
                row.institution_name.as_deref(),
                institution_to_account,
                default_account_id,
                &mut unmapped_institutions,
            );
            // The asset of the entry: the row's own, or the one a subscription goes to.
            let asset = match planned.asset {
                PlannedAsset::Own => Some(row),
                PlannedAsset::Other(other) => Some(&rows[other]),
                PlannedAsset::Unknown => None,
            };
            if let Some(asset_row) = asset {
                record_new_asset(
                    &mut seen_assets,
                    &mut new_assets,
                    &asset_row.symbol,
                    &asset_row.display_name,
                    asset_row.kind_guess,
                    Currency::brl(),
                );
            }
            update_period(&mut period_start, &mut period_end, row.date);

            entry_raws.push(row.raw.clone());
            entries.push(ParsedEntry {
                line_no: row.line_no,
                source_ref: format!("planilha '{}', linha {}", row.sheet, row.line_no),
                institution_name: row.institution_name.clone(),
                account_id,
                date: row.date,
                entry_type: planned.entry_type,
                asset_symbol: asset.map(|a| a.symbol.clone()),
                asset_kind_hint: asset.map(|a| a.kind_guess.0),
                asset_name_hint: asset.map(|a| a.display_name.clone()),
                asset_id: None,
                quantity: planned.quantity,
                unit_price: planned.unit_price,
                gross_amount: planned.gross_amount,
                fees: None,
                tax_withheld: None,
                net_amount: planned.net_amount,
                currency: Currency::brl(),
                fx_rate: None,
                counterpart_account_name: None,
                external_id: None,
                notes: Some(match &planned.note {
                    Some(note) => {
                        format!("Movimentação B3: {} ({}). {note}", row.mov_raw, row.dir_raw)
                    }
                    None => format!("Movimentação B3: {} ({}).", row.mov_raw, row.dir_raw),
                }),
                link_group: None,
                event: planned.event,
            });
        }

        let entries = pair_transfer_legs(
            entries,
            entry_raws,
            institution_to_account,
            &mut skipped_lines,
        );
        skipped_lines.sort_by_key(|s| s.line_no);
        unparsed_lines.sort_by_key(|u| u.line_no);

        Ok(ParsedImport {
            importer: self.name().to_string(),
            period_start,
            period_end,
            entries,
            declared_positions: Vec::new(),
            new_assets,
            unparsed_lines,
            unmapped_institutions,
            skipped_lines,
        })
    }
}

/// One readable row of the sheet, before its movement type is mapped.
struct MovementRow {
    line_no: i64,
    sheet: String,
    raw: String,
    dir_raw: String,
    norm_dir: String,
    mov_raw: String,
    norm_mov: String,
    date: Date,
    symbol: String,
    display_name: String,
    kind_guess: (AssetKind, bool),
    qty: Option<Decimal>,
    price: Option<Decimal>,
    value: Option<Decimal>,
    institution_name: Option<String>,
    /// Set once the institution map is known.
    institution: InstitutionKey,
}

impl MovementRow {
    fn same_account(&self, other: &MovementRow) -> bool {
        self.institution.same_account(&other.institution)
    }

    fn is_credit(&self) -> bool {
        matches!(self.norm_dir.as_str(), "credito" | "entrada")
    }
}

enum RowRead {
    Row(Box<MovementRow>),
    Skipped(SkippedLine),
    Unparsed(UnparsedLine),
    Ignored,
}

fn read_movement_row(row: &[calamine::Data], cols: &[usize], line_no: i64, sheet: &str) -> RowRead {
    let (dir_col, date_col, mov_col, product_col) = (cols[0], cols[1], cols[2], cols[3]);
    let (institution_col, qty_col, price_col, value_col) = (cols[4], cols[5], cols[6], cols[7]);
    let raw = row_raw_text(row);
    let unparsed = |reason: String| {
        RowRead::Unparsed(UnparsedLine {
            line_no,
            raw: raw.clone(),
            reason,
        })
    };

    let dir_raw = cell_to_string(cell_at(row, dir_col));
    let norm_dir = normalize_pt_text(&dir_raw);
    if matches!(norm_dir.as_str(), "total" | "subtotal" | "total geral") {
        return RowRead::Ignored;
    }

    let mov_raw = cell_to_string(cell_at(row, mov_col));
    let norm_mov = normalize_movement(&mov_raw);

    // Settlement rows repeat the trades statement: leave them out, never silently.
    if norm_mov == SETTLEMENT_MOVEMENT {
        return RowRead::Skipped(SkippedLine {
            line_no,
            raw,
            reason: SETTLEMENT_SKIP_REASON.to_string(),
        });
    }

    let date = match cell_to_date(cell_at(row, date_col)) {
        Ok(d) => d,
        Err(msg) => return unparsed(format!("Data inválida na movimentação B3: {msg}")),
    };

    let product_raw = cell_to_string(cell_at(row, product_col));
    let Some((symbol, display_name, _)) = extract_b3_symbol_and_name(&product_raw, None) else {
        return unparsed("Produto ausente na linha de movimentação B3.".to_string());
    };

    let qty = match cell_to_decimal(cell_at(row, qty_col)) {
        Ok(v) => v,
        Err(msg) => return unparsed(format!("Quantidade inválida: {msg}")),
    };
    let price = match cell_to_decimal(cell_at(row, price_col)) {
        Ok(v) => v,
        Err(msg) => return unparsed(format!("Preço unitário inválido: {msg}")),
    };
    let value = match cell_to_decimal(cell_at(row, value_col)) {
        Ok(v) => v,
        Err(msg) => return unparsed(format!("Valor da operação inválido: {msg}")),
    };

    // Stock lending keeps ownership: without a value, leave it out, never silently.
    if norm_mov == LENDING_MOVEMENT && value.is_none_or(|v| v.is_zero()) {
        return RowRead::Skipped(SkippedLine {
            line_no,
            raw,
            reason: LENDING_SKIP_REASON.to_string(),
        });
    }

    let inst_raw = cell_to_string(cell_at(row, institution_col));
    let institution_name = if inst_raw.is_empty() || inst_raw == "-" {
        None
    } else {
        Some(inst_raw)
    };
    let kind_guess = infer_b3_asset_kind(sheet, &symbol, &display_name);

    RowRead::Row(Box::new(MovementRow {
        line_no,
        sheet: sheet.to_string(),
        raw,
        dir_raw,
        norm_dir,
        mov_raw,
        norm_mov,
        date,
        symbol,
        display_name,
        kind_guess,
        qty: qty.filter(|q| !q.is_zero()),
        price,
        value,
        institution_name,
        institution: InstitutionKey::default(),
    }))
}

/// What tells whether two lines are of the same account, for the pairings of the importer
/// (docs/integracoes/importacao.md, "Mesma conta").
#[derive(Debug, Clone, Default)]
struct InstitutionKey {
    /// The account the institution map gives the name.
    account: Option<i64>,
    /// The name without case, accents, punctuation or repeated spaces.
    loose_name: Option<String>,
}

impl InstitutionKey {
    fn new(name: Option<&str>, institution_to_account: &BTreeMap<String, i64>) -> Self {
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        Self {
            account: name.and_then(|n| mapped_institution_account(n, institution_to_account)),
            loose_name: name.map(loose_institution_name),
        }
    }

    /// Same account when the map sends both names to it; when either name is out of the
    /// map, when the names differ only in case, accents, punctuation and spacing.
    fn same_account(&self, other: &InstitutionKey) -> bool {
        match (self.account, other.account) {
            (Some(a), Some(b)) => a == b,
            _ => self.loose_name == other.loose_name,
        }
    }
}

/// "CORRETORA FICTICIA CCTVM S/A." -> "corretora ficticia cctvm s a".
fn loose_institution_name(name: &str) -> String {
    normalize_pt_text(name)
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// What the other rows of the file say about a row: the receipt conversions, the fraction
/// payments and the codes seen in subscription rows.
struct FileContext {
    /// Exercised right row -> the "Atualização" row that converts its receipt.
    conversion_of: BTreeMap<usize, usize>,
    /// "Atualização" rows that convert a receipt.
    conversions: BTreeSet<usize>,
    /// Codes of rights and receipts: never a position.
    subscription_codes: BTreeSet<String>,
    /// "Fração em Ativos" row -> the sale it becomes: the amount of its payment row (the
    /// auction value, or zero for a cancelled payment) and that row's line.
    fraction_sales: BTreeMap<usize, (Decimal, i64)>,
    /// Payment rows paired with a "Fração em Ativos" row: left out of the batch.
    paired_payments: BTreeSet<usize>,
}

impl FileContext {
    fn new(rows: &[MovementRow]) -> Self {
        let subscription_codes: BTreeSet<String> = rows
            .iter()
            .filter(|r| {
                RIGHT_MOVEMENTS.contains(&r.norm_mov.as_str()) || r.norm_mov == RECEIPT_MOVEMENT
            })
            .map(|r| r.symbol.clone())
            .collect();

        let mut conversion_of = BTreeMap::new();
        let mut conversions = BTreeSet::new();
        for (idx, exercised) in rows.iter().enumerate() {
            if !EXERCISED_MOVEMENTS.contains(&exercised.norm_mov.as_str()) {
                continue;
            }
            let found = rows.iter().enumerate().find(|(j, update)| {
                update.norm_mov == UPDATE_MOVEMENT
                    && !conversions.contains(j)
                    && !subscription_codes.contains(&update.symbol)
                    && update.same_account(exercised)
                    && code_root(&update.symbol) == code_root(&exercised.symbol)
                    && update.qty.is_some()
                    && update.qty == exercised.qty
                    && update.date >= exercised.date
            });
            if let Some((j, _)) = found {
                conversion_of.insert(idx, j);
                conversions.insert(j);
            }
        }

        let (fraction_sales, paired_payments) = pair_fractions(rows);

        Self {
            conversion_of,
            conversions,
            subscription_codes,
            fraction_sales,
            paired_payments,
        }
    }
}

/// Pairs each "Fração em Ativos" row with the payment of the same institution, asset and
/// quantity: the first one not paired yet, on the same day or later when there is one
/// (docs/integracoes/importacao.md, "Frações").
fn pair_fractions(rows: &[MovementRow]) -> (BTreeMap<usize, (Decimal, i64)>, BTreeSet<usize>) {
    // The amount a payment row gives the sale: the auction value, or zero when cancelled.
    let payment_value = |row: &MovementRow| match row.norm_mov.as_str() {
        FRACTION_AUCTION_MOVEMENT => row.value.filter(|v| *v > Decimal::ZERO),
        FRACTION_CANCEL_MOVEMENT => Some(Decimal::ZERO),
        _ => None,
    };
    let mut fractions: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].norm_mov == FRACTION_MOVEMENT && rows[i].qty.is_some())
        .collect();
    fractions.sort_by_key(|&i| (rows[i].date, rows[i].line_no));
    let mut payments: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].qty.is_some() && payment_value(&rows[i]).is_some())
        .collect();
    payments.sort_by_key(|&i| (rows[i].date, rows[i].line_no));

    let mut sales = BTreeMap::new();
    let mut paired = BTreeSet::new();
    for fraction in fractions {
        let leaving = &rows[fraction];
        let matches = |&&p: &&usize| {
            !paired.contains(&p)
                && rows[p].same_account(leaving)
                && rows[p].symbol == leaving.symbol
                && rows[p].qty == leaving.qty
        };
        let chosen = payments
            .iter()
            .filter(matches)
            .find(|&&p| rows[p].date >= leaving.date)
            .or_else(|| payments.iter().find(matches))
            .copied();
        if let Some(payment) = chosen
            && let Some(value) = payment_value(&rows[payment])
        {
            paired.insert(payment);
            sales.insert(fraction, (value, rows[payment].line_no));
        }
    }
    (sales, paired)
}

/// The trading-code root shared by a share, its rights and its receipts (first 4 characters).
fn code_root(symbol: &str) -> String {
    symbol.trim().to_ascii_uppercase().chars().take(4).collect()
}

enum PlannedAsset {
    Own,
    Other(usize),
    Unknown,
}

struct PlannedEntry {
    entry_type: EntryType,
    asset: PlannedAsset,
    /// Said after the movement in the entry's notes.
    note: Option<String>,
    event: Option<ImportEntryEvent>,
    quantity: Option<Decimal>,
    unit_price: Option<Decimal>,
    gross_amount: Option<Decimal>,
    net_amount: Decimal,
}

impl PlannedEntry {
    /// An event whose amounts are settled later: quantity only, no money.
    fn event(entry_type: EntryType, event: ImportEntryEvent, quantity: Decimal) -> Self {
        Self {
            entry_type,
            asset: PlannedAsset::Own,
            note: None,
            event: Some(event),
            quantity: Some(quantity),
            unit_price: None,
            gross_amount: None,
            net_amount: Decimal::ZERO,
        }
    }

    /// Cash received for the row's asset.
    fn cash(entry_type: EntryType, event: Option<ImportEntryEvent>, value: Decimal) -> Self {
        Self {
            entry_type,
            asset: PlannedAsset::Own,
            note: None,
            event,
            quantity: None,
            unit_price: None,
            gross_amount: Some(value),
            net_amount: value,
        }
    }

    /// Sale of `quantity` of the row's asset for `value`.
    fn sale(quantity: Decimal, value: Decimal) -> Self {
        Self {
            entry_type: EntryType::Sell,
            asset: PlannedAsset::Own,
            note: None,
            event: None,
            quantity: Some(quantity),
            unit_price: Some(unit_price_from_value(value, quantity)),
            gross_amount: Some(value),
            net_amount: value,
        }
    }
}

enum Planned {
    Entry(PlannedEntry),
    Skipped(String),
    Unparsed(String),
}

/// Maps one row to an entry, a row left out on purpose or an unparsed row
/// (docs/integracoes/importacao.md, "Tipos da planilha de Movimentação").
fn plan_row(idx: usize, row: &MovementRow, context: &FileContext) -> Planned {
    if context.conversions.contains(&idx) {
        return Planned::Skipped(CONVERSION_SKIP_REASON.to_string());
    }
    let positive_qty = |label: &str| {
        row.qty
            .filter(|q| *q > Decimal::ZERO)
            .ok_or_else(|| format!("Quantidade ausente ou não positiva para {label} B3."))
    };
    let positive_value = row.value.filter(|v| *v > Decimal::ZERO);
    let planned: Result<PlannedEntry, String> = match row.norm_mov.as_str() {
        m if EXERCISED_MOVEMENTS.contains(&m) => positive_qty("subscrição").map(|qty| {
            let asset = match context.conversion_of.get(&idx) {
                Some(&conversion) => PlannedAsset::Other(conversion),
                None => PlannedAsset::Unknown,
            };
            // The sheet has no amount paid: the user gives it (`subscription_amount_missing`).
            PlannedEntry {
                entry_type: EntryType::Subscription,
                asset,
                note: None,
                event: Some(ImportEntryEvent::SubscriptionExercised),
                quantity: Some(qty),
                unit_price: positive_value.map(|v| unit_price_from_value(v, qty)),
                gross_amount: positive_value,
                net_amount: positive_value.unwrap_or(Decimal::ZERO),
            }
        }),
        m if SUBSCRIPTION_MOVEMENTS.contains(&m) => {
            return Planned::Skipped(SUBSCRIPTION_SKIP_REASON.to_string());
        }
        _ if context.subscription_codes.contains(&row.symbol) => {
            return Planned::Skipped(SUBSCRIPTION_SKIP_REASON.to_string());
        }
        // The fraction is sold on the day it leaves the position, for the amount of its payment.
        FRACTION_MOVEMENT => match (row.qty, context.fraction_sales.get(&idx)) {
            (Some(qty), Some(&(value, payment_line))) => {
                let mut sale = PlannedEntry::sale(qty, value);
                sale.note = Some(format!(
                    "Venda da fração pelo valor da linha {payment_line}{}.",
                    if value.is_zero() {
                        ", que cancela o pagamento"
                    } else {
                        ", do leilão"
                    }
                ));
                Ok(sale)
            }
            _ => return Planned::Unparsed(FRACTION_PENDING_REASON.to_string()),
        },
        FRACTION_AUCTION_MOVEMENT | FRACTION_CANCEL_MOVEMENT
            if context.paired_payments.contains(&idx) =>
        {
            return Planned::Skipped(FRACTION_PAYMENT_SKIP_REASON.to_string());
        }
        FRACTION_AUCTION_MOVEMENT => positive_qty("leilão de fração").and_then(|qty| {
            positive_value
                .map(|value| PlannedEntry::sale(qty, value))
                .ok_or_else(|| "Valor do leilão de fração ausente ou não positivo.".to_string())
        }),
        FRACTION_CANCEL_MOVEMENT => {
            positive_qty("fração").map(|qty| PlannedEntry::sale(qty, Decimal::ZERO))
        }
        REFUND_MOVEMENT => match (row.qty, positive_value) {
            (None, Some(value)) => Ok(PlannedEntry::cash(
                EntryType::Dividend,
                Some(ImportEntryEvent::LendingRefund),
                value,
            )),
            (Some(_), _) => Err(REFUND_WITH_QUANTITY_REASON.to_string()),
            (None, None) => Err("Reembolso sem valor na movimentação B3.".to_string()),
        },
        LENDING_MOVEMENT => positive_value
            .map(|value| PlannedEntry::cash(EntryType::LendingFee, None, value))
            .ok_or_else(|| "Valor do aluguel de ações ausente ou não positivo.".to_string()),
        "desdobro" | "desdobramento" => positive_qty("desdobramento")
            .map(|qty| PlannedEntry::event(EntryType::Split, ImportEntryEvent::SplitCredited, qty)),
        "grupamento" => positive_qty("grupamento").map(|qty| {
            PlannedEntry::event(
                EntryType::ReverseSplit,
                ImportEntryEvent::ReverseSplitResulting,
                qty,
            )
        }),
        UPDATE_MOVEMENT => positive_qty("atualização").map(|qty| {
            PlannedEntry::event(
                EntryType::SymbolChange,
                ImportEntryEvent::PositionUpdate,
                qty,
            )
        }),
        "incorporacao" if row.is_credit() => positive_qty("incorporação").map(|qty| {
            PlannedEntry::event(EntryType::SymbolChange, ImportEntryEvent::AssetChange, qty)
        }),
        "incorporacao" => Err(INCORPORATION_DEBIT_REASON.to_string()),
        _ => map_b3_movement_type(
            &row.norm_mov,
            &row.mov_raw,
            &row.norm_dir,
            row.kind_guess.0 == AssetKind::Treasury,
        )
        .and_then(|entry_type| {
            build_movement_amounts(entry_type, row.qty, row.price, row.value).map(
                |(quantity, unit_price, gross_amount, net_amount)| PlannedEntry {
                    entry_type,
                    asset: PlannedAsset::Own,
                    note: None,
                    // A fixed income bond moved without cash takes the whole position: the
                    // quantity of the line only pairs the two legs.
                    event: (row.norm_mov == TRANSFER_WITHOUT_CASH_MOVEMENT
                        && is_fixed_income_bond(row.kind_guess.0))
                    .then_some(ImportEntryEvent::WholePositionTransfer),
                    quantity,
                    unit_price,
                    gross_amount,
                    net_amount,
                },
            )
        }),
    };
    match planned {
        Ok(entry) => Planned::Entry(entry),
        Err(reason) => Planned::Unparsed(reason),
    }
}

/// Bank, exempt and corporate bonds: their "Transferência sem Financeiro" takes the whole
/// position (docs/integracoes/importacao.md, "Transferências").
fn is_fixed_income_bond(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::BankBond | AssetKind::ExemptBond | AssetKind::CorporateBond
    )
}

/// Normalized "Movimentação" of B3 settlement rows (`docs/integracoes/importacao.md`).
const SETTLEMENT_MOVEMENT: &str = "transferencia - liquidacao";

const SETTLEMENT_SKIP_REASON: &str = "\"Transferência - Liquidação\" é a liquidação de um negócio do pregão: a compra e a venda vêm da planilha de Negociação (`b3_trades`)";

/// Normalized "Movimentação" of stock lending (aluguel de ações, BTC).
const LENDING_MOVEMENT: &str = "emprestimo";

const LENDING_SKIP_REASON: &str =
    "\"Empréstimo\" é o aluguel de ações: quem empresta continua dono, e a posição não muda";

const TRANSFER_CANCEL_REASON: &str = "Transferência com débito e crédito na mesma instituição, na mesma data, do mesmo ativo e na mesma quantidade: os dois lados se anulam";

/// Normalized "Movimentação" of an exercised subscription right (both spellings).
const EXERCISED_MOVEMENTS: &[&str] = &[
    "direito de subscricao - exercido",
    "direitos de subscricao - exercido",
];

/// Rights movements: their codes are rights, never a position.
const RIGHT_MOVEMENTS: &[&str] = &[
    "direito de subscricao",
    "direito de subscricao - exercido",
    "direitos de subscricao - exercido",
    "direitos de subscricao - nao exercido",
    "cessao de direitos",
    "cessao de direitos - solicitada",
];

const RECEIPT_MOVEMENT: &str = "recibo de subscricao";

/// Subscription rows left out of the batch: rights received, sold or left to expire, the
/// request that repeats the exercise and the receipt.
const SUBSCRIPTION_MOVEMENTS: &[&str] = &[
    "direito de subscricao",
    "direitos de subscricao - nao exercido",
    "cessao de direitos",
    "cessao de direitos - solicitada",
    "solicitacao de subscricao",
    RECEIPT_MOVEMENT,
];

const SUBSCRIPTION_SKIP_REASON: &str = "Direito ou recibo de subscrição: o direito não vira posição, e o exercício entra como subscrição do ativo subscrito";

const UPDATE_MOVEMENT: &str = "atualizacao";

const CONVERSION_SKIP_REASON: &str = "\"Atualização\" que converte o recibo de uma subscrição exercida na ação ou na cota: a subscrição já entrou no exercício";

const TRANSFER_WITHOUT_CASH_MOVEMENT: &str = "transferencia sem financeiro";

const FRACTION_MOVEMENT: &str = "fracao em ativos";
const FRACTION_AUCTION_MOVEMENT: &str = "leilao de fracao";
const FRACTION_CANCEL_MOVEMENT: &str = "evento em dinheiro - excluido";

const FRACTION_PAYMENT_SKIP_REASON: &str = "Pagamento de fração (\"Leilão de Fração\" ou \"Evento em Dinheiro - Excluído\") que está no arquivo junto da sua \"Fração em Ativos\": a venda da fração entra na data da \"Fração em Ativos\", pelo valor deste pagamento";

const FRACTION_PENDING_REASON: &str = "\"Fração em Ativos\" retira a fração da posição, e o pagamento ainda não está no arquivo: ele chega num arquivo posterior, como \"Leilão de Fração\" ou \"Evento em Dinheiro - Excluído\", e é a venda da fração, na data dele. Nada a lançar agora.";

const REFUND_MOVEMENT: &str = "reembolso";

const REFUND_WITH_QUANTITY_REASON: &str = "\"Reembolso\" com quantidade, como o do acionista que deixa a empresa: lance à mão a venda ou o resgate correspondente.";

const INCORPORATION_DEBIT_REASON: &str = "Débito de \"Incorporação\": a troca de ativo é lançada a partir do crédito do ativo novo, com o ativo de origem informado pelo usuário.";

/// Normalizes a "Movimentação" cell: accents and case removed, whitespace collapsed and
/// a trailing slash dropped (B3 writes e.g. "RESGATE ANTECIPADO/").
fn normalize_movement(raw: &str) -> String {
    let collapsed = normalize_pt_text(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    collapsed.trim_end_matches('/').trim_end().to_string()
}

fn map_b3_movement_type(
    norm_mov: &str,
    mov_raw: &str,
    norm_dir: &str,
    is_treasury: bool,
) -> Result<EntryType, String> {
    let by_direction = |credit: EntryType, debit: EntryType| match norm_dir {
        "credito" | "entrada" => Ok(credit),
        "debito" | "saida" => Ok(debit),
        _ => Err(format!(
            "Sentido Entrada/Saída não reconhecido para '{mov_raw}' na movimentação B3: '{norm_dir}'."
        )),
    };

    match norm_mov {
        "dividendo" => Ok(EntryType::Dividend),
        "juros sobre capital proprio" | "jcp" => Ok(EntryType::Jcp),
        "rendimento" | "rendimento tributavel" => Ok(EntryType::FundDistribution),
        "juros" | "cupom" | "pagamento de juros" => Ok(EntryType::Interest),
        "amortizacao" => Ok(EntryType::Amortization),
        "bonificacao em ativos" | "bonificacao" => Ok(EntryType::BonusShares),
        "vencimento"
        | "resgate"
        | "resgate antecipado"
        | "resgate total"
        | "vencimento/resgate saldo em conta" => Ok(EntryType::Redemption),
        "aplicacao" => Ok(EntryType::Buy),
        "compra" if is_treasury => Ok(EntryType::Buy),
        "venda" if is_treasury => Ok(EntryType::Sell),
        "compra" | "venda" => Err(format!(
            "Movimentação '{mov_raw}' só é lida para título do Tesouro Direto; a compra e a venda de ativo negociado em bolsa vêm da planilha de Negociação (`b3_trades`)."
        )),
        "compra / venda" | "compra/venda" => by_direction(EntryType::Buy, EntryType::Sell),
        "transferencia" | "transferencia sem financeiro" => {
            by_direction(EntryType::TransferIn, EntryType::TransferOut)
        }
        other => Err(format!(
            "Tipo de movimentação B3 não reconhecido: '{other}'."
        )),
    }
}

type MovementAmounts = (Option<Decimal>, Option<Decimal>, Option<Decimal>, Decimal);

fn build_movement_amounts(
    entry_type: EntryType,
    qty_opt: Option<Decimal>,
    price_opt: Option<Decimal>,
    value_opt: Option<Decimal>,
) -> Result<MovementAmounts, String> {
    match entry_type {
        EntryType::Dividend
        | EntryType::Jcp
        | EntryType::FundDistribution
        | EntryType::Interest
        | EntryType::Amortization => {
            let val = value_opt.filter(|v| *v > Decimal::ZERO).ok_or_else(|| {
                format!(
                    "Valor da operação ausente ou não positivo para provento '{}'.",
                    entry_type.as_str()
                )
            })?;
            Ok((None, None, Some(val), val))
        }
        EntryType::BonusShares => {
            let qty = qty_opt.filter(|q| *q > Decimal::ZERO).ok_or_else(|| {
                "Quantidade ausente ou não positiva para bonificação em ativos.".to_string()
            })?;
            let unit_price = price_opt.unwrap_or(Decimal::ZERO);
            let gross = value_opt.unwrap_or_else(|| round_output_2(qty * unit_price));
            Ok((Some(qty), Some(unit_price), Some(gross), Decimal::ZERO))
        }
        EntryType::TransferIn | EntryType::TransferOut => {
            let qty = qty_opt.filter(|q| *q > Decimal::ZERO).ok_or_else(|| {
                "Quantidade ausente ou não positiva para transferência B3.".to_string()
            })?;
            Ok((Some(qty), price_opt, value_opt, Decimal::ZERO))
        }
        EntryType::Redemption | EntryType::Buy | EntryType::Sell => {
            let label = match entry_type {
                EntryType::Redemption => "vencimento/resgate",
                EntryType::Buy => "compra/aplicação",
                _ => "venda",
            };
            let qty = qty_opt
                .filter(|q| *q > Decimal::ZERO)
                .ok_or_else(|| format!("Quantidade ausente ou não positiva para {label} B3."))?;
            let (unit_price, gross) = match (price_opt, value_opt) {
                // The value is what the account paid or received: when quantity times price
                // does not give it (Tesouro Direto rounds the price; an early CDB sale has
                // the nominal unit price), the value sets the price.
                (Some(p), Some(v)) if round_output_2(qty * p) != round_output_2(v) => {
                    (unit_price_from_value(v, qty), v)
                }
                (Some(p), Some(v)) => (p, v),
                (Some(p), None) => (p, round_output_2(qty * p)),
                (None, Some(v)) => (round_half_to_even(v / qty, 6).normalize(), v),
                (None, None) => {
                    return Err(format!(
                        "Preço unitário e valor da operação ausentes em {label} B3."
                    ));
                }
            };
            // No fees on the statement: net equals gross for buy, sell and redemption.
            Ok((Some(qty), Some(unit_price), Some(gross), gross))
        }
        _ => Err(format!(
            "Tipo de lançamento inesperado na movimentação B3: '{}'.",
            entry_type.as_str()
        )),
    }
}

/// Pairs each transfer debit with a credit of the same date, asset and quantity,
/// preferring a credit at another institution (docs/integracoes/importacao.md,
/// "Transferências"). A pair gets a shared `link_group` and each leg names the other
/// leg's institution as counterpart. A pair inside one institution cancels out and both
/// rows are left out with a reason. Unpaired legs are kept as they are.
fn pair_transfer_legs(
    mut entries: Vec<ParsedEntry>,
    raws: Vec<String>,
    institution_to_account: &BTreeMap<String, i64>,
    skipped_lines: &mut Vec<SkippedLine>,
) -> Vec<ParsedEntry> {
    let keys: Vec<InstitutionKey> = entries
        .iter()
        .map(|e| InstitutionKey::new(e.institution_name.as_deref(), institution_to_account))
        .collect();
    let same_institution = |a: usize, b: usize| keys[a].same_account(&keys[b]);
    let same_leg_key = |a: &ParsedEntry, b: &ParsedEntry| {
        a.date == b.date && a.asset_symbol == b.asset_symbol && a.quantity == b.quantity
    };

    let mut used: BTreeSet<usize> = BTreeSet::new();
    let mut cancelled: BTreeSet<usize> = BTreeSet::new();
    let mut groups = 0usize;
    for out_idx in 0..entries.len() {
        if entries[out_idx].entry_type != EntryType::TransferOut {
            continue;
        }
        let candidates: Vec<usize> = (0..entries.len())
            .filter(|&i| {
                entries[i].entry_type == EntryType::TransferIn
                    && !used.contains(&i)
                    && same_leg_key(&entries[out_idx], &entries[i])
            })
            .collect();
        let chosen = candidates
            .iter()
            .copied()
            .find(|&i| !same_institution(out_idx, i))
            .or_else(|| candidates.first().copied());
        let Some(in_idx) = chosen else {
            continue;
        };
        used.insert(in_idx);
        if same_institution(out_idx, in_idx) {
            cancelled.insert(out_idx);
            cancelled.insert(in_idx);
            continue;
        }
        groups += 1;
        let group = format!("b3-transfer-{groups}");
        let out_institution = entries[out_idx].institution_name.clone();
        let in_institution = entries[in_idx].institution_name.clone();
        entries[out_idx].link_group = Some(group.clone());
        entries[out_idx].counterpart_account_name = in_institution;
        entries[in_idx].link_group = Some(group);
        entries[in_idx].counterpart_account_name = out_institution;
    }

    entries
        .into_iter()
        .zip(raws)
        .enumerate()
        .filter_map(|(idx, (entry, raw))| {
            if cancelled.contains(&idx) {
                skipped_lines.push(SkippedLine {
                    line_no: entry.line_no,
                    raw,
                    reason: TRANSFER_CANCEL_REASON.to_string(),
                });
                None
            } else {
                Some(entry)
            }
        })
        .collect()
}
