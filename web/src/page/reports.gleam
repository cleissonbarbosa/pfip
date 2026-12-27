//// Reports & Decision Journal screen (`/reports` — Relatórios · Fase 3).
////
//// Two URL-persisted tabs (`?tab=reports` | `?tab=decisions`):
//// - **Relatórios**: filter by `kind`, report list, and opaque `.pfip-markdown-reader`
////   rendered via a pure Lustre `html.*` Markdown parser (ZERO raw HTML / XSS-proof),
////   plus linked decisions. Discreet mode hides free-form report Markdown body.
//// - **Diário de decisões**: chronological decision journal with date, title,
////   review date (`review_on`), author, linked report shortcut, and body/context
////   (hidden in discreet mode).

import api/client
import api/types.{
  type DecisionListResponse, type DecisionRecord, type ReportGetResponse,
  type ReportListResponse, type ReportSummary,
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
import route.{type Route}
import ui/badge
import ui/controls
import ui/icons

pub type Model {
  Model(
    tab: String,
    kind_filter: Option(String),
    selected_report_id: Option(Int),
    reports: Remote(ReportListResponse),
    selected_report: Remote(ReportGetResponse),
    decisions: Remote(DecisionListResponse),
    reloading: Bool,
    live_highlight: Bool,
  )
}

pub type Msg {
  GotReports(Result(ReportListResponse, ApiError))
  GotSelectedReport(Result(ReportGetResponse, ApiError))
  GotDecisions(Result(DecisionListResponse, ApiError))
  SelectTab(String)
  SetKindFilter(String)
  SelectReport(Int)
  OpenLinkedReport(Int)
  RetryAll
}

pub fn init(
  tab: String,
  kind_filter: Option(String),
  selected_id: Option(Int),
) -> #(Model, Effect(Msg)) {
  let normalized_tab = normalize_tab(tab)
  let selected_state = case selected_id {
    Some(_) -> Loading
    None -> NotAsked
  }
  let model =
    Model(
      tab: normalized_tab,
      kind_filter: kind_filter,
      selected_report_id: selected_id,
      reports: Loading,
      selected_report: selected_state,
      decisions: Loading,
      reloading: False,
      live_highlight: False,
    )
  let detail_fx = case selected_id {
    Some(id) -> client.get_report(id, GotSelectedReport)
    None -> effect.none()
  }
  #(
    model,
    effect.batch([
      client.list_reports(kind_filter, None, Some(100), GotReports),
      client.list_decisions(Some(100), GotDecisions),
      detail_fx,
    ]),
  )
}

/// Reloads reports, decisions, and currently selected report in place.
pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  let detail_fx = case model.selected_report_id {
    Some(id) -> client.get_report(id, GotSelectedReport)
    None -> effect.none()
  }
  #(
    Model(..model, reloading: True, live_highlight: False),
    effect.batch([
      client.list_reports(model.kind_filter, None, Some(100), GotReports),
      client.list_decisions(Some(100), GotDecisions),
      detail_fx,
    ]),
  )
}

/// Syncs URL-driven tab/filter/selection changes into state.
pub fn sync_route(
  model: Model,
  tab: String,
  kind_filter: Option(String),
  selected_id: Option(Int),
) -> #(Model, Effect(Msg)) {
  let normalized_tab = normalize_tab(tab)
  let kind_changed = kind_filter != model.kind_filter
  let sel_changed = selected_id != model.selected_report_id

  let list_fx = case kind_changed {
    True -> client.list_reports(kind_filter, None, Some(100), GotReports)
    False -> effect.none()
  }
  let detail_fx = case sel_changed, selected_id {
    True, Some(id) -> client.get_report(id, GotSelectedReport)
    _, _ -> effect.none()
  }

  let next_model =
    Model(
      ..model,
      tab: normalized_tab,
      kind_filter: kind_filter,
      selected_report_id: selected_id,
      reports: case kind_changed {
        True -> Loading
        False -> model.reports
      },
      selected_report: case sel_changed, selected_id {
        True, Some(_) -> Loading
        True, None -> NotAsked
        False, _ -> model.selected_report
      },
    )
  #(next_model, effect.batch([list_fx, detail_fx]))
}

