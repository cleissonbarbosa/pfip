//// Alerts screen (`/alerts` — Alertas · Fase 5).
////
//// Per `fase-5-rotinas-e-avisos.md` (3.4) and `docs/interface/dashboard.md`:
//// - Tabs **Abertos** (`open` and `seen`) and **Histórico** (`dismissed` and
////   `resolved`), filters by severity and kind (synced to the URL), ordered by
////   severity and date as the platform returns them.
//// - Each alert shows title, text, subject with a link to its screen, and since
////   when it exists. Money from `data` is hidden in the discreet mode.
//// - **Marcar como visto** and **Dispensar** (`alert_ack`), with an optional reason.
//// - Fase 9: `connection_attention` with the label of its reason, its subject
////   (the linked account, or the Pluggy credential) and the link to Sistema →
////   Conexões.

import api/client
import api/types.{
  type AlertAckResponse, type AlertItem, type AlertListResponse,
  type AlertSubject,
}
import format
import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import page/common
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import route
import ui/badge
import ui/controls
import ui/dialog
import ui/icons

/// The `alert_ack` dialog: `action` is `seen` or `dismissed`.
pub type AckModal {
  AckModal(
    alert: AlertItem,
    action: String,
    reason: String,
    submit_error: Option(String),
    submitting: Bool,
  )
}

pub type Model {
  Model(
    tab: String,
    severity: Option(String),
    kind: Option(String),
    alerts: Remote(AlertListResponse),
    reloading: Bool,
    more: Remote(Nil),
    modal: Option(AckModal),
    notice: Option(String),
  )
}

pub type Msg {
  GotAlerts(Result(AlertListResponse, ApiError))
  LoadMore
  GotMore(route.Route, String, Result(AlertListResponse, ApiError))
  ResetMore(route.Route, Option(String))
  SelectTab(String)
  SetSeverity(String)
  SetKind(String)
  OpenAck(AlertItem, String)
  CloseAck
  /// A press outside the dialog: it stays open, with what was typed.
  DialogKeptOpen
  AckReasonInput(String)
  ConfirmAck
  GotAckResult(Result(AlertAckResponse, ApiError))
  Retry
}

/// Severities offered by the filter, highest first.
pub const severity_options = [
  #("", "Todas as severidades"),
  #("urgent", "Urgente"),
  #("attention", "Atenção"),
  #("info", "Informação"),
]

/// Kinds offered by the filter (Phases 5 to 9).
pub const kind_options = [
  #("", "Todos os tipos"),
  #("allocation_drift", "Desvio de alocação"),
  #("stale_valuation", "Valor vencido"),
  #("missing_price", "Sem valor"),
  #("maturity", "Vencimento"),
  #("month_close", "Fechamento do mês"),
  #("concentration_limit", "Concentração acima do teto"),
  #("fgc_limit", "Acima do limite do FGC"),
  #("reserve_shortfall", "Reserva insuficiente"),
  #("sharp_drop", "Queda acentuada"),
  #("routine_failed", "Rotina com falha"),
  #("integrity", "Integridade"),
  #("darf_due", "DARF a pagar"),
  #("wallet_mismatch", "Saldo diferente na rede"),
  #("batch_review", "Lote em conferência"),
  #("connection_attention", "Atenção à conexão"),
]

/// Portuguese label of the reason of a `connection_attention` alert
/// (`data.reason`, `fase-9-open-finance.md`, 2.8); an unknown code is kept.
pub fn connection_reason_label(reason: String) -> String {
  case reason {
    "consent_expiring" -> "Autorização perto de vencer"
    "item_error" -> "Conexão com erro no Meu Pluggy"
    "stale_item" -> "Dados parados no Meu Pluggy"
    "secret_expiring" -> "Segredo da Pluggy perto de vencer"
    other -> other
  }
}

/// Anchor of the Conexões section of Sistema.
pub const connections_anchor = "system-connections"

