//// PFIP Web Application, Phases 1–5 (Gleam 1.19.2 + Lustre 5.8.0).
////
//// Full `lustre.application(init, update, view)` mounted on `#app` with:
//// - `modem` client-side navigation preserving URL-based screen filters
//// - Local visual preferences (Theme, Reduced Transparency, Modo discreto)
//// - Live SSE `/api/v1/events` invalidation preserving selection & filters
//// - Clean HTTP 401 -> `/login` ("Sessão encerrada — execute `pfip open`") flow

import api/client
import api/events
import api/types.{
  type AlertListResponse, type DataQualityResponse, type ImportBatchListResponse,
  type SessionInfo,
}
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/result
import gleam/string
import gleam/uri
import gleass
import lustre
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import modem
import page/accounts
import page/alerts
import page/allocation
import page/audit
import page/cashflow
import page/entries
import page/goals
import page/imports
import page/income
import page/login
import page/overview
import page/performance
import page/positions
import page/reports
import page/risk
import page/system
import page/tax
import remote.{type ApiError}
import route.{type Route}
import ui/browser
import ui/controls
import ui/shell

pub type Page {
  OverviewPage(overview.Model)
  PositionsPage(positions.ListModel)
  AssetDetailPage(positions.DetailModel)
  AccountsPage(accounts.ListModel)
  AccountDetailPage(accounts.DetailModel)
  EntriesPage(entries.Model)
  ImportsListPage(imports.ListModel)
  ImportBatchDetailPage(imports.DetailModel)
  AllocationPage(allocation.Model)
  PerformancePage(performance.Model)
  IncomePage(income.Model)
  CashflowPage(cashflow.Model)
  RiskPage(risk.Model)
  GoalsPage(goals.Model)
  TaxPage(tax.Model)
  ReportsPage(reports.Model)
  AlertsPage(alerts.Model)
  AuditPage(audit.Model)
  SystemPage(system.Model)
  LoginPage(reason: Option(String), checking: Bool)
  NotFoundPage(path: String)
}

pub type Model {
  Model(
    current_route: Route,
    page: Page,
    session: Option(SessionInfo),
    global_oldest_data: Option(String),
    global_quality: shell.QualityStatus,
    global_pending_imports_count: Int,
    /// Open counts and recent items come from the same response.
    global_open_alerts: remote.Remote(AlertListResponse),
    theme: shell.ThemePref,
    reduced_transparency: Bool,
    /// The system asks for less transparency or more contrast.
    system_solid_glass: Bool,
    discreet: Bool,
    theme_menu_open: Bool,
    mobile_nav_open: Bool,
    sse_status: shell.SseStatus,
    sse_started: Bool,
  )
}

pub type Msg {
  UrlChanged(uri.Uri)
  GotSession(Result(SessionInfo, ApiError))
  GotGlobalQuality(Result(DataQualityResponse, ApiError))
  GotGlobalImportBatches(Result(ImportBatchListResponse, ApiError))
  GotGlobalAlerts(Result(AlertListResponse, ApiError))
  SseReceived(events.StreamEvent)
  SelectTheme(shell.ThemePref)
  ToggleReducedTransparency
  SystemSolidGlassChanged(Bool)
  SetThemeMenuOpen(Bool)
  ToggleDiscreet
  ToggleMobileNav
  /// Asks the drawer to close: it plays its exit and then reports back.
  CloseMobileNav
  /// The drawer's exit has finished; it leaves the document.
  MobileNavClosed
  RetrySession
  OverviewMsg(overview.Msg)
  PositionsListMsg(positions.ListMsg)
  AssetDetailMsg(positions.DetailMsg)
  AccountsListMsg(accounts.ListMsg)
  AccountDetailMsg(accounts.DetailMsg)
  EntriesMsg(entries.Msg)
  ImportsListMsg(imports.ListMsg)
  ImportBatchDetailMsg(imports.DetailMsg)
  AllocationMsg(allocation.Msg)
  PerformanceMsg(performance.Msg)
  IncomeMsg(income.Msg)
  CashflowMsg(cashflow.Msg)
  RiskMsg(risk.Msg)
  GoalsMsg(goals.Msg)
  TaxMsg(tax.Msg)
  ReportsMsg(reports.Msg)
  AlertsMsg(alerts.Msg)
  AuditMsg(audit.Msg)
  SystemMsg(system.Msg)
}

/// Entrypoint mounting the Lustre application onto `#app` in the browser.
pub fn main() -> Nil {
  gleass.register()
  browser.register_chart_element()
  let initial_route =
    modem.initial_uri()
    |> result.map(route.from_uri)
    |> result.unwrap(default_route())
  let _ = lustre.start(app(), "#app", initial_route)
  Nil
}

/// Constructs the Lustre application (used by `main` and by Lustre simulation tests).
pub fn app() -> lustre.App(Route, Model, Msg) {
  lustre.application(init:, update:, view:)
}

/// Default initial route (`/` — Visão geral).
pub fn default_route() -> Route {
  route.Overview(
    period: route.default_overview_period,
    group_by: route.default_group_by,
    selected_account: None,
  )
}

/// Initializes application state, local preferences, modem listener, session probe,
/// and the initial page's data requests.
pub fn init(initial_route: Route) -> #(Model, Effect(Msg)) {
  let theme = shell.theme_from_string(browser.load_theme())
  let reduced_transparency = browser.load_reduced_transparency()
  let discreet = browser.load_discreet()

  let #(initial_page, page_fx) = init_page_for_route(initial_route)

  let model =
    Model(
      current_route: initial_route,
      page: initial_page,
      session: None,
      global_oldest_data: None,
      global_quality: shell.QualityLoading,
      global_pending_imports_count: 0,
      global_open_alerts: remote.Loading,
      theme: theme,
      reduced_transparency: reduced_transparency,
      system_solid_glass: browser.system_prefers_solid_glass(),
      discreet: discreet,
      theme_menu_open: False,
      mobile_nav_open: False,
      sse_status: shell.Connected,
      sse_started: False,
    )

  let init_effects =
    effect.batch([
      modem.init(UrlChanged),
      apply_document(model),
      browser.watch_system_solid_glass_effect(SystemSolidGlassChanged),
      client.get_session(GotSession),
      case initial_route {
        route.Login -> effect.none()
        _ ->
          effect.batch([
            client.get_data_quality(GotGlobalQuality),
            fetch_global_pending_imports(),
            fetch_global_alerts(),
          ])
      },
      page_fx,
    ])

  #(model, init_effects)
}

