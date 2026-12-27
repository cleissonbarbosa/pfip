//// Risk screen (`/risk` — Risco · Fase 6).
////
//// Reading order per `docs/interface/dashboard.md`:
//// 1. Exposição: seletor de dimensão e de recorte, barras horizontais e tabela
//// 2. Concentração: maiores posições, cinco maiores, índice, maior emissor e
////    instituição, e os excessos sobre os tetos da política
//// 3. FGC: por grupo de emissor, dentro e acima do limite, e o teto global
//// 4. Liquidez: faixas, a reserva e o calendário de vencimentos
//// 5. Estresse: uma linha por cenário ativo; cenário vazio com o pedido para a IA
//// 6. Histórico: volatilidade, maior queda, pior mês e meses negativos
////
//// The discreet mode hides values and keeps percentages. ZERO financial
//// calculations happen here — formatting only (`AGENTS.md` rules 2 & 3).

import api/client
import api/types.{
  type ConcentrationGetResponse, type ExposureGetResponse, type FgcBlock,
  type LiquidityGetResponse, type ReserveCheck, type RiskHistoryGetResponse,
  type RiskIncompleteItem, type StressRunResult, type StressTestRunResponse,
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
import page/common
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import route.{type Route}
import ui/ai_prompt
import ui/badge
import ui/chart
import ui/clipboard
import ui/controls

pub type Model {
  Model(
    dimension: String,
    scope: String,
    exposure: Remote(ExposureGetResponse),
    concentration: Remote(ConcentrationGetResponse),
    liquidity: Remote(LiquidityGetResponse),
    stress: Remote(StressTestRunResponse),
    history: Remote(RiskHistoryGetResponse),
    exposure_mode: chart.ViewMode,
    reloading: Bool,
    live_highlight: Bool,
    clipboard: clipboard.Model(String),
  )
}

pub type Msg {
  GotExposure(String, String, Result(ExposureGetResponse, ApiError))
  GotConcentration(Result(ConcentrationGetResponse, ApiError))
  GotLiquidity(Result(LiquidityGetResponse, ApiError))
  GotStress(Result(StressTestRunResponse, ApiError))
  GotHistory(Result(RiskHistoryGetResponse, ApiError))
  ChangeDimension(String)
  ChangeScope(String)
  ToggleExposureMode
  Clipboard(clipboard.Msg(String))
  RetryAll
}

pub fn init(dimension: String, scope: String) -> #(Model, Effect(Msg)) {
  #(
    Model(
      dimension:,
      scope:,
      exposure: Loading,
      concentration: Loading,
      liquidity: Loading,
      stress: Loading,
      history: Loading,
      exposure_mode: chart.ChartView,
      reloading: False,
      live_highlight: False,
      clipboard: clipboard.init(),
    ),
    fetch_all(dimension, scope),
  )
}

/// Reloads in place (SSE `positions`, `networth`, `prices`, `policy`, `risk`,
/// `entries`), keeping the dimension, the scope and the view mode.
pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(
    Model(..model, reloading: True, live_highlight: False),
    fetch_all(model.dimension, model.scope),
  )
}

/// Syncs a URL change (back and forward) into the selectors.
pub fn sync_route(
  model: Model,
  dimension: String,
  scope: String,
) -> #(Model, Effect(Msg)) {
  case dimension == model.dimension && scope == model.scope {
    True -> #(model, effect.none())
    False -> select_exposure(model, dimension, scope)
  }
}

