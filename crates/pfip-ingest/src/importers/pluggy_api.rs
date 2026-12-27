//! Deterministic importer for the document the `pluggy_sync` routine writes: the item, the
//! bank accounts, the investments and the new investment transactions read from the Meu
//! Pluggy (docs/roadmap/especificacoes/fase-9-open-finance.md, section 2.5).
//!
//! It makes no network call and reads only the document. The text goes through
//! [`quote_json_numbers`] before `serde_json`, so every number is read from its own text as an
//! exact decimal: a document the routine wrote, with numbers as text, and one written by hand,
//! with JSON numbers, give the same import.
//!
//! **Assets.** [`Importer::parse`] does not see the catalog. The adapter resolves each
//! investment with `pfip_app::pluggy::resolve_investment_asset` (investment map, identifier,
//! bond terms) and hands the result in the institution map, as
//! `pluggy_investment:<investment id>` → asset id (`investment_asset_map`). This importer
//! reads only those keys: a resolved investment carries `asset_id`; any other gets a new asset
//! in the batch, named by its trading code (stocks, FIIs, ETFs and BDRs) or by
//! `PLUGGY:<investment id>`.
//!
//! **Lines.** A transaction's line is its 1-based position in `transactions`; a position's
//! line is its investment's 1-based position in `investments`, as the Coinbase importer
//! numbers its accounts. The bank accounts produce nothing: the routine records their balance
//! as a declared value.

use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use pfip_app::pluggy::{
    PLUGGY_API_FORMAT, PLUGGY_API_IMPORTER, PLUGGY_INVESTMENT_MAP_PREFIX, PLUGGY_SOURCE_REF_PREFIX,
    classify_investment, decimal_field, kind_from_subtype, new_asset_fields, object_id,
    resolve_investment_asset, sao_paulo_date_of,
};
use pfip_domain::{
    Asset, AssetKind, Currency, EntryType, NumberTextError, quote_json_numbers, round_half_to_even,
    round_output_2,
};
use rust_decimal::Decimal;
use serde_json::{Map, Value};

use crate::error::IngestError;
use crate::importers::update_period;
use crate::types::{
    Importer, IngestInput, ParsedDeclaredPosition, ParsedEntry, ParsedImport, ParsedNewAsset,
    SkippedLine, UnparsedLine,
};

/// Prefix of the in-batch reference of a new asset without a trading code.
const NEW_ASSET_REF_PREFIX: &str = "PLUGGY:";

const PENSION_REASON: &str = "Movimentação de previdência: a previdência é acompanhada pelo valor, e não pelas movimentações";
const LISTED_INTEREST_REASON: &str = "Rendimento (INTEREST) de ação, FII, ETF ou BDR: pode ser dividendo, JCP ou rendimento. Confira a descrição e lance com o tipo certo";
const FUND_INTEREST_REASON: &str = "Rendimento (INTEREST) de fundo, sem lançamento definido na plataforma. Confira a descrição e lance à mão";
const TRANSFER_IN_NOTE: &str =
    "Transferência de entrada: identifique a conta de origem para parear a transferência.";
const TRANSFER_OUT_NOTE: &str =
    "Transferência de saída: identifique a conta de destino para parear a transferência.";

/// Types of investment transaction the movement table of section 2.5 maps.
const KNOWN_TYPES: &[&str] = &["BUY", "SELL", "INTEREST", "AMORTIZATION", "TAX", "TRANSFER"];

/// Fields of `expenses` that are costs of the operation (`fees`).
const COST_FIELDS: &[&str] = &[
    "serviceTax",
    "brokerageFee",
    "tradingAssetsNoticeFee",
    "maintenanceFee",
    "settlementFee",
    "clearingFee",
    "stockExchangeFee",
    "custodyFee",
    "operatingFee",
    "other",
];
/// Fields of `expenses` that are tax withheld on the operation.
const TAX_FIELDS: &[&str] = &["incomeTax", "iof"];
/// Fields of `expenses` that are neither: the IOF provision is not a withholding.
const IGNORED_FIELDS: &[&str] = &["iofProvision"];