/// Main Lustre update loop handling navigation, global preferences, SSE events,
/// 401 session expiration, and page delegation.
pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  let #(next, fx) = handle(model, msg)
  #(next, effect.batch([fx, sync_document(model, next)]))
}

/// The document's theme, glass and discreet state follow the model: applied
/// on `<html>` only when one of them changes.
fn sync_document(previous: Model, next: Model) -> Effect(Msg) {
  case document_state(previous) == document_state(next) {
    True -> effect.none()
    False -> apply_document(next)
  }
}

fn document_state(model: Model) -> #(shell.ThemePref, Bool, Bool) {
  #(model.theme, glass_is_solid(model), model.discreet)
}

fn apply_document(model: Model) -> Effect(Msg) {
  browser.apply_document_effect(
    shell.theme_to_string(model.theme),
    glass_is_solid(model),
    model.discreet,
  )
}

/// Glass gives way to opaque surfaces when the person or the system asks for
/// less transparency, or while an original document is on screen.
pub fn glass_is_solid(model: Model) -> Bool {
  model.reduced_transparency
  || model.system_solid_glass
  || is_opaque_glass_route(model.current_route)
}

/// What every screen needs from the model to draw. Discreet mode also drops
/// the glass from popups, so no drawn frame keeps a hidden value.
pub fn display(model: Model) -> controls.Display {
  controls.Display(
    discreet: model.discreet,
    solid: glass_is_solid(model) || model.discreet,
  )
}

