//// HTTP API client for PFIP Phases 1–8 using `rsvp` 2.0.0.
////
//// Every capability call uses `POST /api/v1/call/{capability}` with:
//// - `Content-Type: application/json`
//// - Mandatory CSRF header `X-PFIP-Requested-With: pfip-web`
////
//// HTTP 401 responses are surfaced as an explicit `ApiError(code: "unauthorized", status: 401, ...)`
//// so `pfip_web` transitions cleanly to the `/login` ("Sessão encerrada") screen.

import api/types
import gleam/dynamic/decode.{type Decoder}
import gleam/http
import gleam/http/request
import gleam/http/response.{type Response}
import gleam/int
import gleam/json.{type Json}
import gleam/option.{type Option, None, Some}
import gleam/result
import gleam/uri
import lustre/effect.{type Effect}
import remote.{type ApiError, ApiError}
import rsvp
import ui/browser

pub const csrf_header_name = "x-pfip-requested-with"

pub const csrf_header_value = "pfip-web"

/// Returns True when an `ApiError` represents an expired or missing session (HTTP 401).
pub fn is_unauthorized(err: ApiError) -> Bool {
  err.status == 401 || err.code == "unauthorized"
}

/// Calls a PFIP capability at `POST /api/v1/call/{capability}` with the required
/// CSRF header and decodes the JSON response (or structured `ApiErrorEnvelope`).
pub fn call_capability(
  capability: String,
  body: Json,
  decoder: Decoder(a),
  on_result: fn(Result(a, ApiError)) -> msg,
) -> Effect(msg) {
  let url = "/api/v1/call/" <> capability
  send_json_post(url, body, decoder, on_result)
}

