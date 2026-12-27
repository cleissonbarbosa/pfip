//// Performance screen (`/performance` — Rentabilidade · Fase 4).
////
//// Reading order per `docs/interface/design/telas-e-fluxos.md`:
//// 1. Recorte e cobertura do histórico (período, avisos, qualidade)
//// 2. Carteira e referências no mesmo período (linhas + tabela equivalente)
//// 3. Tabela de desempenho por período e recortes por classe e por conta
//// 4. Decomposição da variação do patrimônio (`networth_change_get`, cascata)
////
//// Rentabilidade (TWR, MWR, real) and variação do patrimônio keep distinct
//// labels. ZERO financial calculations happen here — formatting only
//// (`AGENTS.md` rules 2 & 3).

import api/client
import api/types.{
  type BenchmarkView, type CalcWarning, type ChangeComponents,
  type NetworthChangeResponse, type PerformanceGetResponse,
  type PerformancePeriodRow, type PerformanceSeriesPoint,
  type PerformanceSliceRow,
}
import format
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/order
import gleam/string
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import page/common
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import route.{type Route}
import ui/badge
import ui/chart
import ui/controls
import ui/icons

pub type Model {
  Model(
    period: String,
    performance: Remote(PerformanceGetResponse),
    change: Remote(NetworthChangeResponse),
    chart_mode: chart.ViewMode,
    waterfall_mode: chart.ViewMode,
    reloading: Bool,
    live_highlight: Bool,
  )
}

pub type Msg {
  /// Tagged with the period it was requested for, so a late answer for a
  /// previous period is ignored.
  GotPerformance(String, Result(PerformanceGetResponse, ApiError))
  GotChange(String, Result(NetworthChangeResponse, ApiError))
  ChangePeriod(String)
  ToggleChartMode
  ToggleWaterfallMode
  RetryLoad
}

pub fn init(period: String) -> #(Model, Effect(Msg)) {
  #(
    Model(
      period:,
      performance: Loading,
      change: NotAsked,
      chart_mode: chart.ChartView,
      waterfall_mode: chart.ChartView,
      reloading: False,
      live_highlight: False,
    ),
    fetch_performance(period),
  )
}

/// Reloads in place (SSE `entries`, `prices`, `networth`), keeping period and view modes.
pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(
    Model(..model, reloading: True, live_highlight: False),
    fetch_performance(model.period),
  )
}

/// Syncs URL-driven `?period=` changes (back/forward navigation).
pub fn sync_route(model: Model, period: String) -> #(Model, Effect(Msg)) {
  case period == model.period {
    True -> #(model, effect.none())
    False -> select_period(model, period)
  }
}

pub fn current_route(model: Model) -> Route {
  route.Performance(period: model.period)
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotPerformance(period, _) if period != model.period -> #(
      model,
      effect.none(),
    )

    GotPerformance(_, Ok(data)) -> {
      let #(change, change_fx) = case change_window(data) {
        Some(#(from, to)) -> #(
          case model.change {
            Loaded(_) -> model.change
            _ -> Loading
          },
          client.get_networth_change(from, to, fn(r) {
            GotChange(model.period, r)
          }),
        )
        None -> #(NotAsked, effect.none())
      }
      #(
        Model(
          ..model,
          performance: Loaded(data),
          change:,
          reloading: False,
          live_highlight: model.live_highlight || model.reloading,
        ),
        change_fx,
      )
    }

    GotPerformance(_, Error(err)) -> #(
      Model(..model, performance: Failed(err), reloading: False),
      effect.none(),
    )

    GotChange(period, _) if period != model.period -> #(model, effect.none())

    GotChange(_, Ok(data)) -> #(
      Model(..model, change: Loaded(data)),
      effect.none(),
    )

    GotChange(_, Error(err)) -> #(
      Model(..model, change: Failed(err)),
      effect.none(),
    )

    ChangePeriod(period) -> select_period(model, period)

    ToggleChartMode -> #(
      Model(..model, chart_mode: toggle(model.chart_mode)),
      effect.none(),
    )

    ToggleWaterfallMode -> #(
      Model(..model, waterfall_mode: toggle(model.waterfall_mode)),
      effect.none(),
    )

    RetryLoad -> #(
      Model(..model, performance: Loading, change: NotAsked),
      fetch_performance(model.period),
    )
  }
}