/// Deterministic importer for the `pfip.pluggy_api.v1` document written by the
/// `pluggy_sync` routine.
///
/// Maps each investment transaction by the movement table of section 2.5 (`buy`, `sell`,
/// `redemption`, `interest`, `amortization`, `tax_withheld`, `come_cotas`, `transfer_in`,
/// `transfer_out`), and the quantity of each active investment to a declared position on the
/// reading date. Pension transactions are left out (`skipped_line`); a class or a type
/// without a mapping is an `unparsed_line`.
#[derive(Debug, Default, Clone, Copy)]
pub struct PluggyApiImporter;

impl Importer for PluggyApiImporter {
    fn name(&self) -> &'static str {
        PLUGGY_API_IMPORTER
    }

    fn recognize(&self, input: &IngestInput) -> bool {
        read_document(&input.content)
            .is_ok_and(|doc| doc.get("format").and_then(Value::as_str) == Some(PLUGGY_API_FORMAT))
    }

    fn parse(
        &self,
        input: &IngestInput,
        institution_to_account: &BTreeMap<String, i64>,
        default_account_id: Option<i64>,
    ) -> Result<ParsedImport, IngestError> {
        let doc = read_document(&input.content)?;
        check_format(&doc)?;
        let reading_date = reading_date(&doc)?;
        let investments = required_array(&doc, "investments")?;
        let transactions = required_array(&doc, "transactions")?;

        let investments: Vec<Investment<'_>> = investments
            .iter()
            .enumerate()
            .map(|(idx, value)| Investment::read(idx as i64 + 1, value, institution_to_account))
            .collect();
        let mut by_id: BTreeMap<&str, usize> = BTreeMap::new();
        for (idx, investment) in investments.iter().enumerate() {
            if let Some(id) = investment.id {
                by_id.entry(id).or_insert(idx);
            }
        }

        let mut state = ImportState::new(default_account_id);
        for (idx, item) in transactions.iter().enumerate() {
            let line_no = idx as i64 + 1;
            match read_transaction(item, &investments, &by_id) {
                Ok(tx) => state.push_entry(line_no, &tx),
                Err(Outcome::Skipped(reason)) => state.skipped(line_no, item, reason),
                Err(Outcome::Unparsed(reason)) => state.unparsed(line_no, item, reason),
            }
        }
        for investment in &investments {
            state.position(investment, reading_date);
        }

        Ok(ParsedImport {
            importer: self.name().to_string(),
            period_start: state.period_start,
            period_end: state.period_end,
            entries: state.entries,
            declared_positions: state.declared_positions,
            new_assets: state.new_assets,
            unparsed_lines: state.unparsed_lines,
            unmapped_institutions: Vec::new(),
            skipped_lines: state.skipped_lines,
        })
    }
}

