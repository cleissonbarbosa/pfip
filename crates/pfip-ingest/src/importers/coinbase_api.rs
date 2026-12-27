//! Deterministic importer for the document the Coinbase connection writes: the accounts
//! and transactions of the Coinbase App v2 API, kept as they came
//! (docs/roadmap/especificacoes/fase-8-conexoes-automaticas.md, section 2.10).
//!
//! It makes no network call and follows the rules of the Coinbase CSV importer, so that the
//! same operation read from either source yields the same entry.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::Offset;
use pfip_domain::{Currency, EntryType};
use rust_decimal::Decimal;
use serde_json::{Map, Value};

use crate::error::IngestError;
use crate::importers::{
    COINBASE_INSTITUTION, COINBASE_RECEIVE_NOTE, COINBASE_SEND_NOTE, coinbase_unit_price,
    infer_crypto_asset_kind, record_new_asset, resolve_coinbase_account, update_period,
};
use crate::types::{
    Importer, IngestInput, ParsedDeclaredPosition, ParsedEntry, ParsedImport, ParsedNewAsset,
    SkippedLine, UnparsedLine,
};

/// Value of the `format` field of the document this importer reads.
pub const COINBASE_API_FORMAT: &str = "pfip.coinbase_api.v1";

const STAKING_REASON: &str =
    "Movimentação entre a conta e o staking dentro da Coinbase, que não muda a posição da conta";
const NOT_COMPLETED_REASON: &str =
    "Transação da Coinbase ainda não concluída; ela entra quando a Coinbase a concluir";
const ENDED_REASON: &str =
    "Transação da Coinbase cancelada, com falha ou expirada, que não muda a posição";
const FIAT_SIDE_REASON: &str = "Lado em moeda fiduciária de uma compra ou venda: o lançamento vem da transação na conta do criptoativo";

/// Deterministic importer for the `pfip.coinbase_api.v1` document written by the
/// `coinbase_sync` routine.
///
/// Maps each completed transaction to entries with the rules of the Coinbase CSV
/// (`buy`, `sell`, `advanced_trade_fill`, paired `trade` legs as linked `sell` + `buy`
/// valued by Q-56, `earn_payout`, `interest`, `incentives_rewards_payout`, `send`, `receive`, `fiat_deposit`, `fiat_withdrawal`), and
/// the balance of each crypto account to a declared position on the reading date.
#[derive(Debug, Default, Clone, Copy)]
pub struct CoinbaseApiImporter;

