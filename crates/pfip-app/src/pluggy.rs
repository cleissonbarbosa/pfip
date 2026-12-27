//! Open Finance through the Meu Pluggy (`fase-9-open-finance.md`, ADR 0019): the pure rules
//! shared by `account_upsert`, the `pluggy_sync` routine, the tools and the `pluggy_api`
//! importer of `pfip-ingest`.
//!
//! - `external_refs.pluggy` of an account (section 2.2);
//! - the exact decimal of a number kept as text by the client (section 2.3);
//! - what the routine reads of an item, by its status (section 2.3);
//! - the dates of a reading and where the reading starts (sections 2.3 and 2.4);
//! - the asset kind of an investment and the asset it is (section 2.5);
//! - the `pfip.pluggy_api.v1` document (section 2.5);
//! - the investments without asset and the institution's data of an asset (section 2.12).
//!
//! Nothing here reaches the network or the store. `Debug` never shows an item id.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use jiff::civil::Date;
use jiff::tz::{TimeZone, offset};
use jiff::{Span, Timestamp};
use pfip_domain::{
    Account, AccountStatus, Asset, AssetKind, AssetStatus, NumberTextError, TrackingMode,
    decimal_from_number_text,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::audit::InvestmentMapChange;
use crate::error::AppError;
use crate::ports::{StoreRead, StoreWrite};
use crate::text::normalize_pt_text;

/// Routine that reads the institutions connected in the Meu Pluggy.
pub const PLUGGY_SYNC: &str = "pluggy_sync";
/// Importer of the documents of `pluggy_sync`.
pub const PLUGGY_API_IMPORTER: &str = "pluggy_api";
/// `format` of the document of `pluggy_sync`.
pub const PLUGGY_API_FORMAT: &str = "pfip.pluggy_api.v1";
/// `wallet_reading.network` of the positions read from an institution.
pub const PLUGGY_NETWORK: &str = "pluggy";
/// Names of the two secrets of the credential, kept only by `pfip connect pluggy`.
pub const PLUGGY_CLIENT_ID_SECRET: &str = "pluggy_client_id";
pub const PLUGGY_CLIENT_SECRET_SECRET: &str = "pluggy_client_secret";
/// Setting with the São Paulo date of the last registration of the credential.
pub const PLUGGY_SECRET_REGISTERED_SETTING: &str = "pluggy_secret_registered_on";
/// Setting with the result of the last payment check, for `connection_list`.
pub const PLUGGY_PAYMENT_CHECK_SETTING: &str = "pluggy_payment_check";
/// Setting with the asset chosen for each investment id when a batch was committed.
pub const PLUGGY_INVESTMENT_MAP_SETTING: &str = "import.pluggy_investment_map";
/// Prefix of the investment keys the routine merges into the importer's institution map:
/// `pluggy_investment:<investment id>` → asset id. No institution name has this form.
pub const PLUGGY_INVESTMENT_MAP_PREFIX: &str = "pluggy_investment:";
/// Prefix of `source_ref` of the entries of the importer: `pluggy_investment:<id>`. The
/// commit reads it to remember the asset of each investment.
pub const PLUGGY_SOURCE_REF_PREFIX: &str = "pluggy_investment:";

pub const DEFAULT_STALE_DAYS: i64 = 3;
pub const DEFAULT_CONSENT_WARNING_DAYS: i64 = 30;

const FIELD: &str = "external_refs.pluggy";

fn sao_paulo() -> TimeZone {
    TimeZone::get("America/Sao_Paulo").unwrap_or_else(|_| TimeZone::fixed(offset(-3)))
}

/// The São Paulo date of an instant.
pub fn sao_paulo_date(ts: Timestamp) -> Date {
    sao_paulo().to_datetime(ts).date()
}

/// The São Paulo date of an RFC 3339 instant, or of a bare `AAAA-MM-DD`.
pub fn sao_paulo_date_of(raw: &str) -> Option<Date> {
    let raw = raw.trim();
    if let Ok(ts) = raw.parse::<Timestamp>() {
        return Some(sao_paulo_date(ts));
    }
    raw.get(..10)?.parse::<Date>().ok()
}

// ============================================================================
// `external_refs.pluggy` (section 2.2)
// ============================================================================

/// `external_refs.pluggy` of an account. `Debug` hides the item id.
#[derive(Clone, PartialEq, Eq)]
pub struct PluggyRefs {
    pub item_id: String,
    pub since: Date,
    pub auto_commit: bool,
}

impl fmt::Debug for PluggyRefs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluggyRefs")
            .field("item_id", &"[oculto]")
            .field("since", &self.since)
            .field("auto_commit", &self.auto_commit)
            .finish()
    }
}

/// A UUID in its canonical text form: 8-4-4-4-12 hexadecimal digits.
pub fn is_uuid(raw: &str) -> bool {
    let groups: Vec<&str> = raw.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, len)| g.len() == len && g.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The item id of `external_refs.pluggy`, in lower case, when it is a UUID.
fn item_id_of(refs: &Value) -> Option<String> {
    let raw = refs.get("pluggy")?.get("item_id")?.as_str()?.trim();
    is_uuid(raw).then(|| raw.to_ascii_lowercase())
}