pub fn current_route(model: Model) -> Route {
  route.Risk(dimension: model.dimension, scope: model.scope)
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotExposure(dimension, scope, _)
      if dimension != model.dimension || scope != model.scope
    -> #(model, effect.none())

    GotExposure(_, _, Ok(data)) -> #(
      settle(Model(..model, exposure: Loaded(data))),
      effect.none(),
    )
    GotExposure(_, _, Error(err)) -> #(
      settle(Model(..model, exposure: Failed(err))),
      effect.none(),
    )

    GotConcentration(Ok(data)) -> #(
      settle(Model(..model, concentration: Loaded(data))),
      effect.none(),
    )
    GotConcentration(Error(err)) -> #(
      settle(Model(..model, concentration: Failed(err))),
      effect.none(),
    )

    GotLiquidity(Ok(data)) -> #(
      settle(Model(..model, liquidity: Loaded(data))),
      effect.none(),
    )
    GotLiquidity(Error(err)) -> #(
      settle(Model(..model, liquidity: Failed(err))),
      effect.none(),
    )

    GotStress(Ok(data)) -> #(
      settle(Model(..model, stress: Loaded(data))),
      effect.none(),
    )
    GotStress(Error(err)) -> #(
      settle(Model(..model, stress: Failed(err))),
      effect.none(),
    )

    GotHistory(Ok(data)) -> #(
      settle(Model(..model, history: Loaded(data))),
      effect.none(),
    )
    GotHistory(Error(err)) -> #(
      settle(Model(..model, history: Failed(err))),
      effect.none(),
    )

    ChangeDimension(dimension) -> select_exposure(model, dimension, model.scope)

    ChangeScope(scope) -> select_exposure(model, model.dimension, scope)

    ToggleExposureMode -> #(
      Model(..model, exposure_mode: case model.exposure_mode {
        chart.ChartView -> chart.TableView
        chart.TableView -> chart.ChartView
      }),
      effect.none(),
    )

    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(Model(..model, clipboard: next), effect.map(fx, Clipboard))
    }

    RetryAll -> init(model.dimension, model.scope)
  }
}

/// On a reload the values stay on screen; the badge leaves, and the
/// highlight comes, when the last of the five reads has arrived.
fn settle(model: Model) -> Model {
  let pending =
    is_loading(model.exposure)
    || is_loading(model.concentration)
    || is_loading(model.liquidity)
    || is_loading(model.stress)
    || is_loading(model.history)
  case model.reloading, pending {
    True, False -> Model(..model, reloading: False, live_highlight: True)
    _, _ -> model
  }
}

fn is_loading(value: Remote(a)) -> Bool {
  case value {
    Loading -> True
    _ -> False
  }
}

fn select_exposure(
  model: Model,
  dimension: String,
  scope: String,
) -> #(Model, Effect(Msg)) {
  #(
    Model(..model, dimension:, scope:, exposure: Loading),
    fetch_exposure(dimension, scope),
  )
}

fn fetch_exposure(dimension: String, scope: String) -> Effect(Msg) {
  client.get_exposure(dimension, scope, fn(result) {
    GotExposure(dimension, scope, result)
  })
}

fn fetch_all(dimension: String, scope: String) -> Effect(Msg) {
  effect.batch([
    fetch_exposure(dimension, scope),
    client.get_concentration(GotConcentration),
    client.get_liquidity(GotLiquidity),
    client.run_stress_tests(GotStress),
    client.get_risk_history(GotHistory),
  ])
}

// ---------------------------------------------------------------------------
// Labels
// ---------------------------------------------------------------------------

pub fn dimension_label(dimension: String) -> String {
  case dimension {
    "class" -> "Classe"
    "asset_kind" -> "Tipo"
    "currency" -> "Moeda"
    "country" -> "País"
    "institution" -> "Instituição"
    "issuer" -> "Emissor"
    "indexer" -> "Indexador"
    "liquidity" -> "Liquidez"
    other -> other
  }
}

pub fn scope_label(scope: String) -> String {
  case scope {
    "investable" -> "Carteira investível"
    _ -> "Patrimônio total"
  }
}

/// A missing registration field of an incomplete asset.
pub fn missing_label(missing: String) -> String {
  case missing {
    "issuer" -> "emissor"
    "product" -> "produto"
    "maturity_date" -> "data de vencimento"
    other -> other
  }
}

/// A stress factor, as `stress_scenario_upsert` names it.
pub fn shock_label(factor: String) -> String {
  case factor {
    "equity_br" -> "Ações no Brasil"
    "real_estate_funds" -> "FIIs e Fiagros"
    "equity_foreign" -> "Ações no exterior"
    "usd_brl" -> "Dólar"
    "crypto" -> "Criptoativos"
    "interest_rate" | "interest_rate_pp" -> "Juros"
    "property" -> "Imóveis"
    other -> other
  }
}

/// `#("equity_br", "-30")` → `"Ações no Brasil −30%"`; the rate shock is in
/// percentage points.
pub fn shock_text(pair: #(String, String)) -> String {
  let #(factor, value) = pair
  case factor {
    "interest_rate" | "interest_rate_pp" ->
      shock_label(factor) <> " " <> signed_number(value) <> " p.p."
    _ -> shock_label(factor) <> " " <> signed_number(value) <> "%"
  }
}

