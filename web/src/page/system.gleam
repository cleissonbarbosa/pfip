//// System screen (`/system` — Sistema · Fase 1).
////
//// Per `docs/interface/dashboard.md` and `telas-e-fluxos.md`:
//// 1. Qualidade dos dados (`data_quality_get`) FIRST — complete pending list
////    (stale valuations, missing prices, suspect prices, incomplete history,
////    unexplained adjustments) with object, available date, consequence, and link.
//// 2. Classes de alocação (`allocation_class_list`).
//// 3. Rotinas (`routine_list`, Fase 5): agenda, última execução, resultado,
////    tentativas, erro, selo **Falhando desde** e **Executar agora** (`routine_run`).
//// 4. Conexões (`connection_list`, Fase 8): one row per read-only connection,
////    with the commands that configure it. Fase 9: the Open Finance (Meu
////    Pluggy) block, with the credential line and one row per linked account.
//// 5. Sessão e versões (`platform_version`, `FerrousDB 0.1.0`, `schema_version`,
////    current database file via schema_get, session actor/expiry) + **Encerrar sessão** (`POST /logout`).

import api/client
import api/types.{
  type AllocationClassListResponse, type ConnectionItem, type ConnectionLastRun,
  type ConnectionListResponse, type DataQualityResponse, type DatabaseFile,
  type PluggyConnectionView, type PluggyItemView, type RoutineItem,
  type RoutineListResponse, type RoutineRunResponse, type SessionInfo,
  type UnresolvedInvestment, DatabaseFile,
}
import format
import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/result
import gleam/string
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import page/alerts
import page/common
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import route
import ui/badge
import ui/clipboard
import ui/controls

pub type Model {
  Model(
    data_quality: Remote(DataQualityResponse),
    allocation_classes: Remote(AllocationClassListResponse),
    routines: Remote(RoutineListResponse),
    /// Routine being run by **Executar agora**, if any.
    running_routine: Option(String),
    /// Last **Executar agora** result: the routine's own report or the error.
    run_result: Option(Result(RoutineRunResponse, #(String, String))),
    show_run_success: Bool,
    /// The read-only connections (Fase 8).
    connections: Remote(ConnectionListResponse),
    database_file: Remote(DatabaseFile),
    clipboard: clipboard.Model(Nil),
    logging_out: Bool,
    logout_error: Option(String),
  )
}

pub type Msg {
  GotDataQuality(Result(DataQualityResponse, ApiError))
  GotAllocationClasses(Result(AllocationClassListResponse, ApiError))
  GotRoutines(Result(RoutineListResponse, ApiError))
  GotConnections(Result(ConnectionListResponse, ApiError))
  RunRoutine(String)
  GotRunResult(String, Result(RoutineRunResponse, ApiError))
  ResetRunButton(String, Option(Int))
  DismissRunResult
  GotDatabaseFile(Result(DatabaseFile, ApiError))
  Clipboard(clipboard.Msg(Nil))
  ClickLogout
  GotLogoutResult(Result(Nil, ApiError))
  Retry
}

pub fn init() -> #(Model, Effect(Msg)) {
  let model =
    Model(
      data_quality: Loading,
      allocation_classes: Loading,
      routines: Loading,
      running_routine: None,
      run_result: None,
      show_run_success: False,
      connections: Loading,
      database_file: Loading,
      clipboard: clipboard.init(),
      logging_out: False,
      logout_error: None,
    )
  #(model, fetch_all())
}

pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(model, fetch_all())
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotDataQuality(Ok(data)) -> #(
      Model(..model, data_quality: Loaded(data)),
      effect.none(),
    )
    GotDataQuality(Error(err)) -> #(
      Model(..model, data_quality: Failed(err)),
      effect.none(),
    )
    GotAllocationClasses(Ok(data)) -> #(
      Model(..model, allocation_classes: Loaded(data)),
      effect.none(),
    )
    GotAllocationClasses(Error(err)) -> #(
      Model(..model, allocation_classes: Failed(err)),
      effect.none(),
    )
    GotRoutines(Ok(data)) -> #(
      Model(..model, routines: Loaded(data)),
      effect.none(),
    )
    GotRoutines(Error(err)) -> #(
      Model(..model, routines: Failed(err)),
      effect.none(),
    )
    GotConnections(Ok(data)) -> #(
      Model(..model, connections: Loaded(data)),
      effect.none(),
    )
    GotConnections(Error(err)) -> #(
      Model(..model, connections: Failed(err)),
      effect.none(),
    )
    RunRoutine(name) ->
      case model.running_routine {
        Some(_) -> #(model, effect.none())
        None -> #(
          Model(
            ..model,
            running_routine: Some(name),
            run_result: None,
            show_run_success: False,
          ),
          client.run_routine(name, fn(result) { GotRunResult(name, result) }),
        )
      }
    GotRunResult(name, _) if model.running_routine != Some(name) -> #(
      model,
      effect.none(),
    )
    GotRunResult(name, Ok(report)) -> #(
      Model(
        ..model,
        running_routine: None,
        run_result: Some(Ok(report)),
        show_run_success: report.status == "ok",
      ),
      effect.batch([
        client.list_routines(GotRoutines),
        case report.status {
          "ok" -> controls.reset_after(ResetRunButton(name, report.run_id))
          _ -> effect.none()
        },
      ]),
    )
    GotRunResult(name, Error(err)) -> #(
      Model(
        ..model,
        running_routine: None,
        run_result: Some(Error(#(name, err.message))),
      ),
      client.list_routines(GotRoutines),
    )
    ResetRunButton(name, id) ->
      case model.run_result {
        Some(Ok(report)) if report.routine == name && report.run_id == id -> #(
          Model(..model, show_run_success: False),
          effect.none(),
        )
        _ -> #(model, effect.none())
      }
    DismissRunResult -> #(
      Model(..model, run_result: None, show_run_success: False),
      effect.none(),
    )
    GotDatabaseFile(Ok(file)) -> #(
      Model(..model, database_file: Loaded(file)),
      effect.none(),
    )
    GotDatabaseFile(Error(err)) -> #(
      Model(..model, database_file: Failed(err)),
      effect.none(),
    )
    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(Model(..model, clipboard: next), effect.map(fx, Clipboard))
    }
    ClickLogout -> #(
      Model(..model, logging_out: True, logout_error: None),
      client.logout(GotLogoutResult),
    )
    GotLogoutResult(Ok(Nil)) -> #(
      Model(..model, logging_out: False),
      effect.none(),
    )
    GotLogoutResult(Error(err)) -> #(
      Model(..model, logging_out: False, logout_error: Some(err.message)),
      effect.none(),
    )
    Retry -> #(
      Model(
        ..model,
        data_quality: Loading,
        allocation_classes: Loading,
        routines: Loading,
        connections: Loading,
        database_file: Loading,
        logging_out: False,
        logout_error: None,
      ),
      fetch_all(),
    )
  }
}