fn select_period(model: Model, period: String) -> #(Model, Effect(Msg)) {
  #(
    Model(
      ..model,
      period:,
      performance: Loading,
      change: NotAsked,
      reloading: False,
      live_highlight: False,
    ),
    fetch_performance(period),
  )
}

fn fetch_performance(period: String) -> Effect(Msg) {
  client.get_performance(period, fn(r) { GotPerformance(period, r) })
}

fn toggle(mode: chart.ViewMode) -> chart.ViewMode {
  case mode {
    chart.ChartView -> chart.TableView
    chart.TableView -> chart.ChartView
  }
}

/// The decomposition covers the same window as the performance answer: from
/// the start snapshot actually used to the end date. ISO dates compare as text.
fn change_window(data: PerformanceGetResponse) -> Option(#(String, String)) {
  case data.effective_from {
    Some(from) ->
      case string.compare(from, data.to) {
        order.Lt -> Some(#(from, data.to))
        _ -> None
      }
    None -> None
  }
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

pub fn view(model: Model, display: controls.Display) -> Element(Msg) {
  let discreet = display.discreet
  let highlight_class = case model.live_highlight {
    True -> " pfip-highlight"
    False -> ""
  }

  let meta = case model.performance {
    Loaded(data) ->
      "Carteira · " <> period_label(model.period) <> " · " <> window_label(data)
    _ -> "Carteira · " <> period_label(model.period)
  }

  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [
          element.text("Rentabilidade"),
        ]),
        html.p([attribute.class("type-meta")], [element.text(meta)]),
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let body = case model.performance {
    NotAsked -> [
      render_period_selector(model.period),
      common.not_asked_state(
        "Rentabilidade",
        "Escolha um período para calcular a rentabilidade.",
      ),
    ]
    Loading -> [
      render_period_selector(model.period),
      common.loading_state("rentabilidade"),
    ]
    Failed(err) -> [
      render_period_selector(model.period),
      common.error_state(
        "Não foi possível calcular a rentabilidade",
        err,
        RetryLoad,
      ),
    ]
    Loaded(data) -> [
      render_coverage_section(model, data, discreet, highlight_class),
      render_chart_section(model, data),
      render_periods_section(data),
      render_breakdown_section(data, discreet),
      render_change_section(model, discreet),
    ]
  }

  html.div([attribute.class("pfip-page-stack")], [header, ..body])
}

pub fn period_label(period: String) -> String {
  case period {
    "month" -> "Mês"
    "ytd" -> "Ano"
    "12m" -> "12 meses"
    "24m" -> "24 meses"
    "36m" -> "36 meses"
    "inception" -> "Desde o início"
    "custom" -> "Personalizado"
    other -> other
  }
}

fn window_label(data: PerformanceGetResponse) -> String {
  case data.effective_from {
    Some(from) ->
      format.format_date(from) <> " a " <> format.format_date(data.to)
    None -> "sem retrato no período"
  }
}

fn render_period_selector(current: String) -> Element(Msg) {
  let options =
    list.map(route.performance_periods, fn(value) {
      #(value, period_label(value))
    })
  controls.segmented("Período da rentabilidade", options, current, ChangePeriod)
}

// ---------------------------------------------------------------------------
// 1. Recorte e cobertura do histórico
// ---------------------------------------------------------------------------

fn render_coverage_section(
  model: Model,
  data: PerformanceGetResponse,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let coverage_text = case data.from, data.effective_from {
    _, None ->
      "Não há retrato da carteira neste período: a rentabilidade não é calculada."
    Some(asked), Some(used) if asked != used ->
      "Período pedido a partir de "
      <> format.format_date(asked)
      <> "; o cálculo usa o retrato de "
      <> format.format_date(used)
      <> " até "
      <> format.format_date(data.to)
      <> "."
    _, Some(used) ->
      "Cálculo com os retratos de "
      <> format.format_date(used)
      <> " até "
      <> format.format_date(data.to)
      <> "."
  }

  html.section(
    [
      attribute.class("pfip-section pfip-region" <> highlight_class),
      attribute.aria_labelledby("performance-coverage-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("performance-coverage-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Recorte e cobertura do histórico")],
        ),
        render_period_selector(model.period),
      ]),
      html.p([attribute.class("type-body")], [element.text(coverage_text)]),
      render_warnings(data.warnings),
      common.quality_meta_bar(data.quality),
      html.div([attribute.class("pfip-kpi-grid")], [
        kpi_card(
          "Rentabilidade no período (TWR)",
          optional_signed_pct(data.twr_pct, "Sem rentabilidade calculada"),
          Some(case data.twr_annualized_pct {
            Some(a) -> "Ao ano: " <> format.format_signed_percent(a)
            None -> "Ponderada pelo tempo, sem o efeito dos aportes"
          }),
        ),
        kpi_card(
          "Rentabilidade real",
          optional_signed_pct(data.real_return_pct, "Sem IPCA para o período"),
          Some(case data.real_return_pct {
            Some(_) -> "Descontado o IPCA do período"
            None -> "Calculada quando o IPCA publicado cobre o período inteiro"
          }),
        ),
        kpi_card(
          "Rentabilidade do investidor (MWR)",
          element.text(mwr_headline(data.mwr)),
          Some(mwr_subtitle(data.mwr)),
        ),
        kpi_card(
          "Resultado dos ativos",
          common.signed_money_view(data.result, "BRL", discreet),
          Some("Ganho ou perda das posições com valor nas duas pontas"),
        ),
        kpi_card(
          "Valor investido no início",
          common.money_view(data.start_value, "BRL", discreet),
          None,
        ),
        kpi_card(
          "Valor investido no fim",
          common.money_view(data.end_value, "BRL", discreet),
          None,
        ),
        kpi_card(
          "Aportes líquidos",
          common.signed_money_view(data.net_flows, "BRL", discreet),
          Some("Entradas menos saídas das posições no período"),
        ),
      ]),
    ],
  )
}