impl Importer for CoinbaseApiImporter {
    fn name(&self) -> &'static str {
        "coinbase_api"
    }

    fn recognize(&self, input: &IngestInput) -> bool {
        read_document(&input.content)
            .is_ok_and(|doc| doc.get("format").and_then(Value::as_str) == Some(COINBASE_API_FORMAT))
    }

    fn parse(
        &self,
        input: &IngestInput,
        institution_to_account: &BTreeMap<String, i64>,
        default_account_id: Option<i64>,
    ) -> Result<ParsedImport, IngestError> {
        let doc = read_document(&input.content)?;
        check_format(&doc)?;
        let read_date = read_at_date(&doc)?;
        let accounts = required_array(&doc, "accounts")?;
        let transactions = required_array(&doc, "transactions")?;

        let mut unmapped_institutions = Vec::new();
        let account_id = resolve_coinbase_account(
            institution_to_account,
            default_account_id,
            &mut unmapped_institutions,
        );
        let mut state = ImportState::new(account_id);

        let balances = read_accounts(accounts, &mut state);
        let declared_positions = balances
            .declared
            .into_iter()
            .map(|balance| ParsedDeclaredPosition {
                line_no: balance.line_no,
                institution_name: Some(COINBASE_INSTITUTION.to_string()),
                account_id,
                asset_kind_hint: Some(infer_crypto_asset_kind(&balance.code)),
                asset_symbol: balance.code,
                asset_id: None,
                date: read_date,
                quantity: balance.quantity,
            })
            .collect();

        let items: Vec<Item<'_>> = transactions
            .iter()
            .enumerate()
            .map(|(idx, value)| read_transaction(idx as i64 + 1, value))
            .collect();

        // Legs of each trade, by the trade identifier, in document order.
        let mut legs_by_trade: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (idx, item) in items.iter().enumerate() {
            if let Item::Tx(tx) = item
                && let Some(trade_id) = tx.trade_id
            {
                legs_by_trade.entry(trade_id).or_default().push(idx);
            }
        }

        for (idx, item) in items.iter().enumerate() {
            match item {
                Item::Unparsed {
                    line_no,
                    raw,
                    reason,
                } => state.unparsed(*line_no, raw, reason.clone()),
                Item::Skipped {
                    line_no,
                    raw,
                    reason,
                } => state.skipped(*line_no, raw, reason),
                Item::Tx(tx) => match tx.trade_id {
                    // The whole trade is handled at its first leg.
                    Some(trade_id) => {
                        let legs = &legs_by_trade[trade_id];
                        if legs.first() == Some(&idx) {
                            let legs: Vec<&Tx<'_>> = legs
                                .iter()
                                .filter_map(|&leg| match &items[leg] {
                                    Item::Tx(leg_tx) => Some(leg_tx),
                                    _ => None,
                                })
                                .collect();
                            state.trade(trade_id, &legs, &balances.fiat_accounts);
                        }
                    }
                    None => state.transaction(tx, &balances.fiat_accounts),
                },
            }
        }

        Ok(ParsedImport {
            importer: self.name().to_string(),
            period_start: state.period_start,
            period_end: state.period_end,
            entries: state.entries,
            declared_positions,
            new_assets: state.new_assets,
            unparsed_lines: state.unparsed_lines,
            unmapped_institutions,
            skipped_lines: state.skipped_lines,
        })
    }
}

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

fn read_document(content: &[u8]) -> Result<Map<String, Value>, IngestError> {
    let text = std::str::from_utf8(content).map_err(|_| {
        IngestError::CorruptFile(
            "O documento da conexão com a Coinbase não está em UTF-8 válido.".to_string(),
        )
    })?;
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(IngestError::CorruptFile(
            "O documento da conexão com a Coinbase não é um objeto JSON.".to_string(),
        )),
        Err(err) => Err(IngestError::CorruptFile(format!(
            "O documento da conexão com a Coinbase não é um JSON válido: {err}."
        ))),
    }
}

fn check_format(doc: &Map<String, Value>) -> Result<(), IngestError> {
    match doc.get("format").and_then(Value::as_str) {
        Some(COINBASE_API_FORMAT) => Ok(()),
        found => Err(IngestError::UnsupportedFormat(format!(
            "formato desconhecido do documento da conexão com a Coinbase: '{}'. O importador `coinbase_api` lê só o formato '{COINBASE_API_FORMAT}'.",
            found.unwrap_or("(ausente)")
        ))),
    }
}

fn read_at_date(doc: &Map<String, Value>) -> Result<Date, IngestError> {
    let raw = doc.get("read_at").and_then(Value::as_str).ok_or_else(|| {
        IngestError::ParseFailed(
            "O documento da conexão com a Coinbase não traz a data da leitura (`read_at`)."
                .to_string(),
        )
    })?;
    utc_date(raw).map_err(|reason| {
        IngestError::ParseFailed(format!(
            "Data da leitura (`read_at`) inválida no documento da Coinbase: {reason}."
        ))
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
                "O documento da conexão com a Coinbase não traz a lista `{field}`."
            ))
        })
}

/// The UTC calendar date of an RFC 3339 timestamp. A timestamp with an offset is moved to
/// UTC first; one in UTC keeps its date part, the rule of the Coinbase CSV.
fn utc_date(raw: &str) -> Result<Date, String> {
    raw.trim()
        .parse::<Timestamp>()
        .map(|ts| Offset::UTC.to_datetime(ts).date())
        .map_err(|_| format!("'{raw}' não é uma data e hora RFC 3339"))
}

