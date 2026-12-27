#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

//! Application layer: capability registry, storage/clock ports, execution pipeline,
//! audit trail, idempotency, dry-run simulation, and Phase 0 capabilities.

pub mod alerts;
pub mod audit;
pub mod batch_validator;
pub mod capabilities;
pub mod capability;
pub mod connections;
pub mod context;
pub mod error;
pub mod executor;
pub mod memory_store;
pub mod pluggy;
pub mod pluggy_sync;
pub mod ports;
pub mod snapshots;
pub mod text;
pub mod token;

pub use audit::{
    AlertChangeEntry, AnsweredImportEntry, AssetChangeMapChange, AuditEffect, ImportedPriceDates,
    InstitutionMapChange, InvestmentMapChange,
};
pub use batch_validator::{
    BatchValidationContext, BatchValidationOutcome, CompanionBatch, IMPORTER_WARNING_CODES,
    INSTITUTION_NAME_PAYLOAD_KEY, REFUND_KIND_PAYLOAD_KEY, ResolvedEvent,
    SOURCE_ASSET_REF_PAYLOAD_KEY, validate_import_batch,
};
pub use capability::{
    Capability, CapabilityAnnotations, CapabilityMeta, CapabilityRegistry, Level, Toolset,
    WriteOutcome,
};
pub use context::{Actor, CallOptions, Ctx, TokenProfile};
pub use error::{AppError, AppErrorCode};
pub use executor::AppService;
pub use memory_store::{InMemoryScenarioPort, InMemoryStore};
pub use ports::{
    AccountFilter, AlertFilter, AlertRecord, AllocationPolicyRecord, AllocationPolicyStatus,
    ApiToken, AssetFilter, AuditEntry, AuditFilter, BatchIssue, BatchIssueSeverity,
    BatchValidationResult, BoxedResult, CHAIN_PROVIDER_CAPS, CashflowMonthRecord, ChainReadFailure,
    Clock, CoinbasePermissions, ConnectionPort, DashboardLoginCodeRecord, DashboardSessionRecord,
    DecisionFilter, DecisionRecord, DocumentFilter, DocumentKind, DocumentRecord,
    DocumentWithContent, EVENT_PAYLOAD_KEY, EntryFilter, FixedClock, FxFilter, IdempotencyRecord,
    ImportBatchFilter, ImportBatchRecord, ImportBatchStatus, ImportDeclaredPositionRecord,
    ImportEntryEvent, ImportEntryRecord, ImportEntryStatus, ImporterPort, ImporterProposedEntry,
    ImporterRunOutput, IndexFilter, InsertLedgerEntry, InstitutionFilter, MarketRefreshBatch,
    MarketRefreshFailure, MarketRefreshPort, MarketRefreshRequest, MarketUsageRecord, NewAccount,
    NewAlert, NewAllocationPolicy, NewApiToken, NewAsset, NewAuditEntry, NewDecision, NewDocument,
    NewGoal, NewImportBatch, NewImportDeclaredPosition, NewImportEntry, NewInstitution,
    NewNotification, NewPolicyTarget, NewReport, NewScenario, NewStressScenario,
    NewTaxCarryforward, NewTaxPayment, NewValuation, NoScenarioPort, NoopConnectionPort,
    NoopImporterPort, NoopMarketRefreshPort, NotificationRecord, NotificationStatus, Notifier,
    NotifyError, OpeningReplacement, PLUGGY_MONTHLY_CALL_CAP, PROVIDER_ALCHEMY, PROVIDER_COINBASE,
    PROVIDER_MEMPOOL_SPACE, PROVIDER_PLUGGY, PROVIDER_RPC, PluggyPaymentCheck, PolicyTargetRecord,
    PositionReconciliation, PriceFilter, PriceHistoryFile, PriceHistoryQuote, ProposedNewAsset,
    ProviderBudgetState, ProviderUsageDelta, ReadFn, ReportFilter, ReportKind, ReportRecord,
    RestorePointInfo, RoutineRecord, RoutineRunRecord, RoutineRunReport, RoutineRunnerPort,
    ScenarioPort, ScenarioRecord, SchemaColumn, SchemaObject, SchemaObjectKind, SearchHit,
    SearchQuery, SettingRecord, SnapshotFilter, SqlQueryResult, Store, StoreExt, StoreRead,
    StoreWrite, StressScenarioRecord, SystemClock, TaxCarryforwardRecord, TaxPaymentRecord,
    UpdateAccount, UpdateAsset, UpdateInstitution, UpdateLedgerEntryFields, UpsertAllocationClass,
    UpsertCashflowMonth, UpsertFxRate, UpsertHoliday, UpsertIndexValue, UpsertPrice,
    ValuationFilter, WalletChainBalance, WalletChainFailure, WalletChainOutcome, WalletChainQuery,
    WalletTokenQuery, WriteFn,
};
pub use text::{build_search_snippet, normalize_pt_text};
