use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::{TimeZone, offset};
use pfip_domain::chain::Network;
use pfip_domain::{
    Account, AccountKind, AccountStatus, AlertCondition, AlertKind, AlertSeverity, AlertStatus,
    AlertSubjectKind, AllocationClass, Asset, AssetKind, AssetKindClass, AssetStatus, Currency,
    EntryType, FxRate, Goal, GoalKind, GoalStatus, Holding, Holiday, IndexValue, Institution,
    InstitutionKind, Jurisdiction, LedgerEntry, LiveAlert, Lot, NewLedgerEntry, NewWalletReading,
    PolicyRules, PortfolioSnapshot, Position, Price, ReprocessedState, SnapshotPosition,
    TrackingMode, Valuation, ValuationSource, WalletReading,
};
use pfip_tax::{AssessmentRow, TaxCategory};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capability::Level;
use crate::context::TokenProfile;
use crate::error::AppError;

// ============================================================================
// Clock port
// ============================================================================

/// Injectable clock port. Never read wall-clock time directly in domain/app logic.
pub trait Clock: Send + Sync {
    /// Current UTC timestamp.
    fn now_utc(&self) -> Timestamp;

    /// Current UTC timestamp formatted as `YYYY-MM-DDTHH:MM:SSZ` for database storage.
    fn now_utc_iso(&self) -> String {
        self.now_utc().strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
    }

    /// Current civil date in `America/Sao_Paulo`.
    fn today_sao_paulo(&self) -> Date {
        let tz = TimeZone::get("America/Sao_Paulo").unwrap_or_else(|_| TimeZone::fixed(offset(-3)));
        tz.to_datetime(self.now_utc()).date()
    }
}

/// Real system clock backed by OS time.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_utc(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// Deterministic fixed clock for tests and simulations.
#[derive(Debug, Clone)]
pub struct FixedClock {
    now: Timestamp,
}

impl FixedClock {
    pub fn new(now: Timestamp) -> Self {
        Self { now }
    }

    /// Creates a fixed clock at `YYYY-MM-DDT12:00:00Z` (same civil date in UTC and `America/Sao_Paulo`).
    pub fn from_date(date: Date) -> Self {
        let dt = date.at(12, 0, 0, 0);
        let now = TimeZone::UTC
            .to_timestamp(dt)
            .expect("valid fixed UTC datetime at noon");
        Self { now }
    }

    /// Returns a new clock advanced by the given number of seconds.
    pub fn advance_secs(&self, secs: i64) -> Self {
        let dur = jiff::SignedDuration::from_secs(secs);
        Self {
            now: self
                .now
                .checked_add(dur)
                .expect("fixed clock timestamp within bounds"),
        }
    }
}

impl Clock for FixedClock {
    fn now_utc(&self) -> Timestamp {
        self.now
    }
}

