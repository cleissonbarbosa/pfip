//// Client-side routing and URL query parameter encoding/decoding for Phases 1–7 screens.
////
//// Filters live in the URL so every screen state is reproducible and linkable
//// (`docs/interface/dashboard.md`, `docs/arquitetura/frontend.md`).

import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/result
import gleam/string
import gleam/uri

pub const default_overview_period = "12m"

const overview_periods = ["3m", "6m", "12m", "ytd", "all"]

pub const default_group_by = "class"

pub const default_account_tab = "positions"

pub const default_reports_tab = "reports"

pub const default_performance_period = "12m"

/// Tabs of the Alertas screen: `open` (abertos e vistos) and `history`.
pub const default_alerts_tab = "open"

/// Exposure dimensions of the Risco screen (`exposure_get`).
pub const exposure_dimensions = [
  "class",
  "asset_kind",
  "currency",
  "country",
  "institution",
  "issuer",
  "indexer",
  "liquidity",
]

pub const default_exposure_dimension = "class"

/// `total` (patrimônio total) or `investable` (carteira investível).
pub const default_exposure_scope = "total"

/// Standard `performance_get` periods offered by the Rentabilidade screen.
pub const performance_periods = [
  "month",
  "ytd",
  "12m",
  "24m",
  "36m",
  "inception",
]

/// All Phases 1–7 application routes and their URL-persisted filters.
pub type Route {
  Overview(period: String, group_by: String, selected_account: Option(Int))
  Positions(
    group_by: String,
    account_id: Option(Int),
    kind: Option(String),
    only_investable: Bool,
  )
  AssetDetail(asset_id: Int, account_id: Option(Int), return_to: Option(String))
  Accounts(selected_account: Option(Int))
  AccountDetail(account_id: Int, tab: String)
  Entries(
    account_id: Option(Int),
    asset_id: Option(Int),
    entry_type: Option(String),
    include_voided: Bool,
  )
  Imports(status: Option(String))
  ImportBatchDetail(batch_id: Int)
  Allocation
  Performance(period: String)
  Income
  Cashflow(month: Option(String))
  Reports(tab: String, kind: Option(String), selected_id: Option(Int))
  Alerts(tab: String, severity: Option(String), kind: Option(String))
  Risk(dimension: String, scope: String)
  Goals
  /// Impostos: the month `AAAA-MM` and the calendar year of the annual blocks.
  /// Without a month the screen opens on the platform's current month; without
  /// a year it follows the month.
  Tax(month: Option(String), year: Option(Int))
  Audit(
    actor: Option(String),
    capability: Option(String),
    selected_id: Option(Int),
  )
  System
  Login
  NotFound(path: String)
}

/// Parses a `uri.Uri` delivered by `modem` into a typed `Route`.
pub fn from_uri(u: uri.Uri) -> Route {
  let params =
    u.query
    |> option.map(uri.parse_query)
    |> option.map(result.unwrap(_, []))
    |> option.unwrap([])

  case uri.path_segments(u.path) {
    [] ->
      Overview(
        period: {
          let period = get_string_or(params, "period", default_overview_period)
          case list.contains(overview_periods, period) {
            True -> period
            False -> default_overview_period
          }
        },
        group_by: get_string_or(params, "group_by", default_group_by),
        selected_account: get_int_any(params, ["account", "selected_account"]),
      )

    ["positions"] ->
      Positions(
        group_by: get_string_or(params, "group_by", default_group_by),
        account_id: get_int(params, "account_id"),
        kind: get_non_empty(params, "kind"),
        only_investable: get_bool(params, "only_investable"),
      )

    ["assets", id_str] ->
      case int.parse(id_str) {
        Ok(asset_id) ->
          AssetDetail(
            asset_id: asset_id,
            account_id: get_int(params, "account_id"),
            return_to: get_non_empty(params, "return_to")
              |> option.then(positions_href),
          )
        Error(Nil) -> NotFound(u.path)
      }

    ["accounts"] ->
      Accounts(
        selected_account: get_int_any(params, [
          "account",
          "selected_account",
        ]),
      )

    ["accounts", id_str] ->
      case int.parse(id_str) {
        Ok(account_id) ->
          AccountDetail(
            account_id: account_id,
            tab: get_string_or(params, "tab", default_account_tab),
          )
        Error(Nil) -> NotFound(u.path)
      }

    ["entries"] ->
      Entries(
        account_id: get_int(params, "account_id"),
        asset_id: get_int(params, "asset_id"),
        entry_type: get_non_empty_any(params, ["type", "entry_type"]),
        include_voided: get_bool(params, "include_voided"),
      )

    ["imports"] -> Imports(status: get_non_empty(params, "status"))

    ["imports", id_str] ->
      case int.parse(id_str) {
        Ok(batch_id) -> ImportBatchDetail(batch_id: batch_id)
        Error(Nil) -> NotFound(u.path)
      }

    ["allocation"] -> Allocation

    ["performance"] ->
      Performance(period: {
        let period = get_string_or(params, "period", default_performance_period)
        case list.contains(performance_periods, period) {
          True -> period
          False -> default_performance_period
        }
      })

    ["income"] -> Income

    ["cashflow"] -> Cashflow(month: get_non_empty(params, "month"))

    ["reports"] ->
      Reports(
        tab: get_string_or(params, "tab", default_reports_tab),
        kind: get_non_empty(params, "kind"),
        selected_id: get_int_any(params, ["selected", "selected_id"]),
      )

    ["alerts"] ->
      Alerts(
        tab: case get_string_or(params, "tab", default_alerts_tab) {
          "history" -> "history"
          _ -> default_alerts_tab
        },
        severity: get_non_empty(params, "severity"),
        kind: get_non_empty(params, "kind"),
      )

    ["risk"] ->
      Risk(
        dimension: {
          let dimension =
            get_string_or(params, "dimension", default_exposure_dimension)
          case list.contains(exposure_dimensions, dimension) {
            True -> dimension
            False -> default_exposure_dimension
          }
        },
        scope: case get_string_or(params, "scope", default_exposure_scope) {
          "investable" -> "investable"
          _ -> default_exposure_scope
        },
      )

    ["goals"] -> Goals
    ["tax"] ->
      Tax(
        month: get_non_empty(params, "month") |> option.then(year_month),
        year: get_non_empty(params, "year") |> option.then(calendar_year),
      )

    ["audit"] ->
      Audit(
        actor: get_non_empty(params, "actor"),
        capability: get_non_empty(params, "capability"),
        selected_id: get_int(params, "selected_id"),
      )

    ["system"] -> System

    ["login"] -> Login

    _ -> NotFound(u.path)
  }
}