/// `"-30"` → `"−30"`, `"2"` → `"+2"`, `"1.5"` → `"+1,5"`.
fn signed_number(value: String) -> String {
  let text = string.replace(value, ".", ",")
  case string.starts_with(text, "-") {
    True -> "−" <> string.drop_start(text, 1)
    False ->
      case text {
        "0" -> "0"
        _ -> "+" <> text
      }
  }
}

fn not_shocked_reason(reason: String) -> String {
  case reason {
    "currency" -> "moeda sem choque no cenário"
    "maturity_date" -> "título sem data de vencimento"
    other -> other
  }
}

fn insufficient_label(measure: String) -> String {
  case measure {
    "volatility" -> "volatilidade"
    "max_drawdown" -> "maior queda"
    "worst_month" -> "pior mês"
    "negative_months_pct" -> "meses negativos"
    other -> other
  }
}

fn breach_scope_label(scope: String) -> String {
  case scope {
    "asset" -> "Ativo"
    "issuer" -> "Emissor"
    "institution" -> "Instituição"
    other -> other
  }
}

/// `"0.2981"` → `"0,2981"`.
fn format_index(value: String) -> String {
  string.replace(format.round_decimal_string(value, 4), ".", ",")
}

/// `"2026-12"` → `"12/2026"`.
fn month_label(month: String) -> String {
  case string.split(month, "-") {
    [year, mm] -> mm <> "/" <> year
    _ -> month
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
        html.h1([attribute.class("type-page-title")], [element.text("Risco")]),
        html.p([attribute.class("type-meta")], [
          case model.concentration {
            Loaded(data) ->
              element.text("Posição de " <> format.format_date(data.as_of))
            Loading -> common.skeleton_text("Posição de 00/00/0000")
            _ ->
              element.text(
                "Exposição, concentração, liquidez, cenários de estresse e histórico.",
              )
          },
        ]),
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  html.div([attribute.class("pfip-page-stack")], [
    header,
    render_exposure_section(model, discreet, highlight_class),
    render_concentration_section(model, discreet, highlight_class),
    render_fgc_section(model, discreet),
    render_liquidity_section(model, discreet, highlight_class),
    render_stress_section(model, discreet),
    render_history_section(model),
  ])
}

fn section(
  id: String,
  title: String,
  classes: String,
  body: List(Element(Msg)),
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region" <> classes),
      attribute.aria_labelledby(id),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2([attribute.id(id), attribute.class("type-section-title")], [
          element.text(title),
        ]),
      ]),
      ..body
    ],
  )
}

fn remote_body(
  value: Remote(a),
  label: String,
  render: fn(a) -> List(Element(Msg)),
) -> List(Element(Msg)) {
  case value {
    NotAsked -> [common.not_asked_state(label, "Aguardando consulta.")]
    Loading -> [common.loading_state(label)]
    Failed(err) -> [
      common.error_state("Não foi possível carregar " <> label, err, RetryAll),
    ]
    Loaded(data) -> render(data)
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

fn num_th(label: String) -> Element(Msg) {
  html.th([attribute.scope("col"), attribute.class("pfip-num")], [
    element.text(label),
  ])
}

fn text_th(label: String) -> Element(Msg) {
  html.th([attribute.scope("col")], [element.text(label)])
}

fn row_th(label: String) -> Element(Msg) {
  html.th([attribute.scope("row")], [element.text(label)])
}

fn money_td(amount: String, discreet: Bool) -> Element(Msg) {
  html.td([attribute.class("pfip-num")], [
    common.money_view(amount, "BRL", discreet),
  ])
}

fn pct_td(pct: String) -> Element(Msg) {
  html.td([attribute.class("pfip-num")], [
    element.text(format.format_percent(pct)),
  ])
}

fn meta(text: String) -> Element(Msg) {
  html.p([attribute.class("type-meta")], [element.text(text)])
}

fn table(
  caption: Element(Msg),
  head: List(Element(Msg)),
  rows: List(Element(Msg)),
) -> Element(Msg) {
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      caption,
      html.thead([], [html.tr([], head)]),
      html.tbody([], rows),
    ]),
  ])
}