/// Validates `external_refs.pluggy` (section 2.2) and fills `since` with `today` and
/// `auto_commit` with `false` when they are absent. `others` are the other accounts: an item
/// links to one account only. Messages never repeat the item id.
pub fn validate_pluggy_refs(
    account_id: Option<i64>,
    tracking_mode: TrackingMode,
    refs: &mut Value,
    others: &[Account],
    today: Date,
) -> Result<(), AppError> {
    let Some(pluggy) = refs.get_mut("pluggy") else {
        return Ok(());
    };
    let hint = "Use {\"item_id\": \"<UUID do item no Meu Pluggy>\", \"since\": \"AAAA-MM-DD\", \"auto_commit\": false}.";
    if tracking_mode != TrackingMode::Ledger {
        return Err(AppError::not_supported(
            Some(FIELD),
            "A conexão do Open Finance (`external_refs.pluggy`) só é aceita em conta de modo `ledger`.",
            "Ligue o item numa conta acompanhada por lançamentos, ou retire `pluggy` de `external_refs`.",
        ));
    }
    let Some(map) = pluggy.as_object_mut() else {
        return Err(AppError::validation(
            FIELD,
            "`external_refs.pluggy` deve ser um objeto com `item_id`, `since` e `auto_commit`.",
            hint,
        ));
    };
    let item_id = match map.get("item_id").and_then(Value::as_str).map(str::trim) {
        Some(raw) if is_uuid(raw) => raw.to_ascii_lowercase(),
        Some(_) => {
            return Err(AppError::validation(
                format!("{FIELD}.item_id"),
                "O identificador do item não está no formato UUID.",
                "Copie de novo o identificador do item no painel da Pluggy: 8-4-4-4-12 dígitos hexadecimais.",
            ));
        }
        None => {
            return Err(AppError::validation(
                format!("{FIELD}.item_id"),
                "Informe o identificador do item no Meu Pluggy, em texto.",
                hint,
            ));
        }
    };
    let duplicate = others
        .iter()
        .filter(|a| Some(a.id) != account_id)
        .any(|a| item_id_of(&a.external_refs).as_deref() == Some(item_id.as_str()));
    if duplicate {
        return Err(AppError::validation(
            format!("{FIELD}.item_id"),
            "Esse item do Meu Pluggy já está ligado a outra conta. Um item liga a uma conta só.",
            "Retire o item da outra conta com `account_upsert`, ou confira o identificador.",
        ));
    }
    map.insert("item_id".to_string(), Value::String(item_id));

    match map.get("since") {
        None | Some(Value::Null) => {
            map.insert("since".to_string(), Value::String(today.to_string()));
        }
        Some(Value::String(raw)) => match raw.trim().parse::<Date>() {
            Ok(date) => {
                map.insert("since".to_string(), Value::String(date.to_string()));
            }
            Err(_) => {
                return Err(AppError::validation(
                    format!("{FIELD}.since"),
                    "`since` deve ser uma data AAAA-MM-DD.",
                    hint,
                ));
            }
        },
        Some(_) => {
            return Err(AppError::validation(
                format!("{FIELD}.since"),
                "`since` deve ser uma data AAAA-MM-DD, em texto.",
                hint,
            ));
        }
    }
    match map.get("auto_commit") {
        None | Some(Value::Null) => {
            map.insert("auto_commit".to_string(), Value::Bool(false));
        }
        Some(Value::Bool(_)) => {}
        Some(_) => {
            return Err(AppError::validation(
                format!("{FIELD}.auto_commit"),
                "`auto_commit` deve ser verdadeiro ou falso.",
                hint,
            ));
        }
    }
    Ok(())
}

/// `external_refs.pluggy` of an account, when the item id is valid. Without `since`, the
/// creation date of the account in São Paulo.
pub fn pluggy_refs(account: &Account) -> Option<PluggyRefs> {
    let item_id = item_id_of(&account.external_refs)?;
    let refs = account.external_refs.get("pluggy")?;
    let since = refs
        .get("since")
        .and_then(Value::as_str)
        .and_then(|s| s.trim().parse::<Date>().ok())
        .or_else(|| sao_paulo_date_of(&account.created_at))?;
    Some(PluggyRefs {
        item_id,
        since,
        auto_commit: refs
            .get("auto_commit")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// An active `ledger` account linked to an item.
pub fn is_pluggy_connection(account: &Account) -> bool {
    account.status == AccountStatus::Active
        && account.tracking_mode == TrackingMode::Ledger
        && pluggy_refs(account).is_some()
}

// ============================================================================
// Numbers kept as text (section 2.3)
// ============================================================================

/// The exact decimal of a field the client kept as text. A missing field or `null` is
/// `Ok(None)`. A JSON integer is accepted, as it is exact; a JSON number with a fraction or
/// an exponent did not keep its text and is `Malformed`.
pub fn decimal_field(obj: &Value, field: &str) -> Result<Option<Decimal>, NumberTextError> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => decimal_from_number_text(text).map(Some),
        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => {
            decimal_from_number_text(&n.to_string()).map(Some)
        }
        Some(_) => Err(NumberTextError::Malformed),
    }
}

// ============================================================================
// Item status (section 2.3)
// ============================================================================

/// What the routine reads of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemReadPlan {
    pub accounts: bool,
    pub investments: bool,
    pub transactions: bool,
}

impl ItemReadPlan {
    pub const ALL: Self = Self {
        accounts: true,
        investments: true,
        transactions: true,
    };

    pub fn reads_anything(self) -> bool {
        self.accounts || self.investments || self.transactions
    }

    pub fn is_complete(self) -> bool {
        self == Self::ALL
    }
}

/// What the status of an item means for the routine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemDisposition {
    /// `UPDATED` with `SUCCESS` (everything) or `PARTIAL_SUCCESS` (the products updated).
    Read(ItemReadPlan),
    /// `UPDATING`, or a status the routine does not know: read on the next run.
    Wait { status: String },
    /// `LOGIN_ERROR`, `OUTDATED`, `WAITING_USER_INPUT`: only the person solves it.
    Attention { status: String },
}

