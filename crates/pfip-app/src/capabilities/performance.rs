//! Phase 4 read capabilities: `performance_get`, `income_get` and `networth_change_get`.
//!
//! Every number comes from `pfip-domain` (`performance`, `benchmark`, `income`, `variation`);
//! this module only loads data, applies the slice and formats the output (percentages with two
//! decimals, half-to-even, only at the end).

use std::collections::{BTreeMap, BTreeSet};

use jiff::ToSpan;
use jiff::civil::Date;
use pfip_domain::{
    Account, AllocationClass, Asset, AssetKindClass, BenchmarkCode, BenchmarkResult,
    BusinessCalendar, DailyPositions, EntryType, FlowContext, FreshnessStatus, FxRate,
    IncomeSummaryInput, IndexValue, LedgerEntry, MwrResult, MwrStatus, PerformanceFlow,
    PerformancePeriod, QualityBlock, QualityIssue, SnapshotPosition, TrackingMode, TwrResult,
    annualize, collect_income_items, compute_benchmark, compute_mwr, compute_performance_flows,
    compute_twr, daily_positions_from_rows, days_between, decompose_networth_change,
    in_performance_boundary, parse_benchmark_code, parse_policy_benchmark, real_return,
    resolve_allocation_class, resolve_period_from, round_output_2, summarize_income,
    unit_values_from_rows,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::capabilities::common::{evaluate_as_of, load_br_calendar, load_domain_maps};
use crate::capability::{Capability, Level, Toolset};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{SnapshotFilter, StoreRead};

// ============================================================================
// Shared output pieces
// ============================================================================

/// Aviso de cálculo com código estável e mensagem em português.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CalcWarning {
    /// Código estável (`incomplete_history`, `period_truncated`, `snapshot_gaps`,
    /// `flow_unvalued`, `benchmark_unavailable`, `policy_benchmark_unrecognized`,
    /// `balance_accounts_declared`, `partial_valuation`, `income_unconverted`).
    pub code: String,
    /// Explicação em português.
    pub message: String,
}

impl CalcWarning {
    pub(crate) fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
        }
    }
}

/// Two decimals, half-to-even, always written with two places (`0.00`, `5.00`).
fn two_places(value: Decimal) -> Decimal {
    let mut out = round_output_2(value);
    out.rescale(2);
    out
}

fn pct(rate: Decimal) -> Decimal {
    two_places(rate * Decimal::ONE_HUNDRED)
}

fn money(value: Decimal) -> Decimal {
    two_places(value)
}

fn br(date: Date) -> String {
    date.strftime("%d/%m/%Y").to_string()
}

/// Reference data shared by the three capabilities.
struct Reference {
    accounts: BTreeMap<i64, Account>,
    assets: BTreeMap<i64, Asset>,
    classes: BTreeMap<i64, AllocationClass>,
    class_by_asset: BTreeMap<i64, i64>,
    entries: Vec<LedgerEntry>,
    fx_rates: Vec<FxRate>,
    index_values: Vec<IndexValue>,
    calendar: BusinessCalendar,
}

fn load_reference(store: &dyn StoreRead, through: Date) -> Result<Reference, AppError> {
    let maps = load_domain_maps(store)?;
    let entries = store.list_all_active_entries()?;
    let classes: BTreeMap<i64, AllocationClass> = store
        .list_allocation_classes(true)?
        .into_iter()
        .map(|c| (c.id, c))
        .collect();
    let kind_classes: Vec<AssetKindClass> = store.list_asset_kind_classes()?;
    let explicit = store.get_asset_allocation_class_map()?;
    let mut class_by_asset = BTreeMap::new();
    for asset in maps.assets.values() {
        if let Some(class) = resolve_allocation_class(
            asset,
            explicit.get(&asset.id).copied(),
            &kind_classes,
            &classes,
        ) {
            class_by_asset.insert(asset.id, class.id);
        }
    }
    let min_year = entries
        .iter()
        .map(|e| e.date.year())
        .chain(std::iter::once(through.year() - 1))
        .min()
        .unwrap_or(through.year() - 1);
    let calendar = load_br_calendar(store, min_year, through.year() + 1)?;
    Ok(Reference {
        accounts: maps.accounts,
        assets: maps.assets,
        classes,
        class_by_asset,
        entries,
        fx_rates: store.list_all_fx_rates()?,
        index_values: store.list_all_index_values()?,
        calendar,
    })
}

fn incomplete_issue(account: &Account, reason: String) -> QualityIssue {
    QualityIssue {
        account_id: account.id,
        account_name: account.name.clone(),
        asset_id: None,
        asset_name: None,
        last_date: account.history_complete_since,
        age_days: None,
        threshold_days: None,
        reason,
    }
}

/// Quality block of the snapshot rows of one date.
fn quality_from_rows(
    as_of: Date,
    rows: &[&SnapshotPosition],
    reference: &Reference,
    incomplete_accounts: &BTreeSet<i64>,
) -> QualityBlock {
    let mut quality = QualityBlock::empty(as_of);
    for row in rows {
        let account_name = reference
            .accounts
            .get(&row.account_id)
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let asset_name = reference.assets.get(&row.asset_id).map(|a| a.name.clone());
        let issue = |reason: &str| QualityIssue {
            account_id: row.account_id,
            account_name: account_name.clone(),
            asset_id: Some(row.asset_id),
            asset_name: asset_name.clone(),
            last_date: row.price_date,
            age_days: row.price_date.map(|d| days_between(d, as_of)),
            threshold_days: None,
            reason: reason.to_string(),
        };
        match (row.freshness, row.value_brl) {
            (FreshnessStatus::Missing, _) | (_, None) => quality
                .missing
                .push(issue("Posição sem valor no retrato da data.")),
            (FreshnessStatus::Stale, Some(_)) => quality
                .stale
                .push(issue("Valor desatualizado no retrato da data.")),
            (FreshnessStatus::Fresh, Some(_)) => {}
        }
        if row.value_brl.is_some()
            && let Some(d) = row.price_date
        {
            quality.record_data_date(d);
        }
    }
    for account_id in incomplete_accounts {
        if let Some(account) = reference.accounts.get(account_id) {
            let reason = match account.history_complete_since {
                Some(d) => format!("Histórico completo só a partir de {}.", br(d)),
                None => "Conta sem data de histórico completo.".to_string(),
            };
            quality
                .incomplete_history
                .push(incomplete_issue(account, reason));
        }
    }
    quality
}

fn days_without_snapshot(from: Date, to: Date, present: &BTreeSet<Date>) -> i64 {
    let mut missing = 0;
    let mut day = from;
    while day < to {
        let Ok(next) = day.tomorrow() else { break };
        day = next;
        if !present.contains(&day) {
            missing += 1;
        }
    }
    missing
}