fn mwr_headline(mwr: types.MwrView) -> String {
  case mwr.status, mwr.annual_pct {
    "ok", Some(annual) -> format.format_signed_percent(annual) <> " a.a."
    "no_solution", _ -> "Sem solução"
    "no_unique_solution", _ -> "Sem solução única"
    _, _ -> "Dados insuficientes"
  }
}

fn mwr_subtitle(mwr: types.MwrView) -> String {
  case mwr.status, mwr.period_pct {
    "ok", Some(p) -> "No período: " <> format.format_signed_percent(p)
    "no_solution", _ ->
      "Nenhuma taxa entre −99% e +1.000% ao ano zera os fluxos."
    "no_unique_solution", _ -> "Mais de uma taxa zera os fluxos do período."
    _, _ -> "Faltam valores ou fluxos para a taxa interna de retorno."
  }
}

fn kpi_card(
  label: String,
  value: Element(Msg),
  subtitle: Option(String),
) -> Element(Msg) {
  controls.card("pfip-change-card", [], [
    html.span([attribute.class("type-meta-bold")], [element.text(label)]),
    html.span([attribute.class("type-metric pfip-num")], [value]),
    case subtitle {
      Some(text) ->
        html.span([attribute.class("type-meta")], [element.text(text)])
      None -> element.none()
    },
  ])
}

fn optional_signed_pct(pct: Option(String), missing: String) -> Element(Msg) {
  case pct {
    Some(p) -> element.text(format.format_signed_percent(p))
    None -> dash(missing)
  }
}

/// Lists the domain's calculation warnings, one notice each, keeping the code
/// in `data-code` for tests and styling.
pub fn render_warnings(warnings: List(CalcWarning)) -> Element(msg) {
  case warnings {
    [] -> element.none()
    items ->
      html.ul(
        [attribute.class("pfip-warning-list")],
        list.map(items, fn(w) {
          html.li(
            [
              attribute.class("pfip-notice pfip-notice--warning"),
              attribute.role("note"),
              attribute.attribute("data-code", w.code),
            ],
            [
              icons.warning(icons.Inline),
              html.span([], [element.text(w.message)]),
            ],
          )
        }),
      )
  }
}

