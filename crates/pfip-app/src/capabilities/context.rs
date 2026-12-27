use std::collections::BTreeSet;

use jiff::Span;
use pfip_domain::risk::MaturityItem;
use pfip_domain::{
    AccountStatus, GroupBy, Money, QualityBlock, Scope, compute_networth_with_context,
    round_output_2,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capabilities::allocation::compute_allocation_for_evaluated;
use crate::capabilities::common::{MAX_PAGE_LIMIT, evaluate_as_of, validate_non_empty};
use crate::capabilities::risk::{next_maturities, risk_base_from};
use crate::capabilities::routines::{AlertCounts, open_alert_counts};
use crate::capabilities::tax::darfs_due_count;
use crate::capability::{Capability, Level, Toolset};
use crate::context::Ctx;
use crate::error::AppError;
use crate::ports::{
    DatabaseFile, ImportBatchFilter, ImportBatchStatus, SchemaObject, SearchHit, SearchQuery,
    StoreRead,
};
use crate::text::normalize_pt_text;

const DEFAULT_SQL_MAX_ROWS: usize = 100;
const HARD_SQL_MAX_ROWS: usize = 500;
const DEFAULT_SEARCH_LIMIT: usize = 20;

// ============================================================================
// 1. overview_get
// ============================================================================

/// Entrada vazia para `overview_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewGetInput {}

/// Contagem de contas ativas e contas com dados desatualizados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewAccounts {
    /// Quantidade de contas com situação `active`.
    pub active: usize,
    /// Quantidade de contas ativas com dados desatualizados ou ausentes.
    pub stale: usize,
}

/// Resumo de desvio da política de alocação (zerado na Fase 0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewAllocation {
    /// Quantidade de classes de alocação fora da banda definida pela política.
    pub classes_out_of_band: usize,
}

/// Pendências abertas na plataforma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewPending {
    /// Lotes de importação aguardando conferência.
    pub import_batches: usize,
    /// Alertas abertos aguardando ciência, por severidade.
    pub alerts: AlertCounts,
    /// Total de alertas abertos aguardando ciência.
    pub alerts_total: usize,
    /// DARFs a pagar: apurados em meses já terminados, acima do mínimo e com saldo.
    pub darfs_due: usize,
}

/// Datas da última execução das rotinas principais (nulas na Fase 0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewLastRoutines {
    /// Data da última atualização de cotações.
    #[serde(default)]
    pub price_refresh: Option<String>,
    /// Data do último retrato diário do patrimônio.
    #[serde(default)]
    pub daily_snapshot: Option<String>,
}

/// Resumo da política de investimentos ativa (nula na Fase 0).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewPolicy {
    /// Número da versão da política ativa.
    pub version: i64,
    /// Data de início de vigência (`AAAA-MM-DD`).
    pub effective_from: String,
}

/// Resumo curto do estado atual do patrimônio, pendências e qualidade dos dados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OverviewGetOutput {
    /// Patrimônio total consolidado em reais.
    pub net_worth: Money,
    /// Carteira investível consolidada em reais (exclui bens de uso, FGTS e reservas).
    pub investable: Money,
    /// Variação percentual do patrimônio nos últimos 30 dias (nula na Fase 0).
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub change_30d_pct: Option<Decimal>,
    /// Resumo das contas ativas e desatualizadas.
    pub accounts: OverviewAccounts,
    /// Resumo do enquadramento frente à política de alocação.
    pub allocation: OverviewAllocation,
    /// Pendências abertas (lotes, alertas, DARFs).
    pub pending: OverviewPending,
    /// Última execução registrada das rotinas automáticas.
    pub last_routines: OverviewLastRoutines,
    /// Política de investimentos ativa, quando cadastrada.
    #[serde(default)]
    pub policy: Option<OverviewPolicy>,
    /// Até 5 títulos que vencem nos próximos 6 meses, do mais próximo ao mais distante.
    /// Títulos já vencidos e ainda em carteira aparecem com `matured`.
    #[serde(default)]
    pub next_maturities: Vec<MaturityItem>,
    /// Bloco de qualidade indicando idade dos dados, lacunas e pendências.
    pub quality: QualityBlock,
}

pub struct OverviewGet;