/// Canonical URL route for the current tab, kind filter, and selected report.
pub fn current_route(model: Model) -> Route {
  route.Reports(
    tab: model.tab,
    kind: model.kind_filter,
    selected_id: model.selected_report_id,
  )
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotReports(Ok(resp)) -> {
      let #(next_sel_id, next_sel_remote, detail_fx) = case
        model.selected_report_id
      {
        Some(id) -> #(Some(id), model.selected_report, effect.none())
        None ->
          case list.first(resp.items) {
            Ok(first) -> #(
              Some(first.id),
              Loading,
              client.get_report(first.id, GotSelectedReport),
            )
            Error(Nil) -> #(None, NotAsked, effect.none())
          }
      }
      #(
        Model(
          ..model,
          reports: Loaded(resp),
          selected_report_id: next_sel_id,
          selected_report: next_sel_remote,
          reloading: False,
          live_highlight: model.live_highlight || model.reloading,
        ),
        detail_fx,
      )
    }

    GotReports(Error(err)) -> #(
      Model(..model, reports: Failed(err), reloading: False),
      effect.none(),
    )

    GotSelectedReport(Ok(resp)) -> #(
      Model(
        ..model,
        selected_report_id: Some(resp.report.id),
        selected_report: Loaded(resp),
        reloading: False,
      ),
      effect.none(),
    )

    GotSelectedReport(Error(err)) -> #(
      Model(..model, selected_report: Failed(err), reloading: False),
      effect.none(),
    )

    GotDecisions(Ok(resp)) -> #(
      Model(
        ..model,
        decisions: Loaded(resp),
        reloading: False,
        live_highlight: model.live_highlight || model.reloading,
      ),
      effect.none(),
    )

    GotDecisions(Error(err)) -> #(
      Model(..model, decisions: Failed(err), reloading: False),
      effect.none(),
    )

    SelectTab(tab) -> #(Model(..model, tab: normalize_tab(tab)), effect.none())

    SetKindFilter(raw) -> {
      let next_kind = case string.trim(raw) {
        "" -> None
        k -> Some(k)
      }
      #(
        Model(
          ..model,
          kind_filter: next_kind,
          selected_report_id: None,
          selected_report: NotAsked,
          reports: Loading,
        ),
        client.list_reports(next_kind, None, Some(100), GotReports),
      )
    }

    SelectReport(id) -> #(
      Model(..model, selected_report_id: Some(id), selected_report: Loading),
      client.get_report(id, GotSelectedReport),
    )

    OpenLinkedReport(id) -> #(
      Model(
        ..model,
        tab: "reports",
        selected_report_id: Some(id),
        selected_report: Loading,
      ),
      client.get_report(id, GotSelectedReport),
    )

    RetryAll -> {
      let detail_fx = case model.selected_report_id {
        Some(id) -> client.get_report(id, GotSelectedReport)
        None -> effect.none()
      }
      #(
        Model(
          ..model,
          reports: Loading,
          decisions: Loading,
          selected_report: case model.selected_report_id {
            Some(_) -> Loading
            None -> NotAsked
          },
        ),
        effect.batch([
          client.list_reports(model.kind_filter, None, Some(100), GotReports),
          client.list_decisions(Some(100), GotDecisions),
          detail_fx,
        ]),
      )
    }
  }
}

pub fn view(model: Model, display: controls.Display) -> Element(Msg) {
  let discreet = display.discreet
  let highlight_class = case model.live_highlight {
    True -> " pfip-highlight"
    False -> ""
  }

  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [
          element.text("Relatórios"),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "Relatórios registrados pela IA e diário de decisões patrimoniais.",
          ),
        ]),
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let #(selected, tab_content) = case model.tab {
    "decisions" -> #(
      "decisions",
      render_decisions_tab(model, discreet, highlight_class),
    )
    _ -> #(
      "reports",
      render_reports_tab(model, discreet, highlight_class, display),
    )
  }

  html.div([attribute.class("pfip-page-stack")], [
    header,
    controls.tab_panels(
      "Seções de relatórios e decisões",
      [#("reports", "Relatórios"), #("decisions", "Diário de decisões")],
      selected,
      SelectTab,
      [tab_content],
    ),
  ])
}

// ---------------------------------------------------------------------------
// Tab 1: Relatórios (filter + list + opaque safe Markdown reader)
// ---------------------------------------------------------------------------