pub fn view(
  model: Model,
  session: Option(SessionInfo),
  display: controls.Display,
) -> Element(Msg) {
  let discreet = display.discreet
  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [element.text("Sistema")]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "Qualidade dos dados, classes de alocação, rotinas, conexões, sessão ativa e versões da plataforma.",
          ),
        ]),
      ]),
    ])

  html.div([attribute.class("pfip-page-stack")], [
    header,
    render_data_quality_section(model.data_quality, discreet),
    render_allocation_classes_section(model.allocation_classes),
    render_routines_section(model),
    render_connections_section(model.connections),
    render_session_and_versions_section(session, model, discreet),
  ])
}

// ---------------------------------------------------------------------------
// 1. Qualidade dos dados (FIRST section on /system)
// ---------------------------------------------------------------------------

fn render_data_quality_section(
  quality: Remote(DataQualityResponse),
  discreet: Bool,
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region"),
      attribute.aria_labelledby("system-quality-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("system-quality-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Qualidade dos dados")],
        ),
        case quality {
          Loaded(dq) ->
            html.div([attribute.class("pfip-quality-bar")], [
              case dq.total_issues {
                0 -> badge.up_to_date()
                1 -> badge.view(badge.Warning, "1 pendência")
                n ->
                  badge.view(badge.Warning, int.to_string(n) <> " pendências")
              },
              html.span([attribute.class("type-meta")], [
                element.text(common.oldest_data_label(dq.oldest_data)),
              ]),
            ])
          _ -> element.none()
        },
      ]),
      case quality {
        NotAsked ->
          common.not_asked_state(
            "Qualidade dos dados",
            "Aguardando verificação de qualidade.",
          )
        Loading -> common.loading_state("qualidade dos dados")
        Failed(err) ->
          common.error_state(
            "Não foi possível carregar a qualidade dos dados",
            err,
            Retry,
          )
        Loaded(dq) ->
          case dq.total_issues {
            0 ->
              common.empty_state(
                "Nenhuma pendência de qualidade",
                "Todas as contas, avaliações e cotações estão em dia na data de referência "
                  <> format.format_date(dq.as_of)
                  <> ".",
                None,
              )
            _ -> render_quality_issues_table(dq, discreet)
          }
      },
    ],
  )
}

fn render_quality_issues_table(
  dq: DataQualityResponse,
  discreet: Bool,
) -> Element(Msg) {
  let stale_rows =
    list.map(dq.stale_valuations, fn(item) {
      let obj = case item.asset_name {
        Some(a) -> a <> " (" <> item.account_name <> ")"
        None -> item.account_name
      }
      let date_str = case item.last_date {
        Some(d) -> format.format_date(d)
        None -> "—"
      }
      let href =
        route.to_href(route.AccountDetail(
          account_id: item.account_id,
          tab: "valuations",
        ))
      quality_row(
        badge.stale_valuation(),
        obj,
        date_str,
        item.reason,
        href,
        "Abrir conta",
      )
    })

  let missing_rows =
    list.map(dq.missing_prices, fn(item) {
      let obj = case item.asset_name {
        Some(a) -> a <> " (" <> item.account_name <> ")"
        None -> item.account_name
      }
      let href = case item.asset_id {
        Some(aid) ->
          route.to_href(route.AssetDetail(
            asset_id: aid,
            account_id: Some(item.account_id),
            return_to: None,
          ))
        None ->
          route.to_href(route.AccountDetail(
            account_id: item.account_id,
            tab: route.default_account_tab,
          ))
      }
      quality_row(
        badge.missing_value(),
        obj,
        "—",
        item.reason,
        href,
        "Abrir ativo",
      )
    })

  let suspect_rows =
    list.map(dq.suspect_prices, fn(item) {
      let price_info = case discreet {
        True -> "Valor oculto"
        False -> format.format_money(item.close, item.currency, False)
      }
      let href =
        route.to_href(route.AssetDetail(
          asset_id: item.asset_id,
          account_id: None,
          return_to: None,
        ))
      quality_row(
        badge.view(badge.Critical, "Cotação suspeita"),
        item.asset_name <> " (" <> item.source <> " · " <> price_info <> ")",
        format.format_date(item.date),
        item.reason,
        href,
        "Abrir ativo",
      )
    })

  let incomplete_rows =
    list.map(dq.incomplete_history, fn(item) {
      let href =
        route.to_href(route.AccountDetail(
          account_id: item.account_id,
          tab: route.default_account_tab,
        ))
      quality_row(
        badge.incomplete_history(),
        item.account_name,
        "—",
        item.reason,
        href,
        "Abrir conta",
      )
    })

  let adjustment_rows =
    list.map(dq.unexplained_adjustments, fn(item) {
      let obj = case item.asset_name {
        Some(a) ->
          "Lançamento #"
          <> int.to_string(item.entry_id)
          <> " — "
          <> a
          <> " ("
          <> item.account_name
          <> ")"
        None ->
          "Lançamento #"
          <> int.to_string(item.entry_id)
          <> " ("
          <> item.account_name
          <> ")"
      }
      let href =
        route.to_href(route.Entries(
          account_id: Some(item.account_id),
          asset_id: item.asset_id,
          entry_type: Some("adjustment"),
          include_voided: False,
        ))
      quality_row(
        badge.view(badge.Info, "Ajuste manual"),
        obj,
        format.format_date(item.date),
        item.reason,
        href,
        "Ver lançamento",
      )
    })

  let divergence_rows =
    list.map(dq.import_divergences, fn(item) {
      let href = route.to_href(route.ImportBatchDetail(item.batch_id))
      quality_row(
        badge.view(badge.Critical, "Divergência de importação"),
        "Lote #"
          <> int.to_string(item.batch_id)
          <> " (Documento #"
          <> int.to_string(item.document_id)
          <> ")",
        format.format_datetime(item.committed_at),
        item.reason,
        href,
        "Abrir lote",
      )
    })

  let all_rows =
    list.flatten([
      stale_rows,
      missing_rows,
      suspect_rows,
      incomplete_rows,
      adjustment_rows,
      divergence_rows,
    ])

  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text(
          "Pendências detectadas na data de referência "
          <> format.format_date(dq.as_of),
        ),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Tipo")]),
          html.th([attribute.scope("col")], [element.text("Objeto")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Data disponível"),
          ]),
          html.th([attribute.scope("col")], [element.text("Consequência")]),
          html.th([attribute.scope("col")], [element.text("Contexto")]),
        ]),
      ]),
      html.tbody([], all_rows),
    ]),
  ])
}

