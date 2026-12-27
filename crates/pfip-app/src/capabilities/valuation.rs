use jiff::civil::Date;
use pfip_domain::{Currency, Valuation, ValuationSource};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::audit::AuditEffect;
use crate::capabilities::common::{PageInfo, paginate_fetched, parse_page_params};
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{NewValuation, StoreRead, StoreWrite, ValuationFilter};

// ============================================================================
// 15. valuation_record
// ============================================================================

/// Entrada para registrar um valor declarado de uma posição numa data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValuationRecordInput {
    /// Identificador da conta da posição.
    pub account_id: i64,
    /// Identificador do ativo avaliado (em contas `balance`, pode ser o `synthetic_asset_id`).
    pub asset_id: i64,
    /// Data civil de referência do valor declarado (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub date: Date,
    /// Valor declarado em texto decimal exato (não negativo).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
    /// Moeda do valor declarado (código de 3 letras, ex.: `"BRL"`, `"USD"`).
    pub currency: Currency,
    /// Taxa de câmbio PTAX para BRL em texto decimal exato (obrigatória quando moeda != `BRL`).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub fx_rate: Option<Decimal>,
    /// Origem do valor declarado (`statement`, `manual`, `appraisal`, `reference_table`).
    pub source: ValuationSource,
    /// Observações opcionais sobre a fonte ou critério da avaliação.
    #[serde(default)]
    pub notes: Option<String>,
    /// Quando verdadeiro, valida e simula o efeito sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado do registro de um valor declarado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValuationRecordOutput {
    /// Valor declarado gravado (ou simulado em `dry_run`).
    pub valuation: Valuation,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct ValuationRecord;

impl Capability for ValuationRecord {
    const NAME: &'static str = "valuation_record";
    const TITLE: &'static str = "Registrar valor declarado";
    const DESCRIPTION: &'static str = "Registra o valor declarado de uma posição numa data específica. Se já existir valor ativo para a mesma conta, ativo e data, o anterior é anulado e substituído de forma auditável. Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = ValuationRecordInput;
    type Output = ValuationRecordOutput;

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
        if store.get_account(input.account_id)?.is_none() {
            return Err(AppError::not_found(
                format!("Conta {} não encontrada.", input.account_id),
                Vec::new(),
            ));
        }
        if store.get_asset(input.asset_id)?.is_none() {
            return Err(AppError::not_found(
                format!("Ativo {} não encontrado.", input.asset_id),
                Vec::new(),
            ));
        }
        if input.amount < Decimal::ZERO {
            return Err(AppError::validation(
                "amount",
                "O valor declarado não pode ser negativo.",
                "Informe um valor maior ou igual a zero em `amount`.",
            ));
        }
        let currency = Currency::new(input.currency.as_str())?;
        let as_of = ctx.effective_as_of();
        if input.date > as_of {
            return Err(AppError::validation(
                "date",
                format!(
                    "A data do valor declarado ({}) está no futuro em relação à data atual ({as_of}).",
                    input.date
                ),
                "Informe uma data igual ou anterior à data atual.",
            ));
        }
        if !currency.is_brl() {
            match input.fx_rate {
                Some(rate) if rate > Decimal::ZERO => {}
                _ => {
                    return Err(AppError::validation(
                        "fx_rate",
                        format!(
                            "Valor declarado em moeda estrangeira ({currency}) exige taxa de câmbio PTAX positiva."
                        ),
                        "Informe a taxa PTAX para BRL em `fx_rate`.",
                    ));
                }
            }
        } else if let Some(rate) = input.fx_rate
            && rate <= Decimal::ZERO
        {
            return Err(AppError::validation(
                "fx_rate",
                "A taxa de câmbio deve ser positiva.",
                "Remova `fx_rate` para valores em BRL ou informe uma taxa positiva.",
            ));
        }

        let now_iso = ctx.clock.now_utc_iso();
        let mut replaced_voided_id = None;
        if let Some(existing) =
            store.find_active_valuation(input.account_id, input.asset_id, input.date)?
        {
            store.void_valuation(existing.id, &now_iso)?;
            replaced_voided_id = Some(existing.id);
        }

        let valuation = store.insert_valuation(&NewValuation {
            account_id: input.account_id,
            asset_id: input.asset_id,
            date: input.date,
            amount: input.amount,
            currency,
            fx_rate: input.fx_rate,
            source: input.source,
            notes: input.notes,
            created_by: ctx.actor.as_str().to_string(),
            created_at: now_iso,
        })?;

        let effect = AuditEffect::ValuationRecord {
            created: valuation.clone(),
            replaced_voided_id,
        };
        Ok(WriteOutcome::new(
            ValuationRecordOutput {
                valuation,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 16. valuation_list
// ============================================================================

/// Filtros e paginação para listar histórico de valores declarados.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValuationListInput {
    /// Filtra por identificador da conta.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Filtra por identificador do ativo.
    #[serde(default)]
    pub asset_id: Option<i64>,
    /// Data inicial inclusiva (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Data final inclusiva (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Quando verdadeiro, inclui valores declarados anulados (padrão `false`).
    #[serde(default)]
    pub include_voided: bool,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Lista paginada de valores declarados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValuationListOutput {
    /// Valores declarados retornados na página atual.
    pub items: Vec<Valuation>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct ValuationList;

impl Capability for ValuationList {
    const NAME: &'static str = "valuation_list";
    const TITLE: &'static str = "Listar valores declarados";
    const DESCRIPTION: &'static str = "Lista o histórico de valores declarados de posições, com filtros opcionais por conta, ativo, período e inclusão de registros anulados, com paginação.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = ValuationListInput;
    type Output = ValuationListOutput;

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
        let fetched = store.list_valuations(&ValuationFilter {
            account_id: input.account_id,
            asset_id: input.asset_id,
            from: input.from,
            to: input.to,
            include_voided: input.include_voided,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);
        Ok(ValuationListOutput { items, page })
    }
}