fn caption(text: String) -> Element(Msg) {
  html.caption([], [element.text(text)])
}

fn toggle_group(
  label: String,
  options: List(#(String, String)),
  current: String,
  on_select: fn(String) -> Msg,
) -> Element(Msg) {
  controls.segmented(label, options, current, on_select)
}

/// The request that asks the AI to complete the registration of assets whose
/// risk attributes are missing.
pub fn incomplete_prompt(items: List(RiskIncompleteItem)) -> String {
  "Complete o cadastro de risco destes ativos com asset_upsert, perguntando-me o que não souber: "
  <> string.join(list.map(items, incomplete_line), "; ")
  <> "."
}

fn incomplete_line(item: RiskIncompleteItem) -> String {
  item.asset_name
  <> " (ativo "
  <> int.to_string(item.asset_id)
  <> "): falta "
  <> missing_label(item.missing)
}

/// The incomplete registrations the three reads reported, once each, in the
/// order they came.
pub fn all_incomplete(model: Model) -> List(RiskIncompleteItem) {
  let of = fn(value: Remote(a), get: fn(a) -> List(RiskIncompleteItem)) {
    case value {
      Loaded(data) -> get(data)
      _ -> []
    }
  }
  list.flatten([
    of(model.exposure, fn(d: ExposureGetResponse) { d.incomplete }),
    of(model.concentration, fn(d: ConcentrationGetResponse) { d.incomplete }),
    of(model.liquidity, fn(d: LiquidityGetResponse) { d.incomplete }),
  ])
  |> list.unique
}

/// Assets whose registration lacks a risk attribute, with the AI request.
fn render_incomplete(
  model: Model,
  items: List(RiskIncompleteItem),
) -> Element(Msg) {
  let key = "incomplete"
  case items {
    [] -> element.none()
    _ -> {
      let prompt = incomplete_prompt(items)
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--warning"),
          attribute.role("note"),
        ],
        [
          html.div([], [
            html.p([attribute.class("type-meta-bold")], [
              element.text("Cadastro incompleto"),
            ]),
            html.ul(
              [attribute.class("pfip-plain-list")],
              list.map(items, fn(item) {
                html.li([attribute.class("type-meta")], [
                  element.text(incomplete_line(item)),
                ])
              }),
            ),
            ai_prompt.view(
              prompt,
              clipboard.state(model.clipboard, key),
              Clipboard(clipboard.Copy(key, prompt)),
            ),
          ]),
        ],
      )
    }
  }
}

// ---------------------------------------------------------------------------
// 1. Exposição
// ---------------------------------------------------------------------------

fn render_exposure_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let selectors =
    html.div([attribute.class("pfip-filter-bar")], [
      toggle_group(
        "Dimensão da exposição",
        list.map(route.exposure_dimensions, fn(d) { #(d, dimension_label(d)) }),
        model.dimension,
        ChangeDimension,
      ),
      toggle_group(
        "Recorte da exposição",
        [
          #("total", scope_label("total")),
          #("investable", scope_label("investable")),
        ],
        model.scope,
        ChangeScope,
      ),
    ])

  // The incomplete-registration notice only exists once data arrives. It
  // sits under the selectors, arriving with the exposure it explains, so the
  // dimension and scope buttons never move under a finger.
  section("risk-exposure-title", "Exposição", highlight_class, [
    selectors,
    ..remote_body(model.exposure, "exposição", fn(data) {
      [
        render_incomplete(model, all_incomplete(model)),
        ..exposure_body(model, data, discreet)
      ]
    })
  ])
}

fn exposure_body(
  model: Model,
  data: ExposureGetResponse,
  discreet: Bool,
) -> List(Element(Msg)) {
  let scope_text = string.lowercase(scope_label(data.scope))
  let items =
    list.map(data.items, fn(item) {
      chart.BarItem(
        label: case item.adjusted {
          True -> item.label <> " (ajustado)"
          False -> item.label
        },
        share_pct: option.unwrap(common.parse_plot_float(item.share_pct), 0.0),
        formatted_pct: format.format_percent(item.share_pct),
        formatted_value: format.format_money(item.value_brl, "BRL", False),
        has_value: True,
      )
    })
  let spec =
    chart.HorizontalBar(chart.HorizontalBarSeries(
      id: "risk-exposure",
      title: "Exposição por "
        <> string.lowercase(dimension_label(data.dimension)),
      subtitle: "Participação no " <> scope_text,
      denominator_label: "Participação no " <> scope_text,
      items: items,
      quality_notice: None,
    ))
  [
    common.quality_meta_bar(data.quality),
    html.div([attribute.class("pfip-kpi-grid")], [
      kpi_card(
        "Total considerado",
        common.money_view(data.total_brl, "BRL", discreet),
        Some(scope_label(data.scope)),
      ),
    ]),
    case data.items {
      [] ->
        common.empty_state(
          "Nada a mostrar",
          "Não há posições com valor neste recorte.",
          None,
        )
      _ ->
        chart.view(spec, model.exposure_mode, discreet, ToggleExposureMode, [])
    },
    case list.any(data.items, fn(item) { item.adjusted }) {
      True ->
        meta(
          "\"Ajustado\": ao menos um ativo do grupo tem o atributo definido no cadastro, no lugar da regra do tipo.",
        )
      False -> element.none()
    },
  ]
}

// ---------------------------------------------------------------------------
// 2. Concentração
// ---------------------------------------------------------------------------

fn render_concentration_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  section(
    "risk-concentration-title",
    "Concentração",
    highlight_class <> " pfip-region--delay-1",
    remote_body(model.concentration, "concentração", fn(data) {
      concentration_body(data, discreet)
    }),
  )
}