pub fn get_database_file(
  on_result: fn(Result(types.DatabaseFile, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "schema_get",
    json.object([#("database_file_only", json.bool(True))]),
    types.database_file_decoder(),
    on_result,
  )
}

/// Fetches the active dashboard session from `GET /api/v1/session`.
pub fn get_session(
  on_result: fn(Result(types.SessionInfo, ApiError)) -> msg,
) -> Effect(msg) {
  send_json_get("/api/v1/session", types.session_info_decoder(), on_result)
}

/// Ends the current dashboard session via `POST /logout` (with CSRF header).
pub fn logout(on_result: fn(Result(Nil, ApiError)) -> msg) -> Effect(msg) {
  let url = "/logout"
  case resolve_url(url) {
    Error(err) -> dispatch_error(err, on_result)
    Ok(resolved) ->
      case request.from_uri(resolved) {
        Error(Nil) ->
          dispatch_error(
            ApiError(
              code: "bad_url",
              message: "Endereço inválido para encerrar a sessão.",
              status: 0,
            ),
            on_result,
          )
        Ok(req) ->
          req
          |> request.set_method(http.Post)
          |> request.set_header(csrf_header_name, csrf_header_value)
          |> request.set_body("")
          |> rsvp.send(
            rsvp.expect_any_response(fn(res) {
              case res {
                Ok(resp) if resp.status >= 200 && resp.status < 400 ->
                  on_result(Ok(Nil))
                Ok(resp) -> on_result(Error(parse_http_error(resp)))
                Error(err) -> on_result(Error(map_rsvp_error(err)))
              }
            }),
          )
      }
  }
}

// ---------------------------------------------------------------------------
// Typed Phase 1 capability callers
// ---------------------------------------------------------------------------

pub fn get_overview(
  on_result: fn(Result(types.OverviewResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "overview_get",
    json.object([]),
    types.overview_response_decoder(),
    on_result,
  )
}

pub fn get_networth(
  group_by: String,
  scope: String,
  on_result: fn(Result(types.NetWorthResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let body =
    json.object([
      #("group_by", json.string(group_by)),
      #("scope", json.string(scope)),
    ])
  call_capability(
    "networth_get",
    body,
    types.networth_response_decoder(),
    on_result,
  )
}

pub fn get_networth_history(
  period: String,
  granularity: String,
  on_result: fn(Result(types.NetWorthHistoryResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "networth_history",
    json.object([
      #("period", json.string(period)),
      #("granularity", json.string(granularity)),
    ]),
    types.networth_history_response_decoder(),
    on_result,
  )
}

pub fn list_positions(
  account_id: Option(Int),
  asset_id: Option(Int),
  kind: Option(String),
  limit: Option(Int),
  on_result: fn(Result(types.PositionListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  request_positions(
    account_id,
    asset_id,
    kind,
    limit,
    "total",
    False,
    on_result,
  )
}

pub fn list_scoped_positions(
  account_id: Option(Int),
  kind: Option(String),
  scope: String,
  on_result: fn(Result(types.PositionListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  request_positions(account_id, None, kind, Some(200), scope, False, on_result)
}

pub fn list_top_positions(
  on_result: fn(Result(types.PositionListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  request_positions(None, None, None, Some(10), "total", True, on_result)
}

fn request_positions(
  account_id: Option(Int),
  asset_id: Option(Int),
  kind: Option(String),
  limit: Option(Int),
  scope: String,
  sort_by_value: Bool,
  on_result: fn(Result(types.PositionListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [
      #("scope", json.string(scope)),
      #("sort_by_value", json.bool(sort_by_value)),
    ]
    |> add_opt_int("account_id", account_id)
    |> add_opt_int("asset_id", asset_id)
    |> add_opt_string("kind", kind)
    |> add_opt_int("limit", limit)
  call_capability(
    "position_list",
    json.object(fields),
    types.position_list_response_decoder(),
    on_result,
  )
}

pub fn list_accounts(
  on_result: fn(Result(types.AccountListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "account_list",
    json.object([#("limit", json.int(200))]),
    types.account_list_response_decoder(),
    on_result,
  )
}

pub fn list_institutions(
  on_result: fn(Result(types.InstitutionListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "institution_list",
    json.object([#("limit", json.int(200))]),
    types.institution_list_response_decoder(),
    on_result,
  )
}

pub fn get_asset(
  asset_id: Int,
  on_result: fn(Result(types.AssetDetail, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "asset_get",
    json.object([#("id", json.int(asset_id))]),
    types.asset_detail_decoder(),
    on_result,
  )
}

pub fn get_prices(
  asset_id: Int,
  limit: Option(Int),
  on_result: fn(Result(types.PriceGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [#("asset_id", json.int(asset_id))]
    |> add_opt_int("limit", limit)
  call_capability(
    "price_get",
    json.object(fields),
    types.price_get_response_decoder(),
    on_result,
  )
}

pub fn list_entries(
  account_id: Option(Int),
  asset_id: Option(Int),
  entry_type: Option(String),
  include_voided: Bool,
  limit: Option(Int),
  on_result: fn(Result(types.EntryListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  list_entries_page(
    account_id,
    asset_id,
    entry_type,
    include_voided,
    limit,
    None,
    on_result,
  )
}

/// `entry_list` from a page cursor (`page.next_cursor` of the previous page).
pub fn list_entries_page(
  account_id: Option(Int),
  asset_id: Option(Int),
  entry_type: Option(String),
  include_voided: Bool,
  limit: Option(Int),
  cursor: Option(String),
  on_result: fn(Result(types.EntryListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [#("include_voided", json.bool(include_voided))]
    |> add_opt_int("account_id", account_id)
    |> add_opt_int("asset_id", asset_id)
    |> add_opt_string("type", entry_type)
    |> add_opt_int("limit", limit)
    |> add_opt_string("cursor", cursor)
  call_capability(
    "entry_list",
    json.object(fields),
    types.entry_list_response_decoder(),
    on_result,
  )
}

pub fn list_valuations(
  account_id: Option(Int),
  asset_id: Option(Int),
  include_voided: Bool,
  on_result: fn(Result(types.ValuationListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [#("include_voided", json.bool(include_voided)), #("limit", json.int(100))]
    |> add_opt_int("account_id", account_id)
    |> add_opt_int("asset_id", asset_id)
  call_capability(
    "valuation_list",
    json.object(fields),
    types.valuation_list_response_decoder(),
    on_result,
  )
}

pub fn record_valuation(
  account_id: Int,
  asset_id: Int,
  date: String,
  amount: String,
  currency: String,
  fx_rate: Option(String),
  source: String,
  notes: Option(String),
  on_result: fn(Result(types.ValuationRecordResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [
      #("account_id", json.int(account_id)),
      #("asset_id", json.int(asset_id)),
      #("date", json.string(date)),
      #("amount", json.string(amount)),
      #("currency", json.string(currency)),
      #("source", json.string(source)),
    ]
    |> add_opt_string("fx_rate", fx_rate)
    |> add_opt_string("notes", notes)
  call_capability(
    "valuation_record",
    json.object(fields),
    types.valuation_record_response_decoder(),
    on_result,
  )
}

pub fn list_audit(
  actor: Option(String),
  capability: Option(String),
  limit: Option(Int),
  on_result: fn(Result(types.AuditListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    []
    |> add_opt_string("actor", actor)
    |> add_opt_string("capability", capability)
    |> add_opt_int("limit", limit)
  call_capability(
    "audit_list",
    json.object(fields),
    types.audit_list_response_decoder(),
    on_result,
  )
}

pub fn undo_audit(
  audit_id: Int,
  reason: String,
  on_result: fn(Result(types.AuditUndoResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let body =
    json.object([
      #("audit_id", json.int(audit_id)),
      #("confirm", json.bool(True)),
      #("reason", json.string(reason)),
    ])
  call_capability(
    "audit_undo",
    body,
    types.audit_undo_response_decoder(),
    on_result,
  )
}

pub fn get_data_quality(
  on_result: fn(Result(types.DataQualityResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "data_quality_get",
    json.object([]),
    types.data_quality_response_decoder(),
    on_result,
  )
}

pub fn list_allocation_classes(
  on_result: fn(Result(types.AllocationClassListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "allocation_class_list",
    json.object([]),
    types.allocation_class_list_response_decoder(),
    on_result,
  )
}

// ---------------------------------------------------------------------------
// Typed Phase 2 capability callers (`document_*`, `import_*`, `search_text`)
// ---------------------------------------------------------------------------

pub fn list_documents(
  account_id: Option(Int),
  kind: Option(String),
  limit: Option(Int),
  on_result: fn(Result(types.DocumentListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    []
    |> add_opt_int("account_id", account_id)
    |> add_opt_string("kind", kind)
    |> add_opt_int("limit", limit)
  call_capability(
    "document_list",
    json.object(fields),
    types.document_list_response_decoder(),
    on_result,
  )
}

pub fn list_import_batches(
  status: Option(String),
  document_id: Option(Int),
  account_id: Option(Int),
  limit: Option(Int),
  on_result: fn(Result(types.ImportBatchListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    []
    |> add_opt_string("status", status)
    |> add_opt_int("document_id", document_id)
    |> add_opt_int("account_id", account_id)
    |> add_opt_int("limit", limit)
  call_capability(
    "import_batch_list",
    json.object(fields),
    types.import_batch_list_response_decoder(),
    on_result,
  )
}

pub fn get_import_batch(
  batch_id: Int,
  on_result: fn(Result(types.ImportBatchDetailResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "import_batch_get",
    json.object([#("batch_id", json.int(batch_id))]),
    types.import_batch_detail_response_decoder(),
    on_result,
  )
}

pub fn run_importer(
  document_id: Int,
  importer: Option(String),
  on_result: fn(Result(types.ImportRunResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [#("document_id", json.int(document_id))]
    |> add_opt_string("importer", importer)
  call_capability(
    "import_run",
    json.object(fields),
    types.import_run_response_decoder(),
    on_result,
  )
}

pub fn commit_import_batch(
  batch_id: Int,
  allow_mismatch: Bool,
  reason: Option(String),
  on_result: fn(Result(types.ImportBatchCommitResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [
      #("batch_id", json.int(batch_id)),
      #("allow_mismatch", json.bool(allow_mismatch)),
    ]
    |> add_opt_string("reason", reason)
  call_capability(
    "import_batch_commit",
    json.object(fields),
    types.import_batch_commit_response_decoder(),
    on_result,
  )
}

pub fn discard_import_batch(
  batch_id: Int,
  reason: String,
  on_result: fn(Result(types.ImportBatchDiscardResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let body =
    json.object([
      #("batch_id", json.int(batch_id)),
      #("confirm", json.bool(True)),
      #("reason", json.string(reason)),
    ])
  call_capability(
    "import_batch_discard",
    body,
    types.import_batch_discard_response_decoder(),
    on_result,
  )
}

pub fn search_text(
  query: String,
  scope: Option(String),
  limit: Option(Int),
  on_result: fn(Result(types.SearchTextResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [#("query", json.string(query))]
    |> add_opt_string("scope", scope)
    |> add_opt_int("limit", limit)
  call_capability(
    "search_text",
    json.object(fields),
    types.search_text_response_decoder(),
    on_result,
  )
}

/// Uploads the file chosen in `<input type="file" id={input_id}>` (or dropped on
/// the dropzone) to `POST /api/v1/documents` via `multipart/form-data`.
pub fn upload_document_from_input(
  input_id: String,
  account_id: Option(Int),
  kind: Option(String),
  on_result: fn(Result(types.DocumentUploadResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let account_str = case account_id {
    Some(id) -> int.to_string(id)
    None -> ""
  }
  let kind_str = option.unwrap(kind, "")
  effect.from(fn(dispatch) {
    browser.upload_document_file(
      input_id,
      account_str,
      kind_str,
      fn(status, body) {
        case status {
          0 ->
            dispatch(
              on_result(
                Error(ApiError(
                  code: "network_error",
                  message: "Não foi possível enviar o arquivo ao servidor local do PFIP. Verifique se `pfip serve` está em execução.",
                  status: 0,
                )),
              ),
            )
          _ -> {
            let resp = response.Response(status:, headers: [], body:)
            dispatch(
              on_result(decode_http_response(
                resp,
                types.document_upload_response_decoder(),
              )),
            )
          }
        }
      },
    )
  })
}

// ---------------------------------------------------------------------------
// Typed Phase 3 capability callers (`policy_*`, `allocation_*`, `*_simulate`,
// `cashflow_*`, `decision_*`, `report_*`)
// ---------------------------------------------------------------------------

pub fn get_policy(
  as_of: Option(String),
  on_result: fn(Result(types.PolicyGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields = [] |> add_opt_string("as_of", as_of)
  call_capability(
    "policy_get",
    json.object(fields),
    types.policy_get_response_decoder(),
    on_result,
  )
}

pub fn get_allocation(
  as_of: Option(String),
  on_result: fn(Result(types.AllocationGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields = [] |> add_opt_string("as_of", as_of)
  call_capability(
    "allocation_get",
    json.object(fields),
    types.allocation_get_response_decoder(),
    on_result,
  )
}

pub fn simulate_contribution(
  amount: String,
  exclude_classes: List(String),
  locks: List(#(String, String)),
  as_of: Option(String),
  on_result: fn(Result(types.ContributionSimulateResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [#("amount", json.string(amount))]
    |> fn(acc) {
      case exclude_classes {
        [] -> acc
        items -> [#("exclude_classes", json.array(items, json.string)), ..acc]
      }
    }
    |> fn(acc) {
      case locks {
        [] -> acc
        items -> [
          #(
            "lock",
            json.array(items, fn(pair) {
              json.object([
                #("class_code", json.string(pair.0)),
                #("amount", json.string(pair.1)),
              ])
            }),
          ),
          ..acc
        ]
      }
    }
    |> add_opt_string("as_of", as_of)
  call_capability(
    "contribution_simulate",
    json.object(fields),
    types.contribution_simulate_response_decoder(),
    on_result,
  )
}

pub fn simulate_rebalance(
  mode: String,
  as_of: Option(String),
  on_result: fn(Result(types.RebalanceSimulateResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [#("mode", json.string(mode))]
    |> add_opt_string("as_of", as_of)
  call_capability(
    "rebalance_simulate",
    json.object(fields),
    types.rebalance_simulate_response_decoder(),
    on_result,
  )
}

pub fn record_cashflow(
  month: String,
  income: String,
  expenses: String,
  extraordinary_income: Option(String),
  extraordinary_expenses: Option(String),
  notes: Option(String),
  on_result: fn(Result(types.CashflowRecordResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [
      #("month", json.string(month)),
      #("income", json.string(income)),
      #("expenses", json.string(expenses)),
    ]
    |> add_opt_string("extraordinary_income", extraordinary_income)
    |> add_opt_string("extraordinary_expenses", extraordinary_expenses)
    |> add_opt_string("notes", notes)
  call_capability(
    "cashflow_record",
    json.object(fields),
    types.cashflow_record_response_decoder(),
    on_result,
  )
}

pub fn get_cashflow(
  from: Option(String),
  to: Option(String),
  on_result: fn(Result(types.CashflowGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    []
    |> add_opt_string("from", from)
    |> add_opt_string("to", to)
  call_capability(
    "cashflow_get",
    json.object(fields),
    types.cashflow_get_response_decoder(),
    on_result,
  )
}

/// `performance_get` for the whole portfolio over a standard `period`
/// (`month`, `ytd`, `12m`, `24m`, `36m`, `inception`).
pub fn get_performance(
  period: String,
  on_result: fn(Result(types.PerformanceGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "performance_get",
    json.object([#("period", json.string(period))]),
    types.performance_get_response_decoder(),
    on_result,
  )
}

/// `networth_change_get` between two snapshot dates (`period: "custom"`).
pub fn get_networth_change(
  from: String,
  to: String,
  on_result: fn(Result(types.NetworthChangeResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "networth_change_get",
    json.object([
      #("period", json.string("custom")),
      #("from", json.string(from)),
      #("to", json.string(to)),
      #("as_of", json.string(to)),
    ]),
    types.networth_change_response_decoder(),
    on_result,
  )
}

/// `income_get` over the default window (the 12 months up to today).
pub fn get_income(
  on_result: fn(Result(types.IncomeGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "income_get",
    json.object([]),
    types.income_get_response_decoder(),
    on_result,
  )
}

pub fn list_decisions(
  limit: Option(Int),
  on_result: fn(Result(types.DecisionListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields = [] |> add_opt_int("limit", limit)
  call_capability(
    "decision_list",
    json.object(fields),
    types.decision_list_response_decoder(),
    on_result,
  )
}

pub fn list_reports(
  kind: Option(String),
  period: Option(String),
  limit: Option(Int),
  on_result: fn(Result(types.ReportListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    []
    |> add_opt_string("kind", kind)
    |> add_opt_string("period", period)
    |> add_opt_int("limit", limit)
  call_capability(
    "report_list",
    json.object(fields),
    types.report_list_response_decoder(),
    on_result,
  )
}

pub fn get_report(
  id: Int,
  on_result: fn(Result(types.ReportGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "report_get",
    json.object([#("id", json.int(id))]),
    types.report_get_response_decoder(),
    on_result,
  )
}

// ---------------------------------------------------------------------------
// Internal HTTP transport & error mapping
// ---------------------------------------------------------------------------

fn send_json_get(
  url: String,
  decoder: Decoder(a),
  on_result: fn(Result(a, ApiError)) -> msg,
) -> Effect(msg) {
  case resolve_url(url) {
    Error(err) -> dispatch_error(err, on_result)
    Ok(resolved) ->
      case request.from_uri(resolved) {
        Error(Nil) ->
          dispatch_error(
            ApiError(code: "bad_url", message: "Endereço inválido.", status: 0),
            on_result,
          )
        Ok(req) ->
          req
          |> request.set_method(http.Get)
          |> request.set_header("accept", "application/json")
          |> rsvp.send(json_response_handler(decoder, on_result))
      }
  }
}

fn send_json_post(
  url: String,
  body: Json,
  decoder: Decoder(a),
  on_result: fn(Result(a, ApiError)) -> msg,
) -> Effect(msg) {
  case resolve_url(url) {
    Error(err) -> dispatch_error(err, on_result)
    Ok(resolved) ->
      case request.from_uri(resolved) {
        Error(Nil) ->
          dispatch_error(
            ApiError(code: "bad_url", message: "Endereço inválido.", status: 0),
            on_result,
          )
        Ok(req) ->
          req
          |> request.set_method(http.Post)
          |> request.set_header("content-type", "application/json")
          |> request.set_header("accept", "application/json")
          |> request.set_header(csrf_header_name, csrf_header_value)
          |> request.set_body(json.to_string(body))
          |> rsvp.send(json_response_handler(decoder, on_result))
      }
  }
}

fn json_response_handler(
  decoder: Decoder(a),
  on_result: fn(Result(a, ApiError)) -> msg,
) -> rsvp.Handler(String, msg) {
  rsvp.expect_any_response(fn(res) {
    case res {
      Error(err) -> on_result(Error(map_rsvp_error(err)))
      Ok(resp) -> on_result(decode_http_response(resp, decoder))
    }
  })
}

/// Decodes a raw `Response(String)` into `Result(a, ApiError)`.
/// Exported for unit tests verifying 401 and structured error envelopes.
pub fn decode_http_response(
  resp: Response(String),
  decoder: Decoder(a),
) -> Result(a, ApiError) {
  case resp.status {
    401 -> Error(unauthorized_error(resp.body))
    code if code >= 200 && code < 300 ->
      case json.parse(resp.body, decoder) {
        Ok(value) -> Ok(value)
        Error(_) ->
          Error(ApiError(
            code: "decode_error",
            message: "Não foi possível interpretar a resposta recebida do servidor.",
            status: code,
          ))
      }
    _ -> Error(parse_http_error(resp))
  }
}

fn unauthorized_error(body: String) -> ApiError {
  case json.parse(body, types.api_error_envelope_decoder()) {
    Ok(env) ->
      ApiError(code: "unauthorized", message: env.error.message, status: 401)
    Error(_) ->
      ApiError(
        code: "unauthorized",
        message: "Sessão encerrada ou inválida. Execute `pfip open` para abrir uma nova sessão.",
        status: 401,
      )
  }
}

fn parse_http_error(resp: Response(String)) -> ApiError {
  case resp.status {
    401 -> unauthorized_error(resp.body)
    code ->
      case json.parse(resp.body, types.api_error_envelope_decoder()) {
        Ok(env) -> {
          let full_message = case env.error.hint {
            Some(hint) if hint != "" -> env.error.message <> " " <> hint
            _ -> env.error.message
          }
          ApiError(code: env.error.code, message: full_message, status: code)
        }
        Error(_) ->
          ApiError(
            code: "http_" <> int.to_string(code),
            message: "O servidor retornou erro HTTP "
              <> int.to_string(code)
              <> ".",
            status: code,
          )
      }
  }
}

fn map_rsvp_error(err: rsvp.Error(String)) -> ApiError {
  case err {
    rsvp.HttpError(resp) -> parse_http_error(resp)
    rsvp.UnhandledResponse(resp) -> parse_http_error(resp)
    rsvp.JsonError(_) ->
      ApiError(
        code: "decode_error",
        message: "Não foi possível interpretar a resposta JSON do servidor.",
        status: 0,
      )
    rsvp.BadBody ->
      ApiError(
        code: "bad_body",
        message: "Corpo de resposta inválido recebido do servidor.",
        status: 0,
      )
    rsvp.BadUrl(_) ->
      ApiError(code: "bad_url", message: "Endereço da API inválido.", status: 0)
    rsvp.NetworkError ->
      ApiError(
        code: "network_error",
        message: "Não foi possível conectar ao servidor local do PFIP. Verifique se `pfip serve` está em execução.",
        status: 0,
      )
  }
}

fn resolve_url(url: String) -> Result(uri.Uri, ApiError) {
  let parsed = case url {
    "/" <> _ | "./" <> _ -> rsvp.parse_relative_uri(url)
    _ -> uri.parse(url)
  }
  result.replace_error(
    parsed,
    ApiError(code: "bad_url", message: "Endereço inválido: " <> url, status: 0),
  )
}

fn dispatch_error(
  err: ApiError,
  on_result: fn(Result(a, ApiError)) -> msg,
) -> Effect(msg) {
  effect.from(fn(dispatch) { dispatch(on_result(Error(err))) })
}

// ---------------------------------------------------------------------------
// Phase 6 — Risk, goals and projections
// ---------------------------------------------------------------------------

/// `exposure_get` by `dimension` (`class`, `kind`, `currency`, `country`,
/// `institution`, `issuer`, `indexer`, `liquidity`) over `scope` (`total` or
/// `investable`).
pub fn get_exposure(
  dimension: String,
  scope: String,
  on_result: fn(Result(types.ExposureGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "exposure_get",
    json.object([
      #("dimension", json.string(dimension)),
      #("scope", json.string(scope)),
    ]),
    types.exposure_get_response_decoder(),
    on_result,
  )
}

pub fn get_concentration(
  on_result: fn(Result(types.ConcentrationGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "concentration_get",
    json.object([]),
    types.concentration_get_response_decoder(),
    on_result,
  )
}

pub fn get_liquidity(
  on_result: fn(Result(types.LiquidityGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "liquidity_get",
    json.object([]),
    types.liquidity_get_response_decoder(),
    on_result,
  )
}

/// `stress_test_run` with no arguments: every active stress scenario.
pub fn run_stress_tests(
  on_result: fn(Result(types.StressTestRunResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "stress_test_run",
    json.object([]),
    types.stress_test_run_response_decoder(),
    on_result,
  )
}

pub fn get_risk_history(
  on_result: fn(Result(types.RiskHistoryGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "risk_history_get",
    json.object([]),
    types.risk_history_get_response_decoder(),
    on_result,
  )
}

pub fn list_goals(
  on_result: fn(Result(types.GoalListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "goal_list",
    json.object([]),
    types.goal_list_response_decoder(),
    on_result,
  )
}

/// `projection_run` with yearly points; `simulate` adds the random runs, which
/// need the volatility of every class in the policy.
pub fn run_projection(
  simulate: Bool,
  on_result: fn(Result(types.ProjectionRunResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields = case simulate {
    True -> [#("simulation", json.object([]))]
    False -> []
  }
  call_capability(
    "projection_run",
    json.object(fields),
    types.projection_run_response_decoder(),
    on_result,
  )
}

fn add_opt_string(
  acc: List(#(String, Json)),
  key: String,
  value: Option(String),
) -> List(#(String, Json)) {
  case value {
    Some(v) if v != "" -> [#(key, json.string(v)), ..acc]
    _ -> acc
  }
}

fn add_opt_int(
  acc: List(#(String, Json)),
  key: String,
  value: Option(Int),
) -> List(#(String, Json)) {
  case value {
    Some(n) -> [#(key, json.int(n)), ..acc]
    None -> acc
  }
}

// ---------------------------------------------------------------------------
// Phase 5: alerts and routines
// ---------------------------------------------------------------------------

/// The bell needs the latest updates across severities, plus the full open count.
pub fn recent_alerts(
  on_result: fn(Result(types.AlertListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "alert_list",
    json.object([
      #("status", json.array(["open"], json.string)),
      #("recent_first", json.bool(True)),
      #("limit", json.int(5)),
    ]),
    types.alert_list_response_decoder(),
    on_result,
  )
}

/// `alert_list` for the given statuses (empty: the platform default, `open`
/// and `seen`), optionally by severity and kind.
pub fn list_alerts(
  statuses: List(String),
  severity: Option(String),
  kind: Option(String),
  limit: Option(Int),
  cursor: Option(String),
  on_result: fn(Result(types.AlertListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    []
    |> add_opt_string("severity", severity)
    |> add_opt_string("kind", kind)
    |> add_opt_int("limit", limit)
    |> add_opt_string("cursor", cursor)
  let fields = case statuses {
    [] -> fields
    _ -> [#("status", json.array(statuses, json.string)), ..fields]
  }
  call_capability(
    "alert_list",
    json.object(fields),
    types.alert_list_response_decoder(),
    on_result,
  )
}

/// `alert_ack`: `action` is `seen` or `dismissed`; the reason is optional.
pub fn ack_alert(
  alert_id: Int,
  action: String,
  reason: Option(String),
  on_result: fn(Result(types.AlertAckResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [#("alert_id", json.int(alert_id)), #("action", json.string(action))]
    |> add_opt_string("reason", reason)
  call_capability(
    "alert_ack",
    json.object(fields),
    types.alert_ack_response_decoder(),
    on_result,
  )
}

pub fn list_routines(
  on_result: fn(Result(types.RoutineListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "routine_list",
    json.object([]),
    types.routine_list_response_decoder(),
    on_result,
  )
}

/// `routine_run` (**Executar agora** in Sistema).
pub fn run_routine(
  routine: String,
  on_result: fn(Result(types.RoutineRunResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "routine_run",
    json.object([#("routine", json.string(routine))]),
    types.routine_run_response_decoder(),
    on_result,
  )
}

// ---------------------------------------------------------------------------
// Phase 7: taxes
// ---------------------------------------------------------------------------

/// `tax_month_get` for a month `AAAA-MM`. A month without a tax rule set comes
/// back as the error `rules_unavailable`.
pub fn get_tax_month(
  month: String,
  on_result: fn(Result(types.TaxMonthResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "tax_month_get",
    json.object([#("month", json.string(month))]),
    types.tax_month_response_decoder(),
    on_result,
  )
}

/// `tax_darf_list` for a year; without one, the platform lists the current year
/// and everything still due.
pub fn list_darfs(
  year: Option(Int),
  on_result: fn(Result(types.TaxDarfListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "tax_darf_list",
    json.object([] |> add_opt_int("year", year)),
    types.tax_darf_list_response_decoder(),
    on_result,
  )
}

/// `tax_year_get`: the blocks of the annual return for a calendar year.
pub fn get_tax_year(
  year: Int,
  on_result: fn(Result(types.TaxYearResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "tax_year_get",
    json.object([#("year", json.int(year))]),
    types.tax_year_response_decoder(),
    on_result,
  )
}

// ---------------------------------------------------------------------------
// Phase 8: connections
// ---------------------------------------------------------------------------

/// `wallet_balance_get`. Without an account, every connected account. With
/// `refresh = False`, the last reading stored by `wallet_sync` and
/// `coinbase_sync`; with `refresh = True`, the provider is read now and nothing
/// is stored: the wallet address leaves the machine, so the screen says so
/// before the call.
pub fn get_wallet_balance(
  account_id: Option(Int),
  refresh: Bool,
  on_result: fn(Result(types.WalletBalanceGetResponse, ApiError)) -> msg,
) -> Effect(msg) {
  let fields =
    [#("refresh", json.bool(refresh))]
    |> add_opt_int("account_id", account_id)
  call_capability(
    "wallet_balance_get",
    json.object(fields),
    types.wallet_balance_get_response_decoder(),
    on_result,
  )
}

/// `connection_list`: the read-only connections and how each one stands.
pub fn list_connections(
  on_result: fn(Result(types.ConnectionListResponse, ApiError)) -> msg,
) -> Effect(msg) {
  call_capability(
    "connection_list",
    json.object([]),
    types.connection_list_response_decoder(),
    on_result,
  )
}