fn quality_row(
  status_badge: Element(Msg),
  object_name: String,
  date_str: String,
  reason: String,
  href: String,
  link_label: String,
) -> Element(Msg) {
  html.tr([], [
    html.td([], [status_badge]),
    html.td([attribute.class("type-ui-bold")], [element.text(object_name)]),
    html.td([attribute.class("pfip-num")], [element.text(date_str)]),
    html.td([], [element.text(reason)]),
    html.td([], [
      html.a([attribute.href(href), attribute.class("pfip-link")], [
        element.text(link_label),
      ]),
    ]),
  ])
}

// ---------------------------------------------------------------------------
// 2. Classes de alocação
// ---------------------------------------------------------------------------

fn render_allocation_classes_section(
  classes: Remote(AllocationClassListResponse),
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-1"),
      attribute.aria_labelledby("system-classes-title"),
    ],
    [
      html.h2(
        [
          attribute.id("system-classes-title"),
          attribute.class("type-section-title"),
        ],
        [element.text("Classes de alocação")],
      ),
      case classes {
        NotAsked -> element.none()
        Loading -> common.loading_state("classes de alocação")
        Failed(err) ->
          common.error_state("Erro ao carregar classes de alocação", err, Retry)
        Loaded(resp) ->
          case resp.items {
            [] ->
              html.p([attribute.class("type-meta")], [
                element.text("Nenhuma classe de alocação cadastrada."),
              ])
            items ->
              html.div([attribute.class("pfip-table-scroll")], [
                html.table([attribute.class("pfip-table")], [
                  html.caption([], [
                    element.text("Classes de alocação e tipos de ativos padrão"),
                  ]),
                  html.thead([], [
                    html.tr([], [
                      html.th([attribute.scope("col")], [element.text("Classe")]),
                      html.th([attribute.scope("col")], [element.text("Código")]),
                      html.th([attribute.scope("col")], [
                        element.text("Tipos de ativos padrão"),
                      ]),
                    ]),
                  ]),
                  html.tbody(
                    [],
                    list.map(items, fn(c) {
                      let kinds =
                        c.default_asset_kinds
                        |> list.map(common.asset_kind_label)
                        |> string.join(", ")
                      html.tr([], [
                        html.td([attribute.class("type-ui-bold")], [
                          element.text(c.name),
                        ]),
                        html.td([attribute.class("type-meta")], [
                          element.text(c.code),
                        ]),
                        html.td([], [element.text(kinds)]),
                      ])
                    }),
                  ),
                ]),
              ])
          }
      },
    ],
  )
}

// ---------------------------------------------------------------------------
// 3. Rotinas (Fase 5)
// ---------------------------------------------------------------------------

/// Portuguese name of a routine, from `docs/ia/rotinas.md`.
pub fn routine_label(name: String) -> String {
  case name {
    "price_refresh" -> "Cotações"
    "crypto_price_refresh" -> "Cotações de criptoativos"
    "daily_snapshot" -> "Retrato diário"
    "integrity_check" -> "Verificação de integridade"
    "backup" -> "Backup"
    "stale_data_check" -> "Dados vencidos"
    "drift_check" -> "Desvio de alocação"
    "maturity_check" -> "Vencimentos"
    "month_close_ready" -> "Fechamento do mês"
    "tax_month_assess" -> "Apuração de impostos"
    "darf_due_reminder" -> "Lembrete de DARF"
    "coinbase_sync" -> "Sincronização da Coinbase"
    "wallet_sync" -> "Conferência da carteira na rede"
    "pluggy_sync" -> "Sincronização do Open Finance"
    other -> other
  }
}

/// Schedule text in Portuguese (`daily 20:15`, `weekdays 19:30`,
/// `weekly sun 21:00`, `monthly 1 08:00`); anything else is shown as is.
pub fn schedule_label(schedule: String) -> String {
  case string.split(string.trim(schedule), " ") {
    ["disabled"] -> "Desativada"
    ["every", duration] -> "A cada " <> string.replace(duration, "s", " s")
    ["daily", time] -> "Todo dia às " <> time
    ["weekdays", time] -> "Dias úteis às " <> time
    ["weekly", day, time] -> weekday_label(day) <> " às " <> time
    ["monthly", day, time] -> "Dia " <> day <> " de cada mês às " <> time
    _ -> schedule
  }
}

fn weekday_label(day: String) -> String {
  case day {
    "mon" -> "Segunda-feira"
    "tue" -> "Terça-feira"
    "wed" -> "Quarta-feira"
    "thu" -> "Quinta-feira"
    "fri" -> "Sexta-feira"
    "sat" -> "Sábado"
    "sun" -> "Domingo"
    other -> other
  }
}

pub fn run_status_label(status: String) -> String {
  case status {
    "ok" -> "Concluída"
    "error" -> "Erro"
    "running" -> "Em execução"
    "partial" -> "Parcial"
    "skipped" -> "Não executada: já estava em execução"
    other -> other
  }
}

fn status_badge(status: Option(String)) -> Element(Msg) {
  case status {
    None -> badge.view(badge.Neutral, "Nunca executada")
    Some("ok") -> badge.view(badge.Positive, run_status_label("ok"))
    Some("error") -> badge.view(badge.Critical, run_status_label("error"))
    Some(other) -> badge.view(badge.Info, run_status_label(other))
  }
}

fn optional_datetime(value: Option(String)) -> String {
  case value {
    Some(at) -> format.format_datetime(at)
    None -> "—"
  }
}

fn render_routines_section(model: Model) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-1"),
      attribute.aria_labelledby("system-routines-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("system-routines-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Rotinas")],
        ),
        html.span([attribute.class("type-meta")], [
          element.text(
            "Rodam no serviço, nos horários abaixo. Não chamam IA nem movimentam dinheiro.",
          ),
        ]),
      ]),
      render_run_result(model.run_result),
      case model.routines {
        NotAsked -> element.none()
        Loading -> common.loading_state("rotinas")
        Failed(err) ->
          common.error_state("Erro ao carregar as rotinas", err, Retry)
        Loaded(resp) ->
          case resp.items {
            [] ->
              html.p([attribute.class("type-meta")], [
                element.text("Nenhuma rotina cadastrada."),
              ])
            items ->
              html.div([attribute.class("pfip-table-scroll")], [
                html.table([attribute.class("pfip-table")], [
                  html.caption([], [
                    element.text("Rotinas determinísticas e a última execução"),
                  ]),
                  html.thead([], [
                    html.tr([], [
                      html.th([attribute.scope("col")], [element.text("Rotina")]),
                      html.th([attribute.scope("col")], [element.text("Agenda")]),
                      html.th([attribute.scope("col")], [
                        element.text("Última execução"),
                      ]),
                      html.th([attribute.scope("col")], [
                        element.text("Resultado"),
                      ]),
                      html.th([attribute.scope("col")], [
                        element.text("Próxima"),
                      ]),
                      html.th([attribute.scope("col")], [element.text("Ação")]),
                    ]),
                  ]),
                  html.tbody(
                    [],
                    list.map(items, fn(r) { render_routine_row(r, model) }),
                  ),
                ]),
              ])
          }
      },
    ],
  )
}