// ---------------------------------------------------------------------------
// 2. Carteira e referências no mesmo período
// ---------------------------------------------------------------------------

fn render_chart_section(
  model: Model,
  data: PerformanceGetResponse,
) -> Element(Msg) {
  let lines = [
    chart.SeriesLine(
      key: "portfolio",
      label: "Carteira",
      primary: True,
      points: list.map(data.series, fn(pt) { point(pt.date, pt.portfolio_pct) }),
    ),
    ..list.filter_map(data.benchmarks, fn(b) { benchmark_line(b, data.series) })
  ]

  let notice =
    list.find(data.warnings, fn(w) {
      w.code == "incomplete_history" || w.code == "period_truncated"
    })
    |> option.from_result
    |> option.map(fn(w) { w.message })

  let since =
    data.effective_from
    |> option.map(format.format_date)
    |> option.unwrap("o início do período")

  let spec =
    chart.MultiLine(chart.MultiLineSeries(
      id: "performance",
      title: "Carteira e referências",
      subtitle: "Rentabilidade acumulada desde " <> since,
      period_label: period_label(model.period),
      lines:,
      quality_notice: notice,
    ))

  html.div([attribute.class("pfip-section pfip-region pfip-region--delay-1")], [
    case data.series {
      [] ->
        common.empty_state(
          "Sem série no período",
          "Não há retratos suficientes para desenhar a rentabilidade acumulada.",
          None,
        )
      _ -> chart.view(spec, model.chart_mode, False, ToggleChartMode, [])
    },
    render_benchmarks_table(data.benchmarks),
  ])
}

fn point(date: String, pct: String) -> chart.LinePoint {
  chart.LinePoint(
    date:,
    label: format.format_date(date),
    value: common.parse_plot_float(pct),
    formatted_value: format.format_signed_percent(pct),
    partial_coverage: False,
  )
}

fn benchmark_line(
  b: BenchmarkView,
  series: List(PerformanceSeriesPoint),
) -> Result(chart.SeriesLine, Nil) {
  let has_points =
    list.any(series, fn(pt) {
      case list.key_find(pt.benchmarks, b.code) {
        Ok(_) -> True
        Error(Nil) -> False
      }
    })
  case b.available && has_points {
    False -> Error(Nil)
    True ->
      Ok(chart.SeriesLine(
        key: b.code,
        label: b.label,
        primary: False,
        points: list.map(series, fn(pt) {
          case list.key_find(pt.benchmarks, b.code) {
            Ok(pct) -> point(pt.date, pct)
            Error(Nil) ->
              chart.LinePoint(
                date: pt.date,
                label: format.format_date(pt.date),
                value: None,
                formatted_value: "—",
                partial_coverage: False,
              )
          }
        }),
      ))
  }
}

fn render_benchmarks_table(benchmarks: List(BenchmarkView)) -> Element(Msg) {
  case benchmarks {
    [] -> element.none()
    items ->
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [
            element.text("Referências no mesmo período da carteira"),
          ]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Referência")]),
              num_th("Rentabilidade"),
              num_th("Carteira menos referência"),
              html.th([attribute.scope("col")], [element.text("Dados até")]),
              html.th([attribute.scope("col")], [element.text("Observação")]),
            ]),
          ]),
          html.tbody(
            [],
            list.map(items, fn(b) {
              html.tr([], [
                html.th([attribute.scope("row")], [element.text(b.label)]),
                pct_td(b.return_pct),
                html.td([attribute.class("pfip-num")], [
                  case b.difference_pp {
                    Some(pp) -> element.text(common.format_signed_pp(pp))
                    None -> dash("Sem comparação")
                  },
                ]),
                html.td([], [
                  case b.coverage_to {
                    Some(d) -> element.text(format.format_date(d))
                    None -> dash("Sem dados")
                  },
                ]),
                html.td([], [
                  case b.available, b.note {
                    _, Some(note) -> element.text(note)
                    False, None -> badge.view(badge.Warning, "Indisponível")
                    True, None -> element.none()
                  },
                ]),
              ])
            }),
          ),
        ]),
      ])
  }
}