fn group_card(label: String, group: Option(types.GroupShare)) -> Element(Msg) {
  case group {
    Some(g) ->
      kpi_card(
        label,
        element.text(format.format_percent(g.share_pct)),
        Some(g.label),
      )
    None -> kpi_card(label, element.text("—"), Some("Sem dado no cadastro"))
  }
}

fn concentration_body(
  data: ConcentrationGetResponse,
  discreet: Bool,
) -> List(Element(Msg)) {
  let has_limits =
    data.limits.max_asset_pct != None
    || data.limits.max_issuer_pct != None
    || data.limits.max_institution_pct != None
  [
    common.quality_meta_bar(data.quality),
    html.div([attribute.class("pfip-kpi-grid")], [
      kpi_card(
        "Carteira investível",
        common.money_view(data.investable_total_brl, "BRL", discreet),
        None,
      ),
      kpi_card(
        "Cinco maiores posições",
        element.text(format.format_percent(data.top5_share_pct)),
        Some("Da carteira investível"),
      ),
      kpi_card(
        "Índice de concentração",
        element.text(format_index(data.concentration_index)),
        Some("Soma dos quadrados das participações, de 0 a 1"),
      ),
      group_card("Maior emissor", data.largest_issuer),
      group_card("Maior instituição", data.largest_institution),
    ]),
    case data.top_positions {
      [] -> element.none()
      items ->
        table(
          caption("Maiores posições"),
          [text_th("Ativo"), num_th("Valor"), num_th("Participação")],
          list.map(items, fn(item) {
            html.tr([], [
              row_th(item.asset_name),
              money_td(item.value_brl, discreet),
              pct_td(item.share_pct),
            ])
          }),
        )
    },
    case has_limits, data.limit_breaches {
      False, _ ->
        meta(
          "A política não define tetos de concentração por ativo, emissor ou instituição.",
        )
      True, [] -> meta("Nenhum teto da política excedido.")
      True, breaches ->
        table(
          caption("Excessos sobre os tetos da política"),
          [
            text_th("Escopo"),
            text_th("Nome"),
            num_th("Participação"),
            num_th("Teto"),
            num_th("Valor acima do teto"),
          ],
          list.map(breaches, fn(b) {
            html.tr([], [
              html.td([], [
                badge.view(badge.Warning, breach_scope_label(b.scope)),
              ]),
              row_th(b.label),
              pct_td(b.share_pct),
              pct_td(b.limit_pct),
              money_td(b.excess_brl, discreet),
            ])
          }),
        )
    },
  ]
}

// ---------------------------------------------------------------------------
// 3. FGC
// ---------------------------------------------------------------------------

fn render_fgc_section(model: Model, discreet: Bool) -> Element(Msg) {
  section(
    "risk-fgc-title",
    "FGC",
    " pfip-region--delay-1",
    remote_body(model.concentration, "FGC", fn(data) {
      case data.fgc {
        None -> [meta("Nenhuma aplicação coberta pelo FGC na carteira.")]
        Some(fgc) -> fgc_body(fgc, discreet)
      }
    }),
  )
}