fn render_routine_row(r: RoutineItem, model: Model) -> Element(Msg) {
  let state = case model.running_routine, model.run_result {
    Some(name), _ if name == r.name -> controls.Pending
    _, Some(Error(#(name, _))) if name == r.name -> controls.Failed
    _, Some(Ok(report)) if report.routine == r.name ->
      case report.status, model.show_run_success {
        "ok", True -> controls.Success
        "ok", False -> controls.Idle
        _, _ -> controls.Failed
      }
    _, _ -> controls.Idle
  }
  let attempts = case r.attempts {
    Some(n) if n > 1 -> [
      html.span([attribute.class("type-meta")], [
        element.text(int.to_string(n) <> " tentativas"),
      ]),
    ]
    _ -> []
  }
  let failing = case r.failing_since {
    Some(at) -> [
      badge.view(
        badge.Critical,
        "Falhando desde " <> format.format_datetime(at),
      ),
    ]
    None -> []
  }
  let error = case r.last_error {
    Some(text) if r.last_status == Some("error") -> [
      html.span([attribute.class("type-meta")], [element.text(text)]),
    ]
    _ -> []
  }
  html.tr([], [
    html.td([], [
      html.span([attribute.class("type-ui-bold")], [
        element.text(routine_label(r.name)),
      ]),
      html.br([]),
      html.code([attribute.class("type-meta")], [element.text(r.name)]),
    ]),
    html.td([], [
      element.text(schedule_label(r.schedule)),
      case r.enabled {
        True -> element.none()
        False -> badge.view(badge.Neutral, "Desligada")
      },
    ]),
    html.td([], [element.text(optional_datetime(r.last_run_at))]),
    html.td(
      [],
      list.flatten([[status_badge(r.last_status)], failing, attempts, error]),
    ),
    html.td([], [element.text(optional_datetime(r.next_run_at))]),
    html.td([], [
      controls.button(controls.Secondary)
      |> controls.compact
      |> controls.action(
        state,
        "Executar agora",
        "Executando…",
        "Concluída",
        case model.run_result {
          Some(Ok(report)) if report.status == "skipped" ->
            "Já em execução. Repetir"
          _ -> "Falhou. Tentar de novo"
        },
        RunRoutine(r.name),
        option.is_some(model.running_routine) && state != controls.Pending,
        [attribute.aria_label("Executar agora: " <> routine_label(r.name))],
      ),
    ]),
  ])
}

/// Portuguese name of a routine summary entry; an unknown key is kept as is.
pub fn summary_label(key: String) -> String {
  case key {
    "as_of" -> "Data de referência"
    "evaluated" -> "Avaliou"
    "assessment_rows" -> "Linhas de apuração"
    "reason" -> "Motivo"
    "conditions" -> "Condições encontradas"
    "created" -> "Alertas criados"
    "refreshed" -> "Atualizados"
    "escalated" -> "Agravados"
    "reopened" -> "Reabertos"
    "resolved" -> "Resolvidos"
    "notifications_queued" -> "Avisos na fila"
    "attempts" -> "Tentativas"
    "skipped" -> "Pulada"
    "mode" -> "Modo"
    "assets_requested" -> "Ativos consultados"
    "prices_saved" -> "Cotações gravadas"
    "fx_rates_saved" -> "Câmbios gravados"
    "index_values_saved" -> "Índices gravados"
    "holidays_saved" -> "Feriados gravados"
    "snapshots_written" -> "Retratos gravados"
    "latest_date" -> "Data mais recente"
    "backup_created" -> "Backup criado"
    "filename" -> "Arquivo"
    "size_bytes" -> "Tamanho em bytes"
    "encrypted" -> "Cifrado"
    "extra_copy" -> "Cópia extra"
    "created_at" -> "Criado em"
    "integrity_ok" -> "Integridade em ordem"
    "foreign_key_violations" -> "Violações de chave estrangeira"
    "derived_consistent" -> "Tabelas derivadas consistentes"
    "failures_count" -> "Falhas"
    "missing_count" -> "Sem valor"
    "stale_count" -> "Vencidos"
    "warnings_count" -> "Avisos"
    // Fase 8: wallet_sync and coinbase_sync.
    "accounts" -> "Contas"
    "networks_read" -> "Redes lidas"
    "assets_read" -> "Ativos lidos"
    "readings" -> "Leituras gravadas"
    "unreadable" -> "Sem leitura"
    "partial" -> "Leitura parcial"
    "transactions_read" -> "Transações lidas"
    "new_transactions" -> "Transações novas"
    "since" -> "Lido desde"
    "document_id" -> "Documento"
    "skipped_only" -> "Só linhas ignoradas"
    "batch_id" -> "Lote"
    "batch_status" -> "Situação do lote"
    "batch_entries" -> "Lançamentos no lote"
    "auto_commit" -> "Confirmação automática"
    "auto_committed" -> "Confirmado automaticamente"
    "in_review" -> "Lote em conferência"
    "currencies" -> "Moedas lidas"
    "currencies_without_asset" -> "Moedas sem ativo"
    "unreadable_accounts" -> "Contas sem leitura"
    // Fase 9: pluggy_sync.
    "result" -> "Resultado"
    "items" -> "Itens do Meu Pluggy"
    "payment_check" -> "Conferência de pagamento"
    other -> other
  }
}

/// Summary entries of a run, as the platform sent them (counts only), with
/// Portuguese names and dates written as `DD/MM/AAAA`.
pub fn summary_text(summary: List(#(String, String))) -> String {
  summary
  |> list.map(fn(pair) {
    summary_label(pair.0) <> ": " <> summary_value(pair.0, pair.1)
  })
  |> string.join(" · ")
}

/// Formats a summary value; a batch status, a run result and a payment check
/// are codes, shown by their labels.
fn summary_value(key: String, value: String) -> String {
  case key {
    "batch_status" -> common.batch_status_label(value)
    "result" -> run_status_label(value)
    "payment_check" -> payment_check_label(value)
    _ -> format.format_date(value)
  }
}

fn render_run_result(
  result: Option(Result(RoutineRunResponse, #(String, String))),
) -> Element(Msg) {
  let close =
    controls.button(controls.Secondary)
    |> controls.compact
    |> controls.view(
      [
        attribute.type_("button"),
        event.on_click(DismissRunResult),
      ],
      [element.text("Fechar")],
    )
  case result {
    None -> element.none()
    Some(Ok(report)) -> {
      let #(tone, headline) = case report.status {
        "ok" -> #(
          "pfip-notice--positive",
          routine_label(report.routine) <> ": execução concluída.",
        )
        status -> #(
          "pfip-notice--critical",
          routine_label(report.routine)
            <> ": "
            <> string.lowercase(run_status_label(status))
            <> ".",
        )
      }
      let details =
        [
          case report.error {
            Some(err) -> Some(err)
            None -> None
          },
          case report.attempts > 1 {
            True -> Some(int.to_string(report.attempts) <> " tentativas.")
            False -> None
          },
          case report.summary {
            [] -> None
            pairs -> Some("Resumo: " <> summary_text(pairs))
          },
        ]
        |> option.values
      html.div(
        [attribute.class("pfip-notice " <> tone), attribute.role("status")],
        [
          html.div([], [
            html.p([attribute.class("type-ui-bold")], [element.text(headline)]),
            ..list.map(details, fn(line) {
              html.p([attribute.class("type-meta")], [element.text(line)])
            })
          ]),
          close,
        ],
      )
    }
    Some(Error(#(name, message))) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--critical"),
          attribute.role("alert"),
        ],
        [
          html.div([], [
            html.p([attribute.class("type-ui-bold")], [
              element.text(
                routine_label(name) <> ": não foi possível executar agora.",
              ),
            ]),
            html.p([attribute.class("type-meta")], [element.text(message)]),
          ]),
          close,
        ],
      )
  }
}

// ---------------------------------------------------------------------------
// 4. Conexões (Fase 8)
// ---------------------------------------------------------------------------

/// The commands that configure the connections. The screen shows them; it
/// configures nothing (`dashboard.md`).
pub const connection_commands = [
  #(
    "pfip secret set alchemy",
    "Guarda a chave do Alchemy, que lê as redes EVM e a Solana.",
  ),
  #(
    "pfip connect coinbase",
    "Guarda a chave da Coinbase, depois de conferir que ela é só de leitura.",
  ),
  #(
    "pfip connect pluggy",
    "Guarda a credencial do Meu Pluggy, para o Open Finance. O segredo vale 180 dias: depois, gere outro no painel da Pluggy e rode o comando de novo.",
  ),
  #("pfip connect status", "Mostra estas conexões no terminal."),
]