// ============================================================================
// Store DTOs and Filters
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInstitution {
    pub name: String,
    pub kind: InstitutionKind,
    pub country: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInstitution {
    pub id: i64,
    pub name: String,
    pub kind: InstitutionKind,
    pub country: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstitutionFilter {
    pub kind: Option<InstitutionKind>,
    pub country: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAccount {
    pub institution_id: i64,
    pub name: String,
    pub kind: AccountKind,
    pub tracking_mode: TrackingMode,
    pub jurisdiction: Jurisdiction,
    pub currency: Currency,
    pub status: AccountStatus,
    pub history_complete_since: Option<Date>,
    pub synthetic_asset_id: Option<i64>,
    pub external_refs: Value,
    pub notes: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateAccount {
    pub id: i64,
    pub institution_id: i64,
    pub name: String,
    pub kind: AccountKind,
    pub tracking_mode: TrackingMode,
    pub jurisdiction: Jurisdiction,
    pub currency: Currency,
    pub status: AccountStatus,
    pub history_complete_since: Option<Date>,
    pub synthetic_asset_id: Option<i64>,
    pub external_refs: Value,
    pub notes: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountFilter {
    pub institution_id: Option<i64>,
    pub status: Option<AccountStatus>,
    pub tracking_mode: Option<TrackingMode>,
    pub jurisdiction: Option<Jurisdiction>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAsset {
    pub kind: AssetKind,
    pub symbol: Option<String>,
    pub name: String,
    pub currency: Currency,
    pub identifiers: Value,
    pub terms: Value,
    pub reserved: bool,
    pub price_source: Option<String>,
    pub status: AssetStatus,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateAsset {
    pub id: i64,
    pub kind: AssetKind,
    pub symbol: Option<String>,
    pub name: String,
    pub currency: Currency,
    pub identifiers: Value,
    pub terms: Value,
    pub reserved: bool,
    pub price_source: Option<String>,
    pub status: AssetStatus,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetFilter {
    pub query: Option<String>,
    pub kind: Option<AssetKind>,
    pub status: Option<AssetStatus>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertLedgerEntry {
    pub entry: NewLedgerEntry,
    pub sequence: i64,
    pub fingerprint: String,
    pub created_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateLedgerEntryFields {
    pub id: i64,
    pub date: Date,
    pub settlement_date: Option<Date>,
    pub quantity: Option<Decimal>,
    pub unit_price: Option<Decimal>,
    pub gross_amount: Option<Decimal>,
    pub fees: Option<Decimal>,
    pub tax_withheld: Option<Decimal>,
    pub net_amount: Decimal,
    pub fx_rate: Option<Decimal>,
    pub notes: Option<String>,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryFilter {
    pub account_id: Option<i64>,
    pub asset_id: Option<i64>,
    pub entry_type: Option<EntryType>,
    pub from: Option<Date>,
    pub to: Option<Date>,
    pub include_voided: bool,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewValuation {
    pub account_id: i64,
    pub asset_id: i64,
    pub date: Date,
    pub amount: Decimal,
    pub currency: Currency,
    pub fx_rate: Option<Decimal>,
    pub source: ValuationSource,
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValuationFilter {
    pub account_id: Option<i64>,
    pub asset_id: Option<i64>,
    pub from: Option<Date>,
    pub to: Option<Date>,
    pub include_voided: bool,
    pub limit: usize,
    pub offset: usize,
}

/// Persisted audit log row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuditEntry {
    /// Identificador único do registro de auditoria.
    pub id: i64,
    /// Instante UTC em que a operação foi executada (`AAAA-MM-DDTHH:MM:SSZ`).
    pub at: String,
    /// Autor da operação (nome do token, `dashboard`, `cli` ou `system:<rotina>`).
    pub actor: String,
    /// Nome da capacidade executada.
    pub capability: String,
    /// Nível da capacidade (`read`, `reversible`, `sensitive`).
    pub level: Level,
    /// Entrada JSON recebida pela capacidade.
    pub input: Value,
    /// Efeito estruturado (antes e depois) da operação.
    pub effect: Value,
    /// Motivo informado pelo usuário ou agente, quando aplicável.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Identificador do registro de auditoria que esta operação desfez.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undoes_id: Option<i64>,
    /// Identificador do registro de auditoria que desfez esta operação.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone_by_id: Option<i64>,
    /// Nome do ponto de restauração associado, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_point: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAuditEntry {
    pub at: String,
    pub actor: String,
    pub capability: String,
    pub level: Level,
    pub input: Value,
    pub effect: Value,
    pub reason: Option<String>,
    pub undoes_id: Option<i64>,
    pub restore_point: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditFilter {
    pub actor: Option<String>,
    pub capability: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyRecord {
    pub key: String,
    pub actor: String,
    pub capability: String,
    pub result: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ApiToken {
    /// Identificador interno do token.
    pub id: i64,
    /// Nome único do cliente associado ao token.
    pub name: String,
    /// Resumo criptográfico SHA-256 em hexadecimal do token secreto.
    pub token_hash: String,
    /// Perfil de permissão (`full`, `unattended`, `read_only`).
    pub profile: TokenProfile,
    /// Instante UTC de criação.
    pub created_at: String,
    /// Instante UTC do último uso.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    /// Instante UTC de revogação, se revogado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewApiToken {
    pub name: String,
    pub token_hash: String,
    pub profile: TokenProfile,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SettingRecord {
    pub key: String,
    pub value: Value,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SchemaObjectKind {
    Table,
    View,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SchemaColumn {
    /// Nome da coluna.
    pub name: String,
    /// Tipo SQL da coluna no FerrousDB (`INTEGER`, `REAL`, `TEXT`, `BOOLEAN`, `BLOB`).
    pub data_type: String,
    /// Indica se a coluna aceita valor nulo.
    pub nullable: bool,
    /// Descrição do significado da coluna em português.
    pub description: String,
    /// Verdadeiro para colunas auxiliares `_approx` em ponto flutuante (uso exclusivo para ordenação/filtro).
    pub is_approx: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SchemaObject {
    /// Nome da tabela ou visão.
    pub name: String,
    /// Tipo do objeto (`table` ou `view`).
    pub kind: SchemaObjectKind,
    /// Descrição do objeto em português.
    pub description: String,
    /// Colunas expostas pelo objeto.
    pub columns: Vec<SchemaColumn>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DatabaseFile {
    /// Caminho absoluto do arquivo principal, se disponível e permitido.
    pub path: Option<String>,
    /// Tamanho em MB decimais, sem arquivos auxiliares, se disponível.
    pub size_mb: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SqlQueryResult {
    /// Nomes das colunas retornadas pela consulta.
    pub columns: Vec<String>,
    /// Linhas retornadas; valores `BLOB` aparecem como `"<BLOB: N bytes>"`.
    pub rows: Vec<Vec<Value>>,
    /// Indica se a consulta tinha mais linhas além de `max_rows`.
    pub truncated: bool,
    /// Quantidade de linhas retornadas em `rows`.
    pub row_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RestorePointInfo {
    /// Nome único do ponto de restauração.
    pub name: String,
    /// Instante UTC da criação (`AAAA-MM-DDTHH:MM:SSZ`).
    pub created_at: String,
    /// Tamanho aproximado em bytes, quando disponível.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

// ============================================================================
// Phase 1 Store DTOs, Filters, and Market Refresh Port
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertAllocationClass {
    pub id: Option<i64>,
    pub code: String,
    pub name: String,
    pub sort_order: i64,
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertPrice {
    pub asset_id: i64,
    pub date: Date,
    pub close: Decimal,
    pub currency: Currency,
    pub source: String,
    pub collected_at: String,
    pub suspect: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceFilter {
    pub asset_id: Option<i64>,
    pub from: Option<Date>,
    pub to: Option<Date>,
    pub source: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertFxRate {
    pub currency: Currency,
    pub date: Date,
    pub buy: Decimal,
    pub sell: Decimal,
    pub source: String,
    pub collected_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FxFilter {
    pub currency: Option<Currency>,
    pub from: Option<Date>,
    pub to: Option<Date>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertIndexValue {
    pub index_code: String,
    pub date: Date,
    pub value: Decimal,
    pub source: String,
    pub collected_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexFilter {
    pub index_code: Option<String>,
    pub from: Option<Date>,
    pub to: Option<Date>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertHoliday {
    pub calendar: String,
    pub date: Date,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MarketUsageRecord {
    /// Nome da fonte externa (ex.: `brapi`, `coingecko`, `twelvedata`, `bcb`, `cvm`, `tesouro`).
    pub source: String,
    /// Mês de referência no formato `AAAA-MM`.
    pub month: String,
    /// Total de chamadas acumuladas no mês.
    pub calls: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotFilter {
    pub from: Option<Date>,
    pub to: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutineRecord {
    /// Nome único da rotina determinística (ex.: `price_refresh`, `daily_snapshot`).
    pub name: String,
    /// Expressão de agendamento (cron).
    pub schedule: String,
    /// Indica se a rotina está habilitada.
    pub enabled: bool,
    /// Configuração JSON específica da rotina.
    pub config: Value,
    /// Instante UTC da última execução concluída, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<String>,
    /// Instante UTC previsto da próxima execução, quando agendada.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutineRunRecord {
    /// Identificador único da execução.
    pub id: i64,
    /// Nome da rotina executada.
    pub routine: String,
    /// Instante UTC de início.
    pub started_at: String,
    /// Instante UTC de término, quando concluída.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// Situação da execução (`running`, `ok`, `error`).
    pub status: String,
    /// Resumo estruturado JSON do resultado.
    pub summary: Value,
    /// Mensagem de erro em português, quando `status == "error"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DashboardSessionRecord {
    /// Identificador interno da sessão do dashboard.
    pub id: i64,
    /// Hash SHA-256 em hexadecimal do cookie de sessão.
    pub token_hash: String,
    /// Instante UTC de criação.
    pub created_at: String,
    /// Instante UTC da última atividade.
    pub last_seen_at: String,
    /// Instante UTC de expiração por inatividade.
    pub expires_at: String,
    /// Instante UTC de revogação, se encerrada.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DashboardLoginCodeRecord {
    /// Hash SHA-256 em hexadecimal do código de uso único.
    pub code_hash: String,
    /// Instante UTC de geração.
    pub created_at: String,
    /// Instante UTC de expiração (1 minuto após criação).
    pub expires_at: String,
    /// Instante UTC em que o código foi consumido, se usado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_at: Option<String>,
}

/// Non-fatal failure reported by an external market data source during `price_refresh`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MarketRefreshFailure {
    /// Nome da fonte externa que falhou (ex.: `brapi`, `bcb_ptax`, `cvm`).
    pub source: String,
    /// Alvo afetado (código do ativo, moeda ou índice), quando aplicável.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Mensagem em português explicando a falha.
    pub message: String,
}

/// Input passed to [`MarketRefreshPort::refresh`] outside any database transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketRefreshRequest {
    pub as_of: Date,
    pub month: String,
    pub assets: Vec<Asset>,
    pub latest_prices: BTreeMap<i64, Price>,
    pub include_fx: bool,
    /// First date of the PTAX asked for (`price_refresh` `fx_from`): it only widens the default
    /// window of 10 days before `as_of`.
    pub fx_from: Option<Date>,
    pub currencies: Vec<Currency>,
    pub include_indices: bool,
    pub index_codes: Vec<String>,
    /// Stored coverage of each index code: earliest and latest date in `index_value`.
    pub index_coverage: BTreeMap<String, (Date, Date)>,
    /// First portfolio snapshot date: index series are loaded back to it when they start later.
    pub first_snapshot_date: Option<Date>,
    pub current_usage: Vec<MarketUsageRecord>,
}

/// Collected market observations returned by [`MarketRefreshPort::refresh`],
/// subsequently persisted atomically inside a single `Store::with_write` transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarketRefreshBatch {
    pub prices: Vec<UpsertPrice>,
    pub fx_rates: Vec<UpsertFxRate>,
    pub index_values: Vec<UpsertIndexValue>,
    pub holidays: Vec<UpsertHoliday>,
    pub usage_deltas: BTreeMap<String, i64>,
    pub warnings: Vec<String>,
    pub failures: Vec<MarketRefreshFailure>,
}

/// Decoupled asynchronous port for external market data collection (`pfip-market`).
///
/// Always invoked OUTSIDE any database write transaction (`docs/arquitetura/backend.md`).
#[async_trait]
pub trait MarketRefreshPort: Send + Sync {
    async fn refresh(&self, request: &MarketRefreshRequest)
    -> Result<MarketRefreshBatch, AppError>;

    /// Reads a B3 annual quotes file (`COTAHIST`, text or ZIP), keeping spot market quotes of
    /// the trading codes in `symbols` (upper case). Local data: no network.
    fn read_price_history(
        &self,
        _content: &[u8],
        _symbols: &BTreeSet<String>,
    ) -> Result<PriceHistoryFile, AppError> {
        Err(AppError::not_supported(
            None::<&str>,
            "A leitura do arquivo de cotações da B3 não está disponível neste ambiente.",
            "Use o serviço completo (`pfip serve` ou `pfip mcp`), que inclui o leitor do COTAHIST.",
        ))
    }
}

/// One closing quote read from the B3 annual quotes file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceHistoryQuote {
    pub symbol: String,
    pub date: Date,
    pub close: Decimal,
}

/// Content of one B3 annual quotes file, already filtered to the requested codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceHistoryFile {
    pub year: i16,
    pub records_read: usize,
    pub quotes: Vec<PriceHistoryQuote>,
}

/// Default no-op implementation used when no external market provider is wired.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopMarketRefreshPort;

#[async_trait]
impl MarketRefreshPort for NoopMarketRefreshPort {
    async fn refresh(
        &self,
        _request: &MarketRefreshRequest,
    ) -> Result<MarketRefreshBatch, AppError> {
        Ok(MarketRefreshBatch {
            warnings: vec![
                "Nenhuma fonte externa de dados de mercado está configurada neste ambiente."
                    .to_string(),
            ],
            ..MarketRefreshBatch::default()
        })
    }
}

/// Why a notification could not be delivered (`docs/integracoes/notificacoes.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyError {
    /// The channel is rate limiting; retry after the given seconds when it says so.
    RateLimited { retry_after_secs: Option<u64> },
    /// The channel refused the request (invalid token, unknown chat). Retrying does not help
    /// until the configuration changes.
    Rejected {
        status: Option<u16>,
        description: String,
    },
    /// Network or server failure; worth retrying later.
    Transport(String),
}

impl std::fmt::Display for NotifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RateLimited { retry_after_secs } => match retry_after_secs {
                Some(secs) => write!(f, "limite de envio atingido; tentar de novo em {secs} s"),
                None => f.write_str("limite de envio atingido"),
            },
            Self::Rejected {
                status,
                description,
            } => match status {
                Some(code) => write!(f, "envio recusado ({code}): {description}"),
                None => write!(f, "envio recusado: {description}"),
            },
            Self::Transport(detail) => write!(f, "falha de comunicação: {detail}"),
        }
    }
}

/// Outbound-only notification channel (`pfip-notify`). The platform never receives messages
/// through it.
#[async_trait]
pub trait Notifier: Send + Sync {
    /// Channel name stored in `notification.channel` (`"telegram"`).
    fn channel(&self) -> &'static str;

    /// Sends one plain-text message, already within the channel's size limit.
    async fn send(&self, text: &str) -> Result<(), NotifyError>;

    /// Checks the credentials without sending a message (Telegram `getMe`).
    async fn check(&self) -> Result<(), NotifyError>;
}

fn phase1_write_not_supported() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "Operação ainda não implementada neste armazenamento.",
        "Atualize a implementação do armazenamento para a Fase 1.",
    )
}

fn phase2_write_not_supported() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "Operação de importação ainda não implementada neste armazenamento.",
        "Atualize a implementação do armazenamento para a Fase 2.",
    )
}

fn phase6_write_not_supported() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "Operação de metas, estresse ou cenários ainda não implementada neste armazenamento.",
        "Atualize a implementação do armazenamento para a Fase 6.",
    )
}

fn phase5_write_not_supported() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "Operação de alertas ou notificações ainda não implementada neste armazenamento.",
        "Atualize a implementação do armazenamento para a Fase 5.",
    )
}

fn phase3_write_not_supported() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "Operação de alocação, fluxo de caixa ou memória ainda não implementada neste armazenamento.",
        "Atualize a implementação do armazenamento para a Fase 3.",
    )
}

fn default_json_object() -> Value {
    Value::Object(serde_json::Map::new())
}

// ============================================================================
// Phase 2 Store DTOs, Filters, Search, and ImporterPort
// ============================================================================

/// Kind of original source document stored in `document`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocumentKind {
    /// Planilha ou extrato de posição (ex.: Posição B3).
    PositionStatement,
    /// Nota de corretagem ou planilha de negociação (ex.: Negociação B3).
    TradeStatement,
    /// Extrato de movimentações e proventos (ex.: Movimentação B3).
    MovementStatement,
    /// Informe de rendimentos anual.
    IncomeReport,
    /// Relatório ou declaração fiscal.
    TaxReport,
    /// Extrato de saldo de conta bancária ou reserva.
    BalanceStatement,
    /// Outro documento de origem.
    #[default]
    Other,
    /// Dados lidos de uma conexão automática (o retrato da API da Coinbase).
    ConnectionData,
}

impl DocumentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PositionStatement => "position_statement",
            Self::TradeStatement => "trade_statement",
            Self::MovementStatement => "movement_statement",
            Self::IncomeReport => "income_report",
            Self::TaxReport => "tax_report",
            Self::BalanceStatement => "balance_statement",
            Self::Other => "other",
            Self::ConnectionData => "connection_data",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "position_statement" => Some(Self::PositionStatement),
            "trade_statement" => Some(Self::TradeStatement),
            "movement_statement" => Some(Self::MovementStatement),
            "income_report" => Some(Self::IncomeReport),
            "tax_report" => Some(Self::TaxReport),
            "balance_statement" => Some(Self::BalanceStatement),
            "other" => Some(Self::Other),
            "connection_data" => Some(Self::ConnectionData),
            _ => None,
        }
    }
}

/// Persisted source document metadata (never carries raw binary BLOB bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentRecord {
    /// Identificador único do documento.
    pub id: i64,
    /// Resumo criptográfico SHA-256 em hexadecimal do conteúdo original.
    pub sha256: String,
    /// Nome original do arquivo.
    pub filename: String,
    /// Tipo MIME do arquivo.
    pub mime: String,
    /// Tamanho original em bytes.
    pub size_bytes: i64,
    /// Texto extraído para busca e leitura, quando disponível.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Classificação do documento.
    pub kind: DocumentKind,
    /// Conta associada, quando o documento refere-se a uma única conta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<i64>,
    /// Data inicial do período coberto pelo documento (`AAAA-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub period_start: Option<Date>,
    /// Data final do período coberto pelo documento (`AAAA-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub period_end: Option<Date>,
    /// Autor que registrou o documento.
    pub registered_by: String,
    /// Instante UTC de registro (`AAAA-MM-DDTHH:MM:SSZ`).
    pub registered_at: String,
}

/// Source document paired with its raw binary bytes (used internally by importers and HTTP download).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentWithContent {
    pub record: DocumentRecord,
    pub content: Vec<u8>,
}

/// Input payload for inserting a new source document into storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDocument {
    pub sha256: String,
    pub filename: String,
    pub mime: String,
    pub size_bytes: i64,
    pub content: Vec<u8>,
    pub text: Option<String>,
    pub kind: DocumentKind,
    pub account_id: Option<i64>,
    pub period_start: Option<Date>,
    pub period_end: Option<Date>,
    pub registered_by: String,
    pub registered_at: String,
}

/// Filter and pagination parameters for listing stored documents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentFilter {
    pub account_id: Option<i64>,
    pub kind: Option<DocumentKind>,
    pub from: Option<Date>,
    pub to: Option<Date>,
    pub limit: usize,
    pub offset: usize,
}

/// Lifecycle state of an `import_batch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportBatchStatus {
    /// Em montagem ou com bloqueios que impedem a confirmação.
    Draft,
    /// Validado sem bloqueios; pronto para confirmação (pode conter avisos).
    Validated,
    /// Confirmado: lançamentos gravados no registro principal.
    Committed,
    /// Descartado antes da confirmação.
    Discarded,
    /// Confirmado e posteriormente desfeito via `audit_undo`.
    Reverted,
}

impl ImportBatchStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Validated => "validated",
            Self::Committed => "committed",
            Self::Discarded => "discarded",
            Self::Reverted => "reverted",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "draft" => Some(Self::Draft),
            "validated" => Some(Self::Validated),
            "committed" => Some(Self::Committed),
            "discarded" => Some(Self::Discarded),
            "reverted" => Some(Self::Reverted),
            _ => None,
        }
    }
}

/// Processing status of a proposed entry inside an `import_batch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportEntryStatus {
    /// Pronto para entrar na confirmação do lote.
    Pending,
    /// Marcado como duplicata provável; ignorado na confirmação salvo liberação explícita.
    Duplicate,
    /// Excluído manualmente do lote antes da confirmação.
    Excluded,
    /// Gravado no registro principal (`ledger_entry`) na confirmação do lote.
    Committed,
}

impl ImportEntryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Duplicate => "duplicate",
            Self::Excluded => "excluded",
            Self::Committed => "committed",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "pending" => Some(Self::Pending),
            "duplicate" => Some(Self::Duplicate),
            "excluded" => Some(Self::Excluded),
            "committed" => Some(Self::Committed),
            _ => None,
        }
    }
}