fn fgc_body(fgc: FgcBlock, discreet: Bool) -> List(Element(Msg)) {
  // The limits are public rules, not the person's values: shown in discreet mode.
  let rule_text =
    case fgc.per_institution_limit {
      Some(limit) ->
        "Limite por instituição ou conglomerado: "
        <> format.format_money(limit, "BRL", False)
        <> ". "
      None -> ""
    }
    <> "Teto global: "
    <> format.format_money(fgc.global_cap_brl, "BRL", False)
    <> case fgc.verified_on {
      Some(date) -> ". Regra conferida em " <> format.format_date(date) <> "."
      None -> "."
    }
  [
    meta(rule_text),
    table(
      caption("Cobertura por grupo de emissor"),
      [
        text_th("Grupo do emissor"),
        num_th("Coberto"),
        num_th("Dentro do limite"),
        num_th("Acima do limite"),
      ],
      list.map(fgc.groups, fn(g) {
        html.tr([], [
          row_th(g.issuer_group),
          money_td(g.covered_brl, discreet),
          money_td(g.within_limit_brl, discreet),
          money_td(g.above_limit_brl, discreet),
        ])
      }),
    ),
    html.div([attribute.class("pfip-kpi-grid")], [
      kpi_card(
        "Dentro dos limites",
        common.money_view(fgc.within_limit_total_brl, "BRL", discreet),
        Some("Soma dos grupos, até o limite de cada um"),
      ),
      kpi_card(
        "Acima do teto global",
        common.money_view(fgc.above_global_cap_brl, "BRL", discreet),
        None,
      ),
    ]),
  ]
}

// ---------------------------------------------------------------------------
// 4. Liquidez
// ---------------------------------------------------------------------------

fn render_liquidity_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  section(
    "risk-liquidity-title",
    "Liquidez",
    highlight_class <> " pfip-region--delay-2",
    remote_body(model.liquidity, "liquidez", fn(data) {
      liquidity_body(data, discreet)
    }),
  )
}

fn liquidity_body(
  data: LiquidityGetResponse,
  discreet: Bool,
) -> List(Element(Msg)) {
  [
    common.quality_meta_bar(data.quality),
    html.div([attribute.class("pfip-kpi-grid")], [
      kpi_card(
        "Disponível na hora",
        common.money_view(data.available_immediate_brl, "BRL", discreet),
        None,
      ),
      kpi_card(
        "Disponível em até 5 dias úteis",
        common.money_view(data.available_5_business_days_brl, "BRL", discreet),
        None,
      ),
    ]),
    table(
      caption("Patrimônio por faixa de liquidez"),
      [text_th("Faixa"), num_th("Valor"), num_th("Participação")],
      list.map(data.buckets, fn(b) {
        html.tr([], [
          row_th(b.label),
          money_td(b.value_brl, discreet),
          pct_td(b.share_pct),
        ])
      }),
    ),
    render_reserve(data.reserve, discreet),
    render_maturities(data, discreet),
  ]
}

pub fn reserve_status_label(status: String) -> String {
  case status {
    "ok" -> "Reserva atendida"
    "short" -> "Reserva abaixo do mínimo"
    "unavailable" -> "Sem despesa para calcular"
    _ -> "Reserva não definida"
  }
}

fn render_reserve(reserve: ReserveCheck, discreet: Bool) -> Element(Msg) {
  let tone = case reserve.status {
    "ok" -> badge.Positive
    "short" -> badge.Warning
    _ -> badge.Neutral
  }
  let rule_text = case reserve.rule_amount, reserve.rule_months {
    Some(amount), _ ->
      "Regra da política: valor fixo de "
      <> format.format_money(amount, "BRL", discreet)
      <> "."
    None, Some(months) ->
      "Regra da política: "
      <> string.replace(months, ".", ",")
      <> " meses de despesa."
    None, None -> "A política não define a reserva de emergência."
  }
  let optional_card = fn(label: String, amount: Option(String)) {
    case amount {
      Some(value) ->
        kpi_card(label, common.money_view(value, "BRL", discreet), None)
      None -> element.none()
    }
  }
  html.div([attribute.class("pfip-subsection")], [
    html.div([attribute.class("pfip-section-header")], [
      html.h3([attribute.class("type-ui-bold")], [
        element.text("Reserva de emergência"),
      ]),
      badge.view(tone, reserve_status_label(reserve.status)),
    ]),
    meta(rule_text),
    case reserve.status {
      "unavailable" ->
        meta(
          "A regra pede meses de despesa, e não há despesa média registrada no fluxo de caixa.",
        )
      _ -> element.none()
    },
    case reserve.status {
      "not_defined" -> element.none()
      _ ->
        html.div([attribute.class("pfip-kpi-grid")], [
          optional_card("Despesa mensal média", reserve.monthly_expense),
          optional_card("Reserva exigida", reserve.required),
          kpi_card(
            "Disponível na hora",
            common.money_view(reserve.available, "BRL", discreet),
            None,
          ),
          optional_card("Falta para a reserva", reserve.shortfall),
        ])
    },
  ])
}