impl Capability for OverviewGet {
    const NAME: &'static str = "overview_get";
    const TITLE: &'static str = "Resumo do patrimônio e pendências";
    const DESCRIPTION: &'static str = "Retorna um resumo curto do estado atual: patrimônio total, carteira investível, contas ativas e desatualizadas, pendências e bloco de qualidade dos dados. Chame no início de toda conversa antes de responder ao usuário; não traz o detalhamento por posição (use position_list ou networth_get).";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const HTTP: bool = true;

    type Input = OverviewGetInput;
    type Output = OverviewGetOutput;

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        _input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let as_of = ctx.effective_as_of();
        let evaluated = evaluate_as_of(store, as_of)?;
        let summary = compute_networth_with_context(
            &evaluated.evaluations,
            &evaluated.maps.accounts,
            &evaluated.maps.institutions,
            &evaluated.maps.assets,
            as_of,
            GroupBy::Account,
            Scope::Total,
            &evaluated.snapshots,
            &evaluated.allocation_classes,
            &evaluated.asset_kind_classes,
            &evaluated.asset_class_ids,
        );

        let raw_net_worth: Decimal = evaluated
            .evaluations
            .iter()
            .filter_map(|ev| ev.value_brl)
            .sum();
        let change_30d_pct = as_of
            .checked_sub(Span::new().days(30))
            .ok()
            .and_then(|target_date| evaluated.snapshots.iter().find(|s| s.date == target_date))
            .filter(|snap| !snap.net_worth_brl.is_zero())
            .map(|snap| {
                let diff = raw_net_worth - snap.net_worth_brl;
                round_output_2((diff * Decimal::from(100)) / snap.net_worth_brl)
            });

        let routines = store.list_routines()?;
        let routine_last = |name: &str| {
            routines
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.last_run_at.clone())
        };

        let active_ids: BTreeSet<i64> = evaluated
            .maps
            .accounts
            .values()
            .filter(|a| a.status == AccountStatus::Active)
            .map(|a| a.id)
            .collect();
        let stale_ids: BTreeSet<i64> = summary
            .net_worth
            .quality
            .stale
            .iter()
            .chain(summary.net_worth.quality.missing.iter())
            .map(|issue| issue.account_id)
            .filter(|id| active_ids.contains(id))
            .collect();

        let draft_batches = store.list_import_batches(&ImportBatchFilter {
            status: Some(ImportBatchStatus::Draft),
            ..ImportBatchFilter::default()
        })?;
        let validated_batches = store.list_import_batches(&ImportBatchFilter {
            status: Some(ImportBatchStatus::Validated),
            ..ImportBatchFilter::default()
        })?;
        let pending_import_batches = draft_batches.len() + validated_batches.len();
        let open_alerts = open_alert_counts(store)?;

        let active_policy = store.get_active_policy()?;
        let (policy_summary, classes_out_of_band) = match active_policy {
            Some(pol) => {
                let comp = compute_allocation_for_evaluated(&evaluated, &pol, as_of);
                (
                    Some(OverviewPolicy {
                        version: pol.version,
                        effective_from: pol.effective_from.to_string(),
                    }),
                    comp.classes_out_of_band,
                )
            }
            None => (None, 0),
        };
        let quality = summary.net_worth.quality;
        let darfs_due = darfs_due_count(store, as_of)?;
        let next_maturities = next_maturities(store, &risk_base_from(store, evaluated, as_of)?)?;

        Ok(OverviewGetOutput {
            net_worth: summary.net_worth.value,
            investable: summary.investable.value,
            change_30d_pct,
            accounts: OverviewAccounts {
                active: active_ids.len(),
                stale: stale_ids.len(),
            },
            allocation: OverviewAllocation {
                classes_out_of_band,
            },
            pending: OverviewPending {
                import_batches: pending_import_batches,
                alerts: open_alerts,
                alerts_total: open_alerts.total,
                darfs_due,
            },
            last_routines: OverviewLastRoutines {
                price_refresh: routine_last("price_refresh"),
                daily_snapshot: routine_last("daily_snapshot"),
            },
            policy: policy_summary,
            next_maturities,
            quality,
        })
    }
}

// ============================================================================
// 2. schema_get
// ============================================================================

/// Entrada para `schema_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SchemaGetInput {
    /// Consulta apenas o arquivo do banco atual, sem listar tabelas ou visões.
    #[serde(default)]
    pub database_file_only: bool,
    /// Filtro textual opcional para limitar tabelas e visões pelo nome ou descrição.
    #[serde(default)]
    pub filter: Option<String>,
}