/// Sistema → Conexões, where the connections are listed.
pub fn connections_href() -> String {
  route.to_href(route.System) <> "#" <> connections_anchor
}

pub fn init(
  tab: String,
  severity: Option(String),
  kind: Option(String),
) -> #(Model, Effect(Msg)) {
  let model =
    Model(
      tab: tab,
      severity: severity,
      kind: kind,
      alerts: Loading,
      reloading: False,
      more: NotAsked,
      modal: None,
      notice: None,
    )
  #(model, fetch(model))
}

pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(Model(..model, reloading: True, more: NotAsked), fetch(model))
}

pub fn current_route(model: Model) -> route.Route {
  route.Alerts(tab: model.tab, severity: model.severity, kind: model.kind)
}

/// Applies a URL change (back/forward, a link) to the open screen.
pub fn sync_route(
  model: Model,
  tab: String,
  severity: Option(String),
  kind: Option(String),
) -> #(Model, Effect(Msg)) {
  case tab == model.tab && severity == model.severity && kind == model.kind {
    True -> #(model, effect.none())
    False -> {
      let next =
        Model(
          ..model,
          tab: tab,
          severity: severity,
          kind: kind,
          alerts: Loading,
        )
      #(next, fetch(next))
    }
  }
}

/// Statuses listed by each tab.
pub fn tab_statuses(tab: String) -> List(String) {
  case tab {
    "history" -> ["dismissed", "resolved"]
    _ -> []
  }
}

fn fetch(model: Model) -> Effect(Msg) {
  client.list_alerts(
    tab_statuses(model.tab),
    model.severity,
    model.kind,
    Some(200),
    None,
    GotAlerts,
  )
}

fn non_empty(raw: String) -> Option(String) {
  case string.trim(raw) {
    "" -> None
    v -> Some(v)
  }
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotAlerts(Ok(resp)) -> #(
      Model(..model, alerts: Loaded(resp), reloading: False, more: NotAsked),
      effect.none(),
    )
    GotAlerts(Error(err)) -> #(
      Model(..model, alerts: Failed(err), reloading: False, more: NotAsked),
      effect.none(),
    )
    LoadMore ->
      case model.alerts, model.reloading, model.more {
        Loaded(types.AlertListResponse(page: types.PageInfo(Some(cursor)), ..)),
          False,
          state
          if state != Loading && state != Loaded(Nil)
        -> #(
          Model(..model, more: Loading),
          client.list_alerts(
            tab_statuses(model.tab),
            model.severity,
            model.kind,
            Some(200),
            Some(cursor),
            fn(result) { GotMore(current_route(model), cursor, result) },
          ),
        )
        _, _, _ -> #(model, effect.none())
      }
    // Ignore a page superseded by navigation, new filters or a live refresh.
    GotMore(requested, cursor, result) ->
      case model.alerts, model.more, current_route(model) == requested {
        Loaded(resp), Loading, True if resp.page.next_cursor == Some(cursor) ->
          case result {
            Ok(page) -> #(
              Model(
                ..model,
                more: Loaded(Nil),
                alerts: Loaded(
                  types.AlertListResponse(
                    ..page,
                    items: list.append(resp.items, page.items),
                  ),
                ),
              ),
              controls.reset_after(ResetMore(requested, page.page.next_cursor)),
            )
            Error(err) -> #(Model(..model, more: Failed(err)), effect.none())
          }
        _, _, _ -> #(model, effect.none())
      }
    ResetMore(requested, cursor) ->
      case model.alerts, model.more, current_route(model) == requested {
        Loaded(resp), Loaded(Nil), True if resp.page.next_cursor == cursor -> #(
          Model(..model, more: NotAsked),
          effect.none(),
        )
        _, _, _ -> #(model, effect.none())
      }
    SelectTab(tab) -> {
      let next = Model(..model, tab: tab, alerts: Loading, notice: None)
      #(next, fetch(next))
    }
    SetSeverity(raw) -> {
      let next = Model(..model, severity: non_empty(raw), alerts: Loading)
      #(next, fetch(next))
    }
    SetKind(raw) -> {
      let next = Model(..model, kind: non_empty(raw), alerts: Loading)
      #(next, fetch(next))
    }
    OpenAck(alert, action) -> #(
      Model(
        ..model,
        notice: None,
        modal: Some(AckModal(
          alert: alert,
          action: action,
          reason: "",
          submit_error: None,
          submitting: False,
        )),
      ),
      effect.none(),
    )
    DialogKeptOpen -> #(model, effect.none())
    CloseAck ->
      case model.modal {
        Some(AckModal(submitting: True, ..)) -> #(model, effect.none())
        _ -> #(Model(..model, modal: None), effect.none())
      }
    AckReasonInput(value) -> #(
      Model(
        ..model,
        modal: option.map(model.modal, fn(m) {
          AckModal(..m, reason: value, submit_error: None)
        }),
      ),
      effect.none(),
    )
    ConfirmAck ->
      case model.modal {
        None | Some(AckModal(submitting: True, ..)) -> #(model, effect.none())
        Some(m) -> #(
          Model(
            ..model,
            modal: Some(AckModal(..m, submitting: True, submit_error: None)),
          ),
          client.ack_alert(
            m.alert.id,
            m.action,
            non_empty(m.reason),
            GotAckResult,
          ),
        )
      }
    GotAckResult(Ok(resp)) -> {
      let done = case resp.alert.status {
        "dismissed" -> "Alerta dispensado: " <> resp.alert.title <> "."
        _ -> "Alerta marcado como visto: " <> resp.alert.title <> "."
      }
      #(
        Model(
          ..model,
          modal: None,
          notice: Some(done),
          reloading: True,
          more: NotAsked,
        ),
        fetch(model),
      )
    }
    GotAckResult(Error(err)) -> #(
      Model(
        ..model,
        modal: option.map(model.modal, fn(m) {
          AckModal(..m, submitting: False, submit_error: Some(err.message))
        }),
      ),
      effect.none(),
    )
    Retry -> {
      let next = Model(..model, alerts: Loading)
      #(next, fetch(next))
    }
  }
}