fn render_connections_section(
  connections: Remote(ConnectionListResponse),
) -> Element(Msg) {
  html.section(
    [
      attribute.id(alerts.connections_anchor),
      attribute.class("pfip-section pfip-region pfip-region--delay-1"),
      attribute.aria_labelledby("system-connections-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("system-connections-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Conexões")],
        ),
        html.span([attribute.class("type-meta")], [
          element.text(
            "Só de leitura: leem saldos e operações, e nunca movimentam dinheiro.",
          ),
        ]),
      ]),
      case connections {
        NotAsked -> element.none()
        Loading -> common.loading_state("conexões")
        Failed(err) ->
          common.error_state("Erro ao carregar as conexões", err, Retry)
        Loaded(resp) -> {
          // The Open Finance has its own block (Fase 9): a credential line,
          // then one row per account linked to an item.
          let #(pluggy, others) =
            list.partition(resp.connections, fn(c) { c.kind == "pluggy" })
          case others, pluggy {
            [], [] ->
              html.p([attribute.class("type-meta")], [
                element.text(
                  "Nenhuma conexão: nenhuma carteira com endereço cadastrado, nenhuma chave do Alchemy nem nó configurado, nenhuma conta da Coinbase marcada, nenhuma chave da Coinbase guardada e nenhuma credencial do Meu Pluggy guardada.",
                ),
              ])
            [], _ -> render_pluggy_block(pluggy)
            _, [] -> render_connections_table(others)
            _, _ ->
              html.div([], [
                render_connections_table(others),
                render_pluggy_block(pluggy),
              ])
          }
        }
      },
      render_connection_commands(),
    ],
  )
}

fn render_connections_table(items: List(ConnectionItem)) -> Element(Msg) {
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text("Conexões só de leitura e a última execução da rotina"),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Conexão")]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
          html.th([attribute.scope("col")], [
            element.text("Redes e provedores"),
          ]),
          html.th([attribute.scope("col")], [
            element.text("Permissões da chave"),
          ]),
          html.th([attribute.scope("col")], [
            element.text("Confirmação automática"),
          ]),
          html.th([attribute.scope("col")], [element.text("Última execução")]),
          html.th([attribute.scope("col")], [element.text("Alertas abertos")]),
        ]),
      ]),
      html.tbody([], list.map(items, render_connection_row)),
    ]),
  ])
}

fn not_applicable() -> Element(Msg) {
  html.span([attribute.aria_label("Não se aplica")], [element.text("—")])
}

fn yes_no(value: Bool) -> String {
  case value {
    True -> "sim"
    False -> "não"
  }
}

/// The command that configures what a connection lacks.
fn missing_configuration_command(kind: String) -> String {
  case kind {
    "coinbase" -> "pfip connect coinbase"
    "pluggy" -> "pfip connect pluggy"
    _ -> "pfip secret set alchemy"
  }
}

fn render_connection_row(c: ConnectionItem) -> Element(Msg) {
  let account = case c.account_id, c.account_name {
    Some(id), name ->
      html.a(
        [
          attribute.href(
            route.to_href(route.AccountDetail(
              account_id: id,
              tab: route.default_account_tab,
            )),
          ),
          attribute.class("pfip-link"),
        ],
        [element.text(option.unwrap(name, "Conta " <> int.to_string(id)))],
      )
    None, _ ->
      html.span([attribute.class("type-meta")], [
        element.text(case c.kind {
          "wallet" -> "Provedor configurado, sem carteira cadastrada"
          _ -> "Chave guardada, sem conta marcada com sync"
        }),
      ])
  }

  let situation = case c.configured {
    True -> [badge.view(badge.Positive, "Configurada")]
    False -> [
      badge.view(badge.Warning, "Não configurada"),
      html.br([]),
      html.code([attribute.class("type-meta")], [
        element.text(missing_configuration_command(c.kind)),
      ]),
    ]
  }

  let networks = case c.kind, c.networks {
    "wallet", [] ->
      html.span([attribute.class("type-meta")], [
        element.text("Nenhuma rede cadastrada"),
      ])
    "wallet", networks ->
      html.ul(
        [attribute.class("pfip-plain-list")],
        list.map(networks, fn(n) {
          html.li([], [
            html.span([attribute.class("type-ui-bold")], [
              element.text(common.network_label(n.network)),
            ]),
            case n.provider {
              Some(provider) ->
                html.span([], [
                  element.text(common.chain_provider_label(provider)),
                ])
              None -> badge.view(badge.Warning, "Sem provedor")
            },
          ])
        }),
      )
    _, _ -> not_applicable()
  }

  let permissions = case c.kind, c.permissions {
    "coinbase", Some(p) ->
      html.div([], [
        html.span([], [
          element.text(
            "Ver: "
            <> yes_no(p.can_view)
            <> " · Negociar: "
            <> yes_no(p.can_trade)
            <> " · Transferir: "
            <> yes_no(p.can_transfer),
          ),
        ]),
        case p.can_trade || p.can_transfer {
          True -> badge.view(badge.Critical, "Chave não é só de leitura")
          False -> element.none()
        },
        html.div([attribute.class("type-meta")], [
          element.text(
            "Verificadas em " <> format.format_datetime(p.checked_at),
          ),
        ]),
      ])
    "coinbase", None ->
      html.span([attribute.class("type-meta")], [
        element.text("Ainda não verificadas"),
      ])
    _, _ -> not_applicable()
  }

  let auto_commit = case c.auto_commit {
    Some(True) -> element.text("Ligada")
    Some(False) -> element.text("Desligada")
    None -> not_applicable()
  }

  let last_run = render_last_run(c.last_run)

  html.tr([], [
    html.th([attribute.scope("row")], [
      html.span([attribute.class("type-ui-bold")], [
        element.text(common.connection_kind_label(c.kind)),
      ]),
      html.br([]),
      account,
    ]),
    html.td([], situation),
    html.td([], [networks]),
    html.td([], [permissions]),
    html.td([], [auto_commit]),
    html.td([], [last_run]),
    html.td([], [render_open_alerts(c)]),
  ])
}