// ============================================================================
// performance_get
// ============================================================================

/// Tipo de recorte da rentabilidade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceScopeKind {
    #[default]
    Portfolio,
    Class,
    Account,
    Asset,
}

/// Recorte da rentabilidade: carteira inteira, uma classe, uma conta ou um ativo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PerformanceScope {
    /// `portfolio` (padrão), `class`, `account` ou `asset`.
    #[serde(default)]
    pub kind: PerformanceScopeKind,
    /// Identificador da classe, conta ou ativo (obrigatório fora de `portfolio`).
    #[serde(default)]
    pub id: Option<i64>,
}

/// Parâmetros de `performance_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PerformanceGetInput {
    /// Data de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
    /// `month`, `ytd`, `12m` (padrão), `24m`, `36m`, `inception` ou `custom`.
    #[serde(default)]
    pub period: Option<PerformancePeriod>,
    /// Início do período `custom` (fim do dia).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Fim do período `custom`; padrão `as_of`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Recorte; padrão a carteira inteira.
    #[serde(default)]
    pub scope: Option<PerformanceScope>,
    /// Referências (`CDI`, `IPCA`, `IPCA_PLUS`, `IBOV`, `USD`, `US_EQUITY_BRL`); padrão CDI, IPCA
    /// e a referência da política ativa.
    #[serde(default)]
    pub benchmarks: Option<Vec<String>>,
}

/// Rentabilidade ponderada pelo dinheiro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MwrOutput {
    /// `ok`, `no_solution`, `no_unique_solution` ou `not_enough_data`.
    pub status: MwrStatus,
    /// Taxa anual, em %.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub annual_pct: Option<Decimal>,
    /// Taxa equivalente no período, em %.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub period_pct: Option<Decimal>,
}

/// Uma referência comparada com a carteira.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BenchmarkItem {
    pub code: String,
    pub label: String,
    pub available: bool,
    /// Rentabilidade da referência no período, em %.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub return_pct: Option<Decimal>,
    /// Carteira − referência, em pontos percentuais.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub difference_pp: Option<Decimal>,
    /// Último dia coberto pela série.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub coverage_to: Option<Date>,
    /// Motivo da indisponibilidade ou da cobertura parcial.
    #[serde(default)]
    pub note: Option<String>,
}

/// Uma linha da tabela por período.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PeriodRow {
    pub period: PerformancePeriod,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    #[schemars(with = "String")]
    pub to: Date,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub twr_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub cdi_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub ipca_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub real_return_pct: Option<Decimal>,
}

/// Rentabilidade de um recorte (classe ou conta).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SliceRow {
    pub id: i64,
    pub name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub start_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub end_value: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub twr_pct: Option<Decimal>,
    /// Códigos de aviso do recorte.
    pub warnings: Vec<String>,
}

/// Quebra da rentabilidade por classe e por conta.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PerformanceBreakdown {
    pub by_class: Vec<SliceRow>,
    pub by_account: Vec<SliceRow>,
}

/// Um ponto da série acumulada desde `effective_from`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SeriesPoint {
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub portfolio_pct: Decimal,
    /// Acumulado de cada referência disponível, em %, por código.
    pub benchmarks: BTreeMap<String, String>,
}

/// Saída de `performance_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PerformanceGetOutput {
    #[schemars(with = "String")]
    pub as_of: Date,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    #[schemars(with = "String")]
    pub to: Date,
    /// Data do retrato em que o cálculo começa (pode ser posterior a `from`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub effective_from: Option<Date>,
    pub scope: PerformanceScope,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub start_value: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub end_value: Decimal,
    /// Fluxos líquidos para dentro (+) e para fora (−) do recorte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net_flows: Decimal,
    /// Resultado dos ativos: soma, passo a passo, de `V₁ − V₀ − F` só das posições com valor nas
    /// duas pontas. Sem posição sem valor no período, é `end_value − start_value − net_flows`.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub result: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub twr_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub twr_annualized_pct: Option<Decimal>,
    pub mwr: MwrOutput,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub real_return_pct: Option<Decimal>,
    pub benchmarks: Vec<BenchmarkItem>,
    pub periods: Vec<PeriodRow>,
    pub breakdown: PerformanceBreakdown,
    pub series: Vec<SeriesPoint>,
    pub warnings: Vec<CalcWarning>,
    pub quality: QualityBlock,
}

/// Everything loaded once for a `performance_get` call.
struct PerformanceData {
    reference: Reference,
    snapshot_dates: Vec<Date>,
    rows: Vec<SnapshotPosition>,
    flows: Vec<PerformanceFlow>,
}

impl PerformanceData {
    fn class_of(&self, asset_id: i64) -> Option<i64> {
        self.reference.class_by_asset.get(&asset_id).copied()
    }

    fn in_boundary(&self, asset_id: i64) -> bool {
        self.reference
            .assets
            .get(&asset_id)
            .is_some_and(|a| in_performance_boundary(a.kind))
    }

    fn matches(&self, scope: &PerformanceScope, account_id: i64, asset_id: i64) -> bool {
        if !self.in_boundary(asset_id) {
            return false;
        }
        match (scope.kind, scope.id) {
            (PerformanceScopeKind::Portfolio, _) => true,
            (PerformanceScopeKind::Class, Some(id)) => self.class_of(asset_id) == Some(id),
            (PerformanceScopeKind::Account, Some(id)) => account_id == id,
            (PerformanceScopeKind::Asset, Some(id)) => asset_id == id,
            (_, None) => false,
        }
    }

    /// Last snapshot on or before `from`, else the first snapshot (period truncated).
    fn start_date(&self, from: Date) -> Option<Date> {
        self.snapshot_dates
            .iter()
            .rev()
            .find(|d| **d <= from)
            .or_else(|| self.snapshot_dates.first())
            .copied()
    }

    /// TWR of the positions accepted by `keep` over the period starting at `from`
    /// (`None` = inception: first snapshot with a positive value).
    fn slice(
        &self,
        keep: impl Fn(i64, i64) -> bool,
        from: Option<Date>,
        to: Date,
    ) -> (Option<Date>, TwrResult, Vec<PerformanceFlow>) {
        let positions: DailyPositions =
            daily_positions_from_rows(&self.snapshot_dates, &self.rows, |row| {
                keep(row.account_id, row.asset_id)
            });
        let flows: Vec<PerformanceFlow> = self
            .flows
            .iter()
            .filter(|f| keep(f.key.account_id, f.key.asset_id))
            .cloned()
            .collect();
        let start = match from {
            Some(from) => self.start_date(from),
            None => positions
                .range(..=to)
                .find(|(_, day)| {
                    day.values().filter_map(|p| p.value_brl).sum::<Decimal>() > Decimal::ZERO
                })
                .map(|(d, _)| *d),
        };
        match start.filter(|s| *s <= to) {
            Some(start) => {
                let twr = compute_twr(&positions, &flows, start, to);
                (Some(start), twr, flows)
            }
            None => (None, compute_twr(&BTreeMap::new(), &[], to, to), Vec::new()),
        }
    }

