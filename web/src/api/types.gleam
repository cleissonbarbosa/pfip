//// Typed Gleam records and `gleam/dynamic/decode` decoders for ALL PFIP Phases 1–8
//// HTTP API payloads, SSE events, and structured error envelopes.
////
//// Money, quantities, and percentages are ALWAYS represented as canonical decimal
//// `String`s (AGENTS.md rule 3 — ZERO floating-point math for money).

import gleam/dict.{type Dict}
import gleam/dynamic/decode.{type Decoder}
import gleam/float
import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/order
import gleam/string

// ---------------------------------------------------------------------------
// Generic JSON representation (for dynamic fields like `audit.input` / `effect`)
// ---------------------------------------------------------------------------

/// Recursive JSON value used to inspect arbitrary structured objects such as
/// `audit_list` inputs/effects and `asset` terms without JavaScript FFI.
pub type JsonValue {
  JsonNull
  JsonBool(Bool)
  JsonInt(Int)
  JsonFloat(Float)
  JsonString(String)
  JsonArray(List(JsonValue))
  JsonObject(Dict(String, JsonValue))
}

/// Decodes any JSON value recursively using `gleam/dynamic/decode`.
pub fn json_value_decoder() -> Decoder(JsonValue) {
  use <- decode.recursive
  let null_decoder =
    decode.optional(decode.dynamic)
    |> decode.then(fn(opt) {
      case opt {
        None -> decode.success(JsonNull)
        Some(_) -> decode.failure(JsonNull, "Null")
      }
    })

  decode.one_of(null_decoder, or: [
    decode.bool |> decode.map(JsonBool),
    decode.int |> decode.map(JsonInt),
    decode.float |> decode.map(JsonFloat),
    decode.string |> decode.map(JsonString),
    decode.list(json_value_decoder()) |> decode.map(JsonArray),
    decode.dict(decode.string, json_value_decoder()) |> decode.map(JsonObject),
  ])
}

/// Formats a `JsonValue` into a compact human-readable string (no domain math).
pub fn json_value_to_string(value: JsonValue) -> String {
  case value {
    JsonNull -> "—"
    JsonBool(True) -> "Sim"
    JsonBool(False) -> "Não"
    JsonInt(n) -> int.to_string(n)
    JsonFloat(f) -> float.to_string(f)
    JsonString(s) -> s
    JsonArray(items) ->
      "[" <> string.join(list.map(items, json_value_to_string), ", ") <> "]"
    JsonObject(entries) -> {
      let pairs =
        entries
        |> dict.to_list
        |> list.sort(fn(a, b) { string.compare(a.0, b.0) })
        |> list.map(fn(pair) { pair.0 <> ": " <> json_value_to_string(pair.1) })
      case pairs {
        [] -> "{}"
        _ -> "{" <> string.join(pairs, ", ") <> "}"
      }
    }
  }
}

/// A single row in the Audit detail 3-column **Campo / Antes / Depois** table.
pub type AuditDiffRow {
  AuditDiffRow(field: String, before: String, after: String)
}

/// Extracts sorted **Campo / Antes / Depois** diff rows from an audit entry's `effect`.
pub fn extract_audit_diff_rows(effect: JsonValue) -> List(AuditDiffRow) {
  case effect {
    JsonObject(map) -> {
      let before_map = case dict.get(map, "before") {
        Ok(JsonObject(m)) -> Some(m)
        _ -> None
      }
      let after_map = case dict.get(map, "after") {
        Ok(JsonObject(m)) -> Some(m)
        _ ->
          case dict.get(map, "created") {
            Ok(JsonObject(m)) -> Some(m)
            _ -> None
          }
      }

      case before_map, after_map {
        Some(b), Some(a) -> build_diff_rows(b, a)
        None, Some(a) -> build_diff_rows(dict.new(), a)
        Some(b), None -> build_diff_rows(b, dict.new())
        None, None ->
          map
          |> dict.to_list
          |> list.filter(fn(pair) { pair.0 != "kind" })
          |> list.sort(fn(a, b) { string.compare(a.0, b.0) })
          |> list.map(fn(pair) {
            AuditDiffRow(
              field: pair.0,
              before: "—",
              after: json_value_to_string(pair.1),
            )
          })
      }
    }
    _ -> []
  }
}

fn build_diff_rows(
  before: Dict(String, JsonValue),
  after: Dict(String, JsonValue),
) -> List(AuditDiffRow) {
  let all_keys =
    list.append(dict.keys(before), dict.keys(after))
    |> list.unique
    |> list.sort(string.compare)

  list.map(all_keys, fn(k) {
    let before_str = case dict.get(before, k) {
      Ok(v) -> json_value_to_string(v)
      Error(Nil) -> "—"
    }
    let after_str = case dict.get(after, k) {
      Ok(v) -> json_value_to_string(v)
      Error(Nil) -> "—"
    }
    AuditDiffRow(field: k, before: before_str, after: after_str)
  })
}

