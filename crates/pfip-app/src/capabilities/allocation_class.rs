use std::collections::BTreeMap;

use pfip_domain::{AllocationClass, AssetKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::audit::AuditEffect;
use crate::capabilities::common::validate_non_empty;
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{StoreRead, StoreWrite, UpsertAllocationClass};

fn validate_class_code(raw: &str) -> Result<String, AppError> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty()
        || normalized.len() > 64
        || !normalized
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        || !normalized
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase())
    {
        return Err(AppError::validation(
            "code",
            format!("Código inválido para classe de alocação: '{raw}'."),
            "Use letras minúsculas ASCII, dígitos ou `_`, começando por letra (ex.: `renda_fixa`, `acoes_br`).",
        ));
    }
    Ok(normalized)
}

// ============================================================================
// 24. allocation_class_list
// ============================================================================

/// Filtros para listar classes de alocação e seus tipos de ativo padrão.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationClassListInput {
    /// Quando verdadeiro, inclui classes arquivadas (padrão `false`).
    #[serde(default)]
    pub include_archived: bool,
}

/// Classe de alocação acompanhada dos tipos de ativo vinculados por padrão.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationClassItem {
    /// Identificador único da classe de alocação.
    pub id: i64,
    /// Código único em `snake_case` (ex.: `renda_fixa`, `acoes_br`).
    pub code: String,
    /// Nome legível da classe em português.
    pub name: String,
    /// Ordem de exibição crescente.
    pub sort_order: i64,
    /// Indica se a classe está arquivada.
    pub archived: bool,
    /// Tipos de ativo (`asset_kind`) vinculados como padrão a esta classe.
    pub default_asset_kinds: Vec<AssetKind>,
}

/// Lista de classes de alocação cadastradas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationClassListOutput {
    /// Classes de alocação em ordem de exibição (`sort_order`, `id`).
    pub items: Vec<AllocationClassItem>,
}

pub struct AllocationClassList;

impl Capability for AllocationClassList {
    const NAME: &'static str = "allocation_class_list";
    const TITLE: &'static str = "Listar classes de alocação";
    const DESCRIPTION: &'static str = "Lista as classes de alocação cadastradas (ativas e, opcionalmente, arquivadas) junto com os tipos de ativo (`asset_kind`) vinculados como padrão a cada classe. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 1;
    const HTTP: bool = true;

    type Input = AllocationClassListInput;
    type Output = AllocationClassListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let mut classes = store.list_allocation_classes(input.include_archived)?;
        classes.sort_by_key(|c| (c.sort_order, c.id));

        let mut kinds_by_class: BTreeMap<i64, Vec<AssetKind>> = BTreeMap::new();
        for mapping in store.list_asset_kind_classes()? {
            kinds_by_class
                .entry(mapping.allocation_class_id)
                .or_default()
                .push(mapping.asset_kind);
        }
        for kinds in kinds_by_class.values_mut() {
            kinds.sort();
        }

        let items = classes
            .into_iter()
            .map(|c| AllocationClassItem {
                default_asset_kinds: kinds_by_class.remove(&c.id).unwrap_or_default(),
                id: c.id,
                code: c.code,
                name: c.name,
                sort_order: c.sort_order,
                archived: c.archived,
            })
            .collect();

        Ok(AllocationClassListOutput { items })
    }
}

// ============================================================================
// 25. allocation_class_upsert
// ============================================================================

