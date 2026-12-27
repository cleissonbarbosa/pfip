import gleam/option.{None, Some}
import gleam/string
import gleam/uri
import route.{
  AccountDetail, Accounts, Alerts, Allocation, AssetDetail, Audit, Cashflow,
  Entries, Goals, ImportBatchDetail, Imports, Income, Login, NotFound, Overview,
  Performance, Positions, Reports, Risk, System, Tax,
}

fn parse_href(href: String) -> route.Route {
  let assert Ok(parsed) = uri.parse(href)
  route.from_uri(parsed)
}

fn assert_round_trip(r: route.Route) -> Nil {
  let href = route.to_href(r)
  let parsed = parse_href(href)
  assert parsed == r
}

pub fn overview_route_test() {
  let default_route =
    Overview(period: "12m", group_by: "class", selected_account: None)
  assert parse_href("/") == default_route
  assert route.to_href(default_route) == "/"
  assert_round_trip(default_route)

  let filtered =
    Overview(period: "3m", group_by: "account", selected_account: Some(7))
  assert_round_trip(filtered)
  assert parse_href("/?period=3m&group_by=account&account=7") == filtered
}

pub fn positions_route_test() {
  let default_route =
    Positions(
      group_by: "class",
      account_id: None,
      kind: None,
      only_investable: False,
    )
  assert parse_href("/positions") == default_route
  assert route.to_href(default_route) == "/positions"
  assert_round_trip(default_route)

  let filtered =
    Positions(
      group_by: "institution",
      account_id: Some(3),
      kind: Some("fii"),
      only_investable: True,
    )
  assert_round_trip(filtered)
  assert parse_href(
      "/positions?group_by=institution&account_id=3&kind=fii&only_investable=true",
    )
    == filtered
}

pub fn asset_detail_route_test() {
  let plain = AssetDetail(asset_id: 42, account_id: None, return_to: None)
  assert parse_href("/assets/42") == plain
  assert route.to_href(plain) == "/assets/42"
  assert_round_trip(plain)

  let scoped = AssetDetail(asset_id: 42, account_id: Some(5), return_to: None)
  assert_round_trip(scoped)
  assert parse_href("/assets/42?account_id=5") == scoped

  let from_positions =
    AssetDetail(
      42,
      Some(5),
      Some("/positions?only_investable=true#position-5-42"),
    )
  assert_round_trip(from_positions)

  assert parse_href(
      "/assets/42?return_to=https%3A%2F%2Fexample.test%2Fpositions",
    )
    == plain
  assert parse_href("/assets/not-a-number") == NotFound("/assets/not-a-number")
}

pub fn accounts_routes_test() {
  let list_default = Accounts(selected_account: None)
  assert parse_href("/accounts") == list_default
  assert route.to_href(list_default) == "/accounts"
  assert_round_trip(list_default)

  let list_selected = Accounts(selected_account: Some(9))
  assert_round_trip(list_selected)

  let detail_default = AccountDetail(account_id: 9, tab: "positions")
  assert parse_href("/accounts/9") == detail_default
  assert route.to_href(detail_default) == "/accounts/9"
  assert_round_trip(detail_default)

  let detail_entries = AccountDetail(account_id: 9, tab: "entries")
  assert_round_trip(detail_entries)
  assert parse_href("/accounts/9?tab=entries") == detail_entries

  assert parse_href("/accounts/abc") == NotFound("/accounts/abc")
}

pub fn entries_route_test() {
  let default_route =
    Entries(
      account_id: None,
      asset_id: None,
      entry_type: None,
      include_voided: False,
    )
  assert parse_href("/entries") == default_route
  assert route.to_href(default_route) == "/entries"
  assert_round_trip(default_route)

  let filtered =
    Entries(
      account_id: Some(2),
      asset_id: Some(15),
      entry_type: Some("buy"),
      include_voided: True,
    )
  assert_round_trip(filtered)
  assert parse_href(
      "/entries?account_id=2&asset_id=15&type=buy&include_voided=true",
    )
    == filtered
}