/// Converts a `Route` back into a canonical relative href string.
/// Round-trips losslessly with `from_uri`.
pub fn to_href(route: Route) -> String {
  case route {
    Overview(period, group_by, selected_account) -> {
      let query =
        []
        |> add_string_if_non_default("period", period, default_overview_period)
        |> add_string_if_non_default("group_by", group_by, default_group_by)
        |> add_opt_int("account", selected_account)
      build_href("/", query)
    }

    Positions(group_by, account_id, kind, only_investable) -> {
      let query =
        []
        |> add_string_if_non_default("group_by", group_by, default_group_by)
        |> add_opt_int("account_id", account_id)
        |> add_opt_string("kind", kind)
        |> add_bool_if_true("only_investable", only_investable)
      build_href("/positions", query)
    }

    AssetDetail(asset_id, account_id, return_to) -> {
      let query =
        []
        |> add_opt_int("account_id", account_id)
        |> add_opt_string("return_to", return_to |> option.then(positions_href))
      build_href("/assets/" <> int.to_string(asset_id), query)
    }

    Accounts(selected_account) -> {
      let query = [] |> add_opt_int("account", selected_account)
      build_href("/accounts", query)
    }

    AccountDetail(account_id, tab) -> {
      let query =
        []
        |> add_string_if_non_default("tab", tab, default_account_tab)
      build_href("/accounts/" <> int.to_string(account_id), query)
    }

    Entries(account_id, asset_id, entry_type, include_voided) -> {
      let query =
        []
        |> add_opt_int("account_id", account_id)
        |> add_opt_int("asset_id", asset_id)
        |> add_opt_string("type", entry_type)
        |> add_bool_if_true("include_voided", include_voided)
      build_href("/entries", query)
    }

    Imports(status) -> {
      let query = [] |> add_opt_string("status", status)
      build_href("/imports", query)
    }

    ImportBatchDetail(batch_id) -> "/imports/" <> int.to_string(batch_id)

    Allocation -> "/allocation"

    Performance(period) -> {
      let query =
        []
        |> add_string_if_non_default(
          "period",
          period,
          default_performance_period,
        )
      build_href("/performance", query)
    }

    Income -> "/income"

    Cashflow(month) -> {
      let query = [] |> add_opt_string("month", month)
      build_href("/cashflow", query)
    }

    Reports(tab, kind, selected_id) -> {
      let query =
        []
        |> add_string_if_non_default("tab", tab, default_reports_tab)
        |> add_opt_string("kind", kind)
        |> add_opt_int("selected", selected_id)
      build_href("/reports", query)
    }

    Alerts(tab, severity, kind) -> {
      let query =
        []
        |> add_string_if_non_default("tab", tab, default_alerts_tab)
        |> add_opt_string("severity", severity)
        |> add_opt_string("kind", kind)
      build_href("/alerts", query)
    }

    Risk(dimension, scope) -> {
      let query =
        []
        |> add_string_if_non_default(
          "dimension",
          dimension,
          default_exposure_dimension,
        )
        |> add_string_if_non_default("scope", scope, default_exposure_scope)
      build_href("/risk", query)
    }

    Goals -> "/goals"
    Tax(month, year) -> {
      let query =
        []
        |> add_opt_string("month", month |> option.then(year_month))
        |> add_opt_int(
          "year",
          year |> option.then(fn(y) { calendar_year(int.to_string(y)) }),
        )
      build_href("/tax", query)
    }

    Audit(actor, capability, selected_id) -> {
      let query =
        []
        |> add_opt_string("actor", actor)
        |> add_opt_string("capability", capability)
        |> add_opt_int("selected_id", selected_id)
      build_href("/audit", query)
    }

    System -> "/system"

    Login -> "/login"

    NotFound(path) ->
      case string.starts_with(path, "/") {
        True -> path
        False -> "/" <> path
      }
  }
}