/// Event of the B3 "Movimentação" sheet that an importer marks on a proposed entry, for the
/// validation to settle against the position of the account or for the user to complete
/// (docs/integracoes/importacao.md, "Eventos que dependem da posição" and "Responder aos
/// bloqueios"). It goes in the entry payload under [`EVENT_PAYLOAD_KEY`].
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ImportEntryEvent {
    /// Desdobro: `quantity` holds the shares credited; the `split` factor comes from the
    /// position of the account on the day.
    SplitCredited,
    /// Grupamento: `quantity` holds the position after the event; the `reverse_split`
    /// factor comes from the position of the account on the day.
    ReverseSplitResulting,
    /// Atualização: a receipt conversion, a repetition of the position or the arrival of an
    /// asset change, told apart by the position of the account on the day.
    PositionUpdate,
    /// Mudança de código, fusão ou incorporação: `symbol_change` into the entry's asset, with
    /// the line's quantity. Needs `source_asset_ref`.
    AssetChange,
    /// Direitos de Subscrição - Exercido: needs the amount paid, and the subscribed asset when
    /// the batch did not find it.
    SubscriptionExercised,
    /// Reembolso of income paid during stock lending: needs `refund_kind`.
    LendingRefund,
    /// Transferência sem Financeiro of a fixed income bond: both legs take the whole position
    /// of the bond at the origin account on the day; the line's quantity only pairs them.
    WholePositionTransfer,
}

impl ImportEntryEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SplitCredited => "split_credited",
            Self::ReverseSplitResulting => "reverse_split_resulting",
            Self::PositionUpdate => "position_update",
            Self::AssetChange => "asset_change",
            Self::SubscriptionExercised => "subscription_exercised",
            Self::LendingRefund => "lending_refund",
            Self::WholePositionTransfer => "whole_position_transfer",
        }
    }
}

/// Payload key of the [`ImportEntryEvent`] of a proposed entry.
pub const EVENT_PAYLOAD_KEY: &str = "event";

/// Proposed new asset to be created atomically when an import batch commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProposedNewAsset {
    /// Referência usada pelos lançamentos e posições declaradas do lote (ex.: código de negociação).
    pub asset_ref: String,
    /// Tipo do ativo no domínio.
    pub kind: AssetKind,
    /// Código de negociação opcional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Nome legível do ativo.
    pub name: String,
    /// Moeda principal do ativo.
    pub currency: Currency,
    /// Identificadores externos opcionais (ISIN, CNPJ, contrato, etc.).
    #[serde(default = "default_json_object")]
    pub identifiers: Value,
    /// Termos contratuais opcionais (renda fixa).
    #[serde(default = "default_json_object")]
    pub terms: Value,
    /// Marca de reserva fora da carteira investível.
    #[serde(default)]
    pub reserved: bool,
    /// Fonte de cotação preferida opcional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_source: Option<String>,
    /// Verdadeiro quando o importador deduziu a classe só pelo código, sem nome que a confirme.
    /// Gera o aviso `uncertain_asset_kind` até a classe ser confirmada ou corrigida (envie o ativo
    /// de novo em `new_assets`, com este campo falso).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kind_uncertain: bool,
}

/// Severity of a batch validation issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BatchIssueSeverity {
    /// Bloqueio que impede a confirmação do lote.
    Blocker,
    /// Aviso que precisa ser conferido mas não impede a confirmação.
    Warning,
}

/// Deterministic validation issue attached to an import batch or entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BatchIssue {
    /// Código estruturado estável da verificação (ex.: `position_mismatch`, `probable_duplicate`).
    pub code: String,
    /// Severidade (`blocker` ou `warning`).
    pub severity: BatchIssueSeverity,
    /// Mensagem explicativa em português.
    pub message: String,
    /// Número da linha no lote/documento, quando aplicável.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_no: Option<i64>,
    /// Campo com problema, quando aplicável.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// Comparison between computed position (ledger + batch) and declared statement position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PositionReconciliation {
    /// Conta conferida.
    pub account_id: i64,
    /// Referência do ativo informada na posição declarada.
    pub asset_ref: String,
    /// Identificador do ativo no catálogo, quando já existente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<i64>,
    /// Data de corte da posição declarada (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub date: Date,
    /// Quantidade esperada (registro atual + lançamentos pendentes do lote até `date`).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub expected_quantity: Decimal,
    /// Quantidade declarada pelo documento.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub declared_quantity: Decimal,
    /// Diferença (`expected_quantity - declared_quantity`).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub difference: Decimal,
    /// Verdadeiro quando a diferença está dentro da tolerância do tipo de ativo.
    pub matches: bool,
}

/// Safe replacement check for an existing `opening_position` superseded by older historical entries (Q-55).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpeningReplacement {
    /// Identificador do lançamento `opening_position` existente que será substituído.
    pub entry_id: i64,
    /// Conta da posição inicial.
    pub account_id: i64,
    /// Ativo da posição inicial.
    pub asset_id: i64,
    /// Data da posição inicial existente (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub opening_date: Date,
    /// Quantidade registrada na posição inicial existente.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub opening_quantity: Decimal,
    /// Custo total registrado na posição inicial existente.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub opening_cost: Decimal,
    /// Quantidade acumulada pelo histórico anterior até `opening_date`.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub computed_quantity: Decimal,
    /// Custo total acumulado pelo histórico anterior até `opening_date`.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub computed_cost: Decimal,
    /// Verdadeiro quando a quantidade bate dentro da tolerância (0 ou 1e-8 para cripto).
    pub quantity_matches: bool,
    /// Verdadeiro quando o custo total bate dentro da tolerância de 0,05.
    pub cost_matches: bool,
}

/// Complete deterministic validation output stored in `import_batch.validation`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BatchValidationResult {
    /// Verdadeiro quando não há bloqueios e o lote pode ser confirmado.
    pub valid_for_commit: bool,
    /// Lista de bloqueios que impedem a confirmação.
    #[serde(default)]
    pub blockers: Vec<BatchIssue>,
    /// Lista de avisos para conferência.
    #[serde(default)]
    pub warnings: Vec<BatchIssue>,
    /// Quadro de conferência entre posição esperada e declarada.
    #[serde(default)]
    pub reconciliations: Vec<PositionReconciliation>,
    /// Substituições seguras de `opening_position` detectadas (Q-55).
    #[serde(default)]
    pub opening_replacements: Vec<OpeningReplacement>,
    /// Verdadeiro quando o lote foi confirmado com `allow_mismatch` mantendo divergência em aberto.
    #[serde(default)]
    pub unresolved_divergence: bool,
}

/// Persisted import batch header (`import_batch`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportBatchRecord {
    /// Identificador único do lote.
    pub id: i64,
    /// Documento de origem associado.
    pub document_id: i64,
    /// Situação do ciclo de vida do lote.
    pub status: ImportBatchStatus,
    /// Nome do importador determinístico, ou nulo quando montado por leitura da IA.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub importer: Option<String>,
    /// Autor que criou o lote.
    pub created_by: String,
    /// Instante UTC de criação (`AAAA-MM-DDTHH:MM:SSZ`).
    pub created_at: String,
    /// Data inicial do período coberto pelo lote (`AAAA-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub period_start: Option<Date>,
    /// Data final do período coberto pelo lote (`AAAA-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub period_end: Option<Date>,
    /// Novos ativos propostos para criação na confirmação do lote.
    #[serde(default)]
    pub new_assets: Vec<ProposedNewAsset>,
    /// Último resultado determinístico da validação do lote.
    pub validation: BatchValidationResult,
    /// Nome do ponto de restauração criado na confirmação, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_point: Option<String>,
    /// Instante UTC da confirmação, quando confirmado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed_at: Option<String>,
    /// Autor que confirmou o lote, quando confirmado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed_by: Option<String>,
    /// Instante UTC da reversão via `audit_undo`, quando revertido.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverted_at: Option<String>,
}

/// Input payload for creating a new `import_batch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewImportBatch {
    pub document_id: i64,
    pub status: ImportBatchStatus,
    pub importer: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub period_start: Option<Date>,
    pub period_end: Option<Date>,
    pub new_assets: Vec<ProposedNewAsset>,
    pub validation: BatchValidationResult,
}

/// Filter and pagination parameters for listing import batches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportBatchFilter {
    pub status: Option<ImportBatchStatus>,
    pub account_id: Option<i64>,
    pub document_id: Option<i64>,
    pub limit: usize,
    pub offset: usize,
}

/// Persisted proposed entry inside an `import_batch` (`import_entry`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportEntryRecord {
    /// Identificador único do lançamento proposto.
    pub id: i64,
    /// Lote ao qual pertence.
    pub batch_id: i64,
    /// Número sequencial da linha no documento ou lote.
    pub line_no: i64,
    /// Carga JSON no formato de entrada de `entry_record` (com `asset_ref` opcional para ativos novos).
    pub payload: Value,
    /// Referência ao trecho/página/linha original do documento.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
    /// Situação do lançamento proposto no lote.
    pub status: ImportEntryStatus,
    /// Bloqueios e avisos específicos desta linha.
    #[serde(default)]
    pub issues: Vec<BatchIssue>,
    /// Identificador do lançamento criado em `ledger_entry` após a confirmação.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_entry_id: Option<i64>,
}

/// Input payload for inserting a proposed entry into an `import_batch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewImportEntry {
    pub batch_id: i64,
    pub line_no: i64,
    pub payload: Value,
    pub source_ref: Option<String>,
    pub status: ImportEntryStatus,
    pub issues: Vec<BatchIssue>,
}

/// Persisted declared position for batch reconciliation (`import_declared_position`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportDeclaredPositionRecord {
    /// Identificador único da posição declarada.
    pub id: i64,
    /// Lote ao qual pertence.
    pub batch_id: i64,
    /// Conta da posição declarada.
    pub account_id: i64,
    /// Referência do ativo (código, nome ou identificador) informada pelo documento.
    pub asset_ref: String,
    /// Data civil da posição declarada (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub date: Date,
    /// Quantidade final declarada em texto decimal exato.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
}

/// Input payload for adding or updating a declared position on an `import_batch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NewImportDeclaredPosition {
    /// Conta da posição declarada.
    pub account_id: i64,
    /// Referência do ativo (código de negociação, nome ou `asset_ref` de ativo novo).
    pub asset_ref: String,
    /// Data civil da posição declarada (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub date: Date,
    /// Quantidade declarada em texto decimal exato.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
}

/// Full-text search hit returned by `search_text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SearchHit {
    /// Tipo de entidade encontrada (`document`, `ledger_entry`, `asset`).
    pub entity_type: String,
    /// Identificador numérico da entidade.
    pub entity_id: i64,
    /// Título resumido do resultado.
    pub title: String,
    /// Trecho relevante onde o termo foi encontrado.
    pub snippet: String,
    /// Pontuação inteira de relevância (maior = mais relevante).
    pub score_rank: i64,
}

/// Query parameters for `StoreRead::search_text`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub query: String,
    pub entity_types: Vec<String>,
    pub limit: usize,
}

/// Single proposed entry returned by a deterministic importer (`ImporterPort::run_importer`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImporterProposedEntry {
    pub line_no: i64,
    pub payload: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
}

/// Deterministic parsing output produced by [`ImporterPort::run_importer`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImporterRunOutput {
    pub importer_name: String,
    pub period_start: Option<Date>,
    pub period_end: Option<Date>,
    pub entries: Vec<ImporterProposedEntry>,
    pub declared_positions: Vec<NewImportDeclaredPosition>,
    pub new_assets: Vec<ProposedNewAsset>,
    pub warnings: Vec<BatchIssue>,
}

/// Decoupled port for deterministic document importers and text extraction (`pfip-ingest`).
pub trait ImporterPort: Send + Sync {
    /// Identifies which deterministic importer recognizes this document, if any.
    fn recognize_importer(&self, filename: &str, mime: &str, content: &[u8]) -> Option<String>;

    /// Extracts searchable plain text from a registered document when supported.
    fn extract_text(&self, filename: &str, mime: &str, content: &[u8]) -> Option<String>;

    /// Runs a deterministic importer (explicit or auto-recognized) on a stored document.
    #[allow(clippy::too_many_arguments)]
    fn run_importer(
        &self,
        importer_name: Option<&str>,
        doc: &DocumentWithContent,
        accounts: &[Account],
        assets: &[Asset],
        institution_map: &BTreeMap<String, i64>,
        prices: &[Price],
        fx_rates: &[FxRate],
    ) -> Result<ImporterRunOutput, AppError>;
}

