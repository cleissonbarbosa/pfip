use jiff::civil::Date;
use pfip_domain::AlertStatus;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::alerts::{LIVE_STATUSES, reconcile_darf_alerts};
use crate::audit::AuditEffect;
use crate::capabilities::common::{
    PageInfo, load_domain_maps, paginate_fetched, parse_page_params, reprocess_and_persist,
    validate_restore_point_name,
};
use crate::capabilities::import::{
    remove_unresolved_divergence, revalidate_and_persist_batch, revert_asset_change_map_changes,
    revert_institution_map_changes,
};
use crate::capabilities::price_history::PRICE_HISTORY_SOURCE;
use crate::capabilities::scenarios::MAX_OPEN_SCENARIOS;
use crate::capabilities::tax::refresh_tax_assessments;
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    AlertFilter, AlertRecord, AllocationPolicyStatus, AuditEntry, AuditFilter, ImportBatchStatus,
    ImportEntryStatus, NotificationStatus, RestorePointInfo, StoreRead, StoreWrite,
};
use crate::snapshots::{calendar_days, rebuild_snapshots};

// ============================================================================
// 19. audit_list
// ============================================================================

/// Filtros e paginação para consultar a trilha de auditoria.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuditListInput {
    /// Filtra pelo autor da operação (nome do token, `dashboard`, `cli` ou `system:...`).
    #[serde(default)]
    pub actor: Option<String>,
    /// Filtra pelo nome da capacidade executada (ex.: `entry_record`).
    #[serde(default)]
    pub capability: Option<String>,
    /// Instante ou data inicial inclusiva em ISO-8601 (`AAAA-MM-DD` ou `AAAA-MM-DDTHH:MM:SSZ`).
    #[serde(default)]
    pub from: Option<String>,
    /// Instante ou data final inclusiva em ISO-8601 (`AAAA-MM-DD` ou `AAAA-MM-DDTHH:MM:SSZ`).
    #[serde(default)]
    pub to: Option<String>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Lista paginada da trilha de auditoria.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuditListOutput {
    /// Registros da trilha de auditoria em ordem decrescente (mais recentes primeiro).
    pub items: Vec<AuditEntry>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct AuditList;

impl Capability for AuditList {
    const NAME: &'static str = "audit_list";
    const TITLE: &'static str = "Consultar trilha de auditoria";
    const DESCRIPTION: &'static str = "Lista os registros da trilha de auditoria de todas as escritas executadas, filtráveis por autor, capacidade e período, com paginação.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = AuditListInput;
    type Output = AuditListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        let fetched = store.list_audit_entries(&AuditFilter {
            actor: input.actor,
            capability: input.capability,
            from: input.from,
            to: input.to,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);
        Ok(AuditListOutput { items, page })
    }
}

// ============================================================================
// 20. audit_undo
// ============================================================================

/// Entrada para desfazer uma operação auditada aplicando sua inversa.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuditUndoInput {
    /// Identificador do registro na trilha de auditoria a desfazer.
    pub audit_id: i64,
    /// Confirmação explícita obrigatória para executar esta operação sensível.
    #[serde(default)]
    pub confirm: bool,
    /// Motivo obrigatório do desfazimento, gravado na nova entrada de auditoria.
    #[serde(default)]
    pub reason: Option<String>,
    /// Quando verdadeiro, simula o desfazimento sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado do desfazimento de uma operação auditada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuditUndoOutput {
    /// Identificador do registro de auditoria original que foi desfeito.
    pub undone_audit_id: i64,
    /// Resumo em português do que foi restaurado ou anulado.
    pub restored_summary: String,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do novo registro na trilha de auditoria referente ao desfazimento (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct AuditUndo;

impl Capability for AuditUndo {
    const NAME: &'static str = "audit_undo";
    const TITLE: &'static str = "Desfazer operação auditada";
    const DESCRIPTION: &'static str = "Desfaz uma operação anterior da trilha de auditoria aplicando sua inversa de forma atômica e reprocessando derivados quando aplicável. Rejeita desfazimento duplicado com `conflict`. Escrita sensível: exige `confirm: true` e `reason` não vazio.";
    const LEVEL: Level = Level::Sensitive;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = AuditUndoInput;
    type Output = AuditUndoOutput;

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
        let Some(target) = store.get_audit_entry(input.audit_id)? else {
            return Err(AppError::not_found(
                format!("Registro de auditoria {} não encontrado.", input.audit_id),
                Vec::new(),
            ));
        };
        if let Some(existing_undo) = target.undone_by_id {
            return Err(AppError::conflict(
                format!(
                    "O registro de auditoria {} já foi desfeito pelo registro #{existing_undo}.",
                    target.id
                ),
                "Cada operação auditada só pode ser desfeita uma vez.",
            ));
        }
        Ok(format!(
            "Confirmação necessária para desfazer o registro de auditoria #{} (capacidade '{}', executado por '{}' em {}) aplicando sua operação inversa.",
            target.id, target.capability, target.actor, target.at
        ))
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let Some(target) = store.get_audit_entry(input.audit_id)? else {
            return Err(AppError::not_found(
                format!("Registro de auditoria {} não encontrado.", input.audit_id),
                Vec::new(),
            ));
        };
        if let Some(existing_undo) = target.undone_by_id {
            return Err(AppError::conflict(
                format!(
                    "O registro de auditoria {} já foi desfeito pelo registro #{existing_undo}.",
                    target.id
                ),
                "Cada operação auditada só pode ser desfeita uma vez.",
            ));
        }

        let parsed_effect: AuditEffect =
            serde_json::from_value(target.effect.clone()).map_err(|err| {
                AppError::internal(
                    "audit-effect-parse",
                    format!(
                        "Não foi possível interpretar o efeito do registro de auditoria #{}: {err}",
                        target.id
                    ),
                )
            })?;

        let now_iso = ctx.clock.now_utc_iso();
        let reason_str = input
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .unwrap_or("[desfeito via audit_undo]");

        let restored_summary = match parsed_effect {
            AuditEffect::InstitutionUpsert {
                created,
                before,
                after,
            } => {
                if created {
                    store.delete_institution(after.id)?;
                    format!(
                        "Removida a criação da instituição '{}' (id={}).",
                        after.name, after.id
                    )
                } else if let Some(prev) = before {
                    store.restore_institution(&prev)?;
                    format!(
                        "Restaurado o cadastro anterior da instituição '{}' (id={}).",
                        prev.name, prev.id
                    )
                } else {
                    return Err(AppError::internal(
                        "audit-missing-before",
                        "Registro de auditoria sem estado anterior para restauração.",
                    ));
                }
            }
            AuditEffect::AccountUpsert {
                created,
                before,
                after,
                created_synthetic_asset,
            } => {
                if created {
                    store.delete_account(after.id)?;
                    if let Some(synth) = created_synthetic_asset {
                        store.delete_asset(synth.id)?;
                    }
                    format!(
                        "Removida a criação da conta '{}' (id={}).",
                        after.name, after.id
                    )
                } else if let Some(prev) = before {
                    store.restore_account(&prev)?;
                    if let Some(synth) = created_synthetic_asset {
                        store.delete_asset(synth.id)?;
                    }
                    format!(
                        "Restaurado o cadastro anterior da conta '{}' (id={}).",
                        prev.name, prev.id
                    )
                } else {
                    return Err(AppError::internal(
                        "audit-missing-before",
                        "Registro de auditoria sem estado anterior para restauração.",
                    ));
                }
            }
            AuditEffect::AssetUpsert {
                created,
                before,
                after,
                risk_before,
                ..
            } => {
                if created {
                    store.delete_asset(after.id)?;
                    format!(
                        "Removida a criação do ativo '{}' (id={}).",
                        after.name, after.id
                    )
                } else if let Some(prev) = before {
                    store.restore_asset(&prev)?;
                    if let Some(risk) = risk_before {
                        store.set_asset_risk(prev.id, &risk)?;
                    }
                    format!(
                        "Restaurado o cadastro anterior do ativo '{}' (id={}).",
                        prev.name, prev.id
                    )
                } else {
                    return Err(AppError::internal(
                        "audit-missing-before",
                        "Registro de auditoria sem estado anterior para restauração.",
                    ));
                }
            }
            AuditEffect::AllocationClassUpsert {
                created,
                before,
                after,
                previous_kind_mappings,
            } => {
                for (kind, prev_class_id) in previous_kind_mappings {
                    match prev_class_id {
                        Some(prev_id) => store.set_asset_kind_class(kind, prev_id)?,
                        None => store.remove_asset_kind_class(kind)?,
                    }
                }
                if created {
                    store.delete_allocation_class(after.id)?;
                    format!(
                        "Removida a criação da classe de alocação '{}' (id={}).",
                        after.code, after.id
                    )
                } else if let Some(prev) = before {
                    store.restore_allocation_class(&prev)?;
                    format!(
                        "Restaurado o cadastro anterior da classe de alocação '{}' (id={}).",
                        prev.code, prev.id
                    )
                } else {
                    return Err(AppError::internal(
                        "audit-missing-before",
                        "Registro de auditoria sem estado anterior para restauração.",
                    ));
                }
            }
            AuditEffect::EntryRecord { created_ids } => {
                for entry_id in &created_ids {
                    store.void_entry(*entry_id, &now_iso, ctx.actor.as_str(), reason_str)?;
                }
                let maps = load_domain_maps(store)?;
                reprocess_and_persist(store, &maps.accounts, &maps.assets)?;
                format!(
                    "Anulados {} lançamento(s) criado(s) ({:?}) e posições reprocessadas.",
                    created_ids.len(),
                    created_ids
                )
            }
            AuditEffect::EntryUpdate { before, .. } => {
                store.restore_entry(&before)?;
                let maps = load_domain_maps(store)?;
                reprocess_and_persist(store, &maps.accounts, &maps.assets)?;
                format!(
                    "Restaurado o estado anterior do lançamento #{} e posições reprocessadas.",
                    before.id
                )
            }
            AuditEffect::EntryVoid { before, .. } => {
                store.unvoid_entry(before.id)?;
                let maps = load_domain_maps(store)?;
                reprocess_and_persist(store, &maps.accounts, &maps.assets)?;
                format!(
                    "Reativado o lançamento #{} previamente anulado e posições reprocessadas.",
                    before.id
                )
            }
            AuditEffect::ValuationRecord {
                created,
                replaced_voided_id,
            } => {
                store.void_valuation(created.id, &now_iso)?;
                if let Some(prev_id) = replaced_voided_id {
                    store.unvoid_valuation(prev_id)?;
                    format!(
                        "Anulado o valor declarado #{} e restaurado o valor declarado anterior #{prev_id}.",
                        created.id
                    )
                } else {
                    format!("Anulado o valor declarado #{}.", created.id)
                }
            }
            AuditEffect::PriceRecord { before, after } => {
                if let Some(prev) = before {
                    store.restore_price(&prev)?;
                    format!(
                        "Restaurada a cotação anterior do ativo #{} em {} (origem '{}').",
                        prev.asset_id, prev.date, prev.source
                    )
                } else {
                    store.delete_price(after.asset_id, after.date)?;
                    format!(
                        "Removida a cotação manual do ativo #{} em {}.",
                        after.asset_id, after.date
                    )
                }
            }
            AuditEffect::PriceRefresh { as_of, .. } => {
                return Err(AppError::not_supported(
                    None::<&str>,
                    format!(
                        "A coleta em lote de dados de mercado em {as_of} não é desfeita via audit_undo."
                    ),
                    "Use `price_record` para sobrescrever manualmente uma cotação específica.",
                ));
            }
            AuditEffect::PriceHistoryImport {
                file_name,
                inserted,
                snapshots_from,
                snapshots_to,
                ..
            } => {
                let mut removed = 0_usize;
                let mut kept = 0_usize;
                for item in &inserted {
                    for date in &item.dates {
                        // A price replaced later by another source (e.g. a manual one) stays.
                        match store.get_price(item.asset_id, *date)? {
                            Some(price) if price.source == PRICE_HISTORY_SOURCE => {
                                store.delete_price(item.asset_id, *date)?;
                                removed += 1;
                            }
                            Some(_) => kept += 1,
                            None => {}
                        }
                    }
                }
                let days = match (snapshots_from, snapshots_to) {
                    (Some(from), Some(to)) if from <= to => {
                        let dates = calendar_days(from, to)?;
                        rebuild_snapshots(store, &dates, &now_iso)?.dates.len()
                    }
                    _ => 0,
                };
                let kept_note = if kept > 0 {
                    format!(
                        " {kept} cotação(ões) substituída(s) depois por outra origem foram mantidas."
                    )
                } else {
                    String::new()
                };
                format!(
                    "Removidas {removed} cotação(ões) importadas de '{file_name}' e refeitos {days} retrato(s) diário(s).{kept_note}"
                )
            }
            AuditEffect::DocumentRegister { document_id, .. } => {
                return Err(AppError::not_supported(
                    None::<&str>,
                    format!(
                        "O documento original #{document_id} é imutável e não pode ser apagado via audit_undo."
                    ),
                    "Documentos permanecem guardados como prova de origem; descarte ou reverta os lotes vinculados, se necessário.",
                ));
            }
            AuditEffect::ImportRun { batch_id, .. }
            | AuditEffect::ImportBatchCreate { batch_id, .. } => {
                let Some(mut batch) = store.get_import_batch(batch_id)? else {
                    return Err(AppError::not_found(
                        format!("Lote de importação {batch_id} não encontrado."),
                        Vec::new(),
                    ));
                };
                if batch.status == ImportBatchStatus::Committed {
                    return Err(AppError::conflict(
                        format!(
                            "O lote #{batch_id} já foi confirmado; desfaça primeiro a confirmação (`import_batch_commit`)."
                        ),
                        "Execute `audit_undo` sobre o registro de confirmação do lote.",
                    ));
                }
                batch.status = ImportBatchStatus::Discarded;
                store.update_import_batch(&batch)?;
                format!("Lote de importação #{batch_id} marcado como descartado.")
            }
            AuditEffect::ImportBatchAddEntries {
                batch_id,
                added_entry_ids,
                answered_entries,
                ..
            } => {
                let Some(batch) = store.get_import_batch(batch_id)? else {
                    return Err(AppError::not_found(
                        format!("Lote de importação {batch_id} não encontrado."),
                        Vec::new(),
                    ));
                };
                if !matches!(
                    batch.status,
                    ImportBatchStatus::Draft | ImportBatchStatus::Validated
                ) {
                    return Err(AppError::conflict(
                        format!(
                            "O lote #{batch_id} está em situação '{}' e não permite desfazer o acréscimo de lançamentos.",
                            batch.status.as_str()
                        ),
                        "Para reverter um lote confirmado, execute `audit_undo` sobre `import_batch_commit`.",
                    ));
                }
                let entries = store.list_import_entries(batch_id)?;
                for eid in &added_entry_ids {
                    if let Some(mut row) = entries.iter().find(|e| e.id == *eid).cloned() {
                        row.status = ImportEntryStatus::Excluded;
                        row.issues.clear();
                        store.update_import_entry(&row)?;
                    }
                }
                // Answers go back: each answered line gets the payload it had before.
                for answered in &answered_entries {
                    if let Some(mut row) =
                        entries.iter().find(|e| e.id == answered.entry_id).cloned()
                    {
                        row.payload = answered.previous_payload.clone();
                        store.update_import_entry(&row)?;
                    }
                }
                revalidate_and_persist_batch(store, batch_id, ctx.effective_as_of())?;
                format!(
                    "Excluídos {} lançamento(s) acrescentado(s) e desfeitas {} resposta(s) no lote #{batch_id}; lote revalidado.",
                    added_entry_ids.len(),
                    answered_entries.len()
                )
            }
            AuditEffect::ImportBatchCommit {
                batch_id,
                created_entry_ids,
                replaced_opening_entry_ids,
                previous_account_history_since,
                recorded_divergence,
                institution_map_changes,
                asset_change_map_changes,
                investment_map_changes,
                companion_batch_ids,
                ..
            } => {
                // A joint commit is undone as a whole: every batch of the group goes back.
                let group_ids: Vec<i64> = std::iter::once(batch_id)
                    .chain(companion_batch_ids.iter().copied())
                    .collect();
                let mut batches = Vec::with_capacity(group_ids.len());
                for &id in &group_ids {
                    let Some(batch) = store.get_import_batch(id)? else {
                        return Err(AppError::not_found(
                            format!("Lote de importação {id} não encontrado."),
                            Vec::new(),
                        ));
                    };
                    if batch.status != ImportBatchStatus::Committed {
                        return Err(AppError::conflict(
                            format!(
                                "O lote #{id} está em situação '{}' e não pode ser revertido.",
                                batch.status.as_str()
                            ),
                            "Apenas lotes em situação `committed` podem ser revertidos via `audit_undo`.",
                        ));
                    }
                    batches.push(batch);
                }
                for entry_id in &created_entry_ids {
                    store.void_entry(*entry_id, &now_iso, ctx.actor.as_str(), reason_str)?;
                }
                for opening_id in &replaced_opening_entry_ids {
                    store.unvoid_entry(*opening_id)?;
                }
                for (account_id, prev_since_str) in &previous_account_history_since {
                    let prev_date = match prev_since_str {
                        Some(raw) => Some(raw.parse::<Date>().map_err(|err| {
                            AppError::internal(
                                "audit-history-date-parse",
                                format!(
                                    "Data anterior inválida para history_complete_since: {err}"
                                ),
                            )
                        })?),
                        None => None,
                    };
                    store.update_account_history_complete_since(
                        *account_id,
                        prev_date,
                        &now_iso,
                    )?;
                }
                if recorded_divergence {
                    for &id in &group_ids {
                        remove_unresolved_divergence(store, id, &now_iso)?;
                    }
                }
                revert_institution_map_changes(store, &institution_map_changes, &now_iso)?;
                revert_asset_change_map_changes(store, &asset_change_map_changes, &now_iso)?;
                crate::pluggy::revert_investment_map_changes(
                    store,
                    &investment_map_changes,
                    &now_iso,
                )?;
                for mut batch in batches {
                    batch.status = ImportBatchStatus::Reverted;
                    batch.reverted_at = Some(now_iso.clone());
                    batch.validation.unresolved_divergence = false;
                    store.update_import_batch(&batch)?;
                }

                let maps = load_domain_maps(store)?;
                reprocess_and_persist(store, &maps.accounts, &maps.assets)?;
                let batch_list = group_ids
                    .iter()
                    .map(|id| format!("#{id}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let label = if group_ids.len() > 1 {
                    format!("os lotes {batch_list}")
                } else {
                    format!("o lote {batch_list}")
                };
                format!(
                    "Revertido {label} para `reverted`: anulados {} lançamento(s), reativada(s) {} posição(ões) inicial(is) e derivados reprocessados.",
                    created_entry_ids.len(),
                    replaced_opening_entry_ids.len()
                )
            }
            AuditEffect::ImportBatchDiscard {
                batch_id,
                previous_status,
                resolved_alert,
            } => {
                let Some(mut batch) = store.get_import_batch(batch_id)? else {
                    return Err(AppError::not_found(
                        format!("Lote de importação {batch_id} não encontrado."),
                        Vec::new(),
                    ));
                };
                if batch.status != ImportBatchStatus::Discarded {
                    return Err(AppError::conflict(
                        format!(
                            "O lote #{batch_id} está em situação '{}' e não pode restaurar descarte.",
                            batch.status.as_str()
                        ),
                        "Apenas lotes descartados podem voltar à situação anterior.",
                    ));
                }
                batch.status = previous_status;
                store.update_import_batch(&batch)?;
                let mut summary = format!(
                    "Restaurado o lote #{batch_id} da situação `discarded` para `{}`.",
                    previous_status.as_str()
                );
                if let Some(before) = resolved_alert
                    && restore_resolved_alert(store, &before)?
                {
                    summary.push_str(&format!(
                        " O alerta #{} de conferência do lote voltou a ficar aberto.",
                        before.id
                    ));
                }
                summary
            }
            AuditEffect::PolicySet {
                archived_policy_id,
                after,
            } => {
                store.delete_allocation_policy(after.id)?;
                if let Some(prev_id) = archived_policy_id {
                    store.set_allocation_policy_status(prev_id, AllocationPolicyStatus::Active)?;
                    format!(
                        "Removida a política v{} (id={}) e reativada a versão anterior (id={prev_id}).",
                        after.version, after.id
                    )
                } else {
                    format!("Removida a política v{} (id={}).", after.version, after.id)
                }
            }
            AuditEffect::CashflowRecord {
                created,
                before,
                after,
            } => {
                if created {
                    store.delete_cashflow_month(&after.month)?;
                    format!(
                        "Removido o registro de fluxo de caixa do mês '{}'.",
                        after.month
                    )
                } else if let Some(prev) = before {
                    store.restore_cashflow_month(&prev)?;
                    format!(
                        "Restaurado o registro anterior de fluxo de caixa do mês '{}'.",
                        prev.month
                    )
                } else {
                    return Err(AppError::internal(
                        "audit-missing-before",
                        "Registro de auditoria de fluxo de caixa sem estado anterior para restauração.",
                    ));
                }
            }
            AuditEffect::DecisionRecord { created } => {
                store.delete_decision(created.id)?;
                format!(
                    "Removida a decisão #{} ('{}') do diário.",
                    created.id, created.title
                )
            }
            AuditEffect::ReportCreate {
                created,
                resolved_alert,
                notification_id,
            } => {
                if let Some(id) = notification_id {
                    skip_pending_notification(store, id)?;
                }
                store.delete_report(created.id)?;
                let mut summary = format!(
                    "Removido o relatório #{} ('{}').",
                    created.id, created.title
                );
                if let Some(before) = resolved_alert
                    && restore_resolved_alert(store, &before)?
                {
                    summary.push_str(&format!(
                        " O alerta #{} de fechamento voltou a ficar aberto.",
                        before.id
                    ));
                }
                summary
            }
            AuditEffect::AlertAck { before, after } => {
                let Some(current) = store.get_alert(after.id)? else {
                    return Err(AppError::not_found(
                        format!("Alerta {} não encontrado.", after.id),
                        Vec::new(),
                    ));
                };
                if current.status != after.status {
                    return Err(AppError::conflict(
                        format!(
                            "O alerta #{} mudou de situação depois desta ação (agora está '{}').",
                            current.id,
                            current.status.as_str()
                        ),
                        "Use `alert_ack` para marcar o alerta de novo, se for o caso.",
                    ));
                }
                let mut restored = current;
                restored.status = before.status;
                restored.seen_at = before.seen_at.clone();
                restored.dismissed_at = before.dismissed_at.clone();
                restored.updated_at = ctx.clock.now_utc_iso();
                store.update_alert(&restored)?;
                format!(
                    "O alerta #{} voltou à situação '{}'.",
                    restored.id,
                    restored.status.as_str()
                )
            }
            AuditEffect::AlertReconcile { routine, .. } => {
                return Err(AppError::not_supported(
                    None::<&str>,
                    format!(
                        "Os alertas gravados pela rotina '{routine}' não são desfeitos via audit_undo: a próxima execução avalia as condições de novo."
                    ),
                    "Use `alert_ack` para marcar como visto ou dispensar um alerta.",
                ));
            }
            AuditEffect::RoutineRun { routine, .. } => {
                return Err(AppError::not_supported(
                    None::<&str>,
                    format!("A execução da rotina '{routine}' não é desfeita via audit_undo."),
                    "As escritas da rotina têm entradas próprias na auditoria; desfaça cada uma, quando couber.",
                ));
            }
            AuditEffect::StressScenarioUpsert {
                created,
                before,
                after,
            } => {
                if created {
                    store.delete_stress_scenario(after.id)?;
                    format!(
                        "Removido o cenário de estresse '{}' (id={}).",
                        after.name, after.id
                    )
                } else if let Some(prev) = before {
                    store.update_stress_scenario(&prev)?;
                    format!(
                        "Restaurado o cenário de estresse anterior '{}' (id={}).",
                        prev.name, prev.id
                    )
                } else {
                    return Err(AppError::internal(
                        "audit-missing-before",
                        "Registro de auditoria de cenário de estresse sem estado anterior.",
                    ));
                }
            }
            AuditEffect::GoalUpsert {
                created,
                before,
                after,
            } => {
                if created {
                    store.delete_goal(after.id)?;
                    format!("Removida a meta '{}' (id={}).", after.name, after.id)
                } else if let Some(prev) = before {
                    store.update_goal(&prev)?;
                    format!(
                        "Restaurada a meta anterior '{}' (id={}).",
                        prev.name, prev.id
                    )
                } else {
                    return Err(AppError::internal(
                        "audit-missing-before",
                        "Registro de auditoria de meta sem estado anterior.",
                    ));
                }
            }
            AuditEffect::TaxPaymentRecord { payment } => {
                let Some(current) = store.get_tax_payment(payment.id)? else {
                    return Err(AppError::not_found(
                        format!("Pagamento de DARF {} não encontrado.", payment.id),
                        Vec::new(),
                    ));
                };
                if current.voided_at.is_some() {
                    return Err(AppError::conflict(
                        format!("O pagamento de DARF #{} já foi anulado.", current.id),
                        "Nada a desfazer.",
                    ));
                }
                store.void_tax_payment(current.id, &now_iso, reason_str)?;
                reconcile_darf_alerts(store, ctx.clock.today_sao_paulo(), &now_iso)?;
                format!(
                    "Anulado o pagamento de DARF #{} (período {}, código {}).",
                    current.id, current.period, current.revenue_code
                )
            }
            AuditEffect::TaxCarryforwardSet { created, replaced } => {
                let Some(current) = store.get_tax_carryforward(created.id)? else {
                    return Err(AppError::not_found(
                        format!("Saldo de prejuízo {} não encontrado.", created.id),
                        Vec::new(),
                    ));
                };
                if current.voided_at.is_some() {
                    return Err(AppError::conflict(
                        format!(
                            "O saldo de prejuízo #{} já foi substituído por outro.",
                            current.id
                        ),
                        "Desfaça primeiro o registro mais recente da mesma categoria.",
                    ));
                }
                store.void_tax_carryforward(current.id, &now_iso)?;
                if let Some(previous) = &replaced {
                    store.unvoid_tax_carryforward(previous.id)?;
                }
                refresh_tax_assessments(store)?;
                reconcile_darf_alerts(store, ctx.clock.today_sao_paulo(), &now_iso)?;
                match replaced {
                    Some(previous) => format!(
                        "Anulado o saldo de prejuízo #{} de `{}` e restaurado o anterior (#{}).",
                        current.id,
                        current.category.as_str(),
                        previous.id
                    ),
                    None => format!(
                        "Anulado o saldo de prejuízo #{} de `{}`.",
                        current.id,
                        current.category.as_str()
                    ),
                }
            }
            AuditEffect::ScenarioCreate { scenario } => {
                let Some(mut current) = store.get_scenario(scenario.id)? else {
                    return Err(AppError::not_found(
                        format!("Cenário {} não encontrado.", scenario.id),
                        Vec::new(),
                    ));
                };
                if current.discarded_at.is_some() {
                    return Err(AppError::conflict(
                        format!("O cenário #{} já foi descartado.", current.id),
                        "Nada a desfazer: o cenário não está mais em uso.",
                    ));
                }
                current.discarded_at = Some(now_iso.clone());
                current.discard_reason = Some(reason_str.to_string());
                store.update_scenario(&current)?;
                if !ctx.options.dry_run {
                    ctx.scenarios.close(&current.storage);
                }
                format!(
                    "Descartado o cenário #{} ('{}'). A cópia fica guardada por 30 dias.",
                    current.id, current.name
                )
            }
            AuditEffect::ScenarioDiscard { before, .. } => {
                let Some(mut current) = store.get_scenario(before.id)? else {
                    return Err(AppError::not_found(
                        format!("Cenário {} não encontrado.", before.id),
                        Vec::new(),
                    ));
                };
                if !ctx.scenarios.exists(&current.storage) {
                    return Err(AppError::conflict(
                        format!(
                            "A cópia do cenário #{} já foi apagada: passaram-se mais de 30 dias do descarte.",
                            current.id
                        ),
                        "Crie outro cenário com `scenario_create`.",
                    ));
                }
                let open = store.list_scenarios(false)?.len();
                if current.discarded_at.is_some() && open >= MAX_OPEN_SCENARIOS {
                    return Err(AppError::limit_exceeded(
                        "scenario",
                        format!("Já há {open} cenários abertos, o máximo."),
                        "Descarte um cenário com `scenario_discard` antes de reabrir este.",
                    ));
                }
                current.discarded_at = None;
                current.discard_reason = None;
                store.update_scenario(&current)?;
                format!("Reaberto o cenário #{} ('{}').", current.id, current.name)
            }
            AuditEffect::CryptoSetting { .. }
            | AuditEffect::CryptoAgentDecision { .. }
            | AuditEffect::CryptoRunStarted { .. }
            | AuditEffect::CryptoFact { .. } => {
                return Err(AppError::not_supported(
                    None::<&str>,
                    "A estratégia de criptoativos foi removida da plataforma; esta operação não pode ser desfeita.",
                    "O registro continua na trilha de auditoria apenas como histórico.",
                ));
            }
            AuditEffect::PluggyInvestmentLink { changes } => {
                let reverted =
                    crate::pluggy::revert_investment_map_changes(store, &changes, &now_iso)?;
                format!(
                    "Desfeitas {reverted} de {} ligações de investimentos do Open Finance; uma ligação trocada depois fica como está.",
                    changes.len()
                )
            }
            AuditEffect::RestorePointCreate { name } => {
                return Err(AppError::not_supported(
                    None::<&str>,
                    format!(
                        "O ponto de restauração '{name}' é um snapshot do banco e não pode ser desfeito via audit_undo."
                    ),
                    "Gerencie pontos de restauração pela linha de comando (`pfip restore-point`).",
                ));
            }
            AuditEffect::Undo { .. } => {
                return Err(AppError::not_supported(
                    None::<&str>,
                    "Não é permitido desfazer diretamente um registro de `audit_undo`.",
                    "Execute uma nova operação explícita se precisar reaplicar a alteração.",
                ));
            }
        };

        let effect = AuditEffect::Undo {
            undone_audit_id: target.id,
            summary: restored_summary.clone(),
        };
        Ok(WriteOutcome::new(
            AuditUndoOutput {
                undone_audit_id: target.id,
                restored_summary,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        )
        .with_undoes_id(target.id))
    }
}

/// Marks a still-pending notification as skipped (undo of the write that queued it).
fn skip_pending_notification(store: &mut dyn StoreWrite, id: i64) -> Result<(), AppError> {
    let pending = store
        .list_notifications(Some(NotificationStatus::Pending))?
        .into_iter()
        .find(|n| n.id == id);
    if let Some(mut notification) = pending {
        notification.status = NotificationStatus::Skipped;
        store.update_notification(&notification)?;
    }
    Ok(())
}

/// Brings back an alert resolved by a write being undone, unless the alert changed since or
/// another live alert took its key. Returns whether it was restored.
fn restore_resolved_alert(
    store: &mut dyn StoreWrite,
    before: &AlertRecord,
) -> Result<bool, AppError> {
    let Some(current) = store.get_alert(before.id)? else {
        return Ok(false);
    };
    if current.status != AlertStatus::Resolved {
        return Ok(false);
    }
    let key_taken = !store
        .list_alerts(&AlertFilter {
            statuses: LIVE_STATUSES.to_vec(),
            group_key: Some(before.group_key.clone()),
            ..AlertFilter::default()
        })?
        .is_empty();
    if key_taken {
        return Ok(false);
    }
    let mut restored = current;
    restored.status = before.status;
    restored.resolved_at = None;
    restored.updated_at = before.updated_at.clone();
    store.update_alert(&restored)?;
    Ok(true)
}

// ============================================================================
// 21. restore_point_create
// ============================================================================

/// Entrada para criar um ponto de restauração nomeado do banco de dados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RestorePointCreateInput {
    /// Nome único do ponto de restauração (apenas letras, dígitos, `-` e `_`).
    pub name: String,
    /// Quando verdadeiro, valida o nome e simula a criação sem gravar snapshot em disco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da criação de um ponto de restauração.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RestorePointCreateOutput {
    /// Metadados do ponto de restauração criado (ou simulado em `dry_run`).
    pub restore_point: RestorePointInfo,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct RestorePointCreate;

impl Capability for RestorePointCreate {
    const NAME: &'static str = "restore_point_create";
    const TITLE: &'static str = "Criar ponto de restauração";
    const DESCRIPTION: &'static str = "Cria um ponto de restauração nomeado do banco antes de alterações amplas. Restaurar um ponto de restauração é uma operação exclusiva da linha de comando (`pfip restore-point restore`). Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const SCENARIO: bool = false;
    const HTTP: bool = false;

    type Input = RestorePointCreateInput;
    type Output = RestorePointCreateOutput;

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
        let name = validate_restore_point_name(&input.name)?;
        let now_iso = ctx.clock.now_utc_iso();

        let restore_point = if ctx.options.dry_run {
            if store
                .list_restore_points()?
                .iter()
                .any(|rp| rp.name == name)
            {
                return Err(AppError::duplicate(
                    "name",
                    format!("Já existe um ponto de restauração chamado '{name}'."),
                    "Escolha um nome único para o ponto de restauração.",
                ));
            }
            RestorePointInfo {
                name: name.clone(),
                created_at: now_iso,
                size_bytes: None,
            }
        } else {
            store.create_restore_point(&name, &now_iso)?
        };

        let effect = AuditEffect::RestorePointCreate { name: name.clone() };
        Ok(WriteOutcome::new(
            RestorePointCreateOutput {
                restore_point,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        )
        .with_restore_point(name))
    }
}

// ============================================================================
// 22. restore_point_list
// ============================================================================

/// Entrada vazia para listar pontos de restauração existentes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RestorePointListInput {}

/// Lista de pontos de restauração disponíveis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RestorePointListOutput {
    /// Pontos de restauração disponíveis com nome, data de criação e tamanho em bytes.
    pub items: Vec<RestorePointInfo>,
}

pub struct RestorePointList;

impl Capability for RestorePointList {
    const NAME: &'static str = "restore_point_list";
    const TITLE: &'static str = "Listar pontos de restauração";
    const DESCRIPTION: &'static str = "Lista todos os pontos de restauração disponíveis com nome, instante UTC de criação e tamanho em bytes. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const SCENARIO: bool = false;

    type Input = RestorePointListInput;
    type Output = RestorePointListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        _input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let items = store.list_restore_points()?;
        Ok(RestorePointListOutput { items })
    }
}