fn num_th(label: String) -> Element(Msg) {
  html.th([attribute.scope("col"), attribute.class("pfip-num")], [
    element.text(label),
  ])
}

fn pct_td(pct: Option(String)) -> Element(Msg) {
  html.td([attribute.class("pfip-num")], [
    case pct {
      Some(p) -> element.text(format.format_signed_percent(p))
      None -> dash("Sem dados")
    },
  ])
}

fn dash(description: String) -> Element(msg) {
  html.span([attribute.aria_label(description)], [element.text("—")])
}

// ---------------------------------------------------------------------------
// 3. Desempenho por período e recortes
// ---------------------------------------------------------------------------

fn render_periods_section(data: PerformanceGetResponse) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-1"),
      attribute.aria_labelledby("performance-periods-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("performance-periods-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Desempenho por período")],
        ),
      ]),
      html.p([attribute.class("type-meta")], [
        element.text(
          "Períodos até "
          <> format.format_date(data.as_of)
          <> ". Sem número quando o período começa antes do primeiro retrato da carteira.",
        ),
      ]),
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [
            element.text(
              "Rentabilidade da carteira, CDI, IPCA e real por período",
            ),
          ]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Período")]),
              html.th([attribute.scope("col")], [element.text("De")]),
              html.th([attribute.scope("col")], [element.text("Até")]),
              num_th("Carteira (TWR)"),
              num_th("CDI"),
              num_th("IPCA"),
              num_th("Real"),
            ]),
          ]),
          html.tbody([], list.map(data.periods, period_row)),
        ]),
      ]),
    ],
  )
}

fn period_row(row: PerformancePeriodRow) -> Element(Msg) {
  html.tr([], [
    html.th([attribute.scope("row")], [element.text(period_label(row.period))]),
    html.td([], [
      case row.from {
        Some(d) -> element.text(format.format_date(d))
        None -> dash("Desde o primeiro retrato")
      },
    ]),
    html.td([], [element.text(format.format_date(row.to))]),
    pct_td(row.twr_pct),
    pct_td(row.cdi_pct),
    pct_td(row.ipca_pct),
    pct_td(row.real_return_pct),
  ])
}

fn render_breakdown_section(
  data: PerformanceGetResponse,
  discreet: Bool,
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-2"),
      attribute.aria_labelledby("performance-breakdown-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("performance-breakdown-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Recortes por classe e por conta")],
        ),
      ]),
      slice_table("Por classe", "Classe", data.breakdown.by_class, discreet),
      slice_table("Por conta", "Conta", data.breakdown.by_account, discreet),
    ],
  )
}

fn slice_table(
  caption: String,
  first_col: String,
  rows: List(PerformanceSliceRow),
  discreet: Bool,
) -> Element(Msg) {
  case rows {
    [] -> element.none()
    items ->
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [element.text(caption)]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text(first_col)]),
              num_th("Valor no início"),
              num_th("Valor no fim"),
              num_th("Rentabilidade (TWR)"),
              html.th([attribute.scope("col")], [element.text("Avisos")]),
            ]),
          ]),
          html.tbody(
            [],
            list.map(items, fn(row) {
              html.tr([], [
                html.th([attribute.scope("row")], [element.text(row.name)]),
                html.td([attribute.class("pfip-num")], [
                  common.money_view(row.start_value, "BRL", discreet),
                ]),
                html.td([attribute.class("pfip-num")], [
                  common.money_view(row.end_value, "BRL", discreet),
                ]),
                pct_td(row.twr_pct),
                html.td([], list.map(row.warnings, slice_warning_badge)),
              ])
            }),
          ),
        ]),
      ])
  }
}

fn slice_warning_badge(code: String) -> Element(Msg) {
  case code {
    "partial_valuation" -> badge.view(badge.Warning, "Posições sem valor")
    "incomplete_history" -> badge.view(badge.Warning, "Histórico incompleto")
    other -> badge.view(badge.Warning, other)
  }
}

// ---------------------------------------------------------------------------
// 4. Decomposição da variação do patrimônio
// ---------------------------------------------------------------------------