/// The institution map to hand to [`PluggyApiImporter`] for the document `content`: the
/// entries of `institution_map` without the `pluggy_investment:` keys, plus one
/// `pluggy_investment:<investment id>` → asset id for each investment the catalog resolves.
///
/// The `pluggy_investment:` keys of `institution_map` are the investment map
/// (`import.pluggy_investment_map`, merged by the routine): `resolve_investment_asset` uses
/// them only when their asset is still active, and a key it does not confirm does not reach
/// the importer. A document that cannot be read leaves the map without those keys, and the
/// importer reports the error.
pub(crate) fn investment_asset_map(
    content: &[u8],
    assets: &[Asset],
    institution_map: &BTreeMap<String, i64>,
) -> BTreeMap<String, i64> {
    let investment_map: BTreeMap<String, i64> = institution_map
        .iter()
        .filter_map(|(key, id)| {
            key.strip_prefix(PLUGGY_INVESTMENT_MAP_PREFIX)
                .map(|investment| (investment.trim().to_string(), *id))
        })
        .collect();
    let mut out: BTreeMap<String, i64> = institution_map
        .iter()
        .filter(|(key, _)| !key.starts_with(PLUGGY_INVESTMENT_MAP_PREFIX))
        .map(|(key, id)| (key.clone(), *id))
        .collect();
    let Ok(doc) = read_document(content) else {
        return out;
    };
    for investment in doc
        .get("investments")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let Some(id) = object_id(investment) else {
            continue;
        };
        let Ok(kind) = investment_kind(investment) else {
            continue;
        };
        if let Some((asset_id, _)) =
            resolve_investment_asset(investment, kind, assets, &investment_map)
        {
            out.insert(format!("{PLUGGY_INVESTMENT_MAP_PREFIX}{id}"), asset_id);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

fn read_document(content: &[u8]) -> Result<Map<String, Value>, IngestError> {
    let text = std::str::from_utf8(content).map_err(|_| {
        IngestError::CorruptFile(
            "O documento da conexão do Open Finance não está em UTF-8 válido.".to_string(),
        )
    })?;
    let quoted = quote_json_numbers(text).map_err(|_| {
        IngestError::CorruptFile(
            "O documento da conexão do Open Finance não é um JSON válido: há um número malformado."
                .to_string(),
        )
    })?;
    match serde_json::from_str::<Value>(&quoted) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(IngestError::CorruptFile(
            "O documento da conexão do Open Finance não é um objeto JSON.".to_string(),
        )),
        Err(err) => Err(IngestError::CorruptFile(format!(
            "O documento da conexão do Open Finance não é um JSON válido: {err}."
        ))),
    }
}

fn check_format(doc: &Map<String, Value>) -> Result<(), IngestError> {
    match doc.get("format").and_then(Value::as_str) {
        Some(PLUGGY_API_FORMAT) => Ok(()),
        found => Err(IngestError::UnsupportedFormat(format!(
            "formato desconhecido do documento da conexão do Open Finance: '{}'. O importador `{PLUGGY_API_IMPORTER}` lê só o formato '{PLUGGY_API_FORMAT}'.",
            found.unwrap_or("(ausente)")
        ))),
    }
}

/// The reading date (section 2.3): the São Paulo date of `item.lastUpdatedAt`, when the Meu
/// Pluggy updated the data, or else of `read_at`, when the routine read.
fn reading_date(doc: &Map<String, Value>) -> Result<Date, IngestError> {
    doc.get("item")
        .and_then(|item| item.get("lastUpdatedAt"))
        .and_then(Value::as_str)
        .and_then(sao_paulo_date_of)
        .or_else(|| {
            doc.get("read_at")
                .and_then(Value::as_str)
                .and_then(sao_paulo_date_of)
        })
        .ok_or_else(|| {
            IngestError::ParseFailed(
                "O documento do Open Finance não traz a data da leitura: nem `item.lastUpdatedAt` nem `read_at` têm uma data válida."
                    .to_string(),
            )
        })
}

fn required_array<'a>(
    doc: &'a Map<String, Value>,
    field: &str,
) -> Result<&'a [Value], IngestError> {
    doc.get(field)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| {
            IngestError::ParseFailed(format!(
                "O documento da conexão do Open Finance não traz a lista `{field}`."
            ))
        })
}

// ---------------------------------------------------------------------------
// Investments
// ---------------------------------------------------------------------------

/// The asset kind of an investment, or why it is not interpreted.
fn investment_kind(investment: &Value) -> Result<AssetKind, String> {
    let kind =
        text(investment, "type").ok_or_else(|| "Investimento sem o tipo (`type`)".to_string())?;
    classify_investment(kind, text(investment, "subtype"))
}

/// Columns of the movement table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    FixedIncome,
    Fund,
    Listed,
    Pension,
}