/// Default no-op importer port used when `pfip-ingest` is not wired.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopImporterPort;

impl ImporterPort for NoopImporterPort {
    fn recognize_importer(&self, _filename: &str, _mime: &str, _content: &[u8]) -> Option<String> {
        None
    }

    fn extract_text(&self, _filename: &str, _mime: &str, _content: &[u8]) -> Option<String> {
        None
    }

    fn run_importer(
        &self,
        _importer_name: Option<&str>,
        _doc: &DocumentWithContent,
        _accounts: &[Account],
        _assets: &[Asset],
        _institution_map: &BTreeMap<String, i64>,
        _prices: &[Price],
        _fx_rates: &[FxRate],
    ) -> Result<ImporterRunOutput, AppError> {
        Err(AppError::not_supported(
            Some("importer"),
            "Nenhum importador determinístico está configurado neste ambiente.",
            "Configure o adaptador de importadores (`pfip-ingest`) ou use `import_batch_create` para leitura pela IA.",
        ))
    }
}

// ============================================================================
// Phase 3: Allocation Policy, Monthly Cashflow, Decision Journal, and Reports
// ============================================================================

/// Lifecycle status of an `allocation_policy` version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AllocationPolicyStatus {
    Active,
    Archived,
}

impl AllocationPolicyStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "active" => Some(Self::Active),
            "archived" => Some(Self::Archived),
            _ => None,
        }
    }
}

/// Stored target and band for one allocation class inside an `allocation_policy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyTargetRecord {
    pub id: i64,
    pub policy_id: i64,
    pub allocation_class_id: i64,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub target_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub band_pct: Decimal,
}

/// Input target row when inserting a new `allocation_policy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NewPolicyTarget {
    pub allocation_class_id: i64,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub target_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub band_pct: Decimal,
}

/// Stored version of the user's investment policy (`allocation_policy` + `policy_target`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationPolicyRecord {
    pub id: i64,
    pub version: i64,
    pub status: AllocationPolicyStatus,
    #[schemars(with = "String")]
    pub effective_from: Date,
    pub rules: PolicyRules,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub created_by: String,
    pub created_at: String,
    #[serde(default)]
    pub targets: Vec<PolicyTargetRecord>,
}

/// Input payload for creating a new version of `allocation_policy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAllocationPolicy {
    pub version: i64,
    pub status: AllocationPolicyStatus,
    pub effective_from: Date,
    pub rules: PolicyRules,
    pub text: String,
    pub reason: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub targets: Vec<NewPolicyTarget>,
}

/// Stored monthly cashflow record (`cashflow_month`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CashflowMonthRecord {
    /// Mês de referência no formato `AAAA-MM`.
    pub month: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub income: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub expenses: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub extraordinary_income: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub extraordinary_expenses: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Input payload for upserting a `cashflow_month` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertCashflowMonth {
    pub month: String,
    pub income: Decimal,
    pub expenses: Decimal,
    pub extraordinary_income: Decimal,
    pub extraordinary_expenses: Decimal,
    pub notes: Option<String>,
    pub actor: String,
    pub now_iso: String,
}

/// Canonical classification of persisted reports (`report.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    MonthlyClose,
    RiskReview,
    PolicyReview,
    TaxYear,
    Custom,
}

impl ReportKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MonthlyClose => "monthly_close",
            Self::RiskReview => "risk_review",
            Self::PolicyReview => "policy_review",
            Self::TaxYear => "tax_year",
            Self::Custom => "custom",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "monthly_close" => Some(Self::MonthlyClose),
            "risk_review" => Some(Self::RiskReview),
            "policy_review" => Some(Self::PolicyReview),
            "tax_year" => Some(Self::TaxYear),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Persisted report (`report`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportRecord {
    pub id: i64,
    pub kind: ReportKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
    pub body: String,
    #[serde(default = "default_json_object")]
    pub data: Value,
    pub created_by: String,
    pub created_at: String,
}

/// Input payload for inserting a new `report`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReport {
    pub kind: ReportKind,
    pub title: String,
    pub period: Option<String>,
    pub body: String,
    pub data: Value,
    pub created_by: String,
    pub created_at: String,
}

/// Filter for `StoreRead::list_reports`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportFilter {
    pub kind: Option<ReportKind>,
    pub period: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

/// Stored alert (`alert`, `docs/ia/rotinas.md`, "Alertas").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertRecord {
    pub id: i64,
    pub kind: AlertKind,
    pub severity: AlertSeverity,
    pub group_key: String,
    pub subject_kind: AlertSubjectKind,
    pub subject_ref: String,
    pub subject_label: String,
    pub title: String,
    pub body: String,
    pub data: Value,
    pub status: AlertStatus,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
}

impl AlertRecord {
    /// The form reconciliation works with.
    pub fn to_live(&self) -> LiveAlert {
        LiveAlert {
            id: self.id,
            kind: self.kind,
            severity: self.severity,
            status: self.status,
            group_key: self.group_key.clone(),
            subject_kind: self.subject_kind,
            subject_ref: self.subject_ref.clone(),
            subject_label: self.subject_label.clone(),
            title: self.title.clone(),
            body: self.body.clone(),
            data: self.data.clone(),
        }
    }

    /// Copies the content of a condition (kind, severity, subject, texts and data).
    pub fn apply_condition(&mut self, condition: &AlertCondition) {
        self.kind = condition.kind;
        self.severity = condition.severity;
        self.group_key = condition.group_key.clone();
        self.subject_kind = condition.subject_kind;
        self.subject_ref = condition.subject_ref.clone();
        self.subject_label = condition.subject_label.clone();
        self.title = condition.title.clone();
        self.body = condition.body.clone();
        self.data = condition.data.clone();
    }
}

/// Input for inserting an alert, always `open`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAlert {
    pub condition: AlertCondition,
    pub created_by: String,
    pub created_at: String,
}

/// Filters for listing alerts. Empty `statuses` means every status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlertFilter {
    pub statuses: Vec<AlertStatus>,
    pub severity: Option<AlertSeverity>,
    pub kind: Option<AlertKind>,
    pub group_key: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

/// Delivery status of a queued notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotificationStatus {
    Pending,
    Sent,
    Failed,
    Skipped,
}

impl NotificationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Sent => "sent",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "sent" => Some(Self::Sent),
            "failed" => Some(Self::Failed),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }
}

/// Queued outbound notification (`notification`). Holds references, never message text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NotificationRecord {
    pub id: i64,
    pub channel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_id: Option<i64>,
    pub severity: AlertSeverity,
    pub status: NotificationStatus,
    pub attempts: i64,
    pub created_at: String,
    pub next_attempt_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Input for queueing a notification, always `pending`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNotification {
    pub channel: String,
    pub alert_id: Option<i64>,
    pub report_id: Option<i64>,
    pub severity: AlertSeverity,
    pub created_at: String,
    pub next_attempt_at: String,
}

/// Result of one routine run started through [`RoutineRunnerPort`] (`routine_run`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutineRunReport {
    /// Nome da rotina.
    pub routine: String,
    /// Resultado: `ok`, `error` ou `skipped` (outra execução da mesma rotina em andamento).
    pub status: String,
    /// Execução gravada em `routine_run`, quando houve.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<i64>,
    /// Tentativas feitas.
    pub attempts: u32,
    /// Resumo estruturado do resultado.
    pub summary: Value,
    /// Mensagem de erro em português, quando `status == "error"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Runs a deterministic routine now, through the scheduler's executor and its single-flight
/// guard (`pfip-scheduler`).
#[async_trait]
pub trait RoutineRunnerPort: Send + Sync {
    async fn run(&self, routine: &str) -> Result<RoutineRunReport, AppError>;
}

/// Persisted decision journal entry (`decision`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DecisionRecord {
    pub id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    pub title: String,
    pub body: String,
    #[serde(default = "default_json_object")]
    pub context: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub review_on: Option<Date>,
    pub created_by: String,
    pub created_at: String,
}

/// Input payload for inserting a new `decision`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDecision {
    pub date: Date,
    pub title: String,
    pub body: String,
    pub context: Value,
    pub report_id: Option<i64>,
    pub review_on: Option<Date>,
    pub created_by: String,
    pub created_at: String,
}

/// Filter for `StoreRead::list_decisions`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecisionFilter {
    pub from: Option<Date>,
    pub to: Option<Date>,
    pub report_id: Option<i64>,
    pub limit: usize,
    pub offset: usize,
}

// ============================================================================
// Phase 6: Goals, stress scenarios and "what if" scenarios
// ============================================================================

/// Input payload for inserting a new `goal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGoal {
    pub name: String,
    pub kind: GoalKind,
    pub scope: String,
    pub target_amount: Option<Decimal>,
    pub currency: Currency,
    pub target_date: Option<Date>,
    pub priority: i64,
    pub params: Value,
    pub notes: Option<String>,
    pub status: GoalStatus,
    pub created_by: String,
    pub created_at: String,
}

/// Persisted stress scenario (`stress_scenario`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StressScenarioRecord {
    pub id: i64,
    pub name: String,
    /// Choques em percentual, em texto decimal (`{"equity_br": "-30"}`).
    #[serde(default = "default_json_object")]
    pub shocks: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub builtin: bool,
    pub active: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// Input payload for inserting a new `stress_scenario`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStressScenario {
    pub name: String,
    pub shocks: Value,
    pub notes: Option<String>,
    pub active: bool,
    pub created_at: String,
}

/// Persisted "what if" scenario (`scenario`): an isolated copy of the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScenarioRecord {
    pub id: i64,
    pub name: String,
    /// Nome do arquivo da cópia, relativo a `data/scenarios/`.
    pub storage: String,
    /// Instante UTC em que a cópia foi feita.
    pub base_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discarded_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discard_reason: Option<String>,
}

/// Input payload for inserting a new `scenario`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewScenario {
    pub name: String,
    pub storage: String,
    pub base_at: String,
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
}

/// Isolated database copies of the "what if" scenarios (`fase-6-risco-e-projecoes.md`,
/// section 2.10).
///
/// `pfip-store` implements it with `save_copy` files under `data/scenarios/`, because a
/// FerrousDB branch cannot be opened as its own connection next to `main` (FDB-19).
pub trait ScenarioPort: Send + Sync {
    /// Copies the main database to the file `storage`.
    fn create_copy(&self, storage: &str) -> Result<(), AppError>;
    /// Opens the copy, or returns it already open.
    fn open(&self, storage: &str) -> Result<Arc<dyn Store>, AppError>;
    /// Runs a read on the copy from synchronous code (used by `scenario_diff`).
    fn read_sync(&self, storage: &str, f: ReadFn) -> BoxedResult;
    /// Closes the copy, when open. It opens again on the next use.
    fn close(&self, storage: &str);
    /// Whether the copy still exists.
    fn exists(&self, storage: &str) -> bool;
    /// Removes the copy.
    fn delete(&self, storage: &str) -> Result<(), AppError>;
    /// The copies present, by file name.
    fn list(&self) -> Result<Vec<String>, AppError>;
}

/// [`ScenarioPort`] of a service without scenarios (in-memory runs and some tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoScenarioPort;

fn scenarios_unavailable() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "Cenários não estão disponíveis neste modo de execução.",
        "Use o serviço com um banco em arquivo para criar cenários.",
    )
}

impl ScenarioPort for NoScenarioPort {
    fn create_copy(&self, _storage: &str) -> Result<(), AppError> {
        Err(scenarios_unavailable())
    }
    fn open(&self, _storage: &str) -> Result<Arc<dyn Store>, AppError> {
        Err(scenarios_unavailable())
    }
    fn read_sync(&self, _storage: &str, _f: ReadFn) -> BoxedResult {
        Err(scenarios_unavailable())
    }
    fn close(&self, _storage: &str) {}
    fn exists(&self, _storage: &str) -> bool {
        false
    }
    fn delete(&self, _storage: &str) -> Result<(), AppError> {
        Ok(())
    }
    fn list(&self) -> Result<Vec<String>, AppError> {
        Ok(Vec::new())
    }
}

// ============================================================================
// Phase 7: Taxes
// ============================================================================