pub fn audit_route_test() {
  let default_route = Audit(actor: None, capability: None, selected_id: None)
  assert parse_href("/audit") == default_route
  assert route.to_href(default_route) == "/audit"
  assert_round_trip(default_route)

  let filtered =
    Audit(
      actor: Some("claude"),
      capability: Some("entry_create"),
      selected_id: Some(128),
    )
  assert_round_trip(filtered)
  assert parse_href(
      "/audit?actor=claude&capability=entry_create&selected_id=128",
    )
    == filtered
}

pub fn system_login_and_not_found_routes_test() {
  assert parse_href("/system") == System
  assert route.to_href(System) == "/system"
  assert_round_trip(System)

  assert parse_href("/login") == Login
  assert route.to_href(Login) == "/login"
  assert_round_trip(Login)

  assert parse_href("/does/not/exist") == NotFound("/does/not/exist")
  assert route.to_href(NotFound("/does/not/exist")) == "/does/not/exist"
  assert parse_href("/assets/42/extra") == NotFound("/assets/42/extra")
  assert parse_href("/accounts/9/extra") == NotFound("/accounts/9/extra")
}

pub fn query_resilience_and_encoding_test() {
  assert parse_href("")
    == Overview(period: "12m", group_by: "class", selected_account: None)
  assert parse_href("/?account=invalid")
    == Overview(period: "12m", group_by: "class", selected_account: None)
  assert parse_href("/positions?only_investable=1")
    == Positions(
      group_by: "class",
      account_id: None,
      kind: None,
      only_investable: True,
    )
  assert parse_href("/entries?include_voided=1")
    == Entries(
      account_id: None,
      asset_id: None,
      entry_type: None,
      include_voided: True,
    )
  let encoded_audit =
    Audit(
      actor: Some("claude code"),
      capability: Some("valuation_record"),
      selected_id: Some(7),
    )
  assert_round_trip(encoded_audit)
  assert route.to_href(Accounts(selected_account: Some(9)))
    == "/accounts?account=9"
}

pub fn phase2_imports_routes_test() {
  let default_imports = Imports(status: None)
  assert parse_href("/imports") == default_imports
  assert route.to_href(default_imports) == "/imports"
  assert_round_trip(default_imports)

  let filtered_imports = Imports(status: Some("validated"))
  assert parse_href("/imports?status=validated") == filtered_imports
  assert route.to_href(filtered_imports) == "/imports?status=validated"
  assert_round_trip(filtered_imports)

  let detail = ImportBatchDetail(batch_id: 42)
  assert parse_href("/imports/42") == detail
  assert route.to_href(detail) == "/imports/42"
  assert_round_trip(detail)

  assert parse_href("/imports/not-a-number")
    == NotFound("/imports/not-a-number")
  assert parse_href("/imports/42/extra") == NotFound("/imports/42/extra")
}

pub fn phase3_allocation_cashflow_reports_routes_test() {
  assert parse_href("/allocation") == Allocation
  assert route.to_href(Allocation) == "/allocation"
  assert_round_trip(Allocation)
  assert parse_href("/allocation/extra") == NotFound("/allocation/extra")

  let default_cashflow = Cashflow(month: None)
  assert parse_href("/cashflow") == default_cashflow
  assert route.to_href(default_cashflow) == "/cashflow"
  assert_round_trip(default_cashflow)

  let month_cashflow = Cashflow(month: Some("2026-12"))
  assert parse_href("/cashflow?month=2026-12") == month_cashflow
  assert route.to_href(month_cashflow) == "/cashflow?month=2026-12"
  assert_round_trip(month_cashflow)

  let default_reports = Reports(tab: "reports", kind: None, selected_id: None)
  assert parse_href("/reports") == default_reports
  assert route.to_href(default_reports) == "/reports"
  assert_round_trip(default_reports)

  let filtered_reports =
    Reports(tab: "decisions", kind: Some("monthly_close"), selected_id: Some(9))
  assert parse_href("/reports?tab=decisions&kind=monthly_close&selected=9")
    == filtered_reports
  assert route.to_href(filtered_reports)
    == "/reports?tab=decisions&kind=monthly_close&selected=9"
  assert_round_trip(filtered_reports)

  // Also accepts legacy/alternate `selected_id` parameter cleanly
  assert parse_href("/reports?selected_id=14")
    == Reports(tab: "reports", kind: None, selected_id: Some(14))
  assert parse_href("/reports/extra") == NotFound("/reports/extra")
}