impl Column {
    fn of(kind: AssetKind) -> Option<Self> {
        match kind {
            AssetKind::BankBond
            | AssetKind::ExemptBond
            | AssetKind::CorporateBond
            | AssetKind::Treasury => Some(Self::FixedIncome),
            AssetKind::Fund => Some(Self::Fund),
            AssetKind::StockBr | AssetKind::Fii | AssetKind::EtfBr | AssetKind::Bdr => {
                Some(Self::Listed)
            }
            AssetKind::Pension => Some(Self::Pension),
            _ => None,
        }
    }
}

/// An investment of the document, as the mapping needs it.
struct Investment<'a> {
    line_no: i64,
    value: &'a Value,
    id: Option<&'a str>,
    kind: Result<AssetKind, String>,
    /// The asset the adapter resolved for the investment.
    asset_id: Option<i64>,
    currency: Result<Currency, String>,
}

impl<'a> Investment<'a> {
    fn read(line_no: i64, value: &'a Value, map: &BTreeMap<String, i64>) -> Self {
        let id = object_id(value);
        let currency = match text(value, "currencyCode") {
            None => Ok(Currency::brl()),
            Some(code) => Currency::new(code.to_ascii_uppercase())
                .map_err(|_| format!("moeda inválida em `currencyCode`: '{code}'")),
        };
        Self {
            line_no,
            value,
            id,
            kind: investment_kind(value),
            asset_id: id
                .and_then(|id| map.get(&format!("{PLUGGY_INVESTMENT_MAP_PREFIX}{id}")))
                .copied(),
            currency,
        }
    }

    /// The reference of the asset in the batch, and whether it is only a reference (no
    /// trading code). Stocks, FIIs, ETFs and BDRs use their trading code.
    fn asset_ref(&self, kind: AssetKind) -> (String, bool) {
        let listed = Column::of(kind) == Some(Column::Listed);
        match text(self.value, "code") {
            Some(code) if listed => (code.to_ascii_uppercase(), false),
            _ => (
                format!("{NEW_ASSET_REF_PREFIX}{}", self.id.unwrap_or_default()),
                true,
            ),
        }
    }

    fn name(&self, asset_ref: &str) -> String {
        text(self.value, "name")
            .or_else(|| text(self.value, "code"))
            .unwrap_or(asset_ref)
            .to_string()
    }

    fn is_active(&self) -> bool {
        text(self.value, "status").is_some_and(|s| s.eq_ignore_ascii_case("ACTIVE"))
    }
}

// ---------------------------------------------------------------------------
// Transactions
// ---------------------------------------------------------------------------

enum Outcome {
    Skipped(&'static str),
    Unparsed(String),
}

/// A transaction mapped to an entry.
struct Tx<'a> {
    investment: &'a Investment<'a>,
    kind: AssetKind,
    currency: Currency,
    id: String,
    date: Date,
    entry_type: EntryType,
    quantity: Option<Decimal>,
    unit_price: Option<Decimal>,
    gross_amount: Option<Decimal>,
    fees: Option<Decimal>,
    tax_withheld: Option<Decimal>,
    net_amount: Decimal,
    notes: Option<&'static str>,
}

fn read_transaction<'a>(
    item: &'a Value,
    investments: &'a [Investment<'a>],
    by_id: &BTreeMap<&str, usize>,
) -> Result<Tx<'a>, Outcome> {
    let unparsed = |reason: &str| Outcome::Unparsed(format!("{reason}."));
    let item = item.as_object().ok_or_else(|| {
        unparsed("Item da lista de movimentações do Open Finance não é um objeto")
    })?;
    let tx = item
        .get("transaction")
        .filter(|tx| tx.is_object())
        .ok_or_else(|| unparsed("Item sem o objeto `transaction` da movimentação"))?;
    let investment_id = item
        .get("investment_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| unparsed("Movimentação sem o investimento (`investment_id`)"))?;
    let investment = by_id
        .get(investment_id)
        .map(|&idx| &investments[idx])
        .ok_or_else(|| {
            unparsed("Movimentação de um investimento que não está na lista de investimentos do documento")
        })?;
    let kind = investment
        .kind
        .clone()
        .map_err(|reason| unparsed(&reason))?;

    let tx_type = text(tx, "type")
        .map(str::to_ascii_uppercase)
        .ok_or_else(|| unparsed("Movimentação do Open Finance sem o tipo (`type`)"))?;
    if !KNOWN_TYPES.contains(&tx_type.as_str()) {
        return Err(unparsed(&format!(
            "Tipo de movimentação do Open Finance não reconhecido: '{tx_type}'"
        )));
    }
    let Some(column) = Column::of(kind) else {
        return Err(unparsed(&format!(
            "Investimento da classe '{}' sem lançamento definido",
            kind.as_str()
        )));
    };
    if column == Column::Pension {
        return Err(Outcome::Skipped(PENSION_REASON));
    }

    read_mapped(tx, &tx_type, column, investment, kind).map_err(|reason| {
        Outcome::Unparsed(format!(
            "Movimentação '{tx_type}' do Open Finance não interpretada: {reason}."
        ))
    })
}