/// Persisted DARF payment (`tax_payment`). Source data: voided, never deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxPaymentRecord {
    pub id: i64,
    /// Período de apuração, `AAAA-MM`.
    pub period: String,
    /// Código de receita do DARF.
    pub revenue_code: String,
    /// Principal pago, em texto decimal. É o que quita o imposto do período.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
    /// Multa paga junto, quando houve.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub fine: Option<Decimal>,
    /// Juros pagos junto, quando houve.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub interest: Option<Decimal>,
    /// Data do pagamento.
    #[schemars(with = "String")]
    pub paid_on: Date,
    /// Comprovante registrado em `document_register`, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voided_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub void_reason: Option<String>,
}

/// Input payload for inserting a new `tax_payment`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTaxPayment {
    pub period: String,
    pub revenue_code: String,
    pub amount: Decimal,
    pub fine: Option<Decimal>,
    pub interest: Option<Decimal>,
    pub paid_on: Date,
    pub document_id: Option<i64>,
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
}

/// Persisted loss balance informed by the person (`tax_carryforward`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxCarryforwardRecord {
    pub id: i64,
    pub category: TaxCategory,
    /// Primeiro período em que o saldo vale: `AAAA-MM`, ou `AAAA` na categoria `foreign`.
    pub period: String,
    /// Prejuízo a compensar no início do período, em texto decimal.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub loss: Decimal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voided_at: Option<String>,
}

/// Input payload for inserting a new `tax_carryforward`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTaxCarryforward {
    pub category: TaxCategory,
    pub period: String,
    pub loss: Decimal,
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
}

fn phase7_write_not_supported() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "Operação de impostos ainda não implementada neste armazenamento.",
        "Atualize a implementação do armazenamento para a Fase 7.",
    )
}

fn phase8_write_not_supported() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "Operação de conexões automáticas ainda não implementada neste armazenamento.",
        "Atualize a implementação do armazenamento para a Fase 8.",
    )
}

// ============================================================================
// Synchronous transactional store traits
// ============================================================================

/// Synchronous read-only view over the store.
/// Implemented by `pfip-store` over a FerrousDB reader connection (or writer tx)
/// and by `InMemoryStore` for fast unit tests.
pub trait StoreRead: Send {
    // --- Institutions ---
    fn get_institution(&self, id: i64) -> Result<Option<Institution>, AppError>;
    fn get_institution_by_name(&self, name: &str) -> Result<Option<Institution>, AppError>;
    fn list_institutions(&self, filter: &InstitutionFilter) -> Result<Vec<Institution>, AppError>;
    fn list_all_institutions(&self) -> Result<Vec<Institution>, AppError>;

    // --- Accounts ---
    fn get_account(&self, id: i64) -> Result<Option<Account>, AppError>;
    fn get_account_by_name(&self, name: &str) -> Result<Option<Account>, AppError>;
    fn list_accounts(&self, filter: &AccountFilter) -> Result<Vec<Account>, AppError>;
    fn list_all_accounts(&self) -> Result<Vec<Account>, AppError>;
    /// Most recent activity date (`ledger_entry.date` or `valuation.date`) for an account.
    fn account_last_updated_at(&self, account_id: i64) -> Result<Option<String>, AppError>;

    // --- Assets ---
    fn get_asset(&self, id: i64) -> Result<Option<Asset>, AppError>;
    fn get_asset_by_kind_symbol(
        &self,
        kind: AssetKind,
        symbol: &str,
    ) -> Result<Option<Asset>, AppError>;
    fn list_assets(&self, filter: &AssetFilter) -> Result<Vec<Asset>, AppError>;
    fn list_all_assets(&self) -> Result<Vec<Asset>, AppError>;

    // --- Ledger entries ---
    fn get_entry(&self, id: i64) -> Result<Option<LedgerEntry>, AppError>;
    fn list_entries(&self, filter: &EntryFilter) -> Result<Vec<LedgerEntry>, AppError>;
    /// All non-voided ledger entries ordered by `(date, sequence, id)`.
    fn list_all_active_entries(&self) -> Result<Vec<LedgerEntry>, AppError>;
    fn next_entry_sequence(&self, account_id: i64, date: Date) -> Result<i64, AppError>;
    fn exists_active_external_id(
        &self,
        account_id: i64,
        external_id: &str,
    ) -> Result<bool, AppError>;

    // --- Valuations ---
    fn get_valuation(&self, id: i64) -> Result<Option<Valuation>, AppError>;
    fn find_active_valuation(
        &self,
        account_id: i64,
        asset_id: i64,
        date: Date,
    ) -> Result<Option<Valuation>, AppError>;
    fn list_valuations(&self, filter: &ValuationFilter) -> Result<Vec<Valuation>, AppError>;
    fn list_all_active_valuations(&self) -> Result<Vec<Valuation>, AppError>;

    // --- Derived tables ---
    fn list_positions(&self) -> Result<Vec<Position>, AppError>;
    fn list_holdings(&self) -> Result<Vec<Holding>, AppError>;
    fn list_lots(&self) -> Result<Vec<Lot>, AppError>;

    // --- Audit log ---
    fn get_audit_entry(&self, id: i64) -> Result<Option<AuditEntry>, AppError>;
    fn list_audit_entries(&self, filter: &AuditFilter) -> Result<Vec<AuditEntry>, AppError>;

    // --- Idempotency ---
    fn get_idempotency_key(
        &self,
        key: &str,
        actor: &str,
        capability: &str,
    ) -> Result<Option<IdempotencyRecord>, AppError>;

    // --- API tokens ---
    fn get_api_token_by_hash(&self, token_hash: &str) -> Result<Option<ApiToken>, AppError>;
    fn get_api_token_by_name(&self, name: &str) -> Result<Option<ApiToken>, AppError>;
    fn list_api_tokens(&self) -> Result<Vec<ApiToken>, AppError>;

    // --- Settings ---
    fn get_setting(&self, key: &str) -> Result<Option<SettingRecord>, AppError>;

    // --- Introspection, read-only SQL & restore points ---
    fn database_file(&self) -> DatabaseFile {
        DatabaseFile {
            path: None,
            size_mb: None,
        }
    }
    fn schema_metadata(&self) -> Result<Vec<SchemaObject>, AppError>;
    fn sql_query(&self, sql: &str, max_rows: usize) -> Result<SqlQueryResult, AppError>;
    fn list_restore_points(&self) -> Result<Vec<RestorePointInfo>, AppError>;

    // --- Phase 1: Allocation classes ---
    fn list_allocation_classes(
        &self,
        _include_archived: bool,
    ) -> Result<Vec<AllocationClass>, AppError> {
        Ok(Vec::new())
    }
    fn get_allocation_class(&self, _id: i64) -> Result<Option<AllocationClass>, AppError> {
        Ok(None)
    }
    fn get_allocation_class_by_code(
        &self,
        _code: &str,
    ) -> Result<Option<AllocationClass>, AppError> {
        Ok(None)
    }
    fn list_asset_kind_classes(&self) -> Result<Vec<AssetKindClass>, AppError> {
        Ok(Vec::new())
    }
    fn get_asset_allocation_class_map(&self) -> Result<BTreeMap<i64, i64>, AppError> {
        Ok(BTreeMap::new())
    }

    // --- Phase 1: Prices ---
    fn get_price(&self, _asset_id: i64, _date: Date) -> Result<Option<Price>, AppError> {
        Ok(None)
    }
    fn list_prices(&self, _filter: &PriceFilter) -> Result<Vec<Price>, AppError> {
        Ok(Vec::new())
    }
    fn list_all_prices(&self) -> Result<Vec<Price>, AppError> {
        Ok(Vec::new())
    }
    fn get_latest_price(
        &self,
        _asset_id: i64,
        _on_or_before: Date,
    ) -> Result<Option<Price>, AppError> {
        Ok(None)
    }

    // --- Phase 1: FX rates ---
    fn list_fx_rates(&self, _filter: &FxFilter) -> Result<Vec<FxRate>, AppError> {
        Ok(Vec::new())
    }
    fn list_all_fx_rates(&self) -> Result<Vec<FxRate>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 1: Index values ---
    fn list_index_values(&self, _filter: &IndexFilter) -> Result<Vec<IndexValue>, AppError> {
        Ok(Vec::new())
    }
    fn list_all_index_values(&self) -> Result<Vec<IndexValue>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 1: Holidays ---
    fn list_holidays(&self, _calendar: Option<&str>) -> Result<Vec<Holiday>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 1: Market usage ---
    fn get_market_usage(
        &self,
        _source: &str,
        _month: &str,
    ) -> Result<Option<MarketUsageRecord>, AppError> {
        Ok(None)
    }
    fn list_market_usage(&self, _month: Option<&str>) -> Result<Vec<MarketUsageRecord>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 1: Snapshots ---
    fn list_portfolio_snapshots(
        &self,
        _filter: &SnapshotFilter,
    ) -> Result<Vec<PortfolioSnapshot>, AppError> {
        Ok(Vec::new())
    }
    fn list_snapshot_positions(&self, _date: Date) -> Result<Vec<SnapshotPosition>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 4: Performance and income ---
    /// Snapshot rows of every date in `[from, to]`, ordered by date, account and asset.
    fn list_snapshot_positions_range(
        &self,
        _from: Date,
        _to: Date,
    ) -> Result<Vec<SnapshotPosition>, AppError> {
        Ok(Vec::new())
    }
    /// Valid income entries (`dividend`, `jcp`, `fund_distribution`, `interest`, `lending_fee`) dated in
    /// `[from, to]` (open ends when `None`), ordered by date.
    fn list_income_entries(
        &self,
        _from: Option<Date>,
        _to: Option<Date>,
    ) -> Result<Vec<LedgerEntry>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 1: Routines ---
    fn list_routines(&self) -> Result<Vec<RoutineRecord>, AppError> {
        Ok(Vec::new())
    }
    fn list_routine_runs(
        &self,
        _routine: Option<&str>,
        _limit: usize,
    ) -> Result<Vec<RoutineRunRecord>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 1: Dashboard sessions ---
    fn get_dashboard_session_by_hash(
        &self,
        _token_hash: &str,
    ) -> Result<Option<DashboardSessionRecord>, AppError> {
        Ok(None)
    }
    fn list_active_dashboard_sessions(
        &self,
        _now_iso: &str,
    ) -> Result<Vec<DashboardSessionRecord>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 2: Documents, import batches, and full-text search ---
    fn get_document(&self, _id: i64) -> Result<Option<DocumentRecord>, AppError> {
        Ok(None)
    }
    fn get_document_by_sha256(&self, _sha256: &str) -> Result<Option<DocumentRecord>, AppError> {
        Ok(None)
    }
    fn get_document_with_content(&self, _id: i64) -> Result<Option<DocumentWithContent>, AppError> {
        Ok(None)
    }
    fn list_documents(&self, _filter: &DocumentFilter) -> Result<Vec<DocumentRecord>, AppError> {
        Ok(Vec::new())
    }
    fn get_import_batch(&self, _id: i64) -> Result<Option<ImportBatchRecord>, AppError> {
        Ok(None)
    }
    fn list_import_batches(
        &self,
        _filter: &ImportBatchFilter,
    ) -> Result<Vec<ImportBatchRecord>, AppError> {
        Ok(Vec::new())
    }
    fn list_import_entries(&self, _batch_id: i64) -> Result<Vec<ImportEntryRecord>, AppError> {
        Ok(Vec::new())
    }
    fn list_import_declared_positions(
        &self,
        _batch_id: i64,
    ) -> Result<Vec<ImportDeclaredPositionRecord>, AppError> {
        Ok(Vec::new())
    }
    fn search_text(&self, _query: &SearchQuery) -> Result<Vec<SearchHit>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 3: Allocation Policy, Cashflow, Reports, and Decisions ---
    fn get_active_policy(&self) -> Result<Option<AllocationPolicyRecord>, AppError> {
        Ok(None)
    }
    fn get_policy_as_of(&self, _as_of: Date) -> Result<Option<AllocationPolicyRecord>, AppError> {
        Ok(None)
    }
    fn get_policy_by_id(&self, _id: i64) -> Result<Option<AllocationPolicyRecord>, AppError> {
        Ok(None)
    }
    fn list_policies(&self) -> Result<Vec<AllocationPolicyRecord>, AppError> {
        Ok(Vec::new())
    }
    fn get_cashflow_month(&self, _month: &str) -> Result<Option<CashflowMonthRecord>, AppError> {
        Ok(None)
    }
    fn list_cashflow_months(
        &self,
        _from: Option<&str>,
        _to: Option<&str>,
    ) -> Result<Vec<CashflowMonthRecord>, AppError> {
        Ok(Vec::new())
    }
    fn get_report(&self, _id: i64) -> Result<Option<ReportRecord>, AppError> {
        Ok(None)
    }
    fn list_reports(&self, _filter: &ReportFilter) -> Result<Vec<ReportRecord>, AppError> {
        Ok(Vec::new())
    }
    fn get_decision(&self, _id: i64) -> Result<Option<DecisionRecord>, AppError> {
        Ok(None)
    }
    fn list_decisions(&self, _filter: &DecisionFilter) -> Result<Vec<DecisionRecord>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 5: Alerts and notifications ---
    fn list_alerts(&self, _filter: &AlertFilter) -> Result<Vec<AlertRecord>, AppError> {
        Ok(Vec::new())
    }
    fn get_alert(&self, _id: i64) -> Result<Option<AlertRecord>, AppError> {
        Ok(None)
    }
    fn list_notifications(
        &self,
        _status: Option<NotificationStatus>,
    ) -> Result<Vec<NotificationRecord>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 6: Goals, stress scenarios, scenarios and asset risk overrides ---
    /// Goals, by priority then id. `None` lists every status.
    fn list_goals(&self, _status: Option<GoalStatus>) -> Result<Vec<Goal>, AppError> {
        Ok(Vec::new())
    }
    fn get_goal(&self, _id: i64) -> Result<Option<Goal>, AppError> {
        Ok(None)
    }
    /// Stress scenarios by id; inactive ones only when asked.
    fn list_stress_scenarios(
        &self,
        _include_inactive: bool,
    ) -> Result<Vec<StressScenarioRecord>, AppError> {
        Ok(Vec::new())
    }
    fn get_stress_scenario(&self, _id: i64) -> Result<Option<StressScenarioRecord>, AppError> {
        Ok(None)
    }
    /// "What if" scenarios by id; discarded ones only when asked.
    fn list_scenarios(&self, _include_discarded: bool) -> Result<Vec<ScenarioRecord>, AppError> {
        Ok(Vec::new())
    }
    fn get_scenario(&self, _id: i64) -> Result<Option<ScenarioRecord>, AppError> {
        Ok(None)
    }
    /// The non-empty risk attribute overrides (`asset.risk`), by asset id.
    fn get_asset_risk_map(&self) -> Result<BTreeMap<i64, Value>, AppError> {
        Ok(BTreeMap::new())
    }