    fn scope_slice(
        &self,
        scope: &PerformanceScope,
        from: Option<Date>,
        to: Date,
    ) -> (Option<Date>, TwrResult, Vec<PerformanceFlow>) {
        self.slice(
            |account, asset| self.matches(scope, account, asset),
            from,
            to,
        )
    }

    fn benchmark(&self, code: &BenchmarkCode, from: Date, to: Date) -> BenchmarkResult {
        compute_benchmark(
            code,
            from,
            to,
            &self.reference.index_values,
            &self.reference.fx_rates,
            &self.reference.calendar,
        )
    }
}

/// Loads the snapshots, rows and flows of every performance calculation through `to`.
fn load_performance_data(store: &dyn StoreRead, to: Date) -> Result<PerformanceData, AppError> {
    let reference = load_reference(store, to)?;

    let snapshot_dates: Vec<Date> = store
        .list_portfolio_snapshots(&SnapshotFilter {
            from: None,
            to: Some(to),
        })?
        .into_iter()
        .map(|s| s.date)
        .collect();
    let rows = match (snapshot_dates.first(), snapshot_dates.last()) {
        (Some(first), Some(last)) => store.list_snapshot_positions_range(*first, *last)?,
        _ => Vec::new(),
    };
    let flows = match snapshot_dates.first() {
        Some(first) => {
            let unit_values = unit_values_from_rows(&rows);
            compute_performance_flows(
                &reference.entries,
                &FlowContext {
                    accounts: &reference.accounts,
                    assets: &reference.assets,
                    unit_values: &unit_values,
                    fx_rates: &reference.fx_rates,
                    calendar: &reference.calendar,
                },
                *first,
                to,
            )
        }
        None => Vec::new(),
    };
    Ok(PerformanceData {
        reference,
        snapshot_dates,
        rows,
        flows,
    })
}

/// Cumulative TWR series of the whole performance boundary (the investable portfolio of the
/// performance tools) from `from` (`None` = inception) through `to`. Used by
/// `risk_history_get` and by the sharp drop check of `risk_check`.
pub(crate) fn portfolio_twr(
    store: &dyn StoreRead,
    from: Option<Date>,
    to: Date,
) -> Result<TwrResult, AppError> {
    let data = load_performance_data(store, to)?;
    let scope = PerformanceScope::default();
    Ok(data.scope_slice(&scope, from, to).1)
}

pub struct PerformanceGet;

impl Capability for PerformanceGet {
    const NAME: &'static str = "performance_get";
    const TITLE: &'static str = "Rentabilidade e referências";
    const DESCRIPTION: &'static str = "Calcula a rentabilidade da carteira, de uma classe, de uma conta ou de um ativo num período (`month`, `ytd`, `12m`, `24m`, `36m`, `inception` ou `custom`): ponderada pelo tempo (TWR, encadeando os retratos diários), ponderada pelo dinheiro (MWR), real (descontado o IPCA) e comparada com referências (CDI, IPCA, IPCA + taxa da política, Ibovespa, dólar, ações dos EUA em reais). Traz a tabela por período, a quebra por classe e por conta, a série acumulada para gráfico, avisos e bloco de qualidade. Use para responder quanto a carteira rendeu; para a variação do patrimônio entre duas datas, use `networth_change_get`. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 4;

    type Input = PerformanceGetInput;
    type Output = PerformanceGetOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let as_of = ctx.effective_as_of();
        let period = input.period.unwrap_or_default();
        let to = match period {
            PerformancePeriod::Custom => input.to.unwrap_or(as_of),
            _ => as_of,
        };
        let requested_from = match period {
            PerformancePeriod::Custom => Some(input.from.ok_or_else(|| {
                AppError::validation(
                    "from",
                    "O período `custom` exige a data inicial `from`.",
                    "Informe `from` (AAAA-MM-DD) ou escolha outro período.",
                )
            })?),
            other => resolve_period_from(other, to, None),
        };
        if let Some(from) = requested_from
            && from >= to
        {
            return Err(AppError::validation(
                "from",
                format!("A data inicial ({from}) precisa ser anterior à data final ({to})."),
                "Ajuste `from` e `to`.",
            ));
        }
        let scope = input.scope.clone().unwrap_or_default();
        let data = load_performance_data(store, to)?;
        validate_scope(&scope, &data.reference)?;

        let mut warnings = Vec::new();
        let policy = policy_benchmark(store, &mut warnings)?;
        let benchmark_codes = requested_benchmarks(input.benchmarks.as_deref(), policy.as_ref())?;

        let (effective_from, twr, flows) = data.scope_slice(&scope, requested_from, to);

        match (requested_from, data.snapshot_dates.first()) {
            (_, None) => warnings.push(CalcWarning::new(
                "period_truncated",
                "Ainda não há retratos diários: a rentabilidade só é calculada a partir do primeiro retrato.",
            )),
            (Some(from), Some(first)) if from < *first => warnings.push(CalcWarning::new(
                "period_truncated",
                format!(
                    "O período pedido começa antes do primeiro retrato; o cálculo começa em {}.",
                    br(*first)
                ),
            )),
            _ => {}
        }

        let twr_rate = twr.twr;
        let days = effective_from.map(|f| days_between(f, to)).unwrap_or(0);
        let mwr = match effective_from {
            Some(start) if twr.steps > 0 => {
                let cash_flows: Vec<(Date, Decimal)> = flows
                    .iter()
                    .filter_map(|f| f.amount_brl.map(|a| (f.date, a)))
                    .collect();
                compute_mwr(start, to, twr.start_value, &cash_flows, twr.end_value)
            }
            _ => MwrResult {
                status: MwrStatus::NotEnoughData,
                annual_rate: None,
                period_rate: None,
            },
        };

        // Benchmarks over the effective period.
        let mut benchmarks = Vec::new();
        let mut ipca_complete: Option<Decimal> = None;
        let mut available_codes: Vec<BenchmarkCode> = Vec::new();
        for code in &benchmark_codes {
            let item = match (code, effective_from) {
                (Some(code), Some(start)) => {
                    let result = data.benchmark(code, start, to);
                    if *code == BenchmarkCode::Ipca && result.available && !result.partial {
                        ipca_complete = result.return_rate;
                    }
                    if result.available {
                        available_codes.push(code.clone());
                    }
                    benchmark_item(&result, twr_rate)
                }
                (Some(code), None) => unavailable_item(
                    code.code(),
                    code.label(),
                    "Sem período calculável para a carteira.",
                ),
                (None, _) => unavailable_item(
                    "IPCA_PLUS",
                    "IPCA + taxa".to_string(),
                    "A política ativa não define uma referência IPCA + taxa.",
                ),
            };
            if !item.available {
                warnings.push(CalcWarning::new(
                    "benchmark_unavailable",
                    format!(
                        "Referência {} indisponível: {}",
                        item.label,
                        item.note.clone().unwrap_or_default()
                    ),
                ));
            }
            benchmarks.push(item);
        }