// ---------------------------------------------------------------------------
// Accounts
// ---------------------------------------------------------------------------

/// Balance of one Coinbase currency, summed over the Coinbase accounts that hold it
/// (a `wallet` and a `vault` of the same currency are one position).
struct DeclaredBalance {
    line_no: i64,
    code: String,
    quantity: Decimal,
}

#[derive(Default)]
struct AccountBalances {
    declared: Vec<DeclaredBalance>,
    /// Identifiers of the Coinbase accounts that hold fiat money.
    fiat_accounts: BTreeSet<String>,
}

/// Reads `accounts`: a declared position per crypto currency, and the set of fiat
/// accounts. A fiat balance is cash, which the platform declares as a value and never
/// derives from entries (docs/dominio/modelo.md, "Saldo em conta"), so it is not a
/// declared position. A `dex_wallet` is a self-custody wallet that `wallet_sync` reads.
fn read_accounts(accounts: &[Value], state: &mut ImportState) -> AccountBalances {
    let mut out = AccountBalances::default();
    let mut index_by_code: BTreeMap<String, usize> = BTreeMap::new();

    for (idx, value) in accounts.iter().enumerate() {
        let line_no = idx as i64 + 1;
        match read_account(value) {
            Ok(AccountKind::Crypto { code, quantity }) => match index_by_code.get(&code) {
                Some(&pos) => out.declared[pos].quantity += quantity,
                None => {
                    index_by_code.insert(code.clone(), out.declared.len());
                    out.declared.push(DeclaredBalance {
                        line_no,
                        code,
                        quantity,
                    });
                }
            },
            Ok(AccountKind::Fiat { id }) => {
                if let Some(id) = id {
                    out.fiat_accounts.insert(id.to_string());
                }
            }
            Ok(AccountKind::SelfCustody) => {}
            Err(reason) => state.unparsed(
                line_no,
                &compact(value),
                format!("Conta {line_no} da lista de contas da Coinbase: {reason}."),
            ),
        }
    }
    out
}

enum AccountKind<'a> {
    Crypto { code: String, quantity: Decimal },
    Fiat { id: Option<&'a str> },
    SelfCustody,
}

fn read_account(value: &Value) -> Result<AccountKind<'_>, String> {
    let account = value
        .as_object()
        .ok_or_else(|| "o item não é um objeto".to_string())?;
    let kind = required_str(account, "type")?;
    let (code, currency_kind) = account_currency(account)?;
    if kind == "fiat" || currency_kind == Some("fiat") {
        return Ok(AccountKind::Fiat {
            id: account.get("id").and_then(Value::as_str),
        });
    }
    match kind {
        "wallet" | "vault" => {}
        "dex_wallet" => return Ok(AccountKind::SelfCustody),
        other => return Err(format!("tipo de conta desconhecido: '{other}'")),
    }
    let balance = account
        .get("balance")
        .and_then(Value::as_object)
        .ok_or_else(|| "saldo (`balance`) ausente".to_string())?;
    let quantity = decimal_field(balance, "amount")?
        .ok_or_else(|| "saldo (`balance.amount`) ausente".to_string())?;
    if let Some(balance_code) = balance.get("currency").and_then(Value::as_str)
        && !balance_code.trim().eq_ignore_ascii_case(&code)
    {
        return Err(format!(
            "o saldo está em '{balance_code}', e a conta é de '{code}'"
        ));
    }
    if quantity < Decimal::ZERO {
        return Err(format!("saldo negativo: {quantity}"));
    }
    Ok(AccountKind::Crypto { code, quantity })
}