fn product_updated(item: &Value, product: &str) -> bool {
    item.get("statusDetail")
        .and_then(|d| d.get(product))
        .and_then(|p| p.get("isUpdated"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// The disposition of an item by `status` and `executionStatus` (section 2.3).
pub fn item_disposition(item: &Value) -> ItemDisposition {
    let status = item
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let execution = item
        .get("executionStatus")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    match status.as_str() {
        "UPDATED" if execution == "PARTIAL_SUCCESS" => {
            let investments = product_updated(item, "investments");
            // The transactions of the investments follow their own product when the API
            // reports it, and the investments otherwise.
            let transactions = item
                .get("statusDetail")
                .and_then(|d| d.get("investmentTransactions"))
                .map_or(investments, |_| {
                    product_updated(item, "investmentTransactions")
                });
            ItemDisposition::Read(ItemReadPlan {
                accounts: product_updated(item, "accounts"),
                investments,
                transactions,
            })
        }
        "UPDATED" => ItemDisposition::Read(ItemReadPlan::ALL),
        s if pfip_domain::ITEM_ERROR_STATUSES.contains(&s) => ItemDisposition::Attention { status },
        _ => ItemDisposition::Wait { status },
    }
}

/// `error.code` of an item.
pub fn item_error_code(item: &Value) -> Option<String> {
    item.get("error")
        .and_then(|e| e.get("code"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string)
}

/// `lastUpdatedAt` of an item, as an instant.
pub fn item_last_updated_at(item: &Value) -> Option<Timestamp> {
    item.get("lastUpdatedAt")?.as_str()?.trim().parse().ok()
}

/// The São Paulo date of `consentExpiresAt` of an item.
pub fn item_consent_expires_on(item: &Value) -> Option<Date> {
    sao_paulo_date_of(item.get("consentExpiresAt")?.as_str()?)
}

/// Where the reading of the transactions starts (section 2.4, step 4): the date of the
/// latest entry of the account from `pluggy_api` less `overlap_days`, never before `since`;
/// `since` without such an entry.
pub fn reading_start(latest_entry: Option<Date>, overlap_days: i64, since: Date) -> Date {
    latest_entry
        .and_then(|d| d.checked_sub(Span::new().days(overlap_days)).ok())
        .map_or(since, |d| d.max(since))
}

// ============================================================================
// Investments (section 2.5)
// ============================================================================

fn text<'a>(obj: &'a Value, field: &str) -> Option<&'a str> {
    obj.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// `id` of an investment or of a transaction.
pub fn object_id(obj: &Value) -> Option<&str> {
    text(obj, "id")
}

/// The asset kind of an investment by `type` and `subtype`, or the reason it is not
/// interpreted (section 2.5). The list of subtypes is open: an unknown one is not
/// interpreted.
pub fn classify_investment(kind: &str, subtype: Option<&str>) -> Result<AssetKind, String> {
    let kind = kind.trim().to_ascii_uppercase();
    let subtype = subtype
        .map(|s| s.trim().to_ascii_uppercase())
        .unwrap_or_default();
    let not_interpreted = |what: &str| {
        Err(format!(
            "Investimento do tipo {what} sem tipo de ativo na plataforma"
        ))
    };
    match (kind.as_str(), subtype.as_str()) {
        ("FIXED_INCOME", "CDB" | "LC") => Ok(AssetKind::BankBond),
        ("FIXED_INCOME", "LCI" | "LCA" | "CRI" | "CRA" | "LIG" | "LCD") => {
            Ok(AssetKind::ExemptBond)
        }
        ("FIXED_INCOME", "DEBENTURES" | "CORPORATE_DEBT") => Ok(AssetKind::CorporateBond),
        ("FIXED_INCOME", "TREASURY") => Ok(AssetKind::Treasury),
        ("MUTUAL_FUND", _) => Ok(AssetKind::Fund),
        ("EQUITY", "STOCK") => Ok(AssetKind::StockBr),
        ("EQUITY", "BDR") => Ok(AssetKind::Bdr),
        ("EQUITY", "REAL_ESTATE_FUND") => Ok(AssetKind::Fii),
        ("ETF", "ETF") => Ok(AssetKind::EtfBr),
        ("SECURITY", "PGBL" | "VGBL" | "RETIREMENT") => Ok(AssetKind::Pension),
        (k, "") => not_interpreted(k),
        (k, s) => not_interpreted(&format!("{k}/{s}")),
    }
}

/// Whether the kind came only from the subtype (section 2.5): every kind except the funds,
/// which `type` alone decides. A new asset of such a kind carries `uncertain_asset_kind`.
pub fn kind_from_subtype(kind: &str) -> bool {
    !kind.trim().eq_ignore_ascii_case("MUTUAL_FUND")
}

/// The digits of a CNPJ, or of any identifier written with punctuation.
pub fn digits(raw: &str) -> String {
    raw.chars().filter(char::is_ascii_digit).collect()
}

/// Indexation terms of a fixed-income investment, in the form of `asset.terms`
/// (`{"indexer": "CDI", "rate": "1.10"}`, see `pfip_domain::parse_bond_terms`), when
/// `rateType`, `rate` and `fixedAnnualRate` say it without doubt:
///
/// - `CDI` with `rate` and no `fixedAnnualRate`: percent of the CDI, `rate / 100`;
/// - `CDI` with `fixedAnnualRate`: CDI plus `fixedAnnualRate / 100`;
/// - `IPCA` with `fixedAnnualRate`: IPCA plus `fixedAnnualRate / 100`;
/// - `PRE` with `fixedAnnualRate` (or `rate`): fixed rate of `/ 100`.
///
/// Anything else (`SELIC`, `IGPM`, missing rates) is `None`: the asset is matched without
/// its indexation and the person completes the terms.
pub fn indexation_terms(investment: &Value) -> Option<(String, Decimal)> {
    let rate_type = text(investment, "rateType")?.to_ascii_uppercase();
    let rate = decimal_field(investment, "rate").ok().flatten();
    let fixed = decimal_field(investment, "fixedAnnualRate")
        .ok()
        .flatten()
        .filter(|r| !r.is_zero());
    let (indexer, value) = match (rate_type.as_str(), rate, fixed) {
        ("CDI", _, Some(spread)) => ("CDI_PLUS", spread),
        ("CDI", Some(pct), None) => ("CDI", pct),
        ("IPCA", _, Some(spread)) => ("IPCA_PLUS", spread),
        ("PRE" | "PREFIXADO", _, Some(r)) | ("PRE" | "PREFIXADO", Some(r), None) => ("PRE", r),
        _ => return None,
    };
    Some((
        indexer.to_string(),
        value.checked_div(Decimal::ONE_HUNDRED)?.normalize(),
    ))
}

/// The date of `dueDate`. The API sends the due date as a day, sometimes with a midnight UTC
/// time: the first ten characters are the date.
pub fn due_date(investment: &Value) -> Option<Date> {
    text(investment, "dueDate")?.get(..10)?.parse::<Date>().ok()
}

fn identifier_text<'a>(asset: &'a Asset, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| asset.identifiers.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn term_text<'a>(asset: &'a Asset, key: &str) -> Option<&'a str> {
    asset
        .terms
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn term_decimal(asset: &Asset, key: &str) -> Option<Decimal> {
    term_text(asset, key).and_then(|s| decimal_from_number_text(s).ok())
}

/// How [`resolve_investment_asset`] found the asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetMatch {
    /// The asset chosen for the investment when a batch was committed.
    InvestmentMap,
    /// An asset of the catalog with the same identifier (code, CNPJ, ISIN, name and maturity).
    Identifier,
    /// The only fixed-income asset with the same issuer, indexation and maturity.
    BondTerms,
}

/// The asset of the catalog that an investment is, in the order of section 2.5: the
/// investment map, an identifier, and, for bank, exempt and corporate bonds, the only asset
/// with the same issuer CNPJ, indexation and maturity. `None` makes a new asset.
pub fn resolve_investment_asset(
    investment: &Value,
    kind: AssetKind,
    assets: &[Asset],
    investment_map: &BTreeMap<String, i64>,
) -> Option<(i64, AssetMatch)> {
    let active = || assets.iter().filter(|a| a.status == AssetStatus::Active);

    if let Some(id) = object_id(investment)
        .and_then(|id| investment_map.get(id))
        .filter(|id| active().any(|a| a.id == **id))
    {
        return Some((*id, AssetMatch::InvestmentMap));
    }

    let code = text(investment, "code");
    let isin = text(investment, "isin").map(str::to_ascii_uppercase);
    let same_kind = || active().filter(|a| a.kind == kind);
    let symbol_is = |a: &Asset, code: &str| {
        a.symbol
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case(code))
    };

    // Trading code for the listed kinds; CNPJ for funds.
    let by_code = match kind {
        AssetKind::StockBr | AssetKind::Fii | AssetKind::EtfBr | AssetKind::Bdr => {
            code.and_then(|code| {
                same_kind()
                    .find(|a| symbol_is(a, code))
                    .or_else(|| active().find(|a| symbol_is(a, code)))
            })
        }
        AssetKind::Fund => code.map(digits).filter(|d| d.len() == 14).and_then(|cnpj| {
            same_kind().find(|a| {
                identifier_text(a, &["cnpj", "fund_cnpj"]).is_some_and(|c| digits(c) == cnpj)
            })
        }),
        _ => None,
    };
    if let Some(asset) = by_code {
        return Some((asset.id, AssetMatch::Identifier));
    }
    if let Some(isin) = isin.as_deref()
        && let Some(asset) = active()
            .find(|a| identifier_text(a, &["isin"]).is_some_and(|i| i.eq_ignore_ascii_case(isin)))
    {
        return Some((asset.id, AssetMatch::Identifier));
    }

    if kind == AssetKind::Treasury {
        let name = text(investment, "name").map(normalize_pt_text)?;
        let due = due_date(investment)?;
        return same_kind()
            .find(|a| {
                normalize_pt_text(&a.name) == name
                    && term_text(a, "maturity_date").and_then(|d| d.parse::<Date>().ok())
                        == Some(due)
            })
            .map(|a| (a.id, AssetMatch::Identifier));
    }

    if matches!(
        kind,
        AssetKind::BankBond | AssetKind::ExemptBond | AssetKind::CorporateBond
    ) {
        let issuer = text(investment, "issuerCNPJ")
            .map(digits)
            .filter(|d| d.len() == 14)?;
        let due = due_date(investment)?;
        let (indexer, rate) = indexation_terms(investment)?;
        let candidates: Vec<&Asset> = same_kind()
            .filter(|a| term_text(a, "issuer_cnpj").is_some_and(|c| digits(c) == issuer))
            .filter(|a| {
                term_text(a, "maturity_date").and_then(|d| d.parse::<Date>().ok()) == Some(due)
            })
            .filter(|a| {
                term_text(a, "indexer").is_some_and(|i| i.eq_ignore_ascii_case(&indexer))
                    && term_decimal(a, "rate") == Some(rate)
            })
            .collect();
        if let [only] = candidates.as_slice() {
            return Some((only.id, AssetMatch::BondTerms));
        }
    }
    None
}