/// The entry of a transaction of a known type, in a column other than the pension.
fn read_mapped<'a>(
    tx: &Value,
    tx_type: &str,
    column: Column,
    investment: &'a Investment<'a>,
    kind: AssetKind,
) -> Result<Tx<'a>, String> {
    let quantity = abs_field(tx, "quantity")?.filter(|q| !q.is_zero());
    let entry_type = match (tx_type, column) {
        ("BUY", _) => EntryType::Buy,
        ("SELL", Column::Listed) => EntryType::Sell,
        ("SELL", _) => EntryType::Redemption,
        ("INTEREST", Column::FixedIncome) => EntryType::Interest,
        ("INTEREST", Column::Fund) => return Err(FUND_INTEREST_REASON.to_string()),
        ("INTEREST", _) => return Err(LISTED_INTEREST_REASON.to_string()),
        ("AMORTIZATION", _) => EntryType::Amortization,
        ("TAX", Column::Fund) if quantity.is_some() => EntryType::ComeCotas,
        ("TAX", _) => EntryType::TaxWithheld,
        ("TRANSFER", _) => match text(tx, "movementType")
            .map(str::to_ascii_uppercase)
            .as_deref()
        {
            Some("CREDIT") => EntryType::TransferIn,
            Some("DEBIT") => EntryType::TransferOut,
            _ => {
                return Err(
                    "transferência sem o sentido (`movementType` CREDIT ou DEBIT)".to_string(),
                );
            }
        },
        (other, _) => return Err(format!("tipo sem lançamento definido: '{other}'")),
    };

    let id = text(tx, "id")
        .ok_or_else(|| "campo `id` ausente".to_string())?
        .to_string();
    let date = text(tx, "date")
        .ok_or_else(|| "campo `date` ausente".to_string())
        .and_then(|raw| {
            raw.get(..10)
                .and_then(|d| d.parse::<Date>().ok())
                .ok_or_else(|| format!("data inválida em `date`: '{raw}'"))
        })?;
    let currency = investment.currency.clone()?;

    let price = abs_field(tx, "value")?;
    let amount = abs_field(tx, "amount")?;
    let net = abs_field(tx, "netAmount")?.filter(|n| !n.is_zero());
    let expenses = read_expenses(tx)?;

    let mut out = Tx {
        investment,
        kind,
        currency,
        id,
        date,
        entry_type,
        quantity: None,
        unit_price: None,
        gross_amount: None,
        fees: non_zero(expenses.fees),
        tax_withheld: non_zero(expenses.tax),
        net_amount: Decimal::ZERO,
        notes: None,
    };
    match entry_type {
        EntryType::Buy | EntryType::Sell | EntryType::Redemption => {
            let qty = quantity
                .ok_or_else(|| "quantidade (`quantity`) ausente ou igual a zero".to_string())?;
            let (unit_price, gross) = match price_and_gross(qty, price, amount)? {
                (Some(p), Some(g)) => (p, g),
                _ => return Err("sem preço (`value`) e sem valor (`amount`)".to_string()),
            };
            let computed = if entry_type == EntryType::Buy {
                gross
                    .checked_add(expenses.fees)
                    .and_then(|v| v.checked_add(expenses.tax))
            } else {
                gross
                    .checked_sub(expenses.fees)
                    .and_then(|v| v.checked_sub(expenses.tax))
            };
            out.quantity = Some(qty);
            out.unit_price = Some(unit_price);
            out.gross_amount = Some(gross);
            out.net_amount = net
                .or(computed)
                .ok_or_else(|| "valor líquido fora do alcance do decimal exato".to_string())?;
        }
        EntryType::Interest | EntryType::Amortization => {
            let gross = amount
                .filter(|a| !a.is_zero())
                .ok_or_else(|| "valor (`amount`) ausente ou igual a zero".to_string())?;
            let computed = gross
                .checked_sub(expenses.fees)
                .and_then(|v| v.checked_sub(expenses.tax));
            out.gross_amount = Some(gross);
            out.net_amount = net
                .or(computed)
                .ok_or_else(|| "valor líquido fora do alcance do decimal exato".to_string())?;
        }
        EntryType::TaxWithheld => {
            // The tax is the amount of the transaction; without it, what `expenses` withheld.
            let tax = amount
                .filter(|a| !a.is_zero())
                .or_else(|| non_zero(expenses.tax))
                .ok_or_else(|| "valor do imposto (`amount`) ausente ou igual a zero".to_string())?;
            out.fees = None;
            out.tax_withheld = None;
            out.net_amount = tax;
        }
        EntryType::ComeCotas => {
            // Quotas leave the position to pay the tax: no money moves.
            let qty = quantity.unwrap_or(Decimal::ZERO);
            let (unit_price, gross) = price_and_gross(qty, price, amount)?;
            out.quantity = quantity;
            out.unit_price = unit_price;
            out.gross_amount = gross;
            out.fees = None;
            out.tax_withheld = None;
        }
        EntryType::TransferIn | EntryType::TransferOut => {
            // The value is informative on a transfer, as in the Coinbase importers.
            let qty = quantity
                .ok_or_else(|| "quantidade (`quantity`) ausente ou igual a zero".to_string())?;
            let (unit_price, gross) = price_and_gross(qty, price, amount)?;
            out.quantity = Some(qty);
            out.unit_price = unit_price;
            out.gross_amount = gross;
            out.fees = None;
            out.tax_withheld = None;
            out.notes = Some(if entry_type == EntryType::TransferIn {
                TRANSFER_IN_NOTE
            } else {
                TRANSFER_OUT_NOTE
            });
        }
        other => return Err(format!("lançamento '{}' sem regra", other.as_str())),
    }
    Ok(out)
}