        let real_return_pct = match (twr_rate, ipca_complete) {
            (Some(t), Some(i)) => real_return(t, i).map(pct),
            _ => None,
        };

        let periods = period_rows(&data, &scope, as_of, to);
        let breakdown = breakdown(&data, &scope, requested_from, to);

        // Series for the chart, cumulative since `effective_from`.
        let mut series = Vec::with_capacity(twr.series.len());
        if let Some(start) = effective_from {
            for point in &twr.series {
                let mut by_code = BTreeMap::new();
                for code in &available_codes {
                    let value = if point.date > start {
                        let r = data.benchmark(code, start, point.date);
                        r.available
                            .then_some(r.return_rate)
                            .flatten()
                            .map(|rate| pct(rate).to_string())
                    } else {
                        Some("0.00".to_string())
                    };
                    if let Some(value) = value {
                        by_code.insert(code.code().to_string(), value);
                    }
                }
                series.push(SeriesPoint {
                    date: point.date,
                    portfolio_pct: pct(point.cumulative),
                    benchmarks: by_code,
                });
            }
        }

        // Warnings about the data behind the numbers.
        let scoped_accounts = scoped_accounts(&data, &scope, effective_from, to);
        let incomplete: BTreeSet<i64> = scoped_accounts
            .iter()
            .copied()
            .filter(|id| {
                data.reference.accounts.get(id).is_some_and(|a| {
                    match (a.history_complete_since, effective_from) {
                        (None, _) => true,
                        (Some(since), Some(start)) => since > start,
                        (Some(_), None) => false,
                    }
                })
            })
            .collect();
        if !incomplete.is_empty() {
            let names: Vec<String> = incomplete
                .iter()
                .filter_map(|id| data.reference.accounts.get(id).map(|a| a.name.clone()))
                .collect();
            warnings.push(CalcWarning::new(
                "incomplete_history",
                format!(
                    "Histórico incompleto no período para: {}. A rentabilidade pode não refletir operações anteriores ao histórico completo.",
                    names.join(", ")
                ),
            ));
        }
        if let Some(start) = effective_from {
            let present: BTreeSet<Date> = data.snapshot_dates.iter().copied().collect();
            let missing_days = days_without_snapshot(start, to, &present);
            if missing_days > 0 {
                warnings.push(CalcWarning::new(
                    "snapshot_gaps",
                    format!(
                        "{missing_days} dia(s) sem retrato no período; cada passo cobre o intervalo entre retratos."
                    ),
                ));
            }
        }
        if twr.unvalued_flow_steps > 0 {
            warnings.push(CalcWarning::new(
                "flow_unvalued",
                format!(
                    "{} passo(s) com movimentação sem valor de mercado na data; essas posições ficaram fora do passo.",
                    twr.unvalued_flow_steps
                ),
            ));
        }
        if twr.partial_steps > 0 {
            warnings.push(CalcWarning::new(
                "partial_valuation",
                format!(
                    "{} passo(s) com posições sem valor, que ficaram fora da TWR e do resultado para não virar ganho ou perda. A MWR usa os valores totais das pontas e pode ficar distorcida.",
                    twr.partial_steps
                ),
            ));
        }
        if scoped_accounts.iter().any(|id| {
            data.reference
                .accounts
                .get(id)
                .is_some_and(|a| a.tracking_mode == TrackingMode::Balance)
        }) {
            warnings.push(CalcWarning::new(
                "balance_accounts_declared",
                "O recorte inclui contas de saldo: o resultado delas vem dos valores declarados, sem decomposição por ativo.",
            ));
        }

        let end_rows: Vec<&SnapshotPosition> = data
            .rows
            .iter()
            .filter(|r| r.date == to && data.matches(&scope, r.account_id, r.asset_id))
            .collect();
        let quality = quality_from_rows(to, &end_rows, &data.reference, &incomplete);

        Ok(PerformanceGetOutput {
            as_of,
            from: requested_from,
            to,
            effective_from,
            scope,
            start_value: money(twr.start_value),
            end_value: money(twr.end_value),
            net_flows: money(twr.net_flows),
            result: money(twr.result),
            twr_pct: twr_rate.map(pct),
            twr_annualized_pct: twr_rate.and_then(|r| annualize(r, days)).map(pct),
            mwr: MwrOutput {
                status: mwr.status,
                annual_pct: mwr.annual_rate.map(pct),
                period_pct: mwr.period_rate.map(pct),
            },
            real_return_pct,
            benchmarks,
            periods,
            breakdown,
            series,
            warnings,
            quality,
        })
    }
}

fn validate_scope(scope: &PerformanceScope, reference: &Reference) -> Result<(), AppError> {
    let missing = |what: &str| {
        AppError::validation(
            "scope.id",
            format!("O recorte `{what}` exige `scope.id`."),
            "Informe o identificador da classe, conta ou ativo.",
        )
    };
    match (scope.kind, scope.id) {
        (PerformanceScopeKind::Portfolio, _) => Ok(()),
        (PerformanceScopeKind::Class, None) => Err(missing("class")),
        (PerformanceScopeKind::Account, None) => Err(missing("account")),
        (PerformanceScopeKind::Asset, None) => Err(missing("asset")),
        (PerformanceScopeKind::Class, Some(id)) if !reference.classes.contains_key(&id) => {
            Err(AppError::not_found(
                format!("Classe de alocação {id} não encontrada."),
                Vec::new(),
            ))
        }
        (PerformanceScopeKind::Account, Some(id)) if !reference.accounts.contains_key(&id) => Err(
            AppError::not_found(format!("Conta {id} não encontrada."), Vec::new()),
        ),
        (PerformanceScopeKind::Asset, Some(id)) if !reference.assets.contains_key(&id) => Err(
            AppError::not_found(format!("Ativo {id} não encontrado."), Vec::new()),
        ),
        _ => Ok(()),
    }
}