/// The `identifiers` and `terms` of a new asset made from an investment, so that the next
/// reading finds it (section 2.5).
pub fn new_asset_fields(investment: &Value, kind: AssetKind) -> (Value, Value) {
    let mut identifiers = serde_json::Map::new();
    let mut terms = serde_json::Map::new();
    if let Some(isin) = text(investment, "isin") {
        identifiers.insert("isin".into(), json!(isin.to_ascii_uppercase()));
    }
    if kind == AssetKind::Fund
        && let Some(cnpj) = text(investment, "code")
            .map(digits)
            .filter(|d| d.len() == 14)
    {
        identifiers.insert("cnpj".into(), json!(cnpj));
    }
    if matches!(
        kind,
        AssetKind::BankBond
            | AssetKind::ExemptBond
            | AssetKind::CorporateBond
            | AssetKind::Treasury
    ) {
        if let Some(issuer) = text(investment, "issuer") {
            terms.insert("issuer".into(), json!(issuer));
        }
        if let Some(cnpj) = text(investment, "issuerCNPJ")
            .map(digits)
            .filter(|d| d.len() == 14)
        {
            terms.insert("issuer_cnpj".into(), json!(cnpj));
        }
        if let Some(due) = due_date(investment) {
            terms.insert("maturity_date".into(), json!(due.to_string()));
        }
        if kind != AssetKind::Treasury
            && let Some((indexer, rate)) = indexation_terms(investment)
        {
            terms.insert("indexer".into(), json!(indexer));
            terms.insert("rate".into(), json!(rate.to_string()));
        }
    }
    (Value::Object(identifiers), Value::Object(terms))
}

// ============================================================================
// Investments without asset and the institution's data (section 2.12)
// ============================================================================

/// Um investimento ativo do item que nenhum ativo do catálogo resolve, como a instituição o
/// descreve, sem quantidade nem valor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnresolvedInvestment {
    /// Identificador do investimento no Meu Pluggy, para `pluggy_investment_link`.
    pub investment_id: String,
    /// Nome do investimento na instituição.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Classe do ativo pela tabela de `type` e `subtype` da instituição.
    pub kind: AssetKind,
    /// Código na instituição: de negociação, CNPJ do fundo ou outro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isin: Option<String>,
    /// Vencimento (`AAAA-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maturity_date: Option<String>,
    /// Emissor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    /// CNPJ do emissor, só dígitos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer_cnpj: Option<String>,
}

/// The entry of the list of investments without asset for `investment`; `None` without an id.
pub fn unresolved_investment(investment: &Value, kind: AssetKind) -> Option<UnresolvedInvestment> {
    let owned = |field: &str| text(investment, field).map(str::to_string);
    Some(UnresolvedInvestment {
        investment_id: object_id(investment)?.to_string(),
        name: owned("name"),
        kind,
        code: owned("code"),
        isin: text(investment, "isin").map(str::to_ascii_uppercase),
        maturity_date: due_date(investment).map(|d| d.to_string()),
        issuer: owned("issuer"),
        issuer_cnpj: text(investment, "issuerCNPJ")
            .map(digits)
            .filter(|d| d.len() == 14),
    })
}

/// The identifiers and terms the institution gives an asset (section 2.12): those of a new
/// asset ([`new_asset_fields`]) of every investment that resolves to it. A field two of them
/// give different values for is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstitutionFields {
    identifiers: BTreeMap<String, Option<Value>>,
    terms: BTreeMap<String, Option<Value>>,
}

impl InstitutionFields {
    /// Adds the fields of one more investment of the asset.
    pub fn add(&mut self, investment: &Value, kind: AssetKind) {
        let (identifiers, terms) = new_asset_fields(investment, kind);
        merge_agreeing(&mut self.identifiers, identifiers);
        merge_agreeing(&mut self.terms, terms);
    }

    /// The asset's `identifiers` and `terms` with the institution's fields, when any of them
    /// is missing or different; `None` when nothing changes. A rate is compared as a number.
    pub fn apply(&self, asset: &Asset) -> Option<(Value, Value)> {
        let identifiers = overlay(&asset.identifiers, &self.identifiers);
        let terms = overlay(&asset.terms, &self.terms);
        (identifiers.is_some() || terms.is_some()).then(|| {
            (
                identifiers.unwrap_or_else(|| asset.identifiers.clone()),
                terms.unwrap_or_else(|| asset.terms.clone()),
            )
        })
    }
}

fn merge_agreeing(into: &mut BTreeMap<String, Option<Value>>, from: Value) {
    let Value::Object(fields) = from else {
        return;
    };
    for (key, value) in fields {
        into.entry(key)
            .and_modify(|seen| {
                if seen.as_ref().is_some_and(|v| !same_field(v, &value)) {
                    *seen = None;
                }
            })
            .or_insert(Some(value));
    }
}

/// Two values of one field are the same: equal text, or, as decimal text, the same number.
fn same_field(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    match (a.as_str(), b.as_str()) {
        (Some(a), Some(b)) => {
            a.trim() == b.trim()
                || matches!(
                    (decimal_from_number_text(a.trim()), decimal_from_number_text(b.trim())),
                    (Ok(x), Ok(y)) if x == y
                )
        }
        _ => false,
    }
}