/// Esquema das tabelas e visões disponíveis para consulta via `sql_query`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SchemaGetOutput {
    /// Presente apenas ao solicitar os dados do arquivo. O caminho exige perfil completo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_file: Option<DatabaseFile>,
    /// Lista de tabelas e visões com suas colunas, tipos e descrições.
    pub objects: Vec<SchemaObject>,
    /// Aviso sobre o uso das colunas auxiliares `_approx` apenas para ordenação e filtro.
    pub approx_warning: String,
}

pub struct SchemaGet;

impl Capability for SchemaGet {
    const NAME: &'static str = "schema_get";
    const TITLE: &'static str = "Esquema do banco para consulta";
    const DESCRIPTION: &'static str = "Lista as tabelas e visões estáveis disponíveis para `sql_query`, com colunas, tipos SQL, descrições e aviso sobre colunas `_approx`. Use antes de escrever consultas SQL livres. Para consultar só o tamanho em MB e o caminho local (perfil completo), use `database_file_only: true`.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const HTTP: bool = true;

    type Input = SchemaGetInput;
    type Output = SchemaGetOutput;

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        if input.database_file_only {
            let mut file = store.database_file();
            if ctx.profile != crate::TokenProfile::Full {
                file.path = None;
            }
            return Ok(SchemaGetOutput {
                database_file: Some(file),
                objects: Vec::new(),
                approx_warning: String::new(),
            });
        }
        let mut objects = store.schema_metadata()?;
        if let Some(raw_filter) = input.filter.as_deref() {
            let needle = raw_filter.trim().to_lowercase();
            if !needle.is_empty() {
                objects.retain(|obj| {
                    obj.name.to_lowercase().contains(&needle)
                        || obj.description.to_lowercase().contains(&needle)
                });
            }
        }
        Ok(SchemaGetOutput {
            database_file: None,
            objects,
            approx_warning: "Valores monetários, quantidades e taxas são armazenados como texto decimal exato. As colunas com sufixo `_approx` (REAL) servem apenas para ORDER BY e filtros de faixa em `sql_query`; nunca use `_approx` nem SUM() em SQL para totais oficiais (use networth_get e position_list).".to_string(),
        })
    }
}

// ============================================================================
// 3. sql_query
// ============================================================================

/// Entrada para `sql_query`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SqlQueryInput {
    /// Consulta SQL somente leitura (`SELECT` ou `WITH`) sobre tabelas e visões estáveis (`v_entry`, `v_position`).
    pub sql: String,
    /// Teto máximo de linhas retornadas (padrão 100, máximo 500).
    #[serde(default)]
    pub max_rows: Option<usize>,
}

/// Resultado tabular de uma consulta SQL somente leitura.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SqlQueryOutput {
    /// Nomes das colunas na ordem retornada pela consulta.
    pub columns: Vec<String>,
    /// Linhas resultantes; valores `BLOB` são substituídos por `"<BLOB: N bytes>"`.
    pub rows: Vec<Vec<Value>>,
    /// Indica se o resultado foi truncado por atingir `max_rows`.
    pub truncated: bool,
    /// Quantidade de linhas efetivamente devolvidas em `rows`.
    pub row_count: usize,
}

pub struct SqlQuery;

impl Capability for SqlQuery {
    const NAME: &'static str = "sql_query";
    const TITLE: &'static str = "Consulta SQL somente leitura";
    const DESCRIPTION: &'static str = "Executa uma consulta SQL (`SELECT` ou `WITH`) em conexão somente leitura do FerrousDB, com teto de linhas (padrão 100, máximo 500). Use apenas para perguntas ad-hoc não cobertas pelas ferramentas específicas. Valores monetários são texto decimal; use colunas `_approx` apenas para ordenar/filtrar e nunca para somar totais oficiais.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const HTTP: bool = false;

