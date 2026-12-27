use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use jiff::civil::Date;
use pfip_domain::{
    Account, Asset, AssetStatus, EntryType, NewLedgerEntry, assign_sequence_priority,
    canonical_decimal, compute_fingerprint, reprocess_ledger, resolve_ptax_sell,
    round_half_to_even, validate_entry,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::alerts::resolve_batch_review_alert;
use crate::audit::{AnsweredImportEntry, AssetChangeMapChange, AuditEffect, InstitutionMapChange};
use crate::batch_validator::{
    BatchValidationContext, BatchValidationOutcome, CompanionBatch, REFUND_KIND_PAYLOAD_KEY,
    ResolvedEvent, SOURCE_ASSET_REF_PAYLOAD_KEY, payload_asset_ref, payload_event,
    payload_institution_name, payload_source_asset_ref, symbol_change_out_leg,
    validate_import_batch,
};
use crate::capabilities::common::{
    PageInfo, PositionEffect, compute_position_effects, load_br_calendar, load_domain_maps,
    paginate_fetched, parse_page_params, reprocess_and_persist, validate_non_empty,
};
use crate::capability::{Capability, Level, PreparedFuture, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    DocumentFilter, DocumentKind, DocumentRecord, ImportBatchFilter, ImportBatchRecord,
    ImportBatchStatus, ImportDeclaredPositionRecord, ImportEntryEvent, ImportEntryRecord,
    ImportEntryStatus, InsertLedgerEntry, MarketRefreshPort, NewAsset, NewDocument, NewImportBatch,
    NewImportDeclaredPosition, NewImportEntry, PositionReconciliation, ProposedNewAsset, Store,
    StoreExt, StoreRead, StoreWrite,
};
use crate::text::normalize_pt_text;

/// Default document size cap in megabytes (`docs/integracoes/importacao.md`).
pub const DEFAULT_MAX_DOCUMENT_SIZE_MB: u64 = 20;
/// Default minimum pending entries in a batch that triggers an automatic `pre-import-<id>` restore point.
pub const DEFAULT_RESTORE_POINT_THRESHOLD: usize = 50;
/// Setting key storing unresolved `allow_mismatch` divergences surfaced in `data_quality_get`.
pub const UNRESOLVED_DIVERGENCES_SETTING_KEY: &str = "import.unresolved_divergences";
/// Setting key storing the user-confirmed institution-name -> account_id mapping for multi-account importers.
pub const INSTITUTION_MAP_SETTING_KEY: &str = "import.institution_map";
/// Setting key storing the user-confirmed asset change sources: `"NEWCODE|YYYY-MM-DD"` -> source code.
pub const ASSET_CHANGE_MAP_SETTING_KEY: &str = "import.asset_change_map";
/// Setting key overriding the maximum document size in MB.
pub const MAX_DOCUMENT_SIZE_MB_SETTING_KEY: &str = "import.max_document_size_mb";
/// Setting key overriding the pending-entry count threshold for automatic `pre-import-<id>` restore points.
pub const RESTORE_POINT_THRESHOLD_SETTING_KEY: &str = "import.restore_point_threshold";

/// Unresolved position reconciliation divergence recorded when a batch is committed with `allow_mismatch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportDivergenceIssue {
    /// Identificador do lote confirmado com divergência.
    pub batch_id: i64,
    /// Documento de origem associado ao lote.
    pub document_id: i64,
    /// Motivo informado pelo usuário para aceitar a divergência na confirmação.
    pub reason: String,
    /// Instante UTC da confirmação (`AAAA-MM-DDTHH:MM:SSZ`).
    pub committed_at: String,
    /// Itens de conferência de posição que apresentaram diferença.
    pub reconciliations: Vec<PositionReconciliation>,
}

/// Loads all active unresolved import divergences from `setting` (filtering out any reverted batch).
pub fn load_unresolved_divergences(
    store: &dyn StoreRead,
) -> Result<Vec<ImportDivergenceIssue>, AppError> {
    let mut items: Vec<ImportDivergenceIssue> =
        match store.get_setting(UNRESOLVED_DIVERGENCES_SETTING_KEY)? {
            Some(rec) => serde_json::from_value(rec.value).unwrap_or_default(),
            None => Vec::new(),
        };

    let mut seen_batches: BTreeSet<i64> = BTreeSet::new();
    let mut active = Vec::with_capacity(items.len());
    for item in items.drain(..) {
        let still_committed = store
            .get_import_batch(item.batch_id)?
            .is_some_and(|b| b.status == ImportBatchStatus::Committed);
        if still_committed && seen_batches.insert(item.batch_id) {
            active.push(item);
        }
    }

    // Fallback scan in case a committed batch carries `unresolved_divergence == true` without setting entry.
    let committed = store.list_import_batches(&ImportBatchFilter {
        status: Some(ImportBatchStatus::Committed),
        ..ImportBatchFilter::default()
    })?;
    for batch in committed {
        if batch.validation.unresolved_divergence && seen_batches.insert(batch.id) {
            let mismatches: Vec<PositionReconciliation> = batch
                .validation
                .reconciliations
                .into_iter()
                .filter(|r| !r.matches)
                .collect();
            active.push(ImportDivergenceIssue {
                batch_id: batch.id,
                document_id: batch.document_id,
                reason: "Confirmado com allow_mismatch.".to_string(),
                committed_at: batch.committed_at.unwrap_or_default(),
                reconciliations: mismatches,
            });
        }
    }

    Ok(active)
}

/// Loads the saved institution-name -> account_id map (`import.institution_map`).
pub fn load_institution_map(store: &dyn StoreRead) -> Result<BTreeMap<String, i64>, AppError> {
    Ok(match store.get_setting(INSTITUTION_MAP_SETTING_KEY)? {
        Some(rec) => serde_json::from_value(rec.value).unwrap_or_default(),
        None => BTreeMap::new(),
    })
}

/// Saves the institution-name -> account_id map (`import.institution_map`).
pub fn save_institution_map(
    store: &mut dyn StoreWrite,
    map: &BTreeMap<String, i64>,
    updated_at: &str,
) -> Result<(), AppError> {
    let value = serde_json::to_value(map).map_err(|err| {
        AppError::internal(
            "serialize-institution-map",
            format!("Falha ao gravar o mapeamento de instituições: {err}"),
        )
    })?;
    store.upsert_setting(INSTITUTION_MAP_SETTING_KEY, &value, updated_at)?;
    Ok(())
}

/// Derives the changes a batch commit makes to the saved institution map
/// (`docs/integracoes/importacao.md`, "Várias contas num arquivo").
///
/// `confirmed` holds one `(institution name, account_id)` pair per committed entry.
/// Names are compared without accents or case. A name whose entries went to more than
/// one account is ambiguous and left out. A name already mapped to the same account
/// is not a change; one mapped to another account is updated under its saved spelling.
pub fn confirmed_institution_map_changes(
    confirmed: &[(String, i64)],
    current: &BTreeMap<String, i64>,
) -> Vec<InstitutionMapChange> {
    let mut by_name: BTreeMap<String, (String, BTreeSet<i64>)> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for (name, account_id) in confirmed {
        let trimmed = name.trim();
        if trimmed.is_empty() || *account_id <= 0 {
            continue;
        }
        let key = normalize_pt_text(trimmed);
        let slot = by_name.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            (trimmed.to_string(), BTreeSet::new())
        });
        slot.1.insert(*account_id);
    }

    let mut changes = Vec::new();
    for key in order {
        let Some((display, accounts)) = by_name.get(&key) else {
            continue;
        };
        if accounts.len() != 1 {
            continue;
        }
        let account_id = *accounts.iter().next().expect("one account");
        let existing = current
            .iter()
            .find(|(saved, _)| normalize_pt_text(saved) == key);
        match existing {
            Some((_, &saved_id)) if saved_id == account_id => {}
            Some((saved, &saved_id)) => changes.push(InstitutionMapChange {
                institution: saved.clone(),
                previous_account_id: Some(saved_id),
                account_id,
            }),
            None => changes.push(InstitutionMapChange {
                institution: display.clone(),
                previous_account_id: None,
                account_id,
            }),
        }
    }
    changes
}

/// Reverts the institution map changes of an undone batch commit. A name that another
/// commit changed afterwards is left as it is.
pub fn revert_institution_map_changes(
    store: &mut dyn StoreWrite,
    changes: &[InstitutionMapChange],
    updated_at: &str,
) -> Result<usize, AppError> {
    if changes.is_empty() {
        return Ok(0);
    }
    let mut map = load_institution_map(store)?;
    let mut reverted = 0;
    for change in changes.iter().rev() {
        if map.get(&change.institution) != Some(&change.account_id) {
            continue;
        }
        match change.previous_account_id {
            Some(prev) => map.insert(change.institution.clone(), prev),
            None => map.remove(&change.institution),
        };
        reverted += 1;
    }
    save_institution_map(store, &map, updated_at)?;
    Ok(reverted)
}

/// Key of the asset change map: the code that arrives and the date of the line.
pub fn asset_change_map_key(new_code: &str, date: Date) -> String {
    format!("{}|{date}", new_code.trim().to_ascii_uppercase())
}

/// Loads the saved asset change map (`import.asset_change_map`).
pub fn load_asset_change_map(store: &dyn StoreRead) -> Result<BTreeMap<String, String>, AppError> {
    Ok(match store.get_setting(ASSET_CHANGE_MAP_SETTING_KEY)? {
        Some(rec) => serde_json::from_value(rec.value).unwrap_or_default(),
        None => BTreeMap::new(),
    })
}

/// Saves the asset change map (`import.asset_change_map`).
pub fn save_asset_change_map(
    store: &mut dyn StoreWrite,
    map: &BTreeMap<String, String>,
    updated_at: &str,
) -> Result<(), AppError> {
    let value = serde_json::to_value(map).map_err(|err| {
        AppError::internal(
            "serialize-asset-change-map",
            format!("Falha ao gravar o mapa de trocas de ativo: {err}"),
        )
    })?;
    store.upsert_setting(ASSET_CHANGE_MAP_SETTING_KEY, &value, updated_at)?;
    Ok(())
}

/// Derives the changes a batch commit makes to the saved asset change map
/// (`docs/integracoes/importacao.md`, "Mapa de trocas de ativo"). `confirmed` holds one
/// `(key, source code)` pair per committed asset change.
pub fn confirmed_asset_change_map_changes(
    confirmed: &[(String, String)],
    current: &BTreeMap<String, String>,
) -> Vec<AssetChangeMapChange> {
    let mut changes: Vec<AssetChangeMapChange> = Vec::new();
    for (key, source) in confirmed {
        if changes.iter().any(|c| &c.key == key) {
            continue;
        }
        match current.get(key) {
            Some(saved) if saved == source => {}
            previous => changes.push(AssetChangeMapChange {
                key: key.clone(),
                previous_source: previous.cloned(),
                source: source.clone(),
            }),
        }
    }
    changes
}

/// Reverts the asset change map changes of an undone batch commit. A key that another
/// commit changed afterwards is left as it is.
pub fn revert_asset_change_map_changes(
    store: &mut dyn StoreWrite,
    changes: &[AssetChangeMapChange],
    updated_at: &str,
) -> Result<usize, AppError> {
    if changes.is_empty() {
        return Ok(0);
    }
    let mut map = load_asset_change_map(store)?;
    let mut reverted = 0;
    for change in changes.iter().rev() {
        if map.get(&change.key) != Some(&change.source) {
            continue;
        }
        match &change.previous_source {
            Some(prev) => map.insert(change.key.clone(), prev.clone()),
            None => map.remove(&change.key),
        };
        reverted += 1;
    }
    save_asset_change_map(store, &map, updated_at)?;
    Ok(reverted)
}