/// Currency code (uppercase) and currency type of a Coinbase account. `currency` is an
/// object with `code` (and `type`) in the current API; a bare code is also accepted.
fn account_currency(account: &Map<String, Value>) -> Result<(String, Option<&str>), String> {
    let (code, kind) = match account.get("currency") {
        Some(Value::Object(currency)) => (
            currency.get("code").and_then(Value::as_str),
            currency.get("type").and_then(Value::as_str),
        ),
        Some(Value::String(code)) => (Some(code.as_str()), None),
        _ => (None, None),
    };
    let code = code
        .map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| !c.is_empty())
        .ok_or_else(|| "moeda da conta (`currency.code`) ausente".to_string())?;
    Ok((code, kind))
}

// ---------------------------------------------------------------------------
// Transactions
// ---------------------------------------------------------------------------

/// A completed transaction whose fields the mapping uses.
struct Tx<'a> {
    line_no: i64,
    raw: String,
    id: &'a str,
    tx_type: &'a str,
    account_id: Option<&'a str>,
    date: Date,
    /// Asset code of `amount`, uppercase.
    asset: String,
    /// Signed quantity: negative leaves the Coinbase account.
    amount: Decimal,
    native: Option<Native>,
    /// `trade.id`, only on `trade` transactions.
    trade_id: Option<&'a str>,
}

/// `native_amount`: signed value in the user's native currency.
struct Native {
    amount: Decimal,
    currency: Currency,
}

enum Item<'a> {
    Tx(Tx<'a>),
    Unparsed {
        line_no: i64,
        raw: String,
        reason: String,
    },
    Skipped {
        line_no: i64,
        raw: String,
        reason: &'static str,
    },
}

/// Types with an entry, or a deliberate skip, in the mapping of section 2.10.
const KNOWN_TYPES: &[&str] = &[
    "buy",
    "sell",
    "advanced_trade_fill",
    "trade",
    "earn_payout",
    "interest",
    "incentives_rewards_payout",
    "send",
    "receive",
    "fiat_deposit",
    "fiat_withdrawal",
];

fn read_transaction(line_no: i64, value: &Value) -> Item<'_> {
    let raw = compact(value);
    match classify_transaction(line_no, &raw, value) {
        Ok(tx) => Item::Tx(tx),
        Err(Outcome::Skipped(reason)) => Item::Skipped {
            line_no,
            raw,
            reason,
        },
        Err(Outcome::Unparsed(reason)) => Item::Unparsed {
            line_no,
            raw,
            reason,
        },
    }
}

/// A completed transaction of a known type, or why it has no entry.
fn classify_transaction<'a>(line_no: i64, raw: &str, value: &'a Value) -> Result<Tx<'a>, Outcome> {
    let item = value.as_object().ok_or_else(|| {
        Outcome::Unparsed("Item da lista de transações da Coinbase não é um objeto.".to_string())
    })?;
    let tx = item
        .get("transaction")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            Outcome::Unparsed("Item sem o objeto `transaction` da Coinbase.".to_string())
        })?;
    let status = required_str(tx, "status")
        .map_err(|reason| Outcome::Unparsed(format!("Transação da Coinbase com {reason}.")))?;
    match status {
        "completed" => {}
        "canceled" | "failed" | "expired" => return Err(Outcome::Skipped(ENDED_REASON)),
        _ => return Err(Outcome::Skipped(NOT_COMPLETED_REASON)),
    }
    let tx_type = required_str(tx, "type")
        .map_err(|reason| Outcome::Unparsed(format!("Transação da Coinbase com {reason}.")))?;
    if matches!(tx_type, "staking_transfer" | "unstaking_transfer") {
        return Err(Outcome::Skipped(STAKING_REASON));
    }
    if !KNOWN_TYPES.contains(&tx_type) {
        return Err(Outcome::Unparsed(format!(
            "Tipo de transação da Coinbase não reconhecido: '{tx_type}'."
        )));
    }
    read_completed(line_no, raw, item, tx, tx_type).map_err(|reason| {
        Outcome::Unparsed(format!(
            "Transação '{tx_type}' da Coinbase não interpretada: {reason}."
        ))
    })
}