fn handle(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    UrlChanged(u) -> {
      let next_route = route.from_uri(u)
      let #(next_model, navigation) = navigate_to(model, next_route)
      let navigation = case model.mobile_nav_open {
        True ->
          effect.batch([
            navigation,
            browser.focus_after_render_effect("main-content", False),
          ])
        False -> navigation
      }
      case next_model.page, u.fragment {
        PositionsPage(page), Some(id) -> {
          let #(page, focus) = positions.restore_list_focus(page, id)
          #(
            Model(..next_model, page: PositionsPage(page)),
            effect.batch([navigation, effect.map(focus, PositionsListMsg)]),
          )
        }
        _, _ -> #(next_model, navigation)
      }
    }

    GotSession(Ok(session_info)) -> {
      let sse_fx = case model.sse_started {
        True -> effect.none()
        False -> events.subscribe(SseReceived)
      }
      case model.page {
        LoginPage(_, _) -> {
          let target = default_route()
          let #(next_page, page_fx) = init_page_for_route(target)
          #(
            Model(
              ..model,
              current_route: target,
              page: next_page,
              session: Some(session_info),
              sse_started: True,
            ),
            effect.batch([
              sse_fx,
              replace_url(target),
              client.get_data_quality(GotGlobalQuality),
              fetch_global_pending_imports(),
              fetch_global_alerts(),
              page_fx,
            ]),
          )
        }
        _ -> #(
          Model(..model, session: Some(session_info), sse_started: True),
          sse_fx,
        )
      }
    }

    GotSession(Error(err)) ->
      case client.is_unauthorized(err) {
        True -> transition_to_login(model, Some(err.message))
        False ->
          case model.page {
            LoginPage(_, _) -> #(
              Model(..model, page: LoginPage(Some(err.message), False)),
              effect.none(),
            )
            _ -> #(model, effect.none())
          }
      }

    GotGlobalQuality(Ok(dq)) -> #(
      Model(
        ..model,
        global_oldest_data: dq.oldest_data,
        global_quality: shell.QualityKnown(dq.total_issues),
      ),
      effect.none(),
    )

    GotGlobalQuality(Error(err)) ->
      case client.is_unauthorized(err), model.global_quality {
        True, _ -> transition_to_login(model, Some(err.message))
        // A failed refresh keeps the last known status.
        False, shell.QualityLoading -> #(
          Model(..model, global_quality: shell.QualityUnavailable),
          effect.none(),
        )
        False, _ -> #(model, effect.none())
      }

    GotGlobalImportBatches(Ok(resp)) -> #(
      Model(
        ..model,
        global_pending_imports_count: count_open_import_batches(resp.items),
      ),
      effect.none(),
    )

    GotGlobalImportBatches(Error(err)) ->
      case client.is_unauthorized(err) {
        True -> transition_to_login(model, Some(err.message))
        False -> #(model, effect.none())
      }

    GotGlobalAlerts(Ok(resp)) -> #(
      Model(..model, global_open_alerts: remote.Loaded(resp)),
      effect.none(),
    )

    GotGlobalAlerts(Error(err)) ->
      case client.is_unauthorized(err) {
        True -> transition_to_login(model, Some(err.message))
        False -> #(
          Model(..model, global_open_alerts: remote.Failed(err)),
          effect.none(),
        )
      }

    SseReceived(events.StatusChanged(next_status)) -> {
      let reconnected =
        next_status == shell.Connected && model.sse_status != shell.Connected
      let updated = Model(..model, sse_status: next_status)
      case reconnected {
        True -> {
          let #(reloaded, fx) = reload_active_page(updated)
          #(reloaded, effect.batch([fx, fetch_global_alerts()]))
        }
        False -> #(updated, effect.none())
      }
    }

    SseReceived(events.Changed(ev)) -> handle_sse_change(model, ev)

    SelectTheme(pref) -> #(
      Model(..model, theme: pref, theme_menu_open: False),
      browser.save_prefs_effect(
        shell.theme_to_string(pref),
        model.reduced_transparency,
        model.discreet,
      ),
    )

    ToggleReducedTransparency -> {
      let next = !model.reduced_transparency
      #(
        Model(..model, reduced_transparency: next),
        browser.save_prefs_effect(
          shell.theme_to_string(model.theme),
          next,
          model.discreet,
        ),
      )
    }

    SystemSolidGlassChanged(solid) -> #(
      Model(..model, system_solid_glass: solid),
      effect.none(),
    )

    SetThemeMenuOpen(open) -> #(
      Model(..model, theme_menu_open: open),
      effect.none(),
    )

    ToggleDiscreet -> {
      let next = !model.discreet
      #(
        Model(..model, discreet: next),
        browser.save_prefs_effect(
          shell.theme_to_string(model.theme),
          model.reduced_transparency,
          next,
        ),
      )
    }

    ToggleMobileNav -> #(
      Model(..model, mobile_nav_open: True, theme_menu_open: False),
      browser.open_navigation_effect(CloseMobileNav),
    )

    CloseMobileNav ->
      case model.mobile_nav_open {
        True -> #(model, browser.close_navigation_effect(MobileNavClosed))
        False -> #(model, effect.none())
      }

    MobileNavClosed ->
      case model.mobile_nav_open {
        True -> #(
          Model(..model, mobile_nav_open: False),
          browser.focus_after_render_effect("pfip-menu-toggle", False),
        )
        False -> #(model, effect.none())
      }

    RetrySession -> #(
      Model(
        ..model,
        page: LoginPage(
          reason: Some(
            "Verificando se uma nova sessão foi aberta via `pfip open`…",
          ),
          checking: True,
        ),
      ),
      client.get_session(GotSession),
    )

    OverviewMsg(sub_msg) ->
      case check_overview_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            OverviewPage(sub_model) -> {
              let #(next_sub, fx) = overview.update(sub_model, sub_msg)
              let next_route =
                route.Overview(
                  period: next_sub.period,
                  group_by: next_sub.group_by,
                  selected_account: next_sub.selected_account,
                )
              let url_fx = case sub_msg {
                overview.ChangePeriod(_) | overview.SelectAccount(_) ->
                  replace_url(next_route)
                _ -> effect.none()
              }
              let next_oldest = case overview.global_oldest_data(next_sub) {
                Some(d) -> Some(d)
                None -> model.global_oldest_data
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: OverviewPage(next_sub),
                  global_oldest_data: next_oldest,
                ),
                effect.batch([effect.map(fx, OverviewMsg), url_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    PositionsListMsg(sub_msg) ->
      case check_positions_list_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            PositionsPage(sub_model) -> {
              let #(next_sub, fx) = positions.update_list(sub_model, sub_msg)
              let next_route = positions.current_list_route(next_sub)
              let url_fx = case sub_msg {
                positions.SetGroupBy(_)
                | positions.SetAccountFilter(_)
                | positions.SetKindFilter(_)
                | positions.ToggleOnlyInvestable
                | positions.ClearFilters -> replace_url(next_route)
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: PositionsPage(next_sub),
                ),
                effect.batch([effect.map(fx, PositionsListMsg), url_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    AssetDetailMsg(sub_msg) ->
      case check_asset_detail_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            AssetDetailPage(sub_model) -> {
              let #(next_sub, fx) = positions.update_detail(sub_model, sub_msg)
              let quality_fx = case sub_msg {
                positions.GotValuationRecorded(Ok(_)) ->
                  client.get_data_quality(GotGlobalQuality)
                _ -> effect.none()
              }
              #(
                Model(..model, page: AssetDetailPage(next_sub)),
                effect.batch([effect.map(fx, AssetDetailMsg), quality_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    AccountsListMsg(sub_msg) ->
      case check_accounts_list_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            AccountsPage(sub_model) -> {
              let #(next_sub, fx) = accounts.update_list(sub_model, sub_msg)
              #(
                Model(..model, page: AccountsPage(next_sub)),
                effect.map(fx, AccountsListMsg),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    AccountDetailMsg(sub_msg) ->
      case check_account_detail_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            AccountDetailPage(sub_model) -> {
              let #(next_sub, fx) = accounts.update_detail(sub_model, sub_msg)
              let next_route = accounts.current_detail_route(next_sub)
              let url_fx = case sub_msg {
                accounts.SelectTab(_) -> replace_url(next_route)
                _ -> effect.none()
              }
              let quality_fx = case sub_msg {
                accounts.GotBalanceRecorded(Ok(_)) ->
                  client.get_data_quality(GotGlobalQuality)
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: AccountDetailPage(next_sub),
                ),
                effect.batch([
                  effect.map(fx, AccountDetailMsg),
                  url_fx,
                  quality_fx,
                ]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    EntriesMsg(sub_msg) ->
      case check_entries_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            EntriesPage(sub_model) -> {
              let #(next_sub, fx) = entries.update(sub_model, sub_msg)
              let next_route = entries.current_route(next_sub)
              let url_fx = case sub_msg {
                entries.SetAccountFilter(_)
                | entries.SetAssetFilter(_)
                | entries.SetTypeFilter(_)
                | entries.ToggleIncludeVoided
                | entries.ClearFilters -> replace_url(next_route)
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: EntriesPage(next_sub),
                ),
                effect.batch([effect.map(fx, EntriesMsg), url_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    ImportsListMsg(sub_msg) ->
      case check_imports_list_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            ImportsListPage(sub_model) -> {
              let #(next_sub, fx) = imports.update_list(sub_model, sub_msg)
              let next_pending = case sub_msg {
                imports.GotBatches(Ok(resp)) if next_sub.status_filter == None ->
                  count_open_import_batches(resp.items)
                _ -> model.global_pending_imports_count
              }
              let global_fx = case sub_msg {
                imports.GotImportRun(Ok(_)) -> fetch_global_pending_imports()
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  page: ImportsListPage(next_sub),
                  global_pending_imports_count: next_pending,
                ),
                effect.batch([effect.map(fx, ImportsListMsg), global_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    ImportBatchDetailMsg(sub_msg) ->
      case check_import_detail_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            ImportBatchDetailPage(sub_model) -> {
              let #(next_sub, fx) = imports.update_detail(sub_model, sub_msg)
              let global_fx = case sub_msg {
                imports.GotCommitResult(Ok(_))
                | imports.GotDiscardResult(Ok(_)) ->
                  effect.batch([
                    client.get_data_quality(GotGlobalQuality),
                    fetch_global_pending_imports(),
                  ])
                _ -> effect.none()
              }
              #(
                Model(..model, page: ImportBatchDetailPage(next_sub)),
                effect.batch([effect.map(fx, ImportBatchDetailMsg), global_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    AllocationMsg(sub_msg) ->
      case check_allocation_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            AllocationPage(sub_model) -> {
              let #(next_sub, fx) = allocation.update(sub_model, sub_msg)
              #(
                Model(..model, page: AllocationPage(next_sub)),
                effect.map(fx, AllocationMsg),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    PerformanceMsg(sub_msg) ->
      case check_performance_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            PerformancePage(sub_model) -> {
              let #(next_sub, fx) = performance.update(sub_model, sub_msg)
              let next_route = performance.current_route(next_sub)
              let url_fx = case sub_msg {
                performance.ChangePeriod(_) -> replace_url(next_route)
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: PerformancePage(next_sub),
                ),
                effect.batch([effect.map(fx, PerformanceMsg), url_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    IncomeMsg(sub_msg) ->
      case check_income_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            IncomePage(sub_model) -> {
              let #(next_sub, fx) = income.update(sub_model, sub_msg)
              #(
                Model(..model, page: IncomePage(next_sub)),
                effect.map(fx, IncomeMsg),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    RiskMsg(sub_msg) ->
      case check_risk_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            RiskPage(sub_model) -> {
              let #(next_sub, fx) = risk.update(sub_model, sub_msg)
              let next_route = risk.current_route(next_sub)
              let url_fx = case sub_msg {
                risk.ChangeDimension(_) | risk.ChangeScope(_) ->
                  replace_url(next_route)
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: RiskPage(next_sub),
                ),
                effect.batch([effect.map(fx, RiskMsg), url_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    TaxMsg(sub_msg) ->
      case check_tax_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            TaxPage(sub_model) -> {
              let #(next_sub, fx) = tax.update(sub_model, sub_msg)
              let next_route = tax.current_route(next_sub)
              // The month on screen is kept in the URL, including the default
              // one the platform's date brings when the URL had none.
              let url_fx = case next_route == model.current_route {
                True -> effect.none()
                False -> replace_url(next_route)
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: TaxPage(next_sub),
                ),
                effect.batch([effect.map(fx, TaxMsg), url_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    GoalsMsg(sub_msg) ->
      case check_goals_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            GoalsPage(sub_model) -> {
              let #(next_sub, fx) = goals.update(sub_model, sub_msg)
              #(
                Model(..model, page: GoalsPage(next_sub)),
                effect.map(fx, GoalsMsg),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    CashflowMsg(sub_msg) ->
      case check_cashflow_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            CashflowPage(sub_model) -> {
              let #(next_sub, fx) = cashflow.update(sub_model, sub_msg)
              let next_route = cashflow.current_route(next_sub)
              let url_fx = case sub_msg {
                cashflow.SelectMonth(_) | cashflow.GotRecordResult(Ok(_)) ->
                  replace_url(next_route)
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: CashflowPage(next_sub),
                ),
                effect.batch([effect.map(fx, CashflowMsg), url_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    ReportsMsg(sub_msg) ->
      case check_reports_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            ReportsPage(sub_model) -> {
              let #(next_sub, fx) = reports.update(sub_model, sub_msg)
              let next_route = reports.current_route(next_sub)
              let url_fx = case sub_msg {
                reports.SelectTab(_)
                | reports.SetKindFilter(_)
                | reports.SelectReport(_)
                | reports.OpenLinkedReport(_) -> replace_url(next_route)
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: ReportsPage(next_sub),
                ),
                effect.batch([effect.map(fx, ReportsMsg), url_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    AlertsMsg(sub_msg) ->
      case check_alerts_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            AlertsPage(sub_model) -> {
              let #(next_sub, fx) = alerts.update(sub_model, sub_msg)
              let next_route = alerts.current_route(next_sub)
              let url_fx = case sub_msg {
                alerts.SelectTab(_)
                | alerts.SetSeverity(_)
                | alerts.SetKind(_) -> replace_url(next_route)
                _ -> effect.none()
              }
              let bell_fx = case sub_msg {
                alerts.GotAckResult(Ok(_)) -> fetch_global_alerts()
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: AlertsPage(next_sub),
                ),
                effect.batch([effect.map(fx, AlertsMsg), url_fx, bell_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    AuditMsg(sub_msg) ->
      case check_audit_unauthorized(sub_msg) {
        Some(err) -> transition_to_login(model, Some(err.message))
        None ->
          case model.page {
            AuditPage(sub_model) -> {
              let #(next_sub, fx) = audit.update(sub_model, sub_msg)
              let next_route = audit.current_route(next_sub)
              let url_fx = case sub_msg {
                audit.SetActorFilter(_)
                | audit.SetCapabilityFilter(_)
                | audit.ClearFilters
                | audit.SelectAudit(_) -> replace_url(next_route)
                _ -> effect.none()
              }
              let quality_fx = case sub_msg {
                audit.GotUndoResult(Ok(_)) ->
                  client.get_data_quality(GotGlobalQuality)
                _ -> effect.none()
              }
              #(
                Model(
                  ..model,
                  current_route: next_route,
                  page: AuditPage(next_sub),
                ),
                effect.batch([effect.map(fx, AuditMsg), url_fx, quality_fx]),
              )
            }
            _ -> #(model, effect.none())
          }
      }

    SystemMsg(sub_msg) ->
      case sub_msg {
        system.GotLogoutResult(Ok(Nil)) ->
          transition_to_login(
            model,
            Some(
              "Sessão encerrada com segurança. Execute `pfip open` para entrar novamente.",
            ),
          )
        _ ->
          case check_system_unauthorized(sub_msg) {
            Some(err) -> transition_to_login(model, Some(err.message))
            None ->
              case model.page {
                SystemPage(sub_model) -> {
                  let #(next_sub, fx) = system.update(sub_model, sub_msg)
                  let #(next_oldest, next_quality) = case sub_msg {
                    system.GotDataQuality(Ok(dq)) -> #(
                      dq.oldest_data,
                      shell.QualityKnown(dq.total_issues),
                    )
                    _ -> #(model.global_oldest_data, model.global_quality)
                  }
                  #(
                    Model(
                      ..model,
                      page: SystemPage(next_sub),
                      global_oldest_data: next_oldest,
                      global_quality: next_quality,
                    ),
                    effect.map(fx, SystemMsg),
                  )
                }
                _ -> #(model, effect.none())
              }
          }
      }
  }
}

/// Renders either the full-page `/login` card or the authenticated Phase 1 Shell
/// wrapping the active screen.
pub fn view(model: Model) -> Element(Msg) {
  case model.page {
    LoginPage(reason, checking) -> login.view(reason, checking, RetrySession)
    _ -> {
      let display = display(model)
      let page_content = case model.page {
        OverviewPage(m) -> overview.view(m, display) |> element.map(OverviewMsg)
        PositionsPage(m) ->
          positions.view_list(m, display)
          |> element.map(PositionsListMsg)
        AssetDetailPage(m) ->
          positions.view_detail(m, display)
          |> element.map(AssetDetailMsg)
        AccountsPage(m) ->
          accounts.view_list(m, display) |> element.map(AccountsListMsg)
        AccountDetailPage(m) ->
          accounts.view_detail(m, display)
          |> element.map(AccountDetailMsg)
        EntriesPage(m) -> entries.view(m, display) |> element.map(EntriesMsg)
        ImportsListPage(m) ->
          imports.view_list(m, display) |> element.map(ImportsListMsg)
        ImportBatchDetailPage(m) ->
          imports.view_detail(m, display)
          |> element.map(ImportBatchDetailMsg)
        AllocationPage(m) ->
          allocation.view(m, display) |> element.map(AllocationMsg)
        PerformancePage(m) ->
          performance.view(m, display) |> element.map(PerformanceMsg)
        IncomePage(m) -> income.view(m, display) |> element.map(IncomeMsg)
        CashflowPage(m) -> cashflow.view(m, display) |> element.map(CashflowMsg)
        RiskPage(m) -> risk.view(m, display) |> element.map(RiskMsg)
        GoalsPage(m) -> goals.view(m, display) |> element.map(GoalsMsg)
        TaxPage(m) -> tax.view(m, display) |> element.map(TaxMsg)
        ReportsPage(m) -> reports.view(m, display) |> element.map(ReportsMsg)
        AlertsPage(m) -> alerts.view(m, display) |> element.map(AlertsMsg)
        AuditPage(m) -> audit.view(m, display) |> element.map(AuditMsg)
        SystemPage(m) ->
          system.view(m, model.session, display)
          |> element.map(SystemMsg)
        NotFoundPage(path) -> render_not_found(path)
        LoginPage(_, _) -> element.none()
      }

      shell.view(
        shell.ShellConfig(
          current_route: model.current_route,
          oldest_data: model.global_oldest_data,
          quality: model.global_quality,
          pending_imports_count: model.global_pending_imports_count,
          open_alerts: option.map(
            remote.to_option(model.global_open_alerts),
            fn(response) { response.counts },
          ),
          alert_preview: alerts.preview(model.global_open_alerts),
          theme: model.theme,
          reduced_transparency: model.reduced_transparency,
          discreet: model.discreet,
          solid_glass: display.solid,
          theme_menu_open: model.theme_menu_open,
          mobile_nav_open: model.mobile_nav_open,
          sse_status: model.sse_status,
          on_select_theme: SelectTheme,
          on_toggle_reduced_transparency: ToggleReducedTransparency,
          on_theme_menu_open: SetThemeMenuOpen,
          on_toggle_discreet: ToggleDiscreet,
          on_toggle_mobile_nav: ToggleMobileNav,
          on_close_mobile_nav: CloseMobileNav,
        ),
        page_content,
      )
    }
  }
}

// ---------------------------------------------------------------------------
// Route & SSE orchestration helpers
// ---------------------------------------------------------------------------

fn init_page_for_route(target: Route) -> #(Page, Effect(Msg)) {
  case target {
    route.Overview(period, group_by, selected_account) -> {
      let #(m, fx) = overview.init(period, group_by, selected_account)
      #(OverviewPage(m), effect.map(fx, OverviewMsg))
    }
    route.Positions(group_by, account_id, kind, only_investable) -> {
      let #(m, fx) =
        positions.init_list(group_by, account_id, kind, only_investable)
      #(PositionsPage(m), effect.map(fx, PositionsListMsg))
    }
    route.AssetDetail(asset_id, account_id, return_to) -> {
      let #(m, fx) = positions.init_detail(asset_id, account_id, return_to)
      #(AssetDetailPage(m), effect.map(fx, AssetDetailMsg))
    }
    route.Accounts(_) -> {
      let #(m, fx) = accounts.init_list()
      #(AccountsPage(m), effect.map(fx, AccountsListMsg))
    }
    route.AccountDetail(account_id, tab) -> {
      let #(m, fx) = accounts.init_detail(account_id, tab)
      #(AccountDetailPage(m), effect.map(fx, AccountDetailMsg))
    }
    route.Entries(account_id, asset_id, entry_type, include_voided) -> {
      let #(m, fx) =
        entries.init(account_id, asset_id, entry_type, include_voided)
      #(EntriesPage(m), effect.map(fx, EntriesMsg))
    }
    route.Imports(status) -> {
      let #(m, fx) = imports.init_list(status)
      #(ImportsListPage(m), effect.map(fx, ImportsListMsg))
    }
    route.ImportBatchDetail(batch_id) -> {
      let #(m, fx) = imports.init_detail(batch_id)
      #(ImportBatchDetailPage(m), effect.map(fx, ImportBatchDetailMsg))
    }
    route.Allocation -> {
      let #(m, fx) = allocation.init()
      #(AllocationPage(m), effect.map(fx, AllocationMsg))
    }
    route.Performance(period) -> {
      let #(m, fx) = performance.init(period)
      #(PerformancePage(m), effect.map(fx, PerformanceMsg))
    }
    route.Income -> {
      let #(m, fx) = income.init()
      #(IncomePage(m), effect.map(fx, IncomeMsg))
    }
    route.Cashflow(month) -> {
      let #(m, fx) = cashflow.init(month)
      #(CashflowPage(m), effect.map(fx, CashflowMsg))
    }
    route.Risk(dimension, scope) -> {
      let #(m, fx) = risk.init(dimension, scope)
      #(RiskPage(m), effect.map(fx, RiskMsg))
    }
    route.Goals -> {
      let #(m, fx) = goals.init()
      #(GoalsPage(m), effect.map(fx, GoalsMsg))
    }
    route.Tax(month, year) -> {
      let #(m, fx) = tax.init(month, year)
      #(TaxPage(m), effect.map(fx, TaxMsg))
    }
    route.Reports(tab, kind, selected_id) -> {
      let #(m, fx) = reports.init(tab, kind, selected_id)
      #(ReportsPage(m), effect.map(fx, ReportsMsg))
    }
    route.Alerts(tab, severity, kind) -> {
      let #(m, fx) = alerts.init(tab, severity, kind)
      #(AlertsPage(m), effect.map(fx, AlertsMsg))
    }
    route.Audit(actor, capability, selected_id) -> {
      let #(m, fx) = audit.init(actor, capability, selected_id)
      #(AuditPage(m), effect.map(fx, AuditMsg))
    }
    route.System -> {
      let #(m, fx) = system.init()
      #(SystemPage(m), effect.map(fx, SystemMsg))
    }
    route.Login -> #(LoginPage(reason: None, checking: False), effect.none())
    route.NotFound(path) -> #(NotFoundPage(path: path), effect.none())
  }
}

fn navigate_to(model: Model, next_route: Route) -> #(Model, Effect(Msg)) {
  case next_route, model.page {
    route.Positions(_, _, _, _), PositionsPage(positions_model)
      if next_route == model.current_route
    -> #(
      Model(
        ..model,
        page: PositionsPage(positions_model),
        theme_menu_open: False,
        mobile_nav_open: False,
      ),
      effect.none(),
    )
    route.Overview(period, group_by, selected), OverviewPage(sub_model) -> {
      let #(next_sub, fx) =
        overview.sync_route(sub_model, period, group_by, selected)
      #(
        Model(
          ..model,
          current_route: next_route,
          page: OverviewPage(next_sub),
          theme_menu_open: False,
          mobile_nav_open: False,
        ),
        effect.map(fx, OverviewMsg),
      )
    }
    route.Imports(status), ImportsListPage(sub_model) -> {
      let #(next_sub, fx) = imports.sync_list_route(sub_model, status)
      #(
        Model(
          ..model,
          current_route: next_route,
          page: ImportsListPage(next_sub),
          theme_menu_open: False,
          mobile_nav_open: False,
        ),
        effect.map(fx, ImportsListMsg),
      )
    }
    route.Performance(period), PerformancePage(sub_model) -> {
      let #(next_sub, fx) = performance.sync_route(sub_model, period)
      #(
        Model(
          ..model,
          current_route: next_route,
          page: PerformancePage(next_sub),
          theme_menu_open: False,
          mobile_nav_open: False,
        ),
        effect.map(fx, PerformanceMsg),
      )
    }
    route.Cashflow(month), CashflowPage(sub_model) -> {
      let #(next_sub, fx) = cashflow.sync_route(sub_model, month)
      #(
        Model(
          ..model,
          current_route: next_route,
          page: CashflowPage(next_sub),
          theme_menu_open: False,
          mobile_nav_open: False,
        ),
        effect.map(fx, CashflowMsg),
      )
    }
    route.Risk(dimension, scope), RiskPage(sub_model) -> {
      let #(next_sub, fx) = risk.sync_route(sub_model, dimension, scope)
      #(
        Model(
          ..model,
          current_route: next_route,
          page: RiskPage(next_sub),
          theme_menu_open: False,
          mobile_nav_open: False,
        ),
        effect.map(fx, RiskMsg),
      )
    }
    route.Tax(month, year), TaxPage(sub_model) -> {
      let #(next_sub, fx) = tax.sync_route(sub_model, month, year)
      let synced_route = tax.current_route(next_sub)
      // A bare `/tax` (the menu link) keeps the month on screen; the URL says so.
      let url_fx = case synced_route == next_route {
        True -> effect.none()
        False -> replace_url(synced_route)
      }
      #(
        Model(
          ..model,
          current_route: synced_route,
          page: TaxPage(next_sub),
          theme_menu_open: False,
          mobile_nav_open: False,
        ),
        effect.batch([effect.map(fx, TaxMsg), url_fx]),
      )
    }
    route.Reports(tab, kind, selected_id), ReportsPage(sub_model) -> {
      let #(next_sub, fx) =
        reports.sync_route(sub_model, tab, kind, selected_id)
      #(
        Model(
          ..model,
          current_route: next_route,
          page: ReportsPage(next_sub),
          theme_menu_open: False,
          mobile_nav_open: False,
        ),
        effect.map(fx, ReportsMsg),
      )
    }
    route.Alerts(tab, severity, kind), AlertsPage(sub_model) -> {
      let #(next_sub, fx) = alerts.sync_route(sub_model, tab, severity, kind)
      #(
        Model(
          ..model,
          current_route: next_route,
          page: AlertsPage(next_sub),
          theme_menu_open: False,
          mobile_nav_open: False,
        ),
        effect.map(fx, AlertsMsg),
      )
    }
    _, _ -> {
      let #(next_page, page_fx) = init_page_for_route(next_route)
      #(
        Model(
          ..model,
          current_route: next_route,
          page: next_page,
          theme_menu_open: False,
          mobile_nav_open: False,
        ),
        page_fx,
      )
    }
  }
}

fn transition_to_login(
  model: Model,
  reason: Option(String),
) -> #(Model, Effect(Msg)) {
  #(
    Model(
      ..model,
      current_route: route.Login,
      page: LoginPage(reason: reason, checking: False),
      session: None,
      global_open_alerts: remote.Loading,
      theme_menu_open: False,
      mobile_nav_open: False,
    ),
    replace_url(route.Login),
  )
}

fn handle_sse_change(
  model: Model,
  ev: types.DashboardEvent,
) -> #(Model, Effect(Msg)) {
  let has = fn(area) { ev.reload_all || list.contains(ev.areas, area) }

  let global_fx =
    effect.batch([
      case
        ev.reload_all
        || has("networth")
        || has("positions")
        || has("prices")
        || has("entries")
        || has("imports")
      {
        True -> client.get_data_quality(GotGlobalQuality)
        False -> effect.none()
      },
      case ev.reload_all || has("imports") {
        True -> fetch_global_pending_imports()
        False -> effect.none()
      },
      case ev.reload_all || has("alerts") {
        True -> fetch_global_alerts()
        False -> effect.none()
      },
    ])

  let should_reload_page = case model.page {
    OverviewPage(_) ->
      has("networth")
      || has("positions")
      || has("prices")
      || has("policy")
      || has("entries")
      || has("risk")
    PositionsPage(_) -> has("positions") || has("networth") || has("prices")
    AssetDetailPage(_) ->
      has("positions") || has("prices") || has("entries") || has("networth")
    AccountsPage(_) -> has("positions") || has("networth")
    // Fase 8: `connections` carries a new wallet reading or a connection batch,
    // shown in the Conferência na rede block.
    AccountDetailPage(_) ->
      has("positions")
      || has("entries")
      || has("networth")
      || has("imports")
      || has("connections")
    EntriesPage(_) -> has("entries") || has("imports")
    ImportsListPage(_) -> has("imports") || has("entries") || has("positions")
    ImportBatchDetailPage(_) ->
      has("imports") || has("entries") || has("positions")
    AllocationPage(_) ->
      has("policy")
      || has("entries")
      || has("positions")
      || has("networth")
      || has("prices")
    PerformancePage(_) | IncomePage(_) ->
      has("entries") || has("prices") || has("networth")
    CashflowPage(_) ->
      has("policy") || has("entries") || has("positions") || has("networth")
    RiskPage(_) ->
      has("positions")
      || has("networth")
      || has("prices")
      || has("policy")
      || has("risk")
      || has("entries")
    GoalsPage(_) ->
      has("goals")
      || has("policy")
      || has("networth")
      || has("entries")
      || has("positions")
      || has("prices")
    TaxPage(_) -> has("tax") || has("entries") || has("positions")
    ReportsPage(_) -> has("reports")
    AlertsPage(_) -> has("alerts")
    AuditPage(_) ->
      has("audit")
      || has("entries")
      || has("positions")
      || has("imports")
      || has("policy")
      || has("reports")
    SystemPage(_) -> True
    LoginPage(_, _) | NotFoundPage(_) -> False
  }

  case should_reload_page {
    False -> #(model, global_fx)
    True -> {
      let #(reloaded_model, page_fx) = reload_active_page(model)
      #(reloaded_model, effect.batch([global_fx, page_fx]))
    }
  }
}

fn reload_active_page(model: Model) -> #(Model, Effect(Msg)) {
  case model.page {
    OverviewPage(m) -> {
      let #(next_m, fx) = overview.reload(m)
      #(Model(..model, page: OverviewPage(next_m)), effect.map(fx, OverviewMsg))
    }
    PositionsPage(m) -> {
      let #(next_m, fx) = positions.reload_list(m)
      #(
        Model(..model, page: PositionsPage(next_m)),
        effect.map(fx, PositionsListMsg),
      )
    }
    AssetDetailPage(m) -> {
      let #(next_m, fx) = positions.reload_detail(m)
      #(
        Model(..model, page: AssetDetailPage(next_m)),
        effect.map(fx, AssetDetailMsg),
      )
    }
    AccountsPage(m) -> {
      let #(next_m, fx) = accounts.reload_list(m)
      #(
        Model(..model, page: AccountsPage(next_m)),
        effect.map(fx, AccountsListMsg),
      )
    }
    AccountDetailPage(m) -> {
      let #(next_m, fx) = accounts.reload_detail(m)
      #(
        Model(..model, page: AccountDetailPage(next_m)),
        effect.map(fx, AccountDetailMsg),
      )
    }
    EntriesPage(m) -> {
      let #(next_m, fx) = entries.reload(m)
      #(Model(..model, page: EntriesPage(next_m)), effect.map(fx, EntriesMsg))
    }
    ImportsListPage(m) -> {
      let #(next_m, fx) = imports.reload_list(m)
      #(
        Model(..model, page: ImportsListPage(next_m)),
        effect.map(fx, ImportsListMsg),
      )
    }
    ImportBatchDetailPage(m) -> {
      let #(next_m, fx) = imports.reload_detail(m)
      #(
        Model(..model, page: ImportBatchDetailPage(next_m)),
        effect.map(fx, ImportBatchDetailMsg),
      )
    }
    AllocationPage(m) -> {
      let #(next_m, fx) = allocation.reload(m)
      #(
        Model(..model, page: AllocationPage(next_m)),
        effect.map(fx, AllocationMsg),
      )
    }
    PerformancePage(m) -> {
      let #(next_m, fx) = performance.reload(m)
      #(
        Model(..model, page: PerformancePage(next_m)),
        effect.map(fx, PerformanceMsg),
      )
    }
    RiskPage(m) -> {
      let #(next_m, fx) = risk.reload(m)
      #(Model(..model, page: RiskPage(next_m)), effect.map(fx, RiskMsg))
    }
    GoalsPage(m) -> {
      let #(next_m, fx) = goals.reload(m)
      #(Model(..model, page: GoalsPage(next_m)), effect.map(fx, GoalsMsg))
    }
    TaxPage(m) -> {
      let #(next_m, fx) = tax.reload(m)
      #(Model(..model, page: TaxPage(next_m)), effect.map(fx, TaxMsg))
    }
    IncomePage(m) -> {
      let #(next_m, fx) = income.reload(m)
      #(Model(..model, page: IncomePage(next_m)), effect.map(fx, IncomeMsg))
    }
    CashflowPage(m) -> {
      let #(next_m, fx) = cashflow.reload(m)
      #(Model(..model, page: CashflowPage(next_m)), effect.map(fx, CashflowMsg))
    }
    ReportsPage(m) -> {
      let #(next_m, fx) = reports.reload(m)
      #(Model(..model, page: ReportsPage(next_m)), effect.map(fx, ReportsMsg))
    }
    AlertsPage(m) -> {
      let #(next_m, fx) = alerts.reload(m)
      #(Model(..model, page: AlertsPage(next_m)), effect.map(fx, AlertsMsg))
    }
    AuditPage(m) -> {
      let #(next_m, fx) = audit.reload(m)
      #(Model(..model, page: AuditPage(next_m)), effect.map(fx, AuditMsg))
    }
    SystemPage(m) -> {
      let #(next_m, fx) = system.reload(m)
      #(Model(..model, page: SystemPage(next_m)), effect.map(fx, SystemMsg))
    }
    LoginPage(_, _) | NotFoundPage(_) -> #(model, effect.none())
  }
}

fn replace_url(target: Route) -> Effect(Msg) {
  let href = route.to_href(target)
  case string.split_once(href, "?") {
    Ok(#(path, query)) -> modem.replace(path, Some(query), None)
    Error(Nil) -> modem.replace(href, None, None)
  }
}

fn render_not_found(path: String) -> Element(Msg) {
  controls.card_as(html.section, "pfip-state-card pfip-region", [], [
    html.h1([attribute.class("type-page-title")], [
      element.text("Tela não encontrada"),
    ]),
    html.p([attribute.class("type-body")], [
      element.text(
        "O endereço \"" <> path <> "\" não corresponde a uma tela desta fase.",
      ),
    ]),
    html.div([attribute.class("pfip-state-actions")], [
      controls.button(controls.Primary)
      |> controls.view_link([attribute.href("/")], [
        element.text("Voltar para Visão geral"),
      ]),
    ]),
  ])
}

// ---------------------------------------------------------------------------
// 401 Unauthorized extraction across sub-page responses
// ---------------------------------------------------------------------------

fn unauthorized_of(res: Result(a, ApiError)) -> Option(ApiError) {
  case res {
    Error(err) ->
      case client.is_unauthorized(err) {
        True -> Some(err)
        False -> None
      }
    Ok(_) -> None
  }
}

fn check_overview_unauthorized(msg: overview.Msg) -> Option(ApiError) {
  case msg {
    overview.GotNetWorthByClass(r) -> unauthorized_of(r)
    overview.GotNetWorthByAccount(r) -> unauthorized_of(r)
    overview.GotHistory(_, r) -> unauthorized_of(r)
    overview.GotPositions(r) -> unauthorized_of(r)
    overview.GotAllocation(r) -> unauthorized_of(r)
    overview.GotIncome(r) -> unauthorized_of(r)
    overview.GotLiquidity(r) -> unauthorized_of(r)
    overview.GotOverview(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_risk_unauthorized(msg: risk.Msg) -> Option(ApiError) {
  case msg {
    risk.GotExposure(_, _, r) -> unauthorized_of(r)
    risk.GotConcentration(r) -> unauthorized_of(r)
    risk.GotLiquidity(r) -> unauthorized_of(r)
    risk.GotStress(r) -> unauthorized_of(r)
    risk.GotHistory(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_tax_unauthorized(msg: tax.Msg) -> Option(ApiError) {
  case msg {
    tax.GotMonth(_, r) -> unauthorized_of(r)
    tax.GotDarfs(_, r) -> unauthorized_of(r)
    tax.GotYear(_, r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_goals_unauthorized(msg: goals.Msg) -> Option(ApiError) {
  case msg {
    goals.GotGoals(r) -> unauthorized_of(r)
    goals.GotProjection(_, r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_positions_list_unauthorized(
  msg: positions.ListMsg,
) -> Option(ApiError) {
  case msg {
    positions.GotPositions(_, r) -> unauthorized_of(r)
    positions.GotGroupedNetWorth(_, _, r) -> unauthorized_of(r)
    positions.GotAccounts(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_asset_detail_unauthorized(
  msg: positions.DetailMsg,
) -> Option(ApiError) {
  case msg {
    positions.GotAsset(r) -> unauthorized_of(r)
    positions.GotAssetPositions(r) -> unauthorized_of(r)
    positions.GotAssetPrices(r) -> unauthorized_of(r)
    positions.GotAssetEntries(r) -> unauthorized_of(r)
    positions.GotAssetValuations(r) -> unauthorized_of(r)
    positions.GotValuationRecorded(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_accounts_list_unauthorized(msg: accounts.ListMsg) -> Option(ApiError) {
  case msg {
    accounts.GotAccounts(r) -> unauthorized_of(r)
    accounts.GotInstitutions(r) -> unauthorized_of(r)
    accounts.GotNetWorth(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_account_detail_unauthorized(
  msg: accounts.DetailMsg,
) -> Option(ApiError) {
  case msg {
    accounts.GotDetailAccounts(r) -> unauthorized_of(r)
    accounts.GotDetailInstitutions(r) -> unauthorized_of(r)
    accounts.GotDetailPositions(r) -> unauthorized_of(r)
    accounts.GotDetailEntries(r) -> unauthorized_of(r)
    accounts.GotDetailValuations(r) -> unauthorized_of(r)
    accounts.GotDetailDocuments(r) -> unauthorized_of(r)
    accounts.GotDetailBatches(r) -> unauthorized_of(r)
    accounts.GotLiveReading(r) | accounts.GotDetailConference(r) ->
      unauthorized_of(r)
    accounts.GotBalanceRecorded(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_entries_unauthorized(msg: entries.Msg) -> Option(ApiError) {
  case msg {
    entries.GotEntries(r) | entries.GotMoreEntries(_, _, r) ->
      unauthorized_of(r)
    entries.GotAccounts(r) -> unauthorized_of(r)
    entries.GotPositions(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_audit_unauthorized(msg: audit.Msg) -> Option(ApiError) {
  case msg {
    audit.GotAudit(r) -> unauthorized_of(r)
    audit.GotUndoResult(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_system_unauthorized(msg: system.Msg) -> Option(ApiError) {
  case msg {
    system.GotDatabaseFile(r) -> unauthorized_of(r)
    system.GotDataQuality(r) -> unauthorized_of(r)
    system.GotAllocationClasses(r) -> unauthorized_of(r)
    system.GotRoutines(r) -> unauthorized_of(r)
    system.GotRunResult(_, r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_alerts_unauthorized(msg: alerts.Msg) -> Option(ApiError) {
  case msg {
    alerts.GotAlerts(r) | alerts.GotMore(_, _, r) -> unauthorized_of(r)
    alerts.GotAckResult(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_imports_list_unauthorized(msg: imports.ListMsg) -> Option(ApiError) {
  case msg {
    imports.GotDocuments(r) -> unauthorized_of(r)
    imports.GotBatches(r) -> unauthorized_of(r)
    imports.GotAccounts(r) -> unauthorized_of(r)
    imports.GotUploadResult(r) -> unauthorized_of(r)
    imports.GotImportRun(r) -> unauthorized_of(r)
    imports.GotSearchResult(_, r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_import_detail_unauthorized(
  msg: imports.DetailMsg,
) -> Option(ApiError) {
  case msg {
    imports.GotDetail(r) -> unauthorized_of(r)
    imports.GotDetailAccounts(r) -> unauthorized_of(r)
    imports.GotCommitResult(r) -> unauthorized_of(r)
    imports.GotDiscardResult(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_allocation_unauthorized(msg: allocation.Msg) -> Option(ApiError) {
  case msg {
    allocation.GotPolicy(r) -> unauthorized_of(r)
    allocation.GotAllocation(r) -> unauthorized_of(r)
    allocation.GotContributionSimulation(r) -> unauthorized_of(r)
    allocation.GotRebalanceSimulation(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_performance_unauthorized(msg: performance.Msg) -> Option(ApiError) {
  case msg {
    performance.GotPerformance(_, r) -> unauthorized_of(r)
    performance.GotChange(_, r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_income_unauthorized(msg: income.Msg) -> Option(ApiError) {
  case msg {
    income.GotIncome(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_cashflow_unauthorized(msg: cashflow.Msg) -> Option(ApiError) {
  case msg {
    cashflow.GotCashflow(r) -> unauthorized_of(r)
    cashflow.GotRecordResult(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn check_reports_unauthorized(msg: reports.Msg) -> Option(ApiError) {
  case msg {
    reports.GotReports(r) -> unauthorized_of(r)
    reports.GotSelectedReport(r) -> unauthorized_of(r)
    reports.GotDecisions(r) -> unauthorized_of(r)
    _ -> None
  }
}

fn is_opaque_glass_route(target: Route) -> Bool {
  case target {
    route.ImportBatchDetail(_) | route.Reports(_, _, _) -> True
    _ -> False
  }
}

/// The bell: open alerts only; the counts come from the platform.
fn fetch_global_alerts() -> Effect(Msg) {
  client.recent_alerts(GotGlobalAlerts)
}

fn fetch_global_pending_imports() -> Effect(Msg) {
  client.list_import_batches(
    None,
    None,
    None,
    Some(100),
    GotGlobalImportBatches,
  )
}

fn count_open_import_batches(batches: List(types.ImportBatchRecord)) -> Int {
  batches
  |> list.filter(fn(b) { b.status == "draft" || b.status == "validated" })
  |> list.length
}