/// Extracts key-value pairs from a JSON object (useful for rendering `input` or `terms`).
pub fn json_object_pairs(value: JsonValue) -> List(#(String, String)) {
  case value {
    JsonObject(map) ->
      map
      |> dict.to_list
      |> list.sort(fn(a, b) { string.compare(a.0, b.0) })
      |> list.map(fn(pair) { #(pair.0, json_value_to_string(pair.1)) })
    _ -> []
  }
}

/// Extracts the `"kind"` string from an audit `effect` JSON object, if present.
pub fn audit_effect_kind(effect: JsonValue) -> Option(String) {
  case effect {
    JsonObject(map) ->
      case dict.get(map, "kind") {
        Ok(JsonString(k)) -> Some(k)
        _ -> None
      }
    _ -> None
  }
}

// ---------------------------------------------------------------------------
// Common domain primitives
// ---------------------------------------------------------------------------

/// Monetary value with canonical decimal `amount` text and 3-letter `currency`.
pub type Money {
  Money(amount: String, currency: String)
}

/// Cursor pagination metadata.
pub type PageInfo {
  PageInfo(next_cursor: Option(String))
}

/// A stale or missing valuation/price issue reported inside a `QualityBlock` or `DataQualityResponse`.
pub type QualityIssue {
  QualityIssue(
    account_id: Int,
    account_name: String,
    asset_id: Option(Int),
    asset_name: Option(String),
    last_date: Option(String),
    age_days: Option(Int),
    threshold_days: Option(Int),
    reason: String,
  )
}

/// Incomplete history item inside a `QualityBlock` or `DataQualityResponse`.
pub type IncompleteHistoryIssue {
  IncompleteHistoryIssue(account_id: Int, account_name: String, reason: String)
}

/// Data quality metadata attached to read responses.
pub type QualityBlock {
  QualityBlock(
    as_of: String,
    oldest_data: Option(String),
    stale: List(QualityIssue),
    missing: List(QualityIssue),
    incomplete_history: List(IncompleteHistoryIssue),
  )
}

/// Structured HTTP error body from `crates/pfip-http/src/api.rs`.
pub type ApiErrorBody {
  ApiErrorBody(
    code: String,
    message: String,
    field: Option(String),
    hint: Option(String),
    suggestions: List(String),
  )
}

/// Top-level error envelope returned by the PFIP HTTP API.
pub type ApiErrorEnvelope {
  ApiErrorEnvelope(error: ApiErrorBody, quality: Option(JsonValue))
}

/// SSE `event: changed` payload streamed on `GET /api/v1/events`.
pub type DashboardEvent {
  DashboardEvent(
    areas: List(String),
    actor: String,
    at: String,
    reload_all: Bool,
  )
}

// ---------------------------------------------------------------------------
// 1. SessionInfo (`GET /api/v1/session`)
// ---------------------------------------------------------------------------

pub type DatabaseFile {
  DatabaseFile(path: Option(String), size_mb: Option(String))
}

pub type SessionInfo {
  SessionInfo(
    actor: String,
    authenticated: Bool,
    created_at: String,
    expires_at: String,
    ferrousdb_version: String,
    platform_version: String,
    schema_version: Int,
  )
}

// ---------------------------------------------------------------------------
// 2. OverviewResponse (`overview_get`)
// ---------------------------------------------------------------------------

pub type AccountsSummary {
  AccountsSummary(active: Int, stale: Int)
}

pub type AllocationSummary {
  AllocationSummary(classes_out_of_band: Int)
}

pub type LastRoutines {
  LastRoutines(daily_snapshot: Option(String), price_refresh: Option(String))
}

pub type PendingCounts {
  PendingCounts(
    alerts: AlertCounts,
    alerts_total: Int,
    darfs_due: Int,
    import_batches: Int,
  )
}

pub type OverviewResponse {
  OverviewResponse(
    accounts: AccountsSummary,
    allocation: AllocationSummary,
    change_30d_pct: Option(String),
    investable: Money,
    last_routines: LastRoutines,
    net_worth: Money,
    pending: PendingCounts,
    policy: Option(JsonValue),
    quality: QualityBlock,
    /// Up to five titles maturing in the next six months (Phase 6).
    next_maturities: List(MaturityItem),
  )
}

// ---------------------------------------------------------------------------
// 3. NetWorthResponse (`networth_get`)
// ---------------------------------------------------------------------------

pub type NetWorthTotal {
  NetWorthTotal(value: Money, quality: QualityBlock)
}

pub type NetWorthChange {
  NetWorthChange(
    period: String,
    from: Option(String),
    amount: Option(Money),
    pct: Option(String),
  )
}

pub type NetWorthGroup {
  NetWorthGroup(
    id: String,
    name: String,
    amount: Option(Money),
    pct: Option(String),
    quality: QualityBlock,
  )
}

pub type NetWorthResponse {
  NetWorthResponse(
    net_worth: NetWorthTotal,
    investable: NetWorthTotal,
    changes: List(NetWorthChange),
    groups: List(NetWorthGroup),
  )
}

// ---------------------------------------------------------------------------
// 4. NetWorthHistoryResponse (`networth_history`)
// ---------------------------------------------------------------------------

pub type HistoryGap {
  HistoryGap(from: String, to: String, missing_days: Int)
}

pub type NetWorthHistoryPoint {
  NetWorthHistoryPoint(
    date: String,
    net_worth: Money,
    investable: Money,
    daily_flow: Money,
    oldest_data: Option(String),
    stale_count: Int,
    missing_count: Int,
  )
}

pub type NetWorthHistoryResponse {
  NetWorthHistoryResponse(
    granularity: String,
    points: List(NetWorthHistoryPoint),
    gaps: List(HistoryGap),
  )
}

// ---------------------------------------------------------------------------
// 5. PositionListResponse (`position_list`)
// ---------------------------------------------------------------------------

pub type PositionItem {
  PositionItem(
    account_id: Int,
    account_name: String,
    asset_id: Int,
    asset_kind: String,
    asset_symbol: Option(String),
    asset_name: String,
    currency: String,
    quantity: String,
    total_cost_brl: Option(String),
    avg_price_brl: Option(String),
    value: Option(Money),
    value_brl: Option(String),
    share_pct: Option(String),
    unrealized_gain_brl: Option(String),
    data_date: Option(String),
    freshness: String,
    age_days: Option(Int),
  )
}

pub type PositionListResponse {
  PositionListResponse(
    items: List(PositionItem),
    quality: QualityBlock,
    page: PageInfo,
  )
}

// ---------------------------------------------------------------------------
// 6. AccountListResponse (`account_list`) & InstitutionListResponse
// ---------------------------------------------------------------------------

pub type AccountItem {
  AccountItem(
    id: Int,
    institution_id: Int,
    name: String,
    kind: String,
    tracking_mode: String,
    jurisdiction: String,
    currency: String,
    status: String,
    history_complete_since: Option(String),
    synthetic_asset_id: Option(Int),
    last_updated_at: Option(String),
    notes: Option(String),
    created_at: String,
    updated_at: String,
  )
}

pub type AccountListResponse {
  AccountListResponse(items: List(AccountItem), page: PageInfo)
}

pub type InstitutionItem {
  InstitutionItem(
    id: Int,
    name: String,
    kind: String,
    country: String,
    created_at: String,
  )
}

pub type InstitutionListResponse {
  InstitutionListResponse(items: List(InstitutionItem), page: PageInfo)
}

// ---------------------------------------------------------------------------
// 7. AssetDetail (`asset_get`)
// ---------------------------------------------------------------------------

pub type AssetRecord {
  AssetRecord(
    id: Int,
    symbol: Option(String),
    name: String,
    kind: String,
    currency: String,
    price_source: Option(String),
    reserved: Bool,
    status: String,
    identifiers: JsonValue,
    terms: JsonValue,
    created_at: String,
    updated_at: String,
  )
}

pub type AssetDetail {
  AssetDetail(asset: AssetRecord)
}

// ---------------------------------------------------------------------------
// 8. EntryListResponse (`entry_list`)
// ---------------------------------------------------------------------------

pub type LedgerEntryItem {
  LedgerEntryItem(
    id: Int,
    account_id: Int,
    date: String,
    settlement_date: Option(String),
    sequence: Int,
    entry_type: String,
    asset_id: Option(Int),
    quantity: Option(String),
    unit_price: Option(String),
    gross_amount: Option(String),
    fees: Option(String),
    tax_withheld: Option(String),
    net_amount: String,
    currency: String,
    fx_rate: Option(String),
    counterpart_account_id: Option(Int),
    related_entry_id: Option(Int),
    external_id: Option(String),
    fingerprint: String,
    source: String,
    notes: Option(String),
    created_by: String,
    created_at: String,
    voided_at: Option(String),
    voided_by: Option(String),
    void_reason: Option(String),
    import_batch_id: Option(Int),
    document_id: Option(Int),
  )
}

pub type EntryListResponse {
  EntryListResponse(items: List(LedgerEntryItem), page: PageInfo)
}

// ---------------------------------------------------------------------------
// 9. ValuationListResponse (`valuation_list`) & ValuationRecordResponse
// ---------------------------------------------------------------------------

pub type ValuationItem {
  ValuationItem(
    id: Int,
    account_id: Int,
    asset_id: Int,
    date: String,
    amount: String,
    currency: String,
    fx_rate: Option(String),
    source: String,
    notes: Option(String),
    created_by: String,
    created_at: String,
    voided_at: Option(String),
  )
}

pub type ValuationListResponse {
  ValuationListResponse(items: List(ValuationItem), page: PageInfo)
}

pub type ValuationRecordResponse {
  ValuationRecordResponse(
    valuation: ValuationItem,
    dry_run: Bool,
    audit_id: Option(Int),
  )
}

// ---------------------------------------------------------------------------
// 10. AuditListResponse (`audit_list`) & AuditUndoResponse
// ---------------------------------------------------------------------------

pub type AuditEntryItem {
  AuditEntryItem(
    id: Int,
    at: String,
    actor: String,
    capability: String,
    level: String,
    input: JsonValue,
    effect: JsonValue,
    reason: Option(String),
    undoes_id: Option(Int),
    undone_by_id: Option(Int),
    restore_point: Option(String),
  )
}

pub type AuditListResponse {
  AuditListResponse(items: List(AuditEntryItem), page: PageInfo)
}

pub type AuditUndoResponse {
  AuditUndoResponse(
    undone_audit_id: Int,
    restored_summary: String,
    dry_run: Bool,
    audit_id: Option(Int),
  )
}

// ---------------------------------------------------------------------------
// 11. DataQualityResponse (`data_quality_get`)
// ---------------------------------------------------------------------------

pub type SuspectPriceIssue {
  SuspectPriceIssue(
    asset_id: Int,
    asset_name: String,
    date: String,
    close: String,
    currency: String,
    source: String,
    reason: String,
  )
}

pub type UnexplainedAdjustmentIssue {
  UnexplainedAdjustmentIssue(
    entry_id: Int,
    account_id: Int,
    account_name: String,
    asset_id: Option(Int),
    asset_name: Option(String),
    date: String,
    notes: Option(String),
    reason: String,
  )
}

pub type ImportDivergenceIssue {
  ImportDivergenceIssue(
    batch_id: Int,
    document_id: Int,
    reason: String,
    committed_at: String,
    reconciliations: List(PositionReconciliation),
  )
}

pub type DataQualityResponse {
  DataQualityResponse(
    as_of: String,
    oldest_data: Option(String),
    total_issues: Int,
    stale_valuations: List(QualityIssue),
    missing_prices: List(QualityIssue),
    suspect_prices: List(SuspectPriceIssue),
    incomplete_history: List(IncompleteHistoryIssue),
    unexplained_adjustments: List(UnexplainedAdjustmentIssue),
    import_divergences: List(ImportDivergenceIssue),
  )
}

// ---------------------------------------------------------------------------
// 13. Phase 2 Import & Document types (`document_*`, `import_*`, `search_text`)
// ---------------------------------------------------------------------------

pub type DocumentRecord {
  DocumentRecord(
    id: Int,
    sha256: String,
    filename: String,
    mime: String,
    size_bytes: Int,
    text: Option(String),
    account_id: Option(Int),
    period_start: Option(String),
    period_end: Option(String),
    kind: String,
    registered_by: String,
    registered_at: String,
  )
}

pub type DocumentListResponse {
  DocumentListResponse(items: List(DocumentRecord), page: PageInfo)
}

pub type DocumentUploadResponse {
  DocumentUploadResponse(
    document: DocumentRecord,
    already_existed: Bool,
    existing_batch_ids: List(Int),
    recognized_importer: Option(String),
    ai_prompt: Option(String),
    audit_id: Option(Int),
  )
}

pub type ValidationIssue {
  ValidationIssue(
    code: String,
    severity: String,
    message: String,
    line_no: Option(Int),
    field: Option(String),
  )
}

pub type PositionReconciliation {
  PositionReconciliation(
    account_id: Int,
    asset_id: Option(Int),
    asset_ref: String,
    date: String,
    expected_quantity: String,
    declared_quantity: String,
    difference: String,
    matches: Bool,
  )
}

pub type OpeningReplacement {
  OpeningReplacement(
    entry_id: Int,
    account_id: Int,
    asset_id: Int,
    opening_date: String,
    opening_quantity: String,
    opening_cost: String,
    computed_quantity: String,
    computed_cost: String,
    quantity_matches: Bool,
    cost_matches: Bool,
  )
}

pub type ProposedNewAsset {
  ProposedNewAsset(
    asset_ref: String,
    kind: String,
    symbol: Option(String),
    name: String,
    currency: String,
    price_source: Option(String),
    reserved: Bool,
  )
}

pub type ImportValidationResult {
  ImportValidationResult(
    valid_for_commit: Bool,
    blockers: List(ValidationIssue),
    warnings: List(ValidationIssue),
    reconciliations: List(PositionReconciliation),
    opening_replacements: List(OpeningReplacement),
    unresolved_divergence: Bool,
  )
}

pub type ImportBatchRecord {
  ImportBatchRecord(
    id: Int,
    document_id: Int,
    status: String,
    importer: Option(String),
    created_by: String,
    created_at: String,
    committed_at: Option(String),
    period_start: Option(String),
    period_end: Option(String),
    new_assets: List(ProposedNewAsset),
    validation: ImportValidationResult,
  )
}

pub type ImportBatchListResponse {
  ImportBatchListResponse(items: List(ImportBatchRecord), page: PageInfo)
}

pub type ImportEntryRecord {
  ImportEntryRecord(
    id: Int,
    batch_id: Int,
    line_no: Int,
    payload: JsonValue,
    source_ref: Option(String),
    status: String,
    issues: List(ValidationIssue),
    ledger_entry_id: Option(Int),
  )
}

pub type ImportDeclaredPositionRecord {
  ImportDeclaredPositionRecord(
    id: Int,
    batch_id: Int,
    account_id: Int,
    asset_ref: String,
    quantity: String,
    date: String,
  )
}

pub type ImportBatchDetailResponse {
  ImportBatchDetailResponse(
    batch: ImportBatchRecord,
    document: DocumentRecord,
    entries: List(ImportEntryRecord),
    declared_positions: List(ImportDeclaredPositionRecord),
  )
}

pub type ImportRunResponse {
  ImportRunResponse(
    batch: ImportBatchRecord,
    entries: List(ImportEntryRecord),
    declared_positions: List(ImportDeclaredPositionRecord),
    dry_run: Bool,
    audit_id: Option(Int),
  )
}

pub type PositionEffect {
  PositionEffect(
    account_id: Int,
    asset_id: Int,
    quantity_before: String,
    quantity_after: String,
    avg_price_before: Option(String),
    avg_price_after: Option(String),
  )
}

pub type ImportBatchCommitResponse {
  ImportBatchCommitResponse(
    batch: ImportBatchRecord,
    committed_entry_ids: List(Int),
    skipped_duplicate_count: Int,
    skipped_excluded_count: Int,
    created_asset_ids: List(Int),
    replaced_opening_entry_ids: List(Int),
    position_effects: List(PositionEffect),
    restore_point: Option(String),
    dry_run: Bool,
    audit_id: Option(Int),
  )
}

pub type ImportBatchDiscardResponse {
  ImportBatchDiscardResponse(
    batch: ImportBatchRecord,
    dry_run: Bool,
    audit_id: Option(Int),
  )
}

pub type SearchHit {
  SearchHit(
    entity_type: String,
    entity_id: Int,
    title: String,
    snippet: String,
    score_rank: Int,
  )
}

pub type SearchTextResponse {
  SearchTextResponse(
    query: String,
    normalized_query: String,
    total: Int,
    items: List(SearchHit),
  )
}

// ---------------------------------------------------------------------------
// 12. AllocationClassListResponse (`allocation_class_list`)
// ---------------------------------------------------------------------------

pub type AllocationClassItem {
  AllocationClassItem(
    id: Int,
    code: String,
    name: String,
    sort_order: Int,
    archived: Bool,
    default_asset_kinds: List(String),
  )
}

pub type AllocationClassListResponse {
  AllocationClassListResponse(items: List(AllocationClassItem))
}

// ---------------------------------------------------------------------------
// 13. PriceGetResponse (`price_get`)
// ---------------------------------------------------------------------------

pub type PriceItem {
  PriceItem(
    id: Int,
    asset_id: Int,
    date: String,
    close: String,
    currency: String,
    source: String,
    collected_at: String,
    suspect: Bool,
  )
}

pub type PriceGetResponse {
  PriceGetResponse(
    asset_id: Int,
    asset_name: String,
    asset_symbol: Option(String),
    items: List(PriceItem),
    page: PageInfo,
  )
}

// ---------------------------------------------------------------------------
// 14. Phase 3 — Allocation Policy (`policy_get`)
// ---------------------------------------------------------------------------

pub type PolicyTargetItem {
  PolicyTargetItem(
    allocation_class_id: Int,
    class_code: String,
    class_name: String,
    target_pct: String,
    band_pct: String,
  )
}

pub type AllocationPolicySummary {
  AllocationPolicySummary(
    id: Int,
    version: Int,
    status: String,
    effective_from: String,
    reason: Option(String),
    created_by: String,
    created_at: String,
  )
}

pub type AllocationPolicyRecord {
  AllocationPolicyRecord(
    id: Int,
    version: Int,
    status: String,
    effective_from: String,
    rules: JsonValue,
    text: String,
    reason: Option(String),
    created_by: String,
    created_at: String,
    targets: List(PolicyTargetItem),
  )
}

pub type PolicyGetResponse {
  PolicyGetResponse(
    policy: Option(AllocationPolicyRecord),
    history: List(AllocationPolicySummary),
  )
}

// ---------------------------------------------------------------------------
// 15. Phase 3 — Allocation vs Target (`allocation_get`)
// ---------------------------------------------------------------------------

pub type ClassAllocationItem {
  ClassAllocationItem(
    allocation_class_id: Int,
    class_code: String,
    class_name: String,
    value_brl: String,
    actual_pct: String,
    target_pct: String,
    band_pct: String,
    lower_bound_pct: String,
    upper_bound_pct: String,
    deviation_pct: String,
    deviation_amount_brl: String,
    status: String,
  )
}

pub type AllocationBreakdownItem {
  AllocationBreakdownItem(
    key: String,
    label: String,
    value_brl: String,
    pct: String,
  )
}

pub type AllocationGetResponse {
  AllocationGetResponse(
    as_of: String,
    policy_version: Option(Int),
    effective_from: Option(String),
    band_type: Option(String),
    investable_total: Money,
    classes_out_of_band: Int,
    total_abs_deviation_pct: String,
    classes: List(ClassAllocationItem),
    by_kind: List(AllocationBreakdownItem),
    by_currency: List(AllocationBreakdownItem),
    by_institution: List(AllocationBreakdownItem),
    quality: QualityBlock,
  )
}

// ---------------------------------------------------------------------------
// 16. Phase 3 — Contribution Simulation (`contribution_simulate`)
// ---------------------------------------------------------------------------

pub type ClassPositionItem {
  ClassPositionItem(
    asset_id: Int,
    symbol: Option(String),
    name: String,
    account_id: Option(Int),
    account_name: Option(String),
    value_brl: String,
    weight_in_class_pct: String,
  )
}

pub type ContributionClassItem {
  ContributionClassItem(
    allocation_class_id: Int,
    class_code: String,
    class_name: String,
    current_value_brl: String,
    allocated_amount_brl: String,
    pct_before: String,
    pct_after: String,
    target_pct: String,
    deviation_before_pct: String,
    deviation_after_pct: String,
    locked: Bool,
    excluded: Bool,
    positions: List(ClassPositionItem),
  )
}

pub type ContributionSimulateResponse {
  ContributionSimulateResponse(
    as_of: String,
    policy_version: Int,
    amount: String,
    investable_before_brl: String,
    investable_after_brl: String,
    total_abs_deviation_before_pct: String,
    total_abs_deviation_after_pct: String,
    classes: List(ContributionClassItem),
    quality: QualityBlock,
  )
}

// ---------------------------------------------------------------------------
// 17. Phase 3 — Rebalance Simulation (`rebalance_simulate`)
// ---------------------------------------------------------------------------

pub type RebalanceClassItem {
  RebalanceClassItem(
    allocation_class_id: Int,
    class_code: String,
    class_name: String,
    current_value_brl: String,
    sellable_value_brl: String,
    sell_amount_brl: String,
    buy_amount_brl: String,
    non_adjustable_by_sale: Bool,
    pct_before: String,
    pct_after: String,
    target_pct: String,
    deviation_before_pct: String,
    deviation_after_pct: String,
    status_before: String,
    /// Phase 7: estimated tax of the class's simulated sales. `None` when the
    /// platform sent no estimate.
    estimated_tax_brl: Option(String),
  )
}

/// Phase 7: a position whose simulated sale has no tax estimate, with the reason.
pub type TaxNotEstimatedItem {
  TaxNotEstimatedItem(
    allocation_class_id: Int,
    asset_id: Int,
    asset_name: String,
    account_id: Int,
    account_name: String,
    sale_brl: String,
    reason: String,
  )
}

pub type RebalanceSimulateResponse {
  RebalanceSimulateResponse(
    as_of: String,
    policy_version: Int,
    mode: String,
    investable_total_brl: String,
    total_sell_brl: String,
    total_buy_brl: String,
    estimated_tax_brl: Option(String),
    tax_estimate_available: Bool,
    /// Phase 7: some positions were left without an estimate; the total is partial.
    tax_estimate_partial: Bool,
    tax_not_estimated: List(TaxNotEstimatedItem),
    tax_note: String,
    months_of_contribution_equivalent: Option(String),
    total_abs_deviation_before_pct: String,
    total_abs_deviation_after_pct: String,
    classes: List(RebalanceClassItem),
    quality: QualityBlock,
  )
}

// ---------------------------------------------------------------------------
// 18. Phase 3 — Monthly Cashflow (`cashflow_get`, `cashflow_record`)
// ---------------------------------------------------------------------------

pub type CashflowMonthView {
  CashflowMonthView(
    month: String,
    income: String,
    expenses: String,
    extraordinary_income: String,
    extraordinary_expenses: String,
    savings: String,
    savings_rate_pct: Option(String),
    net_contribution: String,
    difference: String,
    passive_income: String,
    notes: Option(String),
    updated_at: Option(String),
  )
}

pub type CashflowSummary {
  CashflowSummary(
    months_recorded: Int,
    low_confidence_averages: Bool,
    recurring_expenses_12m_avg: Option(String),
    passive_income_12m_avg: Option(String),
    expense_coverage_pct: Option(String),
    avg_monthly_net_contribution_12m: Option(String),
  )
}

pub type CashflowGetResponse {
  CashflowGetResponse(months: List(CashflowMonthView), summary: CashflowSummary)
}

pub type CashflowRecordResponse {
  CashflowRecordResponse(
    cashflow: CashflowMonthView,
    dry_run: Bool,
    audit_id: Option(Int),
  )
}

// ---------------------------------------------------------------------------
// 19. Phase 3 — Decisions & Reports (`decision_list`, `report_list`, `report_get`)
// ---------------------------------------------------------------------------

pub type DecisionRecord {
  DecisionRecord(
    id: Int,
    date: String,
    title: String,
    body: String,
    context: JsonValue,
    report_id: Option(Int),
    review_on: Option(String),
    created_by: String,
    created_at: String,
  )
}

pub type DecisionListResponse {
  DecisionListResponse(items: List(DecisionRecord), page: PageInfo)
}

pub type ReportSummary {
  ReportSummary(
    id: Int,
    kind: String,
    title: String,
    period: Option(String),
    created_by: String,
    created_at: String,
  )
}

pub type ReportRecord {
  ReportRecord(
    id: Int,
    kind: String,
    title: String,
    period: Option(String),
    body: String,
    data: JsonValue,
    created_by: String,
    created_at: String,
  )
}

pub type ReportListResponse {
  ReportListResponse(items: List(ReportSummary), page: PageInfo)
}

pub type ReportGetResponse {
  ReportGetResponse(report: ReportRecord, decisions: List(DecisionRecord))
}

// ---------------------------------------------------------------------------
// Decoder helpers
// ---------------------------------------------------------------------------

fn opt_field(
  name: String,
  inner: Decoder(a),
  next: fn(Option(a)) -> Decoder(b),
) -> Decoder(b) {
  decode.optional_field(name, None, decode.optional(inner), next)
}

fn list_field_or_empty(
  name: String,
  inner: Decoder(a),
  next: fn(List(a)) -> Decoder(b),
) -> Decoder(b) {
  decode.optional_field(name, [], decode.list(inner), next)
}

fn string_field_or(
  name: String,
  default: String,
  next: fn(String) -> Decoder(b),
) -> Decoder(b) {
  opt_field(name, decode.string, fn(opt) { next(option.unwrap(opt, default)) })
}

fn string_field_any(
  primary: String,
  fallbacks: List(String),
  next: fn(String) -> Decoder(b),
) -> Decoder(b) {
  decode.one_of(
    decode.at([primary], decode.string),
    list.map(fallbacks, fn(k) { decode.at([k], decode.string) }),
  )
  |> decode.then(next)
}

fn opt_string_field_any(
  primary: String,
  fallbacks: List(String),
  next: fn(Option(String)) -> Decoder(b),
) -> Decoder(b) {
  let extras =
    list.append(
      list.map(fallbacks, fn(k) {
        decode.at([k], decode.string) |> decode.map(Some)
      }),
      [decode.success(None)],
    )
  decode.one_of(decode.at([primary], decode.string) |> decode.map(Some), extras)
  |> decode.then(next)
}

// ---------------------------------------------------------------------------
// Decoders
// ---------------------------------------------------------------------------

pub fn money_decoder() -> Decoder(Money) {
  use amount <- decode.field("amount", decode.string)
  use currency <- decode.field("currency", decode.string)
  decode.success(Money(amount:, currency:))
}

pub fn page_info_decoder() -> Decoder(PageInfo) {
  use next_cursor <- opt_field("next_cursor", decode.string)
  decode.success(PageInfo(next_cursor:))
}

pub fn quality_issue_decoder() -> Decoder(QualityIssue) {
  use account_id <- decode.field("account_id", decode.int)
  use account_name <- decode.field("account_name", decode.string)
  use asset_id <- opt_field("asset_id", decode.int)
  use asset_name <- opt_field("asset_name", decode.string)
  use last_date <- opt_field("last_date", decode.string)
  use age_days <- opt_field("age_days", decode.int)
  use threshold_days <- opt_field("threshold_days", decode.int)
  use reason <- decode.field("reason", decode.string)
  decode.success(QualityIssue(
    account_id:,
    account_name:,
    asset_id:,
    asset_name:,
    last_date:,
    age_days:,
    threshold_days:,
    reason:,
  ))
}

pub fn incomplete_history_issue_decoder() -> Decoder(IncompleteHistoryIssue) {
  use account_id <- decode.field("account_id", decode.int)
  use account_name <- decode.field("account_name", decode.string)
  use reason <- decode.field("reason", decode.string)
  decode.success(IncompleteHistoryIssue(account_id:, account_name:, reason:))
}

pub fn quality_block_decoder() -> Decoder(QualityBlock) {
  use as_of <- decode.field("as_of", decode.string)
  use oldest_data <- opt_field("oldest_data", decode.string)
  use stale <- list_field_or_empty("stale", quality_issue_decoder())
  use missing <- list_field_or_empty("missing", quality_issue_decoder())
  use incomplete_history <- list_field_or_empty(
    "incomplete_history",
    incomplete_history_issue_decoder(),
  )
  decode.success(QualityBlock(
    as_of:,
    oldest_data:,
    stale:,
    missing:,
    incomplete_history:,
  ))
}

pub fn api_error_body_decoder() -> Decoder(ApiErrorBody) {
  use code <- decode.field("code", decode.string)
  use message <- decode.field("message", decode.string)
  use field <- opt_field("field", decode.string)
  use hint <- opt_field("hint", decode.string)
  use suggestions <- list_field_or_empty("suggestions", decode.string)
  decode.success(ApiErrorBody(code:, message:, field:, hint:, suggestions:))
}

pub fn api_error_envelope_decoder() -> Decoder(ApiErrorEnvelope) {
  use error <- decode.field("error", api_error_body_decoder())
  use quality <- opt_field("quality", json_value_decoder())
  decode.success(ApiErrorEnvelope(error:, quality:))
}

pub fn dashboard_event_decoder() -> Decoder(DashboardEvent) {
  use areas <- list_field_or_empty("areas", decode.string)
  use actor <- decode.optional_field("actor", "pfip", decode.string)
  use at <- decode.optional_field("at", "", decode.string)
  use reload_all <- decode.optional_field("reload_all", False, decode.bool)
  decode.success(DashboardEvent(areas:, actor:, at:, reload_all:))
}

pub fn database_file_decoder() -> Decoder(DatabaseFile) {
  let file = {
    use path <- decode.field("path", decode.optional(decode.string))
    use size_mb <- decode.field("size_mb", decode.optional(decode.string))
    decode.success(DatabaseFile(path:, size_mb:))
  }
  use database_file <- decode.field("database_file", file)
  decode.success(database_file)
}

pub fn session_info_decoder() -> Decoder(SessionInfo) {
  use actor <- decode.field("actor", decode.string)
  use authenticated <- decode.field("authenticated", decode.bool)
  use created_at <- decode.field("created_at", decode.string)
  use expires_at <- decode.field("expires_at", decode.string)
  use ferrousdb_version <- decode.field("ferrousdb_version", decode.string)
  use platform_version <- decode.field("platform_version", decode.string)
  use schema_version <- decode.field("schema_version", decode.int)
  decode.success(SessionInfo(
    actor:,
    authenticated:,
    created_at:,
    expires_at:,
    ferrousdb_version:,
    platform_version:,
    schema_version:,
  ))
}

pub fn accounts_summary_decoder() -> Decoder(AccountsSummary) {
  use active <- decode.field("active", decode.int)
  use stale <- decode.field("stale", decode.int)
  decode.success(AccountsSummary(active:, stale:))
}

pub fn allocation_summary_decoder() -> Decoder(AllocationSummary) {
  use classes_out_of_band <- decode.field("classes_out_of_band", decode.int)
  decode.success(AllocationSummary(classes_out_of_band:))
}

pub fn last_routines_decoder() -> Decoder(LastRoutines) {
  use daily_snapshot <- opt_field("daily_snapshot", decode.string)
  use price_refresh <- opt_field("price_refresh", decode.string)
  decode.success(LastRoutines(daily_snapshot:, price_refresh:))
}

pub fn pending_counts_decoder() -> Decoder(PendingCounts) {
  use alerts <- decode.field("alerts", alert_counts_decoder())
  use alerts_total <- decode.optional_field("alerts_total", 0, decode.int)
  use darfs_due <- decode.field("darfs_due", decode.int)
  use import_batches <- decode.field("import_batches", decode.int)
  decode.success(PendingCounts(
    alerts:,
    alerts_total:,
    darfs_due:,
    import_batches:,
  ))
}

pub fn overview_response_decoder() -> Decoder(OverviewResponse) {
  use accounts <- decode.field("accounts", accounts_summary_decoder())
  use allocation <- decode.optional_field(
    "allocation",
    AllocationSummary(classes_out_of_band: 0),
    allocation_summary_decoder(),
  )
  use change_30d_pct <- opt_field("change_30d_pct", decode.string)
  use investable <- decode.field("investable", money_decoder())
  use last_routines <- decode.field("last_routines", last_routines_decoder())
  use net_worth <- decode.field("net_worth", money_decoder())
  use pending <- decode.field("pending", pending_counts_decoder())
  use policy <- opt_field("policy", json_value_decoder())
  use quality <- decode.field("quality", quality_block_decoder())
  use next_maturities <- list_field_or_empty(
    "next_maturities",
    maturity_item_decoder(),
  )
  decode.success(OverviewResponse(
    accounts:,
    allocation:,
    change_30d_pct:,
    investable:,
    last_routines:,
    net_worth:,
    pending:,
    policy:,
    quality:,
    next_maturities:,
  ))
}

pub fn networth_total_decoder() -> Decoder(NetWorthTotal) {
  use value <- decode.field("value", money_decoder())
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(NetWorthTotal(value:, quality:))
}

pub fn networth_change_decoder() -> Decoder(NetWorthChange) {
  use period <- decode.field("period", decode.string)
  use from <- opt_field("from", decode.string)
  use amount <- opt_field("amount", money_decoder())
  use pct <- opt_field("pct", decode.string)
  decode.success(NetWorthChange(period:, from:, amount:, pct:))
}

pub fn networth_group_decoder() -> Decoder(NetWorthGroup) {
  use id <- decode.field("id", decode.string)
  use name <- decode.field("name", decode.string)
  use amount <- opt_field("amount", money_decoder())
  use pct <- opt_field("pct", decode.string)
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(NetWorthGroup(id:, name:, amount:, pct:, quality:))
}

pub fn networth_response_decoder() -> Decoder(NetWorthResponse) {
  use net_worth <- decode.field("net_worth", networth_total_decoder())
  use investable <- decode.field("investable", networth_total_decoder())
  use changes <- list_field_or_empty("changes", networth_change_decoder())
  use groups <- list_field_or_empty("groups", networth_group_decoder())
  decode.success(NetWorthResponse(net_worth:, investable:, changes:, groups:))
}

pub fn history_gap_decoder() -> Decoder(HistoryGap) {
  use from <- decode.field("from", decode.string)
  use to <- decode.field("to", decode.string)
  use missing_days <- decode.field("missing_days", decode.int)
  decode.success(HistoryGap(from:, to:, missing_days:))
}

pub fn networth_history_point_decoder() -> Decoder(NetWorthHistoryPoint) {
  use date <- decode.field("date", decode.string)
  use net_worth <- decode.field("net_worth", money_decoder())
  use investable <- decode.field("investable", money_decoder())
  use daily_flow <- decode.field("daily_flow", money_decoder())
  use oldest_data <- opt_field("oldest_data", decode.string)
  use stale_count <- decode.optional_field("stale_count", 0, decode.int)
  use missing_count <- decode.optional_field("missing_count", 0, decode.int)
  decode.success(NetWorthHistoryPoint(
    date:,
    net_worth:,
    investable:,
    daily_flow:,
    oldest_data:,
    stale_count:,
    missing_count:,
  ))
}

pub fn networth_history_response_decoder() -> Decoder(NetWorthHistoryResponse) {
  use granularity <- decode.field("granularity", decode.string)
  use points <- list_field_or_empty("points", networth_history_point_decoder())
  use gaps <- list_field_or_empty("gaps", history_gap_decoder())
  decode.success(NetWorthHistoryResponse(granularity:, points:, gaps:))
}

pub fn position_item_decoder() -> Decoder(PositionItem) {
  use account_id <- decode.field("account_id", decode.int)
  use account_name <- decode.field("account_name", decode.string)
  use asset_id <- decode.field("asset_id", decode.int)
  use asset_kind <- decode.field("asset_kind", decode.string)
  use asset_symbol <- opt_field("asset_symbol", decode.string)
  use asset_name <- decode.field("asset_name", decode.string)
  use currency <- decode.field("currency", decode.string)
  use quantity <- decode.field("quantity", decode.string)
  use total_cost_brl <- opt_field("total_cost_brl", decode.string)
  use avg_price_brl <- opt_field("avg_price_brl", decode.string)
  use value <- opt_field("value", money_decoder())
  use value_brl <- opt_field("value_brl", decode.string)
  use share_pct <- opt_field("share_pct", decode.string)
  use unrealized_gain_brl <- opt_field("unrealized_gain_brl", decode.string)
  use data_date <- opt_field("data_date", decode.string)
  use freshness <- decode.field("freshness", decode.string)
  use age_days <- opt_field("age_days", decode.int)
  decode.success(PositionItem(
    account_id:,
    account_name:,
    asset_id:,
    asset_kind:,
    asset_symbol:,
    asset_name:,
    currency:,
    quantity:,
    total_cost_brl:,
    avg_price_brl:,
    value:,
    value_brl:,
    share_pct:,
    unrealized_gain_brl:,
    data_date:,
    freshness:,
    age_days:,
  ))
}

pub fn position_list_response_decoder() -> Decoder(PositionListResponse) {
  use items <- list_field_or_empty("items", position_item_decoder())
  use quality <- decode.field("quality", quality_block_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(PositionListResponse(items:, quality:, page:))
}

pub fn account_item_decoder() -> Decoder(AccountItem) {
  use id <- decode.field("id", decode.int)
  use institution_id <- decode.field("institution_id", decode.int)
  use name <- decode.field("name", decode.string)
  use kind <- decode.field("kind", decode.string)
  use tracking_mode <- decode.field("tracking_mode", decode.string)
  use jurisdiction <- decode.field("jurisdiction", decode.string)
  use currency <- decode.field("currency", decode.string)
  use status <- decode.field("status", decode.string)
  use history_complete_since <- opt_field(
    "history_complete_since",
    decode.string,
  )
  use synthetic_asset_id <- opt_field("synthetic_asset_id", decode.int)
  use last_updated_at <- opt_field("last_updated_at", decode.string)
  use notes <- opt_field("notes", decode.string)
  use created_at <- decode.field("created_at", decode.string)
  use updated_at <- decode.field("updated_at", decode.string)
  decode.success(AccountItem(
    id:,
    institution_id:,
    name:,
    kind:,
    tracking_mode:,
    jurisdiction:,
    currency:,
    status:,
    history_complete_since:,
    synthetic_asset_id:,
    last_updated_at:,
    notes:,
    created_at:,
    updated_at:,
  ))
}

pub fn account_list_response_decoder() -> Decoder(AccountListResponse) {
  use items <- list_field_or_empty("items", account_item_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(AccountListResponse(items:, page:))
}

pub fn institution_item_decoder() -> Decoder(InstitutionItem) {
  use id <- decode.field("id", decode.int)
  use name <- decode.field("name", decode.string)
  use kind <- decode.field("kind", decode.string)
  use country <- decode.field("country", decode.string)
  use created_at <- decode.field("created_at", decode.string)
  decode.success(InstitutionItem(id:, name:, kind:, country:, created_at:))
}

pub fn institution_list_response_decoder() -> Decoder(InstitutionListResponse) {
  use items <- list_field_or_empty("items", institution_item_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(InstitutionListResponse(items:, page:))
}

pub fn asset_record_decoder() -> Decoder(AssetRecord) {
  use id <- decode.field("id", decode.int)
  use symbol <- opt_field("symbol", decode.string)
  use name <- decode.field("name", decode.string)
  use kind <- decode.field("kind", decode.string)
  use currency <- decode.field("currency", decode.string)
  use price_source <- opt_field("price_source", decode.string)
  use reserved <- decode.optional_field("reserved", False, decode.bool)
  use status <- decode.field("status", decode.string)
  use identifiers <- decode.optional_field(
    "identifiers",
    JsonObject(dict.new()),
    json_value_decoder(),
  )
  use terms <- decode.optional_field(
    "terms",
    JsonObject(dict.new()),
    json_value_decoder(),
  )
  use created_at <- decode.field("created_at", decode.string)
  use updated_at <- decode.field("updated_at", decode.string)
  decode.success(AssetRecord(
    id:,
    symbol:,
    name:,
    kind:,
    currency:,
    price_source:,
    reserved:,
    status:,
    identifiers:,
    terms:,
    created_at:,
    updated_at:,
  ))
}

pub fn asset_detail_decoder() -> Decoder(AssetDetail) {
  use asset <- decode.field("asset", asset_record_decoder())
  decode.success(AssetDetail(asset:))
}

pub fn ledger_entry_item_decoder() -> Decoder(LedgerEntryItem) {
  use id <- decode.field("id", decode.int)
  use account_id <- decode.field("account_id", decode.int)
  use date <- decode.field("date", decode.string)
  use settlement_date <- opt_field("settlement_date", decode.string)
  use sequence <- decode.field("sequence", decode.int)
  use entry_type <- decode.field("type", decode.string)
  use asset_id <- opt_field("asset_id", decode.int)
  use quantity <- opt_field("quantity", decode.string)
  use unit_price <- opt_field("unit_price", decode.string)
  use gross_amount <- opt_field("gross_amount", decode.string)
  use fees <- opt_field("fees", decode.string)
  use tax_withheld <- opt_field("tax_withheld", decode.string)
  use net_amount <- decode.field("net_amount", decode.string)
  use currency <- decode.field("currency", decode.string)
  use fx_rate <- opt_field("fx_rate", decode.string)
  use counterpart_account_id <- opt_field("counterpart_account_id", decode.int)
  use related_entry_id <- opt_field("related_entry_id", decode.int)
  use external_id <- opt_field("external_id", decode.string)
  use fingerprint <- decode.field("fingerprint", decode.string)
  use source <- decode.field("source", decode.string)
  use notes <- opt_field("notes", decode.string)
  use created_by <- decode.field("created_by", decode.string)
  use created_at <- decode.field("created_at", decode.string)
  use voided_at <- opt_field("voided_at", decode.string)
  use voided_by <- opt_field("voided_by", decode.string)
  use void_reason <- opt_field("void_reason", decode.string)
  use import_batch_id <- opt_field("import_batch_id", decode.int)
  use document_id <- opt_field("document_id", decode.int)
  decode.success(LedgerEntryItem(
    id:,
    account_id:,
    date:,
    settlement_date:,
    sequence:,
    entry_type:,
    asset_id:,
    quantity:,
    unit_price:,
    gross_amount:,
    fees:,
    tax_withheld:,
    net_amount:,
    currency:,
    fx_rate:,
    counterpart_account_id:,
    related_entry_id:,
    external_id:,
    fingerprint:,
    source:,
    notes:,
    created_by:,
    created_at:,
    voided_at:,
    voided_by:,
    void_reason:,
    import_batch_id:,
    document_id:,
  ))
}

pub fn entry_list_response_decoder() -> Decoder(EntryListResponse) {
  use items <- list_field_or_empty("items", ledger_entry_item_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(EntryListResponse(items:, page:))
}

pub fn valuation_item_decoder() -> Decoder(ValuationItem) {
  use id <- decode.field("id", decode.int)
  use account_id <- decode.field("account_id", decode.int)
  use asset_id <- decode.field("asset_id", decode.int)
  use date <- decode.field("date", decode.string)
  use amount <- decode.field("amount", decode.string)
  use currency <- decode.field("currency", decode.string)
  use fx_rate <- opt_field("fx_rate", decode.string)
  use source <- decode.field("source", decode.string)
  use notes <- opt_field("notes", decode.string)
  use created_by <- decode.field("created_by", decode.string)
  use created_at <- decode.field("created_at", decode.string)
  use voided_at <- opt_field("voided_at", decode.string)
  decode.success(ValuationItem(
    id:,
    account_id:,
    asset_id:,
    date:,
    amount:,
    currency:,
    fx_rate:,
    source:,
    notes:,
    created_by:,
    created_at:,
    voided_at:,
  ))
}

pub fn valuation_list_response_decoder() -> Decoder(ValuationListResponse) {
  use items <- list_field_or_empty("items", valuation_item_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(ValuationListResponse(items:, page:))
}

pub fn valuation_record_response_decoder() -> Decoder(ValuationRecordResponse) {
  use valuation <- decode.field("valuation", valuation_item_decoder())
  use dry_run <- decode.optional_field("dry_run", False, decode.bool)
  use audit_id <- opt_field("audit_id", decode.int)
  decode.success(ValuationRecordResponse(valuation:, dry_run:, audit_id:))
}

pub fn audit_entry_item_decoder() -> Decoder(AuditEntryItem) {
  use id <- decode.field("id", decode.int)
  use at <- decode.field("at", decode.string)
  use actor <- decode.field("actor", decode.string)
  use capability <- decode.field("capability", decode.string)
  use level <- decode.field("level", decode.string)
  use input <- decode.field("input", json_value_decoder())
  use effect <- decode.field("effect", json_value_decoder())
  use reason <- opt_field("reason", decode.string)
  use undoes_id <- opt_field("undoes_id", decode.int)
  use undone_by_id <- opt_field("undone_by_id", decode.int)
  use restore_point <- opt_field("restore_point", decode.string)
  decode.success(AuditEntryItem(
    id:,
    at:,
    actor:,
    capability:,
    level:,
    input:,
    effect:,
    reason:,
    undoes_id:,
    undone_by_id:,
    restore_point:,
  ))
}

pub fn audit_list_response_decoder() -> Decoder(AuditListResponse) {
  use items <- list_field_or_empty("items", audit_entry_item_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(AuditListResponse(items:, page:))
}

pub fn audit_undo_response_decoder() -> Decoder(AuditUndoResponse) {
  use undone_audit_id <- decode.field("undone_audit_id", decode.int)
  use restored_summary <- decode.field("restored_summary", decode.string)
  use dry_run <- decode.optional_field("dry_run", False, decode.bool)
  use audit_id <- opt_field("audit_id", decode.int)
  decode.success(AuditUndoResponse(
    undone_audit_id:,
    restored_summary:,
    dry_run:,
    audit_id:,
  ))
}

pub fn suspect_price_issue_decoder() -> Decoder(SuspectPriceIssue) {
  use asset_id <- decode.field("asset_id", decode.int)
  use asset_name <- decode.field("asset_name", decode.string)
  use date <- decode.field("date", decode.string)
  use close <- decode.field("close", decode.string)
  use currency <- decode.field("currency", decode.string)
  use source <- decode.field("source", decode.string)
  use reason <- decode.field("reason", decode.string)
  decode.success(SuspectPriceIssue(
    asset_id:,
    asset_name:,
    date:,
    close:,
    currency:,
    source:,
    reason:,
  ))
}

pub fn unexplained_adjustment_issue_decoder() -> Decoder(
  UnexplainedAdjustmentIssue,
) {
  use entry_id <- decode.field("entry_id", decode.int)
  use account_id <- decode.field("account_id", decode.int)
  use account_name <- decode.field("account_name", decode.string)
  use asset_id <- opt_field("asset_id", decode.int)
  use asset_name <- opt_field("asset_name", decode.string)
  use date <- decode.field("date", decode.string)
  use notes <- opt_field("notes", decode.string)
  use reason <- decode.field("reason", decode.string)
  decode.success(UnexplainedAdjustmentIssue(
    entry_id:,
    account_id:,
    account_name:,
    asset_id:,
    asset_name:,
    date:,
    notes:,
    reason:,
  ))
}

pub fn data_quality_response_decoder() -> Decoder(DataQualityResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use oldest_data <- opt_field("oldest_data", decode.string)
  use total_issues <- decode.field("total_issues", decode.int)
  use stale_valuations <- list_field_or_empty(
    "stale_valuations",
    quality_issue_decoder(),
  )
  use missing_prices <- list_field_or_empty(
    "missing_prices",
    quality_issue_decoder(),
  )
  use suspect_prices <- list_field_or_empty(
    "suspect_prices",
    suspect_price_issue_decoder(),
  )
  use incomplete_history <- list_field_or_empty(
    "incomplete_history",
    incomplete_history_issue_decoder(),
  )
  use unexplained_adjustments <- list_field_or_empty(
    "unexplained_adjustments",
    unexplained_adjustment_issue_decoder(),
  )
  use import_divergences <- list_field_or_empty(
    "import_divergences",
    import_divergence_issue_decoder(),
  )
  decode.success(DataQualityResponse(
    as_of:,
    oldest_data:,
    total_issues:,
    stale_valuations:,
    missing_prices:,
    suspect_prices:,
    incomplete_history:,
    unexplained_adjustments:,
    import_divergences:,
  ))
}

pub fn allocation_class_item_decoder() -> Decoder(AllocationClassItem) {
  use id <- decode.field("id", decode.int)
  use code <- decode.field("code", decode.string)
  use name <- decode.field("name", decode.string)
  use sort_order <- decode.field("sort_order", decode.int)
  use archived <- decode.optional_field("archived", False, decode.bool)
  use default_asset_kinds <- list_field_or_empty(
    "default_asset_kinds",
    decode.string,
  )
  decode.success(AllocationClassItem(
    id:,
    code:,
    name:,
    sort_order:,
    archived:,
    default_asset_kinds:,
  ))
}

pub fn allocation_class_list_response_decoder() -> Decoder(
  AllocationClassListResponse,
) {
  use items <- list_field_or_empty("items", allocation_class_item_decoder())
  decode.success(AllocationClassListResponse(items:))
}

pub fn price_item_decoder() -> Decoder(PriceItem) {
  use id <- decode.field("id", decode.int)
  use asset_id <- decode.field("asset_id", decode.int)
  use date <- decode.field("date", decode.string)
  use close <- decode.field("close", decode.string)
  use currency <- decode.field("currency", decode.string)
  use source <- decode.field("source", decode.string)
  use collected_at <- decode.field("collected_at", decode.string)
  use suspect <- decode.optional_field("suspect", False, decode.bool)
  decode.success(PriceItem(
    id:,
    asset_id:,
    date:,
    close:,
    currency:,
    source:,
    collected_at:,
    suspect:,
  ))
}

pub fn price_get_response_decoder() -> Decoder(PriceGetResponse) {
  use asset_id <- decode.field("asset_id", decode.int)
  use asset_name <- decode.field("asset_name", decode.string)
  use asset_symbol <- opt_field("asset_symbol", decode.string)
  use items <- list_field_or_empty("items", price_item_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(PriceGetResponse(
    asset_id:,
    asset_name:,
    asset_symbol:,
    items:,
    page:,
  ))
}

// ---------------------------------------------------------------------------
// Phase 2 Decoders
// ---------------------------------------------------------------------------

pub fn document_record_decoder() -> Decoder(DocumentRecord) {
  use id <- decode.field("id", decode.int)
  use sha256 <- decode.field("sha256", decode.string)
  use filename <- decode.field("filename", decode.string)
  use mime <- decode.field("mime", decode.string)
  use size_bytes <- decode.field("size_bytes", decode.int)
  use text <- opt_field("text", decode.string)
  use account_id <- opt_field("account_id", decode.int)
  use period_start <- opt_field("period_start", decode.string)
  use period_end <- opt_field("period_end", decode.string)
  use kind <- decode.field("kind", decode.string)
  use registered_by <- decode.field("registered_by", decode.string)
  use registered_at <- decode.field("registered_at", decode.string)
  decode.success(DocumentRecord(
    id:,
    sha256:,
    filename:,
    mime:,
    size_bytes:,
    text:,
    account_id:,
    period_start:,
    period_end:,
    kind:,
    registered_by:,
    registered_at:,
  ))
}

pub fn document_list_response_decoder() -> Decoder(DocumentListResponse) {
  use items <- list_field_or_empty("items", document_record_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(DocumentListResponse(items:, page:))
}

pub fn document_upload_response_decoder() -> Decoder(DocumentUploadResponse) {
  use document <- decode.field("document", document_record_decoder())
  use already_existed <- decode.optional_field(
    "already_existed",
    False,
    decode.bool,
  )
  use existing_batch_ids <- list_field_or_empty(
    "existing_batch_ids",
    decode.int,
  )
  use recognized_importer <- opt_field("recognized_importer", decode.string)
  use ai_prompt <- opt_field("ai_prompt", decode.string)
  use audit_id <- opt_field("audit_id", decode.int)
  decode.success(DocumentUploadResponse(
    document:,
    already_existed:,
    existing_batch_ids:,
    recognized_importer:,
    ai_prompt:,
    audit_id:,
  ))
}

pub fn validation_issue_decoder() -> Decoder(ValidationIssue) {
  use code <- decode.field("code", decode.string)
  use severity <- decode.field("severity", decode.string)
  use message <- decode.field("message", decode.string)
  use line_no <- opt_field("line_no", decode.int)
  use field <- opt_field("field", decode.string)
  decode.success(ValidationIssue(code:, severity:, message:, line_no:, field:))
}

pub fn position_reconciliation_decoder() -> Decoder(PositionReconciliation) {
  use account_id <- decode.field("account_id", decode.int)
  use asset_id <- opt_field("asset_id", decode.int)
  use asset_ref <- decode.field("asset_ref", decode.string)
  use date <- decode.field("date", decode.string)
  use expected_quantity <- decode.field("expected_quantity", decode.string)
  use declared_quantity <- decode.field("declared_quantity", decode.string)
  use difference <- decode.field("difference", decode.string)
  use matches <- decode.field("matches", decode.bool)
  decode.success(PositionReconciliation(
    account_id:,
    asset_id:,
    asset_ref:,
    date:,
    expected_quantity:,
    declared_quantity:,
    difference:,
    matches:,
  ))
}

pub fn import_divergence_issue_decoder() -> Decoder(ImportDivergenceIssue) {
  use batch_id <- decode.field("batch_id", decode.int)
  use document_id <- decode.field("document_id", decode.int)
  use reason <- decode.field("reason", decode.string)
  use committed_at <- decode.field("committed_at", decode.string)
  use reconciliations <- list_field_or_empty(
    "reconciliations",
    position_reconciliation_decoder(),
  )
  decode.success(ImportDivergenceIssue(
    batch_id:,
    document_id:,
    reason:,
    committed_at:,
    reconciliations:,
  ))
}

pub fn opening_replacement_decoder() -> Decoder(OpeningReplacement) {
  use entry_id <- decode.field("entry_id", decode.int)
  use account_id <- decode.field("account_id", decode.int)
  use asset_id <- decode.field("asset_id", decode.int)
  use opening_date <- decode.field("opening_date", decode.string)
  use opening_quantity <- decode.field("opening_quantity", decode.string)
  use opening_cost <- decode.field("opening_cost", decode.string)
  use computed_quantity <- decode.field("computed_quantity", decode.string)
  use computed_cost <- decode.field("computed_cost", decode.string)
  use quantity_matches <- decode.field("quantity_matches", decode.bool)
  use cost_matches <- decode.field("cost_matches", decode.bool)
  decode.success(OpeningReplacement(
    entry_id:,
    account_id:,
    asset_id:,
    opening_date:,
    opening_quantity:,
    opening_cost:,
    computed_quantity:,
    computed_cost:,
    quantity_matches:,
    cost_matches:,
  ))
}

pub fn proposed_new_asset_decoder() -> Decoder(ProposedNewAsset) {
  use asset_ref <- decode.field("asset_ref", decode.string)
  use kind <- decode.field("kind", decode.string)
  use symbol <- opt_field("symbol", decode.string)
  use name <- decode.field("name", decode.string)
  use currency <- decode.field("currency", decode.string)
  use price_source <- opt_field("price_source", decode.string)
  use reserved <- decode.optional_field("reserved", False, decode.bool)
  decode.success(ProposedNewAsset(
    asset_ref:,
    kind:,
    symbol:,
    name:,
    currency:,
    price_source:,
    reserved:,
  ))
}

pub fn import_validation_result_decoder() -> Decoder(ImportValidationResult) {
  use valid_for_commit <- decode.optional_field(
    "valid_for_commit",
    False,
    decode.bool,
  )
  use blockers <- list_field_or_empty("blockers", validation_issue_decoder())
  use warnings <- list_field_or_empty("warnings", validation_issue_decoder())
  use reconciliations <- list_field_or_empty(
    "reconciliations",
    position_reconciliation_decoder(),
  )
  use opening_replacements <- list_field_or_empty(
    "opening_replacements",
    opening_replacement_decoder(),
  )
  use unresolved_divergence <- decode.optional_field(
    "unresolved_divergence",
    False,
    decode.bool,
  )
  decode.success(ImportValidationResult(
    valid_for_commit:,
    blockers:,
    warnings:,
    reconciliations:,
    opening_replacements:,
    unresolved_divergence:,
  ))
}

pub fn import_batch_record_decoder() -> Decoder(ImportBatchRecord) {
  use id <- decode.field("id", decode.int)
  use document_id <- decode.field("document_id", decode.int)
  use status <- decode.field("status", decode.string)
  use importer <- opt_field("importer", decode.string)
  use created_by <- decode.field("created_by", decode.string)
  use created_at <- decode.field("created_at", decode.string)
  use committed_at <- opt_field("committed_at", decode.string)
  use period_start <- opt_field("period_start", decode.string)
  use period_end <- opt_field("period_end", decode.string)
  use new_assets <- list_field_or_empty(
    "new_assets",
    proposed_new_asset_decoder(),
  )
  use validation <- decode.field(
    "validation",
    import_validation_result_decoder(),
  )
  decode.success(ImportBatchRecord(
    id:,
    document_id:,
    status:,
    importer:,
    created_by:,
    created_at:,
    committed_at:,
    period_start:,
    period_end:,
    new_assets:,
    validation:,
  ))
}

pub fn import_batch_list_response_decoder() -> Decoder(ImportBatchListResponse) {
  use items <- list_field_or_empty("items", import_batch_record_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(ImportBatchListResponse(items:, page:))
}

pub fn import_entry_record_decoder() -> Decoder(ImportEntryRecord) {
  use id <- decode.field("id", decode.int)
  use batch_id <- decode.field("batch_id", decode.int)
  use line_no <- decode.field("line_no", decode.int)
  use payload <- decode.field("payload", json_value_decoder())
  use source_ref <- opt_field("source_ref", decode.string)
  use status <- decode.field("status", decode.string)
  use issues <- list_field_or_empty("issues", validation_issue_decoder())
  use ledger_entry_id <- opt_field("ledger_entry_id", decode.int)
  decode.success(ImportEntryRecord(
    id:,
    batch_id:,
    line_no:,
    payload:,
    source_ref:,
    status:,
    issues:,
    ledger_entry_id:,
  ))
}

pub fn import_declared_position_record_decoder() -> Decoder(
  ImportDeclaredPositionRecord,
) {
  use id <- decode.field("id", decode.int)
  use batch_id <- decode.field("batch_id", decode.int)
  use account_id <- decode.field("account_id", decode.int)
  use asset_ref <- decode.field("asset_ref", decode.string)
  use quantity <- decode.field("quantity", decode.string)
  use date <- decode.field("date", decode.string)
  decode.success(ImportDeclaredPositionRecord(
    id:,
    batch_id:,
    account_id:,
    asset_ref:,
    quantity:,
    date:,
  ))
}

pub fn import_batch_detail_response_decoder() -> Decoder(
  ImportBatchDetailResponse,
) {
  use batch <- decode.field("batch", import_batch_record_decoder())
  use document <- decode.field("document", document_record_decoder())
  use entries <- list_field_or_empty("entries", import_entry_record_decoder())
  use declared_positions <- list_field_or_empty(
    "declared_positions",
    import_declared_position_record_decoder(),
  )
  decode.success(ImportBatchDetailResponse(
    batch:,
    document:,
    entries:,
    declared_positions:,
  ))
}

pub fn import_run_response_decoder() -> Decoder(ImportRunResponse) {
  use batch <- decode.field("batch", import_batch_record_decoder())
  use entries <- list_field_or_empty("entries", import_entry_record_decoder())
  use declared_positions <- list_field_or_empty(
    "declared_positions",
    import_declared_position_record_decoder(),
  )
  use dry_run <- decode.optional_field("dry_run", False, decode.bool)
  use audit_id <- opt_field("audit_id", decode.int)
  decode.success(ImportRunResponse(
    batch:,
    entries:,
    declared_positions:,
    dry_run:,
    audit_id:,
  ))
}

pub fn position_effect_decoder() -> Decoder(PositionEffect) {
  use account_id <- decode.field("account_id", decode.int)
  use asset_id <- decode.field("asset_id", decode.int)
  use quantity_before <- decode.field("quantity_before", decode.string)
  use quantity_after <- decode.field("quantity_after", decode.string)
  use avg_price_before <- opt_field("avg_price_before", decode.string)
  use avg_price_after <- opt_field("avg_price_after", decode.string)
  decode.success(PositionEffect(
    account_id:,
    asset_id:,
    quantity_before:,
    quantity_after:,
    avg_price_before:,
    avg_price_after:,
  ))
}

pub fn import_batch_commit_response_decoder() -> Decoder(
  ImportBatchCommitResponse,
) {
  use batch <- decode.field("batch", import_batch_record_decoder())
  use committed_entry_ids <- list_field_or_empty(
    "committed_entry_ids",
    decode.int,
  )
  use skipped_duplicate_count <- decode.optional_field(
    "skipped_duplicate_count",
    0,
    decode.int,
  )
  use skipped_excluded_count <- decode.optional_field(
    "skipped_excluded_count",
    0,
    decode.int,
  )
  use created_asset_ids <- list_field_or_empty("created_asset_ids", decode.int)
  use replaced_opening_entry_ids <- list_field_or_empty(
    "replaced_opening_entry_ids",
    decode.int,
  )
  use position_effects <- list_field_or_empty(
    "position_effects",
    position_effect_decoder(),
  )
  use restore_point <- opt_field("restore_point", decode.string)
  use dry_run <- decode.optional_field("dry_run", False, decode.bool)
  use audit_id <- opt_field("audit_id", decode.int)
  decode.success(ImportBatchCommitResponse(
    batch:,
    committed_entry_ids:,
    skipped_duplicate_count:,
    skipped_excluded_count:,
    created_asset_ids:,
    replaced_opening_entry_ids:,
    position_effects:,
    restore_point:,
    dry_run:,
    audit_id:,
  ))
}

pub fn import_batch_discard_response_decoder() -> Decoder(
  ImportBatchDiscardResponse,
) {
  use batch <- decode.field("batch", import_batch_record_decoder())
  use dry_run <- decode.optional_field("dry_run", False, decode.bool)
  use audit_id <- opt_field("audit_id", decode.int)
  decode.success(ImportBatchDiscardResponse(batch:, dry_run:, audit_id:))
}

pub fn search_hit_decoder() -> Decoder(SearchHit) {
  use entity_type <- decode.field("entity_type", decode.string)
  use entity_id <- decode.field("entity_id", decode.int)
  use title <- decode.field("title", decode.string)
  use snippet <- decode.field("snippet", decode.string)
  use score_rank <- decode.field("score_rank", decode.int)
  decode.success(SearchHit(
    entity_type:,
    entity_id:,
    title:,
    snippet:,
    score_rank:,
  ))
}

pub fn search_text_response_decoder() -> Decoder(SearchTextResponse) {
  use query <- decode.field("query", decode.string)
  use normalized_query <- decode.field("normalized_query", decode.string)
  use total <- decode.field("total", decode.int)
  use items <- list_field_or_empty("items", search_hit_decoder())
  decode.success(SearchTextResponse(query:, normalized_query:, total:, items:))
}

// ---------------------------------------------------------------------------
// Phase 3 Decoders
// ---------------------------------------------------------------------------

pub fn policy_target_item_decoder() -> Decoder(PolicyTargetItem) {
  use allocation_class_id <- decode.field("allocation_class_id", decode.int)
  use class_code <- decode.field("class_code", decode.string)
  use class_name <- decode.field("class_name", decode.string)
  use target_pct <- decode.field("target_pct", decode.string)
  use band_pct <- decode.field("band_pct", decode.string)
  decode.success(PolicyTargetItem(
    allocation_class_id:,
    class_code:,
    class_name:,
    target_pct:,
    band_pct:,
  ))
}

pub fn allocation_policy_summary_decoder() -> Decoder(AllocationPolicySummary) {
  use id <- decode.field("id", decode.int)
  use version <- decode.field("version", decode.int)
  use status <- decode.field("status", decode.string)
  use effective_from <- decode.field("effective_from", decode.string)
  use reason <- opt_field("reason", decode.string)
  use created_by <- string_field_or("created_by", "")
  use created_at <- string_field_or("created_at", "")
  decode.success(AllocationPolicySummary(
    id:,
    version:,
    status:,
    effective_from:,
    reason:,
    created_by:,
    created_at:,
  ))
}

pub fn allocation_policy_record_decoder() -> Decoder(AllocationPolicyRecord) {
  use id <- decode.field("id", decode.int)
  use version <- decode.field("version", decode.int)
  use status <- decode.field("status", decode.string)
  use effective_from <- decode.field("effective_from", decode.string)
  use rules <- decode.optional_field(
    "rules",
    JsonObject(dict.new()),
    json_value_decoder(),
  )
  use text <- string_field_or("text", "")
  use reason <- opt_field("reason", decode.string)
  use created_by <- decode.field("created_by", decode.string)
  use created_at <- decode.field("created_at", decode.string)
  use targets <- list_field_or_empty("targets", policy_target_item_decoder())
  decode.success(AllocationPolicyRecord(
    id:,
    version:,
    status:,
    effective_from:,
    rules:,
    text:,
    reason:,
    created_by:,
    created_at:,
    targets:,
  ))
}

pub fn policy_get_response_decoder() -> Decoder(PolicyGetResponse) {
  use policy <- opt_field("policy", allocation_policy_record_decoder())
  use history <- list_field_or_empty(
    "history",
    allocation_policy_summary_decoder(),
  )
  decode.success(PolicyGetResponse(policy:, history:))
}

pub fn class_allocation_item_decoder() -> Decoder(ClassAllocationItem) {
  use allocation_class_id <- decode.field("allocation_class_id", decode.int)
  use class_code <- decode.field("class_code", decode.string)
  use class_name <- decode.field("class_name", decode.string)
  use value_brl <- decode.field("value_brl", decode.string)
  use actual_pct <- decode.field("actual_pct", decode.string)
  use target_pct <- decode.field("target_pct", decode.string)
  use band_pct <- decode.field("band_pct", decode.string)
  use lower_bound_pct <- decode.field("lower_bound_pct", decode.string)
  use upper_bound_pct <- decode.field("upper_bound_pct", decode.string)
  use deviation_pct <- decode.field("deviation_pct", decode.string)
  use deviation_amount_brl <- decode.field(
    "deviation_amount_brl",
    decode.string,
  )
  use status <- decode.field("status", decode.string)
  decode.success(ClassAllocationItem(
    allocation_class_id:,
    class_code:,
    class_name:,
    value_brl:,
    actual_pct:,
    target_pct:,
    band_pct:,
    lower_bound_pct:,
    upper_bound_pct:,
    deviation_pct:,
    deviation_amount_brl:,
    status:,
  ))
}

pub fn allocation_breakdown_item_decoder() -> Decoder(AllocationBreakdownItem) {
  use key <- string_field_any("key", ["id", "code"])
  use label <- string_field_any("label", ["name"])
  let value_brl_decoder =
    decode.one_of(decode.at(["value_brl"], decode.string), [
      decode.at(["amount", "amount"], decode.string),
      decode.at(["amount"], decode.string),
    ])
  use value_brl <- decode.then(value_brl_decoder)
  use pct <- string_field_or("pct", "0.00")
  decode.success(AllocationBreakdownItem(key:, label:, value_brl:, pct:))
}

pub fn allocation_get_response_decoder() -> Decoder(AllocationGetResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use policy_version <- opt_field("policy_version", decode.int)
  use effective_from <- opt_field("effective_from", decode.string)
  use band_type <- opt_field("band_type", decode.string)
  use investable_total <- decode.field("investable_total", money_decoder())
  use classes_out_of_band <- decode.optional_field(
    "classes_out_of_band",
    0,
    decode.int,
  )
  use total_abs_deviation_pct <- string_field_or(
    "total_abs_deviation_pct",
    "0.00",
  )
  use classes <- list_field_or_empty("classes", class_allocation_item_decoder())
  use by_kind <- list_field_or_empty(
    "by_kind",
    allocation_breakdown_item_decoder(),
  )
  use by_currency <- list_field_or_empty(
    "by_currency",
    allocation_breakdown_item_decoder(),
  )
  use by_institution <- list_field_or_empty(
    "by_institution",
    allocation_breakdown_item_decoder(),
  )
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(AllocationGetResponse(
    as_of:,
    policy_version:,
    effective_from:,
    band_type:,
    investable_total:,
    classes_out_of_band:,
    total_abs_deviation_pct:,
    classes:,
    by_kind:,
    by_currency:,
    by_institution:,
    quality:,
  ))
}

pub fn class_position_item_decoder() -> Decoder(ClassPositionItem) {
  use asset_id <- decode.field("asset_id", decode.int)
  use symbol <- opt_string_field_any("symbol", ["asset_symbol"])
  use name <- string_field_any("name", ["asset_name"])
  use account_id <- opt_field("account_id", decode.int)
  use account_name <- opt_field("account_name", decode.string)
  use value_brl <- decode.field("value_brl", decode.string)
  use weight_in_class_pct <- string_field_any("weight_in_class_pct", [
    "class_weight_pct",
    "pct_in_class",
    "weight_pct",
  ])
  decode.success(ClassPositionItem(
    asset_id:,
    symbol:,
    name:,
    account_id:,
    account_name:,
    value_brl:,
    weight_in_class_pct:,
  ))
}

pub fn contribution_class_item_decoder() -> Decoder(ContributionClassItem) {
  use allocation_class_id <- decode.field("allocation_class_id", decode.int)
  use class_code <- decode.field("class_code", decode.string)
  use class_name <- decode.field("class_name", decode.string)
  use current_value_brl <- decode.field("current_value_brl", decode.string)
  use allocated_amount_brl <- decode.field(
    "allocated_amount_brl",
    decode.string,
  )
  use pct_before <- decode.field("pct_before", decode.string)
  use pct_after <- decode.field("pct_after", decode.string)
  use target_pct <- decode.field("target_pct", decode.string)
  use deviation_before_pct <- decode.field(
    "deviation_before_pct",
    decode.string,
  )
  use deviation_after_pct <- decode.field("deviation_after_pct", decode.string)
  use locked <- decode.optional_field("locked", False, decode.bool)
  use excluded <- decode.optional_field("excluded", False, decode.bool)
  use positions <- list_field_or_empty(
    "positions",
    class_position_item_decoder(),
  )
  decode.success(ContributionClassItem(
    allocation_class_id:,
    class_code:,
    class_name:,
    current_value_brl:,
    allocated_amount_brl:,
    pct_before:,
    pct_after:,
    target_pct:,
    deviation_before_pct:,
    deviation_after_pct:,
    locked:,
    excluded:,
    positions:,
  ))
}

pub fn contribution_simulate_response_decoder() -> Decoder(
  ContributionSimulateResponse,
) {
  use as_of <- decode.field("as_of", decode.string)
  use policy_version <- decode.field("policy_version", decode.int)
  use amount <- decode.field("amount", decode.string)
  use investable_before_brl <- decode.field(
    "investable_before_brl",
    decode.string,
  )
  use investable_after_brl <- decode.field(
    "investable_after_brl",
    decode.string,
  )
  use total_abs_deviation_before_pct <- decode.field(
    "total_abs_deviation_before_pct",
    decode.string,
  )
  use total_abs_deviation_after_pct <- decode.field(
    "total_abs_deviation_after_pct",
    decode.string,
  )
  use classes <- list_field_or_empty(
    "classes",
    contribution_class_item_decoder(),
  )
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(ContributionSimulateResponse(
    as_of:,
    policy_version:,
    amount:,
    investable_before_brl:,
    investable_after_brl:,
    total_abs_deviation_before_pct:,
    total_abs_deviation_after_pct:,
    classes:,
    quality:,
  ))
}

pub fn rebalance_class_item_decoder() -> Decoder(RebalanceClassItem) {
  use allocation_class_id <- decode.field("allocation_class_id", decode.int)
  use class_code <- decode.field("class_code", decode.string)
  use class_name <- decode.field("class_name", decode.string)
  use current_value_brl <- decode.field("current_value_brl", decode.string)
  use sellable_value_brl <- decode.field("sellable_value_brl", decode.string)
  use sell_amount_brl <- decode.field("sell_amount_brl", decode.string)
  use buy_amount_brl <- decode.field("buy_amount_brl", decode.string)
  use non_adjustable_by_sale <- decode.optional_field(
    "non_adjustable_by_sale",
    False,
    decode.bool,
  )
  use pct_before <- decode.field("pct_before", decode.string)
  use pct_after <- decode.field("pct_after", decode.string)
  use target_pct <- decode.field("target_pct", decode.string)
  use deviation_before_pct <- decode.field(
    "deviation_before_pct",
    decode.string,
  )
  use deviation_after_pct <- decode.field("deviation_after_pct", decode.string)
  use status_before <- decode.field("status_before", decode.string)
  use estimated_tax_brl <- opt_field("estimated_tax_brl", decode.string)
  decode.success(RebalanceClassItem(
    allocation_class_id:,
    class_code:,
    class_name:,
    current_value_brl:,
    sellable_value_brl:,
    sell_amount_brl:,
    buy_amount_brl:,
    non_adjustable_by_sale:,
    pct_before:,
    pct_after:,
    target_pct:,
    deviation_before_pct:,
    deviation_after_pct:,
    status_before:,
    estimated_tax_brl:,
  ))
}

pub fn tax_not_estimated_item_decoder() -> Decoder(TaxNotEstimatedItem) {
  use allocation_class_id <- decode.field("allocation_class_id", decode.int)
  use asset_id <- decode.field("asset_id", decode.int)
  use asset_name <- decode.field("asset_name", decode.string)
  use account_id <- decode.field("account_id", decode.int)
  use account_name <- string_field_or("account_name", "")
  use sale_brl <- decode.field("sale_brl", decode.string)
  use reason <- string_field_or("reason", "")
  decode.success(TaxNotEstimatedItem(
    allocation_class_id:,
    asset_id:,
    asset_name:,
    account_id:,
    account_name:,
    sale_brl:,
    reason:,
  ))
}

pub fn rebalance_simulate_response_decoder() -> Decoder(
  RebalanceSimulateResponse,
) {
  use as_of <- decode.field("as_of", decode.string)
  use policy_version <- decode.field("policy_version", decode.int)
  use mode <- decode.field("mode", decode.string)
  use investable_total_brl <- decode.field(
    "investable_total_brl",
    decode.string,
  )
  use total_sell_brl <- decode.field("total_sell_brl", decode.string)
  use total_buy_brl <- decode.field("total_buy_brl", decode.string)
  use estimated_tax_brl <- opt_field("estimated_tax_brl", decode.string)
  use tax_estimate_available <- decode.optional_field(
    "tax_estimate_available",
    False,
    decode.bool,
  )
  use tax_estimate_partial <- decode.optional_field(
    "tax_estimate_partial",
    False,
    decode.bool,
  )
  use tax_not_estimated <- list_field_or_empty(
    "tax_not_estimated",
    tax_not_estimated_item_decoder(),
  )
  use tax_note <- string_field_or("tax_note", "")
  use months_of_contribution_equivalent <- opt_field(
    "months_of_contribution_equivalent",
    decode.string,
  )
  use total_abs_deviation_before_pct <- decode.field(
    "total_abs_deviation_before_pct",
    decode.string,
  )
  use total_abs_deviation_after_pct <- decode.field(
    "total_abs_deviation_after_pct",
    decode.string,
  )
  use classes <- list_field_or_empty("classes", rebalance_class_item_decoder())
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(RebalanceSimulateResponse(
    as_of:,
    policy_version:,
    mode:,
    investable_total_brl:,
    total_sell_brl:,
    total_buy_brl:,
    estimated_tax_brl:,
    tax_estimate_available:,
    tax_estimate_partial:,
    tax_not_estimated:,
    tax_note:,
    months_of_contribution_equivalent:,
    total_abs_deviation_before_pct:,
    total_abs_deviation_after_pct:,
    classes:,
    quality:,
  ))
}

pub fn cashflow_month_view_decoder() -> Decoder(CashflowMonthView) {
  use month <- decode.field("month", decode.string)
  use income <- decode.field("income", decode.string)
  use expenses <- decode.field("expenses", decode.string)
  use extraordinary_income <- string_field_or("extraordinary_income", "0.00")
  use extraordinary_expenses <- string_field_or(
    "extraordinary_expenses",
    "0.00",
  )
  use savings <- string_field_or("savings", "0.00")
  use savings_rate_pct <- opt_field("savings_rate_pct", decode.string)
  use net_contribution <- string_field_or("net_contribution", "0.00")
  use difference <- string_field_or("difference", "0.00")
  use passive_income <- string_field_or("passive_income", "0.00")
  use notes <- opt_field("notes", decode.string)
  use updated_at <- opt_field("updated_at", decode.string)
  decode.success(CashflowMonthView(
    month:,
    income:,
    expenses:,
    extraordinary_income:,
    extraordinary_expenses:,
    savings:,
    savings_rate_pct:,
    net_contribution:,
    difference:,
    passive_income:,
    notes:,
    updated_at:,
  ))
}

pub fn cashflow_summary_decoder() -> Decoder(CashflowSummary) {
  use months_recorded <- decode.field("months_recorded", decode.int)
  use low_confidence_averages <- decode.optional_field(
    "low_confidence_averages",
    False,
    decode.bool,
  )
  use recurring_expenses_12m_avg <- opt_field(
    "recurring_expenses_12m_avg",
    decode.string,
  )
  use passive_income_12m_avg <- opt_field(
    "passive_income_12m_avg",
    decode.string,
  )
  use expense_coverage_pct <- opt_field("expense_coverage_pct", decode.string)
  use avg_monthly_net_contribution_12m <- opt_field(
    "avg_monthly_net_contribution_12m",
    decode.string,
  )
  decode.success(CashflowSummary(
    months_recorded:,
    low_confidence_averages:,
    recurring_expenses_12m_avg:,
    passive_income_12m_avg:,
    expense_coverage_pct:,
    avg_monthly_net_contribution_12m:,
  ))
}

pub fn cashflow_get_response_decoder() -> Decoder(CashflowGetResponse) {
  use months <- list_field_or_empty("months", cashflow_month_view_decoder())
  use summary <- decode.field("summary", cashflow_summary_decoder())
  decode.success(CashflowGetResponse(months:, summary:))
}

/// Decodes `cashflow_record`: Rust `CashflowRecordOutput` returns the saved month
/// under the `month` key (`{"month": {"month": "AAAA-MM", ...}, "created", ...}`).
pub fn cashflow_record_response_decoder() -> Decoder(CashflowRecordResponse) {
  use cashflow <- decode.field("month", cashflow_month_view_decoder())
  use dry_run <- decode.optional_field("dry_run", False, decode.bool)
  use audit_id <- opt_field("audit_id", decode.int)
  decode.success(CashflowRecordResponse(cashflow:, dry_run:, audit_id:))
}

pub fn decision_record_decoder() -> Decoder(DecisionRecord) {
  use id <- decode.field("id", decode.int)
  use date <- decode.field("date", decode.string)
  use title <- decode.field("title", decode.string)
  use body <- decode.field("body", decode.string)
  use context <- decode.optional_field(
    "context",
    JsonObject(dict.new()),
    json_value_decoder(),
  )
  use report_id <- opt_field("report_id", decode.int)
  use review_on <- opt_field("review_on", decode.string)
  use created_by <- decode.field("created_by", decode.string)
  use created_at <- decode.field("created_at", decode.string)
  decode.success(DecisionRecord(
    id:,
    date:,
    title:,
    body:,
    context:,
    report_id:,
    review_on:,
    created_by:,
    created_at:,
  ))
}

pub fn decision_list_response_decoder() -> Decoder(DecisionListResponse) {
  use items <- list_field_or_empty("items", decision_record_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(DecisionListResponse(items:, page:))
}

pub fn report_summary_decoder() -> Decoder(ReportSummary) {
  use id <- decode.field("id", decode.int)
  use kind <- decode.field("kind", decode.string)
  use title <- decode.field("title", decode.string)
  use period <- opt_field("period", decode.string)
  use created_by <- decode.field("created_by", decode.string)
  use created_at <- decode.field("created_at", decode.string)
  decode.success(ReportSummary(
    id:,
    kind:,
    title:,
    period:,
    created_by:,
    created_at:,
  ))
}

pub fn report_record_decoder() -> Decoder(ReportRecord) {
  use id <- decode.field("id", decode.int)
  use kind <- decode.field("kind", decode.string)
  use title <- decode.field("title", decode.string)
  use period <- opt_field("period", decode.string)
  use body <- decode.field("body", decode.string)
  use data <- decode.optional_field(
    "data",
    JsonObject(dict.new()),
    json_value_decoder(),
  )
  use created_by <- decode.field("created_by", decode.string)
  use created_at <- decode.field("created_at", decode.string)
  decode.success(ReportRecord(
    id:,
    kind:,
    title:,
    period:,
    body:,
    data:,
    created_by:,
    created_at:,
  ))
}

pub fn report_list_response_decoder() -> Decoder(ReportListResponse) {
  use items <- list_field_or_empty("items", report_summary_decoder())
  use page <- decode.field("page", page_info_decoder())
  decode.success(ReportListResponse(items:, page:))
}

pub fn report_get_response_decoder() -> Decoder(ReportGetResponse) {
  use report <- decode.field("report", report_record_decoder())
  use decisions <- list_field_or_empty("decisions", decision_record_decoder())
  decode.success(ReportGetResponse(report:, decisions:))
}

// ---------------------------------------------------------------------------
// 20. Phase 4 — Performance, income and net worth change
//     (`performance_get`, `income_get`, `networth_change_get`)
// ---------------------------------------------------------------------------

/// A calculation warning (`code` from the Phase 4 table, `message` in Portuguese).
pub type CalcWarning {
  CalcWarning(code: String, message: String)
}

pub type PerformanceScopeView {
  PerformanceScopeView(kind: String, id: Option(Int))
}

/// Money-weighted return: `status` is `ok`, `no_solution`,
/// `no_unique_solution` or `not_enough_data`.
pub type MwrView {
  MwrView(
    status: String,
    annual_pct: Option(String),
    period_pct: Option(String),
  )
}

pub type BenchmarkView {
  BenchmarkView(
    code: String,
    label: String,
    available: Bool,
    return_pct: Option(String),
    difference_pp: Option(String),
    coverage_to: Option(String),
    note: Option(String),
  )
}

pub type PerformancePeriodRow {
  PerformancePeriodRow(
    period: String,
    from: Option(String),
    to: String,
    twr_pct: Option(String),
    cdi_pct: Option(String),
    ipca_pct: Option(String),
    real_return_pct: Option(String),
  )
}

pub type PerformanceSliceRow {
  PerformanceSliceRow(
    id: Int,
    name: String,
    start_value: String,
    end_value: String,
    twr_pct: Option(String),
    warnings: List(String),
  )
}

pub type PerformanceBreakdown {
  PerformanceBreakdown(
    by_class: List(PerformanceSliceRow),
    by_account: List(PerformanceSliceRow),
  )
}

/// Accumulated return since `effective_from`; `benchmarks` keeps the server's
/// key order (benchmark code → percentage text).
pub type PerformanceSeriesPoint {
  PerformanceSeriesPoint(
    date: String,
    portfolio_pct: String,
    benchmarks: List(#(String, String)),
  )
}

pub type PerformanceGetResponse {
  PerformanceGetResponse(
    as_of: String,
    from: Option(String),
    to: String,
    effective_from: Option(String),
    scope: PerformanceScopeView,
    start_value: String,
    end_value: String,
    net_flows: String,
    result: String,
    twr_pct: Option(String),
    twr_annualized_pct: Option(String),
    mwr: MwrView,
    real_return_pct: Option(String),
    benchmarks: List(BenchmarkView),
    periods: List(PerformancePeriodRow),
    breakdown: PerformanceBreakdown,
    series: List(PerformanceSeriesPoint),
    warnings: List(CalcWarning),
    quality: QualityBlock,
  )
}

pub type IncomeTypeRow {
  IncomeTypeRow(entry_type: String, gross: String, net: String)
}

pub type IncomeMonthRow {
  IncomeMonthRow(
    month: String,
    gross: String,
    net: String,
    by_type: List(IncomeTypeRow),
  )
}

pub type AssetIncomeRow {
  AssetIncomeRow(
    asset_id: Option(Int),
    symbol: Option(String),
    name: String,
    class_code: Option(String),
    gross: String,
    net: String,
    income_12m: String,
    cost_brl: Option(String),
    value_brl: Option(String),
    yield_on_cost_pct: Option(String),
    yield_on_value_pct: Option(String),
  )
}

pub type ClassIncomeRow {
  ClassIncomeRow(
    allocation_class_id: Option(Int),
    class_code: Option(String),
    name: String,
    gross: String,
    net: String,
    income_12m: String,
    yield_on_cost_pct: Option(String),
    yield_on_value_pct: Option(String),
  )
}

pub type IncomeGetResponse {
  IncomeGetResponse(
    as_of: String,
    from: String,
    to: String,
    total_gross: String,
    total_net: String,
    total_withheld: String,
    income_12m: String,
    monthly_avg_12m: String,
    low_confidence_average: Bool,
    by_month: List(IncomeMonthRow),
    by_asset: List(AssetIncomeRow),
    by_class: List(ClassIncomeRow),
    warnings: List(CalcWarning),
    quality: QualityBlock,
  )
}

pub type ChangeComponents {
  ChangeComponents(
    net_contributions: String,
    asset_result: String,
    fx_effect: String,
    revaluation: String,
    cash_change: String,
  )
}

pub type NetworthChangeResponse {
  NetworthChangeResponse(
    from: String,
    to: String,
    start_net_worth: Option(String),
    end_net_worth: Option(String),
    change: Option(String),
    change_pct: Option(String),
    components: Option(ChangeComponents),
    available: Bool,
    reason: Option(String),
    warnings: List(CalcWarning),
    quality: QualityBlock,
  )
}

pub fn calc_warning_decoder() -> Decoder(CalcWarning) {
  use code <- decode.field("code", decode.string)
  use message <- decode.field("message", decode.string)
  decode.success(CalcWarning(code:, message:))
}

fn performance_scope_decoder() -> Decoder(PerformanceScopeView) {
  use kind <- string_field_or("kind", "portfolio")
  use id <- opt_field("id", decode.int)
  decode.success(PerformanceScopeView(kind:, id:))
}

fn mwr_decoder() -> Decoder(MwrView) {
  use status <- decode.field("status", decode.string)
  use annual_pct <- opt_field("annual_pct", decode.string)
  use period_pct <- opt_field("period_pct", decode.string)
  decode.success(MwrView(status:, annual_pct:, period_pct:))
}

fn benchmark_view_decoder() -> Decoder(BenchmarkView) {
  use code <- decode.field("code", decode.string)
  use label <- decode.field("label", decode.string)
  use available <- decode.optional_field("available", False, decode.bool)
  use return_pct <- opt_field("return_pct", decode.string)
  use difference_pp <- opt_field("difference_pp", decode.string)
  use coverage_to <- opt_field("coverage_to", decode.string)
  use note <- opt_field("note", decode.string)
  decode.success(BenchmarkView(
    code:,
    label:,
    available:,
    return_pct:,
    difference_pp:,
    coverage_to:,
    note:,
  ))
}

fn performance_period_row_decoder() -> Decoder(PerformancePeriodRow) {
  use period <- decode.field("period", decode.string)
  use from <- opt_field("from", decode.string)
  use to <- decode.field("to", decode.string)
  use twr_pct <- opt_field("twr_pct", decode.string)
  use cdi_pct <- opt_field("cdi_pct", decode.string)
  use ipca_pct <- opt_field("ipca_pct", decode.string)
  use real_return_pct <- opt_field("real_return_pct", decode.string)
  decode.success(PerformancePeriodRow(
    period:,
    from:,
    to:,
    twr_pct:,
    cdi_pct:,
    ipca_pct:,
    real_return_pct:,
  ))
}

fn performance_slice_row_decoder() -> Decoder(PerformanceSliceRow) {
  use id <- decode.field("id", decode.int)
  use name <- decode.field("name", decode.string)
  use start_value <- decode.field("start_value", decode.string)
  use end_value <- decode.field("end_value", decode.string)
  use twr_pct <- opt_field("twr_pct", decode.string)
  use warnings <- list_field_or_empty("warnings", decode.string)
  decode.success(PerformanceSliceRow(
    id:,
    name:,
    start_value:,
    end_value:,
    twr_pct:,
    warnings:,
  ))
}

fn performance_breakdown_decoder() -> Decoder(PerformanceBreakdown) {
  use by_class <- list_field_or_empty(
    "by_class",
    performance_slice_row_decoder(),
  )
  use by_account <- list_field_or_empty(
    "by_account",
    performance_slice_row_decoder(),
  )
  decode.success(PerformanceBreakdown(by_class:, by_account:))
}

fn performance_series_point_decoder() -> Decoder(PerformanceSeriesPoint) {
  use date <- decode.field("date", decode.string)
  use portfolio_pct <- decode.field("portfolio_pct", decode.string)
  use benchmarks <- decode.optional_field(
    "benchmarks",
    dict.new(),
    decode.dict(decode.string, decode.string),
  )
  decode.success(PerformanceSeriesPoint(
    date:,
    portfolio_pct:,
    benchmarks: dict.to_list(benchmarks),
  ))
}

pub fn performance_get_response_decoder() -> Decoder(PerformanceGetResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use from <- opt_field("from", decode.string)
  use to <- decode.field("to", decode.string)
  use effective_from <- opt_field("effective_from", decode.string)
  use scope <- decode.optional_field(
    "scope",
    PerformanceScopeView(kind: "portfolio", id: None),
    performance_scope_decoder(),
  )
  use start_value <- string_field_or("start_value", "0.00")
  use end_value <- string_field_or("end_value", "0.00")
  use net_flows <- string_field_or("net_flows", "0.00")
  use result <- string_field_or("result", "0.00")
  use twr_pct <- opt_field("twr_pct", decode.string)
  use twr_annualized_pct <- opt_field("twr_annualized_pct", decode.string)
  use mwr <- decode.field("mwr", mwr_decoder())
  use real_return_pct <- opt_field("real_return_pct", decode.string)
  use benchmarks <- list_field_or_empty("benchmarks", benchmark_view_decoder())
  use periods <- list_field_or_empty(
    "periods",
    performance_period_row_decoder(),
  )
  use breakdown <- decode.optional_field(
    "breakdown",
    PerformanceBreakdown(by_class: [], by_account: []),
    performance_breakdown_decoder(),
  )
  use series <- list_field_or_empty(
    "series",
    performance_series_point_decoder(),
  )
  use warnings <- list_field_or_empty("warnings", calc_warning_decoder())
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(PerformanceGetResponse(
    as_of:,
    from:,
    to:,
    effective_from:,
    scope:,
    start_value:,
    end_value:,
    net_flows:,
    result:,
    twr_pct:,
    twr_annualized_pct:,
    mwr:,
    real_return_pct:,
    benchmarks:,
    periods:,
    breakdown:,
    series:,
    warnings:,
    quality:,
  ))
}

fn income_type_row_decoder() -> Decoder(IncomeTypeRow) {
  use entry_type <- decode.field("type", decode.string)
  use gross <- decode.field("gross", decode.string)
  use net <- decode.field("net", decode.string)
  decode.success(IncomeTypeRow(entry_type:, gross:, net:))
}

fn income_month_row_decoder() -> Decoder(IncomeMonthRow) {
  use month <- decode.field("month", decode.string)
  use gross <- decode.field("gross", decode.string)
  use net <- decode.field("net", decode.string)
  use by_type <- list_field_or_empty("by_type", income_type_row_decoder())
  decode.success(IncomeMonthRow(month:, gross:, net:, by_type:))
}

fn asset_income_row_decoder() -> Decoder(AssetIncomeRow) {
  use asset_id <- opt_field("asset_id", decode.int)
  use symbol <- opt_field("symbol", decode.string)
  use name <- decode.field("name", decode.string)
  use class_code <- opt_field("class_code", decode.string)
  use gross <- decode.field("gross", decode.string)
  use net <- decode.field("net", decode.string)
  use income_12m <- string_field_or("income_12m", "0.00")
  use cost_brl <- opt_field("cost_brl", decode.string)
  use value_brl <- opt_field("value_brl", decode.string)
  use yield_on_cost_pct <- opt_field("yield_on_cost_pct", decode.string)
  use yield_on_value_pct <- opt_field("yield_on_value_pct", decode.string)
  decode.success(AssetIncomeRow(
    asset_id:,
    symbol:,
    name:,
    class_code:,
    gross:,
    net:,
    income_12m:,
    cost_brl:,
    value_brl:,
    yield_on_cost_pct:,
    yield_on_value_pct:,
  ))
}

fn class_income_row_decoder() -> Decoder(ClassIncomeRow) {
  use allocation_class_id <- opt_field("allocation_class_id", decode.int)
  use class_code <- opt_field("class_code", decode.string)
  use name <- decode.field("name", decode.string)
  use gross <- decode.field("gross", decode.string)
  use net <- decode.field("net", decode.string)
  use income_12m <- string_field_or("income_12m", "0.00")
  use yield_on_cost_pct <- opt_field("yield_on_cost_pct", decode.string)
  use yield_on_value_pct <- opt_field("yield_on_value_pct", decode.string)
  decode.success(ClassIncomeRow(
    allocation_class_id:,
    class_code:,
    name:,
    gross:,
    net:,
    income_12m:,
    yield_on_cost_pct:,
    yield_on_value_pct:,
  ))
}

pub fn income_get_response_decoder() -> Decoder(IncomeGetResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use from <- decode.field("from", decode.string)
  use to <- decode.field("to", decode.string)
  use total_gross <- string_field_or("total_gross", "0.00")
  use total_net <- string_field_or("total_net", "0.00")
  use total_withheld <- string_field_or("total_withheld", "0.00")
  use income_12m <- string_field_or("income_12m", "0.00")
  use monthly_avg_12m <- string_field_or("monthly_avg_12m", "0.00")
  use low_confidence_average <- decode.optional_field(
    "low_confidence_average",
    False,
    decode.bool,
  )
  use by_month <- list_field_or_empty("by_month", income_month_row_decoder())
  use by_asset <- list_field_or_empty("by_asset", asset_income_row_decoder())
  use by_class <- list_field_or_empty("by_class", class_income_row_decoder())
  use warnings <- list_field_or_empty("warnings", calc_warning_decoder())
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(IncomeGetResponse(
    as_of:,
    from:,
    to:,
    total_gross:,
    total_net:,
    total_withheld:,
    income_12m:,
    monthly_avg_12m:,
    low_confidence_average:,
    by_month:,
    by_asset:,
    by_class:,
    warnings:,
    quality:,
  ))
}

fn change_components_decoder() -> Decoder(ChangeComponents) {
  use net_contributions <- decode.field("net_contributions", decode.string)
  use asset_result <- decode.field("asset_result", decode.string)
  use fx_effect <- decode.field("fx_effect", decode.string)
  use revaluation <- decode.field("revaluation", decode.string)
  use cash_change <- decode.field("cash_change", decode.string)
  decode.success(ChangeComponents(
    net_contributions:,
    asset_result:,
    fx_effect:,
    revaluation:,
    cash_change:,
  ))
}

pub fn networth_change_response_decoder() -> Decoder(NetworthChangeResponse) {
  use from <- decode.field("from", decode.string)
  use to <- decode.field("to", decode.string)
  use start_net_worth <- opt_field("start_net_worth", decode.string)
  use end_net_worth <- opt_field("end_net_worth", decode.string)
  use change <- opt_field("change", decode.string)
  use change_pct <- opt_field("change_pct", decode.string)
  use components <- opt_field("components", change_components_decoder())
  use available <- decode.optional_field("available", False, decode.bool)
  use reason <- opt_field("reason", decode.string)
  use warnings <- list_field_or_empty("warnings", calc_warning_decoder())
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(NetworthChangeResponse(
    from:,
    to:,
    start_net_worth:,
    end_net_worth:,
    change:,
    change_pct:,
    components:,
    available:,
    reason:,
    warnings:,
    quality:,
  ))
}

// ---------------------------------------------------------------------------
// Phase 5: alerts and routines (`alert_list`, `alert_ack`, `routine_list`,
// `routine_run`)
// ---------------------------------------------------------------------------

/// Alerts per severity, as counted by the platform.
pub type AlertCounts {
  AlertCounts(urgent: Int, attention: Int, info: Int, total: Int)
}

/// What an alert is about: `kind` is `account`, `asset`, `position`, `class`,
/// `month`, `routine`, `system` or, from Phase 8, `import_batch`; `reference`
/// is an id, `account:asset`, a month `AAAA-MM` or a routine name.
pub type AlertSubject {
  AlertSubject(kind: String, reference: String, label: String)
}

/// One alert. Title and body carry no currency values; the money in `data`
/// (`value_brl`, `deviation_amount_brl`) is kept apart, for the discreet mode.
pub type AlertItem {
  AlertItem(
    id: Int,
    kind: String,
    severity: String,
    status: String,
    subject: AlertSubject,
    title: String,
    body: String,
    value_brl: Option(String),
    deviation_amount_brl: Option(String),
    /// Phase 7 (`darf_due`): what is left to pay on the DARF.
    balance_brl: Option(String),
    /// Phase 9 (`connection_attention`): `data.reason`, the code of why the
    /// connection needs the person (`consent_expiring`, `item_error`,
    /// `stale_item`, `secret_expiring`).
    reason: Option(String),
    created_at: String,
    updated_at: String,
    seen_at: Option(String),
    dismissed_at: Option(String),
    resolved_at: Option(String),
  )
}

pub type AlertListResponse {
  AlertListResponse(items: List(AlertItem), counts: AlertCounts, page: PageInfo)
}

pub type AlertAckResponse {
  AlertAckResponse(alert: AlertItem, dry_run: Bool, audit_id: Option(Int))
}

/// One deterministic routine with its last run.
pub type RoutineItem {
  RoutineItem(
    name: String,
    schedule: String,
    enabled: Bool,
    depends_on: List(String),
    last_run_at: Option(String),
    next_run_at: Option(String),
    last_status: Option(String),
    last_error: Option(String),
    attempts: Option(Int),
    failing_since: Option(String),
  )
}

pub type RoutineListResponse {
  RoutineListResponse(items: List(RoutineItem))
}

/// Result of `routine_run`. `summary` holds counts only, already as text pairs.
pub type RoutineRunResponse {
  RoutineRunResponse(
    routine: String,
    status: String,
    run_id: Option(Int),
    attempts: Int,
    summary: List(#(String, String)),
    error: Option(String),
    audit_id: Option(Int),
  )
}

pub fn alert_counts_decoder() -> Decoder(AlertCounts) {
  use urgent <- decode.optional_field("urgent", 0, decode.int)
  use attention <- decode.optional_field("attention", 0, decode.int)
  use info <- decode.optional_field("info", 0, decode.int)
  use total <- decode.optional_field("total", 0, decode.int)
  decode.success(AlertCounts(urgent:, attention:, info:, total:))
}

pub fn alert_subject_decoder() -> Decoder(AlertSubject) {
  use kind <- decode.field("kind", decode.string)
  use reference <- string_field_or("ref", "")
  use label <- string_field_or("label", "")
  decode.success(AlertSubject(kind:, reference:, label:))
}

pub fn alert_item_decoder() -> Decoder(AlertItem) {
  use id <- decode.field("id", decode.int)
  use kind <- decode.field("kind", decode.string)
  use severity <- decode.field("severity", decode.string)
  use status <- decode.field("status", decode.string)
  use subject <- decode.field("subject", alert_subject_decoder())
  use title <- decode.field("title", decode.string)
  use body <- string_field_or("body", "")
  use value_brl <- decode.optional_field(
    "data",
    None,
    decode.optional(data_string_decoder("value_brl")),
  )
  use deviation_amount_brl <- decode.optional_field(
    "data",
    None,
    decode.optional(data_string_decoder("deviation_amount_brl")),
  )
  use balance_brl <- decode.optional_field(
    "data",
    None,
    decode.optional(data_string_decoder("balance_brl")),
  )
  use reason <- decode.optional_field(
    "data",
    None,
    decode.optional(data_text_decoder("reason")),
  )
  use created_at <- decode.field("created_at", decode.string)
  use updated_at <- string_field_or("updated_at", "")
  use seen_at <- opt_field("seen_at", decode.string)
  use dismissed_at <- opt_field("dismissed_at", decode.string)
  use resolved_at <- opt_field("resolved_at", decode.string)
  decode.success(AlertItem(
    id:,
    kind:,
    severity:,
    status:,
    subject:,
    title:,
    body:,
    value_brl: option.flatten(value_brl),
    deviation_amount_brl: option.flatten(deviation_amount_brl),
    balance_brl: option.flatten(balance_brl),
    reason: option.flatten(reason),
    created_at:,
    updated_at:,
    seen_at:,
    dismissed_at:,
    resolved_at:,
  ))
}

/// A decimal-text entry of an alert's `data` object, when present.
fn data_string_decoder(key: String) -> Decoder(Option(String)) {
  decode.optional_field(
    key,
    None,
    decode.optional(decode.string),
    decode.success,
  )
}

/// A text entry of an alert's `data` object; a value of any other type is
/// ignored, so that it never hides the alert.
fn data_text_decoder(key: String) -> Decoder(Option(String)) {
  decode.optional_field(
    key,
    None,
    decode.one_of(decode.string |> decode.map(Some), [decode.success(None)]),
    decode.success,
  )
}

pub fn alert_list_response_decoder() -> Decoder(AlertListResponse) {
  use items <- list_field_or_empty("items", alert_item_decoder())
  use counts <- decode.optional_field(
    "counts",
    AlertCounts(urgent: 0, attention: 0, info: 0, total: 0),
    alert_counts_decoder(),
  )
  use page <- decode.optional_field(
    "page",
    PageInfo(next_cursor: None),
    page_info_decoder(),
  )
  decode.success(AlertListResponse(items:, counts:, page:))
}

pub fn alert_ack_response_decoder() -> Decoder(AlertAckResponse) {
  use alert <- decode.field("alert", alert_item_decoder())
  use dry_run <- decode.optional_field("dry_run", False, decode.bool)
  use audit_id <- opt_field("audit_id", decode.int)
  decode.success(AlertAckResponse(alert:, dry_run:, audit_id:))
}

pub fn routine_item_decoder() -> Decoder(RoutineItem) {
  use name <- decode.field("name", decode.string)
  use schedule <- decode.field("schedule", decode.string)
  use enabled <- decode.optional_field("enabled", True, decode.bool)
  use depends_on <- list_field_or_empty("depends_on", decode.string)
  use last_run_at <- opt_field("last_run_at", decode.string)
  use next_run_at <- opt_field("next_run_at", decode.string)
  use last_status <- opt_field("last_status", decode.string)
  use last_error <- opt_field("last_error", decode.string)
  use attempts <- opt_field("attempts", decode.int)
  use failing_since <- opt_field("failing_since", decode.string)
  decode.success(RoutineItem(
    name:,
    schedule:,
    enabled:,
    depends_on:,
    last_run_at:,
    next_run_at:,
    last_status:,
    last_error:,
    attempts:,
    failing_since:,
  ))
}

pub fn routine_list_response_decoder() -> Decoder(RoutineListResponse) {
  use items <- list_field_or_empty("items", routine_item_decoder())
  decode.success(RoutineListResponse(items:))
}

/// Keeps the summary entries that are numbers, booleans or text, as text.
fn summary_pairs_decoder() -> Decoder(List(#(String, String))) {
  let scalar =
    decode.one_of(decode.int |> decode.map(int.to_string), [
      decode.bool
        |> decode.map(fn(b) {
          case b {
            True -> "sim"
            False -> "não"
          }
        }),
      decode.string,
    ])
    |> decode.map(Some)
  let any_value = decode.one_of(scalar, [decode.success(None)])
  decode.dict(decode.string, any_value)
  |> decode.map(fn(d) {
    dict.to_list(d)
    |> list.filter_map(fn(pair) {
      case pair {
        #(k, Some(v)) -> Ok(#(k, v))
        #(_, None) -> Error(Nil)
      }
    })
    |> list.sort(fn(a, b) { string.compare(a.0, b.0) })
  })
}

pub fn routine_run_response_decoder() -> Decoder(RoutineRunResponse) {
  use routine <- decode.field("routine", decode.string)
  use status <- decode.field("status", decode.string)
  use run_id <- opt_field("run_id", decode.int)
  use attempts <- decode.optional_field("attempts", 1, decode.int)
  use summary <- decode.optional_field("summary", [], summary_pairs_decoder())
  use error <- opt_field("error", decode.string)
  use audit_id <- opt_field("audit_id", decode.int)
  decode.success(RoutineRunResponse(
    routine:,
    status:,
    run_id:,
    attempts:,
    summary:,
    error:,
    audit_id:,
  ))
}

// ---------------------------------------------------------------------------
// 21. Phase 6 — Risk, goals and projections
//     (`exposure_get`, `concentration_get`, `liquidity_get`, `stress_test_run`,
//     `risk_history_get`, `goal_list`, `projection_run`)
// ---------------------------------------------------------------------------

/// A position a risk rule could not use, and what its registration lacks
/// (`issuer`, `product`, `maturity_date`).
pub type RiskIncompleteItem {
  RiskIncompleteItem(
    account_id: Int,
    asset_id: Int,
    asset_name: String,
    missing: String,
  )
}

pub type ExposureItem {
  ExposureItem(
    key: String,
    label: String,
    value_brl: String,
    share_pct: String,
    adjusted: Bool,
  )
}

pub type ExposureGetResponse {
  ExposureGetResponse(
    as_of: String,
    dimension: String,
    scope: String,
    total_brl: String,
    items: List(ExposureItem),
    incomplete: List(RiskIncompleteItem),
    quality: QualityBlock,
  )
}

pub type TopPosition {
  TopPosition(
    asset_id: Int,
    asset_name: String,
    value_brl: String,
    share_pct: String,
  )
}

/// The largest issuer or institution.
pub type GroupShare {
  GroupShare(key: String, label: String, value_brl: String, share_pct: String)
}

/// A share above a ceiling of the policy; `scope` is `asset`, `issuer` or
/// `institution`.
pub type LimitBreach {
  LimitBreach(
    scope: String,
    key: String,
    label: String,
    value_brl: String,
    share_pct: String,
    limit_pct: String,
    excess_brl: String,
  )
}

pub type FgcGroup {
  FgcGroup(
    key: String,
    issuer_group: String,
    covered_brl: String,
    within_limit_brl: String,
    above_limit_brl: String,
  )
}

pub type FgcBlock {
  FgcBlock(
    per_institution_limit: Option(String),
    verified_on: Option(String),
    groups: List(FgcGroup),
    within_limit_total_brl: String,
    global_cap_brl: String,
    above_global_cap_brl: String,
  )
}

pub type RiskLimitsView {
  RiskLimitsView(
    max_asset_pct: Option(String),
    max_issuer_pct: Option(String),
    max_institution_pct: Option(String),
  )
}

pub type ConcentrationGetResponse {
  ConcentrationGetResponse(
    as_of: String,
    investable_total_brl: String,
    top_positions: List(TopPosition),
    top5_share_pct: String,
    concentration_index: String,
    largest_issuer: Option(GroupShare),
    largest_institution: Option(GroupShare),
    limits: RiskLimitsView,
    limit_breaches: List(LimitBreach),
    fgc: Option(FgcBlock),
    incomplete: List(RiskIncompleteItem),
    quality: QualityBlock,
  )
}

pub type LiquidityBucket {
  LiquidityBucket(
    band: String,
    label: String,
    value_brl: String,
    share_pct: String,
  )
}

/// One title in the maturity calendar; `matured` when already past and held.
pub type MaturityItem {
  MaturityItem(
    account_id: Int,
    asset_id: Int,
    asset_name: String,
    maturity_date: String,
    value_brl: String,
    matured: Bool,
  )
}

pub type MaturityMonth {
  MaturityMonth(month: String, amount: String, items: List(MaturityItem))
}

/// The reserve of the policy against the immediately available value.
/// `status`: `ok`, `short`, `unavailable` or `not_defined`; `rule` is either
/// an amount or a number of months of expenses.
pub type ReserveCheck {
  ReserveCheck(
    status: String,
    rule_amount: Option(String),
    rule_months: Option(String),
    monthly_expense: Option(String),
    required: Option(String),
    available: String,
    shortfall: Option(String),
  )
}

pub type LiquidityGetResponse {
  LiquidityGetResponse(
    as_of: String,
    horizon_months: Int,
    total_brl: String,
    buckets: List(LiquidityBucket),
    available_immediate_brl: String,
    available_5_business_days_brl: String,
    reserve: ReserveCheck,
    maturities: List(MaturityMonth),
    incomplete: List(RiskIncompleteItem),
    quality: QualityBlock,
  )
}

pub type StressScenarioRef {
  StressScenarioRef(id: Int, name: String, builtin: Bool)
}

pub type StressTotals {
  StressTotals(before: String, after: String, loss: String, loss_pct: String)
}

pub type StressClassLoss {
  StressClassLoss(
    class_code: Option(String),
    class_name: String,
    before: String,
    after: String,
    loss: String,
  )
}

pub type StressContributor {
  StressContributor(
    asset_id: Int,
    asset_name: String,
    before: String,
    after: String,
    loss: String,
  )
}

pub type StressNotShocked {
  StressNotShocked(asset_name: String, value_brl: String, reason: String)
}

/// One scenario applied. `empty` marks an example still without percentages;
/// `shocks` keeps the factors and their percentages, as text.
pub type StressRunResult {
  StressRunResult(
    stress_scenario: Option(StressScenarioRef),
    shocks: List(#(String, String)),
    empty: Bool,
    total: StressTotals,
    investable: StressTotals,
    loss_by_class: List(StressClassLoss),
    top_contributors: List(StressContributor),
    allocation_after: List(ClassAllocationItem),
    curve_rate_sensitive_brl: String,
    not_shocked: List(StressNotShocked),
    approximations: List(String),
  )
}

pub type StressTestRunResponse {
  StressTestRunResponse(
    as_of: String,
    results: List(StressRunResult),
    quality: QualityBlock,
  )
}

pub type Drawdown {
  Drawdown(pct: String, peak_date: String, trough_date: String)
}

pub type MonthReturn {
  MonthReturn(month: String, return_pct: String)
}

/// `insufficient` lists the measures without enough history.
pub type RiskHistoryGetResponse {
  RiskHistoryGetResponse(
    period: String,
    from: Option(String),
    to: String,
    daily_returns: Int,
    volatility_pct: Option(String),
    max_drawdown: Option(Drawdown),
    complete_months: Int,
    worst_month: Option(MonthReturn),
    negative_months_pct: Option(String),
    insufficient: List(String),
  )
}

/// A goal. `kind`: `amount`, `financial_independence` or `income`; `scope`:
/// `investable`, `net_worth` or `class:<code>`.
pub type GoalRecord {
  GoalRecord(
    id: Int,
    name: String,
    kind: String,
    scope: String,
    target_amount: Option(String),
    target_date: Option(String),
    priority: Int,
    status: String,
  )
}

/// Progress of a goal. `projected` pairs each assumption scenario with the
/// projected date, `None` when the projection does not reach the goal;
/// `slack_months` is negative when the projection is late.
pub type GoalItem {
  GoalItem(
    goal: GoalRecord,
    current_brl: String,
    target_brl: Option(String),
    progress_pct: Option(String),
    projected: List(#(String, Option(String))),
    required_monthly_contribution_brl: Option(String),
    slack_months: Option(Int),
    warnings: List(CalcWarning),
  )
}

/// The assumptions used: each field with its value as text and its source
/// (`input`, `policy`, `derived`, `default` or `missing`).
pub type AssumptionsUsed {
  AssumptionsUsed(
    values: List(#(String, String)),
    sources: List(#(String, String)),
    derived_monthly_contribution_brl: Option(String),
  )
}

pub type GoalListResponse {
  GoalListResponse(
    as_of: String,
    items: List(GoalItem),
    assumptions_used: Option(AssumptionsUsed),
    warnings: List(CalcWarning),
  )
}

pub type ProjectionPoint {
  ProjectionPoint(
    month: Int,
    date: Option(String),
    real: String,
    nominal: Option(String),
    investable: String,
    goods: String,
    contributed: String,
    earned: String,
  )
}

/// A goal along one projection: the month and date it is reached, or why not.
pub type GoalMilestone {
  GoalMilestone(
    goal_id: Int,
    name: String,
    target_brl: Option(String),
    date: Option(String),
    unavailable: Option(CalcWarning),
  )
}

pub type ProjectionScenario {
  ProjectionScenario(
    name: String,
    annual_return_pct: String,
    monthly_contribution_brl: String,
    contribution_growth_pct: String,
    inflation_pct: Option(String),
    points: List(ProjectionPoint),
    goals: List(GoalMilestone),
  )
}

pub type SimulationBand {
  SimulationBand(
    month: Int,
    date: Option(String),
    p10: String,
    p50: String,
    p90: String,
  )
}

pub type SimulationGoal {
  SimulationGoal(
    goal_id: Int,
    name: String,
    reach_share_pct: Option(String),
    median_date: Option(String),
  )
}

pub type SimulationView {
  SimulationView(
    runs: Int,
    bands: List(SimulationBand),
    goals: List(SimulationGoal),
    notes: List(String),
  )
}

pub type ProjectionRunResponse {
  ProjectionRunResponse(
    as_of: String,
    months: Int,
    granularity: String,
    start_investable_brl: String,
    scenarios: List(ProjectionScenario),
    simulation: Option(SimulationView),
    assumptions_used: AssumptionsUsed,
    warnings: List(CalcWarning),
    quality: QualityBlock,
  )
}

// --- Phase 6 decoders -------------------------------------------------------

pub fn risk_incomplete_item_decoder() -> Decoder(RiskIncompleteItem) {
  use account_id <- decode.field("account_id", decode.int)
  use asset_id <- decode.field("asset_id", decode.int)
  use asset_name <- decode.field("asset_name", decode.string)
  use missing <- decode.field("missing", decode.string)
  decode.success(RiskIncompleteItem(
    account_id:,
    asset_id:,
    asset_name:,
    missing:,
  ))
}

pub fn exposure_item_decoder() -> Decoder(ExposureItem) {
  use key <- decode.field("key", decode.string)
  use label <- decode.field("label", decode.string)
  use value_brl <- decode.field("value_brl", decode.string)
  use share_pct <- decode.field("share_pct", decode.string)
  use adjusted <- decode.optional_field("adjusted", False, decode.bool)
  decode.success(ExposureItem(key:, label:, value_brl:, share_pct:, adjusted:))
}

pub fn exposure_get_response_decoder() -> Decoder(ExposureGetResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use dimension <- decode.field("dimension", decode.string)
  use scope <- decode.field("scope", decode.string)
  use total_brl <- decode.field("total_brl", decode.string)
  use items <- list_field_or_empty("items", exposure_item_decoder())
  use incomplete <- list_field_or_empty(
    "incomplete",
    risk_incomplete_item_decoder(),
  )
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(ExposureGetResponse(
    as_of:,
    dimension:,
    scope:,
    total_brl:,
    items:,
    incomplete:,
    quality:,
  ))
}

fn top_position_decoder() -> Decoder(TopPosition) {
  use asset_id <- decode.field("asset_id", decode.int)
  use asset_name <- decode.field("asset_name", decode.string)
  use value_brl <- decode.field("value_brl", decode.string)
  use share_pct <- decode.field("share_pct", decode.string)
  decode.success(TopPosition(asset_id:, asset_name:, value_brl:, share_pct:))
}

fn group_share_decoder() -> Decoder(GroupShare) {
  use key <- decode.field("key", decode.string)
  use label <- decode.field("label", decode.string)
  use value_brl <- decode.field("value_brl", decode.string)
  use share_pct <- decode.field("share_pct", decode.string)
  decode.success(GroupShare(key:, label:, value_brl:, share_pct:))
}

fn limit_breach_decoder() -> Decoder(LimitBreach) {
  use scope <- decode.field("scope", decode.string)
  use key <- decode.field("key", decode.string)
  use label <- decode.field("label", decode.string)
  use value_brl <- decode.field("value_brl", decode.string)
  use share_pct <- decode.field("share_pct", decode.string)
  use limit_pct <- decode.field("limit_pct", decode.string)
  use excess_brl <- decode.field("excess_brl", decode.string)
  decode.success(LimitBreach(
    scope:,
    key:,
    label:,
    value_brl:,
    share_pct:,
    limit_pct:,
    excess_brl:,
  ))
}

fn fgc_group_decoder() -> Decoder(FgcGroup) {
  use key <- decode.field("key", decode.string)
  use issuer_group <- string_field_any("issuer_group", ["label"])
  use covered_brl <- decode.field("covered_brl", decode.string)
  use within_limit_brl <- decode.field("within_limit_brl", decode.string)
  use above_limit_brl <- decode.field("above_limit_brl", decode.string)
  decode.success(FgcGroup(
    key:,
    issuer_group:,
    covered_brl:,
    within_limit_brl:,
    above_limit_brl:,
  ))
}

fn fgc_block_decoder() -> Decoder(FgcBlock) {
  use per_institution_limit <- decode.optional_field(
    "rule_set",
    None,
    decode.optional(decode.at(["per_institution_limit"], decode.string)),
  )
  use verified_on <- decode.optional_field(
    "rule_set",
    None,
    decode.optional(decode.at(["verified_on"], decode.string)),
  )
  use groups <- list_field_or_empty("groups", fgc_group_decoder())
  use within_limit_total_brl <- decode.field(
    "within_limit_total_brl",
    decode.string,
  )
  use global_cap_brl <- decode.field("global_cap_brl", decode.string)
  use above_global_cap_brl <- decode.field(
    "above_global_cap_brl",
    decode.string,
  )
  decode.success(FgcBlock(
    per_institution_limit:,
    verified_on:,
    groups:,
    within_limit_total_brl:,
    global_cap_brl:,
    above_global_cap_brl:,
  ))
}

fn risk_limits_view_decoder() -> Decoder(RiskLimitsView) {
  use max_asset_pct <- opt_field("max_asset_pct", decode.string)
  use max_issuer_pct <- opt_field("max_issuer_pct", decode.string)
  use max_institution_pct <- opt_field("max_institution_pct", decode.string)
  decode.success(RiskLimitsView(
    max_asset_pct:,
    max_issuer_pct:,
    max_institution_pct:,
  ))
}

pub fn concentration_get_response_decoder() -> Decoder(ConcentrationGetResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use investable_total_brl <- decode.field(
    "investable_total_brl",
    decode.string,
  )
  use top_positions <- list_field_or_empty(
    "top_positions",
    top_position_decoder(),
  )
  use top5_share_pct <- decode.field("top5_share_pct", decode.string)
  use concentration_index <- decode.field("concentration_index", decode.string)
  use largest_issuer <- opt_field("largest_issuer", group_share_decoder())
  use largest_institution <- opt_field(
    "largest_institution",
    group_share_decoder(),
  )
  use limits <- decode.optional_field(
    "limits",
    RiskLimitsView(None, None, None),
    risk_limits_view_decoder(),
  )
  use limit_breaches <- list_field_or_empty(
    "limit_breaches",
    limit_breach_decoder(),
  )
  use fgc <- opt_field("fgc", fgc_block_decoder())
  use incomplete <- list_field_or_empty(
    "incomplete",
    risk_incomplete_item_decoder(),
  )
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(ConcentrationGetResponse(
    as_of:,
    investable_total_brl:,
    top_positions:,
    top5_share_pct:,
    concentration_index:,
    largest_issuer:,
    largest_institution:,
    limits:,
    limit_breaches:,
    fgc:,
    incomplete:,
    quality:,
  ))
}

fn liquidity_bucket_decoder() -> Decoder(LiquidityBucket) {
  use band <- decode.field("band", decode.string)
  use label <- decode.field("label", decode.string)
  use value_brl <- decode.field("value_brl", decode.string)
  use share_pct <- decode.field("share_pct", decode.string)
  decode.success(LiquidityBucket(band:, label:, value_brl:, share_pct:))
}

pub fn maturity_item_decoder() -> Decoder(MaturityItem) {
  use account_id <- decode.field("account_id", decode.int)
  use asset_id <- decode.field("asset_id", decode.int)
  use asset_name <- decode.field("asset_name", decode.string)
  use maturity_date <- decode.field("maturity_date", decode.string)
  use value_brl <- decode.field("value_brl", decode.string)
  use matured <- decode.optional_field("matured", False, decode.bool)
  decode.success(MaturityItem(
    account_id:,
    asset_id:,
    asset_name:,
    maturity_date:,
    value_brl:,
    matured:,
  ))
}

fn maturity_month_decoder() -> Decoder(MaturityMonth) {
  use month <- decode.field("month", decode.string)
  use amount <- decode.field("amount", decode.string)
  use items <- list_field_or_empty("items", maturity_item_decoder())
  decode.success(MaturityMonth(month:, amount:, items:))
}

/// `{"amount": "30000"}` or `{"months_of_expenses": "6"}`; anything else, none.
fn reserve_rule_decoder() -> Decoder(#(Option(String), Option(String))) {
  decode.one_of(
    decode.at(["amount"], decode.string)
      |> decode.map(fn(amount) { #(Some(amount), None) }),
    [
      decode.at(["months_of_expenses"], decode.string)
        |> decode.map(fn(months) { #(None, Some(months)) }),
      decode.success(#(None, None)),
    ],
  )
}

fn reserve_check_decoder() -> Decoder(ReserveCheck) {
  use status <- decode.field("status", decode.string)
  use rule <- decode.optional_field(
    "rule",
    #(None, None),
    reserve_rule_decoder(),
  )
  let #(rule_amount, rule_months) = rule
  use monthly_expense <- opt_field("monthly_expense", decode.string)
  use required <- opt_field("required", decode.string)
  use available <- decode.field("available", decode.string)
  use shortfall <- opt_field("shortfall", decode.string)
  decode.success(ReserveCheck(
    status:,
    rule_amount:,
    rule_months:,
    monthly_expense:,
    required:,
    available:,
    shortfall:,
  ))
}

pub fn liquidity_get_response_decoder() -> Decoder(LiquidityGetResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use horizon_months <- decode.field("horizon_months", decode.int)
  use total_brl <- decode.field("total_brl", decode.string)
  use buckets <- list_field_or_empty("buckets", liquidity_bucket_decoder())
  use available_immediate_brl <- decode.field(
    "available_immediate_brl",
    decode.string,
  )
  use available_5_business_days_brl <- decode.field(
    "available_5_business_days_brl",
    decode.string,
  )
  use reserve <- decode.field("reserve", reserve_check_decoder())
  use maturities <- list_field_or_empty("maturities", maturity_month_decoder())
  use incomplete <- list_field_or_empty(
    "incomplete",
    risk_incomplete_item_decoder(),
  )
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(LiquidityGetResponse(
    as_of:,
    horizon_months:,
    total_brl:,
    buckets:,
    available_immediate_brl:,
    available_5_business_days_brl:,
    reserve:,
    maturities:,
    incomplete:,
    quality:,
  ))
}

fn stress_scenario_ref_decoder() -> Decoder(StressScenarioRef) {
  use id <- decode.field("id", decode.int)
  use name <- decode.field("name", decode.string)
  use builtin <- decode.optional_field("builtin", False, decode.bool)
  decode.success(StressScenarioRef(id:, name:, builtin:))
}

fn stress_totals_decoder() -> Decoder(StressTotals) {
  use before <- decode.field("before", decode.string)
  use after <- decode.field("after", decode.string)
  use loss <- decode.field("loss", decode.string)
  use loss_pct <- decode.field("loss_pct", decode.string)
  decode.success(StressTotals(before:, after:, loss:, loss_pct:))
}

fn stress_class_loss_decoder() -> Decoder(StressClassLoss) {
  use class_code <- opt_field("class_code", decode.string)
  use class_name <- decode.field("class_name", decode.string)
  use before <- decode.field("before", decode.string)
  use after <- decode.field("after", decode.string)
  use loss <- decode.field("loss", decode.string)
  decode.success(StressClassLoss(
    class_code:,
    class_name:,
    before:,
    after:,
    loss:,
  ))
}

fn stress_contributor_decoder() -> Decoder(StressContributor) {
  use asset_id <- decode.field("asset_id", decode.int)
  use asset_name <- decode.field("asset_name", decode.string)
  use before <- decode.field("before", decode.string)
  use after <- decode.field("after", decode.string)
  use loss <- decode.field("loss", decode.string)
  decode.success(StressContributor(
    asset_id:,
    asset_name:,
    before:,
    after:,
    loss:,
  ))
}

fn stress_not_shocked_decoder() -> Decoder(StressNotShocked) {
  use asset_name <- decode.field("asset_name", decode.string)
  use value_brl <- decode.field("value_brl", decode.string)
  use reason <- decode.field("reason", decode.string)
  decode.success(StressNotShocked(asset_name:, value_brl:, reason:))
}

/// A JSON object of scalars as sorted `(key, text)` pairs.
fn scalar_pairs_decoder() -> Decoder(List(#(String, String))) {
  decode.dict(decode.string, json_value_decoder())
  |> decode.map(fn(d) {
    dict.to_list(d)
    |> list.map(fn(pair) { #(pair.0, json_value_to_string(pair.1)) })
    |> list.sort(fn(a, b) { string.compare(a.0, b.0) })
  })
}

fn stress_run_result_decoder() -> Decoder(StressRunResult) {
  use stress_scenario <- opt_field(
    "stress_scenario",
    stress_scenario_ref_decoder(),
  )
  use shocks <- decode.optional_field("shocks", [], scalar_pairs_decoder())
  use empty <- decode.optional_field("empty", False, decode.bool)
  use total <- decode.field("total", stress_totals_decoder())
  use investable <- decode.field("investable", stress_totals_decoder())
  use loss_by_class <- list_field_or_empty(
    "loss_by_class",
    stress_class_loss_decoder(),
  )
  use top_contributors <- list_field_or_empty(
    "top_contributors",
    stress_contributor_decoder(),
  )
  use allocation_after <- list_field_or_empty(
    "allocation_after",
    class_allocation_item_decoder(),
  )
  use curve_rate_sensitive_brl <- string_field_or(
    "curve_rate_sensitive_brl",
    "0.00",
  )
  use not_shocked <- list_field_or_empty(
    "not_shocked",
    stress_not_shocked_decoder(),
  )
  use approximations <- list_field_or_empty("approximations", decode.string)
  decode.success(StressRunResult(
    stress_scenario:,
    shocks:,
    empty:,
    total:,
    investable:,
    loss_by_class:,
    top_contributors:,
    allocation_after:,
    curve_rate_sensitive_brl:,
    not_shocked:,
    approximations:,
  ))
}

pub fn stress_test_run_response_decoder() -> Decoder(StressTestRunResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use results <- list_field_or_empty("results", stress_run_result_decoder())
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(StressTestRunResponse(as_of:, results:, quality:))
}

fn drawdown_decoder() -> Decoder(Drawdown) {
  use pct <- decode.field("pct", decode.string)
  use peak_date <- decode.field("peak_date", decode.string)
  use trough_date <- decode.field("trough_date", decode.string)
  decode.success(Drawdown(pct:, peak_date:, trough_date:))
}

fn month_return_decoder() -> Decoder(MonthReturn) {
  use month <- decode.field("month", decode.string)
  use return_pct <- decode.field("return_pct", decode.string)
  decode.success(MonthReturn(month:, return_pct:))
}

pub fn risk_history_get_response_decoder() -> Decoder(RiskHistoryGetResponse) {
  use period <- decode.field("period", decode.string)
  use from <- opt_field("from", decode.string)
  use to <- decode.field("to", decode.string)
  use daily_returns <- decode.optional_field("daily_returns", 0, decode.int)
  use volatility_pct <- opt_field("volatility_pct", decode.string)
  use max_drawdown <- opt_field("max_drawdown", drawdown_decoder())
  use complete_months <- decode.optional_field("complete_months", 0, decode.int)
  use worst_month <- opt_field("worst_month", month_return_decoder())
  use negative_months_pct <- opt_field("negative_months_pct", decode.string)
  use insufficient <- list_field_or_empty("insufficient", decode.string)
  decode.success(RiskHistoryGetResponse(
    period:,
    from:,
    to:,
    daily_returns:,
    volatility_pct:,
    max_drawdown:,
    complete_months:,
    worst_month:,
    negative_months_pct:,
    insufficient:,
  ))
}

fn goal_record_decoder() -> Decoder(GoalRecord) {
  use id <- decode.field("id", decode.int)
  use name <- decode.field("name", decode.string)
  use kind <- decode.field("kind", decode.string)
  use scope <- string_field_or("scope", "investable")
  use target_amount <- opt_field("target_amount", decode.string)
  use target_date <- opt_field("target_date", decode.string)
  use priority <- decode.optional_field("priority", 0, decode.int)
  use status <- string_field_or("status", "active")
  decode.success(GoalRecord(
    id:,
    name:,
    kind:,
    scope:,
    target_amount:,
    target_date:,
    priority:,
    status:,
  ))
}

/// `{ "<scenario>": "AAAA-MM-DD" | null }` as pairs sorted by scenario, with
/// `base` first.
fn projected_dates_decoder() -> Decoder(List(#(String, Option(String)))) {
  decode.dict(decode.string, decode.optional(decode.string))
  |> decode.map(fn(d) {
    dict.to_list(d)
    |> list.sort(fn(a, b) {
      case a.0, b.0 {
        "base", _ -> order.Lt
        _, "base" -> order.Gt
        x, y -> string.compare(x, y)
      }
    })
  })
}

fn goal_item_decoder() -> Decoder(GoalItem) {
  use goal <- decode.field("goal", goal_record_decoder())
  use current_brl <- decode.field("current_brl", decode.string)
  use target_brl <- opt_field("target_brl", decode.string)
  use progress_pct <- opt_field("progress_pct", decode.string)
  use projected <- decode.optional_field(
    "projected",
    [],
    projected_dates_decoder(),
  )
  use required_monthly_contribution_brl <- opt_field(
    "required_monthly_contribution_brl",
    decode.string,
  )
  use slack_months <- opt_field("slack_months", decode.int)
  use warnings <- list_field_or_empty("warnings", calc_warning_decoder())
  decode.success(GoalItem(
    goal:,
    current_brl:,
    target_brl:,
    progress_pct:,
    projected:,
    required_monthly_contribution_brl:,
    slack_months:,
    warnings:,
  ))
}

/// Flattens the assumption values into `(path, text)` pairs, e.g.
/// `("expected_real_return.acoes_br", "6")`, sorted by path.
fn assumption_values_decoder() -> Decoder(List(#(String, String))) {
  json_value_decoder()
  |> decode.map(fn(v) {
    flatten_json("", v)
    |> list.sort(fn(a, b) { string.compare(a.0, b.0) })
  })
}

fn flatten_json(prefix: String, value: JsonValue) -> List(#(String, String)) {
  case value {
    JsonObject(fields) ->
      dict.to_list(fields)
      |> list.flat_map(fn(pair) {
        let path = case prefix {
          "" -> pair.0
          _ -> prefix <> "." <> pair.0
        }
        flatten_json(path, pair.1)
      })
    JsonNull -> []
    other -> [#(prefix, json_value_to_string(other))]
  }
}

pub fn assumptions_used_decoder() -> Decoder(AssumptionsUsed) {
  use values <- decode.optional_field("values", [], assumption_values_decoder())
  use sources <- decode.optional_field("sources", [], scalar_pairs_decoder())
  use derived_monthly_contribution_brl <- opt_field(
    "derived_monthly_contribution_brl",
    decode.string,
  )
  decode.success(AssumptionsUsed(
    values:,
    sources:,
    derived_monthly_contribution_brl:,
  ))
}

pub fn goal_list_response_decoder() -> Decoder(GoalListResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use items <- list_field_or_empty("items", goal_item_decoder())
  use assumptions_used <- opt_field(
    "assumptions_used",
    assumptions_used_decoder(),
  )
  use warnings <- list_field_or_empty("warnings", calc_warning_decoder())
  decode.success(GoalListResponse(as_of:, items:, assumptions_used:, warnings:))
}

fn projection_point_decoder() -> Decoder(ProjectionPoint) {
  use month <- decode.field("month", decode.int)
  use date <- opt_field("date", decode.string)
  use real <- decode.field("real", decode.string)
  use nominal <- opt_field("nominal", decode.string)
  use investable <- decode.field("investable", decode.string)
  use goods <- string_field_or("goods", "0.00")
  use contributed <- decode.field("contributed", decode.string)
  use earned <- decode.field("earned", decode.string)
  decode.success(ProjectionPoint(
    month:,
    date:,
    real:,
    nominal:,
    investable:,
    goods:,
    contributed:,
    earned:,
  ))
}

fn goal_milestone_decoder() -> Decoder(GoalMilestone) {
  use goal_id <- decode.field("goal_id", decode.int)
  use name <- decode.field("name", decode.string)
  use target_brl <- opt_field("target_brl", decode.string)
  use date <- opt_field("date", decode.string)
  use unavailable <- opt_field("unavailable", calc_warning_decoder())
  decode.success(GoalMilestone(
    goal_id:,
    name:,
    target_brl:,
    date:,
    unavailable:,
  ))
}

fn projection_scenario_decoder() -> Decoder(ProjectionScenario) {
  use name <- decode.field("name", decode.string)
  use annual_return_pct <- decode.field("annual_return_pct", decode.string)
  use monthly_contribution_brl <- decode.field(
    "monthly_contribution_brl",
    decode.string,
  )
  use contribution_growth_pct <- string_field_or(
    "contribution_growth_pct",
    "0.00",
  )
  use inflation_pct <- opt_field("inflation_pct", decode.string)
  use points <- list_field_or_empty("points", projection_point_decoder())
  use goals <- list_field_or_empty("goals", goal_milestone_decoder())
  decode.success(ProjectionScenario(
    name:,
    annual_return_pct:,
    monthly_contribution_brl:,
    contribution_growth_pct:,
    inflation_pct:,
    points:,
    goals:,
  ))
}

fn simulation_band_decoder() -> Decoder(SimulationBand) {
  use month <- decode.field("month", decode.int)
  use date <- opt_field("date", decode.string)
  use p10 <- decode.field("p10", decode.string)
  use p50 <- decode.field("p50", decode.string)
  use p90 <- decode.field("p90", decode.string)
  decode.success(SimulationBand(month:, date:, p10:, p50:, p90:))
}

fn simulation_goal_decoder() -> Decoder(SimulationGoal) {
  use goal_id <- decode.field("goal_id", decode.int)
  use name <- decode.field("name", decode.string)
  use reach_share_pct <- opt_field("reach_share_pct", decode.string)
  use median_date <- opt_field("median_date", decode.string)
  decode.success(SimulationGoal(goal_id:, name:, reach_share_pct:, median_date:))
}

fn simulation_view_decoder() -> Decoder(SimulationView) {
  use runs <- decode.field("runs", decode.int)
  use bands <- list_field_or_empty("bands", simulation_band_decoder())
  use goals <- list_field_or_empty("goals", simulation_goal_decoder())
  use notes <- list_field_or_empty("notes", decode.string)
  decode.success(SimulationView(runs:, bands:, goals:, notes:))
}

pub fn projection_run_response_decoder() -> Decoder(ProjectionRunResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use months <- decode.field("months", decode.int)
  use granularity <- string_field_or("granularity", "year")
  use start_investable_brl <- decode.field(
    "start_investable_brl",
    decode.string,
  )
  use scenarios <- list_field_or_empty(
    "scenarios",
    projection_scenario_decoder(),
  )
  use simulation <- opt_field("simulation", simulation_view_decoder())
  use assumptions_used <- decode.field(
    "assumptions_used",
    assumptions_used_decoder(),
  )
  use warnings <- list_field_or_empty("warnings", calc_warning_decoder())
  use quality <- decode.field("quality", quality_block_decoder())
  decode.success(ProjectionRunResponse(
    as_of:,
    months:,
    granularity:,
    start_investable_brl:,
    scenarios:,
    simulation:,
    assumptions_used:,
    warnings:,
    quality:,
  ))
}

// ---------------------------------------------------------------------------
// 22. Phase 7 — Taxes (`tax_month_get`, `tax_darf_list`, `tax_year_get`)
// ---------------------------------------------------------------------------

/// One reason why a tax result must be checked before it is used ("A conferir"):
/// a stable `code`, the text for the person and what it refers to (accounts,
/// entries or the open question).
pub type TaxReviewReason {
  TaxReviewReason(code: String, message: String, refers_to: List(String))
}

/// The tax rule set used by an assessment.
pub type TaxRuleSetRef {
  TaxRuleSetRef(
    id: String,
    valid_from: String,
    valid_to: Option(String),
    verified_on: String,
    verified_through: Option(Int),
  )
}

/// The exemption limit of a category in the month (stocks, crypto).
pub type TaxExemption {
  TaxExemption(limit_brl: String, sales_total_brl: String, applied: Bool)
}

/// A line of the `exchange_common` category (`stocks`, `etf_bdr`).
pub type TaxLine {
  TaxLine(
    line: String,
    sales_total_brl: String,
    result_brl: String,
    exempt: Bool,
  )
}

/// The monthly reporting of crypto operations outside Brazilian custody.
pub type TaxCryptoReporting {
  TaxCryptoReporting(
    operations_total_brl: String,
    limit_brl: String,
    exceeded: Bool,
    note: String,
  )
}

/// The assessment of one category in one month.
pub type TaxCategoryAssessment {
  TaxCategoryAssessment(
    category: String,
    sales_total_brl: String,
    result_brl: String,
    exempt_gain_brl: String,
    loss_before_brl: String,
    loss_used_brl: String,
    loss_after_brl: String,
    tax_base_brl: String,
    rate_pct: String,
    tax_brl: String,
    lines: List(TaxLine),
    exemption: Option(TaxExemption),
    reporting: Option(TaxCryptoReporting),
    needs_review: Bool,
    review_reasons: List(TaxReviewReason),
  )
}

/// IRRF of the month: recorded (the only one that offsets the tax) and expected.
pub type TaxIrrf {
  TaxIrrf(
    recorded_brl: String,
    expected_brl: String,
    balance_before_brl: String,
    used_brl: String,
    balance_after_brl: String,
  )
}

/// One sale, or part of a sale, assessed in the month.
pub type TaxOperation {
  TaxOperation(
    entry_id: Int,
    date: String,
    account_id: Int,
    asset_id: Int,
    asset: String,
    asset_kind: String,
    category: String,
    line: Option(String),
    day_trade: Bool,
    quantity: String,
    sale_brl: String,
    fees_brl: String,
    cost_brl: String,
    result_brl: String,
  )
}

/// The operations of the month: `count` of all, `items` up to the platform's cap.
pub type TaxOperations {
  TaxOperations(count: Int, items: List(TaxOperation), truncated: Bool)
}

pub type DarfPayment {
  DarfPayment(
    id: Int,
    paid_on: String,
    revenue_code: String,
    amount_brl: String,
  )
}

/// A DARF: a period and a tax, derived from the assessments and the payments.
/// `status` is `due`, `paid` or `waived`; `overdue` comes from the platform.
pub type Darf {
  Darf(
    period: String,
    tax: String,
    revenue_code: String,
    label: String,
    amount_brl: String,
    carried_in_brl: String,
    total_brl: String,
    paid_brl: String,
    balance_brl: String,
    due_date: String,
    status: String,
    overdue: Bool,
    payments: List(DarfPayment),
  )
}

pub type TaxMonthResponse {
  TaxMonthResponse(
    month: String,
    closed: Bool,
    rule_set: TaxRuleSetRef,
    categories: List(TaxCategoryAssessment),
    irrf: TaxIrrf,
    exchange_tax_brl: String,
    exchange_tax_due_brl: String,
    crypto_tax_due_brl: String,
    darfs: List(Darf),
    operations: TaxOperations,
    needs_review: Bool,
    review_reasons: List(TaxReviewReason),
    disclaimer: String,
  )
}

pub type TaxDarfTotals {
  TaxDarfTotals(due_brl: String, paid_brl: String)
}

pub type TaxDarfListResponse {
  TaxDarfListResponse(
    as_of: String,
    items: List(Darf),
    totals: TaxDarfTotals,
    disclaimer: String,
  )
}

/// One item of "Bens e Direitos".
pub type TaxAssetItem {
  TaxAssetItem(
    account_id: Int,
    account: String,
    institution: String,
    asset_id: Int,
    asset: String,
    asset_name: String,
    asset_kind: String,
    jurisdiction: String,
    group: String,
    code: String,
    code_status: String,
    note: Option(String),
    quantity_start: String,
    cost_start_brl: String,
    quantity_end: String,
    cost_end_brl: String,
    needs_review: Bool,
    review_reasons: List(TaxReviewReason),
  )
}

/// One line of an income block, by asset. `amount_brl` is the value in the
/// block: gross for exempt income, net for exclusive taxation.
pub type TaxIncomeItem {
  TaxIncomeItem(
    line: String,
    label: String,
    asset_id: Option(Int),
    asset: Option(String),
    amount_brl: String,
    gross_brl: String,
    withheld_brl: String,
    needs_review: Bool,
    note: Option(String),
  )
}

pub type TaxIncomeBlock {
  TaxIncomeBlock(total_brl: String, items: List(TaxIncomeItem))
}

pub type TaxVariableIncomeCategory {
  TaxVariableIncomeCategory(
    category: String,
    result_brl: String,
    exempt_gain_brl: String,
    loss_used_brl: String,
    tax_base_brl: String,
    tax_brl: String,
  )
}

/// Exchange categories in one month of the year.
pub type TaxVariableIncomeRow {
  TaxVariableIncomeRow(
    month: String,
    categories: List(TaxVariableIncomeCategory),
    irrf_recorded_brl: String,
    irrf_used_brl: String,
    tax_due_brl: String,
    paid_brl: String,
    needs_review: Bool,
  )
}

/// Crypto assets under Brazilian custody in one month of the year.
pub type TaxCryptoMonthRow {
  TaxCryptoMonthRow(
    month: String,
    sales_total_brl: String,
    result_brl: String,
    exempt_gain_brl: String,
    tax_base_brl: String,
    tax_brl: String,
    paid_brl: String,
    needs_review: Bool,
  )
}

/// The foreign tax credit of one income.
pub type TaxForeignCredit {
  TaxForeignCredit(
    entry_id: Int,
    date: String,
    asset: Option(String),
    gross_brl: String,
    withheld_brl: String,
    limit_brl: String,
    credit_brl: String,
    fx_buy_rate_missing: Bool,
  )
}

/// The yearly assessment of the investments abroad.
pub type TaxForeignYear {
  TaxForeignYear(
    year: Int,
    sales_total_brl: String,
    income_brl: String,
    gains_brl: String,
    losses_brl: String,
    result_brl: String,
    loss_before_brl: String,
    loss_used_brl: String,
    loss_after_brl: String,
    tax_base_brl: String,
    rate_pct: String,
    tax_before_credit_brl: String,
    foreign_tax_paid_brl: String,
    foreign_tax_credit_brl: String,
    tax_brl: String,
    credits: List(TaxForeignCredit),
    needs_review: Bool,
    review_reasons: List(TaxReviewReason),
  )
}

pub type TaxLossBalance {
  TaxLossBalance(category: String, loss_brl: String)
}

/// A withholding recorded on the entries that differs from what the rule expects.
pub type TaxWithholdingCheck {
  TaxWithholdingCheck(
    kind: String,
    entry_ids: List(Int),
    asset: Option(String),
    period: String,
    expected_brl: String,
    recorded_brl: String,
    difference_brl: String,
    message: String,
  )
}

/// An anticipated tax of a fund, collected in quotas (`come_cotas`).
pub type TaxComeCotasItem {
  TaxComeCotasItem(
    entry_id: Int,
    date: String,
    account_id: Int,
    asset_id: Int,
    asset: String,
    quantity: String,
  )
}

/// The declared result of a balance-tracked account in the year.
pub type TaxBalanceAccount {
  TaxBalanceAccount(
    account_id: Int,
    account: String,
    value_start_brl: Option(String),
    value_end_brl: Option(String),
    net_deposits_brl: String,
    declared_result_brl: Option(String),
    needs_review: Bool,
    note: String,
  )
}

/// The components of the minimum tax, listed without calculation.
pub type TaxMinimumComponents {
  TaxMinimumComponents(
    dividends_brl: String,
    jcp_brl: String,
    exchange_net_result_brl: String,
    foreign_result_brl: String,
    dividend_tax_withheld_brl: String,
    note: String,
  )
}

pub type TaxYearResponse {
  TaxYearResponse(
    year: Int,
    closed: Bool,
    rule_set_id: String,
    assets: List(TaxAssetItem),
    exempt_income: TaxIncomeBlock,
    exclusive_income: TaxIncomeBlock,
    review_income: TaxIncomeBlock,
    variable_income: List(TaxVariableIncomeRow),
    crypto: List(TaxCryptoMonthRow),
    foreign: Option(TaxForeignYear),
    loss_balances: List(TaxLossBalance),
    irrf_unused_brl: String,
    withholding_checks: List(TaxWithholdingCheck),
    come_cotas: List(TaxComeCotasItem),
    balance_accounts: List(TaxBalanceAccount),
    minimum_tax_components: Option(TaxMinimumComponents),
    needs_review: Bool,
    review_reasons: List(TaxReviewReason),
    disclaimer: String,
  )
}

pub fn tax_review_reason_decoder() -> Decoder(TaxReviewReason) {
  use code <- decode.field("code", decode.string)
  use message <- string_field_or("message", "")
  use refers_to <- list_field_or_empty("refers_to", decode.string)
  decode.success(TaxReviewReason(code:, message:, refers_to:))
}

fn tax_review_fields(
  next: fn(Bool, List(TaxReviewReason)) -> Decoder(b),
) -> Decoder(b) {
  use needs_review <- decode.optional_field("needs_review", False, decode.bool)
  use review_reasons <- list_field_or_empty(
    "review_reasons",
    tax_review_reason_decoder(),
  )
  next(needs_review, review_reasons)
}

pub fn tax_rule_set_ref_decoder() -> Decoder(TaxRuleSetRef) {
  use id <- decode.field("id", decode.string)
  use valid_from <- string_field_or("valid_from", "")
  use valid_to <- opt_field("valid_to", decode.string)
  use verified_on <- string_field_or("verified_on", "")
  use verified_through <- opt_field("verified_through", decode.int)
  decode.success(TaxRuleSetRef(
    id:,
    valid_from:,
    valid_to:,
    verified_on:,
    verified_through:,
  ))
}

fn tax_exemption_decoder() -> Decoder(TaxExemption) {
  use limit_brl <- decode.field("limit_brl", decode.string)
  use sales_total_brl <- decode.field("sales_total_brl", decode.string)
  use applied <- decode.optional_field("applied", False, decode.bool)
  decode.success(TaxExemption(limit_brl:, sales_total_brl:, applied:))
}

fn tax_line_decoder() -> Decoder(TaxLine) {
  use line <- decode.field("line", decode.string)
  use sales_total_brl <- decode.field("sales_total_brl", decode.string)
  use result_brl <- decode.field("result_brl", decode.string)
  use exempt <- decode.optional_field("exempt", False, decode.bool)
  decode.success(TaxLine(line:, sales_total_brl:, result_brl:, exempt:))
}

fn tax_crypto_reporting_decoder() -> Decoder(TaxCryptoReporting) {
  use operations_total_brl <- decode.field(
    "operations_total_brl",
    decode.string,
  )
  use limit_brl <- decode.field("limit_brl", decode.string)
  use exceeded <- decode.optional_field("exceeded", False, decode.bool)
  use note <- string_field_or("note", "")
  decode.success(TaxCryptoReporting(
    operations_total_brl:,
    limit_brl:,
    exceeded:,
    note:,
  ))
}

pub fn tax_category_assessment_decoder() -> Decoder(TaxCategoryAssessment) {
  use category <- decode.field("category", decode.string)
  use sales_total_brl <- decode.field("sales_total_brl", decode.string)
  use result_brl <- decode.field("result_brl", decode.string)
  use exempt_gain_brl <- decode.field("exempt_gain_brl", decode.string)
  use loss_before_brl <- decode.field("loss_before_brl", decode.string)
  use loss_used_brl <- decode.field("loss_used_brl", decode.string)
  use loss_after_brl <- decode.field("loss_after_brl", decode.string)
  use tax_base_brl <- decode.field("tax_base_brl", decode.string)
  use rate_pct <- decode.field("rate_pct", decode.string)
  use tax_brl <- decode.field("tax_brl", decode.string)
  use lines <- list_field_or_empty("lines", tax_line_decoder())
  use exemption <- opt_field("exemption", tax_exemption_decoder())
  use reporting <- opt_field("reporting", tax_crypto_reporting_decoder())
  use needs_review, review_reasons <- tax_review_fields()
  decode.success(TaxCategoryAssessment(
    category:,
    sales_total_brl:,
    result_brl:,
    exempt_gain_brl:,
    loss_before_brl:,
    loss_used_brl:,
    loss_after_brl:,
    tax_base_brl:,
    rate_pct:,
    tax_brl:,
    lines:,
    exemption:,
    reporting:,
    needs_review:,
    review_reasons:,
  ))
}

fn tax_irrf_decoder() -> Decoder(TaxIrrf) {
  use recorded_brl <- decode.field("recorded_brl", decode.string)
  use expected_brl <- decode.field("expected_brl", decode.string)
  use balance_before_brl <- string_field_or("balance_before_brl", "0")
  use used_brl <- string_field_or("used_brl", "0")
  use balance_after_brl <- string_field_or("balance_after_brl", "0")
  decode.success(TaxIrrf(
    recorded_brl:,
    expected_brl:,
    balance_before_brl:,
    used_brl:,
    balance_after_brl:,
  ))
}

pub fn tax_operation_decoder() -> Decoder(TaxOperation) {
  use entry_id <- decode.field("entry_id", decode.int)
  use date <- decode.field("date", decode.string)
  use account_id <- decode.field("account_id", decode.int)
  use asset_id <- decode.field("asset_id", decode.int)
  use asset <- decode.field("asset", decode.string)
  use asset_kind <- string_field_or("asset_kind", "")
  use category <- decode.field("category", decode.string)
  use line <- opt_field("line", decode.string)
  use day_trade <- decode.optional_field("day_trade", False, decode.bool)
  use quantity <- decode.field("quantity", decode.string)
  use sale_brl <- decode.field("sale_brl", decode.string)
  use fees_brl <- string_field_or("fees_brl", "0")
  use cost_brl <- decode.field("cost_brl", decode.string)
  use result_brl <- decode.field("result_brl", decode.string)
  decode.success(TaxOperation(
    entry_id:,
    date:,
    account_id:,
    asset_id:,
    asset:,
    asset_kind:,
    category:,
    line:,
    day_trade:,
    quantity:,
    sale_brl:,
    fees_brl:,
    cost_brl:,
    result_brl:,
  ))
}

fn tax_operations_decoder() -> Decoder(TaxOperations) {
  use items <- list_field_or_empty("items", tax_operation_decoder())
  use count <- decode.optional_field("count", 0, decode.int)
  use truncated <- decode.optional_field("truncated", False, decode.bool)
  decode.success(TaxOperations(count:, items:, truncated:))
}

fn darf_payment_decoder() -> Decoder(DarfPayment) {
  use id <- decode.field("id", decode.int)
  use paid_on <- decode.field("paid_on", decode.string)
  use revenue_code <- string_field_or("revenue_code", "")
  use amount_brl <- decode.field("amount_brl", decode.string)
  decode.success(DarfPayment(id:, paid_on:, revenue_code:, amount_brl:))
}

pub fn darf_decoder() -> Decoder(Darf) {
  use period <- decode.field("period", decode.string)
  use tax <- decode.field("tax", decode.string)
  use revenue_code <- decode.field("revenue_code", decode.string)
  use label <- string_field_or("label", "")
  use amount_brl <- decode.field("amount_brl", decode.string)
  use carried_in_brl <- string_field_or("carried_in_brl", "0")
  use total_brl <- decode.field("total_brl", decode.string)
  use paid_brl <- string_field_or("paid_brl", "0")
  use balance_brl <- decode.field("balance_brl", decode.string)
  use due_date <- decode.field("due_date", decode.string)
  use status <- decode.field("status", decode.string)
  use overdue <- decode.optional_field("overdue", False, decode.bool)
  use payments <- list_field_or_empty("payments", darf_payment_decoder())
  decode.success(Darf(
    period:,
    tax:,
    revenue_code:,
    label:,
    amount_brl:,
    carried_in_brl:,
    total_brl:,
    paid_brl:,
    balance_brl:,
    due_date:,
    status:,
    overdue:,
    payments:,
  ))
}

pub fn tax_month_response_decoder() -> Decoder(TaxMonthResponse) {
  use month <- decode.field("month", decode.string)
  use closed <- decode.optional_field("closed", False, decode.bool)
  use rule_set <- decode.field("rule_set", tax_rule_set_ref_decoder())
  use categories <- list_field_or_empty(
    "categories",
    tax_category_assessment_decoder(),
  )
  use irrf <- decode.field("irrf", tax_irrf_decoder())
  use exchange_tax_brl <- string_field_or("exchange_tax_brl", "0")
  use exchange_tax_due_brl <- string_field_or("exchange_tax_due_brl", "0")
  use crypto_tax_due_brl <- string_field_or("crypto_tax_due_brl", "0")
  use darfs <- list_field_or_empty("darfs", darf_decoder())
  use operations <- decode.optional_field(
    "operations",
    TaxOperations(count: 0, items: [], truncated: False),
    tax_operations_decoder(),
  )
  use needs_review, review_reasons <- tax_review_fields()
  use disclaimer <- string_field_or("disclaimer", "")
  decode.success(TaxMonthResponse(
    month:,
    closed:,
    rule_set:,
    categories:,
    irrf:,
    exchange_tax_brl:,
    exchange_tax_due_brl:,
    crypto_tax_due_brl:,
    darfs:,
    operations:,
    needs_review:,
    review_reasons:,
    disclaimer:,
  ))
}

pub fn tax_darf_list_response_decoder() -> Decoder(TaxDarfListResponse) {
  use as_of <- decode.field("as_of", decode.string)
  use items <- list_field_or_empty("items", darf_decoder())
  use totals <- decode.optional_field(
    "totals",
    TaxDarfTotals(due_brl: "0", paid_brl: "0"),
    {
      use due_brl <- string_field_or("due_brl", "0")
      use paid_brl <- string_field_or("paid_brl", "0")
      decode.success(TaxDarfTotals(due_brl:, paid_brl:))
    },
  )
  use disclaimer <- string_field_or("disclaimer", "")
  decode.success(TaxDarfListResponse(as_of:, items:, totals:, disclaimer:))
}

fn tax_asset_item_decoder() -> Decoder(TaxAssetItem) {
  use account_id <- decode.field("account_id", decode.int)
  use account <- string_field_or("account", "")
  use institution <- string_field_or("institution", "")
  use asset_id <- decode.field("asset_id", decode.int)
  use asset <- decode.field("asset", decode.string)
  use asset_name <- string_field_or("asset_name", "")
  use asset_kind <- string_field_or("asset_kind", "")
  use jurisdiction <- string_field_or("jurisdiction", "")
  use group <- string_field_or("group", "")
  use code <- string_field_or("code", "")
  use code_status <- string_field_or("code_status", "")
  use note <- opt_field("note", decode.string)
  use quantity_start <- decode.field("quantity_start", decode.string)
  use cost_start_brl <- decode.field("cost_start_brl", decode.string)
  use quantity_end <- decode.field("quantity_end", decode.string)
  use cost_end_brl <- decode.field("cost_end_brl", decode.string)
  use needs_review, review_reasons <- tax_review_fields()
  decode.success(TaxAssetItem(
    account_id:,
    account:,
    institution:,
    asset_id:,
    asset:,
    asset_name:,
    asset_kind:,
    jurisdiction:,
    group:,
    code:,
    code_status:,
    note:,
    quantity_start:,
    cost_start_brl:,
    quantity_end:,
    cost_end_brl:,
    needs_review:,
    review_reasons:,
  ))
}

fn tax_income_item_decoder() -> Decoder(TaxIncomeItem) {
  use line <- decode.field("line", decode.string)
  use label <- string_field_or("label", "")
  use asset_id <- opt_field("asset_id", decode.int)
  use asset <- opt_field("asset", decode.string)
  use amount_brl <- decode.field("amount_brl", decode.string)
  use gross_brl <- string_field_or("gross_brl", "0")
  use withheld_brl <- string_field_or("withheld_brl", "0")
  use needs_review <- decode.optional_field("needs_review", False, decode.bool)
  use note <- opt_field("note", decode.string)
  decode.success(TaxIncomeItem(
    line:,
    label:,
    asset_id:,
    asset:,
    amount_brl:,
    gross_brl:,
    withheld_brl:,
    needs_review:,
    note:,
  ))
}

fn tax_income_block_decoder() -> Decoder(TaxIncomeBlock) {
  use total_brl <- string_field_or("total_brl", "0")
  use items <- list_field_or_empty("items", tax_income_item_decoder())
  decode.success(TaxIncomeBlock(total_brl:, items:))
}

fn tax_income_block_field(
  name: String,
  next: fn(TaxIncomeBlock) -> Decoder(b),
) -> Decoder(b) {
  decode.optional_field(
    name,
    TaxIncomeBlock(total_brl: "0", items: []),
    tax_income_block_decoder(),
    next,
  )
}

fn tax_variable_income_category_decoder() -> Decoder(TaxVariableIncomeCategory) {
  use category <- decode.field("category", decode.string)
  use result_brl <- decode.field("result_brl", decode.string)
  use exempt_gain_brl <- string_field_or("exempt_gain_brl", "0")
  use loss_used_brl <- string_field_or("loss_used_brl", "0")
  use tax_base_brl <- string_field_or("tax_base_brl", "0")
  use tax_brl <- decode.field("tax_brl", decode.string)
  decode.success(TaxVariableIncomeCategory(
    category:,
    result_brl:,
    exempt_gain_brl:,
    loss_used_brl:,
    tax_base_brl:,
    tax_brl:,
  ))
}

fn tax_variable_income_row_decoder() -> Decoder(TaxVariableIncomeRow) {
  use month <- decode.field("month", decode.string)
  use categories <- list_field_or_empty(
    "categories",
    tax_variable_income_category_decoder(),
  )
  use irrf_recorded_brl <- string_field_or("irrf_recorded_brl", "0")
  use irrf_used_brl <- string_field_or("irrf_used_brl", "0")
  use tax_due_brl <- decode.field("tax_due_brl", decode.string)
  use paid_brl <- string_field_or("paid_brl", "0")
  use needs_review <- decode.optional_field("needs_review", False, decode.bool)
  decode.success(TaxVariableIncomeRow(
    month:,
    categories:,
    irrf_recorded_brl:,
    irrf_used_brl:,
    tax_due_brl:,
    paid_brl:,
    needs_review:,
  ))
}

fn tax_crypto_month_row_decoder() -> Decoder(TaxCryptoMonthRow) {
  use month <- decode.field("month", decode.string)
  use sales_total_brl <- decode.field("sales_total_brl", decode.string)
  use result_brl <- decode.field("result_brl", decode.string)
  use exempt_gain_brl <- string_field_or("exempt_gain_brl", "0")
  use tax_base_brl <- string_field_or("tax_base_brl", "0")
  use tax_brl <- decode.field("tax_brl", decode.string)
  use paid_brl <- string_field_or("paid_brl", "0")
  use needs_review <- decode.optional_field("needs_review", False, decode.bool)
  decode.success(TaxCryptoMonthRow(
    month:,
    sales_total_brl:,
    result_brl:,
    exempt_gain_brl:,
    tax_base_brl:,
    tax_brl:,
    paid_brl:,
    needs_review:,
  ))
}

fn tax_foreign_credit_decoder() -> Decoder(TaxForeignCredit) {
  use entry_id <- decode.field("entry_id", decode.int)
  use date <- decode.field("date", decode.string)
  use asset <- opt_field("asset", decode.string)
  use gross_brl <- decode.field("gross_brl", decode.string)
  use withheld_brl <- decode.field("withheld_brl", decode.string)
  use limit_brl <- decode.field("limit_brl", decode.string)
  use credit_brl <- decode.field("credit_brl", decode.string)
  use fx_buy_rate_missing <- decode.optional_field(
    "fx_buy_rate_missing",
    False,
    decode.bool,
  )
  decode.success(TaxForeignCredit(
    entry_id:,
    date:,
    asset:,
    gross_brl:,
    withheld_brl:,
    limit_brl:,
    credit_brl:,
    fx_buy_rate_missing:,
  ))
}

fn tax_foreign_year_decoder() -> Decoder(TaxForeignYear) {
  use year <- decode.field("year", decode.int)
  use sales_total_brl <- string_field_or("sales_total_brl", "0")
  use income_brl <- decode.field("income_brl", decode.string)
  use gains_brl <- decode.field("gains_brl", decode.string)
  use losses_brl <- decode.field("losses_brl", decode.string)
  use result_brl <- decode.field("result_brl", decode.string)
  use loss_before_brl <- string_field_or("loss_before_brl", "0")
  use loss_used_brl <- string_field_or("loss_used_brl", "0")
  use loss_after_brl <- string_field_or("loss_after_brl", "0")
  use tax_base_brl <- decode.field("tax_base_brl", decode.string)
  use rate_pct <- decode.field("rate_pct", decode.string)
  use tax_before_credit_brl <- string_field_or("tax_before_credit_brl", "0")
  use foreign_tax_paid_brl <- string_field_or("foreign_tax_paid_brl", "0")
  use foreign_tax_credit_brl <- string_field_or("foreign_tax_credit_brl", "0")
  use tax_brl <- decode.field("tax_brl", decode.string)
  use credits <- list_field_or_empty("credits", tax_foreign_credit_decoder())
  use needs_review, review_reasons <- tax_review_fields()
  decode.success(TaxForeignYear(
    year:,
    sales_total_brl:,
    income_brl:,
    gains_brl:,
    losses_brl:,
    result_brl:,
    loss_before_brl:,
    loss_used_brl:,
    loss_after_brl:,
    tax_base_brl:,
    rate_pct:,
    tax_before_credit_brl:,
    foreign_tax_paid_brl:,
    foreign_tax_credit_brl:,
    tax_brl:,
    credits:,
    needs_review:,
    review_reasons:,
  ))
}

fn tax_loss_balance_decoder() -> Decoder(TaxLossBalance) {
  use category <- decode.field("category", decode.string)
  use loss_brl <- decode.field("loss_brl", decode.string)
  decode.success(TaxLossBalance(category:, loss_brl:))
}

fn tax_withholding_check_decoder() -> Decoder(TaxWithholdingCheck) {
  use kind <- decode.field("kind", decode.string)
  use entry_ids <- list_field_or_empty("entry_ids", decode.int)
  use asset <- opt_field("asset", decode.string)
  use period <- string_field_or("period", "")
  use expected_brl <- decode.field("expected_brl", decode.string)
  use recorded_brl <- decode.field("recorded_brl", decode.string)
  use difference_brl <- decode.field("difference_brl", decode.string)
  use message <- string_field_or("message", "")
  decode.success(TaxWithholdingCheck(
    kind:,
    entry_ids:,
    asset:,
    period:,
    expected_brl:,
    recorded_brl:,
    difference_brl:,
    message:,
  ))
}

fn tax_come_cotas_item_decoder() -> Decoder(TaxComeCotasItem) {
  use entry_id <- decode.field("entry_id", decode.int)
  use date <- decode.field("date", decode.string)
  use account_id <- decode.field("account_id", decode.int)
  use asset_id <- decode.field("asset_id", decode.int)
  use asset <- decode.field("asset", decode.string)
  use quantity <- decode.field("quantity", decode.string)
  decode.success(TaxComeCotasItem(
    entry_id:,
    date:,
    account_id:,
    asset_id:,
    asset:,
    quantity:,
  ))
}

fn tax_balance_account_decoder() -> Decoder(TaxBalanceAccount) {
  use account_id <- decode.field("account_id", decode.int)
  use account <- string_field_or("account", "")
  use value_start_brl <- opt_field("value_start_brl", decode.string)
  use value_end_brl <- opt_field("value_end_brl", decode.string)
  use net_deposits_brl <- string_field_or("net_deposits_brl", "0")
  use declared_result_brl <- opt_field("declared_result_brl", decode.string)
  use needs_review <- decode.optional_field("needs_review", False, decode.bool)
  use note <- string_field_or("note", "")
  decode.success(TaxBalanceAccount(
    account_id:,
    account:,
    value_start_brl:,
    value_end_brl:,
    net_deposits_brl:,
    declared_result_brl:,
    needs_review:,
    note:,
  ))
}

fn tax_minimum_components_decoder() -> Decoder(TaxMinimumComponents) {
  use dividends_brl <- string_field_or("dividends_brl", "0")
  use jcp_brl <- string_field_or("jcp_brl", "0")
  use exchange_net_result_brl <- string_field_or("exchange_net_result_brl", "0")
  use foreign_result_brl <- string_field_or("foreign_result_brl", "0")
  use dividend_tax_withheld_brl <- string_field_or(
    "dividend_tax_withheld_brl",
    "0",
  )
  use note <- string_field_or("note", "")
  decode.success(TaxMinimumComponents(
    dividends_brl:,
    jcp_brl:,
    exchange_net_result_brl:,
    foreign_result_brl:,
    dividend_tax_withheld_brl:,
    note:,
  ))
}

pub fn tax_year_response_decoder() -> Decoder(TaxYearResponse) {
  use year <- decode.field("year", decode.int)
  use closed <- decode.optional_field("closed", False, decode.bool)
  use rule_set_id <- string_field_or("rule_set_id", "")
  use assets <- list_field_or_empty("assets", tax_asset_item_decoder())
  use exempt_income <- tax_income_block_field("exempt_income")
  use exclusive_income <- tax_income_block_field("exclusive_income")
  use review_income <- tax_income_block_field("review_income")
  use variable_income <- list_field_or_empty(
    "variable_income",
    tax_variable_income_row_decoder(),
  )
  use crypto <- list_field_or_empty("crypto", tax_crypto_month_row_decoder())
  use foreign <- opt_field("foreign", tax_foreign_year_decoder())
  use loss_balances <- list_field_or_empty(
    "loss_balances",
    tax_loss_balance_decoder(),
  )
  use irrf_unused_brl <- string_field_or("irrf_unused_brl", "0")
  use withholding_checks <- list_field_or_empty(
    "withholding_checks",
    tax_withholding_check_decoder(),
  )
  use come_cotas <- list_field_or_empty(
    "come_cotas",
    tax_come_cotas_item_decoder(),
  )
  use balance_accounts <- list_field_or_empty(
    "balance_accounts",
    tax_balance_account_decoder(),
  )
  use minimum_tax_components <- opt_field(
    "minimum_tax_components",
    tax_minimum_components_decoder(),
  )
  use needs_review, review_reasons <- tax_review_fields()
  use disclaimer <- string_field_or("disclaimer", "")
  decode.success(TaxYearResponse(
    year:,
    closed:,
    rule_set_id:,
    assets:,
    exempt_income:,
    exclusive_income:,
    review_income:,
    variable_income:,
    crypto:,
    foreign:,
    loss_balances:,
    irrf_unused_brl:,
    withholding_checks:,
    come_cotas:,
    balance_accounts:,
    minimum_tax_components:,
    needs_review:,
    review_reasons:,
    disclaimer:,
  ))
}

// ---------------------------------------------------------------------------
// Phase 8: connections (`wallet_balance_get`, `connection_list`)
// ---------------------------------------------------------------------------

/// Quantity read on one network (`ethereum`, `bitcoin`…, `coinbase`, or
/// `pluggy` for the institution read through the Open Finance), with the block
/// or slot of the reading when the provider gives it.
pub type WalletNetworkBalance {
  WalletNetworkBalance(
    network: String,
    quantity: String,
    block_ref: Option(String),
  )
}

/// Reconciliation of one asset of a connected account. `chain_quantity` and
/// `difference` (on the network minus in the ledger) are absent when there is
/// no conclusion (`unreadable`). `status` is `match`, `mismatch`,
/// `not_in_ledger`, `not_on_chain`, `unreadable` or `not_tracked`.
pub type WalletAssetBalance {
  WalletAssetBalance(
    asset_id: Int,
    symbol: Option(String),
    name: String,
    chain_quantity: Option(String),
    ledger_quantity: String,
    difference: Option(String),
    status: String,
    networks: List(WalletNetworkBalance),
    unreadable_networks: List(String),
  )
}

/// A network where an asset was not read. `reason` is `not_configured`,
/// `unavailable`, `rate_limited`, `out_of_range`, `malformed` or
/// `budget_exhausted`; `message` explains it in Portuguese.
pub type WalletUnreadable {
  WalletUnreadable(
    asset_id: Int,
    symbol: Option(String),
    network: String,
    reason: String,
    message: String,
  )
}

/// Reconciliation of one connected account. `source` is the routine that owns
/// the reading (`wallet_sync`, `coinbase_sync` or, Fase 9, `pluggy_sync`);
/// `read_at` is null, with a `suggestion`, when nothing was read yet. A
/// `pluggy_sync` account is never read on demand: `refresh` returns the stored
/// reading.
pub type WalletAccountBalance {
  WalletAccountBalance(
    account_id: Int,
    account_name: String,
    source: String,
    read_at: Option(String),
    assets: List(WalletAssetBalance),
    unreadable: List(WalletUnreadable),
    suggestion: Option(String),
  )
}

/// `wallet_balance_get`. `refreshed` is true for a reading taken now and not
/// stored (`refresh = true`).
pub type WalletBalanceGetResponse {
  WalletBalanceGetResponse(
    refreshed: Bool,
    accounts: List(WalletAccountBalance),
  )
}

/// A network of the wallet and the provider that reads it (`alchemy`,
/// `mempool_space`, `rpc`); no provider when none is configured.
pub type ConnectionNetwork {
  ConnectionNetwork(network: String, provider: Option(String))
}

/// Permissions of the Coinbase key confirmed at the last check.
pub type ConnectionPermissions {
  ConnectionPermissions(
    can_view: Bool,
    can_trade: Bool,
    can_transfer: Bool,
    checked_at: String,
  )
}

/// Last run of the connection's routine. `summary` keeps the scalar counts, as
/// text pairs, like `routine_run`.
pub type ConnectionLastRun {
  ConnectionLastRun(
    started_at: String,
    finished_at: Option(String),
    status: String,
    summary: List(#(String, String)),
  )
}

/// Unresolved `wallet_mismatch`, `batch_review` and (Fase 9)
/// `connection_attention` alerts, as counted by the platform. A payload from
/// before Fase 9 has no `connection_attention`: it decodes as 0.
pub type ConnectionOpenAlerts {
  ConnectionOpenAlerts(
    wallet_mismatch: Int,
    batch_review: Int,
    connection_attention: Int,
  )
}

/// State of the Meu Pluggy item of one linked account at the last
/// `pluggy_sync` run (Fase 9). Never the item id. `item_status` and
/// `execution_status` are Pluggy codes (`UPDATED`, `LOGIN_ERROR`…);
/// `last_updated_at` is a UTC instant and `consent_expires_at` a São Paulo
/// date. `outcome` is what the routine did: `read`, `partial`, `waiting`,
/// `attention`, `error`, `error_transient` or `budget_exhausted`.
pub type PluggyItemView {
  PluggyItemView(
    item_status: Option(String),
    execution_status: Option(String),
    error_code: Option(String),
    last_updated_at: Option(String),
    consent_expires_at: Option(String),
    outcome: String,
    checked_at: String,
    unresolved_investments: List(UnresolvedInvestment),
  )
}

/// An active investment of the item that no asset of the catalog resolves
/// (Fase 9, section 2.12), as the institution describes it: never a quantity
/// nor a value. `kind` is the asset kind code; `maturity_date` a date
/// (`AAAA-MM-DD`). The person links it to an asset through the AI, with
/// `pluggy_investment_link`.
pub type UnresolvedInvestment {
  UnresolvedInvestment(
    investment_id: String,
    name: Option(String),
    kind: String,
    code: Option(String),
    isin: Option(String),
    maturity_date: Option(String),
    issuer: Option(String),
  )
}

/// The Meu Pluggy credential (Fase 9): when it was registered and its age in
/// days, both as the platform sent them; the last payment check
/// (`payments_not_allowed`, `no_check` or `payments_allowed`); and, for a
/// linked account, its item. Never a secret nor an item id.
pub type PluggyConnectionView {
  PluggyConnectionView(
    secret_registered_on: Option(String),
    secret_age_days: Option(Int),
    payment_check: Option(String),
    payment_checked_at: Option(String),
    item: Option(PluggyItemView),
  )
}

/// One connection: `kind` is `wallet`, `coinbase` or (Fase 9) `pluggy`.
/// `configured` says only whether what is needed to read exists, never a
/// secret. `account_id` is null for a key or credential kept with no linked
/// account; `pluggy` is present only on the Open Finance connections.
pub type ConnectionItem {
  ConnectionItem(
    kind: String,
    account_id: Option(Int),
    account_name: Option(String),
    configured: Bool,
    networks: List(ConnectionNetwork),
    permissions: Option(ConnectionPermissions),
    auto_commit: Option(Bool),
    pluggy: Option(PluggyConnectionView),
    last_run: Option(ConnectionLastRun),
    open_alerts: ConnectionOpenAlerts,
  )
}

/// `connection_list`.
pub type ConnectionListResponse {
  ConnectionListResponse(connections: List(ConnectionItem))
}

pub fn wallet_network_balance_decoder() -> Decoder(WalletNetworkBalance) {
  use network <- decode.field("network", decode.string)
  use quantity <- decode.field("quantity", decode.string)
  use block_ref <- opt_field("block_ref", decode.string)
  decode.success(WalletNetworkBalance(network:, quantity:, block_ref:))
}

pub fn wallet_asset_balance_decoder() -> Decoder(WalletAssetBalance) {
  use asset_id <- decode.field("asset_id", decode.int)
  use symbol <- opt_field("symbol", decode.string)
  use name <- decode.field("name", decode.string)
  use chain_quantity <- opt_field("chain_quantity", decode.string)
  use ledger_quantity <- decode.field("ledger_quantity", decode.string)
  use difference <- opt_field("difference", decode.string)
  use status <- decode.field("status", decode.string)
  use networks <- list_field_or_empty(
    "networks",
    wallet_network_balance_decoder(),
  )
  use unreadable_networks <- list_field_or_empty(
    "unreadable_networks",
    decode.string,
  )
  decode.success(WalletAssetBalance(
    asset_id:,
    symbol:,
    name:,
    chain_quantity:,
    ledger_quantity:,
    difference:,
    status:,
    networks:,
    unreadable_networks:,
  ))
}

pub fn wallet_unreadable_decoder() -> Decoder(WalletUnreadable) {
  use asset_id <- decode.field("asset_id", decode.int)
  use symbol <- opt_field("symbol", decode.string)
  use network <- decode.field("network", decode.string)
  use reason <- decode.field("reason", decode.string)
  use message <- string_field_or("message", "")
  decode.success(WalletUnreadable(
    asset_id:,
    symbol:,
    network:,
    reason:,
    message:,
  ))
}

pub fn wallet_account_balance_decoder() -> Decoder(WalletAccountBalance) {
  use account_id <- decode.field("account_id", decode.int)
  use account_name <- decode.field("account_name", decode.string)
  use source <- decode.field("source", decode.string)
  use read_at <- opt_field("read_at", decode.string)
  use assets <- list_field_or_empty("assets", wallet_asset_balance_decoder())
  use unreadable <- list_field_or_empty(
    "unreadable",
    wallet_unreadable_decoder(),
  )
  use suggestion <- opt_field("suggestion", decode.string)
  decode.success(WalletAccountBalance(
    account_id:,
    account_name:,
    source:,
    read_at:,
    assets:,
    unreadable:,
    suggestion:,
  ))
}

pub fn wallet_balance_get_response_decoder() -> Decoder(
  WalletBalanceGetResponse,
) {
  use refreshed <- decode.field("refreshed", decode.bool)
  use accounts <- decode.field(
    "accounts",
    decode.list(wallet_account_balance_decoder()),
  )
  decode.success(WalletBalanceGetResponse(refreshed:, accounts:))
}

fn connection_network_decoder() -> Decoder(ConnectionNetwork) {
  use network <- decode.field("network", decode.string)
  use provider <- opt_field("provider", decode.string)
  decode.success(ConnectionNetwork(network:, provider:))
}

fn connection_permissions_decoder() -> Decoder(ConnectionPermissions) {
  use can_view <- decode.field("can_view", decode.bool)
  use can_trade <- decode.field("can_trade", decode.bool)
  use can_transfer <- decode.field("can_transfer", decode.bool)
  use checked_at <- decode.field("checked_at", decode.string)
  decode.success(ConnectionPermissions(
    can_view:,
    can_trade:,
    can_transfer:,
    checked_at:,
  ))
}

fn connection_last_run_decoder() -> Decoder(ConnectionLastRun) {
  use started_at <- decode.field("started_at", decode.string)
  use finished_at <- opt_field("finished_at", decode.string)
  use status <- decode.field("status", decode.string)
  use summary <- decode.optional_field("summary", [], summary_pairs_decoder())
  decode.success(ConnectionLastRun(started_at:, finished_at:, status:, summary:))
}

fn connection_open_alerts_decoder() -> Decoder(ConnectionOpenAlerts) {
  use wallet_mismatch <- decode.optional_field("wallet_mismatch", 0, decode.int)
  use batch_review <- decode.optional_field("batch_review", 0, decode.int)
  use connection_attention <- decode.optional_field(
    "connection_attention",
    0,
    decode.int,
  )
  decode.success(ConnectionOpenAlerts(
    wallet_mismatch:,
    batch_review:,
    connection_attention:,
  ))
}

pub fn pluggy_item_view_decoder() -> Decoder(PluggyItemView) {
  use item_status <- opt_field("item_status", decode.string)
  use execution_status <- opt_field("execution_status", decode.string)
  use error_code <- opt_field("error_code", decode.string)
  use last_updated_at <- opt_field("last_updated_at", decode.string)
  use consent_expires_at <- opt_field("consent_expires_at", decode.string)
  use outcome <- decode.field("outcome", decode.string)
  use checked_at <- decode.field("checked_at", decode.string)
  use unresolved_investments <- decode.optional_field(
    "unresolved_investments",
    [],
    decode.list(unresolved_investment_decoder()),
  )
  decode.success(PluggyItemView(
    item_status:,
    execution_status:,
    error_code:,
    last_updated_at:,
    consent_expires_at:,
    outcome:,
    checked_at:,
    unresolved_investments:,
  ))
}

pub fn unresolved_investment_decoder() -> Decoder(UnresolvedInvestment) {
  use investment_id <- decode.field("investment_id", decode.string)
  use name <- opt_field("name", decode.string)
  use kind <- decode.field("kind", decode.string)
  use code <- opt_field("code", decode.string)
  use isin <- opt_field("isin", decode.string)
  use maturity_date <- opt_field("maturity_date", decode.string)
  use issuer <- opt_field("issuer", decode.string)
  decode.success(UnresolvedInvestment(
    investment_id:,
    name:,
    kind:,
    code:,
    isin:,
    maturity_date:,
    issuer:,
  ))
}

pub fn pluggy_connection_view_decoder() -> Decoder(PluggyConnectionView) {
  use secret_registered_on <- opt_field("secret_registered_on", decode.string)
  use secret_age_days <- opt_field("secret_age_days", decode.int)
  use payment_check <- opt_field("payment_check", decode.string)
  use payment_checked_at <- opt_field("payment_checked_at", decode.string)
  use item <- opt_field("item", pluggy_item_view_decoder())
  decode.success(PluggyConnectionView(
    secret_registered_on:,
    secret_age_days:,
    payment_check:,
    payment_checked_at:,
    item:,
  ))
}

pub fn connection_item_decoder() -> Decoder(ConnectionItem) {
  use kind <- decode.field("kind", decode.string)
  use account_id <- opt_field("account_id", decode.int)
  use account_name <- opt_field("account_name", decode.string)
  use configured <- decode.field("configured", decode.bool)
  use networks <- list_field_or_empty("networks", connection_network_decoder())
  use permissions <- opt_field("permissions", connection_permissions_decoder())
  use auto_commit <- opt_field("auto_commit", decode.bool)
  use pluggy <- opt_field("pluggy", pluggy_connection_view_decoder())
  use last_run <- opt_field("last_run", connection_last_run_decoder())
  use open_alerts <- decode.optional_field(
    "open_alerts",
    ConnectionOpenAlerts(
      wallet_mismatch: 0,
      batch_review: 0,
      connection_attention: 0,
    ),
    connection_open_alerts_decoder(),
  )
  decode.success(ConnectionItem(
    kind:,
    account_id:,
    account_name:,
    configured:,
    networks:,
    permissions:,
    auto_commit:,
    pluggy:,
    last_run:,
    open_alerts:,
  ))
}

pub fn connection_list_response_decoder() -> Decoder(ConnectionListResponse) {
  use connections <- decode.field(
    "connections",
    decode.list(connection_item_decoder()),
  )
  decode.success(ConnectionListResponse(connections:))
}