fn read_completed<'a>(
    line_no: i64,
    raw: &str,
    item: &'a Map<String, Value>,
    tx: &'a Map<String, Value>,
    tx_type: &'a str,
) -> Result<Tx<'a>, String> {
    let id = required_str(tx, "id")?;
    let date = utc_date(required_str(tx, "created_at")?)?;

    let amount_obj = tx
        .get("amount")
        .and_then(Value::as_object)
        .ok_or_else(|| "quantidade (`amount`) ausente".to_string())?;
    let amount = decimal_field(amount_obj, "amount")?
        .ok_or_else(|| "quantidade (`amount.amount`) ausente".to_string())?;
    if amount.is_zero() {
        return Err("quantidade igual a zero".to_string());
    }
    let asset = required_str(amount_obj, "currency")
        .map_err(|_| "moeda da quantidade (`amount.currency`) ausente".to_string())?
        .trim()
        .to_ascii_uppercase();

    let native = match tx.get("native_amount") {
        None | Some(Value::Null) => None,
        Some(Value::Object(native)) => {
            let value = decimal_field(native, "amount")?
                .ok_or_else(|| "valor (`native_amount.amount`) ausente".to_string())?;
            let code = required_str(native, "currency")
                .map_err(|_| "moeda do valor (`native_amount.currency`) ausente".to_string())?;
            let currency = Currency::new(code.trim().to_ascii_uppercase())
                .map_err(|_| format!("moeda do valor inválida: '{code}'"))?;
            Some(Native {
                amount: value,
                currency,
            })
        }
        Some(_) => return Err("valor (`native_amount`) não é um objeto".to_string()),
    };

    let trade_id = if tx_type == "trade" {
        let trade_id = tx
            .get("trade")
            .and_then(Value::as_object)
            .and_then(|trade| trade.get("id"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "troca sem o identificador da troca (`trade.id`)".to_string())?;
        Some(trade_id)
    } else {
        None
    };

    Ok(Tx {
        line_no,
        raw: raw.to_string(),
        id,
        tx_type,
        account_id: item.get("account_id").and_then(Value::as_str),
        date,
        asset,
        amount,
        native,
        trade_id,
    })
}

impl Tx<'_> {
    /// Whether this transaction moves fiat money: it sits in a fiat Coinbase account, or
    /// its quantity is in the native currency itself.
    fn is_fiat(&self, fiat_accounts: &BTreeSet<String>) -> bool {
        self.account_id.is_some_and(|id| fiat_accounts.contains(id))
            || self
                .native
                .as_ref()
                .is_some_and(|n| n.currency.as_str() == self.asset)
    }

    fn quantity(&self) -> Decimal {
        self.amount.abs()
    }

    /// Absolute `native_amount`, or the reason it is missing.
    fn value(&self) -> Result<(Decimal, Currency), String> {
        self.native
            .as_ref()
            .map(|n| (n.amount.abs(), n.currency.clone()))
            .ok_or_else(|| {
                format!(
                    "Transação '{}' da Coinbase sem o valor em moeda (`native_amount`).",
                    self.tx_type
                )
            })
    }
}

// ---------------------------------------------------------------------------
// Mapping
// ---------------------------------------------------------------------------

struct ImportState {
    account_id: Option<i64>,
    entries: Vec<ParsedEntry>,
    new_assets: Vec<ParsedNewAsset>,
    seen_assets: BTreeSet<String>,
    unparsed_lines: Vec<UnparsedLine>,
    skipped_lines: Vec<SkippedLine>,
    period_start: Option<Date>,
    period_end: Option<Date>,
}

/// Fields of an entry that differ between the mapping rows.
struct EntryFields {
    line_no: i64,
    source_ref: String,
    date: Date,
    entry_type: EntryType,
    asset: Option<String>,
    quantity: Option<Decimal>,
    unit_price: Option<Decimal>,
    gross_amount: Option<Decimal>,
    net_amount: Decimal,
    currency: Currency,
    external_id: String,
    notes: Option<&'static str>,
    link_group: Option<String>,
}