// ---------------------------------------------------------------------------
// Labels and links shared with the bell preview
// ---------------------------------------------------------------------------

pub fn severity_label(severity: String) -> String {
  case severity {
    "urgent" -> "Urgente"
    "attention" -> "Atenção"
    "info" -> "Informação"
    other -> other
  }
}

pub fn severity_badge(severity: String) -> Element(msg) {
  let tone = case severity {
    "urgent" -> badge.Critical
    "attention" -> badge.Warning
    _ -> badge.Info
  }
  badge.view(tone, severity_label(severity))
}

pub fn kind_label(kind: String) -> String {
  case list.key_find(kind_options, kind) {
    Ok(label) if kind != "" -> label
    _ -> kind
  }
}

pub fn status_label(status: String) -> String {
  case status {
    "open" -> "Aberto"
    "seen" -> "Visto"
    "dismissed" -> "Dispensado"
    "resolved" -> "Resolvido"
    other -> other
  }
}

/// The screen of an alert's subject, with the link text.
pub fn subject_link(subject: AlertSubject) -> Option(#(String, String)) {
  case subject.kind {
    "class" -> Some(#(route.to_href(route.Allocation), "Abrir alocação"))
    "account" ->
      case int.parse(subject.reference) {
        Ok(id) ->
          Some(#(
            route.to_href(route.AccountDetail(
              account_id: id,
              tab: route.default_account_tab,
            )),
            "Abrir conta",
          ))
        Error(Nil) -> None
      }
    "asset" ->
      case int.parse(subject.reference) {
        Ok(id) ->
          Some(#(
            route.to_href(route.AssetDetail(
              asset_id: id,
              account_id: None,
              return_to: None,
            )),
            "Abrir posição",
          ))
        Error(Nil) -> None
      }
    "position" ->
      case string.split(subject.reference, ":") {
        [account, asset] ->
          case int.parse(account), int.parse(asset) {
            Ok(account_id), Ok(asset_id) ->
              Some(#(
                route.to_href(route.AssetDetail(
                  asset_id: asset_id,
                  account_id: Some(account_id),
                  return_to: None,
                )),
                "Abrir posição",
              ))
            _, _ -> None
          }
        _ -> None
      }
    "month" ->
      Some(#(
        route.to_href(route.Cashflow(month: Some(subject.reference))),
        "Abrir fluxo de caixa",
      ))
    "routine" | "system" ->
      Some(#(route.to_href(route.System), "Abrir Sistema"))
    // Phase 8 `batch_review`: the batch a connection routine left in review.
    "import_batch" ->
      case int.parse(subject.reference) {
        Ok(id) ->
          Some(#(route.to_href(route.ImportBatchDetail(id)), "Abrir lote"))
        Error(Nil) -> None
      }
    // Phase 6 risk alerts: the issuer and institution open the exposure by
    // that dimension; the portfolio ones (reserva, queda forte) open Risco.
    "issuer" | "institution" ->
      Some(#(
        route.to_href(route.Risk(
          dimension: subject.kind,
          scope: route.default_exposure_scope,
        )),
        "Abrir risco",
      ))
    "portfolio" ->
      Some(#(
        route.to_href(route.Risk(
          dimension: route.default_exposure_dimension,
          scope: route.default_exposure_scope,
        )),
        "Abrir risco",
      ))
    _ -> None
  }
}