/// Gives the rows of an asset change the source the user confirmed in an earlier commit.
/// The new code is the `asset_ref`, or the symbol of the asset when the importer found it
/// in the catalog.
fn apply_asset_change_map(
    payload: &mut Value,
    map: &BTreeMap<String, String>,
    assets: &BTreeMap<i64, Asset>,
) {
    if !matches!(
        payload_event(payload),
        Some(ImportEntryEvent::AssetChange | ImportEntryEvent::PositionUpdate)
    ) || payload_source_asset_ref(payload).is_some()
    {
        return;
    }
    let date = payload
        .get("date")
        .and_then(Value::as_str)
        .and_then(|d| d.parse::<Date>().ok());
    let code = payload_asset_ref(payload).map(str::to_string).or_else(|| {
        payload
            .get("asset_id")
            .and_then(Value::as_i64)
            .and_then(|id| assets.get(&id))
            .and_then(|a| a.symbol.clone())
    });
    let (Some(code), Some(date)) = (code, date) else {
        return;
    };
    if let Some(source) = map.get(&asset_change_map_key(&code, date))
        && let Value::Object(fields) = payload
    {
        fields.insert(
            SOURCE_ASSET_REF_PAYLOAD_KEY.to_string(),
            Value::String(source.clone()),
        );
    }
}

/// Removes a batch's entry from `import.unresolved_divergences` (used on `audit_undo`).
pub fn remove_unresolved_divergence(
    store: &mut dyn StoreWrite,
    batch_id: i64,
    updated_at: &str,
) -> Result<(), AppError> {
    let Some(rec) = store.get_setting(UNRESOLVED_DIVERGENCES_SETTING_KEY)? else {
        return Ok(());
    };
    let mut items: Vec<ImportDivergenceIssue> =
        serde_json::from_value(rec.value).unwrap_or_default();
    let before = items.len();
    items.retain(|i| i.batch_id != batch_id);
    if items.len() != before {
        let val = serde_json::to_value(&items).map_err(|err| {
            AppError::internal(
                "serialize-divergences",
                format!("Falha ao serializar divergências de importação: {err}"),
            )
        })?;
        store.upsert_setting(UNRESOLVED_DIVERGENCES_SETTING_KEY, &val, updated_at)?;
    }
    Ok(())
}

/// `(batch, entries, declared_positions, outcome)` after a revalidation.
type RevalidatedBatch = (
    ImportBatchRecord,
    Vec<ImportEntryRecord>,
    Vec<ImportDeclaredPositionRecord>,
    BatchValidationOutcome,
);

/// Re-runs deterministic validation for `batch_id`, updates all `import_entry` rows and the
/// `import_batch` header in storage, and returns the updated `(batch, entries, declared_positions, outcome)`.
pub fn revalidate_and_persist_batch(
    store: &mut dyn StoreWrite,
    batch_id: i64,
    as_of: Date,
) -> Result<RevalidatedBatch, AppError> {
    revalidate_and_persist_batch_with(store, batch_id, as_of, &[])
}

/// Same as [`revalidate_and_persist_batch`], validating `batch_id` together with the
/// `companion_ids` of a joint commit: their pending entries take part in the position checks
/// (docs/integracoes/importacao.md, "Confirmar lotes juntos").
pub fn revalidate_and_persist_batch_with(
    store: &mut dyn StoreWrite,
    batch_id: i64,
    as_of: Date,
    companion_ids: &[i64],
) -> Result<RevalidatedBatch, AppError> {
    let Some(mut batch) = store.get_import_batch(batch_id)? else {
        return Err(AppError::not_found(
            format!("Lote de importação {batch_id} não encontrado."),
            Vec::new(),
        ));
    };

    let mut batch_entries = store.list_import_entries(batch_id)?;
    let declared_positions = store.list_import_declared_positions(batch_id)?;
    let maps = load_domain_maps(store)?;
    let existing_entries = store.list_all_active_entries()?;
    let prices = store.list_all_prices()?;
    let fx_rates = store.list_all_fx_rates()?;

    let all_batches = store.list_import_batches(&ImportBatchFilter::default())?;
    let committed_batches: Vec<ImportBatchRecord> = all_batches
        .iter()
        .filter(|b| b.id != batch_id && b.status == ImportBatchStatus::Committed)
        .cloned()
        .collect();

    let mut committed_batch_accounts: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    let mut other_batch_entries: Vec<ImportEntryRecord> = Vec::new();
    for other in &all_batches {
        if other.id == batch_id
            || matches!(
                other.status,
                ImportBatchStatus::Discarded | ImportBatchStatus::Reverted
            )
        {
            continue;
        }
        let entries = store.list_import_entries(other.id)?;
        if other.status == ImportBatchStatus::Committed {
            let mut accts = BTreeSet::new();
            for e in &entries {
                if let Some(aid) = e.payload.get("account_id").and_then(Value::as_i64) {
                    accts.insert(aid);
                }
            }
            committed_batch_accounts.insert(other.id, accts);
        }
        other_batch_entries.extend(entries);
    }

    let min_year = existing_entries
        .iter()
        .map(|e| e.date.year())
        .chain(std::iter::once(as_of.year() - 2))
        .min()
        .unwrap_or(as_of.year() - 2);
    let calendar = load_br_calendar(store, min_year, as_of.year() + 1)?;

    let mut companion_records: Vec<(ImportBatchRecord, Vec<ImportEntryRecord>)> =
        Vec::with_capacity(companion_ids.len());
    for &companion_id in companion_ids {
        let Some(companion) = store.get_import_batch(companion_id)? else {
            return Err(AppError::not_found(
                format!("Lote de importação {companion_id} não encontrado."),
                Vec::new(),
            ));
        };
        let entries = store.list_import_entries(companion_id)?;
        companion_records.push((companion, entries));
    }
    let companions: Vec<CompanionBatch<'_>> = companion_records
        .iter()
        .map(|(b, e)| CompanionBatch {
            batch: b,
            entries: e,
        })
        .collect();

    let outcome = validate_import_batch(&BatchValidationContext {
        batch: &batch,
        batch_entries: &batch_entries,
        declared_positions: &declared_positions,
        accounts: &maps.accounts,
        assets: &maps.assets,
        existing_entries: &existing_entries,
        prices: &prices,
        fx_rates: &fx_rates,
        committed_batches: &committed_batches,
        committed_batch_accounts: &committed_batch_accounts,
        other_batch_entries: &other_batch_entries,
        calendar: &calendar,
        as_of,
        companions: &companions,
    });

    // Persist per-entry status & issue updates.
    for (entry_id, new_status, new_issues) in &outcome.entry_updates {
        if let Some(ie) = batch_entries.iter_mut().find(|e| e.id == *entry_id)
            && (ie.status != *new_status || ie.issues != *new_issues)
        {
            ie.status = *new_status;
            ie.issues = new_issues.clone();
            *ie = store.update_import_entry(ie)?;
        }
    }

    batch.status = outcome.next_status;
    batch.validation = outcome.validation.clone();
    let saved_batch = store.update_import_batch(&batch)?;

    Ok((saved_batch, batch_entries, declared_positions, outcome))
}

fn infer_mime_from_filename(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".csv") {
        "text/csv"
    } else if lower.ends_with(".xlsx") {
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    } else if lower.ends_with(".xls") {
        "application/vnd.ms-excel"
    } else if lower.ends_with(".pdf") {
        "application/pdf"
    } else if lower.ends_with(".txt") {
        "text/plain"
    } else if lower.ends_with(".json") {
        "application/json"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else {
        "application/octet-stream"
    }
}

/// The asset an `asset_ref` names at commit: created by the batch, or in the catalog.
fn find_asset_for_commit(
    raw_ref: &str,
    assets: &BTreeMap<i64, Asset>,
    new_asset_ids: &BTreeMap<String, i64>,
) -> Option<i64> {
    let raw_ref = raw_ref.trim();
    if let Some(&created_id) = new_asset_ids.get(&raw_ref.to_ascii_uppercase()) {
        return Some(created_id);
    }
    if let Ok(num_id) = raw_ref.parse::<i64>()
        && assets.contains_key(&num_id)
    {
        return Some(num_id);
    }
    assets
        .values()
        .find(|a| {
            a.symbol
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(raw_ref))
                || a.name.eq_ignore_ascii_case(raw_ref)
        })
        .map(|a| a.id)
}

fn resolve_asset_for_commit(
    entry: &mut NewLedgerEntry,
    payload: &Value,
    assets: &BTreeMap<i64, Asset>,
    new_asset_ids: &BTreeMap<String, i64>,
) -> Result<(), AppError> {
    if let Some(aid) = entry.asset_id {
        if !assets.contains_key(&aid) {
            return Err(AppError::not_found(
                format!("Ativo {aid} referenciado no lançamento não encontrado."),
                Vec::new(),
            ));
        }
        return Ok(());
    }
    if let Some(raw_ref) = payload_asset_ref(payload) {
        if let Some(found) = find_asset_for_commit(raw_ref, assets, new_asset_ids) {
            entry.asset_id = Some(found);
            return Ok(());
        }
        return Err(AppError::not_found(
            format!("Ativo '{raw_ref}' não encontrado no catálogo nem criado pelo lote."),
            Vec::new(),
        ));
    }
    Ok(())
}

// ============================================================================
// 1. document_register
// ============================================================================

/// Entrada para registrar um documento de origem no banco (por caminho em disco ou conteúdo base64).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentRegisterInput {
    /// Caminho local do arquivo em disco (mutuamente exclusivo com `content_base64`).
    #[serde(default)]
    pub path: Option<String>,
    /// Conteúdo binário do arquivo codificado em Base64 padrão (mutuamente exclusivo com `path`).
    #[serde(default)]
    pub content_base64: Option<String>,
    /// Nome original do arquivo (obrigatório com `content_base64`; opcional com `path`).
    #[serde(default)]
    pub filename: Option<String>,
    /// Tipo MIME opcional (inferido da extensão do arquivo quando omitido).
    #[serde(default)]
    pub mime: Option<String>,
    /// Classificação do documento (padrão `other`).
    #[serde(default)]
    pub kind: Option<DocumentKind>,
    /// Conta associada, quando o documento refere-se a uma única conta.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Data inicial do período coberto pelo documento (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub period_start: Option<Date>,
    /// Data final do período coberto pelo documento (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub period_end: Option<Date>,
    /// Limite máximo de tamanho em megabytes (padrão 20 MB).
    #[serde(default)]
    pub max_size_mb: Option<u64>,
    /// Quando verdadeiro, valida e simula o registro sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado do registro de um documento de origem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentRegisterOutput {
    /// Metadados do documento gravado ou já existente (sem bytes brutos).
    pub document: DocumentRecord,
    /// Verdadeiro quando o mesmo arquivo (mesmo SHA-256) já estava registrado no banco.
    pub already_existed: bool,
    /// Identificadores de lotes já originados deste documento, quando `already_existed == true`.
    pub existing_batch_ids: Vec<i64>,
    /// Nome do importador determinístico que reconheceu o arquivo, se houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recognized_importer: Option<String>,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

struct PreparedDocumentRegister {
    filename: String,
    mime: String,
    bytes: Vec<u8>,
    sha256: String,
    extracted_text: Option<String>,
    recognized_importer: Option<String>,
}

pub struct DocumentRegister;

impl Capability for DocumentRegister {
    const NAME: &'static str = "document_register";
    const TITLE: &'static str = "Registrar documento de origem";
    const DESCRIPTION: &'static str = "Guarda um documento original (por caminho em disco ou Base64) dentro do banco, respeitando o limite de tamanho (padrão 20 MB), calculando SHA-256, extraindo texto para busca e identificando o importador determinístico aplicável. Registrar o mesmo arquivo novamente devolve o documento existente e os lotes já criados dele. Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Import;
    const PHASE: u8 = 2;
    const HTTP: bool = false;