fn render_reports_tab(
  model: Model,
  discreet: Bool,
  highlight_class: String,
  display: controls.Display,
) -> Element(Msg) {
  let current_kind = option.unwrap(model.kind_filter, "")
  let kind_options = [
    #("", "Todos os tipos"),
    #("monthly_close", "Fechamento mensal"),
    #("risk_review", "Revisão de risco"),
    #("policy_review", "Revisão de política"),
    #("tax_year", "Declaração anual"),
    #("custom", "Relatório personalizado"),
  ]

  let filter_bar =
    html.div([attribute.class("pfip-filter-bar")], [
      html.div([attribute.class("pfip-filter-field")], [
        controls.select(
          display,
          "Tipo de relatório",
          kind_options,
          current_kind,
          SetKindFilter,
        ),
      ]),
    ])

  let body = case model.reports {
    NotAsked ->
      common.not_asked_state(
        "Relatórios",
        "Aguardando consulta dos relatórios gravados.",
      )
    Loading -> common.loading_state("relatórios")
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar os relatórios",
        err,
        RetryAll,
      )
    Loaded(resp) ->
      case resp.items {
        [] ->
          common.empty_state(
            "Nenhum relatório encontrado",
            "Peça à IA um fechamento mensal ou revisão de política para registrar relatórios aqui.",
            None,
          )
        items ->
          html.div([attribute.class("pfip-review-split")], [
            render_reports_list(items, model.selected_report_id),
            render_report_reader(model.selected_report, discreet),
          ])
      }
  }

  html.section(
    [
      attribute.class("pfip-section pfip-region" <> highlight_class),
      attribute.aria_label("Lista e leitor de relatórios"),
    ],
    [filter_bar, body],
  )
}

fn render_reports_list(
  items: List(ReportSummary),
  selected_id: Option(Int),
) -> Element(Msg) {
  let rows =
    list.map(items, fn(item) {
      let is_selected = selected_id == Some(item.id)
      let row_class = case is_selected {
        True -> "pfip-row--selected"
        False -> ""
      }
      let period_text = option.unwrap(item.period, "—")
      html.tr([attribute.class(row_class)], [
        html.td([], [
          html.button(
            [
              attribute.type_("button"),
              attribute.class("pfip-row-select-btn"),
              case is_selected {
                True -> attribute.aria_current("true")
                False -> attribute.none()
              },
              event.on_click(SelectReport(item.id)),
            ],
            [element.text(item.title)],
          ),
        ]),
        html.td([], [
          badge.view(badge.Neutral, common.report_kind_label(item.kind)),
        ]),
        html.td([attribute.class("pfip-num")], [element.text(period_text)]),
        html.td([], [element.text(item.created_by)]),
        html.td([attribute.class("pfip-num")], [
          element.text(format.format_datetime(item.created_at)),
        ]),
      ])
    })

  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text("Relatórios registrados — selecione um título para ler"),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Título")]),
          html.th([attribute.scope("col")], [element.text("Tipo")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Período"),
          ]),
          html.th([attribute.scope("col")], [element.text("Autor")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Data"),
          ]),
        ]),
      ]),
      html.tbody([], rows),
    ]),
  ])
}

fn render_report_reader(
  selected: Remote(ReportGetResponse),
  discreet: Bool,
) -> Element(Msg) {
  case selected {
    NotAsked ->
      controls.card_as(html.article, "pfip-markdown-reader", [], [
        html.p([attribute.class("type-meta")], [
          element.text("Selecione um relatório na lista para abrir a leitura."),
        ]),
      ])
    Loading -> common.loading_state("conteúdo do relatório")
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar o relatório selecionado",
        err,
        RetryAll,
      )
    Loaded(resp) -> {
      let rep = resp.report
      let period_label = case rep.period {
        Some(p) if p != "" -> " · Período " <> p
        _ -> ""
      }

      let body_content = case discreet {
        True ->
          html.div([attribute.class("pfip-discreet-doc-mask")], [
            html.p([attribute.class("type-ui-bold")], [
              element.text("Conteúdo do relatório oculto no modo discreto"),
            ]),
            html.p([attribute.class("type-meta")], [
              element.text(
                "Relatórios em texto livre podem conter valores financeiros absolutos. Desative o modo discreto na barra superior para ler o texto completo.",
              ),
            ]),
          ])
        False ->
          html.div(
            [attribute.class("pfip-page-stack")],
            render_safe_markdown(rep.body),
          )
      }

      let linked_decisions_block = case resp.decisions {
        [] -> element.none()
        decs ->
          html.section([attribute.class("pfip-section")], [
            html.h3([attribute.class("type-section-title")], [
              element.text("Decisões vinculadas"),
            ]),
            html.div(
              [attribute.class("pfip-page-stack")],
              list.map(decs, fn(d) { render_decision_card(d, False, discreet) }),
            ),
          ])
      }

      controls.card_as(
        html.article,
        "pfip-markdown-reader",
        [
          attribute.aria_label("Leitor do relatório " <> rep.title),
        ],
        [
          html.header([attribute.class("pfip-doc-viewer-header")], [
            html.div([attribute.class("pfip-page-header-titles")], [
              html.h2([attribute.class("type-section-title")], [
                element.text(rep.title),
              ]),
              html.p([attribute.class("type-meta")], [
                element.text(
                  "Autor: "
                  <> rep.created_by
                  <> period_label
                  <> " · "
                  <> format.format_datetime(rep.created_at),
                ),
              ]),
            ]),
            badge.view(badge.Info, common.report_kind_label(rep.kind)),
          ]),
          body_content,
          linked_decisions_block,
        ],
      )
    }
  }
}

