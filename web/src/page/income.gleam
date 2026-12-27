//// Income screen (`/income` — Proventos · Fase 4).
////
//// Reading order per `docs/interface/design/telas-e-fluxos.md`:
//// 1. Período e média (totais, média mensal de 12 meses, avisos, qualidade)
//// 2. Barras por mês e tipo (empilhadas, com tabela equivalente)
//// 3. Tabela por ativo e por classe, com rendimento sobre custo e sobre valor
////
//// ZERO financial calculations happen here — formatting only (`AGENTS.md` rules 2 & 3).

import api/client
import api/types.{
  type AssetIncomeRow, type ClassIncomeRow, type IncomeGetResponse,
  type IncomeMonthRow,
}
import format
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import page/common
import page/performance
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import ui/badge
import ui/chart
import ui/controls

pub type Model {
  Model(
    income: Remote(IncomeGetResponse),
    chart_mode: chart.ViewMode,
    reloading: Bool,
    live_highlight: Bool,
  )
}

pub type Msg {
  GotIncome(Result(IncomeGetResponse, ApiError))
  ToggleChartMode
  RetryLoad
}

pub fn init() -> #(Model, Effect(Msg)) {
  #(
    Model(
      income: Loading,
      chart_mode: chart.ChartView,
      reloading: False,
      live_highlight: False,
    ),
    client.get_income(GotIncome),
  )
}

/// Reloads in place (SSE `entries`, `prices`, `networth`), keeping the view mode.
pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(
    Model(..model, reloading: True, live_highlight: False),
    client.get_income(GotIncome),
  )
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotIncome(Ok(data)) -> #(
      Model(
        ..model,
        income: Loaded(data),
        reloading: False,
        live_highlight: model.live_highlight || model.reloading,
      ),
      effect.none(),
    )

    GotIncome(Error(err)) -> #(
      Model(..model, income: Failed(err), reloading: False),
      effect.none(),
    )

    ToggleChartMode -> #(
      Model(..model, chart_mode: case model.chart_mode {
        chart.ChartView -> chart.TableView
        chart.TableView -> chart.ChartView
      }),
      effect.none(),
    )

    RetryLoad -> #(
      Model(..model, income: Loading),
      client.get_income(GotIncome),
    )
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

  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [
          element.text("Proventos"),
        ]),
        html.p([attribute.class("type-meta")], [
          case model.income {
            Loaded(data) ->
              element.text(
                "De "
                <> format.format_date(data.from)
                <> " a "
                <> format.format_date(data.to),
              )
            Loading -> common.skeleton_text("De 00/00/0000 a 00/00/0000")
            _ ->
              element.text(
                "Dividendos, JCP, rendimentos de fundos e juros recebidos.",
              )
          },
        ]),
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let body = case model.income {
    NotAsked -> [
      common.not_asked_state("Proventos", "Aguardando consulta dos proventos."),
    ]
    Loading -> [common.loading_state("proventos")]
    Failed(err) -> [
      common.error_state(
        "Não foi possível carregar os proventos",
        err,
        RetryLoad,
      ),
    ]
    Loaded(data) -> [
      render_summary_section(data, discreet, highlight_class),
      render_chart_section(model, data, discreet),
      render_tables_section(data, discreet),
    ]
  }

  html.div([attribute.class("pfip-page-stack")], [header, ..body])
}

// ---------------------------------------------------------------------------
// 1. Período e média
// ---------------------------------------------------------------------------

fn render_summary_section(
  data: IncomeGetResponse,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region" <> highlight_class),
      attribute.aria_labelledby("income-summary-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("income-summary-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Período e média")],
        ),
        case data.low_confidence_average {
          True -> badge.view(badge.Warning, "Média com baixa confiança")
          False -> element.none()
        },
      ]),
      performance.render_warnings(data.warnings),
      common.quality_meta_bar(data.quality),
      html.div([attribute.class("pfip-kpi-grid")], [
        kpi_card(
          "Proventos brutos",
          common.money_view(data.total_gross, "BRL", discreet),
          Some("No período"),
        ),
        kpi_card(
          "Imposto retido",
          common.money_view(data.total_withheld, "BRL", discreet),
          Some("Registrado nos lançamentos"),
        ),
        kpi_card(
          "Proventos líquidos",
          common.money_view(data.total_net, "BRL", discreet),
          Some("Brutos menos imposto retido"),
        ),
        kpi_card(
          "Média mensal (12 meses)",
          common.money_view(data.monthly_avg_12m, "BRL", discreet),
          Some(case data.low_confidence_average {
            True -> "Menos de 12 meses de histórico completo"
            False -> "Líquidos dos últimos 12 meses ÷ 12"
          }),
        ),
        kpi_card(
          "Líquidos em 12 meses",
          common.money_view(data.income_12m, "BRL", discreet),
          Some("Até " <> format.format_date(data.as_of)),
        ),
      ]),
    ],
  )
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

// ---------------------------------------------------------------------------
// 2. Barras por mês e tipo
// ---------------------------------------------------------------------------

fn render_chart_section(
  model: Model,
  data: IncomeGetResponse,
  discreet: Bool,
) -> Element(Msg) {
  html.div([attribute.class("pfip-section pfip-region pfip-region--delay-1")], [
    case data.by_month {
      [] ->
        common.empty_state(
          "Nenhum provento no período",
          "Dividendos, JCP, rendimentos de fundos e juros registrados nos lançamentos aparecem aqui.",
          None,
        )
      _ ->
        chart.view(
          chart.StackedBar(monthly_series(data)),
          model.chart_mode,
          discreet,
          ToggleChartMode,
          [],
        )
    },
  ])
}