/// `current` with the agreed fields of `wanted`; `None` when every one is already there.
fn overlay(current: &Value, wanted: &BTreeMap<String, Option<Value>>) -> Option<Value> {
    let mut out: Map<String, Value> = current.as_object().cloned().unwrap_or_default();
    let mut changed = false;
    for (key, value) in wanted {
        let Some(value) = value else {
            continue;
        };
        if out.get(key).is_some_and(|v| same_field(v, value)) {
            continue;
        }
        out.insert(key.clone(), value.clone());
        changed = true;
    }
    changed.then_some(Value::Object(out))
}

// ============================================================================
// Balances of the bank accounts (section 2.7)
// ============================================================================

/// The sum of `balance` of the `BANK` accounts in BRL. `automaticallyInvestedBalance` is
/// not added. Accounts in another currency, or whose balance is not exact, are counted
/// apart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BankBalance {
    pub total: Option<Decimal>,
    pub accounts: usize,
    pub unreadable: usize,
}

pub fn bank_balance(accounts: &[Value]) -> BankBalance {
    let mut out = BankBalance::default();
    for account in accounts {
        if text(account, "type").is_some_and(|t| !t.eq_ignore_ascii_case("BANK")) {
            continue;
        }
        let currency = text(account, "currencyCode").unwrap_or("BRL");
        let balance = decimal_field(account, "balance").ok().flatten();
        match (currency.eq_ignore_ascii_case("BRL"), balance) {
            (true, Some(balance)) => {
                match out.total.unwrap_or(Decimal::ZERO).checked_add(balance) {
                    Some(sum) => {
                        out.total = Some(sum);
                        out.accounts += 1;
                    }
                    None => out.unreadable += 1,
                }
            }
            _ => out.unreadable += 1,
        }
    }
    out
}

// ============================================================================
// The investment map (section 2.5)
// ============================================================================

/// Loads the saved investment -> asset map (`import.pluggy_investment_map`).
pub fn load_investment_map(store: &dyn StoreRead) -> Result<BTreeMap<String, i64>, AppError> {
    Ok(match store.get_setting(PLUGGY_INVESTMENT_MAP_SETTING)? {
        Some(rec) => serde_json::from_value(rec.value).unwrap_or_default(),
        None => BTreeMap::new(),
    })
}

/// Saves the investment -> asset map (`import.pluggy_investment_map`).
pub fn save_investment_map(
    store: &mut dyn StoreWrite,
    map: &BTreeMap<String, i64>,
    updated_at: &str,
) -> Result<(), AppError> {
    let value = serde_json::to_value(map).map_err(|err| {
        AppError::internal(
            "serialize-investment-map",
            format!("Falha ao gravar o mapa de investimentos: {err}"),
        )
    })?;
    store.upsert_setting(PLUGGY_INVESTMENT_MAP_SETTING, &value, updated_at)
}

/// The map handed to the importers: the saved institution map plus the investment map, each
/// investment under `pluggy_investment:<id>`. No institution name starts with that prefix.
pub fn importer_map(
    institution_map: BTreeMap<String, i64>,
    investment_map: &BTreeMap<String, i64>,
) -> BTreeMap<String, i64> {
    let mut map = institution_map;
    for (investment_id, asset_id) in investment_map {
        map.insert(
            format!("{PLUGGY_INVESTMENT_MAP_PREFIX}{investment_id}"),
            *asset_id,
        );
    }
    map
}

/// The investment of a batch line of `pluggy_api`, from its `source_ref`.
pub fn source_ref_investment(source_ref: &str) -> Option<&str> {
    source_ref
        .strip_prefix(PLUGGY_SOURCE_REF_PREFIX)
        .map(str::trim)
        .filter(|id| !id.is_empty())
}

/// The changes a batch commit makes to the saved investment map. `confirmed` holds one
/// `(investment id, asset id)` pair per committed entry; an investment whose entries went to
/// more than one asset is ambiguous and left out.
pub fn confirmed_investment_map_changes(
    confirmed: &[(String, i64)],
    current: &BTreeMap<String, i64>,
) -> Vec<InvestmentMapChange> {
    let mut by_investment: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    let mut order: Vec<&str> = Vec::new();
    for (investment_id, asset_id) in confirmed {
        let slot = by_investment.entry(investment_id.as_str()).or_default();
        if slot.is_empty() {
            order.push(investment_id.as_str());
        }
        slot.insert(*asset_id);
    }
    order
        .into_iter()
        .filter_map(|investment_id| {
            let assets = by_investment.get(investment_id)?;
            let [asset_id] = assets.iter().copied().collect::<Vec<_>>()[..] else {
                return None;
            };
            let previous = current.get(investment_id).copied();
            (previous != Some(asset_id)).then(|| InvestmentMapChange {
                investment_id: investment_id.to_string(),
                previous_asset_id: previous,
                asset_id,
            })
        })
        .collect()
}

/// Reverts the investment map changes of an undone batch commit. An investment that another
/// commit changed afterwards is left as it is.
pub fn revert_investment_map_changes(
    store: &mut dyn StoreWrite,
    changes: &[InvestmentMapChange],
    updated_at: &str,
) -> Result<usize, AppError> {
    if changes.is_empty() {
        return Ok(0);
    }
    let mut map = load_investment_map(store)?;
    let mut reverted = 0;
    for change in changes.iter().rev() {
        if map.get(&change.investment_id) != Some(&change.asset_id) {
            continue;
        }
        match change.previous_asset_id {
            Some(previous) => map.insert(change.investment_id.clone(), previous),
            None => map.remove(&change.investment_id),
        };
        reverted += 1;
    }
    save_investment_map(store, &map, updated_at)?;
    Ok(reverted)
}

// ============================================================================
// The document (section 2.5)
// ============================================================================

