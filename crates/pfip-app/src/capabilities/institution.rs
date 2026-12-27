use pfip_domain::{Institution, InstitutionKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::audit::AuditEffect;
use crate::capabilities::common::{
    PageInfo, paginate_fetched, parse_page_params, validate_country_code, validate_non_empty,
};
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{InstitutionFilter, NewInstitution, StoreRead, StoreWrite, UpdateInstitution};

// ============================================================================
// 4. institution_list
// ============================================================================

/// Filtros e paginação para listar instituições cadastradas.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstitutionListInput {
    /// Filtra pelo tipo de instituição (`bank`, `broker`, `crypto_exchange`, `wallet`, `government`, `insurer`, `self`).
    #[serde(default)]
    pub kind: Option<InstitutionKind>,
    /// Filtra pelo código de país com 2 letras (ex.: `"BR"`, `"US"`).
    #[serde(default)]
    pub country: Option<String>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Lista paginada de instituições.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstitutionListOutput {
    /// Instituições encontradas na página atual.
    pub items: Vec<Institution>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct InstitutionList;

impl Capability for InstitutionList {
    const NAME: &'static str = "institution_list";
    const TITLE: &'static str = "Listar instituições";
    const DESCRIPTION: &'static str = "Lista as instituições cadastradas (bancos, corretoras, exchanges, carteiras, governo, seguradoras e custódia própria), com filtros opcionais por tipo e país e paginação. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = InstitutionListInput;
    type Output = InstitutionListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        let country = input
            .country
            .as_deref()
            .map(validate_country_code)
            .transpose()?;
        let fetched = store.list_institutions(&InstitutionFilter {
            kind: input.kind,
            country,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);
        Ok(InstitutionListOutput { items, page })
    }
}

// ============================================================================
// 5. institution_upsert
// ============================================================================

/// Dados para criar ou atualizar uma instituição.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstitutionUpsertInput {
    /// Identificador existente para atualização; omita para criar uma nova instituição.
    #[serde(default)]
    pub id: Option<i64>,
    /// Nome único da instituição (ex.: `"Corretora Exemplo"`).
    pub name: String,
    /// Categoria da instituição (`bank`, `broker`, `crypto_exchange`, `wallet`, `government`, `insurer`, `self`).
    pub kind: InstitutionKind,
    /// Código ISO 3166-1 alfa-2 do país (2 letras maiúsculas, ex.: `"BR"`, `"US"`).
    pub country: String,
    /// Quando verdadeiro, valida e simula o efeito sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias) para evitar duplicação em retentativas.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da criação ou atualização de uma instituição.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstitutionUpsertOutput {
    /// Instituição criada ou atualizada.
    pub institution: Institution,
    /// Verdadeiro quando uma nova instituição foi criada; falso quando atualizada.
    pub created: bool,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct InstitutionUpsert;

impl Capability for InstitutionUpsert {
    const NAME: &'static str = "institution_upsert";
    const TITLE: &'static str = "Criar ou atualizar instituição";
    const DESCRIPTION: &'static str = "Cria uma nova instituição (quando `id` é omitido) ou atualiza uma instituição existente (quando `id` é informado). Suporta `dry_run` e `idempotency_key` e grava registro na trilha de auditoria.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const HTTP: bool = false;

    type Input = InstitutionUpsertInput;
    type Output = InstitutionUpsertOutput;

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
        let name = validate_non_empty("name", &input.name)?;
        let country = validate_country_code(&input.country)?;

        let (institution, created, before) = match input.id {
            None => {
                let created_row = store.insert_institution(&NewInstitution {
                    name,
                    kind: input.kind,
                    country,
                    created_at: ctx.clock.now_utc_iso(),
                })?;
                (created_row, true, None)
            }
            Some(id) => {
                let Some(existing) = store.get_institution(id)? else {
                    let suggestions = store
                        .list_all_institutions()?
                        .into_iter()
                        .map(|i| format!("{} (id={})", i.name, i.id))
                        .take(5)
                        .collect();
                    return Err(AppError::not_found(
                        format!("Instituição {id} não encontrada."),
                        suggestions,
                    ));
                };
                let updated = store.update_institution(&UpdateInstitution {
                    id,
                    name,
                    kind: input.kind,
                    country,
                })?;
                (updated, false, Some(existing))
            }
        };

        let effect = AuditEffect::InstitutionUpsert {
            created,
            before,
            after: institution.clone(),
        };
        Ok(WriteOutcome::new(
            InstitutionUpsertOutput {
                institution,
                created,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}