/// The screen an alert opens, with the link text. A DARF alert opens Impostos
/// on the DARF's period (its subject is the month `AAAA-MM`); a wallet
/// difference opens the account's detail, where the Conferência na rede block
/// is; a connection alert opens Sistema → Conexões; the others open their
/// subject's screen.
pub fn alert_link(alert: AlertItem) -> Option(#(String, String)) {
  case alert.kind, alert.subject.kind {
    "connection_attention", _ ->
      Some(#(connections_href(), "Abrir Conexões em Sistema"))
    "darf_due", "month" ->
      Some(#(
        route.to_href(route.Tax(
          month: Some(alert.subject.reference),
          year: None,
        )),
        "Abrir impostos",
      ))
    "wallet_mismatch", "account" ->
      case int.parse(alert.subject.reference) {
        Ok(id) ->
          Some(#(
            route.to_href(route.AccountDetail(
              account_id: id,
              tab: route.default_account_tab,
            )),
            "Abrir conferência na rede",
          ))
        Error(Nil) -> None
      }
    _, _ -> subject_link(alert.subject)
  }
}

/// Money kept in `data`, already formatted, or the discreet-mode mask.
fn money_line(
  label: String,
  amount: Option(String),
  discreet: Bool,
) -> Element(msg) {
  case amount {
    None -> element.none()
    Some(raw) -> {
      let text = case discreet {
        True -> "Valor oculto"
        False -> format.format_money(strip_sign(raw), "BRL", False)
      }
      html.span([attribute.class("type-meta")], [
        element.text(label <> ": " <> text),
      ])
    }
  }
}

fn strip_sign(raw: String) -> String {
  case string.starts_with(raw, "-") {
    True -> string.drop_start(raw, 1)
    False -> raw
  }
}

fn since_label(alert: AlertItem) -> String {
  case alert.resolved_at, alert.dismissed_at, alert.seen_at {
    Some(at), _, _ -> "Resolvido em " <> format.format_datetime(at)
    None, Some(at), _ -> "Dispensado em " <> format.format_datetime(at)
    None, None, Some(at) ->
      "Desde "
      <> format.format_datetime(alert.created_at)
      <> " · visto em "
      <> format.format_datetime(at)
    None, None, None -> "Desde " <> format.format_datetime(alert.created_at)
  }
}

