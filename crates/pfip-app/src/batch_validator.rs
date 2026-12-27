//! Deterministic validation engine for import batches (`docs/integracoes/importacao.md`).
//!
//! Runs identically for deterministic importer batches (`import_run`) and AI-read batches
//! (`import_batch_add_entries`), as well as right before `import_batch_commit`.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Span;
use jiff::civil::Date;
use pfip_domain::{
    Account, Asset, AssetKind, AssetStatus, BusinessCalendar, DomainErrorCode, EntryType, FxRate,
    LedgerEntry, NewLedgerEntry, Price, ReprocessedState, TrackingMode, assign_sequence_priority,
    canonical_decimal, compute_fingerprint, precision_match, reprocess_ledger, resolve_ptax_sell,
    validate_entry,
};
use rust_decimal::Decimal;
use serde_json::Value;

use crate::ports::{
    BatchIssue, BatchIssueSeverity, BatchValidationResult, EVENT_PAYLOAD_KEY, ImportBatchRecord,
    ImportBatchStatus, ImportDeclaredPositionRecord, ImportEntryEvent, ImportEntryRecord,
    ImportEntryStatus, OpeningReplacement, PositionReconciliation, ProposedNewAsset,
};

/// Exact tolerance for crypto / stablecoin quantity comparison (`1e-8`, Q-55).
fn crypto_qty_tolerance() -> Decimal {
    Decimal::new(1, 8)
}

/// Tolerance for opening position total cost comparison (`0.05`, Q-55).
fn opening_cost_tolerance() -> Decimal {
    Decimal::new(5, 2)
}

/// Deviation threshold (`25%`) between proposed unit price and stored market price on the same date.
fn price_deviation_threshold() -> Decimal {
    Decimal::new(25, 2)
}

fn quantity_tolerance_for_kind(kind: AssetKind) -> Decimal {
    if matches!(kind, AssetKind::Crypto | AssetKind::Stablecoin) {
        crypto_qty_tolerance()
    } else {
        Decimal::ZERO
    }
}

/// Complete read-only context required to deterministically validate an `import_batch`.
pub struct BatchValidationContext<'a> {
    pub batch: &'a ImportBatchRecord,
    pub batch_entries: &'a [ImportEntryRecord],
    pub declared_positions: &'a [ImportDeclaredPositionRecord],
    pub accounts: &'a BTreeMap<i64, Account>,
    pub assets: &'a BTreeMap<i64, Asset>,
    pub existing_entries: &'a [LedgerEntry],
    pub prices: &'a [Price],
    pub fx_rates: &'a [FxRate],
    pub committed_batches: &'a [ImportBatchRecord],
    /// Accounts touched by each prior committed batch (indexed by `batch_id`).
    pub committed_batch_accounts: &'a BTreeMap<i64, BTreeSet<i64>>,
    /// Entries belonging to other active/committed batches for cross-batch duplicate detection.
    pub other_batch_entries: &'a [ImportEntryRecord],
    pub calendar: &'a BusinessCalendar,
    pub as_of: Date,
    /// Batches validated and committed together with `batch` (`companion_batch_ids` of
    /// `import_batch_commit`). Their pending entries take part in the position checks.
    pub companions: &'a [CompanionBatch<'a>],
}

/// Another batch of a joint commit (docs/integracoes/importacao.md, "Confirmar lotes juntos").
#[derive(Debug, Clone, Copy)]
pub struct CompanionBatch<'a> {
    pub batch: &'a ImportBatchRecord,
    pub entries: &'a [ImportEntryRecord],
}

/// Output of [`validate_import_batch`]: batch-level result, updated per-entry status/issues,
/// and next batch lifecycle status.
#[derive(Debug, Clone)]
pub struct BatchValidationOutcome {
    pub validation: BatchValidationResult,
    pub entry_updates: Vec<(i64, ImportEntryStatus, Vec<BatchIssue>)>,
    pub next_status: ImportBatchStatus,
    /// How each event of this batch that depends on the position was settled, by
    /// `import_entry` id. `import_batch_commit` writes the entries from it.
    pub resolved_events: BTreeMap<i64, ResolvedEvent>,
}

/// How the validation settled an event that depends on the position of the account
/// (docs/integracoes/importacao.md, "Eventos que dependem da posição").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedEvent {
    /// `split` or `reverse_split`: the factor goes in `quantity`.
    Factor(Decimal),
    /// Transfer of a fixed income bond without cash: the whole position of the bond at the
    /// origin account goes in `quantity`, on both legs.
    WholePosition(Decimal),
    /// Asset change: the whole position of the source asset (`source_asset_ref` of the
    /// payload) leaves, `source_quantity`, and the entry's own quantity of its asset arrives
    /// with the total cost.
    AssetChange { source_quantity: Decimal },
    /// No ledger entry: the row is left out with a warning.
    LeftOut,
}

/// Payload key of the source asset of an asset change (answer to
/// `asset_change_source_missing`, or applied from the asset change map).
pub const SOURCE_ASSET_REF_PAYLOAD_KEY: &str = "source_asset_ref";

/// Payload key of the income type a lending refund replaces (answer to `refund_kind_missing`).
pub const REFUND_KIND_PAYLOAD_KEY: &str = "refund_kind";