/// The routine's last run: status, when and the summary counts.
fn render_last_run(run: Option(ConnectionLastRun)) -> Element(Msg) {
  case run {
    None -> status_badge(None)
    Some(run) ->
      html.div([], [
        status_badge(Some(run.status)),
        html.div([attribute.class("type-meta")], [
          element.text(
            format.format_datetime(option.unwrap(
              run.finished_at,
              run.started_at,
            )),
          ),
        ]),
        case run.summary {
          [] -> element.none()
          pairs ->
            html.div([attribute.class("type-meta")], [
              element.text(summary_text(pairs)),
            ])
        },
      ])
  }
}

fn render_open_alerts(c: ConnectionItem) -> Element(Msg) {
  let line = fn(kind: String, count: Int) {
    case count {
      0 -> Error(Nil)
      n ->
        Ok(
          html.li([], [
            html.a(
              [
                attribute.href(
                  route.to_href(route.Alerts(
                    tab: route.default_alerts_tab,
                    severity: None,
                    kind: Some(kind),
                  )),
                ),
                attribute.class("pfip-link"),
              ],
              [
                element.text(
                  alerts.kind_label(kind) <> ": " <> int.to_string(n),
                ),
              ],
            ),
          ]),
        )
    }
  }
  case
    [
      line("wallet_mismatch", c.open_alerts.wallet_mismatch),
      line("batch_review", c.open_alerts.batch_review),
      line("connection_attention", c.open_alerts.connection_attention),
    ]
    |> result.values
  {
    [] -> element.text("Nenhum")
    items -> html.ul([attribute.class("pfip-plain-list")], items)
  }
}

// ---------------------------------------------------------------------------
// 4.1 Open Finance (Fase 9)
// ---------------------------------------------------------------------------

/// Short label of the payment check of the Pluggy credential
/// (`fase-9-open-finance.md`, 2.1).
pub fn payment_check_label(check: String) -> String {
  case check {
    "payments_not_allowed" -> "Sem iniciação de pagamento"
    "no_check" -> "Sem consulta que confira"
    "payments_allowed" -> "Pagamento habilitado"
    other -> other
  }
}

/// What the payment check means, in full.
pub fn payment_check_text(check: String) -> String {
  case check {
    "payments_not_allowed" ->
      "A Pluggy recusou a consulta de pagamentos: a aplicação não inicia pagamento."
    "no_check" ->
      "A API não tem consulta só de leitura que confira o pagamento; vale a confirmação por escrito da Pluggy."
    "payments_allowed" ->
      "A aplicação pode iniciar pagamento: a credencial fica barrada e a rotina não lê nada."
    _ -> ""
  }
}

fn payment_check_badge(check: String) -> Element(Msg) {
  let tone = case check {
    "payments_not_allowed" -> badge.Positive
    "no_check" -> badge.Info
    "payments_allowed" -> badge.Critical
    _ -> badge.Neutral
  }
  badge.view(tone, payment_check_label(check))
}

/// Portuguese name of the `status` of a Meu Pluggy item; an unknown code is
/// shown as is.
pub fn pluggy_item_status_label(status: String) -> String {
  case status {
    "UPDATED" -> "Atualizado"
    "UPDATING" -> "Atualizando no Meu Pluggy"
    "LOGIN_ERROR" -> "Erro de acesso à instituição"
    "OUTDATED" -> "Desatualizado"
    "WAITING_USER_INPUT" -> "Aguardando ação no Meu Pluggy"
    other -> other
  }
}

/// Portuguese name of the `executionStatus` of a Meu Pluggy item.
pub fn pluggy_execution_status_label(status: String) -> String {
  case status {
    "SUCCESS" -> "Sucesso"
    "PARTIAL_SUCCESS" -> "Sucesso parcial"
    other -> other
  }
}

/// What `pluggy_sync` did with an item at its last run.
pub fn pluggy_outcome_label(outcome: String) -> String {
  case outcome {
    "read" -> "Lido"
    "partial" -> "Leitura parcial"
    "waiting" -> "Aguardando o Meu Pluggy atualizar"
    "attention" -> "Precisa de ação no Meu Pluggy"
    "error" -> "Erro na leitura"
    "error_transient" -> "Falha passageira: tenta de novo na próxima execução"
    "budget_exhausted" -> "Teto mensal de chamadas atingido"
    other -> other
  }
}

fn pluggy_outcome_badge(outcome: String) -> Element(Msg) {
  let tone = case outcome {
    "read" -> badge.Positive
    "partial" | "waiting" -> badge.Info
    "attention" | "error_transient" | "budget_exhausted" -> badge.Warning
    "error" -> badge.Critical
    _ -> badge.Neutral
  }
  badge.view(tone, pluggy_outcome_label(outcome))
}

fn days_label(days: Int) -> String {
  case days {
    1 -> "1 dia"
    n -> int.to_string(n) <> " dias"
  }
}

/// When the credential was registered and its age, as the platform sent them.
pub fn pluggy_secret_age_text(
  registered_on: Option(String),
  age_days: Option(Int),
) -> String {
  let validity = " O segredo vale 180 dias."
  case registered_on, age_days {
    Some(on), Some(age) ->
      "Cadastrada em "
      <> format.format_date(on)
      <> ", há "
      <> days_label(age)
      <> "."
      <> validity
    Some(on), None ->
      "Cadastrada em " <> format.format_date(on) <> "." <> validity
    None, _ -> "Data do cadastro não registrada." <> validity
  }
}

