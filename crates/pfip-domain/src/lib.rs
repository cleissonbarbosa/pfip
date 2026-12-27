#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

pub mod account;
pub mod alert;
pub mod allocation;
pub mod allocation_class;
pub mod asset;
pub mod benchmark;
pub mod calendar;
pub mod cashflow;
pub mod chain;
pub mod curve;
pub mod error;
pub mod goal;
pub mod income;
pub mod institution;
pub mod json_number;
pub mod ledger;
pub mod market;
pub mod money;
pub mod networth;
pub mod performance;
pub mod position;
pub mod projection;
pub mod quality;
pub mod risk;
pub mod risk_history;
pub mod rules;
pub mod simulation;
pub mod snapshot;
pub mod storage;
pub mod stress;
pub mod valuation;
pub mod variation;
pub mod wallet;

pub use account::{Account, AccountKind, AccountStatus, Jurisdiction, TrackingMode};
pub use alert::{
    AlertChange, AlertCondition, AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind,
    BACKUP_URGENT_AFTER_FAILURES, BatchReviewFacts, CONNECTION_SECRET_GROUP_KEY,
    CONSENT_URGENT_DAYS, ConnectionAttentionReason, ConnectionAttentionRules, ConnectionItemFacts,
    DarfDueFacts, ITEM_ERROR_STATUSES, LiveAlert, MaturityInput, MonthCloseFacts,
    NOTIFY_GIVE_UP_AFTER, NOTIFY_MAX_BACKOFF, NotificationItem, NotifyDetail, PendingNotice,
    QuietHours, RetryDecision, SECRET_URGENT_DAYS, SECRET_WARNING_DAYS, WalletMismatchFacts,
    WalletMismatchPlan, batch_review_condition, batch_review_group_key,
    connection_attention_account_prefix, connection_attention_changes,
    connection_attention_group_key, connection_item_conditions, connection_secret_condition,
    darf_due_conditions, darf_due_group_key, drift_conditions, integrity_condition,
    maturity_conditions, month_close_conditions, month_close_group_key, parse_month_key,
    plan_dispatch, reconcile_alerts, render_notification, retry_after_failure,
    routine_failed_condition, stale_conditions, wallet_mismatch_changes, wallet_mismatch_group_key,
    wallet_mismatch_plan,
};
pub use allocation::{
    AllocationComputation, AllocationStatus, BandType, ClassAllocationRow, ClassHoldingValue,
    ContributionClassResult, ContributionLock, ContributionRule, ContributionSimParams,
    ContributionSimResult, InvestableOverrides, PolicyRules, PolicyTargetInput,
    RebalanceClassResult, RebalanceMode, RebalanceRule, RebalanceSimResult, apply_rebalance_tax,
    compute_allocation, compute_band_bounds, simulate_contribution, simulate_rebalance,
    split_class_sale, validate_policy_targets,
};
pub use allocation_class::{AllocationClass, AssetKindClass, resolve_allocation_class};
pub use asset::{Asset, AssetKind, AssetStatus, ValuationMethod};
pub use benchmark::{
    BenchmarkCode, BenchmarkResult, INDEX_IBOV, INDEX_US_EQUITY, compute_benchmark,
    parse_benchmark_code, parse_policy_benchmark,
};
pub use calendar::{BR_CALENDAR, BusinessCalendar, Holiday, br_national_holidays, easter_sunday};
pub use cashflow::{
    CashflowMonthInput, CashflowMonthMetrics, CashflowSummaryMetrics,
    compute_cashflow_month_metrics, compute_cashflow_summary, compute_monthly_ledger_flows,
    validate_cashflow_month,
};
pub use curve::{BondIndexation, evaluate_lot_on_curve, parse_bond_terms};
pub use error::{DomainError, DomainErrorCode};
pub use goal::{Goal, GoalKind, GoalScope, GoalStatus};
pub use income::{
    INCOME_ENTRY_TYPES, IncomeAssetRow, IncomeClassRow, IncomeItem, IncomeMonth, IncomeSummary,
    IncomeSummaryInput, IncomeTypeAmount, collect_income_items, is_income_entry_type,
    summarize_income,
};
pub use institution::{Institution, InstitutionKind};
pub use json_number::{NumberTextError, decimal_from_number_text, quote_json_numbers};
pub use ledger::{
    EntrySource, EntryType, LedgerEntry, NewLedgerEntry, assign_sequence_priority,
    compute_fingerprint, validate_entry,
};
pub use market::{
    FxRate, IndexAccumulation, IndexKind, IndexValue, Price, compute_index_accumulation,
    resolve_ptax_sell,
};
pub use money::{
    Currency, Money, Quantity, Rate, canonical_decimal, parse_canonical_decimal,
    round_half_to_even, round_output_2,
};
pub use networth::{
    GroupBy, NetWorthChange, NetWorthGroup, NetWorthSummary, NetWorthTotal, Period, Scope,
    compute_networth, compute_networth_with_context,
};
pub use performance::{
    DAYS_PER_YEAR, DailyPositions, FlowContext, MwrResult, MwrStatus, PerformanceFlow,
    PerformancePeriod, PositionKey, PositionPoint, TwrPoint, TwrResult, amount_in_brl, annualize,
    compute_mwr, compute_performance_flows, compute_twr, daily_positions_from_rows, days_between,
    in_performance_boundary, is_declared_goods, real_return, resolve_period_from,
    unit_values_from_rows,
};
pub use position::{
    ConsumedLot, Holding, Lot, Position, RealizedGain, ReprocessedState, reprocess_ledger,
};
pub use quality::{
    AdjustmentIssue, DataQualityInput, DataQualityReport, QualityBlock, QualityIssue,
    SuspectPriceIssue, build_data_quality_report,
};
pub use snapshot::{
    HistoryGap, HistoryGranularity, NetWorthHistory, NetWorthHistoryPoint, PortfolioSnapshot,
    SnapshotPosition, aggregate_networth_history, compute_daily_snapshot, compute_networth_changes,
};
pub use valuation::{
    FreshnessStatus, MarketEvaluationInput, PositionValuation, Valuation, ValuationSource,
    evaluate_positions, evaluate_positions_with_market,
};
pub use variation::{NetWorthDecomposition, decompose_networth_change};
pub use wallet::{
    AssetReconciliation, ChainReadingInput, NetworkQuantity, NewWalletReading, QuantityComparison,
    ReadingSource, UnreadableInput, WalletReading, WalletStatus, institution_is_finer,
    precision_match, reconcile, reconcile_with,
};