/// The unit price and the gross amount. When quantity times price does not give the amount
/// in cents, the amount prevails and the price is the amount divided by the quantity, as in
/// the B3 movement sheet (docs/integracoes/importacao.md, "o valor manda").
fn price_and_gross(
    qty: Decimal,
    price: Option<Decimal>,
    amount: Option<Decimal>,
) -> Result<(Option<Decimal>, Option<Decimal>), String> {
    let out_of_range = || "quantidade vezes preço fora do alcance do decimal exato".to_string();
    let from_amount = |amount: Decimal| {
        amount
            .checked_div(qty)
            .map(|p| round_half_to_even(p, 10).normalize())
            .ok_or_else(out_of_range)
    };
    Ok(match (price, amount) {
        (Some(p), Some(a)) if !qty.is_zero() => {
            let product = qty.checked_mul(p).ok_or_else(out_of_range)?;
            if round_output_2(product) == round_output_2(a) {
                (Some(p), Some(a))
            } else {
                (Some(from_amount(a)?), Some(a))
            }
        }
        (Some(p), None) if !qty.is_zero() => (
            Some(p),
            Some(round_output_2(qty.checked_mul(p).ok_or_else(out_of_range)?)),
        ),
        (None, Some(a)) if !qty.is_zero() => (Some(from_amount(a)?), Some(a)),
        (price, amount) => (price, amount),
    })
}