/// Benchmark of the active policy, when recognized. An unrecognized value adds the
/// `policy_benchmark_unrecognized` warning.
fn policy_benchmark(
    store: &dyn StoreRead,
    warnings: &mut Vec<CalcWarning>,
) -> Result<Option<BenchmarkCode>, AppError> {
    let Some(policy) = store.get_active_policy()? else {
        return Ok(None);
    };
    let raw = policy
        .rules
        .benchmark
        .as_deref()
        .map(str::trim)
        .unwrap_or("");
    if raw.is_empty() {
        return Ok(None);
    }
    let parsed = parse_policy_benchmark(raw);
    if parsed.is_none() {
        warnings.push(CalcWarning::new(
            "policy_benchmark_unrecognized",
            format!(
                "A referência da política (`{raw}`) não está no formato reconhecido: CDI, IPCA, IBOV, USD, US_EQUITY_BRL ou IPCA+<taxa>%."
            ),
        ));
    }
    Ok(parsed)
}

/// Resolves the benchmark list. `None` stands for `IPCA_PLUS` without a policy rate.
fn requested_benchmarks(
    requested: Option<&[String]>,
    policy: Option<&BenchmarkCode>,
) -> Result<Vec<Option<BenchmarkCode>>, AppError> {
    let policy_rate = match policy {
        Some(BenchmarkCode::IpcaPlus { real_rate }) => Some(*real_rate),
        _ => None,
    };
    let mut out: Vec<Option<BenchmarkCode>> = Vec::new();
    match requested {
        Some(list) if !list.is_empty() => {
            for raw in list {
                let code = parse_benchmark_code(raw, policy_rate);
                if code.is_none() && !raw.trim().eq_ignore_ascii_case("IPCA_PLUS") {
                    return Err(AppError::validation(
                        "benchmarks",
                        format!("Referência desconhecida: '{raw}'."),
                        "Use CDI, IPCA, IPCA_PLUS, IBOV, USD ou US_EQUITY_BRL.",
                    ));
                }
                if !out.contains(&code) {
                    out.push(code);
                }
            }
        }
        _ => {
            out.push(Some(BenchmarkCode::Cdi));
            out.push(Some(BenchmarkCode::Ipca));
            if let Some(code) = policy
                && !out.contains(&Some(code.clone()))
            {
                out.push(Some(code.clone()));
            }
        }
    }
    Ok(out)
}

fn unavailable_item(code: &str, label: String, note: &str) -> BenchmarkItem {
    BenchmarkItem {
        code: code.to_string(),
        label,
        available: false,
        return_pct: None,
        difference_pp: None,
        coverage_to: None,
        note: Some(note.to_string()),
    }
}

fn benchmark_item(result: &BenchmarkResult, twr: Option<Decimal>) -> BenchmarkItem {
    let difference_pp = match (twr, result.return_rate, result.available) {
        (Some(t), Some(b), true) => Some(pct(t - b)),
        _ => None,
    };
    BenchmarkItem {
        code: result.code.clone(),
        label: result.label.clone(),
        available: result.available,
        return_pct: result.return_rate.map(pct),
        difference_pp,
        coverage_to: result.coverage_to,
        note: result.note.clone(),
    }
}

/// Table by standard period. A period that starts before the first snapshot (other than
/// `inception`) has no numbers: computing it from a later date would mislabel it.
fn period_rows(
    data: &PerformanceData,
    scope: &PerformanceScope,
    as_of: Date,
    to: Date,
) -> Vec<PeriodRow> {
    let first_snapshot = data.snapshot_dates.first().copied();
    PerformancePeriod::STANDARD
        .iter()
        .map(|&p| {
            let from_p = resolve_period_from(p, as_of, None);
            let covered = match (from_p, first_snapshot) {
                (Some(f), Some(first)) => f >= first,
                (None, Some(_)) => true,
                _ => false,
            };
            if !covered || as_of != to {
                return PeriodRow {
                    period: p,
                    from: from_p,
                    to: as_of,
                    twr_pct: None,
                    cdi_pct: None,
                    ipca_pct: None,
                    real_return_pct: None,
                };
            }
            let (start, twr, _) = data.scope_slice(scope, from_p, as_of);
            let (cdi, ipca) = match start {
                Some(start) => {
                    let cdi = data.benchmark(&BenchmarkCode::Cdi, start, as_of);
                    let ipca = data.benchmark(&BenchmarkCode::Ipca, start, as_of);
                    (
                        cdi.available.then_some(cdi.return_rate).flatten(),
                        (ipca.available && !ipca.partial)
                            .then_some(ipca.return_rate)
                            .flatten(),
                    )
                }
                None => (None, None),
            };
            PeriodRow {
                period: p,
                from: start,
                to: as_of,
                twr_pct: twr.twr.map(pct),
                cdi_pct: cdi.map(pct),
                ipca_pct: ipca.map(pct),
                real_return_pct: match (twr.twr, ipca) {
                    (Some(t), Some(i)) => real_return(t, i).map(pct),
                    _ => None,
                },
            }
        })
        .collect()
}

fn breakdown(
    data: &PerformanceData,
    scope: &PerformanceScope,
    from: Option<Date>,
    to: Date,
) -> PerformanceBreakdown {
    let in_scope: Vec<&SnapshotPosition> = data
        .rows
        .iter()
        .filter(|r| data.matches(scope, r.account_id, r.asset_id))
        .collect();
    let class_ids: BTreeSet<i64> = in_scope
        .iter()
        .filter_map(|r| data.class_of(r.asset_id))
        .collect();
    let account_ids: BTreeSet<i64> = in_scope.iter().map(|r| r.account_id).collect();

    let row = |id: i64, name: String, sub: PerformanceScope| {
        let (_, twr, _) = data.slice(
            |account, asset| {
                data.matches(scope, account, asset) && data.matches(&sub, account, asset)
            },
            from,
            to,
        );
        let mut warnings = Vec::new();
        if twr.partial_steps > 0 {
            warnings.push("partial_valuation".to_string());
        }
        if twr.unvalued_flow_steps > 0 {
            warnings.push("flow_unvalued".to_string());
        }
        SliceRow {
            id,
            name,
            start_value: money(twr.start_value),
            end_value: money(twr.end_value),
            twr_pct: twr.twr.map(pct),
            warnings,
        }
    };

    PerformanceBreakdown {
        by_class: class_ids
            .into_iter()
            .map(|id| {
                let name = data
                    .reference
                    .classes
                    .get(&id)
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                row(
                    id,
                    name,
                    PerformanceScope {
                        kind: PerformanceScopeKind::Class,
                        id: Some(id),
                    },
                )
            })
            .collect(),
        by_account: account_ids
            .into_iter()
            .map(|id| {
                let name = data
                    .reference
                    .accounts
                    .get(&id)
                    .map(|a| a.name.clone())
                    .unwrap_or_default();
                row(
                    id,
                    name,
                    PerformanceScope {
                        kind: PerformanceScopeKind::Account,
                        id: Some(id),
                    },
                )
            })
            .collect(),
    }
}