fn render_maturities(
  data: LiquidityGetResponse,
  discreet: Bool,
) -> Element(Msg) {
  let horizon = int.to_string(data.horizon_months)
  html.div([attribute.class("pfip-subsection")], [
    html.h3([attribute.class("type-ui-bold")], [
      element.text("Calendário de vencimentos"),
    ]),
    case data.maturities {
      [] -> meta("Nenhum título vence nos próximos " <> horizon <> " meses.")
      months ->
        table(
          html.caption([attribute.class("sr-only")], [
            element.text(
              "Títulos que vencem nos próximos " <> horizon <> " meses",
            ),
          ]),
          [text_th("Mês"), text_th("Títulos"), num_th("Valor")],
          list.map(months, fn(m) {
            html.tr([], [
              row_th(month_label(m.month)),
              html.td([], [
                html.ul(
                  [attribute.class("pfip-plain-list")],
                  list.map(m.items, fn(item) {
                    html.li([], [
                      element.text(
                        item.asset_name
                        <> " · "
                        <> format.format_date(item.maturity_date),
                      ),
                      case item.matured {
                        True -> badge.view(badge.Warning, "Vencido")
                        False -> element.none()
                      },
                    ])
                  }),
                ),
              ]),
              money_td(m.amount, discreet),
            ])
          }),
        )
    },
  ])
}

// ---------------------------------------------------------------------------
// 5. Estresse
// ---------------------------------------------------------------------------

fn render_stress_section(model: Model, discreet: Bool) -> Element(Msg) {
  section(
    "risk-stress-title",
    "Estresse",
    " pfip-region--delay-2",
    remote_body(model.stress, "cenários de estresse", fn(data) {
      stress_body(model, data, discreet)
    }),
  )
}

fn stress_name(result: StressRunResult) -> String {
  case result.stress_scenario {
    Some(s) -> s.name
    None -> "Cenário informado"
  }
}

fn stress_body(
  model: Model,
  data: StressTestRunResponse,
  discreet: Bool,
) -> List(Element(Msg)) {
  let #(empty, filled) = list.partition(data.results, fn(r) { r.empty })
  let notes =
    list.append(
      filled
        |> list.flat_map(fn(r) { r.approximations })
        |> list.unique,
      filled
        |> list.flat_map(fn(r) {
          list.map(r.not_shocked, fn(n) {
            "Sem choque — "
            <> n.asset_name
            <> ": "
            <> not_shocked_reason(n.reason)
          })
        })
        |> list.unique,
    )
  [
    common.quality_meta_bar(data.quality),
    case filled {
      [] -> meta("Nenhum cenário com percentuais definidos.")
      results ->
        table(
          caption("Efeito de cada cenário"),
          [
            text_th("Cenário"),
            text_th("Choques"),
            num_th("Perda do patrimônio"),
            num_th("% do patrimônio"),
            num_th("Perda da carteira"),
            num_th("% da carteira"),
            text_th("Posições que mais pesam"),
          ],
          list.map(results, fn(r) {
            html.tr([], [
              row_th(stress_name(r)),
              html.td([attribute.class("type-meta")], [
                element.text(string.join(list.map(r.shocks, shock_text), "; ")),
              ]),
              money_td(r.total.loss, discreet),
              pct_td(r.total.loss_pct),
              money_td(r.investable.loss, discreet),
              pct_td(r.investable.loss_pct),
              html.td([], [
                element.text(
                  r.top_contributors
                  |> list.take(3)
                  |> list.map(fn(c) { c.asset_name })
                  |> string.join(", "),
                ),
              ]),
            ])
          }),
        )
    },
    case notes {
      [] -> element.none()
      _ ->
        html.ul(
          [attribute.class("pfip-plain-list")],
          list.map(notes, fn(text) {
            html.li([attribute.class("type-meta")], [element.text(text)])
          }),
        )
    },
    render_empty_scenarios(model, empty),
  ]
}