/// Costs and tax withheld of `expenses`, without sign.
#[derive(Default)]
struct Expenses {
    fees: Decimal,
    tax: Decimal,
}

fn read_expenses(tx: &Value) -> Result<Expenses, String> {
    let mut out = Expenses::default();
    let expenses = match tx.get("expenses") {
        None | Some(Value::Null) => return Ok(out),
        Some(value) if value.is_object() => value,
        Some(_) => return Err("despesas (`expenses`) não são um objeto".to_string()),
    };
    for field in expenses.as_object().into_iter().flat_map(Map::keys) {
        let path = format!("expenses.{field}");
        let Some(value) = decimal_field(expenses, field)
            .map_err(|err| number_error(&path, err))?
            .map(|v| v.abs())
        else {
            continue;
        };
        let sum = if COST_FIELDS.contains(&field.as_str()) {
            &mut out.fees
        } else if TAX_FIELDS.contains(&field.as_str()) {
            &mut out.tax
        } else if IGNORED_FIELDS.contains(&field.as_str()) || value.is_zero() {
            continue;
        } else {
            return Err(format!(
                "despesa desconhecida em `{path}`, com valor {value}"
            ));
        };
        *sum = sum
            .checked_add(value)
            .ok_or_else(|| "soma das despesas fora do alcance do decimal exato".to_string())?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Mapping
// ---------------------------------------------------------------------------

struct ImportState {
    account_id: Option<i64>,
    entries: Vec<ParsedEntry>,
    declared_positions: Vec<ParsedDeclaredPosition>,
    new_assets: Vec<ParsedNewAsset>,
    /// References of the assets the entries name.
    used_refs: BTreeSet<String>,
    seen_new_assets: BTreeSet<String>,
    unparsed_lines: Vec<UnparsedLine>,
    skipped_lines: Vec<SkippedLine>,
    period_start: Option<Date>,
    period_end: Option<Date>,
}

impl ImportState {
    fn new(account_id: Option<i64>) -> Self {
        Self {
            account_id,
            entries: Vec::new(),
            declared_positions: Vec::new(),
            new_assets: Vec::new(),
            used_refs: BTreeSet::new(),
            seen_new_assets: BTreeSet::new(),
            unparsed_lines: Vec::new(),
            skipped_lines: Vec::new(),
            period_start: None,
            period_end: None,
        }
    }

    fn unparsed(&mut self, line_no: i64, raw: &Value, reason: String) {
        self.unparsed_lines.push(UnparsedLine {
            line_no,
            raw: compact(raw),
            reason,
        });
    }

    fn skipped(&mut self, line_no: i64, raw: &Value, reason: &str) {
        self.skipped_lines.push(SkippedLine {
            line_no,
            raw: compact(raw),
            reason: reason.to_string(),
        });
    }

    /// The new asset of an investment the adapter did not resolve, once per reference.
    fn record_new_asset(
        &mut self,
        investment: &Investment<'_>,
        kind: AssetKind,
        currency: &Currency,
    ) {
        if investment.asset_id.is_some() {
            return;
        }
        let (asset_ref, ref_only) = investment.asset_ref(kind);
        if !self.seen_new_assets.insert(asset_ref.to_ascii_uppercase()) {
            return;
        }
        let (identifiers, terms) = new_asset_fields(investment.value, kind);
        self.new_assets.push(ParsedNewAsset {
            name: investment.name(&asset_ref),
            symbol: asset_ref,
            kind,
            currency: currency.clone(),
            kind_uncertain: text(investment.value, "type").is_some_and(kind_from_subtype),
            identifiers,
            terms,
            ref_only,
        });
    }

    fn push_entry(&mut self, line_no: i64, tx: &Tx<'_>) {
        let investment = tx.investment;
        let (asset_ref, _) = investment.asset_ref(tx.kind);
        self.record_new_asset(investment, tx.kind, &tx.currency);
        self.used_refs.insert(asset_ref.to_ascii_uppercase());
        update_period(&mut self.period_start, &mut self.period_end, tx.date);
        self.entries.push(ParsedEntry {
            line_no,
            source_ref: format!(
                "{PLUGGY_SOURCE_REF_PREFIX}{}",
                investment.id.unwrap_or_default()
            ),
            institution_name: None,
            account_id: self.account_id,
            date: tx.date,
            entry_type: tx.entry_type,
            asset_name_hint: Some(investment.name(&asset_ref)),
            asset_symbol: Some(asset_ref),
            asset_kind_hint: Some(tx.kind),
            asset_id: investment.asset_id,
            quantity: tx.quantity,
            unit_price: tx.unit_price,
            gross_amount: tx.gross_amount,
            fees: tx.fees,
            tax_withheld: tx.tax_withheld,
            net_amount: tx.net_amount,
            currency: tx.currency.clone(),
            fx_rate: None,
            counterpart_account_name: None,
            external_id: Some(tx.id.clone()),
            notes: tx.notes.map(str::to_string),
            link_group: None,
            event: None,
        });
    }

    /// The declared position of an active investment whose class is interpreted, except the
    /// pension, which has only a value (section 2.7).
    fn position(&mut self, investment: &Investment<'_>, reading_date: Date) {
        if !investment.is_active() {
            return;
        }
        let Ok(kind) = investment.kind else {
            return;
        };
        if matches!(Column::of(kind), None | Some(Column::Pension)) {
            return;
        }
        let line_no = investment.line_no;
        let unparsed = |state: &mut Self, reason: String| {
            state.unparsed(
                line_no,
                investment.value,
                format!("Investimento {line_no} da lista de investimentos: {reason}."),
            );
        };
        if investment.id.is_none() {
            return unparsed(self, "sem o identificador (`id`)".to_string());
        }
        let quantity = match decimal_field(investment.value, "quantity") {
            Ok(Some(q)) if q >= Decimal::ZERO => q,
            Ok(Some(_)) => return unparsed(self, "quantidade (`quantity`) negativa".to_string()),
            Ok(None) => return unparsed(self, "sem a quantidade (`quantity`)".to_string()),
            Err(err) => return unparsed(self, number_error("quantity", err)),
        };
        let currency = match &investment.currency {
            Ok(currency) => currency.clone(),
            Err(reason) => return unparsed(self, reason.clone()),
        };
        let (asset_ref, _) = investment.asset_ref(kind);
        // A zero position of an investment that neither the catalog nor an entry of the
        // batch knows adds nothing but a new asset.
        if quantity.is_zero()
            && investment.asset_id.is_none()
            && !self.used_refs.contains(&asset_ref.to_ascii_uppercase())
        {
            return;
        }
        self.record_new_asset(investment, kind, &currency);
        self.declared_positions.push(ParsedDeclaredPosition {
            line_no,
            institution_name: None,
            account_id: self.account_id,
            asset_symbol: asset_ref,
            asset_kind_hint: Some(kind),
            asset_id: investment.asset_id,
            date: reading_date,
            quantity,
        });
    }
}

// ---------------------------------------------------------------------------
// Field helpers
// ---------------------------------------------------------------------------

fn compact(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn text<'a>(obj: &'a Value, field: &str) -> Option<&'a str> {
    obj.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// A decimal field without its sign: the API's sign is not documented, and the type of the
/// entry says the direction.
fn abs_field(obj: &Value, field: &str) -> Result<Option<Decimal>, String> {
    decimal_field(obj, field)
        .map(|v| v.map(|d| d.abs()))
        .map_err(|err| number_error(field, err))
}

fn number_error(field: &str, err: NumberTextError) -> String {
    format!(
        "campo `{field}` ilegível ({}): {}",
        err.as_str(),
        err.description()
    )
}

fn non_zero(value: Decimal) -> Option<Decimal> {
    (!value.is_zero()).then_some(value)
}