fn scoped_accounts(
    data: &PerformanceData,
    scope: &PerformanceScope,
    from: Option<Date>,
    to: Date,
) -> BTreeSet<i64> {
    let mut out: BTreeSet<i64> = data
        .rows
        .iter()
        .filter(|r| from.is_none_or(|f| r.date >= f) && r.date <= to)
        .filter(|r| data.matches(scope, r.account_id, r.asset_id))
        .map(|r| r.account_id)
        .collect();
    if let (PerformanceScopeKind::Account, Some(id)) = (scope.kind, scope.id) {
        out.insert(id);
    }
    out
}

// ============================================================================
// income_get
// ============================================================================

/// Parâmetros de `income_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IncomeGetInput {
    /// Data de referência dos números de 12 meses e do custo e valor atuais; padrão: hoje.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
    /// Início da janela (inclusivo); padrão: 12 meses antes de `to`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Fim da janela (inclusivo); padrão `as_of`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Só proventos desta conta.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Só proventos deste ativo.
    #[serde(default)]
    pub asset_id: Option<i64>,
    /// Só proventos de ativos desta classe de alocação.
    #[serde(default)]
    pub allocation_class_id: Option<i64>,
}

/// Bruto e líquido de um tipo de provento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IncomeTypeRow {
    /// `dividend`, `jcp`, `fund_distribution`, `interest` ou `lending_fee`.
    #[serde(rename = "type")]
    pub entry_type: EntryType,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub gross: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net: Decimal,
}

/// Proventos de um mês.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IncomeMonthRow {
    /// `AAAA-MM`.
    pub month: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub gross: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net: Decimal,
    pub by_type: Vec<IncomeTypeRow>,
}

/// Proventos de um ativo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetIncomeRow {
    /// Ativo pagador; nulo para juros sem ativo.
    #[serde(default)]
    pub asset_id: Option<i64>,
    #[serde(default)]
    pub symbol: Option<String>,
    pub name: String,
    #[serde(default)]
    pub class_code: Option<String>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub gross: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net: Decimal,
    /// Renda líquida em (as_of − 12 meses, as_of].
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub income_12m: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub cost_brl: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub value_brl: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub yield_on_cost_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub yield_on_value_pct: Option<Decimal>,
}

/// Proventos de uma classe de alocação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClassIncomeRow {
    #[serde(default)]
    pub allocation_class_id: Option<i64>,
    #[serde(default)]
    pub class_code: Option<String>,
    pub name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub gross: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub income_12m: Decimal,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub yield_on_cost_pct: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub yield_on_value_pct: Option<Decimal>,
}

/// Saída de `income_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IncomeGetOutput {
    #[schemars(with = "String")]
    pub as_of: Date,
    #[schemars(with = "String")]
    pub from: Date,
    #[schemars(with = "String")]
    pub to: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_gross: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_net: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_withheld: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub income_12m: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub monthly_avg_12m: Decimal,
    /// Menos de 12 meses de histórico completo nas contas consideradas.
    pub low_confidence_average: bool,
    pub by_month: Vec<IncomeMonthRow>,
    pub by_asset: Vec<AssetIncomeRow>,
    pub by_class: Vec<ClassIncomeRow>,
    pub warnings: Vec<CalcWarning>,
    pub quality: QualityBlock,
}

pub struct IncomeGet;

impl Capability for IncomeGet {
    const NAME: &'static str = "income_get";
    const TITLE: &'static str = "Proventos recebidos";
    const DESCRIPTION: &'static str = "Soma os proventos e juros recebidos (`dividend`, `jcp`, `fund_distribution`, `interest`, `lending_fee`) numa janela (padrão: 12 meses até `as_of`), em reais, com bruto, líquido e imposto retido, por mês e tipo, por ativo e por classe, a renda dos últimos 12 meses, a média mensal e o rendimento sobre o custo e sobre o valor atuais. Filtra por conta, ativo ou classe. Não apura imposto e não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 4;

    type Input = IncomeGetInput;
    type Output = IncomeGetOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let as_of = ctx.effective_as_of();
        let to = input.to.unwrap_or(as_of);
        let invalid = |e: jiff::Error| AppError::internal("income-date", format!("{e}"));
        let from = match input.from {
            Some(from) => from,
            None => to
                .checked_sub(12.months())
                .and_then(|d| d.tomorrow())
                .map_err(invalid)?,
        };
        if from > to {
            return Err(AppError::validation(
                "from",
                format!("A data inicial ({from}) não pode ser posterior à data final ({to})."),
                "Ajuste `from` e `to`.",
            ));
        }
        let twelve_months_ago = as_of.checked_sub(12.months()).map_err(invalid)?;

        let reference = load_reference(store, to.max(as_of))?;
        if let Some(id) = input.account_id
            && !reference.accounts.contains_key(&id)
        {
            return Err(AppError::not_found(
                format!("Conta {id} não encontrada."),
                Vec::new(),
            ));
        }
        if let Some(id) = input.asset_id
            && !reference.assets.contains_key(&id)
        {
            return Err(AppError::not_found(
                format!("Ativo {id} não encontrado."),
                Vec::new(),
            ));
        }
        if let Some(id) = input.allocation_class_id
            && !reference.classes.contains_key(&id)
        {
            return Err(AppError::not_found(
                format!("Classe de alocação {id} não encontrada."),
                Vec::new(),
            ));
        }

        let keep = |account_id: i64, asset_id: Option<i64>| {
            input.account_id.is_none_or(|id| id == account_id)
                && input.asset_id.is_none_or(|id| Some(id) == asset_id)
                && input.allocation_class_id.is_none_or(|id| {
                    asset_id.and_then(|a| reference.class_by_asset.get(&a).copied()) == Some(id)
                })
        };

        let entries: Vec<LedgerEntry> = store
            .list_income_entries(Some(from.min(twelve_months_ago)), Some(to.max(as_of)))?
            .into_iter()
            .filter(|e| keep(e.account_id, e.asset_id))
            .collect();
        let (items, unconverted) =
            collect_income_items(&entries, &reference.fx_rates, &reference.calendar);

        // Current cost and value per asset, within the filter.
        let evaluated = evaluate_as_of(store, as_of)?;
        let mut cost_by_asset: BTreeMap<i64, Decimal> = BTreeMap::new();
        let mut value_by_asset: BTreeMap<i64, Decimal> = BTreeMap::new();
        let mut missing_value: BTreeSet<i64> = BTreeSet::new();
        let mut held = Vec::new();
        for ev in &evaluated.evaluations {
            if !keep(ev.account_id, Some(ev.asset_id)) || ev.quantity.is_zero() {
                continue;
            }
            held.push(ev);
            if let Some(cost) = ev.total_cost_brl {
                *cost_by_asset.entry(ev.asset_id).or_insert(Decimal::ZERO) += cost;
            }
            match ev.value_brl {
                Some(value) => *value_by_asset.entry(ev.asset_id).or_insert(Decimal::ZERO) += value,
                None => {
                    missing_value.insert(ev.asset_id);
                }
            }
        }
        for asset_id in &missing_value {
            value_by_asset.remove(asset_id);
        }

