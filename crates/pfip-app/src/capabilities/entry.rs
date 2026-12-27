use std::collections::BTreeSet;

use jiff::civil::Date;
use pfip_domain::{
    EntryType, LedgerEntry, NewLedgerEntry, canonical_decimal, compute_fingerprint,
    reprocess_ledger, validate_entry,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::audit::AuditEffect;
use crate::capabilities::common::{
    PageInfo, PositionEffect, compute_position_effects, load_domain_maps, paginate_fetched,
    parse_page_params, reprocess_and_persist,
};
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    EntryFilter, InsertLedgerEntry, StoreRead, StoreWrite, UpdateLedgerEntryFields,
};

// ============================================================================
// 11. entry_list
// ============================================================================

/// Filtros e paginação para listar lançamentos.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryListInput {
    /// Filtra por identificador da conta.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Filtra por identificador do ativo.
    #[serde(default)]
    pub asset_id: Option<i64>,
    /// Filtra pelo tipo de lançamento (`buy`, `sell`, `dividend`, etc.).
    #[serde(default, rename = "type")]
    pub entry_type: Option<EntryType>,
    /// Data inicial inclusiva (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Data final inclusiva (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Quando verdadeiro, inclui lançamentos anulados (padrão `false`).
    #[serde(default)]
    pub include_voided: bool,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Lista paginada de lançamentos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryListOutput {
    /// Lançamentos retornados na página atual em ordem cronológica determinística.
    pub items: Vec<LedgerEntry>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct EntryList;

impl Capability for EntryList {
    const NAME: &'static str = "entry_list";
    const TITLE: &'static str = "Listar lançamentos";
    const DESCRIPTION: &'static str = "Lista lançamentos registrados com filtros opcionais por conta, ativo, tipo, período e inclusão de anulados, com paginação. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = EntryListInput;
    type Output = EntryListOutput;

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
        let fetched = store.list_entries(&EntryFilter {
            account_id: input.account_id,
            asset_id: input.asset_id,
            entry_type: input.entry_type,
            from: input.from,
            to: input.to,
            include_voided: input.include_voided,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);
        Ok(EntryListOutput { items, page })
    }
}

// ============================================================================
// 12. entry_record
// ============================================================================

/// Lote atômico de um ou mais lançamentos a registrar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryRecordInput {
    /// Lista não vazia de lançamentos a gravar numa única transação atômica.
    pub entries: Vec<NewLedgerEntry>,
    /// Quando verdadeiro, valida e calcula efeitos nas posições sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado do registro de lançamentos e seus efeitos sobre posições e preços médios.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryRecordOutput {
    /// Identificadores criados, na mesma ordem da lista de entrada.
    pub created_ids: Vec<i64>,
    /// Efeito antes/depois em quantidade e preço médio de cada posição afetada.
    pub position_effects: Vec<PositionEffect>,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct EntryRecord;

impl Capability for EntryRecord {
    const NAME: &'static str = "entry_record";
    const TITLE: &'static str = "Registrar lançamentos";
    const DESCRIPTION: &'static str = "Registra um ou mais lançamentos numa única transação atômica: se qualquer item falhar na validação ou deixar posição negativa, nenhum é gravado. Recalcula posições, custos e lotes e devolve os efeitos antes/depois. Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const HTTP: bool = false;

    type Input = EntryRecordInput;
    type Output = EntryRecordOutput;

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
        if input.entries.is_empty() {
            return Err(AppError::validation(
                "entries",
                "A lista de lançamentos não pode estar vazia.",
                "Informe ao menos um lançamento em `entries`.",
            ));
        }

        let as_of = ctx.effective_as_of();
        let now_iso = ctx.clock.now_utc_iso();
        let maps = load_domain_maps(store)?;
        let accounts = maps.accounts;
        let assets = maps.assets;

        let existing_entries = store.list_all_active_entries()?;
        let before_state = reprocess_ledger(&existing_entries, &accounts, &assets, None)?;

        let mut created_ids = Vec::with_capacity(input.entries.len());
        let mut affected_keys: BTreeSet<(i64, i64)> = BTreeSet::new();
        let batch_len = input.entries.len();

        for (idx, entry) in input.entries.into_iter().enumerate() {
            let Some(account) = accounts.get(&entry.account_id) else {
                return Err(AppError::not_found(
                    format!(
                        "Conta {} (item #{}) não encontrada.",
                        entry.account_id,
                        idx + 1
                    ),
                    Vec::new(),
                ));
            };
            let asset = match entry.asset_id {
                Some(aid) => match assets.get(&aid) {
                    Some(found) => Some(found),
                    None => {
                        return Err(AppError::not_found(
                            format!("Ativo {aid} (item #{}) não encontrado.", idx + 1),
                            Vec::new(),
                        ));
                    }
                },
                None => None,
            };
            if let Some(cp_id) = entry.counterpart_account_id
                && !accounts.contains_key(&cp_id)
            {
                return Err(AppError::not_found(
                    format!(
                        "Conta de contraparte {cp_id} (item #{}) não encontrada.",
                        idx + 1
                    ),
                    Vec::new(),
                ));
            }

            if let Err(domain_err) = validate_entry(&entry, account, asset, as_of) {
                let mut err: AppError = domain_err.into();
                if batch_len > 1 {
                    err.message = format!("Lançamento #{}: {}", idx + 1, err.message);
                }
                return Err(err);
            }

            if let Some(aid) = entry.asset_id {
                affected_keys.insert((entry.account_id, aid));
            }

            let sequence = store.next_entry_sequence(entry.account_id, entry.date)?;
            let fingerprint = compute_fingerprint(&entry);
            let inserted = store.insert_entry(&InsertLedgerEntry {
                entry,
                sequence,
                fingerprint,
                created_by: ctx.actor.as_str().to_string(),
                created_at: now_iso.clone(),
            })?;
            created_ids.push(inserted.id);
        }

        // Full deterministic reprocessing inside the same transaction.
        // Any negative position or invariant error returns Err and rolls back the entire batch.
        let after_state = reprocess_and_persist(store, &accounts, &assets)?;
        let position_effects =
            compute_position_effects(&before_state, &after_state, &accounts, &affected_keys);

        let effect = AuditEffect::EntryRecord {
            created_ids: created_ids.clone(),
        };
        Ok(WriteOutcome::new(
            EntryRecordOutput {
                created_ids,
                position_effects,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 13. entry_update
// ============================================================================

/// Campos editáveis de um lançamento existente (somente os campos informados são alterados).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryUpdateInput {
    /// Identificador do lançamento a corrigir.
    pub id: i64,
    /// Nova data civil (`AAAA-MM-DD`), opcional.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub date: Option<Date>,
    /// Nova data de liquidação (`AAAA-MM-DD`), opcional.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub settlement_date: Option<Date>,
    /// Nova quantidade em texto decimal exato, opcional.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub quantity: Option<Decimal>,
    /// Novo preço unitário em texto decimal exato, opcional.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub unit_price: Option<Decimal>,
    /// Novo valor bruto em texto decimal exato, opcional.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub gross_amount: Option<Decimal>,
    /// Novas taxas/corretagem em texto decimal exato, opcional.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub fees: Option<Decimal>,
    /// Novo imposto retido na fonte em texto decimal exato, opcional.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub tax_withheld: Option<Decimal>,
    /// Novo valor líquido em texto decimal exato, opcional.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub net_amount: Option<Decimal>,
    /// Nova taxa de câmbio PTAX em texto decimal exato, opcional.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub fx_rate: Option<Decimal>,
    /// Nova observação textual, opcional.
    #[serde(default)]
    pub notes: Option<String>,
    /// Quando verdadeiro, valida e simula os efeitos sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da correção de um lançamento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryUpdateOutput {
    /// Lançamento após a correção.
    pub entry: LedgerEntry,
    /// Efeito antes/depois nas posições e preços médios após reprocessamento.
    pub position_effects: Vec<PositionEffect>,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct EntryUpdate;

impl Capability for EntryUpdate {
    const NAME: &'static str = "entry_update";
    const TITLE: &'static str = "Corrigir lançamento";
    const DESCRIPTION: &'static str = "Corrige campos editáveis de um lançamento ativo, revalida as regras de domínio e reprocessa posições, custos e lotes. O estado anterior fica preservado na trilha de auditoria. Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const HTTP: bool = false;

    type Input = EntryUpdateInput;
    type Output = EntryUpdateOutput;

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
        let Some(existing) = store.get_entry(input.id)? else {
            return Err(AppError::not_found(
                format!("Lançamento {} não encontrado.", input.id),
                Vec::new(),
            ));
        };
        if existing.is_voided() {
            return Err(AppError::conflict(
                format!(
                    "O lançamento {} já foi anulado e não pode ser editado.",
                    input.id
                ),
                "Desfaça a anulação via `audit_undo` ou registre um novo lançamento.",
            ));
        }

        let maps = load_domain_maps(store)?;
        let accounts = maps.accounts;
        let assets = maps.assets;
        let Some(account) = accounts.get(&existing.account_id) else {
            return Err(AppError::not_found(
                format!("Conta {} não encontrada.", existing.account_id),
                Vec::new(),
            ));
        };
        let asset = existing.asset_id.and_then(|aid| assets.get(&aid));

        let merged = NewLedgerEntry {
            account_id: existing.account_id,
            date: input.date.unwrap_or(existing.date),
            settlement_date: input.settlement_date.or(existing.settlement_date),
            entry_type: existing.entry_type,
            asset_id: existing.asset_id,
            quantity: input.quantity.or(existing.quantity),
            unit_price: input.unit_price.or(existing.unit_price),
            gross_amount: input.gross_amount.or(existing.gross_amount),
            fees: input.fees.or(existing.fees),
            tax_withheld: input.tax_withheld.or(existing.tax_withheld),
            net_amount: input.net_amount.unwrap_or(existing.net_amount),
            currency: existing.currency.clone(),
            fx_rate: input.fx_rate.or(existing.fx_rate),
            counterpart_account_id: existing.counterpart_account_id,
            related_entry_id: existing.related_entry_id,
            external_id: existing.external_id.clone(),
            source: existing.source,
            notes: input.notes.or_else(|| existing.notes.clone()),
        };

        validate_entry(&merged, account, asset, ctx.effective_as_of())?;

        let existing_entries = store.list_all_active_entries()?;
        let before_state = reprocess_ledger(&existing_entries, &accounts, &assets, None)?;

        let fingerprint = compute_fingerprint(&merged);
        let updated = store.update_entry(&UpdateLedgerEntryFields {
            id: existing.id,
            date: merged.date,
            settlement_date: merged.settlement_date,
            quantity: merged.quantity,
            unit_price: merged.unit_price,
            gross_amount: merged.gross_amount,
            fees: merged.fees,
            tax_withheld: merged.tax_withheld,
            net_amount: merged.net_amount,
            fx_rate: merged.fx_rate,
            notes: merged.notes,
            fingerprint,
        })?;

        let after_state = reprocess_and_persist(store, &accounts, &assets)?;
        let mut affected_keys = BTreeSet::new();
        if let Some(aid) = updated.asset_id {
            affected_keys.insert((updated.account_id, aid));
        }
        let position_effects =
            compute_position_effects(&before_state, &after_state, &accounts, &affected_keys);

        let effect = AuditEffect::EntryUpdate {
            before: existing,
            after: updated.clone(),
        };
        Ok(WriteOutcome::new(
            EntryUpdateOutput {
                entry: updated,
                position_effects,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 14. entry_void
// ============================================================================

/// Entrada para anulação (sem exclusão física) de um lançamento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryVoidInput {
    /// Identificador do lançamento a anular.
    pub id: i64,
    /// Confirmação explícita obrigatória para executar esta operação sensível.
    #[serde(default)]
    pub confirm: bool,
    /// Motivo obrigatório da anulação, gravado no lançamento e na trilha de auditoria.
    #[serde(default)]
    pub reason: Option<String>,
    /// Quando verdadeiro, simula o efeito da anulação sem persistir.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da anulação de um lançamento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EntryVoidOutput {
    /// Lançamento marcado como anulado (`voided_at`, `voided_by`, `void_reason`).
    pub entry: LedgerEntry,
    /// Efeito antes/depois nas posições e preços médios após reprocessamento.
    pub position_effects: Vec<PositionEffect>,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct EntryVoid;

impl Capability for EntryVoid {
    const NAME: &'static str = "entry_void";
    const TITLE: &'static str = "Anular lançamento";
    const DESCRIPTION: &'static str = "Anula logicamente um lançamento (nunca apaga do banco) e reprocessa posições, custos e lotes. Escrita sensível: exige `confirm: true` e `reason` não vazio; sem confirmação devolve `confirmation_required` com a prévia do efeito.";
    const LEVEL: Level = Level::Sensitive;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const HTTP: bool = false;

    type Input = EntryVoidInput;
    type Output = EntryVoidOutput;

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
        let Some(entry) = store.get_entry(input.id)? else {
            return Err(AppError::not_found(
                format!("Lançamento {} não encontrado.", input.id),
                Vec::new(),
            ));
        };
        if entry.is_voided() {
            return Err(AppError::conflict(
                format!("O lançamento {} já foi anulado.", input.id),
                "Nenhuma anulação adicional é necessária.",
            ));
        }
        let account_name = store
            .get_account(entry.account_id)?
            .map(|a| a.name)
            .unwrap_or_else(|| format!("conta #{}", entry.account_id));
        let asset_label = match entry.asset_id {
            Some(aid) => store
                .get_asset(aid)?
                .map(|a| a.symbol.unwrap_or(a.name))
                .unwrap_or_else(|| format!("ativo #{aid}")),
            None => "sem ativo".to_string(),
        };
        Ok(format!(
            "Confirmação necessária para anular o lançamento #{} ({} de {} em {}, conta '{}', valor líquido {} {}) e reprocessar posições e custos.",
            entry.id,
            entry.entry_type.as_str(),
            asset_label,
            entry.date,
            account_name,
            canonical_decimal(entry.net_amount),
            entry.currency
        ))
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let Some(existing) = store.get_entry(input.id)? else {
            return Err(AppError::not_found(
                format!("Lançamento {} não encontrado.", input.id),
                Vec::new(),
            ));
        };
        if existing.is_voided() {
            return Err(AppError::conflict(
                format!("O lançamento {} já foi anulado.", input.id),
                "Nenhuma anulação adicional é necessária.",
            ));
        }

        let maps = load_domain_maps(store)?;
        let accounts = maps.accounts;
        let assets = maps.assets;
        let existing_entries = store.list_all_active_entries()?;
        let before_state = reprocess_ledger(&existing_entries, &accounts, &assets, None)?;

        let reason = input
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .unwrap_or("[simulação]");
        let now_iso = ctx.clock.now_utc_iso();
        let voided = store.void_entry(existing.id, &now_iso, ctx.actor.as_str(), reason)?;

        let after_state = reprocess_and_persist(store, &accounts, &assets)?;
        let mut affected_keys = BTreeSet::new();
        if let Some(aid) = voided.asset_id {
            affected_keys.insert((voided.account_id, aid));
        }
        let position_effects =
            compute_position_effects(&before_state, &after_state, &accounts, &affected_keys);

        let effect = AuditEffect::EntryVoid {
            before: existing,
            after: voided.clone(),
        };
        Ok(WriteOutcome::new(
            EntryVoidOutput {
                entry: voided,
                position_effects,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}