// ---------------------------------------------------------------------------
// Tab 2: Diário de decisões
// ---------------------------------------------------------------------------

fn render_decisions_tab(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region" <> highlight_class),
      attribute.aria_label("Diário de decisões"),
    ],
    [
      case model.decisions {
        NotAsked ->
          common.not_asked_state(
            "Diário de decisões",
            "Aguardando consulta das decisões registradas.",
          )
        Loading -> common.loading_state("diário de decisões")
        Failed(err) ->
          common.error_state(
            "Não foi possível carregar o diário de decisões",
            err,
            RetryAll,
          )
        Loaded(resp) ->
          case resp.items {
            [] ->
              common.empty_state(
                "Nenhuma decisão registrada",
                "As decisões registradas pela IA (aportes, rebalanceamentos, mudanças de política) aparecerão aqui com contexto e data de revisão.",
                None,
              )
            items ->
              html.div(
                [attribute.class("pfip-page-stack")],
                list.map(items, fn(d) {
                  render_decision_card(d, True, discreet)
                }),
              )
          }
      },
    ],
  )
}

fn render_decision_card(
  d: DecisionRecord,
  show_report_link: Bool,
  discreet: Bool,
) -> Element(Msg) {
  let review_badge = case d.review_on {
    Some(iso) if iso != "" ->
      badge.view(badge.Info, "Revisão em " <> format.format_date(iso))
    _ -> element.none()
  }

  let report_link = case show_report_link, d.report_id {
    True, Some(rid) ->
      controls.button(controls.Secondary)
      |> controls.compact
      |> controls.view(
        [
          attribute.type_("button"),
          event.on_click(OpenLinkedReport(rid)),
        ],
        [
          icons.document(icons.Inline),
          html.span([], [
            element.text("Abrir relatório #" <> int.to_string(rid)),
          ]),
        ],
      )
    _, _ -> element.none()
  }

  let body_and_context = case discreet {
    True ->
      html.div([attribute.class("pfip-discreet-doc-mask")], [
        html.p([attribute.class("type-meta")], [
          element.text("Corpo e contexto da decisão ocultos no modo discreto."),
        ]),
      ])
    False -> {
      let context_pairs = types.json_object_pairs(d.context)
      let context_block = case context_pairs {
        [] -> element.none()
        pairs ->
          html.dl(
            [attribute.class("pfip-kv-list")],
            list.map(pairs, fn(pair) {
              html.div([attribute.class("pfip-kv-row")], [
                html.dt([attribute.class("type-meta-bold")], [
                  element.text(pair.0),
                ]),
                html.dd([attribute.class("type-ui")], [element.text(pair.1)]),
              ])
            }),
          )
      }
      html.div([attribute.class("pfip-page-stack")], [
        html.div(
          [attribute.class("pfip-page-stack")],
          render_safe_markdown(d.body),
        ),
        context_block,
      ])
    }
  }

  controls.card_as(html.article, "pfip-info-card", [], [
    html.div([attribute.class("pfip-section-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h3([attribute.class("type-section-title")], [
          element.text(d.title),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            format.format_date(d.date) <> " · Registrada por " <> d.created_by,
          ),
        ]),
      ]),
      html.div([attribute.class("pfip-pending-inline-group")], [
        review_badge,
        report_link,
      ]),
    ]),
    body_and_context,
  ])
}

// ---------------------------------------------------------------------------
// Safe Markdown renderer (pure Lustre `html.*` nodes, ZERO raw HTML / XSS-safe)
// ---------------------------------------------------------------------------