/// Dados para criar ou atualizar uma classe de alocação e seus tipos padrão.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationClassUpsertInput {
    /// Identificador existente para atualização; omita para criar (ou atualizar por `code`).
    #[serde(default)]
    pub id: Option<i64>,
    /// Código único em `snake_case` (ex.: `renda_fixa_ipca`).
    pub code: String,
    /// Nome legível da classe em português.
    pub name: String,
    /// Ordem de exibição crescente (padrão: próxima posição ou mantém a atual ao atualizar).
    #[serde(default)]
    pub sort_order: Option<i64>,
    /// Marca a classe como arquivada (padrão `false` na criação; mantém atual na atualização).
    #[serde(default)]
    pub archived: Option<bool>,
    /// Lista opcional de `asset_kind` a vincular como padrão desta classe em `asset_kind_class`.
    #[serde(default)]
    pub default_asset_kinds: Option<Vec<AssetKind>>,
    /// Quando verdadeiro, valida e simula o efeito sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da criação ou atualização de uma classe de alocação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationClassUpsertOutput {
    /// Classe de alocação criada ou atualizada.
    pub allocation_class: AllocationClass,
    /// Tipos de ativo atualmente vinculados como padrão a esta classe.
    pub default_asset_kinds: Vec<AssetKind>,
    /// Verdadeiro quando uma nova classe foi criada; falso quando atualizada.
    pub created: bool,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct AllocationClassUpsert;

impl Capability for AllocationClassUpsert {
    const NAME: &'static str = "allocation_class_upsert";
    const TITLE: &'static str = "Criar ou atualizar classe de alocação";
    const DESCRIPTION: &'static str = "Cria uma nova classe de alocação ou atualiza uma existente (por `id` ou `code`), permitindo também vincular tipos de ativo padrão (`default_asset_kinds`). Suporta `dry_run`, `idempotency_key` e desfazer via `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 1;
    const HTTP: bool = false;

    type Input = AllocationClassUpsertInput;
    type Output = AllocationClassUpsertOutput;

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
        let code = validate_class_code(&input.code)?;
        let name = validate_non_empty("name", &input.name)?;

        let existing = match input.id {
            Some(id) => match store.get_allocation_class(id)? {
                Some(found) => Some(found),
                None => {
                    let suggestions = store
                        .list_allocation_classes(true)?
                        .into_iter()
                        .map(|c| format!("{} (id={})", c.code, c.id))
                        .take(5)
                        .collect();
                    return Err(AppError::not_found(
                        format!("Classe de alocação {id} não encontrada."),
                        suggestions,
                    ));
                }
            },
            None => store.get_allocation_class_by_code(&code)?,
        };

        let sort_order = match (input.sort_order, &existing) {
            (Some(order), _) => order,
            (None, Some(prev)) => prev.sort_order,
            (None, None) => {
                store
                    .list_allocation_classes(true)?
                    .iter()
                    .map(|c| c.sort_order)
                    .max()
                    .unwrap_or(0)
                    + 1
            }
        };
        let archived = input
            .archived
            .unwrap_or_else(|| existing.as_ref().is_some_and(|c| c.archived));

        let (allocation_class, created) =
            store.upsert_allocation_class(&UpsertAllocationClass {
                id: existing.as_ref().map(|c| c.id),
                code,
                name,
                sort_order,
                archived,
            })?;

        let mut previous_kind_mappings: Vec<(AssetKind, Option<i64>)> = Vec::new();
        if let Some(kinds) = input.default_asset_kinds {
            let current_mappings: BTreeMap<AssetKind, i64> = store
                .list_asset_kind_classes()?
                .into_iter()
                .map(|m| (m.asset_kind, m.allocation_class_id))
                .collect();
            let mut deduped = kinds;
            deduped.sort();
            deduped.dedup();

            for kind in deduped {
                let prev = current_mappings.get(&kind).copied();
                previous_kind_mappings.push((kind, prev));
                store.set_asset_kind_class(kind, allocation_class.id)?;
            }
        }

        let mut default_asset_kinds: Vec<AssetKind> = store
            .list_asset_kind_classes()?
            .into_iter()
            .filter(|m| m.allocation_class_id == allocation_class.id)
            .map(|m| m.asset_kind)
            .collect();
        default_asset_kinds.sort();

        let effect = AuditEffect::AllocationClassUpsert {
            created,
            before: existing,
            after: allocation_class.clone(),
            previous_kind_mappings,
        };

        Ok(WriteOutcome::new(
            AllocationClassUpsertOutput {
                allocation_class,
                default_asset_kinds,
                created,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}