impl ImportState {
    fn new(account_id: Option<i64>) -> Self {
        Self {
            account_id,
            entries: Vec::new(),
            new_assets: Vec::new(),
            seen_assets: BTreeSet::new(),
            unparsed_lines: Vec::new(),
            skipped_lines: Vec::new(),
            period_start: None,
            period_end: None,
        }
    }

    fn unparsed(&mut self, line_no: i64, raw: &str, reason: String) {
        self.unparsed_lines.push(UnparsedLine {
            line_no,
            raw: raw.to_string(),
            reason,
        });
    }

    fn skipped(&mut self, line_no: i64, raw: &str, reason: &str) {
        self.skipped_lines.push(SkippedLine {
            line_no,
            raw: raw.to_string(),
            reason: reason.to_string(),
        });
    }

    fn push(&mut self, fields: EntryFields) {
        let asset_kind_hint = fields.asset.as_deref().map(|symbol| {
            let kind = infer_crypto_asset_kind(symbol);
            record_new_asset(
                &mut self.seen_assets,
                &mut self.new_assets,
                symbol,
                symbol,
                (kind, false),
                fields.currency.clone(),
            );
            kind
        });
        update_period(&mut self.period_start, &mut self.period_end, fields.date);
        self.entries.push(ParsedEntry {
            line_no: fields.line_no,
            source_ref: fields.source_ref,
            institution_name: Some(COINBASE_INSTITUTION.to_string()),
            account_id: self.account_id,
            date: fields.date,
            entry_type: fields.entry_type,
            asset_symbol: fields.asset,
            asset_kind_hint,
            asset_name_hint: None,
            asset_id: None,
            quantity: fields.quantity,
            unit_price: fields.unit_price,
            gross_amount: fields.gross_amount,
            // The API transaction does not separate the fee from the value.
            fees: None,
            tax_withheld: None,
            net_amount: fields.net_amount,
            currency: fields.currency,
            fx_rate: None,
            counterpart_account_name: None,
            external_id: Some(fields.external_id),
            notes: fields.notes.map(str::to_string),
            link_group: fields.link_group,
            event: None,
        });
    }

    /// Every transaction but a `trade` leg.
    fn transaction(&mut self, tx: &Tx<'_>, fiat_accounts: &BTreeSet<String>) {
        if let Err(reason) = self.map_transaction(tx, fiat_accounts) {
            match reason {
                Outcome::Skipped(reason) => self.skipped(tx.line_no, &tx.raw, reason),
                Outcome::Unparsed(reason) => self.unparsed(tx.line_no, &tx.raw, reason),
            }
        }
    }