/// A read-only preview: the bell remains a direct link to the full screen.
pub fn preview(response: Remote(AlertListResponse)) -> Element(msg) {
  let content = case response {
    NotAsked | Loading ->
      html.p([attribute.class("type-meta")], [
        element.text("Carregando alertas…"),
      ])
    Failed(_) ->
      html.p([attribute.class("type-meta")], [
        element.text("Não foi possível carregar os alertas."),
      ])
    Loaded(types.AlertListResponse(items: [], ..)) ->
      html.p([attribute.class("type-meta")], [
        element.text("Nenhum alerta aberto."),
      ])
    Loaded(data) ->
      html.ul(
        [attribute.class("pfip-alert-list")],
        list.map(data.items, summary_row),
      )
  }
  html.section([attribute.aria_labelledby("alert-preview-title")], [
    html.h2(
      [
        attribute.id("alert-preview-title"),
        attribute.class("type-section-title"),
      ],
      [
        element.text("Alertas recentes"),
      ],
    ),
    content,
    html.a(
      [
        attribute.class("pfip-link"),
        attribute.href(
          route.to_href(route.Alerts(route.default_alerts_tab, None, None)),
        ),
      ],
      [element.text("Ver todos os alertas")],
    ),
  ])
}

/// A compact alert with its severity and a link to its subject or to Alertas.
fn summary_row(alert: AlertItem) -> Element(msg) {
  let href = case alert_link(alert) {
    Some(#(href, _)) -> href
    None -> route.to_href(route.Alerts(route.default_alerts_tab, None, None))
  }
  html.li([attribute.class("pfip-alert-summary")], [
    severity_badge(alert.severity),
    html.span([attribute.class("type-meta")], [
      element.text(format.format_datetime(alert.updated_at)),
    ]),
    html.a([attribute.class("pfip-link"), attribute.href(href)], [
      element.text(alert.title),
    ]),
  ])
}

/// What a connection alert is about (Fase 9): the account linked to the item,
/// with a link to its detail, or the Pluggy credential, which has no account.
fn connection_subject(alert: AlertItem) -> Element(msg) {
  case alert.kind, alert.subject.kind {
    "connection_attention", "account" -> {
      let name = case alert.subject.label {
        "" -> "Conta " <> alert.subject.reference
        label -> label
      }
      html.p([attribute.class("type-meta")], [
        element.text("Conta ligada: "),
        case int.parse(alert.subject.reference) {
          Ok(id) ->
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
              [element.text(name)],
            )
          Error(Nil) -> element.text(name)
        },
      ])
    }
    "connection_attention", _ -> {
      let name = case alert.subject.label {
        "" -> "Conexão com a Pluggy"
        label -> label
      }
      html.p([attribute.class("type-meta")], [
        element.text(name <> ": a credencial, sem conta ligada."),
      ])
    }
    _, _ -> element.none()
  }
}