/// Parses a subset of Markdown (headings `#`..`####`, bullet lists `- ` / `* `,
/// numbered lists `1. `, blockquotes `> `, fenced code blocks, horizontal rules,
/// paragraphs, and inline `**bold**` + `` `code` ``) exclusively into safe Lustre
/// `html.*` elements. Raw HTML tags in the input are rendered as escaped literal text.
pub fn render_safe_markdown(markdown: String) -> List(Element(msg)) {
  markdown
  |> string.replace("\r\n", "\n")
  |> string.split("\n")
  |> parse_blocks([])
  |> list.reverse
}

fn parse_blocks(
  lines: List(String),
  acc: List(Element(msg)),
) -> List(Element(msg)) {
  case lines {
    [] -> acc
    [line, ..rest] -> {
      let trimmed = string.trim(line)
      case trimmed {
        "" -> parse_blocks(rest, acc)
        "---" | "***" | "___" -> parse_blocks(rest, [html.hr([]), ..acc])
        _ ->
          case string.starts_with(trimmed, "```") {
            True -> {
              let #(code_lines, remaining) = take_fenced_code(rest, [])
              let block =
                html.pre([], [
                  html.code([], [element.text(string.join(code_lines, "\n"))]),
                ])
              parse_blocks(remaining, [block, ..acc])
            }
            False ->
              case parse_heading(trimmed) {
                Some(heading_el) -> parse_blocks(rest, [heading_el, ..acc])
                None ->
                  case strip_bullet_prefix(trimmed) {
                    Some(first_item) -> {
                      let #(more_items, remaining) = take_bullet_items(rest, [])
                      let all_items = [first_item, ..more_items]
                      let ul =
                        html.ul(
                          [],
                          list.map(all_items, fn(item) {
                            html.li([], parse_inline(item))
                          }),
                        )
                      parse_blocks(remaining, [ul, ..acc])
                    }
                    None ->
                      case strip_ordered_prefix(trimmed) {
                        Some(first_item) -> {
                          let #(more_items, remaining) =
                            take_ordered_items(rest, [])
                          let all_items = [first_item, ..more_items]
                          let ol =
                            html.ol(
                              [],
                              list.map(all_items, fn(item) {
                                html.li([], parse_inline(item))
                              }),
                            )
                          parse_blocks(remaining, [ol, ..acc])
                        }
                        None ->
                          case strip_blockquote_prefix(trimmed) {
                            Some(first_quote) -> {
                              let #(more_quotes, remaining) =
                                take_blockquote_lines(rest, [])
                              let text =
                                string.join([first_quote, ..more_quotes], " ")
                              let bq =
                                html.blockquote([], [
                                  html.p([], parse_inline(text)),
                                ])
                              parse_blocks(remaining, [bq, ..acc])
                            }
                            None -> {
                              let #(more_para, remaining) =
                                take_paragraph_lines(rest, [])
                              let text =
                                string.join([trimmed, ..more_para], " ")
                              let p = html.p([], parse_inline(text))
                              parse_blocks(remaining, [p, ..acc])
                            }
                          }
                      }
                  }
              }
          }
      }
    }
  }
}

fn parse_heading(trimmed: String) -> Option(Element(msg)) {
  case trimmed {
    "#### " <> rest -> Some(html.h4([], parse_inline(string.trim(rest))))
    "### " <> rest -> Some(html.h3([], parse_inline(string.trim(rest))))
    "## " <> rest -> Some(html.h2([], parse_inline(string.trim(rest))))
    "# " <> rest -> Some(html.h1([], parse_inline(string.trim(rest))))
    _ -> None
  }
}

fn strip_bullet_prefix(trimmed: String) -> Option(String) {
  case trimmed {
    "- " <> rest -> Some(string.trim(rest))
    "* " <> rest -> Some(string.trim(rest))
    _ -> None
  }
}

fn strip_blockquote_prefix(trimmed: String) -> Option(String) {
  case trimmed {
    "> " <> rest -> Some(string.trim(rest))
    ">" -> Some("")
    _ -> None
  }
}