    type Input = SqlQueryInput;
    type Output = SqlQueryOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let sql = input.sql.trim();
        if sql.is_empty() {
            return Err(AppError::validation(
                "sql",
                "A consulta SQL não pode estar vazia.",
                "Informe uma consulta SELECT ou WITH válida.",
            ));
        }
        let max_rows = input.max_rows.unwrap_or(DEFAULT_SQL_MAX_ROWS);
        if max_rows == 0 {
            return Err(AppError::validation(
                "max_rows",
                "O limite `max_rows` deve ser maior que zero.",
                "Informe um valor entre 1 e 500.",
            ));
        }
        if max_rows > HARD_SQL_MAX_ROWS {
            return Err(AppError::limit_exceeded(
                "max_rows",
                format!(
                    "O limite máximo de linhas em `sql_query` é {HARD_SQL_MAX_ROWS}; recebido {max_rows}."
                ),
                "Reduza `max_rows` para no máximo 500 ou refine a consulta com WHERE/LIMIT.",
            ));
        }
        let res = store.sql_query(sql, max_rows)?;
        Ok(SqlQueryOutput {
            columns: res.columns,
            rows: res.rows,
            truncated: res.truncated,
            row_count: res.row_count,
        })
    }
}

// ============================================================================
// 4. search_text
// ============================================================================

/// Entrada para busca textual com normalização de acentos em português.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SearchTextInput {
    /// Termo ou expressão de busca textual (insensível a maiúsculas e acentos em português).
    pub query: String,
    /// Tipos de entidade opcionais para restringir a busca (`document`, `report`, `decision`, `ledger_entry`, `asset`).
    #[serde(default, alias = "scope")]
    pub entity_types: Option<Vec<String>>,
    /// Quantidade máxima de resultados retornados (padrão 20, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Resultados ordenados por relevância da busca textual.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SearchTextOutput {
    /// Expressão original informada.
    pub query: String,
    /// Expressão normalizada (minúsculas e sem acentos) usada na comparação.
    pub normalized_query: String,
    /// Resultados encontrados ordenados por relevância.
    pub items: Vec<SearchHit>,
    /// Quantidade de resultados retornados.
    pub total: usize,
}

pub struct SearchText;

impl Capability for SearchText {
    const NAME: &'static str = "search_text";
    const TITLE: &'static str = "Busca textual em documentos, relatórios, decisões e lançamentos";
    const DESCRIPTION: &'static str = "Executa busca textual insensível a acentos em português sobre documentos registrados (`filename` e `text`), relatórios (`title` e `body`), decisões (`title` e `body`), observações de lançamentos ativos (`ledger_entry.notes`) e ativos (`symbol` e `name`), devolvendo trechos relevantes ordenados por relevância. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 2;
    const HTTP: bool = true;

    type Input = SearchTextInput;
    type Output = SearchTextOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let query = validate_non_empty("query", &input.query)?;
        let normalized_query = normalize_pt_text(&query);
        if normalized_query.is_empty() {
            return Err(AppError::validation(
                "query",
                "O termo de busca não pode estar vazio após normalização.",
                "Informe ao menos uma palavra ou código para pesquisar.",
            ));
        }

        let limit = input.limit.unwrap_or(DEFAULT_SEARCH_LIMIT);
        if limit == 0 {
            return Err(AppError::validation(
                "limit",
                "O limite da busca deve ser maior que zero.",
                "Informe um valor entre 1 e 200.",
            ));
        }
        if limit > MAX_PAGE_LIMIT {
            return Err(AppError::limit_exceeded(
                "limit",
                format!(
                    "O limite máximo de resultados em `search_text` é {MAX_PAGE_LIMIT}; recebido {limit}."
                ),
                "Reduza `limit` para no máximo 200 ou refine a consulta.",
            ));
        }

        let mut entity_types = Vec::new();
        if let Some(types) = input.entity_types {
            for raw in types {
                let norm = raw.trim().to_ascii_lowercase();
                if norm.is_empty() {
                    continue;
                }
                if !matches!(
                    norm.as_str(),
                    "document" | "ledger_entry" | "asset" | "report" | "decision"
                ) {
                    return Err(AppError::validation(
                        "entity_types",
                        format!("Tipo de entidade desconhecido em `search_text`: '{raw}'."),
                        "Use valores válidos como `document`, `report`, `decision`, `ledger_entry` ou `asset`.",
                    ));
                }
                entity_types.push(norm);
            }
        }

        let items = store.search_text(&SearchQuery {
            query: query.clone(),
            entity_types,
            limit,
        })?;
        let total = items.len();
        Ok(SearchTextOutput {
            query,
            normalized_query,
            items,
            total,
        })
    }
}