        let summary = summarize_income(&IncomeSummaryInput {
            items: &items,
            from,
            to,
            as_of,
            cost_by_asset: &cost_by_asset,
            value_by_asset: &value_by_asset,
            class_by_asset: &reference.class_by_asset,
        });

        // Accounts considered: the filtered one, or those with income or positions.
        let mut accounts: BTreeSet<i64> = entries.iter().map(|e| e.account_id).collect();
        accounts.extend(held.iter().map(|e| e.account_id));
        if let Some(id) = input.account_id {
            accounts.insert(id);
        }
        let incomplete: BTreeSet<i64> = accounts
            .iter()
            .copied()
            .filter(|id| {
                reference.accounts.get(id).is_some_and(|a| {
                    a.history_complete_since
                        .is_none_or(|since| since > twelve_months_ago)
                })
            })
            .collect();
        let low_confidence_average = !incomplete.is_empty();

        let mut warnings = Vec::new();
        if low_confidence_average {
            let names: Vec<String> = incomplete
                .iter()
                .filter_map(|id| reference.accounts.get(id).map(|a| a.name.clone()))
                .collect();
            warnings.push(CalcWarning::new(
                "incomplete_history",
                format!(
                    "Menos de 12 meses de histórico completo em: {}. A média mensal tem baixa confiança.",
                    names.join(", ")
                ),
            ));
        }
        if unconverted > 0 {
            warnings.push(CalcWarning::new(
                "income_unconverted",
                format!(
                    "{unconverted} provento(s) em moeda estrangeira sem câmbio registrado nem PTAX da data ficaram fora da soma."
                ),
            ));
        }

        let class_code = |class_id: Option<i64>| {
            class_id
                .and_then(|id| reference.classes.get(&id))
                .map(|c| c.code.clone())
        };
        let by_month = summary
            .by_month
            .iter()
            .map(|m| IncomeMonthRow {
                month: m.month.clone(),
                gross: money(m.gross),
                net: money(m.net),
                by_type: m
                    .by_type
                    .iter()
                    .map(|t| IncomeTypeRow {
                        entry_type: t.entry_type,
                        gross: money(t.gross),
                        net: money(t.net),
                    })
                    .collect(),
            })
            .collect();
        let mut by_asset: Vec<AssetIncomeRow> = summary
            .by_asset
            .iter()
            .map(|row| {
                let asset = row.asset_id.and_then(|id| reference.assets.get(&id));
                AssetIncomeRow {
                    asset_id: row.asset_id,
                    symbol: asset.and_then(|a| a.symbol.clone()),
                    name: asset
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| "Juros sem ativo".to_string()),
                    class_code: class_code(
                        row.asset_id
                            .and_then(|id| reference.class_by_asset.get(&id).copied()),
                    ),
                    gross: money(row.gross),
                    net: money(row.net),
                    income_12m: money(row.income_12m),
                    cost_brl: row.cost_brl.map(money),
                    value_brl: row.value_brl.map(money),
                    yield_on_cost_pct: row.yield_on_cost.map(pct),
                    yield_on_value_pct: row.yield_on_value.map(pct),
                }
            })
            .collect();
        by_asset.sort_by(|a, b| {
            b.income_12m
                .cmp(&a.income_12m)
                .then_with(|| a.name.cmp(&b.name))
        });
        let by_class = summary
            .by_class
            .iter()
            .map(|row| ClassIncomeRow {
                allocation_class_id: row.allocation_class_id,
                class_code: class_code(row.allocation_class_id),
                name: row
                    .allocation_class_id
                    .and_then(|id| reference.classes.get(&id))
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| "Sem classe".to_string()),
                gross: money(row.gross),
                net: money(row.net),
                income_12m: money(row.income_12m),
                yield_on_cost_pct: row.yield_on_cost.map(pct),
                yield_on_value_pct: row.yield_on_value.map(pct),
            })
            .collect();

        let mut quality = QualityBlock::empty(as_of);
        for ev in &held {
            let (Some(account), Some(asset)) = (
                reference.accounts.get(&ev.account_id),
                reference.assets.get(&ev.asset_id),
            ) else {
                continue;
            };
            let issue = |reason: &str| QualityIssue {
                account_id: account.id,
                account_name: account.name.clone(),
                asset_id: Some(asset.id),
                asset_name: Some(asset.name.clone()),
                last_date: ev.data_date,
                age_days: ev.age_days,
                threshold_days: Some(ev.threshold_days),
                reason: reason.to_string(),
            };
            match (ev.freshness, ev.value_brl) {
                (FreshnessStatus::Missing, _) | (_, None) => quality.missing.push(issue(
                    "Posição sem valor: o rendimento sobre o valor deste ativo não é calculado.",
                )),
                (FreshnessStatus::Stale, Some(_)) => {
                    quality.stale.push(issue("Valor desatualizado."));
                }
                (FreshnessStatus::Fresh, Some(_)) => {}
            }
            if let Some(d) = ev.data_date {
                quality.record_data_date(d);
            }
        }
        for id in &incomplete {
            if let Some(account) = reference.accounts.get(id) {
                quality.incomplete_history.push(incomplete_issue(
                    account,
                    "Histórico completo não cobre os últimos 12 meses.".to_string(),
                ));
            }
        }

        Ok(IncomeGetOutput {
            as_of,
            from,
            to,
            total_gross: money(summary.total_gross),
            total_net: money(summary.total_net),
            total_withheld: money(summary.total_withheld),
            income_12m: money(summary.income_12m),
            monthly_avg_12m: money(summary.monthly_avg_12m),
            low_confidence_average,
            by_month,
            by_asset,
            by_class,
            warnings,
            quality,
        })
    }
}

// ============================================================================
// networth_change_get
// ============================================================================

/// Período da decomposição.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangePeriod {
    Day,
    #[default]
    Month,
    Year,
    Custom,
}

/// Parâmetros de `networth_change_get`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworthChangeGetInput {
    /// Data de referência; padrão: hoje.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
    /// `day`, `month` (padrão), `year` ou `custom`.
    #[serde(default)]
    pub period: Option<ChangePeriod>,
    /// Retrato de partida do período `custom`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Retrato de chegada do período `custom`; padrão `as_of`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
}

/// As cinco parcelas da variação do patrimônio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangeComponents {
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub net_contributions: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub asset_result: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub fx_effect: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub revaluation: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cash_change: Decimal,
}