    // --- Phase 7: Taxes ---
    /// DARF payments by period, payment date and id; voided ones only when asked.
    fn list_tax_payments(&self, _include_voided: bool) -> Result<Vec<TaxPaymentRecord>, AppError> {
        Ok(Vec::new())
    }
    fn get_tax_payment(&self, _id: i64) -> Result<Option<TaxPaymentRecord>, AppError> {
        Ok(None)
    }
    /// Informed loss balances by id; voided ones only when asked.
    fn list_tax_carryforwards(
        &self,
        _include_voided: bool,
    ) -> Result<Vec<TaxCarryforwardRecord>, AppError> {
        Ok(Vec::new())
    }
    fn get_tax_carryforward(&self, _id: i64) -> Result<Option<TaxCarryforwardRecord>, AppError> {
        Ok(None)
    }
    /// The derived `tax_assessment` rows, by period, category and jurisdiction.
    fn list_tax_assessments(&self) -> Result<Vec<AssessmentRow>, AppError> {
        Ok(Vec::new())
    }

    // --- Phase 8: Automatic connections ---
    /// The latest balance reading of each (account, asset, network), of one account or of
    /// all, ordered by account, asset and network.
    fn latest_wallet_readings(
        &self,
        _account_id: Option<i64>,
    ) -> Result<Vec<WalletReading>, AppError> {
        Ok(Vec::new())
    }
}

/// Synchronous read-write view running inside a single atomic transaction.
pub trait StoreWrite: StoreRead {
    // --- Institutions ---
    fn insert_institution(&mut self, input: &NewInstitution) -> Result<Institution, AppError>;
    fn update_institution(&mut self, input: &UpdateInstitution) -> Result<Institution, AppError>;
    fn restore_institution(&mut self, snapshot: &Institution) -> Result<(), AppError>;
    fn delete_institution(&mut self, id: i64) -> Result<(), AppError>;

    // --- Accounts ---
    fn insert_account(&mut self, input: &NewAccount) -> Result<Account, AppError>;
    fn update_account(&mut self, input: &UpdateAccount) -> Result<Account, AppError>;
    fn restore_account(&mut self, snapshot: &Account) -> Result<(), AppError>;
    fn delete_account(&mut self, id: i64) -> Result<(), AppError>;

    // --- Assets ---
    fn insert_asset(&mut self, input: &NewAsset) -> Result<Asset, AppError>;
    fn update_asset(&mut self, input: &UpdateAsset) -> Result<Asset, AppError>;
    fn restore_asset(&mut self, snapshot: &Asset) -> Result<(), AppError>;
    fn delete_asset(&mut self, id: i64) -> Result<(), AppError>;

    // --- Ledger entries ---
    fn insert_entry(&mut self, input: &InsertLedgerEntry) -> Result<LedgerEntry, AppError>;
    fn update_entry(&mut self, input: &UpdateLedgerEntryFields) -> Result<LedgerEntry, AppError>;
    fn void_entry(
        &mut self,
        id: i64,
        voided_at: &str,
        voided_by: &str,
        reason: &str,
    ) -> Result<LedgerEntry, AppError>;
    fn unvoid_entry(&mut self, id: i64) -> Result<LedgerEntry, AppError>;
    fn restore_entry(&mut self, snapshot: &LedgerEntry) -> Result<(), AppError>;

    // --- Valuations ---
    fn insert_valuation(&mut self, input: &NewValuation) -> Result<Valuation, AppError>;
    fn void_valuation(&mut self, id: i64, voided_at: &str) -> Result<(), AppError>;
    fn unvoid_valuation(&mut self, id: i64) -> Result<(), AppError>;

    // --- Derived tables (atomically replaced on reprocess) ---
    fn replace_derived_state(&mut self, state: &ReprocessedState) -> Result<(), AppError>;

    // --- Audit log ---
    fn insert_audit_entry(&mut self, input: &NewAuditEntry) -> Result<AuditEntry, AppError>;
    fn mark_audit_undone(&mut self, target_id: i64, undone_by_id: i64) -> Result<(), AppError>;

    // --- Idempotency ---
    fn put_idempotency_key(&mut self, record: &IdempotencyRecord) -> Result<(), AppError>;

    // --- API tokens ---
    fn insert_api_token(&mut self, input: &NewApiToken) -> Result<ApiToken, AppError>;
    fn touch_api_token_last_used(&mut self, id: i64, at: &str) -> Result<(), AppError>;
    fn revoke_api_token(&mut self, name: &str, revoked_at: &str) -> Result<ApiToken, AppError>;

    // --- Settings ---
    fn upsert_setting(
        &mut self,
        key: &str,
        value: &Value,
        updated_at: &str,
    ) -> Result<(), AppError>;

    // --- Restore points ---
    fn create_restore_point(
        &mut self,
        name: &str,
        created_at: &str,
    ) -> Result<RestorePointInfo, AppError>;