fn strip_ordered_prefix(trimmed: String) -> Option(String) {
  case string.split_once(trimmed, ". ") {
    Ok(#(num_part, rest)) ->
      case num_part != "" && is_all_digits(num_part) {
        True -> Some(string.trim(rest))
        False -> None
      }
    Error(Nil) -> None
  }
}

fn is_all_digits(s: String) -> Bool {
  s
  |> string.to_graphemes
  |> list.all(fn(c) {
    case c {
      "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" -> True
      _ -> False
    }
  })
}

fn is_block_starter(trimmed: String) -> Bool {
  trimmed == ""
  || trimmed == "---"
  || trimmed == "***"
  || trimmed == "___"
  || string.starts_with(trimmed, "```")
  || option.is_some(parse_heading(trimmed))
  || option.is_some(strip_bullet_prefix(trimmed))
  || option.is_some(strip_ordered_prefix(trimmed))
  || option.is_some(strip_blockquote_prefix(trimmed))
}

fn take_fenced_code(
  lines: List(String),
  acc: List(String),
) -> #(List(String), List(String)) {
  case lines {
    [] -> #(list.reverse(acc), [])
    [line, ..rest] ->
      case string.starts_with(string.trim(line), "```") {
        True -> #(list.reverse(acc), rest)
        False -> take_fenced_code(rest, [line, ..acc])
      }
  }
}

fn take_bullet_items(
  lines: List(String),
  acc: List(String),
) -> #(List(String), List(String)) {
  case lines {
    [] -> #(list.reverse(acc), [])
    [line, ..rest] ->
      case strip_bullet_prefix(string.trim(line)) {
        Some(item) -> take_bullet_items(rest, [item, ..acc])
        None -> #(list.reverse(acc), lines)
      }
  }
}

fn take_ordered_items(
  lines: List(String),
  acc: List(String),
) -> #(List(String), List(String)) {
  case lines {
    [] -> #(list.reverse(acc), [])
    [line, ..rest] ->
      case strip_ordered_prefix(string.trim(line)) {
        Some(item) -> take_ordered_items(rest, [item, ..acc])
        None -> #(list.reverse(acc), lines)
      }
  }
}

fn take_blockquote_lines(
  lines: List(String),
  acc: List(String),
) -> #(List(String), List(String)) {
  case lines {
    [] -> #(list.reverse(acc), [])
    [line, ..rest] ->
      case strip_blockquote_prefix(string.trim(line)) {
        Some(item) -> take_blockquote_lines(rest, [item, ..acc])
        None -> #(list.reverse(acc), lines)
      }
  }
}

fn take_paragraph_lines(
  lines: List(String),
  acc: List(String),
) -> #(List(String), List(String)) {
  case lines {
    [] -> #(list.reverse(acc), [])
    [line, ..rest] -> {
      let trimmed = string.trim(line)
      case is_block_starter(trimmed) {
        True -> #(list.reverse(acc), lines)
        False -> take_paragraph_lines(rest, [trimmed, ..acc])
      }
    }
  }
}

/// Parses inline `` `code` `` and `**bold**` spans into safe Lustre nodes.
fn parse_inline(text: String) -> List(Element(msg)) {
  parse_inline_code(text, [])
  |> list.reverse
}

fn parse_inline_code(
  remaining: String,
  acc: List(Element(msg)),
) -> List(Element(msg)) {
  case string.split_once(remaining, "`") {
    Error(Nil) -> prepend_bold_nodes(remaining, acc)
    Ok(#(before, after_open)) ->
      case string.split_once(after_open, "`") {
        Error(Nil) -> prepend_bold_nodes(remaining, acc)
        Ok(#(code_text, rest)) -> {
          let acc_with_before = prepend_bold_nodes(before, acc)
          let code_node = html.code([], [element.text(code_text)])
          parse_inline_code(rest, [code_node, ..acc_with_before])
        }
      }
  }
}

fn prepend_bold_nodes(
  remaining: String,
  acc: List(Element(msg)),
) -> List(Element(msg)) {
  case remaining {
    "" -> acc
    _ ->
      case string.split_once(remaining, "**") {
        Error(Nil) -> [element.text(remaining), ..acc]
        Ok(#(before, after_open)) ->
          case string.split_once(after_open, "**") {
            Error(Nil) -> [element.text(remaining), ..acc]
            Ok(#(bold_text, rest)) -> {
              let acc1 = case before {
                "" -> acc
                _ -> [element.text(before), ..acc]
              }
              let acc2 = [html.strong([], [element.text(bold_text)]), ..acc1]
              prepend_bold_nodes(rest, acc2)
            }
          }
      }
  }
}

fn normalize_tab(tab: String) -> String {
  case tab {
    "decisions" -> "decisions"
    _ -> "reports"
  }
}