/// The Open Finance block: the credential line, then one row per account
/// linked to a Meu Pluggy item, without the item id
/// (`fase-9-open-finance.md`, 3.5). The platform repeats the credential on
/// every entry; the first one is shown.
fn render_pluggy_block(items: List(ConnectionItem)) -> Element(Msg) {
  case items {
    [] -> element.none()
    [first, ..] -> {
      let linked = list.filter(items, fn(c) { option.is_some(c.account_id) })
      html.div([attribute.class("pfip-subsection")], [
        html.h3([attribute.class("type-subsection-title")], [
          element.text(common.connection_kind_label("pluggy")),
        ]),
        render_pluggy_credential(first, linked == []),
        case linked {
          [] ->
            html.p([attribute.class("type-meta")], [
              element.text(
                "Nenhuma conta ligada a um item do Meu Pluggy. Ligar cada conta ao seu item é pela IA, com account_upsert, em external_refs.pluggy.",
              ),
            ])
          rows -> render_pluggy_table(rows)
        },
      ])
    }
  }
}

fn credential_row(label: String, value: List(Element(Msg))) -> Element(Msg) {
  html.li([], [
    html.span([attribute.class("type-ui-bold")], [element.text(label <> ": ")]),
    ..value
  ])
}

fn render_pluggy_credential(
  c: ConnectionItem,
  without_account: Bool,
) -> Element(Msg) {
  let configured = case c.configured {
    True -> [badge.view(badge.Positive, "Configurada")]
    False -> [
      badge.view(badge.Warning, "Não configurada"),
      html.code([attribute.class("type-meta")], [
        element.text(missing_configuration_command("pluggy")),
      ]),
    ]
  }
  let #(registered_on, age_days, check, checked_at) = case c.pluggy {
    Some(p) -> #(
      p.secret_registered_on,
      p.secret_age_days,
      p.payment_check,
      p.payment_checked_at,
    )
    None -> #(None, None, None, None)
  }
  let payment = case check {
    None -> [
      html.span([attribute.class("type-meta")], [
        element.text("Ainda não feita."),
      ]),
    ]
    Some(code) -> [
      payment_check_badge(code),
      html.span([attribute.class("type-meta")], [
        element.text(payment_check_text(code)),
      ]),
      case checked_at {
        Some(at) ->
          html.span([attribute.class("type-meta")], [
            element.text("Conferida em " <> format.format_datetime(at) <> "."),
          ])
        None -> element.none()
      },
    ]
  }
  let alerts_row = case without_account {
    True -> [credential_row("Alertas abertos", [render_open_alerts(c)])]
    False -> []
  }
  html.ul([attribute.class("pfip-plain-list")], [
    credential_row("Credencial", configured),
    credential_row("Cadastro", [
      html.span([], [
        element.text(pluggy_secret_age_text(registered_on, age_days)),
      ]),
    ]),
    credential_row("Conferência de pagamento", payment),
    credential_row("Última execução de " <> routine_label("pluggy_sync"), [
      render_last_run(c.last_run),
    ]),
    ..alerts_row
  ])
}

fn render_pluggy_table(items: List(ConnectionItem)) -> Element(Msg) {
  html.div([], [render_pluggy_accounts(items), render_unresolved(items)])
}

/// Fase 9, section 2.12: the investments the routine found no asset for, by
/// account. Nothing when every one is linked.
fn render_unresolved(items: List(ConnectionItem)) -> Element(Msg) {
  let groups =
    list.filter_map(items, fn(c) {
      case option.then(c.pluggy, fn(p: PluggyConnectionView) { p.item }) {
        Some(i) ->
          case i.unresolved_investments {
            [] -> Error(Nil)
            list -> Ok(#(c, list))
          }
        None -> Error(Nil)
      }
    })
  case groups {
    [] -> element.none()
    _ ->
      html.div([attribute.class("pfip-subsection")], [
        html.h3([attribute.class("type-subsection-title")], [
          element.text("Investimentos sem ativo"),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "A instituição mostra estes investimentos, e o catálogo não tem um ativo que os resolva. Peça à IA para ligar cada um ao ativo certo. Até lá, a conferência dos ativos da mesma classe nessa conta fica sem leitura.",
          ),
        ]),
        ..list.map(groups, fn(group) {
          let #(c, list) = group
          html.div([], [
            html.h4([attribute.class("type-ui-bold")], [
              element.text(option.unwrap(c.account_name, "Sem conta")),
            ]),
            html.ul(
              [attribute.class("pfip-plain-list")],
              list.map(list, render_unresolved_investment),
            ),
          ])
        })
      ])
  }
}

fn render_unresolved_investment(u: UnresolvedInvestment) -> Element(Msg) {
  let details =
    [
      Some(common.asset_kind_label(u.kind)),
      option.map(u.maturity_date, fn(d) { "vence em " <> format.format_date(d) }),
      option.map(u.issuer, fn(i) { "emissor " <> i }),
      option.map(u.code, fn(c) { "código " <> c }),
    ]
    |> option.values
    |> string.join(" · ")
  html.li([], [
    html.span([], [
      element.text(option.unwrap(u.name, "Investimento sem nome")),
    ]),
    html.span([attribute.class("type-meta")], [element.text(" — " <> details)]),
  ])
}

fn render_pluggy_accounts(items: List(ConnectionItem)) -> Element(Msg) {
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text("Contas ligadas a um item do Meu Pluggy"),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Conta")]),
          html.th([attribute.scope("col")], [element.text("Situação do item")]),
          html.th([attribute.scope("col")], [
            element.text("Última atualização"),
          ]),
          html.th([attribute.scope("col")], [
            element.text("Autorização vence em"),
          ]),
          html.th([attribute.scope("col")], [
            element.text("Última leitura da rotina"),
          ]),
          html.th([attribute.scope("col")], [
            element.text("Confirmação automática"),
          ]),
          html.th([attribute.scope("col")], [element.text("Alertas abertos")]),
        ]),
      ]),
      html.tbody([], list.map(items, render_pluggy_row)),
    ]),
  ])
}

fn render_pluggy_row(c: ConnectionItem) -> Element(Msg) {
  let account = case c.account_id {
    Some(id) ->
      html.a(
        [
          attribute.href(
            route.to_href(route.AccountDetail(
              account_id: id,
              tab: route.default_account_tab,
            )),
          ),
          attribute.class("pfip-link"),
        ],
        [
          element.text(option.unwrap(
            c.account_name,
            "Conta " <> int.to_string(id),
          )),
        ],
      )
    None -> not_applicable()
  }
  let item = option.then(c.pluggy, fn(p: PluggyConnectionView) { p.item })
  let auto_commit = case c.auto_commit {
    Some(True) -> element.text("Ligada")
    Some(False) -> element.text("Desligada")
    None -> not_applicable()
  }
  let cells = case item {
    None -> [
      html.td([attribute.colspan(4)], [
        html.span([attribute.class("type-meta")], [
          element.text(
            "Ainda não lido pela rotina. A próxima execução de "
            <> routine_label("pluggy_sync")
            <> " lê o item.",
          ),
        ]),
      ]),
    ]
    Some(i) -> pluggy_item_cells(i)
  }
  html.tr([], [
    html.th([attribute.scope("row")], [account]),
    ..list.append(cells, [
      html.td([], [auto_commit]),
      html.td([], [render_open_alerts(c)]),
    ])
  ])
}