/// Shared with the overview so the series, type labels and tables agree.
pub fn monthly_series(data: IncomeGetResponse) -> chart.StackedBarSeries {
  let types_in_order =
    data.by_month
    |> list.flat_map(fn(m) { list.map(m.by_type, fn(t) { t.entry_type }) })
    |> list.unique

  chart.StackedBarSeries(
    id: "income-by-month",
    title: "Proventos por mês e tipo",
    subtitle: "Valores líquidos, já descontado o imposto retido",
    period_label: format.format_date(data.from)
      <> " a "
      <> format.format_date(data.to),
    currency: "BRL",
    legend: list.map(types_in_order, fn(t) { #(t, common.entry_type_label(t)) }),
    groups: list.map(data.by_month, month_group),
    quality_notice: None,
  )
}

fn month_group(m: IncomeMonthRow) -> chart.StackGroup {
  chart.StackGroup(
    label: month_label(m.month),
    axis_label: common.short_month_label(m.month <> "-01"),
    total: option.unwrap(common.parse_plot_float(m.net), 0.0),
    formatted_total: format.format_money(m.net, "BRL", False),
    segments: list.map(m.by_type, fn(t) {
      chart.StackSegment(
        key: t.entry_type,
        value: option.unwrap(common.parse_plot_float(t.net), 0.0),
        formatted_value: format.format_money(t.net, "BRL", False),
      )
    }),
  )
}

/// `"2026-11"` → `"11/2026"`.
fn month_label(month: String) -> String {
  case string.split(month, "-") {
    [year, mm] -> mm <> "/" <> year
    _ -> month
  }
}

// ---------------------------------------------------------------------------
// 3. Por ativo e por classe
// ---------------------------------------------------------------------------

fn render_tables_section(
  data: IncomeGetResponse,
  discreet: Bool,
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-2"),
      attribute.aria_labelledby("income-tables-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("income-tables-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Por ativo e por classe")],
        ),
      ]),
      html.p([attribute.class("type-meta")], [
        element.text(
          "Rendimento sobre custo e sobre valor: proventos líquidos dos últimos 12 meses divididos pelo custo e pelo valor da posição em "
          <> format.format_date(data.as_of)
          <> ".",
        ),
      ]),
      asset_table(data.by_asset, data.by_class, discreet),
      class_table(data.by_class, discreet),
    ],
  )
}

fn asset_table(
  rows: List(AssetIncomeRow),
  classes: List(ClassIncomeRow),
  discreet: Bool,
) -> Element(Msg) {
  case rows {
    [] -> element.none()
    items ->
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [element.text("Proventos por ativo")]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Ativo")]),
              html.th([attribute.scope("col")], [element.text("Classe")]),
              num_th("Bruto"),
              num_th("Líquido"),
              num_th("Líquido 12 meses"),
              num_th("Custo"),
              num_th("Valor"),
              num_th("Sobre o custo"),
              num_th("Sobre o valor"),
            ]),
          ]),
          html.tbody(
            [],
            list.map(items, fn(row) {
              html.tr([], [
                html.th([attribute.scope("row")], [
                  element.text(case row.symbol {
                    Some(symbol) -> symbol <> " · " <> row.name
                    None -> row.name
                  }),
                ]),
                html.td([], [element.text(class_name(row.class_code, classes))]),
                money_td(row.gross, discreet),
                money_td(row.net, discreet),
                money_td(row.income_12m, discreet),
                optional_money_td(row.cost_brl, discreet, "Sem custo"),
                optional_money_td(row.value_brl, discreet, "Sem valor"),
                pct_td(row.yield_on_cost_pct),
                pct_td(row.yield_on_value_pct),
              ])
            }),
          ),
        ]),
      ])
  }
}

fn class_table(rows: List(ClassIncomeRow), discreet: Bool) -> Element(Msg) {
  case rows {
    [] -> element.none()
    items ->
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [element.text("Proventos por classe")]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Classe")]),
              num_th("Bruto"),
              num_th("Líquido"),
              num_th("Líquido 12 meses"),
              num_th("Sobre o custo"),
              num_th("Sobre o valor"),
            ]),
          ]),
          html.tbody(
            [],
            list.map(items, fn(row) {
              html.tr([], [
                html.th([attribute.scope("row")], [element.text(row.name)]),
                money_td(row.gross, discreet),
                money_td(row.net, discreet),
                money_td(row.income_12m, discreet),
                pct_td(row.yield_on_cost_pct),
                pct_td(row.yield_on_value_pct),
              ])
            }),
          ),
        ]),
      ])
  }
}

fn class_name(code: Option(String), classes: List(ClassIncomeRow)) -> String {
  case code {
    None -> "Sem classe"
    Some(c) ->
      case list.find(classes, fn(row) { row.class_code == Some(c) }) {
        Ok(row) -> row.name
        Error(Nil) -> c
      }
  }
}

fn num_th(label: String) -> Element(Msg) {
  html.th([attribute.scope("col"), attribute.class("pfip-num")], [
    element.text(label),
  ])
}

fn money_td(amount: String, discreet: Bool) -> Element(Msg) {
  html.td([attribute.class("pfip-num")], [
    common.money_view(amount, "BRL", discreet),
  ])
}

fn optional_money_td(
  amount: Option(String),
  discreet: Bool,
  missing: String,
) -> Element(Msg) {
  html.td([attribute.class("pfip-num")], [
    common.optional_brl_view(amount, discreet, missing),
  ])
}

fn pct_td(pct: Option(String)) -> Element(Msg) {
  html.td([attribute.class("pfip-num")], [
    case pct {
      Some(p) -> element.text(format.format_percent(p))
      None -> html.span([attribute.aria_label("Sem base")], [element.text("—")])
    },
  ])
}