    // --- Phase 1: Allocation classes ---
    fn upsert_allocation_class(
        &mut self,
        _input: &UpsertAllocationClass,
    ) -> Result<(AllocationClass, bool), AppError> {
        Err(phase1_write_not_supported())
    }
    fn restore_allocation_class(&mut self, _snapshot: &AllocationClass) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }
    fn delete_allocation_class(&mut self, _id: i64) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }
    fn set_asset_kind_class(
        &mut self,
        _kind: AssetKind,
        _allocation_class_id: i64,
    ) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }
    fn remove_asset_kind_class(&mut self, _kind: AssetKind) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }
    fn set_asset_allocation_class(
        &mut self,
        _asset_id: i64,
        _allocation_class_id: Option<i64>,
    ) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }

    // --- Phase 1: Prices (manual source prevails over external on same (asset_id, date)) ---
    fn upsert_price(&mut self, _input: &UpsertPrice) -> Result<Price, AppError> {
        Err(phase1_write_not_supported())
    }
    fn restore_price(&mut self, _snapshot: &Price) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }
    fn delete_price(&mut self, _asset_id: i64, _date: Date) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }

    // --- Phase 1: FX rates ---
    fn upsert_fx_rate(&mut self, _input: &UpsertFxRate) -> Result<FxRate, AppError> {
        Err(phase1_write_not_supported())
    }

    // --- Phase 1: Index values ---
    fn upsert_index_value(&mut self, _input: &UpsertIndexValue) -> Result<IndexValue, AppError> {
        Err(phase1_write_not_supported())
    }

    // --- Phase 1: Holidays ---
    fn upsert_holiday(&mut self, _input: &UpsertHoliday) -> Result<Holiday, AppError> {
        Err(phase1_write_not_supported())
    }

    // --- Phase 1: Market usage ---
    fn increment_market_usage(
        &mut self,
        _source: &str,
        _month: &str,
        _delta: i64,
    ) -> Result<MarketUsageRecord, AppError> {
        Err(phase1_write_not_supported())
    }

    // --- Phase 1: Snapshots ---
    fn upsert_portfolio_snapshot(
        &mut self,
        _snapshot: &PortfolioSnapshot,
        _positions: &[SnapshotPosition],
    ) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }

    // --- Phase 1: Routines ---
    fn update_routine_schedule(
        &mut self,
        _name: &str,
        _last_run_at: Option<&str>,
        _next_run_at: Option<&str>,
    ) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }
    fn insert_routine_run(
        &mut self,
        _routine: &str,
        _started_at: &str,
    ) -> Result<RoutineRunRecord, AppError> {
        Err(phase1_write_not_supported())
    }
    fn finish_routine_run(
        &mut self,
        _id: i64,
        _finished_at: &str,
        _status: &str,
        _summary: &Value,
        _error: Option<&str>,
    ) -> Result<RoutineRunRecord, AppError> {
        Err(phase1_write_not_supported())
    }

    // --- Phase 1: Dashboard sessions & login codes ---
    fn insert_login_code(
        &mut self,
        _code_hash: &str,
        _created_at: &str,
        _expires_at: &str,
    ) -> Result<DashboardLoginCodeRecord, AppError> {
        Err(phase1_write_not_supported())
    }
    fn consume_login_code(
        &mut self,
        _code_hash: &str,
        _used_at: &str,
    ) -> Result<Option<DashboardLoginCodeRecord>, AppError> {
        Err(phase1_write_not_supported())
    }
    fn insert_dashboard_session(
        &mut self,
        _token_hash: &str,
        _created_at: &str,
        _expires_at: &str,
    ) -> Result<DashboardSessionRecord, AppError> {
        Err(phase1_write_not_supported())
    }
    fn touch_dashboard_session(
        &mut self,
        _id: i64,
        _last_seen_at: &str,
        _expires_at: &str,
    ) -> Result<(), AppError> {
        Err(phase1_write_not_supported())
    }
    fn revoke_all_dashboard_sessions(&mut self, _revoked_at: &str) -> Result<usize, AppError> {
        Err(phase1_write_not_supported())
    }

    // --- Phase 2: Documents, import batches, and ledger links ---
    fn insert_document(&mut self, _input: &NewDocument) -> Result<DocumentRecord, AppError> {
        Err(phase2_write_not_supported())
    }
    fn insert_import_batch(
        &mut self,
        _input: &NewImportBatch,
    ) -> Result<ImportBatchRecord, AppError> {
        Err(phase2_write_not_supported())
    }
    fn update_import_batch(
        &mut self,
        _batch: &ImportBatchRecord,
    ) -> Result<ImportBatchRecord, AppError> {
        Err(phase2_write_not_supported())
    }
    fn insert_import_entries(
        &mut self,
        _entries: &[NewImportEntry],
    ) -> Result<Vec<ImportEntryRecord>, AppError> {
        Err(phase2_write_not_supported())
    }
    fn update_import_entry(
        &mut self,
        _entry: &ImportEntryRecord,
    ) -> Result<ImportEntryRecord, AppError> {
        Err(phase2_write_not_supported())
    }
    fn upsert_import_declared_positions(
        &mut self,
        _batch_id: i64,
        _positions: &[NewImportDeclaredPosition],
    ) -> Result<Vec<ImportDeclaredPositionRecord>, AppError> {
        Err(phase2_write_not_supported())
    }
    fn link_ledger_entry_import(
        &mut self,
        _entry_id: i64,
        _batch_id: i64,
        _document_id: i64,
    ) -> Result<(), AppError> {
        Err(phase2_write_not_supported())
    }
    fn update_account_history_complete_since(
        &mut self,
        _account_id: i64,
        _date: Option<Date>,
        _updated_at: &str,
    ) -> Result<Account, AppError> {
        Err(phase2_write_not_supported())
    }

    // --- Phase 3: Allocation Policy, Cashflow, Reports, and Decisions ---
    fn insert_allocation_policy(
        &mut self,
        _input: &NewAllocationPolicy,
    ) -> Result<AllocationPolicyRecord, AppError> {
        Err(phase3_write_not_supported())
    }
    fn set_allocation_policy_status(
        &mut self,
        _id: i64,
        _status: AllocationPolicyStatus,
    ) -> Result<AllocationPolicyRecord, AppError> {
        Err(phase3_write_not_supported())
    }
    fn delete_allocation_policy(&mut self, _id: i64) -> Result<(), AppError> {
        Err(phase3_write_not_supported())
    }
    fn upsert_cashflow_month(
        &mut self,
        _input: &UpsertCashflowMonth,
    ) -> Result<CashflowMonthRecord, AppError> {
        Err(phase3_write_not_supported())
    }
    fn restore_cashflow_month(&mut self, _snapshot: &CashflowMonthRecord) -> Result<(), AppError> {
        Err(phase3_write_not_supported())
    }
    fn delete_cashflow_month(&mut self, _month: &str) -> Result<(), AppError> {
        Err(phase3_write_not_supported())
    }
    fn insert_report(&mut self, _input: &NewReport) -> Result<ReportRecord, AppError> {
        Err(phase3_write_not_supported())
    }
    fn delete_report(&mut self, _id: i64) -> Result<(), AppError> {
        Err(phase3_write_not_supported())
    }

    // --- Phase 5: Alerts and notifications ---
    fn insert_alert(&mut self, _input: &NewAlert) -> Result<AlertRecord, AppError> {
        Err(phase5_write_not_supported())
    }
    /// Rewrites every column of the alert but `id`, `created_by` and `created_at`.
    fn update_alert(&mut self, _alert: &AlertRecord) -> Result<(), AppError> {
        Err(phase5_write_not_supported())
    }
    fn insert_notification(
        &mut self,
        _input: &NewNotification,
    ) -> Result<NotificationRecord, AppError> {
        Err(phase5_write_not_supported())
    }
    /// Rewrites `status`, `attempts`, `next_attempt_at`, `sent_at` and `error`.
    fn update_notification(&mut self, _notification: &NotificationRecord) -> Result<(), AppError> {
        Err(phase5_write_not_supported())
    }
    fn insert_decision(&mut self, _input: &NewDecision) -> Result<DecisionRecord, AppError> {
        Err(phase3_write_not_supported())
    }
    fn delete_decision(&mut self, _id: i64) -> Result<(), AppError> {
        Err(phase3_write_not_supported())
    }

    // --- Phase 6: Goals, stress scenarios, scenarios and asset risk overrides ---
    fn insert_goal(&mut self, _input: &NewGoal) -> Result<Goal, AppError> {
        Err(phase6_write_not_supported())
    }
    /// Rewrites every column of the goal but `id`, `created_by` and `created_at`.
    fn update_goal(&mut self, _goal: &Goal) -> Result<(), AppError> {
        Err(phase6_write_not_supported())
    }
    fn delete_goal(&mut self, _id: i64) -> Result<(), AppError> {
        Err(phase6_write_not_supported())
    }
    fn insert_stress_scenario(
        &mut self,
        _input: &NewStressScenario,
    ) -> Result<StressScenarioRecord, AppError> {
        Err(phase6_write_not_supported())
    }
    /// Rewrites `name`, `shocks`, `notes`, `active` and `updated_at`.
    fn update_stress_scenario(&mut self, _scenario: &StressScenarioRecord) -> Result<(), AppError> {
        Err(phase6_write_not_supported())
    }
    fn delete_stress_scenario(&mut self, _id: i64) -> Result<(), AppError> {
        Err(phase6_write_not_supported())
    }
    fn insert_scenario(&mut self, _input: &NewScenario) -> Result<ScenarioRecord, AppError> {
        Err(phase6_write_not_supported())
    }
    /// Rewrites `name`, `notes`, `discarded_at` and `discard_reason`.
    fn update_scenario(&mut self, _scenario: &ScenarioRecord) -> Result<(), AppError> {
        Err(phase6_write_not_supported())
    }
    /// Replaces `asset.risk`. An empty object clears the overrides.
    fn set_asset_risk(&mut self, _asset_id: i64, _risk: &Value) -> Result<(), AppError> {
        Err(phase6_write_not_supported())
    }

    // --- Phase 7: Taxes ---
    fn insert_tax_payment(&mut self, _input: &NewTaxPayment) -> Result<TaxPaymentRecord, AppError> {
        Err(phase7_write_not_supported())
    }
    fn void_tax_payment(
        &mut self,
        _id: i64,
        _voided_at: &str,
        _reason: &str,
    ) -> Result<(), AppError> {
        Err(phase7_write_not_supported())
    }
    fn unvoid_tax_payment(&mut self, _id: i64) -> Result<(), AppError> {
        Err(phase7_write_not_supported())
    }
    fn insert_tax_carryforward(
        &mut self,
        _input: &NewTaxCarryforward,
    ) -> Result<TaxCarryforwardRecord, AppError> {
        Err(phase7_write_not_supported())
    }
    fn void_tax_carryforward(&mut self, _id: i64, _voided_at: &str) -> Result<(), AppError> {
        Err(phase7_write_not_supported())
    }
    fn unvoid_tax_carryforward(&mut self, _id: i64) -> Result<(), AppError> {
        Err(phase7_write_not_supported())
    }
    /// Replaces the derived `tax_assessment` table.
    fn replace_tax_assessments(&mut self, _rows: &[AssessmentRow]) -> Result<(), AppError> {
        Err(phase7_write_not_supported())
    }

    // --- Phase 8: Automatic connections ---
    /// Inserts the balance readings of one synchronization and returns them with their ids,
    /// in the given order. Readings are origin data: never updated nor deleted.
    fn insert_wallet_readings(
        &mut self,
        _readings: &[NewWalletReading],
    ) -> Result<Vec<WalletReading>, AppError> {
        Err(phase8_write_not_supported())
    }
}

pub type BoxedResult = Result<Box<dyn Any + Send>, AppError>;

/// Higher-ranked closure executed inside [`Store::with_read_boxed`].
pub type ReadFn = Box<dyn for<'a> FnOnce(&'a dyn StoreRead) -> BoxedResult + Send>;

/// Higher-ranked closure executed inside [`Store::with_write_boxed`].
pub type WriteFn = Box<dyn for<'a> FnOnce(&'a mut dyn StoreWrite) -> BoxedResult + Send>;

/// Object-safe async storage boundary.
///
/// `pfip-store` executes each closure synchronously on its dedicated reader or writer thread,
/// wrapping `with_write_boxed` in a single atomic `BEGIN` .. `COMMIT`/`ROLLBACK` transaction.
#[async_trait]
pub trait Store: Send + Sync {
    /// Executes a synchronous read-only closure on a consistent snapshot.
    async fn with_read_boxed(&self, f: ReadFn) -> BoxedResult;

    /// Executes a synchronous read-write closure inside a single atomic transaction.
    /// Commits on `Ok` when `dry_run == false`; rolls back on `Err` or when `dry_run == true`.
    async fn with_write_boxed(&self, dry_run: bool, f: WriteFn) -> BoxedResult;

    /// Executes a read that must see what other processes have already committed, such as
    /// an access token or dashboard session revoked by `pfip token revoke` while the service
    /// runs. Defaults to [`Store::with_read_boxed`].
    async fn with_fresh_read_boxed(&self, f: ReadFn) -> BoxedResult {
        self.with_read_boxed(f).await
    }
}

/// Typed ergonomic helpers over any [`Store`].
#[async_trait]
pub trait StoreExt {
    async fn with_read<T, F>(&self, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: for<'a> FnOnce(&'a dyn StoreRead) -> Result<T, AppError> + Send + 'static;

    async fn with_write<T, F>(&self, dry_run: bool, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: for<'a> FnOnce(&'a mut dyn StoreWrite) -> Result<T, AppError> + Send + 'static;

    /// Typed [`Store::with_fresh_read_boxed`].
    async fn with_fresh_read<T, F>(&self, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: for<'a> FnOnce(&'a dyn StoreRead) -> Result<T, AppError> + Send + 'static;
}

#[async_trait]
impl<S: Store + ?Sized> StoreExt for S {
    async fn with_read<T, F>(&self, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: for<'a> FnOnce(&'a dyn StoreRead) -> Result<T, AppError> + Send + 'static,
    {
        let boxed = self
            .with_read_boxed(Box::new(move |r| {
                f(r).map(|v| Box::new(v) as Box<dyn Any + Send>)
            }))
            .await?;
        Ok(*boxed
            .downcast::<T>()
            .expect("Store::with_read_boxed returned mismatched type"))
    }

    async fn with_write<T, F>(&self, dry_run: bool, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: for<'a> FnOnce(&'a mut dyn StoreWrite) -> Result<T, AppError> + Send + 'static,
    {
        let boxed = self
            .with_write_boxed(
                dry_run,
                Box::new(move |w| f(w).map(|v| Box::new(v) as Box<dyn Any + Send>)),
            )
            .await?;
        Ok(*boxed
            .downcast::<T>()
            .expect("Store::with_write_boxed returned mismatched type"))
    }

    async fn with_fresh_read<T, F>(&self, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: for<'a> FnOnce(&'a dyn StoreRead) -> Result<T, AppError> + Send + 'static,
    {
        let boxed = self
            .with_fresh_read_boxed(Box::new(move |r| {
                f(r).map(|v| Box::new(v) as Box<dyn Any + Send>)
            }))
            .await?;
        Ok(*boxed
            .downcast::<T>()
            .expect("Store::with_fresh_read_boxed returned mismatched type"))
    }
}

#[async_trait]
impl Store for Arc<dyn Store> {
    async fn with_read_boxed(&self, f: ReadFn) -> BoxedResult {
        self.as_ref().with_read_boxed(f).await
    }

    async fn with_write_boxed(&self, dry_run: bool, f: WriteFn) -> BoxedResult {
        self.as_ref().with_write_boxed(dry_run, f).await
    }

    async fn with_fresh_read_boxed(&self, f: ReadFn) -> BoxedResult {
        self.as_ref().with_fresh_read_boxed(f).await
    }
}

// ============================================================================
// Phase 8: Automatic connections (`ConnectionPort`)
// ============================================================================

/// Provider names of the chain readers, as they appear in `market_usage.source`.
pub const PROVIDER_ALCHEMY: &str = "alchemy";
pub const PROVIDER_MEMPOOL_SPACE: &str = "mempool_space";
pub const PROVIDER_RPC: &str = "rpc";
/// Provider name of the Coinbase balance readings (`wallet_reading.provider`).
pub const PROVIDER_COINBASE: &str = "coinbase";

/// Monthly cap of each chain provider, in the unit of its budget: compute units for Alchemy
/// (25% of the free plan), calls for the others (`fase-8-conexoes-automaticas.md`, 2.15).
/// The caps live in code, like those of the market sources.
pub const CHAIN_PROVIDER_CAPS: [(&str, u64); 3] = [
    (PROVIDER_ALCHEMY, 7_500_000),
    (PROVIDER_MEMPOOL_SPACE, 3_000),
    (PROVIDER_RPC, 3_000),
];

/// One token to read at an address: the asset and its contract (or Solana mint) there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletTokenQuery {
    pub asset_id: i64,
    pub contract: String,
}

/// One public address of one wallet account on one network, with what to read there.
///
/// `Debug` hides the address: it never goes to a log.
#[derive(Clone, PartialEq, Eq)]
pub struct WalletChainQuery {
    pub account_id: i64,
    pub network: Network,
    pub address: String,
    /// The asset marked `native` on the network, when some active asset is.
    pub native_asset_id: Option<i64>,
    pub tokens: Vec<WalletTokenQuery>,
}