fn positions_href(href: String) -> Option(String) {
  case uri.parse(href) {
    Ok(uri.Uri(scheme: None, host: None, path: "/positions", ..)) -> Some(href)
    _ -> None
  }
}

/// A month `AAAA-MM` (months `01` to `12`), or `None`.
fn year_month(value: String) -> Option(String) {
  case string.split(value, "-") {
    [year, month] ->
      case calendar_year(year), list.contains(months, month) {
        Some(_), True -> Some(value)
        _, _ -> None
      }
    _ -> None
  }
}

const months = [
  "01", "02", "03", "04", "05", "06", "07", "08", "09", "10", "11", "12",
]

/// A four-digit calendar year, or `None`.
fn calendar_year(value: String) -> Option(Int) {
  let digits = string.to_graphemes(value)
  case
    list.length(digits) == 4
    && list.all(digits, fn(d) { string.contains("0123456789", d) })
  {
    True ->
      case int.parse(value) {
        Ok(year) if year >= 1000 -> Some(year)
        _ -> None
      }
    False -> None
  }
}

fn build_href(path: String, reversed_query: List(#(String, String))) -> String {
  case reversed_query {
    [] -> path
    _ -> path <> "?" <> uri.query_to_string(list.reverse(reversed_query))
  }
}

fn add_string_if_non_default(
  acc: List(#(String, String)),
  key: String,
  value: String,
  default: String,
) -> List(#(String, String)) {
  case value == "" || value == default {
    True -> acc
    False -> [#(key, value), ..acc]
  }
}

fn add_opt_string(
  acc: List(#(String, String)),
  key: String,
  value: Option(String),
) -> List(#(String, String)) {
  case value {
    Some(v) if v != "" -> [#(key, v), ..acc]
    _ -> acc
  }
}

fn add_opt_int(
  acc: List(#(String, String)),
  key: String,
  value: Option(Int),
) -> List(#(String, String)) {
  case value {
    Some(n) -> [#(key, int.to_string(n)), ..acc]
    None -> acc
  }
}

fn add_bool_if_true(
  acc: List(#(String, String)),
  key: String,
  value: Bool,
) -> List(#(String, String)) {
  case value {
    True -> [#(key, "true"), ..acc]
    False -> acc
  }
}

fn get_non_empty(
  params: List(#(String, String)),
  key: String,
) -> Option(String) {
  case list.key_find(params, key) {
    Ok(v) if v != "" -> Some(v)
    _ -> None
  }
}

fn get_non_empty_any(
  params: List(#(String, String)),
  keys: List(String),
) -> Option(String) {
  case keys {
    [] -> None
    [key, ..rest] ->
      case get_non_empty(params, key) {
        Some(v) -> Some(v)
        None -> get_non_empty_any(params, rest)
      }
  }
}

fn get_string_or(
  params: List(#(String, String)),
  key: String,
  default: String,
) -> String {
  params
  |> get_non_empty(key)
  |> option.unwrap(default)
}

fn get_int(params: List(#(String, String)), key: String) -> Option(Int) {
  case list.key_find(params, key) {
    Ok(v) ->
      case int.parse(v) {
        Ok(n) -> Some(n)
        Error(Nil) -> None
      }
    Error(Nil) -> None
  }
}

fn get_int_any(
  params: List(#(String, String)),
  keys: List(String),
) -> Option(Int) {
  case keys {
    [] -> None
    [key, ..rest] ->
      case get_int(params, key) {
        Some(n) -> Some(n)
        None -> get_int_any(params, rest)
      }
  }
}

fn get_bool(params: List(#(String, String)), key: String) -> Bool {
  case list.key_find(params, key) {
    Ok(v) ->
      case string.lowercase(v) {
        "true" | "1" -> True
        _ -> False
      }
    Error(Nil) -> False
  }
}