/// The request for the AI to ask the person for the percentages of scenarios
/// still empty (Q-62). Neither the page nor the request suggests a number.
pub fn empty_scenarios_prompt(names: List(String)) -> String {
  "Quero definir os choques dos cenários de estresse sem percentuais ("
  <> string.join(names, ", ")
  <> "). Pergunte-me o percentual de cada fator, um cenário por vez, e registre-os com stress_scenario_upsert. Não sugira números."
}

fn render_empty_scenarios(
  model: Model,
  empty: List(StressRunResult),
) -> Element(Msg) {
  case empty {
    [] -> element.none()
    items -> {
      let names = list.map(items, stress_name)
      let prompt = empty_scenarios_prompt(names)
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--info"),
          attribute.role("note"),
        ],
        [
          html.div([], [
            html.p([attribute.class("type-meta-bold")], [
              element.text("Cenários sem percentuais"),
            ]),
            meta(
              string.join(names, ", ")
              <> ". Um cenário vazio não altera nenhum valor até receber os choques.",
            ),
            ai_prompt.view(
              prompt,
              clipboard.state(model.clipboard, "stress-empty"),
              Clipboard(clipboard.Copy("stress-empty", prompt)),
            ),
          ]),
        ],
      )
    }
  }
}

// ---------------------------------------------------------------------------
// 6. Histórico
// ---------------------------------------------------------------------------

fn render_history_section(model: Model) -> Element(Msg) {
  section(
    "risk-history-title",
    "Histórico",
    " pfip-region--delay-3",
    remote_body(model.history, "histórico", history_body),
  )
}

fn history_body(data: RiskHistoryGetResponse) -> List(Element(Msg)) {
  let period_text = case data.from {
    Some(from) ->
      "De " <> format.format_date(from) <> " a " <> format.format_date(data.to)
    None -> "Até " <> format.format_date(data.to)
  }
  let all_missing =
    data.volatility_pct == None
    && data.max_drawdown == None
    && data.worst_month == None
    && data.negative_months_pct == None
  case all_missing {
    True -> [
      meta(period_text),
      common.empty_state(
        "Histórico insuficiente",
        "Ainda não há retratos diários e meses completos suficientes para medir a volatilidade, a maior queda e o pior mês.",
        None,
      ),
    ]
    False -> [
      meta(
        period_text
        <> " · "
        <> int.to_string(data.daily_returns)
        <> " retornos diários · "
        <> int.to_string(data.complete_months)
        <> " meses completos",
      ),
      html.div([attribute.class("pfip-kpi-grid")], [
        kpi_card(
          "Volatilidade anualizada",
          element.text(option_pct(data.volatility_pct)),
          None,
        ),
        case data.max_drawdown {
          Some(d) ->
            kpi_card(
              "Maior queda",
              element.text(format.format_percent(d.pct)),
              Some(
                format.format_date(d.peak_date)
                <> " a "
                <> format.format_date(d.trough_date),
              ),
            )
          None -> kpi_card("Maior queda", element.text("—"), None)
        },
        case data.worst_month {
          Some(m) ->
            kpi_card(
              "Pior mês",
              element.text(format.format_signed_percent(m.return_pct)),
              Some(month_label(m.month)),
            )
          None -> kpi_card("Pior mês", element.text("—"), None)
        },
        kpi_card(
          "Meses negativos",
          element.text(option_pct(data.negative_months_pct)),
          None,
        ),
      ]),
      case data.insufficient {
        [] -> element.none()
        measures ->
          meta(
            "Histórico insuficiente para: "
            <> string.join(list.map(measures, insufficient_label), ", ")
            <> ".",
          )
      },
    ]
  }
}

fn option_pct(value: Option(String)) -> String {
  case value {
    Some(pct) -> format.format_percent(pct)
    None -> "—"
  }
}