/// One alert with its full context and actions.
pub fn alert_row(
  alert: AlertItem,
  discreet: Bool,
  actions: List(Element(msg)),
) -> Element(msg) {
  let subject = case alert_link(alert) {
    Some(#(href, text)) ->
      html.a([attribute.href(href), attribute.class("pfip-link")], [
        element.text(text),
        icons.arrow_up_right(icons.Inline),
      ])
    None -> element.none()
  }
  html.li([attribute.class("pfip-alert-item")], [
    html.div([attribute.class("pfip-alert-item-header")], [
      severity_badge(alert.severity),
      badge.view(badge.Neutral, kind_label(alert.kind)),
      case alert.kind, alert.reason {
        "connection_attention", Some(reason) ->
          badge.view(badge.Neutral, connection_reason_label(reason))
        _, _ -> element.none()
      },
      case alert.status {
        "open" -> element.none()
        status -> badge.view(badge.Neutral, status_label(status))
      },
      html.span([attribute.class("type-meta")], [
        element.text(since_label(alert)),
      ]),
    ]),
    html.h3([attribute.class("type-ui-bold")], [element.text(alert.title)]),
    html.p([attribute.class("type-body")], [element.text(alert.body)]),
    connection_subject(alert),
    money_line("Valor", alert.value_brl, discreet),
    money_line("Diferença para o alvo", alert.deviation_amount_brl, discreet),
    money_line("Saldo a pagar", alert.balance_brl, discreet),
    html.div([attribute.class("pfip-alert-actions")], [subject, ..actions]),
  ])
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

pub fn view(model: Model, display: controls.Display) -> Element(Msg) {
  let discreet = display.discreet
  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [element.text("Alertas")]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "Avisos das rotinas: dado velho, posição sem valor, classe fora da banda, título vencendo, mês por fechar, risco acima dos limites da política, DARF a pagar, saldo na rede diferente do registro, lote de conexão em conferência e rotina falhando.",
          ),
        ]),
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let notice = case model.notice {
    Some(text) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--positive"),
          attribute.role("status"),
        ],
        [icons.check(icons.Inline), html.span([], [element.text(text)])],
      )
    None -> element.none()
  }

  let body = case model.alerts {
    NotAsked -> common.not_asked_state("Alertas", "Aguardando consulta.")
    Loading -> common.loading_state("alertas")
    Failed(err) ->
      common.error_state("Não foi possível carregar os alertas", err, Retry)
    Loaded(resp) -> render_list(model, resp, discreet)
  }

  let selected = case model.tab {
    "history" -> "history"
    _ -> "open"
  }

  html.div([attribute.class("pfip-page-stack")], [
    header,
    controls.tab_panels(
      "Alertas abertos e histórico",
      [#("open", "Abertos"), #("history", "Histórico")],
      selected,
      SelectTab,
      [
        html.div([attribute.class("pfip-page-stack")], [
          render_filters(model, display),
          notice,
          body,
        ]),
      ],
    ),
    case model.modal {
      Some(m) -> render_ack_dialog(m)
      None -> element.none()
    },
  ])
}

fn filter_select(
  label: String,
  options: List(#(String, String)),
  current: String,
  on_input: fn(String) -> Msg,
  display: controls.Display,
) -> Element(Msg) {
  html.div([attribute.class("pfip-filter-field")], [
    controls.select(display, label, options, current, on_input),
  ])
}

fn render_filters(model: Model, display: controls.Display) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-filter-bar"),
      attribute.aria_label("Filtros de alertas"),
    ],
    [
      filter_select(
        "Severidade",
        severity_options,
        option.unwrap(model.severity, ""),
        SetSeverity,
        display,
      ),
      filter_select(
        "Tipo",
        kind_options,
        option.unwrap(model.kind, ""),
        SetKind,
        display,
      ),
    ],
  )
}

/// Counts as the platform sent them, written out.
pub fn counts_line(resp: AlertListResponse) -> String {
  let c = resp.counts
  count_label(c.urgent, "urgente", "urgentes")
  <> ", "
  <> int.to_string(c.attention)
  <> " de atenção, "
  <> count_label(c.info, "informativo", "informativos")
}

fn count_label(n: Int, singular: String, plural: String) -> String {
  case n {
    1 -> "1 " <> singular
    _ -> int.to_string(n) <> " " <> plural
  }
}