/// Saída de `networth_change_get`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworthChangeGetOutput {
    #[schemars(with = "String")]
    pub from: Date,
    #[schemars(with = "String")]
    pub to: Date,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub start_net_worth: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub end_net_worth: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub change: Option<Decimal>,
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub change_pct: Option<Decimal>,
    /// Parcelas; nulo quando falta um dos retratos.
    #[serde(default)]
    pub components: Option<ChangeComponents>,
    pub available: bool,
    /// Motivo quando `available` é falso.
    #[serde(default)]
    pub reason: Option<String>,
    pub warnings: Vec<CalcWarning>,
    pub quality: QualityBlock,
}

pub struct NetworthChangeGet;

impl Capability for NetworthChangeGet {
    const NAME: &'static str = "networth_change_get";
    const TITLE: &'static str = "Decomposição da variação do patrimônio";
    const DESCRIPTION: &'static str = "Decompõe a variação do patrimônio total entre dois retratos diários (`day`, `month`, `year` ou `custom`) em aportes líquidos, resultado dos ativos sem câmbio, variação cambial, reavaliação de imóveis e veículos e variação do caixa; a soma das parcelas é exatamente a variação. Sem um dos retratos, nada é calculado e a resposta diz o motivo. Use para saber se o patrimônio cresceu por aporte ou por rendimento; para a rentabilidade, use `performance_get`. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 4;

    type Input = NetworthChangeGetInput;
    type Output = NetworthChangeGetOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let as_of = ctx.effective_as_of();
        let period = input.period.unwrap_or_default();
        let to = match period {
            ChangePeriod::Custom => input.to.unwrap_or(as_of),
            _ => as_of,
        };
        let invalid = |e: jiff::Error| AppError::internal("change-date", format!("{e}"));
        let from = match period {
            ChangePeriod::Day => to.yesterday().map_err(invalid)?,
            ChangePeriod::Month => to.first_of_month().yesterday().map_err(invalid)?,
            ChangePeriod::Year => to.first_of_year().yesterday().map_err(invalid)?,
            ChangePeriod::Custom => input.from.ok_or_else(|| {
                AppError::validation(
                    "from",
                    "O período `custom` exige a data de partida `from`.",
                    "Informe `from` (AAAA-MM-DD) ou escolha outro período.",
                )
            })?,
        };
        if from >= to {
            return Err(AppError::validation(
                "from",
                format!("A data de partida ({from}) precisa ser anterior à de chegada ({to})."),
                "Ajuste `from` e `to`.",
            ));
        }

        let reference = load_reference(store, to)?;
        let snapshot_dates: BTreeSet<Date> = store
            .list_portfolio_snapshots(&SnapshotFilter {
                from: Some(from),
                to: Some(to),
            })?
            .into_iter()
            .map(|s| s.date)
            .collect();
        let rows = store.list_snapshot_positions_range(from, to)?;
        let mut rows_by_date: BTreeMap<Date, Vec<SnapshotPosition>> =
            snapshot_dates.iter().map(|d| (*d, Vec::new())).collect();
        for row in &rows {
            if let Some(day) = rows_by_date.get_mut(&row.date) {
                day.push(row.clone());
            }
        }

        let end_rows: Vec<&SnapshotPosition> = rows.iter().filter(|r| r.date == to).collect();
        let quality = quality_from_rows(to, &end_rows, &reference, &BTreeSet::new());
        let mut warnings = Vec::new();

        let missing_snapshot = match (snapshot_dates.contains(&from), snapshot_dates.contains(&to))
        {
            (true, true) => None,
            (false, true) => Some(format!("Não há retrato de partida em {}.", br(from))),
            (true, false) => Some(format!("Não há retrato de chegada em {}.", br(to))),
            (false, false) => Some(format!(
                "Não há retratos em {} nem em {}.",
                br(from),
                br(to)
            )),
        };
        if let Some(reason) = missing_snapshot {
            return Ok(NetworthChangeGetOutput {
                from,
                to,
                start_net_worth: None,
                end_net_worth: None,
                change: None,
                change_pct: None,
                components: None,
                available: false,
                reason: Some(reason),
                warnings,
                quality,
            });
        }

        let unvalued_ends = rows
            .iter()
            .filter(|r| r.date == from || r.date == to)
            .filter(|r| r.value_brl.is_none() && !r.quantity.value().is_zero())
            .count();
        if unvalued_ends > 0 {
            warnings.push(CalcWarning::new(
                "partial_valuation",
                format!(
                    "{unvalued_ends} posição(ões) sem valor no retrato de partida ou de chegada contam como zero naquela ponta: o valor que elas ganham ou perdem no período entra no resultado dos ativos."
                ),
            ));
        }
        let missing_days = days_without_snapshot(from, to, &snapshot_dates);
        if missing_days > 0 {
            warnings.push(CalcWarning::new(
                "snapshot_gaps",
                format!(
                    "{missing_days} dia(s) sem retrato no período; a variação cambial cobre os intervalos entre retratos."
                ),
            ));
        }

        let unit_values = unit_values_from_rows(&rows);
        let flows = compute_performance_flows(
            &reference.entries,
            &FlowContext {
                accounts: &reference.accounts,
                assets: &reference.assets,
                unit_values: &unit_values,
                fx_rates: &reference.fx_rates,
                calendar: &reference.calendar,
            },
            from,
            to,
        );
        let unvalued = flows.iter().filter(|f| f.amount_brl.is_none()).count();
        if unvalued > 0 {
            warnings.push(CalcWarning::new(
                "flow_unvalued",
                format!(
                    "{unvalued} movimentação(ões) sem valor de mercado na data ficaram fora dos aportes e entram no resultado."
                ),
            ));
        }
        let decomposition = decompose_networth_change(
            &rows_by_date,
            &flows,
            &reference.assets,
            &reference.fx_rates,
            &reference.calendar,
            from,
            to,
        )
        .ok_or_else(|| {
            AppError::internal(
                "change-decomposition",
                "Os dois retratos existem, mas a decomposição não pôde ser calculada.",
            )
        })?;

        let change_pct = (decomposition.start_net_worth > Decimal::ZERO)
            .then(|| decomposition.change / decomposition.start_net_worth)
            .map(pct);
        Ok(NetworthChangeGetOutput {
            from,
            to,
            start_net_worth: Some(money(decomposition.start_net_worth)),
            end_net_worth: Some(money(decomposition.end_net_worth)),
            change: Some(money(decomposition.change)),
            change_pct,
            components: Some(ChangeComponents {
                net_contributions: money(decomposition.net_contributions),
                asset_result: money(decomposition.asset_result),
                fx_effect: money(decomposition.fx_effect),
                revaluation: money(decomposition.revaluation),
                cash_change: money(decomposition.cash_change),
            }),
            available: true,
            reason: None,
            warnings,
            quality,
        })
    }
}