pub fn phase4_performance_and_income_routes_test() {
  let default_performance = Performance(period: "12m")
  assert parse_href("/performance") == default_performance
  assert route.to_href(default_performance) == "/performance"
  assert_round_trip(default_performance)

  let ytd = Performance(period: "ytd")
  assert parse_href("/performance?period=ytd") == ytd
  assert route.to_href(ytd) == "/performance?period=ytd"
  assert_round_trip(ytd)

  // Every standard period round-trips; an unknown one falls back to 12m.
  route.performance_periods
  |> list_each(fn(p) { assert_round_trip(Performance(period: p)) })
  assert parse_href("/performance?period=custom") == default_performance
  assert parse_href("/performance/extra") == NotFound("/performance/extra")

  assert parse_href("/income") == Income
  assert route.to_href(Income) == "/income"
  assert_round_trip(Income)
  assert parse_href("/income/extra") == NotFound("/income/extra")
}

pub fn phase5_alerts_route_test() {
  let default_alerts = Alerts(tab: "open", severity: None, kind: None)
  assert parse_href("/alerts") == default_alerts
  assert route.to_href(default_alerts) == "/alerts"
  assert_round_trip(default_alerts)

  let filtered =
    Alerts(tab: "history", severity: Some("urgent"), kind: Some("maturity"))
  assert_round_trip(filtered)
  let href = route.to_href(filtered)
  assert string.contains(href, "tab=history")
  assert string.contains(href, "severity=urgent")
  assert string.contains(href, "kind=maturity")

  // An unknown tab falls back to the open alerts; empty filters are dropped.
  assert parse_href("/alerts?tab=other&severity=&kind=") == default_alerts
  assert parse_href("/alerts/extra") == NotFound("/alerts/extra")
}

fn list_each(items: List(a), f: fn(a) -> Nil) -> Nil {
  case items {
    [] -> Nil
    [x, ..rest] -> {
      f(x)
      list_each(rest, f)
    }
  }
}

pub fn risk_route_test() {
  let default_route = Risk(dimension: "class", scope: "total")
  assert parse_href("/risk") == default_route
  assert route.to_href(default_route) == "/risk"
  assert_round_trip(default_route)

  let filtered = Risk(dimension: "issuer", scope: "investable")
  assert route.to_href(filtered) == "/risk?dimension=issuer&scope=investable"
  assert_round_trip(filtered)

  // Unknown dimension or scope falls back to the defaults.
  assert parse_href("/risk?dimension=planet&scope=everything") == default_route
}

pub fn goals_route_test() {
  assert parse_href("/goals") == Goals
  assert route.to_href(Goals) == "/goals"
  assert_round_trip(Goals)
}

pub fn tax_route_test() {
  let default_route = Tax(month: None, year: None)
  assert parse_href("/tax") == default_route
  assert route.to_href(default_route) == "/tax"
  assert_round_trip(default_route)

  let chosen = Tax(month: Some("2026-11"), year: Some(2026))
  assert route.to_href(chosen) == "/tax?month=2026-11&year=2026"
  assert parse_href("/tax?month=2026-11&year=2026") == chosen
  assert_round_trip(chosen)

  assert_round_trip(Tax(month: Some("2025-03"), year: None))
  assert_round_trip(Tax(month: None, year: Some(2025)))

  // A malformed month or year is dropped, not passed to the platform.
  assert parse_href("/tax?month=2026-13&year=26") == default_route
  assert parse_href("/tax?month=11-2026&year=abcd") == default_route
  assert parse_href("/tax?month=2026-1") == default_route
}