fn render_list(
  model: Model,
  resp: AlertListResponse,
  discreet: Bool,
) -> Element(Msg) {
  case resp.items {
    [] ->
      common.empty_state(
        case model.tab {
          "history" -> "Nenhum alerta no histórico"
          _ -> "Nenhum alerta aberto"
        },
        case model.tab {
          "history" ->
            "Alertas dispensados ou resolvidos aparecem aqui, com o filtro escolhido."
          _ ->
            "As rotinas não encontraram nada que mereça atenção com o filtro escolhido."
        },
        None,
      )
    items ->
      html.section(
        [
          attribute.class("pfip-section pfip-region"),
          attribute.aria_labelledby("alerts-list-title"),
        ],
        [
          html.div([attribute.class("pfip-section-header")], [
            html.h2(
              [
                attribute.id("alerts-list-title"),
                attribute.class("type-section-title"),
              ],
              [
                element.text(case model.tab {
                  "history" -> "Histórico"
                  _ -> "Abertos e vistos"
                }),
              ],
            ),
            html.span([attribute.class("type-meta")], [
              element.text(counts_line(resp)),
            ]),
          ]),
          html.ul(
            [attribute.class("pfip-alert-list")],
            list.map(items, fn(alert) {
              alert_row(alert, discreet, row_actions(alert))
            }),
          ),
          case resp.page.next_cursor {
            None -> element.none()
            Some(_) ->
              html.div([attribute.class("pfip-list-more")], [
                controls.button(controls.Secondary)
                |> controls.compact
                |> controls.action(
                  case model.more {
                    NotAsked -> controls.Idle
                    Loading -> controls.Pending
                    Failed(_) -> controls.Failed
                    Loaded(_) -> controls.Success
                  },
                  "Carregar mais",
                  "Carregando…",
                  "Alertas carregados",
                  "Falhou. Tentar de novo",
                  LoadMore,
                  model.reloading,
                  [],
                ),
              ])
          },
        ],
      )
  }
}

fn row_actions(alert: AlertItem) -> List(Element(Msg)) {
  let button = fn(label, action) {
    controls.button(controls.Secondary)
    |> controls.compact
    |> controls.view(
      [
        attribute.type_("button"),
        event.on_click(OpenAck(alert, action)),
      ],
      [element.text(label)],
    )
  }
  case alert.status {
    "open" -> [
      button("Marcar como visto", "seen"),
      button("Dispensar", "dismissed"),
    ]
    "seen" -> [button("Dispensar", "dismissed")]
    _ -> []
  }
}

fn render_ack_dialog(m: AckModal) -> Element(Msg) {
  let #(title, effect_text, confirm) = case m.action {
    "dismissed" -> #(
      "Dispensar alerta",
      "O alerta sai da lista de abertos. Ele volta se a condição piorar e é resolvido sozinho quando a condição deixar de valer.",
      "Dispensar",
    )
    _ -> #(
      "Marcar alerta como visto",
      "O alerta continua na lista, sem contar no sino, até ser resolvido ou dispensado.",
      "Marcar como visto",
    )
  }
  let error_node = case m.submit_error {
    Some(err) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--critical"),
          attribute.role("alert"),
        ],
        [icons.error(icons.Inline), html.span([], [element.text(err)])],
      )
    None -> element.none()
  }
  dialog.modal(
    "pfip-alert-ack-dialog",
    title,
    Some(m.alert.title),
    m.submitting,
    CloseAck,
    DialogKeptOpen,
    [
      html.p([attribute.class("type-body")], [element.text(effect_text)]),
      error_node,
      controls.field(
        id: "pfip-alert-ack-reason",
        label: "Motivo (opcional)",
        hint: Some("Fica gravado na trilha de auditoria."),
        error: None,
        control: fn(aria) {
          controls.textarea(m.reason, [
            attribute.name("reason"),
            attribute.rows(3),
            attribute.disabled(m.submitting),
            event.on_input(AckReasonInput),
            ..aria
          ])
        },
      ),
    ],
    [
      controls.button(controls.Secondary)
        |> controls.view(
          [
            attribute.type_("button"),
            attribute.disabled(m.submitting),
            event.on_click(CloseAck),
          ],
          [element.text("Cancelar")],
        ),
      controls.button(controls.Primary)
        |> controls.action(
          dialog.submit_state(m.submitting, m.submit_error),
          confirm,
          "Gravando…",
          "Alerta atualizado",
          "Falhou. Tentar de novo",
          ConfirmAck,
          False,
          [],
        ),
    ],
  )
}