    fn map_transaction(
        &mut self,
        tx: &Tx<'_>,
        fiat_accounts: &BTreeSet<String>,
    ) -> Result<(), Outcome> {
        let is_fiat = tx.is_fiat(fiat_accounts);
        let source_ref = format!("transação {}", tx.line_no);
        match tx.tx_type {
            "buy" | "sell" | "advanced_trade_fill" => {
                if is_fiat {
                    return Err(Outcome::Skipped(FIAT_SIDE_REASON));
                }
                let entry_type = match tx.tx_type {
                    "buy" => EntryType::Buy,
                    "sell" => EntryType::Sell,
                    _ if tx.amount > Decimal::ZERO => EntryType::Buy,
                    _ => EntryType::Sell,
                };
                let (value, currency) = tx.value().map_err(Outcome::Unparsed)?;
                let quantity = tx.quantity();
                self.push(EntryFields {
                    line_no: tx.line_no,
                    source_ref,
                    date: tx.date,
                    entry_type,
                    asset: Some(tx.asset.clone()),
                    quantity: Some(quantity),
                    unit_price: Some(coinbase_unit_price(value, quantity)),
                    gross_amount: Some(value),
                    net_amount: value,
                    currency,
                    external_id: tx.id.to_string(),
                    notes: None,
                    link_group: None,
                });
            }
            // A crypto asset credited to the account: a reward (section 2.16).
            "earn_payout" | "interest" | "incentives_rewards_payout" => {
                if is_fiat {
                    return Err(fiat_without_entry(tx));
                }
                let (value, currency) = tx.value().map_err(Outcome::Unparsed)?;
                let quantity = tx.quantity();
                self.push(EntryFields {
                    line_no: tx.line_no,
                    source_ref,
                    date: tx.date,
                    entry_type: EntryType::Reward,
                    asset: Some(tx.asset.clone()),
                    quantity: Some(quantity),
                    unit_price: Some(coinbase_unit_price(value, quantity)),
                    gross_amount: Some(value),
                    net_amount: Decimal::ZERO,
                    currency,
                    external_id: tx.id.to_string(),
                    notes: None,
                    link_group: None,
                });
            }
            "send" | "receive" => {
                if is_fiat {
                    return Err(fiat_without_entry(tx));
                }
                let (entry_type, note) = if tx.tx_type == "send" && tx.amount < Decimal::ZERO {
                    (EntryType::TransferOut, COINBASE_SEND_NOTE)
                } else {
                    (EntryType::TransferIn, COINBASE_RECEIVE_NOTE)
                };
                // The value is informative on a transfer, as the CSV `Subtotal`.
                let (value, currency) = tx.value().map_err(Outcome::Unparsed)?;
                let quantity = tx.quantity();
                self.push(EntryFields {
                    line_no: tx.line_no,
                    source_ref,
                    date: tx.date,
                    entry_type,
                    asset: Some(tx.asset.clone()),
                    quantity: Some(quantity),
                    unit_price: Some(coinbase_unit_price(value, quantity)),
                    gross_amount: Some(value),
                    net_amount: Decimal::ZERO,
                    currency,
                    external_id: tx.id.to_string(),
                    notes: Some(note),
                    link_group: None,
                });
            }
            "fiat_deposit" | "fiat_withdrawal" => {
                let (value, currency) = tx.value().map_err(Outcome::Unparsed)?;
                if value.is_zero() {
                    return Err(Outcome::Unparsed(format!(
                        "Transação '{}' da Coinbase com valor igual a zero.",
                        tx.tx_type
                    )));
                }
                self.push(EntryFields {
                    line_no: tx.line_no,
                    source_ref,
                    date: tx.date,
                    entry_type: if tx.tx_type == "fiat_deposit" {
                        EntryType::Deposit
                    } else {
                        EntryType::Withdrawal
                    },
                    asset: None,
                    quantity: None,
                    unit_price: None,
                    gross_amount: None,
                    net_amount: value,
                    currency,
                    external_id: tx.id.to_string(),
                    notes: None,
                    link_group: None,
                });
            }
            other => {
                return Err(Outcome::Unparsed(format!(
                    "Tipo de transação da Coinbase não reconhecido: '{other}'."
                )));
            }
        }
        Ok(())
    }