fn render_change_section(model: Model, discreet: Bool) -> Element(Msg) {
  let content = case model.change {
    NotAsked -> [
      html.p([attribute.class("type-body")], [
        element.text(
          "Sem dois retratos no período: a decomposição da variação não é calculada.",
        ),
      ]),
    ]
    Loading -> [common.loading_state("decomposição da variação")]
    Failed(err) -> [
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--critical"),
          attribute.role("alert"),
        ],
        [
          icons.error(icons.Inline),
          html.span([], [
            element.text(
              "Não foi possível decompor a variação: " <> err.message,
            ),
          ]),
        ],
      ),
    ]
    Loaded(change) ->
      case change.available, change.components {
        True, Some(components) ->
          render_change_body(model, change, components, discreet)
        _, _ -> [
          html.div(
            [
              attribute.class("pfip-notice pfip-notice--warning"),
              attribute.role("note"),
            ],
            [
              icons.warning(icons.Inline),
              html.span([], [
                element.text(option.unwrap(
                  change.reason,
                  "Decomposição indisponível para o período.",
                )),
              ]),
            ],
          ),
        ]
      }
  }

  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-2"),
      attribute.aria_labelledby("performance-change-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("performance-change-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Variação do patrimônio")],
        ),
      ]),
      html.p([attribute.class("type-meta")], [
        element.text(
          "Quanto o patrimônio mudou e de onde veio: aportes, resultado, câmbio, reavaliação de bens e caixa. Não é rentabilidade.",
        ),
      ]),
      ..content
    ],
  )
}

fn render_change_body(
  model: Model,
  change: NetworthChangeResponse,
  c: ChangeComponents,
  discreet: Bool,
) -> List(Element(Msg)) {
  let start = option.unwrap(change.start_net_worth, "0.00")
  let end = option.unwrap(change.end_net_worth, "0.00")
  let total = fn(label, amount) {
    chart.WaterfallStep(
      label:,
      kind: chart.WaterfallTotal,
      value: plot(amount),
      formatted_value: format.format_money(amount, "BRL", False),
    )
  }
  let delta = fn(label, amount) {
    chart.WaterfallStep(
      label:,
      kind: chart.WaterfallDelta,
      value: plot(amount),
      formatted_value: signed_money_text(amount),
    )
  }
  let spec =
    chart.Waterfall(chart.WaterfallSeries(
      id: "networth-change",
      title: "Decomposição da variação",
      subtitle: format.format_date(change.from)
        <> " a "
        <> format.format_date(change.to),
      period_label: period_label(model.period),
      currency: "BRL",
      steps: [
        total("Patrimônio em " <> format.format_date(change.from), start),
        delta("Aportes líquidos", c.net_contributions),
        delta("Resultado dos ativos", c.asset_result),
        delta("Variação cambial", c.fx_effect),
        delta("Reavaliação de bens", c.revaluation),
        delta("Variação do caixa", c.cash_change),
        total("Patrimônio em " <> format.format_date(change.to), end),
      ],
      quality_notice: None,
    ))

  [
    render_warnings(change.warnings),
    html.div([attribute.class("pfip-kpi-grid")], [
      kpi_card(
        "Variação do patrimônio",
        case change.change {
          Some(amount) -> common.signed_money_view(amount, "BRL", discreet)
          None -> dash("Sem variação calculada")
        },
        option.map(change.change_pct, fn(p) {
          "Sobre o patrimônio inicial: " <> format.format_signed_percent(p)
        }),
      ),
    ]),
    chart.view(spec, model.waterfall_mode, discreet, ToggleWaterfallMode, []),
  ]
}

fn plot(amount: String) -> Float {
  option.unwrap(common.parse_plot_float(amount), 0.0)
}

fn signed_money_text(amount: String) -> String {
  let trimmed = string.trim(amount)
  let formatted = format.format_money(trimmed, "BRL", False)
  case
    string.starts_with(trimmed, "-"),
    format.round_decimal_string(trimmed, 2) == "0.00"
  {
    True, _ -> formatted
    False, True -> formatted
    False, False -> "+" <> formatted
  }
}