impl std::fmt::Debug for WalletChainQuery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WalletChainQuery")
            .field("account_id", &self.account_id)
            .field("network", &self.network)
            .field("address", &"[oculto]")
            .field("native_asset_id", &self.native_asset_id)
            .field("tokens", &self.tokens)
            .finish()
    }
}

/// Units already spent this month and the monthly cap of one provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderBudgetState {
    pub provider: String,
    pub used: u64,
    pub cap: u64,
}

/// Why the balance of an asset on a network could not be read.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ChainReadFailure {
    /// Nenhum provedor configurado para a rede.
    NotConfigured,
    /// O provedor não respondeu ou respondeu com erro.
    Unavailable,
    /// O provedor limitou as chamadas (HTTP 429).
    RateLimited,
    /// O saldo não cabe em decimal exato.
    OutOfRange,
    /// A resposta, o endereço ou o contrato não pôde ser interpretado.
    Malformed,
    /// O orçamento mensal do provedor acabou.
    BudgetExhausted,
    /// Open Finance: a instituição mostra um investimento desta classe que nenhum ativo do
    /// catálogo resolve (fase 9, seção 2.12).
    UnresolvedInvestment,
}

impl ChainReadFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotConfigured => "not_configured",
            Self::Unavailable => "unavailable",
            Self::RateLimited => "rate_limited",
            Self::OutOfRange => "out_of_range",
            Self::Malformed => "malformed",
            Self::BudgetExhausted => "budget_exhausted",
            Self::UnresolvedInvestment => "unresolved_investment",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "not_configured" => Some(Self::NotConfigured),
            "unavailable" => Some(Self::Unavailable),
            "rate_limited" => Some(Self::RateLimited),
            "out_of_range" => Some(Self::OutOfRange),
            "malformed" => Some(Self::Malformed),
            "budget_exhausted" => Some(Self::BudgetExhausted),
            "unresolved_investment" => Some(Self::UnresolvedInvestment),
            _ => None,
        }
    }

    /// Short Portuguese description, for people and for the model.
    pub fn description(self) -> &'static str {
        match self {
            Self::NotConfigured => {
                "Nenhum provedor configurado para a rede: guarde o segredo alchemy ou configure uma URL em [connections.rpc]."
            }
            Self::Unavailable => "O provedor da rede não respondeu ou respondeu com erro.",
            Self::RateLimited => "O provedor da rede limitou as chamadas (HTTP 429).",
            Self::OutOfRange => {
                "O saldo lido não cabe em decimal exato (mais de 28 dígitos significativos)."
            }
            Self::Malformed => {
                "A resposta do provedor, o endereço ou o contrato não pôde ser interpretado."
            }
            Self::BudgetExhausted => "O orçamento mensal do provedor acabou.",
            Self::UnresolvedInvestment => {
                "A instituição mostra um investimento desta classe ainda sem ativo no catálogo: ligue-o com `pluggy_investment_link` (os investimentos sem ativo estão em `connection_list`)."
            }
        }
    }
}

/// The balance of one asset at one account on one network, as the provider reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletChainBalance {
    pub account_id: i64,
    pub asset_id: i64,
    pub network: Network,
    pub quantity: Decimal,
    /// Block number or slot, when the provider reports it.
    pub block_ref: Option<String>,
    pub provider: String,
}

/// One asset of one account that could not be read on one network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalletChainFailure {
    pub account_id: i64,
    pub asset_id: i64,
    pub network: Network,
    pub reason: ChainReadFailure,
}

/// Units and calls spent on one provider during a read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderUsageDelta {
    pub provider: String,
    /// Units of the provider's budget (compute units for Alchemy, calls for the others).
    pub units: u64,
    pub calls: u64,
}

/// Result of a chain read: every queried asset is in `balances` or in `failures`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WalletChainOutcome {
    pub balances: Vec<WalletChainBalance>,
    pub failures: Vec<WalletChainFailure>,
    pub usage: Vec<ProviderUsageDelta>,
}

/// Permissions of the Coinbase key, as `key_permissions` reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CoinbasePermissions {
    pub can_view: bool,
    pub can_trade: bool,
    pub can_transfer: bool,
}

impl CoinbasePermissions {
    /// View only: the only combination the platform accepts.
    pub fn is_read_only(self) -> bool {
        self.can_view && !self.can_trade && !self.can_transfer
    }
}

/// Provider name of the Open Finance readings and calls (`wallet_reading.provider`,
/// `market_usage.source`), phase 9.
pub const PROVIDER_PLUGGY: &str = "pluggy";

/// Monthly cap of calls of `pluggy_sync` (`fase-9-open-finance.md`, section 2.3).
pub const PLUGGY_MONTHLY_CALL_CAP: u64 = 10_000;

/// What the read-only payment query of the Pluggy API said about the credential
/// (`fase-9-open-finance.md`, section 2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[schemars(
    description = "Resultado da conferência de pagamento da credencial da Pluggy: `payments_not_allowed` (a API recusou a consulta de pagamentos: sem iniciação de pagamento), `no_check` (a API não tem consulta só de leitura que revele a habilitação; vale a confirmação por escrito) ou `payments_allowed` (a consulta não foi recusada: a credencial é barrada)."
)]
#[serde(rename_all = "snake_case")]
pub enum PluggyPaymentCheck {
    PaymentsNotAllowed,
    NoCheck,
    PaymentsAllowed,
}

impl PluggyPaymentCheck {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PaymentsNotAllowed => "payments_not_allowed",
            Self::NoCheck => "no_check",
            Self::PaymentsAllowed => "payments_allowed",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "payments_not_allowed" => Some(Self::PaymentsNotAllowed),
            "no_check" => Some(Self::NoCheck),
            "payments_allowed" => Some(Self::PaymentsAllowed),
            _ => None,
        }
    }

    /// Whether the platform may keep and use the credential.
    pub fn accepts(self) -> bool {
        !matches!(self, Self::PaymentsAllowed)
    }
}

/// The read-only connections of Phase 8: public-address balances on the chains and the
/// user's own Coinbase account (ADR 0018). Implemented by `pfip-connect`.
///
/// Every message of an `AppError` returned here is in Portuguese and never carries an
/// address, a key name, a secret, a quantity or a transaction id.
#[async_trait]
pub trait ConnectionPort: Send + Sync {
    /// The provider that would read each network now (keyed by the network's wire name),
    /// `None` when no provider is configured for it.
    fn chain_providers(&self) -> BTreeMap<String, Option<String>>;

    /// Reads the balances asked for, within the budget of each provider. A failure is
    /// isolated to the assets it affects.
    async fn read_chain(
        &self,
        queries: &[WalletChainQuery],
        budget: &[ProviderBudgetState],
    ) -> WalletChainOutcome;

    /// Whether the Coinbase key is stored. Only its presence, never its value.
    fn coinbase_configured(&self) -> bool;

    /// The permissions of the stored Coinbase key.
    async fn coinbase_permissions(&self) -> Result<CoinbasePermissions, AppError>;

    /// The Coinbase accounts (`wallet`, `fiat` and `vault`), as the API returned them.
    async fn coinbase_accounts(&self) -> Result<Vec<Value>, AppError>;

    /// The transactions of one Coinbase account, newest first, down to the first page past
    /// `since` (the whole history without it), as the API returned them.
    async fn coinbase_transactions(
        &self,
        account_id: &str,
        since: Option<Date>,
    ) -> Result<Vec<Value>, AppError>;

    /// The `connection_data` document of one read (`pfip.coinbase_api.v1`): the accounts and
    /// the transactions, each with the id of the Coinbase account it was listed under.
    fn coinbase_snapshot(
        &self,
        read_at: Timestamp,
        accounts: Vec<Value>,
        transactions: Vec<(String, Value)>,
    ) -> Value;

    // --- Open Finance through the Meu Pluggy (phase 9, ADR 0019) -----------------------
    //
    // Every JSON object returned below is as the API sent it, except that each JSON number
    // is replaced by a JSON string with its original text, so that no value goes through
    // floating point (`fase-9-open-finance.md`, section 2.3). Errors never carry the client
    // id, the secret, the API key, an item id or an investment id.

    /// Whether the Pluggy client id and secret are stored. Only their presence.
    fn pluggy_configured(&self) -> bool;

    /// Authenticates (`POST /auth`) and runs the read-only payment check of section 2.1. The
    /// API key stays in memory for the rest of the process. Never calls an operation that
    /// creates a payment.
    async fn pluggy_check(&self) -> Result<PluggyPaymentCheck, AppError>;

    /// `GET /items/{id}`.
    async fn pluggy_item(&self, item_id: &str) -> Result<Value, AppError>;

    /// `GET /accounts?itemId=`, only the accounts of `type = BANK`.
    async fn pluggy_bank_accounts(&self, item_id: &str) -> Result<Vec<Value>, AppError>;

    /// `GET /v2/investments?itemId=`, every page.
    async fn pluggy_investments(&self, item_id: &str) -> Result<Vec<Value>, AppError>;

    /// `GET /v2/investments/{id}/transactions` from `date_from`, every page.
    async fn pluggy_investment_transactions(
        &self,
        investment_id: &str,
        date_from: Date,
    ) -> Result<Vec<Value>, AppError>;

    /// Calls made to the Pluggy API by this process so far, authentication included. The
    /// routine counts its calls as the difference across a run.
    fn pluggy_calls(&self) -> u64;
}

/// [`ConnectionPort`] with nothing configured: every network is `not_configured`, and there
/// is no Coinbase key and no Pluggy credential. The default of [`crate::AppService`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoopConnectionPort;

fn connections_not_configured() -> AppError {
    AppError::not_supported(
        None::<&str>,
        "As conexões automáticas não estão ativas neste processo.",
        "Use o serviço `pfip serve`, com a credencial guardada por `pfip connect coinbase` ou `pfip connect pluggy`.",
    )
}

#[async_trait]
impl ConnectionPort for NoopConnectionPort {
    fn chain_providers(&self) -> BTreeMap<String, Option<String>> {
        Network::ALL
            .iter()
            .map(|n| (n.as_str().to_string(), None))
            .collect()
    }

    async fn read_chain(
        &self,
        queries: &[WalletChainQuery],
        _budget: &[ProviderBudgetState],
    ) -> WalletChainOutcome {
        let failures = queries
            .iter()
            .flat_map(|q| {
                q.native_asset_id
                    .into_iter()
                    .chain(q.tokens.iter().map(|t| t.asset_id))
                    .map(move |asset_id| WalletChainFailure {
                        account_id: q.account_id,
                        asset_id,
                        network: q.network,
                        reason: ChainReadFailure::NotConfigured,
                    })
            })
            .collect();
        WalletChainOutcome {
            failures,
            ..WalletChainOutcome::default()
        }
    }

    fn coinbase_configured(&self) -> bool {
        false
    }

    async fn coinbase_permissions(&self) -> Result<CoinbasePermissions, AppError> {
        Err(connections_not_configured())
    }

    async fn coinbase_accounts(&self) -> Result<Vec<Value>, AppError> {
        Err(connections_not_configured())
    }

    async fn coinbase_transactions(
        &self,
        _account_id: &str,
        _since: Option<Date>,
    ) -> Result<Vec<Value>, AppError> {
        Err(connections_not_configured())
    }

    fn coinbase_snapshot(
        &self,
        _read_at: Timestamp,
        _accounts: Vec<Value>,
        _transactions: Vec<(String, Value)>,
    ) -> Value {
        Value::Null
    }

    fn pluggy_configured(&self) -> bool {
        false
    }

    async fn pluggy_check(&self) -> Result<PluggyPaymentCheck, AppError> {
        Err(connections_not_configured())
    }

    async fn pluggy_item(&self, _item_id: &str) -> Result<Value, AppError> {
        Err(connections_not_configured())
    }

    async fn pluggy_bank_accounts(&self, _item_id: &str) -> Result<Vec<Value>, AppError> {
        Err(connections_not_configured())
    }

    async fn pluggy_investments(&self, _item_id: &str) -> Result<Vec<Value>, AppError> {
        Err(connections_not_configured())
    }

    async fn pluggy_investment_transactions(
        &self,
        _investment_id: &str,
        _date_from: Date,
    ) -> Result<Vec<Value>, AppError> {
        Err(connections_not_configured())
    }

    fn pluggy_calls(&self) -> u64 {
        0
    }
}