    type Input = DocumentRegisterInput;
    type Output = DocumentRegisterOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn prepare_write<'a>(
        ctx: &'a Ctx,
        store: &'a Arc<dyn Store>,
        _market: &'a Arc<dyn MarketRefreshPort>,
        input: &'a Self::Input,
    ) -> PreparedFuture<'a> {
        Box::pin(async move {
            match (&input.path, &input.content_base64) {
                (Some(_), Some(_)) => {
                    return Err(AppError::validation(
                        "path",
                        "Informe apenas `path` ou `content_base64`, nunca ambos.",
                        "Use `path` para arquivos locais ou `content_base64` para envio direto.",
                    ));
                }
                (None, None) => {
                    return Err(AppError::validation(
                        "path",
                        "É obrigatório informar `path` ou `content_base64`.",
                        "Forneça o caminho do arquivo em disco ou o conteúdo em Base64.",
                    ));
                }
                _ => {}
            }

            if let (Some(from), Some(to)) = (input.period_start, input.period_end)
                && from > to
            {
                return Err(AppError::validation(
                    "period_start",
                    format!(
                        "A data inicial do período ({from}) não pode ser posterior à data final ({to})."
                    ),
                    "Ajuste `period_start` e `period_end`.",
                ));
            }

            let configured_max_mb: Option<u64> = store
                .with_read(|r| {
                    Ok(r.get_setting(MAX_DOCUMENT_SIZE_MB_SETTING_KEY)?
                        .and_then(|s| s.value.as_u64()))
                })
                .await?;
            let max_mb = input
                .max_size_mb
                .or(configured_max_mb)
                .unwrap_or(DEFAULT_MAX_DOCUMENT_SIZE_MB);
            if max_mb == 0 {
                return Err(AppError::validation(
                    "max_size_mb",
                    "O limite máximo de tamanho do documento deve ser maior que zero.",
                    "Informe um valor positivo em megabytes ou omita para usar o padrão (20 MB).",
                ));
            }
            let max_bytes: u64 = max_mb.saturating_mul(1024 * 1024);

            let (filename, bytes) = if let Some(raw_path) = input.path.as_deref() {
                let path_str = validate_non_empty("path", raw_path)?;
                let path = Path::new(&path_str);
                let meta = std::fs::metadata(path).map_err(|err| {
                    if err.kind() == std::io::ErrorKind::NotFound {
                        AppError::not_found(
                            format!("Arquivo '{path_str}' não encontrado no disco."),
                            Vec::new(),
                        )
                    } else {
                        AppError::validation(
                            "path",
                            format!("Não foi possível acessar o arquivo '{path_str}': {err}"),
                            "Verifique o caminho e as permissões de leitura do arquivo.",
                        )
                    }
                })?;
                if !meta.is_file() {
                    return Err(AppError::validation(
                        "path",
                        format!("O caminho '{path_str}' não aponta para um arquivo regular."),
                        "Informe o caminho de um arquivo válido.",
                    ));
                }
                if meta.len() > max_bytes {
                    return Err(AppError::limit_exceeded(
                        "path",
                        format!(
                            "O arquivo excede o limite de {max_mb} MB ({} bytes > {max_bytes} bytes).",
                            meta.len()
                        ),
                        "Divida o documento em arquivos menores ou ajuste o limite configurado.",
                    ));
                }
                let bytes = std::fs::read(path).map_err(|err| {
                    AppError::validation(
                        "path",
                        format!("Falha ao ler o arquivo '{path_str}': {err}"),
                        "Verifique se o arquivo está legível.",
                    )
                })?;
                let derived_name = match input.filename.as_deref() {
                    Some(f) => validate_non_empty("filename", f)?,
                    None => path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| "document".to_string()),
                };
                (derived_name, bytes)
            } else {
                let b64 = input.content_base64.as_deref().unwrap_or_default().trim();
                let fname = match input.filename.as_deref() {
                    Some(f) => validate_non_empty("filename", f)?,
                    None => {
                        return Err(AppError::validation(
                            "filename",
                            "O campo `filename` é obrigatório ao enviar `content_base64`.",
                            "Informe o nome original do arquivo (ex.: \"extrato.csv\").",
                        ));
                    }
                };
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|err| {
                        AppError::validation(
                            "content_base64",
                            format!("Conteúdo Base64 inválido: {err}"),
                            "Codifique os bytes do arquivo em Base64 padrão.",
                        )
                    })?;
                if (bytes.len() as u64) > max_bytes {
                    return Err(AppError::limit_exceeded(
                        "content_base64",
                        format!(
                            "O documento excede o limite de {max_mb} MB ({} bytes > {max_bytes} bytes).",
                            bytes.len()
                        ),
                        "Divida o documento em arquivos menores ou ajuste o limite configurado.",
                    ));
                }
                (fname, bytes)
            };

            let mime = match input.mime.as_deref() {
                Some(m) => validate_non_empty("mime", m)?,
                None => infer_mime_from_filename(&filename).to_string(),
            };

            let sha256 = hex::encode(Sha256::digest(&bytes));
            let recognized_importer = ctx.importer.recognize_importer(&filename, &mime, &bytes);
            let extracted_text =
                ctx.importer
                    .extract_text(&filename, &mime, &bytes)
                    .or_else(|| {
                        if mime.starts_with("text/")
                            || mime == "application/csv"
                            || mime == "application/json"
                        {
                            std::str::from_utf8(&bytes)
                                .ok()
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                        } else {
                            None
                        }
                    });

            Ok(Box::new(PreparedDocumentRegister {
                filename,
                mime,
                bytes,
                sha256,
                extracted_text,
                recognized_importer,
            }) as Box<dyn Any + Send>)
        })
    }

    fn run_write_with_prepared(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
        prepared: Box<dyn Any + Send>,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let prepared = prepared
            .downcast::<PreparedDocumentRegister>()
            .map_err(|_| {
                AppError::internal(
                    "document-register-prepared-cast",
                    "Estado interno inesperado durante o registro de documento.",
                )
            })?;

        if let Some(account_id) = input.account_id
            && store.get_account(account_id)?.is_none()
        {
            return Err(AppError::not_found(
                format!("Conta {account_id} não encontrada."),
                Vec::new(),
            ));
        }

        if let Some(existing) = store.get_document_by_sha256(&prepared.sha256)? {
            let existing_batch_ids: Vec<i64> = store
                .list_import_batches(&ImportBatchFilter {
                    document_id: Some(existing.id),
                    ..ImportBatchFilter::default()
                })?
                .into_iter()
                .map(|b| b.id)
                .collect();

            let effect = AuditEffect::DocumentRegister {
                document_id: existing.id,
                sha256: existing.sha256.clone(),
                already_existed: true,
            };
            return Ok(WriteOutcome::new(
                DocumentRegisterOutput {
                    document: existing,
                    already_existed: true,
                    existing_batch_ids,
                    recognized_importer: prepared.recognized_importer,
                    dry_run: ctx.options.dry_run,
                    audit_id: None,
                },
                effect,
            ));
        }

        let size_bytes = i64::try_from(prepared.bytes.len()).map_err(|_| {
            AppError::limit_exceeded(
                "content",
                "Tamanho do documento excede o limite representável.",
                "Envie um arquivo menor.",
            )
        })?;

        let inserted = store.insert_document(&NewDocument {
            sha256: prepared.sha256,
            filename: prepared.filename,
            mime: prepared.mime,
            size_bytes,
            content: prepared.bytes,
            text: prepared.extracted_text,
            kind: input.kind.unwrap_or_default(),
            account_id: input.account_id,
            period_start: input.period_start,
            period_end: input.period_end,
            registered_by: ctx.actor.as_str().to_string(),
            registered_at: ctx.clock.now_utc_iso(),
        })?;

        let effect = AuditEffect::DocumentRegister {
            document_id: inserted.id,
            sha256: inserted.sha256.clone(),
            already_existed: false,
        };
        Ok(WriteOutcome::new(
            DocumentRegisterOutput {
                document: inserted,
                already_existed: false,
                existing_batch_ids: Vec::new(),
                recognized_importer: prepared.recognized_importer,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 2. document_list
// ============================================================================

/// Filtros e paginação para listar metadados dos documentos registrados.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentListInput {
    /// Filtra por conta associada ao documento.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Filtra pela classificação do documento.
    #[serde(default)]
    pub kind: Option<DocumentKind>,
    /// Data inicial inclusiva para filtro de período/registro (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Data final inclusiva para filtro de período/registro (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Lista paginada de metadados de documentos registrados (nunca inclui bytes brutos).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentListOutput {
    /// Documentos retornados na página atual.
    pub items: Vec<DocumentRecord>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct DocumentList;

impl Capability for DocumentList {
    const NAME: &'static str = "document_list";
    const TITLE: &'static str = "Listar documentos registrados";
    const DESCRIPTION: &'static str = "Lista os metadados dos documentos originais registrados no banco, com filtros por conta, tipo e período, e paginação. Nunca devolve os bytes binários brutos dos arquivos.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Import;
    const PHASE: u8 = 2;
    const HTTP: bool = true;

    type Input = DocumentListInput;
    type Output = DocumentListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        if let (Some(from), Some(to)) = (input.from, input.to)
            && from > to
        {
            return Err(AppError::validation(
                "from",
                format!("A data inicial ({from}) não pode ser posterior à data final ({to})."),
                "Ajuste o intervalo `from` .. `to`.",
            ));
        }
        let fetched = store.list_documents(&DocumentFilter {
            account_id: input.account_id,
            kind: input.kind,
            from: input.from,
            to: input.to,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);
        Ok(DocumentListOutput { items, page })
    }
}

// ============================================================================
// 3. import_run
// ============================================================================

/// Entrada para executar um importador determinístico sobre um documento registrado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportRunInput {
    /// Identificador do documento registrado em `document`.
    pub document_id: i64,
    /// Nome explícito do importador (ex.: `b3_trades`, `coinbase_csv`); quando omitido, detecta automaticamente.
    #[serde(default)]
    pub importer: Option<String>,
    /// Mapeamento opcional de nome de instituição no extrato para `account_id`, mesclado com o mapeamento salvo. O par usado em cada lançamento fica salvo quando o lote é confirmado.
    #[serde(default)]
    pub institution_map: Option<BTreeMap<String, i64>>,
    /// Quando verdadeiro, executa o importador e a validação sem gravar o lote no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da execução de um importador determinístico criando um lote em conferência.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportRunOutput {
    /// Cabeçalho do lote criado e já validado.
    pub batch: ImportBatchRecord,
    /// Lançamentos propostos extraídos pelo importador com status e avisos/bloqueios.
    pub entries: Vec<ImportEntryRecord>,
    /// Posições declaradas extraídas pelo importador, quando presentes no documento.
    pub declared_positions: Vec<ImportDeclaredPositionRecord>,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct ImportRun;

impl Capability for ImportRun {
    const NAME: &'static str = "import_run";
    const TITLE: &'static str = "Executar importador determinístico";
    const DESCRIPTION: &'static str = "Aplica um importador determinístico a um documento já registrado, cria um lote em conferência (`import_batch`) com lançamentos propostos, posições declaradas, ativos novos e avisos de linhas não interpretadas, e executa a validação completa. Nunca confirma o lote automaticamente. Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Import;
    const PHASE: u8 = 2;
    const HTTP: bool = true;

    type Input = ImportRunInput;
    type Output = ImportRunOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let Some(doc) = store.get_document_with_content(input.document_id)? else {
            return Err(AppError::not_found(
                format!("Documento {} não encontrado.", input.document_id),
                Vec::new(),
            ));
        };

        let accounts: Vec<Account> = store.list_all_accounts()?;
        let assets: Vec<Asset> = store.list_all_assets()?;
        let prices = store.list_all_prices()?;
        let fx_rates = store.list_all_fx_rates()?;

        let mut institution_map = crate::pluggy::importer_map(
            load_institution_map(store)?,
            &crate::pluggy::load_investment_map(store)?,
        );
        if let Some(overrides) = input.institution_map {
            for (k, v) in overrides {
                institution_map.insert(k, v);
            }
        }

        let run_out = ctx.importer.run_importer(
            input.importer.as_deref(),
            &doc,
            &accounts,
            &assets,
            &institution_map,
            &prices,
            &fx_rates,
        )?;

        let now_iso = ctx.clock.now_utc_iso();
        let initial_validation = crate::ports::BatchValidationResult {
            warnings: run_out.warnings,
            ..crate::ports::BatchValidationResult::default()
        };

        let period_start = run_out.period_start.or(doc.record.period_start);
        let period_end = run_out.period_end.or(doc.record.period_end);

        let batch = store.insert_import_batch(&NewImportBatch {
            document_id: doc.record.id,
            status: ImportBatchStatus::Draft,
            importer: Some(run_out.importer_name.clone()),
            // A routine's batch carries the routine as author (`system:coinbase_sync`), the
            // same author as its audit entry (`fase-8-conexoes-automaticas.md`, 2.15).
            created_by: if ctx.actor.as_str().starts_with("system:") {
                ctx.actor.as_str().to_string()
            } else {
                format!("importer:{}", run_out.importer_name)
            },
            created_at: now_iso,
            period_start,
            period_end,
            new_assets: run_out.new_assets,
            validation: initial_validation,
        })?;

        // Asset changes whose source the user confirmed before arrive answered.
        let asset_change_map = load_asset_change_map(store)?;
        let catalog = load_domain_maps(store)?.assets;
        let new_entries: Vec<NewImportEntry> = run_out
            .entries
            .into_iter()
            .map(|e| {
                let mut payload = e.payload;
                apply_asset_change_map(&mut payload, &asset_change_map, &catalog);
                NewImportEntry {
                    batch_id: batch.id,
                    line_no: e.line_no,
                    payload,
                    source_ref: e.source_ref,
                    status: ImportEntryStatus::Pending,
                    issues: Vec::new(),
                }
            })
            .collect();
        let inserted_count = new_entries.len();
        if !new_entries.is_empty() {
            store.insert_import_entries(&new_entries)?;
        }
        if !run_out.declared_positions.is_empty() {
            store.upsert_import_declared_positions(batch.id, &run_out.declared_positions)?;
        }

        let (validated_batch, entries, declared_positions, _) =
            revalidate_and_persist_batch(store, batch.id, ctx.effective_as_of())?;

        let effect = AuditEffect::ImportRun {
            batch_id: validated_batch.id,
            document_id: doc.record.id,
            importer: run_out.importer_name,
            entries_count: inserted_count,
        };
        Ok(WriteOutcome::new(
            ImportRunOutput {
                batch: validated_batch,
                entries,
                declared_positions,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 4. import_batch_create
// ============================================================================

/// Entrada para abrir um lote vazio em rascunho para leitura de documento pela IA.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchCreateInput {
    /// Identificador do documento já registrado em `document`.
    pub document_id: i64,
    /// Conta principal opcional associada ao lote (validada contra o cadastro).
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Data inicial opcional do período coberto pelo documento (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub period_start: Option<Date>,
    /// Data final opcional do período coberto pelo documento (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub period_end: Option<Date>,
    /// Quando verdadeiro, valida e simula a criação sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da abertura de um lote vazio em conferência.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchCreateOutput {
    /// Lote criado em situação `draft`.
    pub batch: ImportBatchRecord,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct ImportBatchCreate;

impl Capability for ImportBatchCreate {
    const NAME: &'static str = "import_batch_create";
    const TITLE: &'static str = "Abrir lote de importação";
    const DESCRIPTION: &'static str = "Abre um lote de importação vazio em situação `draft` vinculado a um documento já registrado, para que a IA acrescente lançamentos extraídos via `import_batch_add_entries`. Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Import;
    const PHASE: u8 = 2;
    const HTTP: bool = false;

    type Input = ImportBatchCreateInput;
    type Output = ImportBatchCreateOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let Some(doc) = store.get_document(input.document_id)? else {
            return Err(AppError::not_found(
                format!("Documento {} não encontrado.", input.document_id),
                Vec::new(),
            ));
        };
        if let Some(account_id) = input.account_id
            && store.get_account(account_id)?.is_none()
        {
            return Err(AppError::not_found(
                format!("Conta {account_id} não encontrada."),
                Vec::new(),
            ));
        }
        let period_start = input.period_start.or(doc.period_start);
        let period_end = input.period_end.or(doc.period_end);
        if let (Some(from), Some(to)) = (period_start, period_end)
            && from > to
        {
            return Err(AppError::validation(
                "period_start",
                format!("A data inicial ({from}) não pode ser posterior à data final ({to})."),
                "Ajuste `period_start` e `period_end`.",
            ));
        }

        let batch = store.insert_import_batch(&NewImportBatch {
            document_id: doc.id,
            status: ImportBatchStatus::Draft,
            importer: None,
            // A routine's batch carries the routine as author, as in `import_run`
            // (`fase-9-open-finance.md`, section 2.14).
            created_by: if ctx.actor.as_str().starts_with("system:") {
                ctx.actor.as_str().to_string()
            } else {
                format!("ai:{}", ctx.actor.as_str())
            },
            created_at: ctx.clock.now_utc_iso(),
            period_start,
            period_end,
            new_assets: Vec::new(),
            validation: crate::ports::BatchValidationResult::default(),
        })?;

        let effect = AuditEffect::ImportBatchCreate {
            batch_id: batch.id,
            document_id: doc.id,
        };
        Ok(WriteOutcome::new(
            ImportBatchCreateOutput {
                batch,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 5. import_batch_add_entries
// ============================================================================

/// Lançamento proposto enviado para um lote em conferência.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProposedImportEntryInput {
    /// Número sequencial da linha (atribuído automaticamente quando omitido).
    #[serde(default)]
    pub line_no: Option<i64>,
    /// Carga JSON no formato de `NewLedgerEntry` (aceita `asset_ref` opcional para ativos novos).
    pub payload: Value,
    /// Referência ao trecho ou página do documento de onde o lançamento foi extraído.
    #[serde(default)]
    pub source_ref: Option<String>,
}

/// Entrada para acrescentar lançamentos, ativos novos, posições declaradas ou ajustar inclusão/exclusão em um lote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchAddEntriesInput {
    /// Identificador do lote em situação `draft` ou `validated`.
    pub batch_id: i64,
    /// Novos lançamentos propostos a acrescentar ao lote.
    #[serde(default)]
    pub entries: Vec<ProposedImportEntryInput>,
    /// Novos ativos a criar na confirmação do lote.
    #[serde(default)]
    pub new_assets: Vec<ProposedNewAsset>,
    /// Posições finais declaradas no documento para conferência de posição.
    #[serde(default)]
    pub declared_positions: Vec<NewImportDeclaredPosition>,
    /// Identificadores de `import_entry` existentes a marcar como `excluded`.
    #[serde(default)]
    pub exclude_entry_ids: Vec<i64>,
    /// Identificadores de `import_entry` marcados como `duplicate` que devem ser liberados explicitamente.
    #[serde(default)]
    pub include_duplicate_ids: Vec<i64>,
    /// Respostas aos bloqueios que pedem uma informação que o arquivo não traz
    /// (`subscription_amount_missing`, `refund_kind_missing`, `asset_change_source_missing`).
    #[serde(default)]
    pub answers: Vec<ImportEntryAnswer>,
    /// Outros lotes, em `draft` ou `validated`, com que este lote é validado em conjunto, como
    /// na confirmação conjunta: os bloqueios gravados nas linhas passam a ser os do grupo, e as
    /// respostas são conferidas contra eles. Sem lançamentos nem respostas, a chamada apenas
    /// valida o lote em conjunto.
    #[serde(default)]
    pub companion_batch_ids: Vec<i64>,
    /// Quando verdadeiro, simula a atualização e validação sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Tipo de provento que um reembolso do aluguel de ações substitui.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RefundKind {
    /// Dividendo.
    Dividend,
    /// Juros sobre capital próprio.
    Jcp,
}

impl RefundKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dividend => "dividend",
            Self::Jcp => "jcp",
        }
    }

    fn entry_type(self) -> EntryType {
        match self {
            Self::Dividend => EntryType::Dividend,
            Self::Jcp => EntryType::Jcp,
        }
    }
}

/// Resposta do usuário a um bloqueio de um lançamento proposto
/// (`docs/integracoes/importacao.md`, "Responder aos bloqueios").
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportEntryAnswer {
    /// Identificador do `import_entry` do lote que tem o bloqueio.
    pub entry_id: i64,
    /// `subscription_amount_missing`: valor pago na subscrição, decimal em texto.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub gross_amount: Option<Decimal>,
    /// `subscription_amount_missing`: ativo subscrito, quando o lote não o encontrou.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_ref: Option<String>,
    /// `refund_kind_missing`: provento que o reembolso substitui.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refund_kind: Option<RefundKind>,
    /// `asset_change_source_missing`: código do ativo de origem da troca.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_asset_ref: Option<String>,
}

/// Resultado da atualização e revalidação de um lote em conferência.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchAddEntriesOutput {
    /// Cabeçalho do lote revalidado.
    pub batch: ImportBatchRecord,
    /// Identificadores dos lançamentos propostos recém-adicionados nesta chamada.
    pub added_entry_ids: Vec<i64>,
    /// Lista completa atualizada de lançamentos propostos do lote.
    pub entries: Vec<ImportEntryRecord>,
    /// Lista atualizada de posições declaradas do lote.
    pub declared_positions: Vec<ImportDeclaredPositionRecord>,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct ImportBatchAddEntries;

impl Capability for ImportBatchAddEntries {
    const NAME: &'static str = "import_batch_add_entries";
    const TITLE: &'static str = "Acrescentar lançamentos ao lote";
    const DESCRIPTION: &'static str = "Acrescenta lançamentos propostos, ativos novos e posições declaradas a um lote em conferência (`draft` ou `validated`), permite excluir linhas ou liberar duplicatas explicitamente, recebe em `answers` as respostas do usuário aos bloqueios `subscription_amount_missing`, `refund_kind_missing` e `asset_change_source_missing`, e reexecuta toda a validação determinística. Com `companion_batch_ids`, valida o lote junto com os outros lotes de uma confirmação conjunta, antes de conferir as respostas e depois de gravá-las: é assim que se veem e respondem os bloqueios que só aparecem no grupo. Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Import;
    const PHASE: u8 = 2;
    const HTTP: bool = false;

    type Input = ImportBatchAddEntriesInput;
    type Output = ImportBatchAddEntriesOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let Some(mut batch) = store.get_import_batch(input.batch_id)? else {
            return Err(AppError::not_found(
                format!("Lote de importação {} não encontrado.", input.batch_id),
                Vec::new(),
            ));
        };
        if !matches!(
            batch.status,
            ImportBatchStatus::Draft | ImportBatchStatus::Validated
        ) {
            return Err(AppError::conflict(
                format!(
                    "O lote #{} está em situação '{}' e não pode mais ser alterado.",
                    batch.id,
                    batch.status.as_str()
                ),
                "Abra um novo lote para importar lançamentos adicionais.",
            ));
        }

        let previous_status = batch.status;
        // The companions follow the rule of the joint commit
        // (docs/integracoes/importacao.md, "Confirmar lotes juntos").
        let group_ids = commit_group_ids(batch.id, &input.companion_batch_ids)?;
        let companion_ids: Vec<i64> = group_ids[1..].to_vec();
        for &id in &companion_ids {
            let Some(companion) = store.get_import_batch(id)? else {
                return Err(AppError::not_found(
                    format!("Lote de importação {id} não encontrado."),
                    Vec::new(),
                ));
            };
            if !matches!(
                companion.status,
                ImportBatchStatus::Draft | ImportBatchStatus::Validated
            ) {
                return Err(AppError::conflict(
                    format!(
                        "O lote companheiro #{} está em situação '{}' e não pode ser validado em conjunto.",
                        companion.id,
                        companion.status.as_str()
                    ),
                    "Informe em `companion_batch_ids` só lotes em `draft` ou `validated`.",
                ));
            }
        }

        // Merge proposed new_assets (deduplicated case-insensitively by asset_ref).
        if !input.new_assets.is_empty() {
            for na in input.new_assets {
                let ref_upper = na.asset_ref.trim().to_ascii_uppercase();
                if let Some(existing) = batch
                    .new_assets
                    .iter_mut()
                    .find(|x| x.asset_ref.trim().eq_ignore_ascii_case(&ref_upper))
                {
                    *existing = na;
                } else {
                    batch.new_assets.push(na);
                }
            }
            store.update_import_batch(&batch)?;
        }

        let existing_entries = store.list_import_entries(batch.id)?;
        let mut next_line_no = existing_entries
            .iter()
            .map(|e| e.line_no)
            .max()
            .unwrap_or(0)
            + 1;

        let mut to_insert: Vec<NewImportEntry> = Vec::with_capacity(input.entries.len());
        let mut min_new_date: Option<Date> = batch.period_start;
        let mut max_new_date: Option<Date> = batch.period_end;

        for item in input.entries {
            let line_no = item.line_no.unwrap_or_else(|| {
                let n = next_line_no;
                next_line_no += 1;
                n
            });
            if line_no >= next_line_no {
                next_line_no = line_no + 1;
            }
            if let Some(d_str) = item.payload.get("date").and_then(Value::as_str)
                && let Ok(d) = d_str.parse::<Date>()
            {
                min_new_date = Some(min_new_date.map_or(d, |cur| cur.min(d)));
                max_new_date = Some(max_new_date.map_or(d, |cur| cur.max(d)));
            }
            to_insert.push(NewImportEntry {
                batch_id: batch.id,
                line_no,
                payload: item.payload,
                source_ref: item.source_ref,
                status: ImportEntryStatus::Pending,
                issues: Vec::new(),
            });
        }

        let added_entry_ids: Vec<i64> = if !to_insert.is_empty() {
            store
                .insert_import_entries(&to_insert)?
                .into_iter()
                .map(|e| e.id)
                .collect()
        } else {
            Vec::new()
        };

        if min_new_date != batch.period_start || max_new_date != batch.period_end {
            batch.period_start = min_new_date;
            batch.period_end = max_new_date;
            store.update_import_batch(&batch)?;
        }

        // Apply exclude_entry_ids & include_duplicate_ids.
        if !input.exclude_entry_ids.is_empty() || !input.include_duplicate_ids.is_empty() {
            let current_entries = store.list_import_entries(batch.id)?;
            for eid in &input.exclude_entry_ids {
                let Some(mut row) = current_entries.iter().find(|e| e.id == *eid).cloned() else {
                    return Err(AppError::not_found(
                        format!(
                            "Lançamento proposto {eid} não encontrado no lote #{}.",
                            batch.id
                        ),
                        Vec::new(),
                    ));
                };
                row.status = ImportEntryStatus::Excluded;
                row.issues.clear();
                store.update_import_entry(&row)?;
            }
            for eid in &input.include_duplicate_ids {
                let Some(mut row) = current_entries.iter().find(|e| e.id == *eid).cloned() else {
                    return Err(AppError::not_found(
                        format!(
                            "Lançamento proposto {eid} não encontrado no lote #{}.",
                            batch.id
                        ),
                        Vec::new(),
                    ));
                };
                if let Value::Object(ref mut map) = row.payload {
                    map.insert("_force_include".to_string(), Value::Bool(true));
                }
                row.status = ImportEntryStatus::Pending;
                store.update_import_entry(&row)?;
            }
        }

        if !input.declared_positions.is_empty() {
            store.upsert_import_declared_positions(batch.id, &input.declared_positions)?;
        }

        // A blocker that only the group shows is answered against the joint validation.
        if !input.answers.is_empty() && !companion_ids.is_empty() {
            revalidate_and_persist_batch_with(
                store,
                batch.id,
                ctx.effective_as_of(),
                &companion_ids,
            )?;
        }
        let answered_entries = apply_answers(store, batch.id, &input.answers)?;

        let (validated_batch, entries, declared_positions, _) = revalidate_and_persist_batch_with(
            store,
            batch.id,
            ctx.effective_as_of(),
            &companion_ids,
        )?;

        let effect = AuditEffect::ImportBatchAddEntries {
            batch_id: validated_batch.id,
            added_entry_ids: added_entry_ids.clone(),
            previous_status,
            answered_entries,
        };
        Ok(WriteOutcome::new(
            ImportBatchAddEntriesOutput {
                batch: validated_batch,
                added_entry_ids,
                entries,
                declared_positions,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 6. import_batch_get
// ============================================================================

/// Entrada para consultar todos os detalhes de um lote de importação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchGetInput {
    /// Identificador do lote de importação.
    pub batch_id: i64,
}

/// Detalhe completo de um lote em conferência ou finalizado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchGetOutput {
    /// Cabeçalho, novos ativos e resultado completo da validação do lote.
    pub batch: ImportBatchRecord,
    /// Metadados do documento de origem (sem bytes brutos).
    pub document: DocumentRecord,
    /// Todos os lançamentos propostos do lote com status e bloqueios/avisos.
    pub entries: Vec<ImportEntryRecord>,
    /// Posições finais declaradas associadas ao lote.
    pub declared_positions: Vec<ImportDeclaredPositionRecord>,
}

pub struct ImportBatchGet;

impl Capability for ImportBatchGet {
    const NAME: &'static str = "import_batch_get";
    const TITLE: &'static str = "Consultar detalhe do lote de importação";
    const DESCRIPTION: &'static str = "Retorna o cabeçalho do lote, metadados do documento de origem, lançamentos propostos, posições declaradas, ativos novos e resultado completo da validação (bloqueios, avisos, conferência de posição e substituições de posição inicial). Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Import;
    const PHASE: u8 = 2;
    const HTTP: bool = true;

    type Input = ImportBatchGetInput;
    type Output = ImportBatchGetOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let Some(batch) = store.get_import_batch(input.batch_id)? else {
            return Err(AppError::not_found(
                format!("Lote de importação {} não encontrado.", input.batch_id),
                Vec::new(),
            ));
        };
        let Some(document) = store.get_document(batch.document_id)? else {
            return Err(AppError::not_found(
                format!(
                    "Documento {} vinculado ao lote não encontrado.",
                    batch.document_id
                ),
                Vec::new(),
            ));
        };
        let entries = store.list_import_entries(batch.id)?;
        let declared_positions = store.list_import_declared_positions(batch.id)?;
        Ok(ImportBatchGetOutput {
            batch,
            document,
            entries,
            declared_positions,
        })
    }
}

// ============================================================================
// 7. import_batch_list
// ============================================================================

/// Filtros e paginação para listar lotes de importação.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchListInput {
    /// Filtra pela situação do lote (`draft`, `validated`, `committed`, `discarded`, `reverted`).
    #[serde(default)]
    pub status: Option<ImportBatchStatus>,
    /// Filtra por conta envolvida no lote.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Filtra pelo documento de origem.
    #[serde(default)]
    pub document_id: Option<i64>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Lista paginada de lotes de importação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchListOutput {
    /// Lotes retornados na página atual (mais recentes primeiro).
    pub items: Vec<ImportBatchRecord>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct ImportBatchList;

impl Capability for ImportBatchList {
    const NAME: &'static str = "import_batch_list";
    const TITLE: &'static str = "Listar lotes de importação";
    const DESCRIPTION: &'static str = "Lista os lotes de importação com filtros opcionais por situação (`draft`, `validated`, `committed`, `discarded`, `reverted`), conta e documento, com paginação. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Import;
    const PHASE: u8 = 2;
    const HTTP: bool = true;

    type Input = ImportBatchListInput;
    type Output = ImportBatchListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        let fetched = store.list_import_batches(&ImportBatchFilter {
            status: input.status,
            account_id: input.account_id,
            document_id: input.document_id,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);
        Ok(ImportBatchListOutput { items, page })
    }
}

// ============================================================================
// 8. import_batch_commit
// ============================================================================

/// Entrada para confirmar atomicamente um lote de importação validado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchCommitInput {
    /// Identificador do lote a confirmar.
    pub batch_id: i64,
    /// Outros lotes a confirmar junto com `batch_id`, numa só operação. A validação olha o
    /// registro mais todos os lotes do grupo, em ordem de data; basta um bloqueio para nada ser
    /// gravado. Use para lotes que dependem uns dos outros, como as planilhas de Negociação e de
    /// Movimentação da B3 do mesmo período.
    #[serde(default)]
    pub companion_batch_ids: Vec<i64>,
    /// Permite confirmar mesmo com bloqueios exclusivamente de divergência na conferência de posição (`position_mismatch`).
    #[serde(default)]
    pub allow_mismatch: bool,
    /// Motivo obrigatório quando `allow_mismatch` é verdadeiro.
    #[serde(default)]
    pub reason: Option<String>,
    /// Quando verdadeiro, valida e simula toda a confirmação (incluindo efeitos nas posições) sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da confirmação atômica de um lote de importação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchCommitOutput {
    /// Lote atualizado para situação `committed`.
    pub batch: ImportBatchRecord,
    /// Lotes de `companion_batch_ids`, também em `committed`. Os demais campos somam o grupo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub companion_batches: Vec<ImportBatchRecord>,
    /// Identificadores dos lançamentos gravados em `ledger_entry`.
    pub committed_entry_ids: Vec<i64>,
    /// Quantidade de lançamentos deixados de fora por duplicata provável.
    pub skipped_duplicate_count: usize,
    /// Quantidade de lançamentos excluídos manualmente antes da confirmação.
    pub skipped_excluded_count: usize,
    /// Identificadores dos ativos novos criados pelo lote.
    pub created_asset_ids: Vec<i64>,
    /// Identificadores das posições iniciais (`opening_position`) anuladas e substituídas pelo histórico do lote.
    pub replaced_opening_entry_ids: Vec<i64>,
    /// Efeito antes/depois nas posições e preços médios afetados.
    pub position_effects: Vec<PositionEffect>,
    /// Pares instituição → conta gravados no mapeamento de instituições por esta confirmação.
    #[serde(default)]
    pub institution_map_changes: Vec<InstitutionMapChange>,
    /// Origens de trocas de ativo gravadas no mapa de trocas de ativo por esta confirmação.
    #[serde(default)]
    pub asset_change_map_changes: Vec<AssetChangeMapChange>,
    /// Nome do ponto de restauração criado automaticamente antes da gravação, quando o lote atingiu o limite configurado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_point: Option<String>,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct ImportBatchCommit;

impl Capability for ImportBatchCommit {
    const NAME: &'static str = "import_batch_commit";
    const TITLE: &'static str = "Confirmar lote de importação";
    const DESCRIPTION: &'static str = "Confirma atomicamente um lote validado: cria ponto de restauração quando acima do limite configurado, cria ativos novos, grava os lançamentos pendentes (pulando duplicatas e excluídos), substitui posições iniciais cobertas pelo histórico, reprocessa posições/custos/lotes, grava no mapeamento de instituições a conta de cada instituição confirmada, liga os dois lados de cada transferência pareada pelo importador e marca o lote como `committed`. Com `companion_batch_ids`, confirma vários lotes numa só operação, validados juntos em ordem de data: tudo ou nada, com um só registro de auditoria. Pode ser integralmente desfeito via `audit_undo` (os lotes passam a `reverted` e o mapeamento volta ao anterior). Suporta `allow_mismatch` + `reason`, `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Import;
    const PHASE: u8 = 2;
    const HTTP: bool = true;

    type Input = ImportBatchCommitInput;
    type Output = ImportBatchCommitOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            reason: input.reason.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        // The batches of this commit: `batch_id` first, then the companions of a joint commit
        // (docs/integracoes/importacao.md, "Confirmar lotes juntos").
        let group_ids = commit_group_ids(input.batch_id, &input.companion_batch_ids)?;
        let mut previous_status = ImportBatchStatus::Draft;
        for (pos, &id) in group_ids.iter().enumerate() {
            let Some(initial_batch) = store.get_import_batch(id)? else {
                return Err(AppError::not_found(
                    format!("Lote de importação {id} não encontrado."),
                    Vec::new(),
                ));
            };
            if !matches!(
                initial_batch.status,
                ImportBatchStatus::Draft | ImportBatchStatus::Validated
            ) {
                return Err(AppError::conflict(
                    format!(
                        "O lote #{} está em situação '{}' e não pode ser confirmado.",
                        initial_batch.id,
                        initial_batch.status.as_str()
                    ),
                    "Apenas lotes em situação `validated` (ou `draft` com divergência aceita via `allow_mismatch`) podem ser confirmados.",
                ));
            }
            if pos == 0 {
                previous_status = initial_batch.status;
            }
        }

        let as_of = ctx.effective_as_of();
        let now_iso = ctx.clock.now_utc_iso();

        // Always re-run deterministic validation against current live store state inside the tx.
        // In a joint commit each batch is validated together with the others.
        let mut members: Vec<CommitMember> = Vec::with_capacity(group_ids.len());
        for &id in &group_ids {
            let others: Vec<i64> = group_ids.iter().copied().filter(|o| *o != id).collect();
            let (batch, entries, _declared_positions, outcome) =
                revalidate_and_persist_batch_with(store, id, as_of, &others)?;
            if entries.is_empty() {
                return Err(AppError::validation(
                    "batch_id",
                    format!(
                        "O lote #{} não possui lançamentos para confirmar.",
                        batch.id
                    ),
                    "Acrescente lançamentos ao lote via `import_batch_add_entries` antes de confirmar.",
                ));
            }
            members.push(CommitMember {
                batch,
                entries,
                outcome,
                recorded_divergence: false,
            });
        }

        let mut mismatch_reason: Option<String> = None;
        for member in &mut members {
            let blockers = &member.outcome.validation.blockers;
            if blockers.is_empty() {
                continue;
            }
            let only_position_mismatches = blockers.iter().all(|b| b.code == "position_mismatch");
            if input.allow_mismatch && only_position_mismatches {
                let reason = input
                    .reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        AppError::validation(
                            "reason",
                            "Confirmar um lote com divergência de posição (`allow_mismatch: true`) exige um `reason` não vazio.",
                            "Informe o motivo pelo qual a divergência está sendo aceita; ela ficará visível em `data_quality_get` até ser resolvida.",
                        )
                    })?
                    .to_string();
                member.recorded_divergence = true;
                mismatch_reason = Some(reason);
            } else {
                let first = blockers
                    .iter()
                    .find(|b| !(input.allow_mismatch && b.code == "position_mismatch"));
                let place = first
                    .and_then(|b| b.line_no)
                    .map(|line| {
                        let entry_id = member
                            .entries
                            .iter()
                            .find(|e| {
                                e.line_no == line
                                    && first
                                        .is_some_and(|b| e.issues.iter().any(|i| i.code == b.code))
                            })
                            .map(|e| format!(", `entry_id` {}", e.id))
                            .unwrap_or_default();
                        format!("linha {line}{entry_id}: ")
                    })
                    .unwrap_or_default();
                let first_msg = first
                    .map(|b| b.message.as_str())
                    .unwrap_or("Bloqueios impedem a confirmação.");
                let hint = if group_ids.len() > 1 {
                    format!(
                        "Os bloqueios da validação conjunta não ficam gravados por esta chamada. Para vê-los com `entry_id` e responder, chame `import_batch_add_entries` com `batch_id: {}` e `companion_batch_ids` com os outros lotes do grupo, com `answers` quando o bloqueio pede resposta; depois confirme de novo. Se houver apenas divergência de posição declarada, use `allow_mismatch: true` com `reason`.",
                        member.batch.id
                    )
                } else {
                    "Corrija os bloqueios apontados em `import_batch_get` (ou, se houver apenas divergência de posição declarada, use `allow_mismatch: true` com `reason`). Lotes que dependem uns dos outros são confirmados juntos, com `companion_batch_ids`, e os seus bloqueios são vistos e respondidos por `import_batch_add_entries` com os mesmos `companion_batch_ids`.".to_string()
                };
                return Err(AppError::conflict(
                    format!(
                        "O lote #{} possui {} bloqueio(s) e não está validado para confirmação: {place}{first_msg}",
                        member.batch.id,
                        blockers.len()
                    ),
                    hint,
                ));
            }
        }
        let recorded_divergence = members.iter().any(|m| m.recorded_divergence);

        let skipped_duplicate_count = members
            .iter()
            .flat_map(|m| m.entries.iter())
            .filter(|e| e.status == ImportEntryStatus::Duplicate)
            .count();
        let mut skipped_excluded_count = members
            .iter()
            .flat_map(|m| m.entries.iter())
            .filter(|e| e.status == ImportEntryStatus::Excluded)
            .count();
        let pending_rows: Vec<(usize, ImportEntryRecord)> = members
            .iter()
            .enumerate()
            .flat_map(|(member_idx, m)| {
                m.entries
                    .iter()
                    .filter(|e| e.status == ImportEntryStatus::Pending)
                    .cloned()
                    .map(move |e| (member_idx, e))
            })
            .collect();

        // Snapshot positions BEFORE mutation.
        let maps_before = load_domain_maps(store)?;
        let existing_entries = store.list_all_active_entries()?;
        let before_state = reprocess_ledger(
            &existing_entries,
            &maps_before.accounts,
            &maps_before.assets,
            None,
        )?;

        // 1. Automatic pre-import restore point when pending entries >= threshold (default 50).
        let threshold: usize = store
            .get_setting(RESTORE_POINT_THRESHOLD_SETTING_KEY)?
            .and_then(|s| s.value.as_u64())
            .map(|n| n as usize)
            .unwrap_or(DEFAULT_RESTORE_POINT_THRESHOLD);
        let restore_point =
            if !ctx.options.dry_run && pending_rows.len() >= threshold && threshold > 0 {
                let rp_name = format!("pre-import-{}", members[0].batch.id);
                store.create_restore_point(&rp_name, &now_iso)?;
                Some(rp_name)
            } else {
                None
            };

        // 2. Create proposed new assets, once per asset across the group.
        let mut created_asset_ids: Vec<i64> = Vec::new();
        let mut new_asset_map: BTreeMap<String, i64> = BTreeMap::new();
        for proposed in merged_new_assets(&members) {
            // If an asset with the same (kind, symbol) already exists, reuse it cleanly.
            let asset = if let Some(sym) = proposed.symbol.as_deref()
                && let Some(existing) = store.get_asset_by_kind_symbol(proposed.kind, sym)?
            {
                existing
            } else {
                let inserted = store.insert_asset(&NewAsset {
                    kind: proposed.kind,
                    symbol: proposed.symbol.clone(),
                    name: proposed.name.clone(),
                    currency: proposed.currency.clone(),
                    identifiers: proposed.identifiers.clone(),
                    terms: proposed.terms.clone(),
                    reserved: proposed.reserved,
                    price_source: proposed.price_source.clone(),
                    status: AssetStatus::Active,
                    created_at: now_iso.clone(),
                    updated_at: now_iso.clone(),
                })?;
                created_asset_ids.push(inserted.id);
                inserted
            };
            new_asset_map.insert(proposed.asset_ref.trim().to_ascii_uppercase(), asset.id);
            if let Some(sym) = proposed.symbol.as_deref() {
                new_asset_map.insert(sym.trim().to_ascii_uppercase(), asset.id);
            }
        }

        let mut maps = load_domain_maps(store)?;
        let fx_rates = store.list_all_fx_rates()?;
        let min_year = existing_entries
            .iter()
            .map(|e| e.date.year())
            .chain(std::iter::once(as_of.year() - 2))
            .min()
            .unwrap_or(as_of.year() - 2);
        let calendar = load_br_calendar(store, min_year, as_of.year() + 1)?;

        // 3. Parse, settle the events that depend on the position, sort chronologically
        //    (inflows before outflows on same day), and insert pending entries.
        let mut prepared_entries: Vec<PreparedCommitEntry> = Vec::with_capacity(pending_rows.len());
        for (member_idx, mut row) in pending_rows {
            let resolved = members[member_idx]
                .outcome
                .resolved_events
                .get(&row.id)
                .cloned();
            if resolved == Some(ResolvedEvent::LeftOut) {
                // Left out with a warning by the validation: nothing to write.
                row.status = ImportEntryStatus::Excluded;
                store.update_import_entry(&row)?;
                skipped_excluded_count += 1;
                continue;
            }
            let mut parsed: NewLedgerEntry =
                serde_json::from_value(row.payload.clone()).map_err(|err| {
                    AppError::validation(
                        "entries",
                        format!(
                            "Linha {}: lançamento inválido na confirmação: {err}",
                            row.line_no
                        ),
                        "Verifique o formato do lançamento em `import_batch_get`.",
                    )
                })?;
            resolve_asset_for_commit(&mut parsed, &row.payload, &maps.assets, &new_asset_map)?;
            if !parsed.currency.is_brl() && parsed.fx_rate.is_none() {
                let (ptax_sell, _) =
                    resolve_ptax_sell(&parsed.currency, parsed.date, &fx_rates, &calendar)
                        .ok_or_else(|| {
                            AppError::validation(
                                "fx_rate",
                                format!(
                                    "Linha {}: taxa PTAX ausente para {} em {}.",
                                    row.line_no, parsed.currency, parsed.date
                                ),
                                "Atualize as taxas de câmbio antes de confirmar o lote.",
                            )
                        })?;
                parsed.fx_rate = Some(ptax_sell);
            }
            match resolved {
                Some(ResolvedEvent::Factor(quantity) | ResolvedEvent::WholePosition(quantity)) => {
                    parsed.quantity = Some(quantity)
                }
                Some(ResolvedEvent::AssetChange { source_quantity }) => {
                    let source = payload_source_asset_ref(&row.payload)
                        .and_then(|raw| find_asset_for_commit(raw, &maps.assets, &new_asset_map))
                        .ok_or_else(|| {
                            AppError::validation(
                                "entries",
                                format!(
                                    "Linha {}: ativo de origem da troca não encontrado na confirmação.",
                                    row.line_no
                                ),
                                "Responda `asset_change_source_missing` com um ativo cadastrado.",
                            )
                        })?;
                    let out = symbol_change_out_leg(&parsed, Some(source), source_quantity);
                    prepared_entries.push((
                        member_idx,
                        row.clone(),
                        out,
                        CommitLeg::AssetChangeOut,
                    ));
                }
                _ => {}
            }
            prepared_entries.push((member_idx, row, parsed, CommitLeg::Row));
        }

        prepared_entries.sort_by_key(|(member_idx, row, entry, leg)| {
            (
                entry.date,
                assign_sequence_priority(entry.entry_type),
                *member_idx,
                row.line_no,
                row.id,
                *leg,
            )
        });

        // Sequences follow the chronological order, so a transfer leg inserted later (to point
        // to the other leg) keeps its place among the entries of its account and day.
        let mut next_sequence: BTreeMap<(i64, Date), i64> = BTreeMap::new();
        let mut sequences: Vec<i64> = Vec::with_capacity(prepared_entries.len());
        for (_, _, entry, _) in &prepared_entries {
            let key = (entry.account_id, entry.date);
            let sequence = match next_sequence.get_mut(&key) {
                Some(next) => {
                    let current = *next;
                    *next += 1;
                    current
                }
                None => {
                    let first = store.next_entry_sequence(entry.account_id, entry.date)?;
                    next_sequence.insert(key, first + 1);
                    first
                }
            };
            sequences.push(sequence);
        }
        let insertion_order = transfer_aware_insertion_order(&prepared_entries);
        let mut prepared_slots: Vec<Option<PreparedCommitEntry>> =
            prepared_entries.into_iter().map(Some).collect();

        let mut created_entry_ids: Vec<i64> = Vec::with_capacity(prepared_slots.len());
        let mut affected_keys: BTreeSet<(i64, i64)> = BTreeSet::new();
        let mut earliest_date_by_account: BTreeMap<i64, Date> = BTreeMap::new();
        let mut confirmed_institutions: Vec<(String, i64)> = Vec::new();
        // `transfer_out` ledger ids by (batch, link_group), for the `transfer_in` of each pair.
        let mut transfer_out_ids: BTreeMap<(usize, String), i64> = BTreeMap::new();
        // Outgoing leg of each asset change, by `import_entry` id, for the incoming leg.
        let mut asset_change_out_ids: BTreeMap<i64, i64> = BTreeMap::new();
        let mut confirmed_asset_changes: Vec<(String, String)> = Vec::new();
        // Investment of each committed `pluggy_api` line and the asset it went to.
        let mut confirmed_investments: Vec<(String, i64)> = Vec::new();

        for idx in insertion_order {
            let Some((member_idx, mut row, mut entry, leg)) = prepared_slots[idx].take() else {
                continue;
            };
            if leg == CommitLeg::Row
                && entry.entry_type == EntryType::SymbolChange
                && let Some(&out_id) = asset_change_out_ids.get(&row.id)
            {
                entry.related_entry_id = Some(out_id);
                let code = entry
                    .asset_id
                    .and_then(|aid| maps.assets.get(&aid))
                    .and_then(|a| a.symbol.as_deref())
                    .or_else(|| payload_asset_ref(&row.payload));
                if let (Some(code), Some(source)) = (code, payload_source_asset_ref(&row.payload)) {
                    confirmed_asset_changes.push((
                        asset_change_map_key(code, entry.date),
                        source.to_ascii_uppercase(),
                    ));
                }
            }
            let link_group = payload_link_group(&row.payload).map(str::to_string);
            if entry.entry_type == EntryType::TransferIn
                && entry.related_entry_id.is_none()
                && let Some(group) = link_group.as_ref()
                && let Some(&out_id) = transfer_out_ids.get(&(member_idx, group.clone()))
            {
                entry.related_entry_id = Some(out_id);
            }
            if let Some(name) = payload_institution_name(&row.payload) {
                confirmed_institutions.push((name.to_string(), entry.account_id));
            }
            if let (Some(investment_id), Some(asset_id)) = (
                row.source_ref
                    .as_deref()
                    .and_then(crate::pluggy::source_ref_investment),
                entry.asset_id,
            ) {
                confirmed_investments.push((investment_id.to_string(), asset_id));
            }
            let Some(account) = maps.accounts.get(&entry.account_id) else {
                return Err(AppError::not_found(
                    format!("Conta {} não encontrada.", entry.account_id),
                    Vec::new(),
                ));
            };
            let asset = entry.asset_id.and_then(|aid| maps.assets.get(&aid));
            validate_entry(&entry, account, asset, as_of)?;

            if let Some(aid) = entry.asset_id {
                affected_keys.insert((entry.account_id, aid));
            }
            earliest_date_by_account
                .entry(entry.account_id)
                .and_modify(|d| *d = (*d).min(entry.date))
                .or_insert(entry.date);

            let is_transfer_out = entry.entry_type == EntryType::TransferOut;
            let fingerprint = compute_fingerprint(&entry);
            let inserted = store.insert_entry(&InsertLedgerEntry {
                entry,
                sequence: sequences[idx],
                fingerprint,
                created_by: ctx.actor.as_str().to_string(),
                created_at: now_iso.clone(),
            })?;
            let member_batch = &members[member_idx].batch;
            store.link_ledger_entry_import(
                inserted.id,
                member_batch.id,
                member_batch.document_id,
            )?;
            if is_transfer_out && let Some(group) = link_group {
                transfer_out_ids.insert((member_idx, group), inserted.id);
            }
            created_entry_ids.push(inserted.id);
            if leg == CommitLeg::AssetChangeOut {
                // The import line points to the incoming leg, inserted next.
                asset_change_out_ids.insert(row.id, inserted.id);
                continue;
            }

            row.status = ImportEntryStatus::Committed;
            row.ledger_entry_id = Some(inserted.id);
            store.update_import_entry(&row)?;
        }

        // 4. Void replaced opening_position entries and pull back `account.history_complete_since`.
        let mut replaced_opening_entry_ids: Vec<i64> = Vec::new();
        let mut previous_account_history_since: Vec<(i64, Option<String>)> = Vec::new();
        let mut updated_accounts_history: BTreeSet<i64> = BTreeSet::new();

        for member in &members {
            for rep in &member.outcome.validation.opening_replacements {
                if !rep.quantity_matches || replaced_opening_entry_ids.contains(&rep.entry_id) {
                    continue;
                }
                store.void_entry(
                    rep.entry_id,
                    &now_iso,
                    ctx.actor.as_str(),
                    &format!(
                        "Substituída por histórico importado no lote #{}",
                        member.batch.id
                    ),
                )?;
                replaced_opening_entry_ids.push(rep.entry_id);
                affected_keys.insert((rep.account_id, rep.asset_id));

                if let Some(&earliest_imported) = earliest_date_by_account.get(&rep.account_id)
                    && let Some(acct) = maps.accounts.get(&rep.account_id)
                {
                    let new_since = match acct.history_complete_since {
                        Some(prev) => prev.min(earliest_imported),
                        None => earliest_imported,
                    };
                    if acct.history_complete_since != Some(new_since) {
                        if updated_accounts_history.insert(rep.account_id) {
                            previous_account_history_since.push((
                                rep.account_id,
                                acct.history_complete_since.map(|d| d.to_string()),
                            ));
                        }
                        let updated_acct = store.update_account_history_complete_since(
                            rep.account_id,
                            Some(new_since),
                            &now_iso,
                        )?;
                        maps.accounts.insert(updated_acct.id, updated_acct);
                    }
                }
            }
        }

        // 5. Reprocess derived state (`position`, `holding`, `lot`) atomically.
        let after_state = reprocess_and_persist(store, &maps.accounts, &maps.assets)?;
        let position_effects =
            compute_position_effects(&before_state, &after_state, &maps.accounts, &affected_keys);

        // 6. Record unresolved divergence in `setting` for batches committed with `allow_mismatch`.
        for member in members.iter_mut().filter(|m| m.recorded_divergence) {
            let batch = &mut member.batch;
            batch.validation.unresolved_divergence = true;
            let mismatched: Vec<PositionReconciliation> = batch
                .validation
                .reconciliations
                .iter()
                .filter(|r| !r.matches)
                .cloned()
                .collect();
            let mut divergences: Vec<ImportDivergenceIssue> =
                match store.get_setting(UNRESOLVED_DIVERGENCES_SETTING_KEY)? {
                    Some(rec) => serde_json::from_value(rec.value).unwrap_or_default(),
                    None => Vec::new(),
                };
            divergences.retain(|d| d.batch_id != batch.id);
            divergences.push(ImportDivergenceIssue {
                batch_id: batch.id,
                document_id: batch.document_id,
                reason: mismatch_reason.clone().unwrap_or_default(),
                committed_at: now_iso.clone(),
                reconciliations: mismatched,
            });
            let val = serde_json::to_value(&divergences).map_err(|err| {
                AppError::internal(
                    "serialize-divergences",
                    format!("Falha ao gravar divergência de conferência: {err}"),
                )
            })?;
            store.upsert_setting(UNRESOLVED_DIVERGENCES_SETTING_KEY, &val, &now_iso)?;
        }

        // 7. Confirming the batch confirms its institution -> account mapping.
        let mut institution_map = load_institution_map(store)?;
        let institution_map_changes =
            confirmed_institution_map_changes(&confirmed_institutions, &institution_map);
        if !institution_map_changes.is_empty() {
            for change in &institution_map_changes {
                institution_map.insert(change.institution.clone(), change.account_id);
            }
            save_institution_map(store, &institution_map, &now_iso)?;
        }

        // 8. ...and the sources of its asset changes.
        let mut asset_change_map = load_asset_change_map(store)?;
        let asset_change_map_changes =
            confirmed_asset_change_map_changes(&confirmed_asset_changes, &asset_change_map);
        if !asset_change_map_changes.is_empty() {
            for change in &asset_change_map_changes {
                asset_change_map.insert(change.key.clone(), change.source.clone());
            }
            save_asset_change_map(store, &asset_change_map, &now_iso)?;
        }

        // 8b. ...and the asset of each Open Finance investment (phase 9, section 2.5).
        let mut investment_map = crate::pluggy::load_investment_map(store)?;
        let investment_map_changes = crate::pluggy::confirmed_investment_map_changes(
            &confirmed_investments,
            &investment_map,
        );
        if !investment_map_changes.is_empty() {
            for change in &investment_map_changes {
                investment_map.insert(change.investment_id.clone(), change.asset_id);
            }
            crate::pluggy::save_investment_map(store, &investment_map, &now_iso)?;
        }

        // 9. Mark every batch of the group as committed.
        let mut saved_batches: Vec<ImportBatchRecord> = Vec::with_capacity(members.len());
        for member in members {
            let mut batch = member.batch;
            batch.status = ImportBatchStatus::Committed;
            batch.committed_at = Some(now_iso.clone());
            batch.committed_by = Some(ctx.actor.as_str().to_string());
            batch.restore_point = restore_point.clone();
            saved_batches.push(store.update_import_batch(&batch)?);
        }
        let saved_batch = saved_batches.remove(0);
        let companion_batches = saved_batches;

        // 10. The batches leave review: their `batch_review` alerts are resolved.
        let mut resolved_alerts = Vec::new();
        for batch in std::iter::once(&saved_batch).chain(companion_batches.iter()) {
            if let Some(before) = resolve_batch_review_alert(store, batch.id, &now_iso)? {
                resolved_alerts.push(before);
            }
        }

        let effect = AuditEffect::ImportBatchCommit {
            batch_id: saved_batch.id,
            document_id: saved_batch.document_id,
            created_asset_ids: created_asset_ids.clone(),
            created_entry_ids: created_entry_ids.clone(),
            replaced_opening_entry_ids: replaced_opening_entry_ids.clone(),
            previous_account_history_since,
            previous_status,
            recorded_divergence,
            institution_map_changes: institution_map_changes.clone(),
            asset_change_map_changes: asset_change_map_changes.clone(),
            investment_map_changes,
            companion_batch_ids: companion_batches.iter().map(|b| b.id).collect(),
            resolved_alerts,
        };

        let mut outcome_write = WriteOutcome::new(
            ImportBatchCommitOutput {
                batch: saved_batch,
                companion_batches,
                committed_entry_ids: created_entry_ids,
                skipped_duplicate_count,
                skipped_excluded_count,
                created_asset_ids,
                replaced_opening_entry_ids,
                position_effects,
                institution_map_changes,
                asset_change_map_changes,
                restore_point: restore_point.clone(),
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        );
        if let Some(rp) = restore_point {
            outcome_write = outcome_write.with_restore_point(rp);
        }
        Ok(outcome_write)
    }
}

/// Writes the answers of `import_batch_add_entries` into the proposed entries
/// (`docs/integracoes/importacao.md`, "Responder aos bloqueios"). Returns the payload each
/// answered line had before, for `audit_undo`.
fn apply_answers(
    store: &mut dyn StoreWrite,
    batch_id: i64,
    answers: &[ImportEntryAnswer],
) -> Result<Vec<AnsweredImportEntry>, AppError> {
    if answers.is_empty() {
        return Ok(Vec::new());
    }
    let rows = store.list_import_entries(batch_id)?;
    let mut answered: Vec<AnsweredImportEntry> = Vec::with_capacity(answers.len());
    for answer in answers {
        let refuse = |message: String, hint: &str| {
            AppError::validation("answers", message, hint.to_string())
        };
        let Some(mut row) = rows.iter().find(|r| r.id == answer.entry_id).cloned() else {
            return Err(refuse(
                format!(
                    "O lançamento proposto {} não pertence ao lote #{batch_id}.",
                    answer.entry_id
                ),
                "Use o `entry_id` que `import_batch_get` mostra no bloqueio deste lote.",
            ));
        };
        if answered.iter().any(|a| a.entry_id == row.id) {
            return Err(refuse(
                format!("Mais de uma resposta para a linha {}.", row.line_no),
                "Envie uma resposta por lançamento proposto.",
            ));
        }
        let has_blocker = |code: &str| {
            row.status == ImportEntryStatus::Pending && row.issues.iter().any(|i| i.code == code)
        };
        let previous_payload = row.payload.clone();
        let Value::Object(fields) = &mut row.payload else {
            return Err(refuse(
                format!("Linha {}: lançamento proposto ilegível.", row.line_no),
                "Exclua a linha e acrescente o lançamento à mão.",
            ));
        };
        let line = row.line_no;
        if has_blocker("subscription_amount_missing") {
            if answer.refund_kind.is_some() || answer.source_asset_ref.is_some() {
                return Err(refuse(
                    format!(
                        "Linha {line}: a subscrição pede só `gross_amount` e, se faltar o ativo, `asset_ref`."
                    ),
                    "Retire os outros campos da resposta.",
                ));
            }
            let gross = answer.gross_amount.filter(|g| *g > Decimal::ZERO).ok_or_else(|| {
                refuse(
                    format!("Linha {line}: informe o valor pago na subscrição, positivo, em `gross_amount`."),
                    "O valor está no informe da corretora ou no aviso de subscrição.",
                )
            })?;
            let quantity = fields
                .get("quantity")
                .and_then(Value::as_str)
                .and_then(|q| q.parse::<Decimal>().ok())
                .filter(|q| *q > Decimal::ZERO)
                .ok_or_else(|| {
                    refuse(
                        format!("Linha {line}: a subscrição não tem quantidade."),
                        "Exclua a linha e acrescente o lançamento à mão.",
                    )
                })?;
            let has_asset = fields.get("asset_id").is_some_and(|v| !v.is_null())
                || payload_asset_ref(&previous_payload).is_some();
            match answer
                .asset_ref
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty())
            {
                Some(asset_ref) => {
                    fields.remove("asset_id");
                    fields.insert(
                        "asset_ref".to_string(),
                        Value::String(asset_ref.to_string()),
                    );
                }
                None if !has_asset => {
                    return Err(refuse(
                        format!("Linha {line}: informe também o ativo subscrito, em `asset_ref`."),
                        "Um ativo que ainda não existe vai em `new_assets` na mesma chamada.",
                    ));
                }
                None => {}
            }
            let unit_price = round_half_to_even(gross / quantity, 10).normalize();
            fields.insert(
                "gross_amount".to_string(),
                Value::String(canonical_decimal(gross)),
            );
            fields.insert(
                "unit_price".to_string(),
                Value::String(canonical_decimal(unit_price)),
            );
            fields.insert(
                "net_amount".to_string(),
                Value::String(canonical_decimal(gross)),
            );
        } else if has_blocker("refund_kind_missing") {
            let only_kind = answer.gross_amount.is_none()
                && answer.asset_ref.is_none()
                && answer.source_asset_ref.is_none();
            let Some(kind) = answer.refund_kind.filter(|_| only_kind) else {
                return Err(refuse(
                    format!(
                        "Linha {line}: o reembolso pede só `refund_kind`: `dividend` ou `jcp`."
                    ),
                    "Pergunte ao usuário qual provento o reembolso substitui.",
                ));
            };
            fields.insert(
                "type".to_string(),
                Value::String(kind.entry_type().as_str().to_string()),
            );
            fields.insert(
                REFUND_KIND_PAYLOAD_KEY.to_string(),
                Value::String(kind.as_str().to_string()),
            );
        } else if has_blocker("asset_change_source_missing") {
            let only_source = answer.gross_amount.is_none()
                && answer.asset_ref.is_none()
                && answer.refund_kind.is_none();
            let Some(source) = answer
                .source_asset_ref
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && only_source)
            else {
                return Err(refuse(
                    format!(
                        "Linha {line}: a troca de ativo pede só `source_asset_ref`, o código do ativo de origem."
                    ),
                    "Pergunte ao usuário de qual ativo veio o ativo novo.",
                ));
            };
            fields.insert(
                SOURCE_ASSET_REF_PAYLOAD_KEY.to_string(),
                Value::String(source.to_ascii_uppercase()),
            );
        } else {
            return Err(refuse(
                format!(
                    "A linha {line} não tem bloqueio que peça resposta (`subscription_amount_missing`, `refund_kind_missing` ou `asset_change_source_missing`)."
                ),
                "Confira os bloqueios do lote em `import_batch_get`.",
            ));
        }
        store.update_import_entry(&row)?;
        answered.push(AnsweredImportEntry {
            entry_id: row.id,
            previous_payload,
        });
    }
    Ok(answered)
}

/// One batch of a commit, revalidated inside the transaction.
struct CommitMember {
    batch: ImportBatchRecord,
    entries: Vec<ImportEntryRecord>,
    outcome: BatchValidationOutcome,
    recorded_divergence: bool,
}

/// Which ledger entry of an import line a prepared entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CommitLeg {
    /// The outgoing leg of an asset change, inserted before the line's own entry.
    AssetChangeOut,
    /// The line's own entry.
    Row,
}

/// `(index of the batch in the commit group, import entry, ledger entry to insert, leg)`.
type PreparedCommitEntry = (usize, ImportEntryRecord, NewLedgerEntry, CommitLeg);

/// `batch_id` followed by the companions of a joint commit, refusing repetitions.
fn commit_group_ids(batch_id: i64, companion_batch_ids: &[i64]) -> Result<Vec<i64>, AppError> {
    let mut group = vec![batch_id];
    for &id in companion_batch_ids {
        if group.contains(&id) {
            return Err(AppError::validation(
                "companion_batch_ids",
                format!("O lote #{id} aparece mais de uma vez na confirmação conjunta."),
                "Informe em `companion_batch_ids` apenas os outros lotes, cada um uma vez, sem repetir `batch_id`.",
            ));
        }
        group.push(id);
    }
    Ok(group)
}

/// New assets proposed by the batches of a commit, once per `asset_ref`. A settled kind
/// replaces a guess flagged as uncertain.
fn merged_new_assets(members: &[CommitMember]) -> Vec<&ProposedNewAsset> {
    let mut merged: Vec<&ProposedNewAsset> = Vec::new();
    for proposed in members.iter().flat_map(|m| m.batch.new_assets.iter()) {
        let key = proposed.asset_ref.trim();
        match merged
            .iter()
            .position(|p| p.asset_ref.trim().eq_ignore_ascii_case(key))
        {
            Some(pos) if merged[pos].kind_uncertain && !proposed.kind_uncertain => {
                merged[pos] = proposed;
            }
            Some(_) => {}
            None => merged.push(proposed),
        }
    }
    merged
}

/// Payload key linking the two legs of a transfer proposed by an importer.
fn payload_link_group(payload: &Value) -> Option<&str> {
    payload.get("link_group").and_then(Value::as_str)
}

/// Chronological insertion order, except that the `transfer_in` of a pair waits for its
/// `transfer_out`, so it can point to it through `related_entry_id`.
fn transfer_aware_insertion_order(prepared: &[PreparedCommitEntry]) -> Vec<usize> {
    let pair_key = |idx: usize| {
        let (member_idx, row, _, _) = &prepared[idx];
        payload_link_group(&row.payload).map(|group| (*member_idx, group))
    };
    let outs: BTreeSet<(usize, &str)> = (0..prepared.len())
        .filter(|&idx| prepared[idx].2.entry_type == EntryType::TransferOut)
        .filter_map(pair_key)
        .collect();

    let mut order = Vec::with_capacity(prepared.len());
    let mut inserted_outs: BTreeSet<(usize, &str)> = BTreeSet::new();
    let mut waiting: BTreeMap<(usize, &str), Vec<usize>> = BTreeMap::new();
    for (idx, (_, _, entry, _)) in prepared.iter().enumerate() {
        match (entry.entry_type, pair_key(idx)) {
            (EntryType::TransferIn, Some(key))
                if outs.contains(&key) && !inserted_outs.contains(&key) =>
            {
                waiting.entry(key).or_default().push(idx);
            }
            (EntryType::TransferOut, Some(key)) => {
                order.push(idx);
                inserted_outs.insert(key);
                if let Some(released) = waiting.remove(&key) {
                    order.extend(released);
                }
            }
            _ => order.push(idx),
        }
    }
    order.extend(waiting.into_values().flatten());
    order
}

// ============================================================================
// 9. import_batch_discard
// ============================================================================

/// Entrada para descartar um lote em conferência antes da confirmação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchDiscardInput {
    /// Identificador do lote a descartar (`draft` ou `validated`).
    pub batch_id: i64,
    /// Confirmação explícita obrigatória para executar esta operação sensível.
    #[serde(default)]
    pub confirm: bool,
    /// Motivo obrigatório do descarte, gravado na trilha de auditoria.
    #[serde(default)]
    pub reason: Option<String>,
    /// Quando verdadeiro, simula o descarte sem persistir no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado do descarte de um lote em conferência.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchDiscardOutput {
    /// Lote atualizado para situação `discarded`.
    pub batch: ImportBatchRecord,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct ImportBatchDiscard;

impl Capability for ImportBatchDiscard {
    const NAME: &'static str = "import_batch_discard";
    const TITLE: &'static str = "Descartar lote de importação";
    const DESCRIPTION: &'static str = "Descarta um lote em conferência (`draft` ou `validated`) sem alterar o registro principal nem apagar o documento de origem. Escrita sensível: exige `confirm: true` e `reason` não vazio; pode ser desfeito via `audit_undo`.";
    const LEVEL: Level = Level::Sensitive;
    const TOOLSET: Toolset = Toolset::Import;
    const PHASE: u8 = 2;
    const HTTP: bool = true;

    type Input = ImportBatchDiscardInput;
    type Output = ImportBatchDiscardOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            confirm: input.confirm,
            reason: input.reason.clone(),
            as_of: None,
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn preview_confirmation(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: &Self::Input,
    ) -> Result<String, AppError> {
        let Some(batch) = store.get_import_batch(input.batch_id)? else {
            return Err(AppError::not_found(
                format!("Lote de importação {} não encontrado.", input.batch_id),
                Vec::new(),
            ));
        };
        if !matches!(
            batch.status,
            ImportBatchStatus::Draft | ImportBatchStatus::Validated
        ) {
            return Err(AppError::conflict(
                format!(
                    "O lote #{} está em situação '{}' e não pode ser descartado.",
                    batch.id,
                    batch.status.as_str()
                ),
                "Apenas lotes em situação `draft` ou `validated` podem ser descartados.",
            ));
        }
        let entries_count = store.list_import_entries(batch.id)?.len();
        Ok(format!(
            "Confirmação necessária para descartar o lote de importação #{} (situação '{}', {} lançamento(s) proposto(s), documento #{}). O documento original permanecerá preservado.",
            batch.id,
            batch.status.as_str(),
            entries_count,
            batch.document_id
        ))
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let Some(mut batch) = store.get_import_batch(input.batch_id)? else {
            return Err(AppError::not_found(
                format!("Lote de importação {} não encontrado.", input.batch_id),
                Vec::new(),
            ));
        };
        if !matches!(
            batch.status,
            ImportBatchStatus::Draft | ImportBatchStatus::Validated
        ) {
            return Err(AppError::conflict(
                format!(
                    "O lote #{} está em situação '{}' e não pode ser descartado.",
                    batch.id,
                    batch.status.as_str()
                ),
                "Apenas lotes em situação `draft` ou `validated` podem ser descartados.",
            ));
        }

        let previous_status = batch.status;
        batch.status = ImportBatchStatus::Discarded;
        let saved = store.update_import_batch(&batch)?;
        let resolved_alert = resolve_batch_review_alert(store, saved.id, &ctx.clock.now_utc_iso())?;

        let effect = AuditEffect::ImportBatchDiscard {
            batch_id: saved.id,
            previous_status,
            resolved_alert,
        };
        Ok(WriteOutcome::new(
            ImportBatchDiscardOutput {
                batch: saved,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}