    /// The legs of one `trade`: a negative leg in one Coinbase account and a positive leg
    /// in another become a linked `sell` + `buy`, as the CSV `Convert` (Q-56): the market
    /// value is the `native_amount` of the leg that leaves, for both entries.
    fn trade(&mut self, trade_id: &str, legs: &[&Tx<'_>], fiat_accounts: &BTreeSet<String>) {
        match pair_trade_legs(legs, fiat_accounts) {
            Ok((sell, buy, value, currency)) => {
                let date = sell.date;
                let group = format!("coinbase_trade_{trade_id}");
                let sell_qty = sell.quantity();
                let buy_qty = buy.quantity();
                self.push(EntryFields {
                    line_no: sell.line_no,
                    source_ref: format!("transação {} (venda da troca)", sell.line_no),
                    date,
                    entry_type: EntryType::Sell,
                    asset: Some(sell.asset.clone()),
                    quantity: Some(sell_qty),
                    unit_price: Some(coinbase_unit_price(value, sell_qty)),
                    gross_amount: Some(value),
                    net_amount: value,
                    currency: currency.clone(),
                    external_id: format!("{}:sell", sell.id),
                    notes: None,
                    link_group: Some(group.clone()),
                });
                self.push(EntryFields {
                    line_no: buy.line_no,
                    source_ref: format!("transação {} (compra da troca)", buy.line_no),
                    date,
                    entry_type: EntryType::Buy,
                    asset: Some(buy.asset.clone()),
                    quantity: Some(buy_qty),
                    unit_price: Some(coinbase_unit_price(value, buy_qty)),
                    gross_amount: Some(value),
                    net_amount: value,
                    currency,
                    external_id: format!("{}:buy", buy.id),
                    notes: None,
                    link_group: Some(group),
                });
            }
            Err(reason) => {
                for leg in legs {
                    self.unparsed(leg.line_no, &leg.raw, reason.clone());
                }
            }
        }
    }
}

enum Outcome {
    Skipped(&'static str),
    Unparsed(String),
}

fn fiat_without_entry(tx: &Tx<'_>) -> Outcome {
    Outcome::Unparsed(format!(
        "Transação '{}' da Coinbase em moeda fiduciária ({}), sem lançamento definido.",
        tx.tx_type, tx.asset
    ))
}

/// The leaving leg, the arriving leg, and the market value of the trade.
fn pair_trade_legs<'t, 'a>(
    legs: &[&'t Tx<'a>],
    fiat_accounts: &BTreeSet<String>,
) -> Result<(&'t Tx<'a>, &'t Tx<'a>, Decimal, Currency), String> {
    let trade_id = legs.first().and_then(|leg| leg.trade_id).unwrap_or("");
    let [first, second] = legs else {
        return Err(if legs.len() < 2 {
            format!(
                "Perna de troca da Coinbase sem a outra perna no documento (troca '{trade_id}')."
            )
        } else {
            format!(
                "Troca da Coinbase com {} pernas no documento, e não duas (troca '{trade_id}').",
                legs.len()
            )
        });
    };
    let (sell, buy) = match (first.amount < Decimal::ZERO, second.amount < Decimal::ZERO) {
        (true, false) => (*first, *second),
        (false, true) => (*second, *first),
        _ => {
            return Err(format!(
                "Troca da Coinbase sem uma perna que sai e outra que entra (troca '{trade_id}')."
            ));
        }
    };
    if let Some(fiat) = [sell, buy]
        .into_iter()
        .find(|leg| leg.is_fiat(fiat_accounts))
    {
        return Err(format!(
            "Troca da Coinbase com moeda fiduciária ({}), sem lançamento definido (troca '{trade_id}').",
            fiat.asset
        ));
    }
    [sell, buy]
        .into_iter()
        .filter_map(|leg| leg.native.as_ref())
        .map(|n| (n.amount.abs(), n.currency.clone()))
        .find(|(value, _)| *value > Decimal::ZERO)
        .map(|(value, currency)| (sell, buy, value, currency))
        .ok_or_else(|| {
            format!(
                "Troca da Coinbase sem valor em moeda (`native_amount`) para o valor de mercado (troca '{trade_id}')."
            )
        })
}

// ---------------------------------------------------------------------------
// Field helpers
// ---------------------------------------------------------------------------

fn compact(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn required_str<'a>(obj: &'a Map<String, Value>, field: &str) -> Result<&'a str, String> {
    obj.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("campo `{field}` ausente"))
}

/// A decimal written as text, as the API writes every amount. A JSON number is refused:
/// it may have passed through floating point.
fn decimal_field(obj: &Map<String, Value>, field: &str) -> Result<Option<Decimal>, String> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Decimal::from_str_exact(text.trim())
            .map(Some)
            .map_err(|_| format!("valor inválido em `{field}`: '{text}'")),
        Some(other) => Err(format!("valor de `{field}` não está em texto: {other}")),
    }
}