fn optional_text(
  value: Option(String),
  render: fn(String) -> String,
) -> Element(Msg) {
  case value {
    Some(v) -> element.text(render(v))
    None -> not_applicable()
  }
}

fn pluggy_item_cells(i: PluggyItemView) -> List(Element(Msg)) {
  let status =
    [
      Some(
        html.span([attribute.class("type-ui-bold")], [
          element.text(case i.item_status {
            Some(code) -> pluggy_item_status_label(code)
            None -> "Não lido"
          }),
        ]),
      ),
      option.map(i.execution_status, fn(code) {
        html.div([attribute.class("type-meta")], [
          element.text("Execução: " <> pluggy_execution_status_label(code)),
        ])
      }),
      option.map(i.error_code, fn(code) {
        html.div([attribute.class("type-meta")], [
          element.text("Código do erro: " <> code),
        ])
      }),
    ]
    |> option.values
  [
    html.td([], status),
    html.td([], [optional_text(i.last_updated_at, format.format_datetime)]),
    html.td([], [optional_text(i.consent_expires_at, format.format_date)]),
    html.td([], [
      pluggy_outcome_badge(i.outcome),
      html.div([attribute.class("type-meta")], [
        element.text("Vista em " <> format.format_datetime(i.checked_at)),
      ]),
    ]),
  ]
}

fn render_connection_commands() -> Element(Msg) {
  html.div([attribute.class("pfip-subsection")], [
    html.h3([attribute.class("type-subsection-title")], [
      element.text("Como configurar"),
    ]),
    html.p([attribute.class("type-meta")], [
      element.text(
        "Configurar é pela linha de comando, no computador onde o serviço roda. Cadastrar os endereços da carteira, ligar uma conta ao seu item do Meu Pluggy e ligar a confirmação automática é pela IA, com account_upsert.",
      ),
    ]),
    html.ul(
      [attribute.class("pfip-plain-list")],
      list.map(connection_commands, fn(pair) {
        html.li([], [
          html.code([], [element.text(pair.0)]),
          html.span([attribute.class("type-meta")], [element.text(pair.1)]),
        ])
      }),
    ),
  ])
}

// ---------------------------------------------------------------------------
// 5. Sessão e versões + Encerrar sessão
// ---------------------------------------------------------------------------

fn render_session_and_versions_section(
  session: Option(SessionInfo),
  model: Model,
  discreet: Bool,
) -> Element(Msg) {
  let info_list = case session {
    None ->
      html.p([attribute.class("type-meta")], [
        element.text("Dados da sessão indisponíveis."),
      ])
    Some(s) ->
      html.dl([attribute.class("pfip-kv-list")], [
        kv("Plataforma PFIP", "v" <> s.platform_version),
        kv("Banco de dados", "FerrousDB " <> s.ferrousdb_version),
        database_size_row(model.database_file),
        database_path_row(model, discreet),
        kv("Versão do esquema", "v" <> int.to_string(s.schema_version)),
        kv("Autor da sessão", s.actor),
        kv("Sessão iniciada em", format.format_datetime(s.created_at)),
        kv("Validade da sessão", format.format_datetime(s.expires_at)),
      ])
  }

  let error_node = case model.logout_error {
    Some(err) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--critical"),
          attribute.role("alert"),
        ],
        [element.text(err)],
      )
    None -> element.none()
  }

  controls.card_as(
    html.section,
    "pfip-info-card pfip-region pfip-region--delay-2",
    [
      attribute.aria_labelledby("system-versions-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("system-versions-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Sessão e versões")],
        ),
        controls.button(controls.Danger)
          |> controls.compact
          |> controls.view(
            [
              attribute.type_("button"),
              attribute.disabled(model.logging_out),
              event.on_click(ClickLogout),
            ],
            [
              element.text(case model.logging_out {
                True -> "Encerrando…"
                False -> "Encerrar sessão"
              }),
            ],
          ),
      ]),
      error_node,
      info_list,
    ],
  )
}

fn database_size_row(file: Remote(DatabaseFile)) -> Element(Msg) {
  let size = case file {
    Loaded(DatabaseFile(size_mb: Some(mb), ..)) ->
      format.format_quantity(mb, False) <> " MB"
    Loading -> "Carregando…"
    _ -> "Indisponível"
  }
  kv("Tamanho do banco", size)
}

fn database_path_row(model: Model, discreet: Bool) -> Element(Msg) {
  let label = "Caminho do banco"
  case discreet, model.database_file {
    True, _ -> kv(label, "•••")
    False, Loaded(DatabaseFile(path: Some(path), ..)) ->
      kv_content(label, [
        html.div([attribute.class("pfip-database-path")], [
          html.code([], [element.text(path)]),
          controls.button(controls.Secondary)
            |> controls.compact
            |> controls.action(
              clipboard.state(model.clipboard, Nil),
              "Copiar caminho",
              "Copiando…",
              "Caminho copiado",
              "Falha ao copiar. Tentar de novo",
              Clipboard(clipboard.Copy(Nil, path)),
              False,
              [],
            ),
          case clipboard.state(model.clipboard, Nil) {
            controls.Failed ->
              html.span([attribute.role("alert")], [
                element.text(
                  "Não foi possível copiar. Selecione o caminho e copie manualmente.",
                ),
              ])
            _ -> element.none()
          },
        ]),
      ])
    False, Loading -> kv(label, "Carregando…")
    False, _ -> kv(label, "Indisponível")
  }
}

fn kv(label: String, value: String) -> Element(Msg) {
  kv_content(label, [element.text(value)])
}

fn kv_content(label: String, content: List(Element(Msg))) -> Element(Msg) {
  html.div([attribute.class("pfip-kv-row")], [
    html.dt([attribute.class("type-meta-bold")], [element.text(label)]),
    html.dd([attribute.class("type-ui")], content),
  ])
}

fn fetch_all() -> Effect(Msg) {
  effect.batch([
    client.get_database_file(GotDatabaseFile),
    client.get_data_quality(GotDataQuality),
    client.list_allocation_classes(GotAllocationClasses),
    client.list_routines(GotRoutines),
    client.list_connections(GotConnections),
  ])
}