/// The `connection_data` document of one reading of one item: `read_at` is when the routine
/// read, and the objects go as the client returned them.
pub fn build_snapshot(
    read_at: Timestamp,
    item: &Value,
    accounts: &[Value],
    investments: &[Value],
    transactions: &[(String, Value)],
) -> Value {
    json!({
        "format": PLUGGY_API_FORMAT,
        "read_at": read_at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
        "item": item,
        "accounts": accounts,
        "investments": investments,
        "transactions": transactions
            .iter()
            .map(|(investment_id, tx)| json!({"investment_id": investment_id, "transaction": tx}))
            .collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use jiff::civil::date;
    use pfip_domain::{AccountKind, Currency, Jurisdiction};

    use super::*;

    const ITEM: &str = "7c4f0b6e-0000-4000-8000-000000000001";

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    fn account(id: i64, refs: Value) -> Account {
        Account {
            id,
            institution_id: 1,
            name: format!("Conta {id}"),
            kind: AccountKind::Brokerage,
            tracking_mode: TrackingMode::Ledger,
            jurisdiction: Jurisdiction::Br,
            currency: Currency::brl(),
            status: AccountStatus::Active,
            history_complete_since: None,
            synthetic_asset_id: None,
            external_refs: refs,
            notes: None,
            created_at: "2026-12-01T12:00:00Z".into(),
            updated_at: "2026-12-01T12:00:00Z".into(),
        }
    }

    fn asset(
        id: i64,
        kind: AssetKind,
        symbol: Option<&str>,
        identifiers: Value,
        terms: Value,
    ) -> Asset {
        Asset {
            id,
            kind,
            symbol: symbol.map(str::to_string),
            name: format!("Ativo {id}"),
            currency: Currency::brl(),
            identifiers,
            terms,
            reserved: false,
            price_source: None,
            status: AssetStatus::Active,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    #[test]
    fn uuid_form() {
        assert!(is_uuid(ITEM));
        assert!(is_uuid("7C4F0B6E-0000-4000-8000-00000000000A"));
        for bad in [
            "",
            "7c4f0b6e",
            "7c4f0b6e-0000-4000-8000-00000000000",
            "7c4f0b6e-0000-4000-8000-00000000000g",
            "7c4f0b6e00004000800000000000000001",
        ] {
            assert!(!is_uuid(bad), "{bad}");
        }
    }

    #[test]
    fn refs_validation_fills_defaults_and_refuses() {
        let today = date(2026, 12, 10);
        let mut refs = json!({"pluggy": {"item_id": ITEM.to_ascii_uppercase()}});
        validate_pluggy_refs(None, TrackingMode::Ledger, &mut refs, &[], today).unwrap();
        assert_eq!(refs["pluggy"]["item_id"], ITEM);
        assert_eq!(refs["pluggy"]["since"], "2026-12-10");
        assert_eq!(refs["pluggy"]["auto_commit"], false);

        let mut refs =
            json!({"pluggy": {"item_id": ITEM, "since": "2026-01-02", "auto_commit": true}});
        validate_pluggy_refs(None, TrackingMode::Ledger, &mut refs, &[], today).unwrap();
        assert_eq!(refs["pluggy"]["since"], "2026-01-02");
        assert_eq!(refs["pluggy"]["auto_commit"], true);

        // Without `pluggy`, nothing changes.
        let mut refs = json!({"other": 1});
        validate_pluggy_refs(None, TrackingMode::Balance, &mut refs, &[], today).unwrap();
        assert_eq!(refs, json!({"other": 1}));

        let cases = [
            (
                json!({"pluggy": {"item_id": "abc"}}),
                "external_refs.pluggy.item_id",
            ),
            (json!({"pluggy": {}}), "external_refs.pluggy.item_id"),
            (json!({"pluggy": 3}), "external_refs.pluggy"),
            (
                json!({"pluggy": {"item_id": ITEM, "since": "10/12/2026"}}),
                "external_refs.pluggy.since",
            ),
            (
                json!({"pluggy": {"item_id": ITEM, "since": 20261210}}),
                "external_refs.pluggy.since",
            ),
            (
                json!({"pluggy": {"item_id": ITEM, "auto_commit": "yes"}}),
                "external_refs.pluggy.auto_commit",
            ),
        ];
        for (mut refs, field) in cases {
            let err = validate_pluggy_refs(None, TrackingMode::Ledger, &mut refs, &[], today)
                .unwrap_err();
            assert_eq!(err.field.as_deref(), Some(field), "{refs}");
            assert!(!err.message.contains("7c4f0b6e"), "{}", err.message);
        }
        let mut refs = json!({"pluggy": {"item_id": ITEM}});
        let err =
            validate_pluggy_refs(None, TrackingMode::Balance, &mut refs, &[], today).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("external_refs.pluggy"));
    }

    #[test]
    fn an_item_links_to_one_account() {
        let today = date(2026, 12, 10);
        let other = account(3, json!({"pluggy": {"item_id": ITEM}}));
        let mut refs = json!({"pluggy": {"item_id": ITEM.to_ascii_uppercase()}});
        let err = validate_pluggy_refs(
            Some(4),
            TrackingMode::Ledger,
            &mut refs,
            std::slice::from_ref(&other),
            today,
        )
        .unwrap_err();
        assert_eq!(err.field.as_deref(), Some("external_refs.pluggy.item_id"));
        assert!(!err.message.contains(ITEM));
        // The same account may keep its own item.
        let mut refs = json!({"pluggy": {"item_id": ITEM}});
        validate_pluggy_refs(Some(3), TrackingMode::Ledger, &mut refs, &[other], today).unwrap();
    }

    #[test]
    fn refs_of_an_account() {
        let acc = account(
            1,
            json!({"pluggy": {"item_id": ITEM, "since": "2026-11-01", "auto_commit": true}}),
        );
        let refs = pluggy_refs(&acc).unwrap();
        assert_eq!(refs.since, date(2026, 11, 1));
        assert!(refs.auto_commit);
        assert!(is_pluggy_connection(&acc));
        assert!(!format!("{refs:?}").contains(ITEM));
        // Without `since`, the creation date in São Paulo.
        let acc = account(1, json!({"pluggy": {"item_id": ITEM}}));
        assert_eq!(pluggy_refs(&acc).unwrap().since, date(2026, 12, 1));
        let acc = account(1, json!({"pluggy": {"item_id": "x"}}));
        assert!(pluggy_refs(&acc).is_none());
        let mut acc = account(1, json!({"pluggy": {"item_id": ITEM}}));
        acc.status = AccountStatus::Closed;
        assert!(!is_pluggy_connection(&acc));
    }

    #[test]
    fn decimal_fields() {
        let obj = json!({
            "a": "1520.35", "b": 100, "c": null, "d": 1.5, "e": "1e-7", "f": "abc", "g": true
        });
        assert_eq!(decimal_field(&obj, "a"), Ok(Some(dec("1520.35"))));
        assert_eq!(decimal_field(&obj, "b"), Ok(Some(dec("100"))));
        assert_eq!(decimal_field(&obj, "c"), Ok(None));
        assert_eq!(decimal_field(&obj, "missing"), Ok(None));
        assert_eq!(decimal_field(&obj, "d"), Err(NumberTextError::Malformed));
        assert_eq!(decimal_field(&obj, "e"), Ok(Some(dec("0.0000001"))));
        assert_eq!(decimal_field(&obj, "f"), Err(NumberTextError::Malformed));
        assert_eq!(decimal_field(&obj, "g"), Err(NumberTextError::Malformed));
    }

    #[test]
    fn dispositions() {
        let read = |status: &str, exec: &str| {
            item_disposition(&json!({"status": status, "executionStatus": exec}))
        };
        assert_eq!(
            read("UPDATED", "SUCCESS"),
            ItemDisposition::Read(ItemReadPlan::ALL)
        );
        assert_eq!(
            read("UPDATING", "SUCCESS"),
            ItemDisposition::Wait {
                status: "UPDATING".into()
            }
        );
        assert_eq!(
            read("CREATED", ""),
            ItemDisposition::Wait {
                status: "CREATED".into()
            }
        );
        for s in ["LOGIN_ERROR", "OUTDATED", "WAITING_USER_INPUT"] {
            assert_eq!(
                read(s, "ERROR"),
                ItemDisposition::Attention { status: s.into() }
            );
        }
        let partial = item_disposition(&json!({
            "status": "UPDATED",
            "executionStatus": "PARTIAL_SUCCESS",
            "statusDetail": {
                "accounts": {"isUpdated": true},
                "investments": {"isUpdated": false},
            }
        }));
        assert_eq!(
            partial,
            ItemDisposition::Read(ItemReadPlan {
                accounts: true,
                investments: false,
                transactions: false
            })
        );
        let partial = item_disposition(&json!({
            "status": "UPDATED",
            "executionStatus": "PARTIAL_SUCCESS",
            "statusDetail": {
                "investments": {"isUpdated": true},
                "investmentTransactions": {"isUpdated": false},
            }
        }));
        let ItemDisposition::Read(plan) = partial else {
            panic!("partial success reads")
        };
        assert!(!plan.accounts && plan.investments && !plan.transactions);
        assert!(plan.reads_anything() && !plan.is_complete());
    }

    #[test]
    fn item_fields() {
        let item = json!({
            "lastUpdatedAt": "2026-12-10T02:30:00Z",
            "consentExpiresAt": "2027-12-01T02:00:00.000Z",
            "error": {"code": "USER_AUTHORIZATION_EXPIRED", "providerMessage": "texto do banco"},
        });
        assert_eq!(
            item_error_code(&item).as_deref(),
            Some("USER_AUTHORIZATION_EXPIRED")
        );
        // 02:30 UTC is 23:30 of the day before in São Paulo.
        assert_eq!(
            sao_paulo_date(item_last_updated_at(&item).unwrap()),
            date(2026, 12, 9)
        );
        assert_eq!(item_consent_expires_on(&item), Some(date(2027, 11, 30)));
        assert_eq!(sao_paulo_date_of("2026-12-10"), Some(date(2026, 12, 10)));
        assert_eq!(sao_paulo_date_of("garbage"), None);
    }

    /// Reading date near midnight in São Paulo (UTC−3): 02:59:59 UTC is still the day
    /// before; 03:00 UTC is midnight of the day.
    #[test]
    fn reading_date_near_midnight() {
        let at = |raw: &str| sao_paulo_date(raw.parse::<Timestamp>().unwrap());
        assert_eq!(at("2026-12-10T02:59:59Z"), date(2026, 12, 9));
        assert_eq!(at("2026-12-10T03:00:00Z"), date(2026, 12, 10));
        assert_eq!(at("2026-12-10T23:59:00Z"), date(2026, 12, 10));
    }

    /// Start: latest entry 2026-12-08 less 7 days is 2026-12-01; with `since` 2026-12-05 it
    /// is 2026-12-05; without an entry it is `since`.
    #[test]
    fn reading_start_cases() {
        let since = date(2026, 11, 1);
        assert_eq!(
            reading_start(Some(date(2026, 12, 8)), 7, since),
            date(2026, 12, 1)
        );
        assert_eq!(
            reading_start(Some(date(2026, 12, 8)), 7, date(2026, 12, 5)),
            date(2026, 12, 5)
        );
        assert_eq!(reading_start(None, 7, since), since);
        assert_eq!(
            reading_start(Some(date(2026, 12, 8)), 0, since),
            date(2026, 12, 8)
        );
    }

    /// Every row of the table of section 2.5.
    #[test]
    fn classification_table() {
        let ok = |t: &str, s: Option<&str>| classify_investment(t, s).unwrap();
        assert_eq!(ok("FIXED_INCOME", Some("CDB")), AssetKind::BankBond);
        assert_eq!(ok("FIXED_INCOME", Some("LC")), AssetKind::BankBond);
        for s in ["LCI", "LCA", "CRI", "CRA", "LIG", "LCD"] {
            assert_eq!(ok("FIXED_INCOME", Some(s)), AssetKind::ExemptBond, "{s}");
        }
        assert_eq!(
            ok("FIXED_INCOME", Some("DEBENTURES")),
            AssetKind::CorporateBond
        );
        assert_eq!(
            ok("FIXED_INCOME", Some("CORPORATE_DEBT")),
            AssetKind::CorporateBond
        );
        assert_eq!(ok("FIXED_INCOME", Some("TREASURY")), AssetKind::Treasury);
        assert_eq!(ok("MUTUAL_FUND", Some("MULTIMARKET_FUND")), AssetKind::Fund);
        assert_eq!(ok("MUTUAL_FUND", None), AssetKind::Fund);
        assert_eq!(ok("EQUITY", Some("STOCK")), AssetKind::StockBr);
        assert_eq!(ok("EQUITY", Some("BDR")), AssetKind::Bdr);
        assert_eq!(ok("EQUITY", Some("REAL_ESTATE_FUND")), AssetKind::Fii);
        assert_eq!(ok("ETF", Some("ETF")), AssetKind::EtfBr);
        for s in ["PGBL", "VGBL", "RETIREMENT"] {
            assert_eq!(ok("SECURITY", Some(s)), AssetKind::Pension, "{s}");
        }
        for (t, s) in [
            ("COE", None),
            ("OTHER", Some("OTHER")),
            ("EQUITY", Some("DERIVATIVES")),
            ("EQUITY", Some("OPTION")),
            ("FIXED_INCOME", Some("LF")),
            ("FIXED_INCOME", Some("NEW_THING")),
            ("FIXED_INCOME", None),
            ("SOMETHING", None),
        ] {
            let reason = classify_investment(t, s).unwrap_err();
            assert!(reason.contains(t), "{reason}");
        }
        assert!(
            classify_investment("FIXED_INCOME", Some("LF"))
                .unwrap_err()
                .contains("FIXED_INCOME/LF")
        );
        assert!(!kind_from_subtype("MUTUAL_FUND"));
        assert!(kind_from_subtype("FIXED_INCOME"));
    }

    #[test]
    fn indexation() {
        let inv = |v: Value| indexation_terms(&v);
        // 110 % of the CDI is 1.10 × CDI.
        assert_eq!(
            inv(json!({"rateType": "CDI", "rate": "110"})),
            Some(("CDI".into(), dec("1.1")))
        );
        assert_eq!(
            inv(json!({"rateType": "CDI", "rate": "100", "fixedAnnualRate": "2"})),
            Some(("CDI_PLUS".into(), dec("0.02")))
        );
        assert_eq!(
            inv(json!({"rateType": "IPCA", "fixedAnnualRate": "6.5"})),
            Some(("IPCA_PLUS".into(), dec("0.065")))
        );
        assert_eq!(
            inv(json!({"rateType": "PRE", "fixedAnnualRate": "12"})),
            Some(("PRE".into(), dec("0.12")))
        );
        assert_eq!(
            inv(json!({"rateType": "PRE", "rate": "12"})),
            Some(("PRE".into(), dec("0.12")))
        );
        assert_eq!(inv(json!({"rateType": "IPCA"})), None);
        assert_eq!(inv(json!({"rateType": "SELIC", "rate": "100"})), None);
        assert_eq!(inv(json!({"rate": "100"})), None);
    }

    #[test]
    fn asset_resolution_order() {
        let assets = vec![
            asset(1, AssetKind::StockBr, Some("FICT3"), json!({}), json!({})),
            asset(
                2,
                AssetKind::Fund,
                None,
                json!({"cnpj": "11.111.111/0001-11"}),
                json!({}),
            ),
            asset(
                3,
                AssetKind::BankBond,
                None,
                json!({}),
                json!({
                    "issuer_cnpj": "22.222.222/0001-22", "indexer": "CDI", "rate": "1.10",
                    "maturity_date": "2028-01-15"
                }),
            ),
            asset(
                4,
                AssetKind::Treasury,
                None,
                json!({}),
                json!({"maturity_date": "2029-01-01"}),
            ),
            asset(
                5,
                AssetKind::Fii,
                Some("FAKE11"),
                json!({"isin": "BRFAKECTF000"}),
                json!({}),
            ),
        ];
        let mut named = assets.clone();
        named[3].name = "Tesouro Prefixado 2029".into();
        let none = BTreeMap::new();

        let stock = json!({"id": "inv-1", "type": "EQUITY", "subtype": "STOCK", "code": "fict3"});
        assert_eq!(
            resolve_investment_asset(&stock, AssetKind::StockBr, &assets, &none),
            Some((1, AssetMatch::Identifier))
        );

        // The map comes first.
        let map = BTreeMap::from([("inv-1".to_string(), 5)]);
        assert_eq!(
            resolve_investment_asset(&stock, AssetKind::StockBr, &assets, &map),
            Some((5, AssetMatch::InvestmentMap))
        );
        // A map entry to an asset that is gone is ignored.
        let map = BTreeMap::from([("inv-1".to_string(), 99)]);
        assert_eq!(
            resolve_investment_asset(&stock, AssetKind::StockBr, &assets, &map),
            Some((1, AssetMatch::Identifier))
        );

        let fund = json!({"id": "inv-2", "code": "11111111000111"});
        assert_eq!(
            resolve_investment_asset(&fund, AssetKind::Fund, &assets, &none),
            Some((2, AssetMatch::Identifier))
        );

        let by_isin = json!({"id": "inv-5", "code": "OTHER11", "isin": "brfakectf000"});
        assert_eq!(
            resolve_investment_asset(&by_isin, AssetKind::Fii, &assets, &none),
            Some((5, AssetMatch::Identifier))
        );

        // The due date is a day; a midnight UTC time does not move it.
        let cdb = json!({
            "id": "inv-3", "issuerCNPJ": "22222222000122", "rateType": "CDI", "rate": "110",
            "dueDate": "2028-01-15T00:00:00Z"
        });
        assert_eq!(due_date(&cdb), Some(date(2028, 1, 15)));
        assert_eq!(
            resolve_investment_asset(&cdb, AssetKind::BankBond, &assets, &none),
            Some((3, AssetMatch::BondTerms))
        );
        let other_rate = json!({
            "id": "inv-3", "issuerCNPJ": "22222222000122", "rateType": "CDI", "rate": "105",
            "dueDate": "2028-01-15"
        });
        assert_eq!(
            resolve_investment_asset(&other_rate, AssetKind::BankBond, &assets, &none),
            None
        );
        // Two candidates: no match.
        let mut twice = assets.clone();
        twice.push(asset(
            6,
            AssetKind::BankBond,
            None,
            json!({}),
            assets[2].terms.clone(),
        ));
        assert_eq!(
            resolve_investment_asset(&cdb, AssetKind::BankBond, &twice, &none),
            None
        );

        let treasury =
            json!({"id": "inv-4", "name": "TESOURO PREFIXADO 2029", "dueDate": "2029-01-01"});
        assert_eq!(
            resolve_investment_asset(&treasury, AssetKind::Treasury, &named, &none),
            Some((4, AssetMatch::Identifier))
        );
        assert_eq!(
            resolve_investment_asset(&treasury, AssetKind::Treasury, &assets, &none),
            None
        );

        let unknown = json!({"id": "inv-9", "code": "NOPE3"});
        assert_eq!(
            resolve_investment_asset(&unknown, AssetKind::StockBr, &assets, &none),
            None
        );
    }

    #[test]
    fn fields_of_a_new_asset() {
        let cdb = json!({
            "issuer": "Banco Fictício S.A.", "issuerCNPJ": "22.222.222/0001-22",
            "rateType": "CDI", "rate": "110", "dueDate": "2028-01-15", "isin": "brfict000001"
        });
        let (identifiers, terms) = new_asset_fields(&cdb, AssetKind::BankBond);
        assert_eq!(identifiers, json!({"isin": "BRFICT000001"}));
        assert_eq!(
            terms,
            json!({
                "issuer": "Banco Fictício S.A.",
                "issuer_cnpj": "22222222000122",
                "maturity_date": "2028-01-15",
                "indexer": "CDI",
                "rate": "1.1",
            })
        );
        let fund = json!({"code": "11.111.111/0001-11"});
        let (identifiers, terms) = new_asset_fields(&fund, AssetKind::Fund);
        assert_eq!(identifiers, json!({"cnpj": "11111111000111"}));
        assert_eq!(terms, json!({}));
    }

    #[test]
    fn bank_balances() {
        let accounts = vec![
            json!({"type": "BANK", "subtype": "CHECKING_ACCOUNT", "balance": "1520.35",
                   "currencyCode": "BRL", "automaticallyInvestedBalance": "300"}),
            json!({"type": "BANK", "subtype": "SAVINGS_ACCOUNT", "balance": "-212.45",
                   "currencyCode": "BRL"}),
            json!({"type": "BANK", "balance": "10", "currencyCode": "USD"}),
            json!({"type": "BANK", "balance": 1.5}),
            json!({"type": "CREDIT", "balance": "999"}),
        ];
        let out = bank_balance(&accounts);
        // 1520.35 − 212.45 = 1307.90; the automatic investment is not added.
        assert_eq!(out.total, Some(dec("1307.90")));
        assert_eq!(out.accounts, 2);
        assert_eq!(out.unreadable, 2);
        assert_eq!(bank_balance(&[]).total, None);
    }

    #[test]
    fn snapshot_document() {
        let read_at: Timestamp = "2026-12-10T23:15:00.5Z".parse().unwrap();
        let doc = build_snapshot(
            read_at,
            &json!({"status": "UPDATED"}),
            &[json!({"id": "a"})],
            &[json!({"id": "inv"})],
            &[("inv".to_string(), json!({"id": "tx", "amount": "10000"}))],
        );
        assert_eq!(doc["format"], PLUGGY_API_FORMAT);
        assert_eq!(doc["read_at"], "2026-12-10T23:15:00Z");
        assert_eq!(doc["transactions"][0]["investment_id"], "inv");
        assert_eq!(doc["transactions"][0]["transaction"]["amount"], "10000");
    }
}