/// Reads the [`ImportEntryEvent`] of a proposed entry payload.
pub fn payload_event(payload: &Value) -> Option<ImportEntryEvent> {
    payload
        .get(EVENT_PAYLOAD_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
}

/// Reads the source asset of an asset change from a proposed entry payload.
pub fn payload_source_asset_ref(payload: &Value) -> Option<&str> {
    payload
        .get(SOURCE_ASSET_REF_PAYLOAD_KEY)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Events whose entry only exists once the position of the account on the day is known.
fn depends_on_position(event: Option<ImportEntryEvent>) -> bool {
    matches!(
        event,
        Some(
            ImportEntryEvent::SplitCredited
                | ImportEntryEvent::ReverseSplitResulting
                | ImportEntryEvent::PositionUpdate
                | ImportEntryEvent::AssetChange
                | ImportEntryEvent::WholePositionTransfer
        )
    )
}

/// What makes two lines of an event that depends on the position the same: account,
/// date, type, asset code, quantity and event. `None` for any other line.
fn event_line_identity(payload: &Value, assets: &BTreeMap<i64, Asset>) -> Option<String> {
    let event = payload_event(payload).filter(|e| depends_on_position(Some(*e)))?;
    let parsed: NewLedgerEntry = serde_json::from_value(payload.clone()).ok()?;
    let code = payload_asset_ref(payload)
        .map(str::to_string)
        .or_else(|| {
            parsed
                .asset_id
                .and_then(|id| assets.get(&id))
                .and_then(|a| a.symbol.clone())
        })?
        .trim()
        .to_ascii_uppercase();
    Some(format!(
        "{}|{}|{}|{code}|{}|{}",
        parsed.account_id,
        parsed.date,
        parsed.entry_type.as_str(),
        parsed.quantity.map(canonical_decimal).unwrap_or_default(),
        event.as_str()
    ))
}

/// A row of the group (this batch or a companion) whose event depends on the position.
struct EventRow {
    import_entry_id: i64,
    line_no: i64,
    event: ImportEntryEvent,
    /// The proposed entry, with its asset resolved (simulated id for a new asset).
    entry: NewLedgerEntry,
    /// The source asset of an asset change, when known (simulated id for a new asset).
    source_asset_id: Option<i64>,
}

/// What the resolution decided for one [`EventRow`].
enum EventResolution {
    Resolved(ResolvedEvent),
    LeftOut { code: &'static str, reason: String },
    Blocked { code: &'static str, message: String },
}

/// Synthetic ledger ids of the legs written by event resolution, far from the ids of the
/// other synthetic entries.
const EVENT_LEG_ID_BASE: i64 = -1_000_000_000;

const CONVERSION_UPDATE_REASON: &str = "\"Atualização\" que converte o recibo de uma subscrição exercida na ação ou na cota: a subscrição já entrou no exercício";

const REPEATED_UPDATE_REASON: &str =
    "\"Atualização\" que só repete a posição da conta no dia: não muda nada";

/// The trading-code root shared by a share, its rights and its receipts (first 4 characters).
fn code_root(symbol: &str) -> String {
    symbol.trim().to_ascii_uppercase().chars().take(4).collect()
}

/// Resolves an `asset_ref` string against existing catalog assets first, then proposed `new_assets`.
/// Returns `(sim_asset_id, real_asset_id, asset_kind)`.
/// The `price_refresh` call that brings a missing dollar PTAX (phase 8, section 2.16): from 7
/// days before the entry, to cover the previous business day. `price_refresh` only asks the
/// dollar PTAX, so another currency gets no call.
fn ptax_refresh_hint(currency: &pfip_domain::Currency, date: Date) -> String {
    if currency.as_str() != "USD" {
        return String::new();
    }
    date.checked_sub(Span::new().days(7))
        .map(|from| {
            format!(
                " Busque a PTAX com `price_refresh` e `fx_from: \"{from}\"` (pode juntar `asset_ids: []` e `include_indices: false`), ou informe `fx_rate`."
            )
        })
        .unwrap_or_default()
}

/// A proposed `crypto` or `stablecoin` asset without `identifiers.coingecko_id` that the commit
/// would create: the catalog has no asset of the same kind and symbol to reuse. Its position
/// would have no price (phase 8, section 2.16).
fn lacks_coingecko_id(proposed: &ProposedNewAsset, catalog: &BTreeMap<i64, Asset>) -> bool {
    if !matches!(proposed.kind, AssetKind::Crypto | AssetKind::Stablecoin) {
        return false;
    }
    let has_id = proposed
        .identifiers
        .get("coingecko_id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.trim().is_empty());
    if has_id {
        return false;
    }
    let in_catalog = proposed.symbol.as_deref().is_some_and(|symbol| {
        catalog.values().any(|a| {
            a.kind == proposed.kind
                && a.symbol
                    .as_deref()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case(symbol.trim()))
        })
    });
    !in_catalog
}

fn resolve_asset_ref(
    raw_ref: &str,
    assets: &BTreeMap<i64, Asset>,
    new_asset_sim_ids: &BTreeMap<String, (i64, AssetKind)>,
) -> Option<(i64, Option<i64>, AssetKind)> {
    let trimmed = raw_ref.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(num_id) = trimmed.parse::<i64>()
        && let Some(asset) = assets.get(&num_id)
    {
        return Some((asset.id, Some(asset.id), asset.kind));
    }
    let upper = trimmed.to_ascii_uppercase();
    if let Some(asset) = assets.values().find(|a| {
        a.symbol
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(trimmed))
    }) {
        return Some((asset.id, Some(asset.id), asset.kind));
    }
    if let Some(asset) = assets
        .values()
        .find(|a| a.name.eq_ignore_ascii_case(trimmed))
    {
        return Some((asset.id, Some(asset.id), asset.kind));
    }
    if let Some(&(sim_id, kind)) = new_asset_sim_ids.get(&upper) {
        return Some((sim_id, None, kind));
    }
    None
}

/// Warning codes produced by deterministic importers (`import_run`). The validator never
/// produces them, so it carries them over unchanged on every revalidation.
pub const IMPORTER_WARNING_CODES: &[&str] =
    &["unparsed_line", "unmapped_institution", "skipped_line"];

/// Payload key with the statement's institution name on importer-proposed entries.
pub const INSTITUTION_NAME_PAYLOAD_KEY: &str = "institution_name";

/// Extracts the statement's institution name from a proposed entry payload when present.
pub fn payload_institution_name(payload: &Value) -> Option<&str> {
    payload
        .get(INSTITUTION_NAME_PAYLOAD_KEY)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Extracts `asset_ref` from a proposed entry payload JSON object when present.
pub fn payload_asset_ref(payload: &Value) -> Option<&str> {
    payload
        .get("asset_ref")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Returns `true` when the entry was explicitly force-included by the caller despite duplicate warning.
pub fn payload_is_force_included(payload: &Value) -> bool {
    payload
        .get("_force_include")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn synthetic_asset(sim_id: i64, proposed: &ProposedNewAsset) -> Asset {
    Asset {
        id: sim_id,
        kind: proposed.kind,
        symbol: proposed.symbol.clone(),
        name: proposed.name.clone(),
        currency: proposed.currency.clone(),
        identifiers: proposed.identifiers.clone(),
        terms: proposed.terms.clone(),
        reserved: proposed.reserved,
        price_source: proposed.price_source.clone(),
        status: AssetStatus::Active,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

fn make_blocker(
    code: &str,
    message: impl Into<String>,
    line_no: Option<i64>,
    field: Option<String>,
) -> BatchIssue {
    BatchIssue {
        code: code.to_string(),
        severity: BatchIssueSeverity::Blocker,
        message: message.into(),
        line_no,
        field,
    }
}

fn make_warning(
    code: &str,
    message: impl Into<String>,
    line_no: Option<i64>,
    field: Option<String>,
) -> BatchIssue {
    BatchIssue {
        code: code.to_string(),
        severity: BatchIssueSeverity::Warning,
        message: message.into(),
        line_no,
        field,
    }
}

struct ParsedPendingEntry {
    import_entry_id: i64,
    line_no: i64,
    entry: NewLedgerEntry,
}

/// Runs the complete deterministic validation suite over an import batch:
/// - 6 Blockers (entry validation, cumulative non-negative position, declared position reconciliation,
///   undefined asset, incompatible account tracking mode, missing FX rate)
/// - 6 Warnings (probable duplicate, period overlap, unit price deviation >25%, period gap,
///   no declared position, adjustment entry present)
/// - Opening position replacement verification (Q-55)
pub fn validate_import_batch(ctx: &BatchValidationContext<'_>) -> BatchValidationOutcome {
    let mut blockers: Vec<BatchIssue> = Vec::new();
    let mut warnings: Vec<BatchIssue> = Vec::new();
    let mut reconciliations: Vec<PositionReconciliation> = Vec::new();
    let mut opening_replacements: Vec<OpeningReplacement> = Vec::new();

    // Preserve the warnings produced by the deterministic importer: they describe the
    // document, not the batch state, and must reach the user on every revalidation.
    // The warnings that event resolution produces (marked with the `event` field) depend on
    // the position and are made again below.
    for w in &ctx.batch.validation.warnings {
        if IMPORTER_WARNING_CODES.contains(&w.code.as_str())
            && w.field.as_deref() != Some(EVENT_PAYLOAD_KEY)
        {
            warnings.push(w.clone());
        }
    }

    // Build simulated asset map combining catalog assets + proposed new_assets (negative IDs).
    let mut sim_assets: BTreeMap<i64, Asset> = ctx.assets.clone();
    let mut new_asset_sim_ids: BTreeMap<String, (i64, AssetKind)> = BTreeMap::new();
    for (idx, proposed) in ctx.batch.new_assets.iter().enumerate() {
        let sim_id = -((idx as i64) + 1);
        sim_assets.insert(sim_id, synthetic_asset(sim_id, proposed));
        new_asset_sim_ids.insert(
            proposed.asset_ref.trim().to_ascii_uppercase(),
            (sim_id, proposed.kind),
        );
        if let Some(sym) = proposed.symbol.as_deref() {
            new_asset_sim_ids
                .entry(sym.trim().to_ascii_uppercase())
                .or_insert((sim_id, proposed.kind));
        }
        if proposed.kind_uncertain {
            warnings.push(make_warning(
                "uncertain_asset_kind",
                format!(
                    "Ativo novo '{}' ficou com a classe '{}' deduzida só pelo código. Confirme ou corrija a classe em `new_assets` de `import_batch_add_entries`, com `kind_uncertain: false`.",
                    proposed.asset_ref,
                    proposed.kind.as_str()
                ),
                None,
                Some("new_assets".to_string()),
            ));
        }
        if lacks_coingecko_id(proposed, ctx.assets) {
            warnings.push(make_warning(
                "missing_coingecko_id",
                format!(
                    "Criptoativo novo '{}' sem o identificador da CoinGecko (`identifiers.coingecko_id`): sem ele, a posição fica sem cotação. Confira o identificador com o usuário e envie o ativo de novo em `new_assets` de `import_batch_add_entries`, com `identifiers.coingecko_id`.",
                    proposed.asset_ref
                ),
                None,
                Some("new_assets".to_string()),
            ));
        }
    }

    // A joint commit shares assets proposed by companion batches (first proposal wins).
    let mut next_sim_id = -((ctx.batch.new_assets.len() as i64) + 1);
    for proposed in ctx
        .companions
        .iter()
        .flat_map(|c| c.batch.new_assets.iter())
    {
        let key = proposed.asset_ref.trim().to_ascii_uppercase();
        if new_asset_sim_ids.contains_key(&key) {
            continue;
        }
        sim_assets.insert(next_sim_id, synthetic_asset(next_sim_id, proposed));
        new_asset_sim_ids.insert(key, (next_sim_id, proposed.kind));
        if let Some(sym) = proposed.symbol.as_deref() {
            new_asset_sim_ids
                .entry(sym.trim().to_ascii_uppercase())
                .or_insert((next_sim_id, proposed.kind));
        }
        next_sim_id -= 1;
    }

    // Index existing active ledger entries for duplicate checks.
    let mut existing_fingerprints: BTreeSet<String> = BTreeSet::new();
    let mut existing_external_ids: BTreeSet<(i64, String)> = BTreeSet::new();
    for e in ctx.existing_entries {
        if e.is_voided() {
            continue;
        }
        existing_fingerprints.insert(e.fingerprint.clone());
        if let Some(ext) = e.external_id.as_deref() {
            existing_external_ids.insert((e.account_id, ext.to_string()));
        }
    }

    // Index other batches' non-excluded entries for cross-batch duplicate checks.
    let mut other_batch_fingerprints: BTreeSet<String> = BTreeSet::new();
    let mut other_batch_external_ids: BTreeSet<(i64, String)> = BTreeSet::new();
    let mut other_event_lines: BTreeSet<String> = BTreeSet::new();
    for oe in ctx.other_batch_entries {
        if oe.batch_id == ctx.batch.id || oe.status == ImportEntryStatus::Excluded {
            continue;
        }
        if let Some(identity) = event_line_identity(&oe.payload, ctx.assets) {
            other_event_lines.insert(identity);
        }
        if let Ok(parsed) = serde_json::from_value::<NewLedgerEntry>(oe.payload.clone()) {
            other_batch_fingerprints.insert(compute_fingerprint(&parsed));
            if let Some(ext) = parsed.external_id {
                other_batch_external_ids.insert((parsed.account_id, ext));
            }
        }
    }

    // Index stored prices by (asset_id, date) for >25% price deviation warnings.
    let price_by_asset_date: BTreeMap<(i64, Date), Decimal> = ctx
        .prices
        .iter()
        .map(|p| ((p.asset_id, p.date), p.close))
        .collect();

    let mut seen_batch_external_ids: BTreeSet<(i64, String)> = BTreeSet::new();
    let mut entry_updates: Vec<(i64, ImportEntryStatus, Vec<BatchIssue>)> =
        Vec::with_capacity(ctx.batch_entries.len());
    let mut pending_parsed: Vec<ParsedPendingEntry> = Vec::new();
    let mut own_events: Vec<EventRow> = Vec::new();
    let mut touched_accounts: BTreeSet<i64> = BTreeSet::new();

    // ------------------------------------------------------------------------
    // Pass 1: Per-entry parsing, asset/account/FX resolution, domain checks,
    //         and duplicate detection.
    // ------------------------------------------------------------------------
    for ie in ctx.batch_entries {
        if ie.status == ImportEntryStatus::Excluded {
            entry_updates.push((ie.id, ImportEntryStatus::Excluded, Vec::new()));
            continue;
        }

        let mut row_issues: Vec<BatchIssue> = Vec::new();
        let mut row_has_blocker = false;

        let mut parsed: NewLedgerEntry = match serde_json::from_value(ie.payload.clone()) {
            Ok(e) => e,
            Err(err) => {
                let issue = make_blocker(
                    "entry_validation_failed",
                    format!(
                        "Linha {}: estrutura de lançamento inválida: {err}",
                        ie.line_no
                    ),
                    Some(ie.line_no),
                    None,
                );
                blockers.push(issue.clone());
                row_issues.push(issue);
                entry_updates.push((ie.id, ImportEntryStatus::Pending, row_issues));
                continue;
            }
        };

        touched_accounts.insert(parsed.account_id);

        // 1. Account check & tracking mode compatibility
        let account = match ctx.accounts.get(&parsed.account_id) {
            Some(acct) => Some(acct),
            None => {
                let message = match payload_institution_name(&ie.payload) {
                    Some(inst) if parsed.account_id <= 0 => format!(
                        "Linha {}: nenhuma conta para a instituição '{inst}'. Informe `institution_map` em `import_run` (nome da instituição → conta).",
                        ie.line_no
                    ),
                    _ => format!(
                        "Linha {}: conta {} não encontrada no cadastro.",
                        ie.line_no, parsed.account_id
                    ),
                };
                let issue = make_blocker(
                    "account_not_found",
                    message,
                    Some(ie.line_no),
                    Some("account_id".to_string()),
                );
                blockers.push(issue.clone());
                row_issues.push(issue);
                row_has_blocker = true;
                None
            }
        };

        if let Some(cp_id) = parsed.counterpart_account_id
            && !ctx.accounts.contains_key(&cp_id)
        {
            let issue = make_blocker(
                "account_not_found",
                format!(
                    "Linha {}: conta de contraparte {cp_id} não encontrada no cadastro.",
                    ie.line_no
                ),
                Some(ie.line_no),
                Some("counterpart_account_id".to_string()),
            );
            blockers.push(issue.clone());
            row_issues.push(issue);
            row_has_blocker = true;
        }

        if let Some(acct) = account
            && acct.tracking_mode == TrackingMode::Balance
            && !parsed.entry_type.allowed_in_balance_account()
        {
            let issue = make_blocker(
                "incompatible_account_mode",
                format!(
                    "Linha {}: o tipo '{}' não é compatível com a conta '{}' (modo saldo).",
                    ie.line_no,
                    parsed.entry_type.as_str(),
                    acct.name
                ),
                Some(ie.line_no),
                Some("type".to_string()),
            );
            blockers.push(issue.clone());
            row_issues.push(issue);
            row_has_blocker = true;
        }

        // 2. Asset resolution (catalog or proposed new_assets)
        let mut is_new_asset = false;
        let mut asset_undefined = false;
        if let Some(aid) = parsed.asset_id {
            if !ctx.assets.contains_key(&aid) {
                let issue = make_blocker(
                    "undefined_asset",
                    format!(
                        "Linha {}: ativo #{aid} não existe no catálogo nem em `new_assets`.",
                        ie.line_no
                    ),
                    Some(ie.line_no),
                    Some("asset_id".to_string()),
                );
                blockers.push(issue.clone());
                row_issues.push(issue);
                row_has_blocker = true;
                asset_undefined = true;
            }
        } else if let Some(raw_ref) = payload_asset_ref(&ie.payload) {
            if let Some((sim_id, real_id, _kind)) =
                resolve_asset_ref(raw_ref, ctx.assets, &new_asset_sim_ids)
            {
                parsed.asset_id = Some(sim_id);
                is_new_asset = real_id.is_none();
            } else {
                let issue = make_blocker(
                    "undefined_asset",
                    format!(
                        "Linha {}: ativo '{raw_ref}' não existe no catálogo e não foi definido em `new_assets`.",
                        ie.line_no
                    ),
                    Some(ie.line_no),
                    Some("asset_ref".to_string()),
                );
                blockers.push(issue.clone());
                row_issues.push(issue);
                row_has_blocker = true;
                asset_undefined = true;
            }
        }

        // 3. Missing FX rate check for foreign currency
        let mut fx_missing = false;
        if !parsed.currency.is_brl() {
            match parsed.fx_rate {
                Some(rate) if rate > Decimal::ZERO => {}
                None => {
                    if let Some((ptax_sell, _)) =
                        resolve_ptax_sell(&parsed.currency, parsed.date, ctx.fx_rates, ctx.calendar)
                    {
                        parsed.fx_rate = Some(ptax_sell);
                    } else {
                        let issue = make_blocker(
                            "missing_fx_rate",
                            format!(
                                "Linha {}: lançamento em moeda estrangeira ({}) em {} sem taxa PTAX cadastrada.{}",
                                ie.line_no,
                                parsed.currency,
                                parsed.date,
                                ptax_refresh_hint(&parsed.currency, parsed.date)
                            ),
                            Some(ie.line_no),
                            Some("fx_rate".to_string()),
                        );
                        blockers.push(issue.clone());
                        row_issues.push(issue);
                        row_has_blocker = true;
                        fx_missing = true;
                    }
                }
                Some(_) => {
                    let issue = make_blocker(
                        "missing_fx_rate",
                        format!(
                            "Linha {}: taxa de câmbio PTAX para {} deve ser positiva.",
                            ie.line_no, parsed.currency
                        ),
                        Some(ie.line_no),
                        Some("fx_rate".to_string()),
                    );
                    blockers.push(issue.clone());
                    row_issues.push(issue);
                    row_has_blocker = true;
                    fx_missing = true;
                }
            }
        }

        // 4. A transfer leg without counterpart: the other side is missing from the file,
        //    or its institution has no account (docs/integracoes/importacao.md).
        let unpaired_transfer = matches!(
            parsed.entry_type,
            EntryType::TransferOut | EntryType::TransferIn
        ) && parsed.counterpart_account_id.is_none();
        if unpaired_transfer {
            let issue = make_blocker(
                "unpaired_transfer",
                format!(
                    "Linha {}: transferência sem a conta de contraparte. O outro lado (mesma data, mesmo ativo e mesma quantidade) não está no lote, ou a instituição dele não tem conta. Informe `counterpart_account_id` ou lance o outro lado à mão.",
                    ie.line_no
                ),
                Some(ie.line_no),
                Some("counterpart_account_id".to_string()),
            );
            blockers.push(issue.clone());
            row_issues.push(issue);
            row_has_blocker = true;
        }

        // 5. Information the file does not bring: the user answers in `answers` of
        //    `import_batch_add_entries` (docs/integracoes/importacao.md, "Responder aos
        //    bloqueios"), and the source of an asset change.
        let event = payload_event(&ie.payload);
        let (awaiting_answer, source_asset_id) = event_answer_check(
            event,
            &parsed,
            &ie.payload,
            ie.line_no,
            asset_undefined,
            ctx.assets,
            &new_asset_sim_ids,
        );
        if let Some(issue) = &awaiting_answer {
            blockers.push(issue.clone());
            row_issues.push(issue.clone());
            row_has_blocker = true;
        }

        // 6. Domain entry validation (`pfip_domain::validate_entry`)
        if let Some(acct) = account
            && !asset_undefined
            && !fx_missing
            && !unpaired_transfer
            && awaiting_answer.is_none()
            && !(acct.tracking_mode == TrackingMode::Balance
                && !parsed.entry_type.allowed_in_balance_account())
        {
            let resolved_asset = parsed.asset_id.and_then(|aid| sim_assets.get(&aid));
            if let Err(domain_err) = validate_entry(&parsed, acct, resolved_asset, ctx.as_of) {
                let issue = make_blocker(
                    "entry_validation_failed",
                    format!("Linha {}: {}", ie.line_no, domain_err.message),
                    Some(ie.line_no),
                    domain_err.field,
                );
                blockers.push(issue.clone());
                row_issues.push(issue);
                row_has_blocker = true;
            }
        }

        // 7. Probable duplicate detection (Warning #1)
        let force_include = payload_is_force_included(&ie.payload);
        let fp = compute_fingerprint(&parsed);
        let dup_by_fp = !is_new_asset
            && (existing_fingerprints.contains(&fp) || other_batch_fingerprints.contains(&fp));
        let dup_by_ext = parsed.external_id.as_deref().is_some_and(|ext| {
            let key = (parsed.account_id, ext.to_string());
            existing_external_ids.contains(&key)
                || other_batch_external_ids.contains(&key)
                || seen_batch_external_ids.contains(&key)
        });
        if let Some(ext) = parsed.external_id.as_deref() {
            seen_batch_external_ids.insert((parsed.account_id, ext.to_string()));
        }

        // An event that depends on the position only becomes an entry on commit: it is
        // compared with the lines of the other batches.
        let dup_by_event = event_line_identity(&ie.payload, ctx.assets)
            .is_some_and(|identity| other_event_lines.contains(&identity));

        let is_duplicate = dup_by_fp || dup_by_ext || dup_by_event;
        if is_duplicate && !force_include {
            let reason = if dup_by_ext {
                "mesmo external_id"
            } else if dup_by_event {
                "mesma linha de evento em outro lote"
            } else {
                "mesma impressão digital (fingerprint)"
            };
            let warn = make_warning(
                "probable_duplicate",
                format!(
                    "Linha {}: duplicata provável detectada ({reason}); ignorada na confirmação salvo liberação explícita.",
                    ie.line_no
                ),
                Some(ie.line_no),
                None,
            );
            warnings.push(warn.clone());
            row_issues.push(warn);
            entry_updates.push((ie.id, ImportEntryStatus::Duplicate, row_issues));
            continue;
        } else if is_duplicate && force_include {
            let warn = make_warning(
                "probable_duplicate",
                format!(
                    "Linha {}: duplicata provável liberada explicitamente para inclusão.",
                    ie.line_no
                ),
                Some(ie.line_no),
                None,
            );
            warnings.push(warn.clone());
            row_issues.push(warn);
        }

        // Warning #3: Unit price > 25% away from stored market price on the same date
        if !is_new_asset
            && let (Some(aid), Some(up)) = (parsed.asset_id, parsed.unit_price)
            && up > Decimal::ZERO
            && let Some(&market_close) = price_by_asset_date.get(&(aid, parsed.date))
            && market_close > Decimal::ZERO
        {
            let diff_ratio = (up - market_close).abs() / market_close;
            if diff_ratio > price_deviation_threshold() {
                let pct = (diff_ratio * Decimal::from(100)).round_dp(2);
                let warn = make_warning(
                    "price_deviation",
                    format!(
                        "Linha {}: preço unitário ({}) difere {}% da cotação registrada ({}) em {}.",
                        ie.line_no,
                        canonical_decimal(up),
                        canonical_decimal(pct),
                        canonical_decimal(market_close),
                        parsed.date
                    ),
                    Some(ie.line_no),
                    Some("unit_price".to_string()),
                );
                warnings.push(warn.clone());
                row_issues.push(warn);
            }
        }

        // Warning #6: Adjustment entry present
        if parsed.entry_type == EntryType::Adjustment {
            let warn = make_warning(
                "adjustment_present",
                format!(
                    "Linha {}: o lote contém um lançamento do tipo 'adjustment' que exige conferência.",
                    ie.line_no
                ),
                Some(ie.line_no),
                Some("type".to_string()),
            );
            warnings.push(warn.clone());
            row_issues.push(warn);
        }

        if !row_has_blocker {
            match event {
                Some(event) if depends_on_position(Some(event)) => own_events.push(EventRow {
                    import_entry_id: ie.id,
                    line_no: ie.line_no,
                    event,
                    entry: parsed,
                    source_asset_id,
                }),
                _ => pending_parsed.push(ParsedPendingEntry {
                    import_entry_id: ie.id,
                    line_no: ie.line_no,
                    entry: parsed,
                }),
            }
        }

        entry_updates.push((ie.id, ImportEntryStatus::Pending, row_issues));
    }

    // ------------------------------------------------------------------------
    // Pass 2: Opening position replacement detection (Q-55)
    // ------------------------------------------------------------------------
    let mut replaced_opening_ids: BTreeSet<i64> = BTreeSet::new();
    for opening in ctx
        .existing_entries
        .iter()
        .filter(|e| !e.is_voided() && e.entry_type == EntryType::OpeningPosition)
    {
        let Some(aid) = opening.asset_id else {
            continue;
        };
        let Some(account) = ctx.accounts.get(&opening.account_id) else {
            continue;
        };
        let Some(asset) = ctx.assets.get(&aid) else {
            continue;
        };

        let has_older_batch_entry = pending_parsed.iter().any(|p| {
            p.entry.account_id == opening.account_id
                && p.entry.asset_id == Some(aid)
                && p.entry.date < opening.date
        });
        if !has_older_batch_entry {
            continue;
        }

        // Replay all existing + pending batch entries for (account_id, asset_id) strictly before opening.date.
        let mut hist_entries: Vec<LedgerEntry> = ctx
            .existing_entries
            .iter()
            .filter(|e| {
                !e.is_voided()
                    && e.id != opening.id
                    && e.account_id == opening.account_id
                    && e.asset_id == Some(aid)
                    && e.date < opening.date
            })
            .cloned()
            .collect();

        for (idx, p) in pending_parsed.iter().enumerate() {
            if p.entry.account_id == opening.account_id
                && p.entry.asset_id == Some(aid)
                && p.entry.date < opening.date
            {
                hist_entries.push(synthetic_ledger_entry(
                    -((idx as i64) + 1),
                    &p.entry,
                    assign_sequence_priority(p.entry.entry_type) as i64,
                ));
            }
        }

        let (computed_quantity, computed_cost) =
            match reprocess_ledger(&hist_entries, ctx.accounts, &sim_assets, None) {
                Ok(state) => {
                    let qty = state
                        .position(opening.account_id, aid)
                        .map(|p| p.quantity.value())
                        .unwrap_or(Decimal::ZERO);
                    let cost = state
                        .holding(aid, account.jurisdiction)
                        .map(|h| h.total_cost)
                        .unwrap_or(Decimal::ZERO);
                    (qty, cost)
                }
                Err(_) => (Decimal::ZERO, Decimal::ZERO),
            };

        let opening_quantity = opening.quantity.unwrap_or(Decimal::ZERO);
        let opening_cost = opening
            .gross_amount
            .unwrap_or_else(|| opening_quantity * opening.unit_price.unwrap_or(Decimal::ZERO))
            + opening.fees.unwrap_or(Decimal::ZERO);

        let qty_tol = quantity_tolerance_for_kind(asset.kind);
        let cost_tol = opening_cost_tolerance();
        let quantity_matches = (computed_quantity - opening_quantity).abs() <= qty_tol;
        let cost_matches = (computed_cost - opening_cost).abs() <= cost_tol;

        opening_replacements.push(OpeningReplacement {
            entry_id: opening.id,
            account_id: opening.account_id,
            asset_id: aid,
            opening_date: opening.date,
            opening_quantity,
            opening_cost,
            computed_quantity,
            computed_cost,
            quantity_matches,
            cost_matches,
        });

        if !quantity_matches {
            blockers.push(make_blocker(
                "opening_position_quantity_mismatch",
                format!(
                    "Histórico anterior à posição inicial #{} do ativo '{}' na conta '{}' produz quantidade {}, mas a posição inicial registra {}.",
                    opening.id,
                    asset.symbol.as_deref().unwrap_or(&asset.name),
                    account.name,
                    canonical_decimal(computed_quantity),
                    canonical_decimal(opening_quantity)
                ),
                None,
                Some("quantity".to_string()),
            ));
        } else {
            replaced_opening_ids.insert(opening.id);
            if !cost_matches {
                warnings.push(make_warning(
                    "opening_position_cost_mismatch",
                    format!(
                        "Histórico anterior à posição inicial #{} do ativo '{}' bate em quantidade ({}), mas o custo difere (histórico: {}, posição inicial: {}).",
                        opening.id,
                        asset.symbol.as_deref().unwrap_or(&asset.name),
                        canonical_decimal(computed_quantity),
                        canonical_decimal(computed_cost),
                        canonical_decimal(opening_cost)
                    ),
                    None,
                    Some("cost".to_string()),
                ));
            }
        }
    }

    // ------------------------------------------------------------------------
    // Pass 3: Combined chronological replay for cumulative non-negative position
    // ------------------------------------------------------------------------
    let (companion_plain, companion_events) =
        companion_rows(ctx, &new_asset_sim_ids, pending_parsed.len());

    // Events that depend on the position, of this batch and of the companions, in date
    // order against the position before each of them.
    let mut event_base: Vec<LedgerEntry> = ctx
        .existing_entries
        .iter()
        .filter(|e| !e.is_voided() && !replaced_opening_ids.contains(&e.id))
        .cloned()
        .chain(companion_plain.iter().cloned())
        .collect();
    let own_count = companion_plain.len();
    for (idx, p) in pending_parsed.iter().enumerate() {
        event_base.push(synthetic_ledger_entry(
            -((own_count + idx) as i64) - 1 - 500_000_000,
            &p.entry,
            assign_sequence_priority(p.entry.entry_type) as i64,
        ));
    }
    let mut all_events: Vec<&EventRow> = own_events.iter().chain(companion_events.iter()).collect();
    all_events.sort_by_key(|e| (e.entry.date, e.line_no, e.import_entry_id));
    let (resolutions, event_legs) = resolve_events(ctx, &event_base, &sim_assets, &all_events);

    let mut resolved_events: BTreeMap<i64, ResolvedEvent> = BTreeMap::new();
    for row in &own_events {
        let Some(resolution) = resolutions.get(&row.import_entry_id) else {
            continue;
        };
        let issue = match resolution {
            EventResolution::Resolved(resolved) => {
                resolved_events.insert(row.import_entry_id, resolved.clone());
                None
            }
            EventResolution::LeftOut { code, reason } => {
                resolved_events.insert(row.import_entry_id, ResolvedEvent::LeftOut);
                let message = if *code == "skipped_line" {
                    format!("Linha {} deixada de fora do lote: {reason}.", row.line_no)
                } else {
                    format!("Linha {}: {reason}", row.line_no)
                };
                let warn = make_warning(
                    code,
                    message,
                    Some(row.line_no),
                    Some(EVENT_PAYLOAD_KEY.to_string()),
                );
                warnings.push(warn.clone());
                Some(warn)
            }
            EventResolution::Blocked { code, message } => {
                let issue = make_blocker(
                    code,
                    format!("Linha {}: {message}", row.line_no),
                    Some(row.line_no),
                    Some("quantity".to_string()),
                );
                blockers.push(issue.clone());
                Some(issue)
            }
        };
        if let Some(issue) = issue
            && let Some((_, _, issues)) = entry_updates
                .iter_mut()
                .find(|(id, _, _)| *id == row.import_entry_id)
        {
            issues.push(issue);
        }
    }

    let companion_entries: Vec<LedgerEntry> = companion_plain
        .iter()
        .cloned()
        .chain(event_legs.iter().cloned())
        .collect();
    let mut combined: Vec<LedgerEntry> = ctx
        .existing_entries
        .iter()
        .filter(|e| !e.is_voided() && !replaced_opening_ids.contains(&e.id))
        .cloned()
        .chain(companion_entries.iter().cloned())
        .collect();

    let mut ordered_pending: Vec<&ParsedPendingEntry> = pending_parsed.iter().collect();
    ordered_pending.sort_by_key(|p| {
        (
            p.entry.date,
            assign_sequence_priority(p.entry.entry_type),
            p.line_no,
            p.import_entry_id,
        )
    });

    for (idx, p) in ordered_pending.iter().enumerate() {
        combined.push(synthetic_ledger_entry(
            -((idx as i64) + 1),
            &p.entry,
            assign_sequence_priority(p.entry.entry_type) as i64,
        ));
    }

    let combined_ok = match reprocess_ledger(&combined, ctx.accounts, &sim_assets, None) {
        Ok(_) => true,
        Err(domain_err) => {
            if domain_err.code == DomainErrorCode::InsufficientPosition {
                // Attempt to attribute to a specific batch line by stepping pending entries.
                let failing_line = find_failing_batch_line(
                    &ordered_pending,
                    ctx,
                    &sim_assets,
                    &replaced_opening_ids,
                    &companion_entries,
                );
                let issue = make_blocker(
                    "insufficient_position",
                    domain_err.message,
                    failing_line,
                    Some("quantity".to_string()),
                );
                if let Some(ln) = failing_line
                    && let Some((_, _, issues)) = entry_updates.iter_mut().find(|(id, _, _)| {
                        ordered_pending
                            .iter()
                            .any(|p| p.import_entry_id == *id && p.line_no == ln)
                    })
                {
                    issues.push(issue.clone());
                }
                blockers.push(issue);
            } else {
                blockers.push(make_blocker(
                    "entry_validation_failed",
                    domain_err.message,
                    None,
                    domain_err.field,
                ));
            }
            false
        }
    };

    // ------------------------------------------------------------------------
    // Pass 4: Declared position reconciliation (Blocker #3)
    // ------------------------------------------------------------------------
    if ctx.declared_positions.is_empty() {
        if !pending_parsed.is_empty() {
            warnings.push(make_warning(
                "no_declared_position",
                "O documento não informou posição final declarada; não foi possível realizar conferência de posição.",
                None,
                None,
            ));
        }
    } else if combined_ok {
        let mut states_by_date: BTreeMap<Date, ReprocessedState> = BTreeMap::new();
        let from_institution =
            ctx.batch.importer.as_deref() == Some(crate::pluggy::PLUGGY_API_IMPORTER);
        for dp in ctx.declared_positions {
            let resolved = resolve_asset_ref(&dp.asset_ref, ctx.assets, &new_asset_sim_ids);
            let Some((sim_asset_id, real_asset_id, kind)) = resolved else {
                blockers.push(make_blocker(
                    "undefined_asset",
                    format!(
                        "Posição declarada referencia o ativo '{}', que não existe no catálogo nem em `new_assets`.",
                        dp.asset_ref
                    ),
                    None,
                    Some("asset_ref".to_string()),
                ));
                reconciliations.push(PositionReconciliation {
                    account_id: dp.account_id,
                    asset_ref: dp.asset_ref.clone(),
                    asset_id: None,
                    date: dp.date,
                    expected_quantity: Decimal::ZERO,
                    declared_quantity: dp.quantity,
                    difference: -dp.quantity,
                    matches: false,
                });
                continue;
            };

            let state = match states_by_date.entry(dp.date) {
                std::collections::btree_map::Entry::Occupied(occ) => occ.into_mut(),
                std::collections::btree_map::Entry::Vacant(vac) => {
                    let computed =
                        reprocess_ledger(&combined, ctx.accounts, &sim_assets, Some(dp.date))
                            .unwrap_or_default();
                    vac.insert(computed)
                }
            };

            let expected_quantity = state
                .position(dp.account_id, sim_asset_id)
                .map(|p| p.quantity.value())
                .unwrap_or(Decimal::ZERO);
            let difference = expected_quantity - dp.quantity;
            let tol = quantity_tolerance_for_kind(kind);
            // The institution rounds or cuts the quantity it reports through the Open Finance
            // (`fase-9-open-finance.md`, section 2.14).
            let matches = difference.abs() <= tol
                || (from_institution && precision_match(dp.quantity, expected_quantity));

            reconciliations.push(PositionReconciliation {
                account_id: dp.account_id,
                asset_ref: dp.asset_ref.clone(),
                asset_id: real_asset_id,
                date: dp.date,
                expected_quantity,
                declared_quantity: dp.quantity,
                difference,
                matches,
            });

            if !matches {
                blockers.push(make_blocker(
                    "position_mismatch",
                    format!(
                        "Divergência na conferência de posição para '{}' (conta #{}) em {}: esperado {}, declarado {} (diferença {}).",
                        dp.asset_ref,
                        dp.account_id,
                        dp.date,
                        canonical_decimal(expected_quantity),
                        canonical_decimal(dp.quantity),
                        canonical_decimal(difference)
                    ),
                    None,
                    Some("quantity".to_string()),
                ));
            }
        }
    }

    // ------------------------------------------------------------------------
    // Pass 5: Period overlap (Warning #2) and Period gap (Warning #4)
    // ------------------------------------------------------------------------
    let batch_start = ctx
        .batch
        .period_start
        .or_else(|| pending_parsed.iter().map(|p| p.entry.date).min());
    let batch_end = ctx
        .batch
        .period_end
        .or_else(|| pending_parsed.iter().map(|p| p.entry.date).max());

    if let (Some(b_start), Some(b_end)) = (batch_start, batch_end) {
        for other in ctx.committed_batches {
            if other.id == ctx.batch.id || other.status != ImportBatchStatus::Committed {
                continue;
            }
            let shares_account = ctx
                .committed_batch_accounts
                .get(&other.id)
                .is_some_and(|accts| accts.iter().any(|a| touched_accounts.contains(a)));
            if !shares_account {
                continue;
            }
            if let (Some(o_start), Some(o_end)) = (other.period_start, other.period_end)
                && b_start <= o_end
                && o_start <= b_end
            {
                warnings.push(make_warning(
                    "period_overlap",
                    format!(
                        "Sobreposição de período ({b_start} a {b_end}) com o lote confirmado #{} ({o_start} a {o_end}).",
                        other.id
                    ),
                    None,
                    None,
                ));
            }
        }

        // Period gap: for each touched account, check latest committed batch ending before b_start.
        for &acct_id in &touched_accounts {
            let last_end = ctx
                .committed_batches
                .iter()
                .filter(|b| b.id != ctx.batch.id && b.status == ImportBatchStatus::Committed)
                .filter(|b| {
                    ctx.committed_batch_accounts
                        .get(&b.id)
                        .is_some_and(|set| set.contains(&acct_id))
                })
                .filter_map(|b| b.period_end)
                .filter(|&end| end < b_start)
                .max();
            if let Some(prev_end) = last_end
                && let Ok(expected_next) = prev_end.checked_add(Span::new().days(1))
                && b_start > expected_next
            {
                warnings.push(make_warning(
                    "period_gap",
                    format!(
                        "Lacuna de período na conta #{acct_id}: último lote confirmado encerrou em {prev_end}, mas este lote inicia em {b_start}."
                    ),
                    None,
                    None,
                ));
            }
        }
    }

    let has_any_entries = !ctx.batch_entries.is_empty();
    let valid_for_commit = has_any_entries && blockers.is_empty();

    let next_status = match ctx.batch.status {
        ImportBatchStatus::Draft | ImportBatchStatus::Validated => {
            if valid_for_commit {
                ImportBatchStatus::Validated
            } else {
                ImportBatchStatus::Draft
            }
        }
        other => other,
    };

    BatchValidationOutcome {
        validation: BatchValidationResult {
            valid_for_commit,
            blockers,
            warnings,
            reconciliations,
            opening_replacements,
            unresolved_divergence: ctx.batch.validation.unresolved_divergence,
        },
        entry_updates,
        next_status,
        resolved_events,
    }
}

fn find_failing_batch_line(
    ordered_pending: &[&ParsedPendingEntry],
    ctx: &BatchValidationContext<'_>,
    sim_assets: &BTreeMap<i64, Asset>,
    replaced_opening_ids: &BTreeSet<i64>,
    companion_entries: &[LedgerEntry],
) -> Option<i64> {
    let base: Vec<LedgerEntry> = ctx
        .existing_entries
        .iter()
        .filter(|e| !e.is_voided() && !replaced_opening_ids.contains(&e.id))
        .cloned()
        .chain(companion_entries.iter().cloned())
        .collect();
    // When the register plus the companion batches already fail, no line of this batch
    // can be singled out.
    if !companion_entries.is_empty()
        && let Err(err) = reprocess_ledger(&base, ctx.accounts, sim_assets, None)
        && err.code == DomainErrorCode::InsufficientPosition
    {
        return None;
    }

    let mut running = base;
    for (idx, p) in ordered_pending.iter().enumerate() {
        running.push(synthetic_ledger_entry(
            -((idx as i64) + 1),
            &p.entry,
            assign_sequence_priority(p.entry.entry_type) as i64,
        ));
        if let Err(err) = reprocess_ledger(&running, ctx.accounts, sim_assets, None)
            && err.code == DomainErrorCode::InsufficientPosition
        {
            return Some(p.line_no);
        }
    }
    None
}

/// Pending entries of the companion batches of a joint commit: plain entries as synthetic
/// ledger entries with ids after this batch's own (`own_count`), and the events that depend
/// on the position apart. Rows the companion cannot commit (no account, undefined asset,
/// missing FX rate, missing answer, unreadable payload) are left to its own validation.
fn companion_rows(
    ctx: &BatchValidationContext<'_>,
    new_asset_sim_ids: &BTreeMap<String, (i64, AssetKind)>,
    own_count: usize,
) -> (Vec<LedgerEntry>, Vec<EventRow>) {
    let mut plain = Vec::new();
    let mut events = Vec::new();
    for ie in ctx.companions.iter().flat_map(|c| c.entries.iter()) {
        if ie.status != ImportEntryStatus::Pending {
            continue;
        }
        let Ok(mut parsed) = serde_json::from_value::<NewLedgerEntry>(ie.payload.clone()) else {
            continue;
        };
        if !ctx.accounts.contains_key(&parsed.account_id) {
            continue;
        }
        if parsed.asset_id.is_none()
            && let Some(raw_ref) = payload_asset_ref(&ie.payload)
        {
            match resolve_asset_ref(raw_ref, ctx.assets, new_asset_sim_ids) {
                Some((sim_id, _, _)) => parsed.asset_id = Some(sim_id),
                None => continue,
            }
        }
        if !parsed.currency.is_brl() && parsed.fx_rate.is_none() {
            match resolve_ptax_sell(&parsed.currency, parsed.date, ctx.fx_rates, ctx.calendar) {
                Some((rate, _)) => parsed.fx_rate = Some(rate),
                None => continue,
            }
        }
        let event = payload_event(&ie.payload);
        let (awaiting_answer, source_asset_id) = event_answer_check(
            event,
            &parsed,
            &ie.payload,
            ie.line_no,
            false,
            ctx.assets,
            new_asset_sim_ids,
        );
        if awaiting_answer.is_some() {
            continue;
        }
        match event {
            Some(event) if depends_on_position(Some(event)) => events.push(EventRow {
                import_entry_id: ie.id,
                line_no: ie.line_no,
                event,
                entry: parsed,
                source_asset_id,
            }),
            _ => {
                let id = -((own_count + plain.len()) as i64) - 1;
                plain.push(synthetic_ledger_entry(
                    id,
                    &parsed,
                    assign_sequence_priority(parsed.entry_type) as i64,
                ));
            }
        }
    }
    (plain, events)
}

/// The blocker of a row that waits for information the file does not bring, and the
/// source asset of an asset change when the payload names one
/// (docs/integracoes/importacao.md, "Responder aos bloqueios").
fn event_answer_check(
    event: Option<ImportEntryEvent>,
    parsed: &NewLedgerEntry,
    payload: &Value,
    line_no: i64,
    asset_undefined: bool,
    assets: &BTreeMap<i64, Asset>,
    new_asset_sim_ids: &BTreeMap<String, (i64, AssetKind)>,
) -> (Option<BatchIssue>, Option<i64>) {
    let blocker = |code: &str, message: String, field: &str| {
        Some(make_blocker(
            code,
            message,
            Some(line_no),
            Some(field.to_string()),
        ))
    };
    match event {
        Some(ImportEntryEvent::SubscriptionExercised) => {
            let amount_missing = parsed.gross_amount.is_none_or(|g| g <= Decimal::ZERO);
            let asset_missing = parsed.asset_id.is_none()
                && payload_asset_ref(payload).is_none()
                && !asset_undefined;
            let issue = match (amount_missing, asset_missing) {
                (false, false) => None,
                (true, false) => blocker(
                    "subscription_amount_missing",
                    format!(
                        "Linha {line_no}: subscrição exercida sem o valor pago, que o arquivo não traz. Pergunte ao usuário e responda em `answers` de `import_batch_add_entries`, com `gross_amount`."
                    ),
                    "gross_amount",
                ),
                (_, true) => blocker(
                    "subscription_amount_missing",
                    format!(
                        "Linha {line_no}: subscrição exercida sem o valor pago nem o ativo subscrito: a conversão do recibo não está no arquivo. Pergunte ao usuário e responda em `answers` de `import_batch_add_entries`, com `gross_amount` e `asset_ref`."
                    ),
                    "gross_amount",
                ),
            };
            (issue, None)
        }
        Some(ImportEntryEvent::LendingRefund) => {
            let missing = payload
                .get(REFUND_KIND_PAYLOAD_KEY)
                .and_then(Value::as_str)
                .is_none();
            let issue = if missing {
                blocker(
                    "refund_kind_missing",
                    format!(
                        "Linha {line_no}: reembolso de provento pago durante o aluguel de ações, sem dizer se substitui dividendo ou JCP. Pergunte ao usuário e responda em `answers` de `import_batch_add_entries`, com `refund_kind`."
                    ),
                    REFUND_KIND_PAYLOAD_KEY,
                )
            } else {
                None
            };
            (issue, None)
        }
        Some(ImportEntryEvent::AssetChange | ImportEntryEvent::PositionUpdate) => {
            match payload_source_asset_ref(payload) {
                Some(raw) => match resolve_asset_ref(raw, assets, new_asset_sim_ids) {
                    Some((sim_id, _, _)) => (None, Some(sim_id)),
                    None => (
                        blocker(
                            "asset_change_source_missing",
                            format!(
                                "Linha {line_no}: o ativo de origem '{raw}' não existe no catálogo nem em `new_assets`. Informe o código certo em `answers` de `import_batch_add_entries`, com `source_asset_ref`."
                            ),
                            SOURCE_ASSET_REF_PAYLOAD_KEY,
                        ),
                        None,
                    ),
                },
                None if event == Some(ImportEntryEvent::AssetChange) => {
                    let new_code = payload_asset_ref(payload)
                        .map(str::to_string)
                        .or_else(|| {
                            parsed
                                .asset_id
                                .and_then(|aid| assets.get(&aid))
                                .and_then(|a| a.symbol.clone())
                        })
                        .unwrap_or_else(|| "novo".to_string());
                    (
                        blocker(
                            "asset_change_source_missing",
                            asset_change_source_message(line_no, &new_code),
                            SOURCE_ASSET_REF_PAYLOAD_KEY,
                        ),
                        None,
                    )
                }
                None => (None, None),
            }
        }
        _ => (None, None),
    }
}

fn asset_change_source_message(line_no: i64, new_asset: &str) -> String {
    format!(
        "Linha {line_no}: mudança de código, fusão ou incorporação para o ativo '{new_asset}', e o arquivo não diz de qual ativo. Pergunte ao usuário o ativo de origem e responda em `answers` de `import_batch_add_entries`, com `source_asset_ref`. Se o ativo de origem foi comprado noutro lote ainda não confirmado, confirme os lotes juntos."
    )
}

/// Settles the events that depend on the position, in date order. Each one sees the
/// position of the account before it: `base` (register, plain entries of the group) plus
/// the legs of the events settled before it. Returns the decision per `import_entry` id and
/// the ledger legs of the settled events, as synthetic entries.
fn resolve_events(
    ctx: &BatchValidationContext<'_>,
    base: &[LedgerEntry],
    sim_assets: &BTreeMap<i64, Asset>,
    events: &[&EventRow],
) -> (BTreeMap<i64, EventResolution>, Vec<LedgerEntry>) {
    let mut decisions: BTreeMap<i64, EventResolution> = BTreeMap::new();
    let mut legs: Vec<LedgerEntry> = Vec::new();
    let mut matched_subscriptions: BTreeSet<i64> = BTreeSet::new();
    let symbol_of = |asset_id: Option<i64>| {
        asset_id
            .and_then(|id| sim_assets.get(&id))
            .and_then(|a| a.symbol.clone())
            .unwrap_or_default()
    };

    for row in events {
        let date = row.entry.date;
        let priority = assign_sequence_priority(row.entry.entry_type);
        // Both legs of a whole-position transfer read the origin at the time it leaves, after
        // what entered it that day.
        let cutoff = if row.event == ImportEntryEvent::WholePositionTransfer {
            assign_sequence_priority(EntryType::TransferOut)
        } else {
            priority
        };
        let before: Vec<LedgerEntry> = base
            .iter()
            .chain(legs.iter())
            .filter(|e| {
                e.date < date || (e.date == date && assign_sequence_priority(e.entry_type) < cutoff)
            })
            .cloned()
            .collect();
        let state = match reprocess_ledger(&before, ctx.accounts, sim_assets, None) {
            Ok(state) => state,
            Err(err) => {
                decisions.insert(
                    row.import_entry_id,
                    EventResolution::Blocked {
                        code: "insufficient_position",
                        message: format!(
                            "não foi possível calcular a posição da conta em {date}, de que o evento depende: {}",
                            err.message
                        ),
                    },
                );
                continue;
            }
        };
        let position = |asset_id: Option<i64>| {
            asset_id
                .and_then(|aid| state.position(row.entry.account_id, aid))
                .map(|p| p.quantity.value())
                .unwrap_or(Decimal::ZERO)
        };
        let held = position(row.entry.asset_id);
        let quantity = row.entry.quantity.unwrap_or(Decimal::ZERO);
        let symbol = symbol_of(row.entry.asset_id);
        let no_position = |what: &str| EventResolution::Blocked {
            code: "insufficient_position",
            message: format!(
                "{what} de '{symbol}' sem posição na conta em {date}. O fator sai da posição do dia; se o ativo veio de outro lote ainda não confirmado, confirme os lotes juntos."
            ),
        };

        let decision = match row.event {
            ImportEntryEvent::SplitCredited if held > Decimal::ZERO => EventResolution::Resolved(
                ResolvedEvent::Factor(((held + quantity) / held).normalize()),
            ),
            ImportEntryEvent::SplitCredited => no_position("Desdobramento"),
            ImportEntryEvent::ReverseSplitResulting if held > Decimal::ZERO => {
                EventResolution::Resolved(ResolvedEvent::Factor((held / quantity).normalize()))
            }
            ImportEntryEvent::ReverseSplitResulting => no_position("Grupamento"),
            ImportEntryEvent::PositionUpdate => {
                let root = code_root(&symbol);
                let conversion = before
                    .iter()
                    .chain(base.iter().filter(|e| e.date == date))
                    .find(|e| {
                        e.entry_type == EntryType::Subscription
                            && e.account_id == row.entry.account_id
                            && e.date <= date
                            && e.quantity == Some(quantity)
                            && !matched_subscriptions.contains(&e.id)
                            && code_root(&symbol_of(e.asset_id)) == root
                    })
                    .map(|e| e.id);
                if let Some(id) = conversion {
                    matched_subscriptions.insert(id);
                    EventResolution::LeftOut {
                        code: "skipped_line",
                        reason: CONVERSION_UPDATE_REASON.to_string(),
                    }
                } else if held == quantity {
                    EventResolution::LeftOut {
                        code: "skipped_line",
                        reason: REPEATED_UPDATE_REASON.to_string(),
                    }
                } else if held.is_zero() {
                    asset_change(row, &position, &symbol, date)
                } else {
                    EventResolution::LeftOut {
                        code: "unparsed_line",
                        reason: format!(
                            "\"Atualização\" de {} '{symbol}', com posição de {} na conta: não é conversão de recibo, nem repete a posição, nem traz um ativo novo. Lance à mão o que tiver efeito.",
                            canonical_decimal(quantity),
                            canonical_decimal(held)
                        ),
                    }
                }
            }
            ImportEntryEvent::AssetChange => asset_change(row, &position, &symbol, date),
            ImportEntryEvent::WholePositionTransfer => {
                // The origin is the leg's own account on the way out, the counterpart's on
                // the way in.
                let origin = match row.entry.entry_type {
                    EntryType::TransferIn => row.entry.counterpart_account_id,
                    _ => Some(row.entry.account_id),
                };
                let at_origin = origin
                    .zip(row.entry.asset_id)
                    .and_then(|(account, aid)| state.position(account, aid))
                    .map(|p| p.quantity.value())
                    .unwrap_or(Decimal::ZERO);
                if at_origin > Decimal::ZERO {
                    EventResolution::Resolved(ResolvedEvent::WholePosition(at_origin))
                } else {
                    EventResolution::Blocked {
                        code: "insufficient_position",
                        message: format!(
                            "transferência sem financeiro de '{symbol}' sem posição do título na conta de origem em {date}. Um título de renda fixa transferido leva a posição inteira; se ele veio de outro lote ainda não confirmado, confirme os lotes juntos."
                        ),
                    }
                }
            }
            ImportEntryEvent::SubscriptionExercised | ImportEntryEvent::LendingRefund => continue,
        };

        if let EventResolution::Resolved(resolved) = &decision {
            match resolved {
                ResolvedEvent::Factor(quantity) | ResolvedEvent::WholePosition(quantity) => {
                    let mut leg = row.entry.clone();
                    leg.quantity = Some(*quantity);
                    let id = EVENT_LEG_ID_BASE - legs.len() as i64;
                    legs.push(synthetic_ledger_entry(id, &leg, priority as i64));
                }
                ResolvedEvent::AssetChange { source_quantity } => {
                    let out =
                        symbol_change_out_leg(&row.entry, row.source_asset_id, *source_quantity);
                    let out_id = EVENT_LEG_ID_BASE - legs.len() as i64;
                    legs.push(synthetic_ledger_entry(out_id, &out, priority as i64));
                    let mut inn = row.entry.clone();
                    inn.related_entry_id = Some(out_id);
                    let in_id = EVENT_LEG_ID_BASE - legs.len() as i64;
                    legs.push(synthetic_ledger_entry(in_id, &inn, priority as i64 + 1));
                }
                ResolvedEvent::LeftOut => {}
            }
        }
        decisions.insert(row.import_entry_id, decision);
    }
    (decisions, legs)
}

/// The asset change of `row`: the whole position of its source asset leaves.
fn asset_change(
    row: &EventRow,
    position: &dyn Fn(Option<i64>) -> Decimal,
    symbol: &str,
    date: Date,
) -> EventResolution {
    let Some(source) = row.source_asset_id else {
        return EventResolution::Blocked {
            code: "asset_change_source_missing",
            message: format!(
                "\"Atualização\" de '{symbol}', sem posição na conta: é a chegada do ativo novo numa mudança de código, fusão ou incorporação, e o arquivo não diz de qual ativo. Pergunte ao usuário o ativo de origem e responda em `answers` de `import_batch_add_entries`, com `source_asset_ref`."
            ),
        };
    };
    let source_quantity = position(Some(source));
    if source_quantity <= Decimal::ZERO {
        return EventResolution::Blocked {
            code: "insufficient_position",
            message: format!(
                "troca de ativo para '{symbol}' sem posição do ativo de origem na conta em {date}."
            ),
        };
    }
    EventResolution::Resolved(ResolvedEvent::AssetChange { source_quantity })
}

/// The `symbol_change` leg that takes `quantity` of the source asset out of the account.
pub fn symbol_change_out_leg(
    entry: &NewLedgerEntry,
    source_asset_id: Option<i64>,
    quantity: Decimal,
) -> NewLedgerEntry {
    NewLedgerEntry {
        asset_id: source_asset_id,
        quantity: Some(quantity),
        unit_price: None,
        gross_amount: None,
        fees: None,
        tax_withheld: None,
        net_amount: Decimal::ZERO,
        related_entry_id: None,
        external_id: None,
        ..entry.clone()
    }
}

fn synthetic_ledger_entry(id: i64, entry: &NewLedgerEntry, sequence: i64) -> LedgerEntry {
    LedgerEntry {
        id,
        account_id: entry.account_id,
        date: entry.date,
        settlement_date: entry.settlement_date,
        sequence,
        entry_type: entry.entry_type,
        asset_id: entry.asset_id,
        quantity: entry.quantity,
        unit_price: entry.unit_price,
        gross_amount: entry.gross_amount,
        fees: entry.fees,
        tax_withheld: entry.tax_withheld,
        net_amount: entry.net_amount,
        currency: entry.currency.clone(),
        fx_rate: entry.fx_rate,
        counterpart_account_id: entry.counterpart_account_id,
        related_entry_id: entry.related_entry_id,
        external_id: entry.external_id.clone(),
        fingerprint: compute_fingerprint(entry),
        source: entry.source,
        notes: entry.notes.clone(),
        created_by: String::new(),
        created_at: String::new(),
        voided_at: None,
        voided_by: None,
        void_reason: None,
    }
}
