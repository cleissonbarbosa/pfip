//// Goals and projections screen (`/goals` — Metas · Fase 6).
////
//// Reading order per `docs/interface/dashboard.md`:
//// 1. Metas: progresso, data projetada em cada cenário de premissas, aporte
////    necessário e folga ou atraso; com a simulação, a chance de alcançar
//// 2. Projeção: uma linha por cenário, em reais de hoje, com a faixa entre os
////    percentis 10 e 90 da simulação quando há volatilidade na política
//// 3. Premissas usadas, com a origem de cada uma
////
//// Without assumptions, the page explains what is missing and suggests the
//// request for the AI. The page asks for the simulation first and, when the
//// policy lacks the volatility of a class, falls back to the deterministic
//// projection. ZERO calculations happen here — formatting only.

import api/client
import api/types.{
  type AssumptionsUsed, type GoalItem, type GoalListResponse,
  type ProjectionRunResponse, type ProjectionScenario, type SimulationView,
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
import page/performance
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import ui/ai_prompt
import ui/chart
import ui/clipboard
import ui/controls

pub type Model {
  Model(
    goals: Remote(GoalListResponse),
    projection: Remote(ProjectionRunResponse),
    /// Why the simulation is absent, when the policy lacks a volatility.
    simulation_note: Option(String),
    chart_mode: chart.ViewMode,
    reloading: Bool,
    live_highlight: Bool,
    clipboard: clipboard.Model(String),
  )
}

pub type Msg {
  GotGoals(Result(GoalListResponse, ApiError))
  /// `True` when the request carried the simulation.
  GotProjection(Bool, Result(ProjectionRunResponse, ApiError))
  ToggleChartMode
  Clipboard(clipboard.Msg(String))
  RetryAll
}

pub const assumptions_missing_code = "assumptions_missing"

pub fn init() -> #(Model, Effect(Msg)) {
  #(
    Model(
      goals: Loading,
      projection: Loading,
      simulation_note: None,
      chart_mode: chart.ChartView,
      reloading: False,
      live_highlight: False,
      clipboard: clipboard.init(),
    ),
    fetch_all(),
  )
}

/// Reloads in place (SSE `goals`, `policy`, `networth`, `entries`,
/// `positions`, `prices`), keeping the view mode.
pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(Model(..model, reloading: True, live_highlight: False), fetch_all())
}

fn fetch_all() -> Effect(Msg) {
  effect.batch([
    client.list_goals(GotGoals),
    client.run_projection(True, fn(r) { GotProjection(True, r) }),
  ])
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotGoals(Ok(data)) -> #(
      settle(Model(..model, goals: Loaded(data))),
      effect.none(),
    )
    GotGoals(Error(err)) -> #(
      settle(Model(..model, goals: Failed(err))),
      effect.none(),
    )

    GotProjection(True, Ok(data)) -> #(
      settle(Model(..model, projection: Loaded(data), simulation_note: None)),
      effect.none(),
    )

    // The simulation needs the volatility of every class: without it, the
    // deterministic projection still answers, and the page says why.
    GotProjection(True, Error(err)) if err.code == assumptions_missing_code -> #(
      Model(..model, simulation_note: Some(err.message)),
      client.run_projection(False, fn(r) { GotProjection(False, r) }),
    )

    GotProjection(True, Error(err)) -> #(
      settle(Model(..model, projection: Failed(err))),
      effect.none(),
    )

    GotProjection(False, Ok(data)) -> #(
      settle(Model(..model, projection: Loaded(data))),
      effect.none(),
    )

    GotProjection(False, Error(err)) -> #(
      settle(Model(..model, projection: Failed(err), simulation_note: None)),
      effect.none(),
    )

    ToggleChartMode -> #(
      Model(..model, chart_mode: case model.chart_mode {
        chart.ChartView -> chart.TableView
        chart.TableView -> chart.ChartView
      }),
      effect.none(),
    )

    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(Model(..model, clipboard: next), effect.map(fx, Clipboard))
    }

    RetryAll -> init()
  }
}

/// The reload badge leaves, and the highlight comes, when both reads arrived.
fn settle(model: Model) -> Model {
  let pending = case model.goals, model.projection {
    Loading, _ | _, Loading -> True
    _, _ -> False
  }
  case model.reloading, pending {
    True, False -> Model(..model, reloading: False, live_highlight: True)
    _, _ -> model
  }
}

// ---------------------------------------------------------------------------
// Labels
// ---------------------------------------------------------------------------

pub fn scenario_label(name: String) -> String {
  case name {
    "base" -> "Base"
    "pessimistic" -> "Pessimista"
    "optimistic" -> "Otimista"
    other -> other
  }
}

pub fn goal_kind_label(kind: String) -> String {
  case kind {
    "amount" -> "Valor"
    "financial_independence" -> "Independência financeira"
    "income" -> "Renda"
    other -> other
  }
}

/// `-134` → `"134 meses de atraso"`; `1` → `"1 mês de folga"`.
pub fn slack_label(slack: Option(Int)) -> String {
  case slack {
    None -> "—"
    Some(0) -> "No prazo"
    Some(n) if n > 0 -> months_text(n) <> " de folga"
    Some(n) -> months_text(int.absolute_value(n)) <> " de atraso"
  }
}

fn months_text(n: Int) -> String {
  case n {
    1 -> "1 mês"
    _ -> int.to_string(n) <> " meses"
  }
}

pub fn source_label(source: String) -> String {
  case source {
    "input" -> "informada"
    "policy" -> "política"
    "derived" -> "calculada"
    "default" -> "padrão"
    "missing" -> "não definida"
    other -> other
  }
}

fn assumption_name(key: String) -> String {
  case key {
    "expected_real_return" -> "Retorno real esperado"
    "expected_volatility" -> "Volatilidade esperada"
    "inflation" -> "Inflação"
    "withdrawal_rate" -> "Taxa de retirada"
    "monthly_contribution" -> "Aporte mensal"
    "contribution_growth" -> "Crescimento real do aporte"
    "goods_real_growth" -> "Valorização real dos bens"
    "scenarios" -> "Cenários"
    "scenario" -> "Cenário dos alertas"
    other -> other
  }
}

/// `"scenarios.pessimistic.expected_real_return.acoes_br"` →
/// `"Pessimista · Retorno real esperado · acoes_br"`.
pub fn assumption_path_label(path: String) -> String {
  case string.split(path, ".") {
    ["scenarios", scenario, ..rest] ->
      string.join(
        [scenario_label(scenario), ..list.index_map(rest, segment_label)],
        " · ",
      )
    segments -> string.join(list.index_map(segments, segment_label), " · ")
  }
}

fn segment_label(segment: String, index: Int) -> String {
  case index {
    0 -> assumption_name(segment)
    _ ->
      case assumption_name(segment) {
        name if name != segment -> name
        _ -> segment
      }
  }
}

/// The request for the AI when the policy lacks the assumptions.
pub const assumptions_prompt =
  "Quero projetar meu patrimônio e acompanhar minhas metas. Veja com projection_run o que falta nas premissas, pergunte-me o retorno real esperado de cada classe da política (e a volatilidade, para a simulação) e grave com policy_set. Não sugira números."

pub const volatility_prompt =
  "Quero a simulação da projeção. Veja com projection_run quais classes não têm volatilidade esperada, pergunte-me o desvio padrão anual de cada uma e grave em policy_set (rules.assumptions.expected_volatility). Não sugira números."

pub const goal_prompt =
  "Quero registrar uma meta financeira. Pergunte-me o nome, o tipo (valor, independência financeira ou renda), o valor e a data desejada, e grave com goal_upsert."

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
        html.h1([attribute.class("type-page-title")], [element.text("Metas")]),
        html.p([attribute.class("type-meta")], [
          case model.goals {
            Loaded(data) ->
              element.text("Posição de " <> format.format_date(data.as_of))
            Loading -> common.skeleton_text("Posição de 00/00/0000")
            _ -> element.text("Metas, projeção do patrimônio e premissas.")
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
    render_goals_section(model, discreet, highlight_class),
    render_projection_section(model, discreet, highlight_class),
    render_assumptions_section(model, discreet),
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

fn meta(text: String) -> Element(Msg) {
  html.p([attribute.class("type-meta")], [element.text(text)])
}

fn text_th(label: String) -> Element(Msg) {
  html.th([attribute.scope("col")], [element.text(label)])
}

fn num_th(label: String) -> Element(Msg) {
  html.th([attribute.scope("col"), attribute.class("pfip-num")], [
    element.text(label),
  ])
}

fn money_td(amount: Option(String), discreet: Bool) -> Element(Msg) {
  html.td([attribute.class("pfip-num")], [
    case amount {
      Some(value) -> common.money_view(value, "BRL", discreet)
      None -> element.text("—")
    },
  ])
}

fn pct_text(pct: Option(String)) -> String {
  case pct {
    Some(value) -> format.format_percent(value)
    None -> "—"
  }
}

fn prompt_notice(
  model: Model,
  key: String,
  title: String,
  lines: List(String),
  prompt: String,
) -> Element(Msg) {
  html.div(
    [attribute.class("pfip-notice pfip-notice--info"), attribute.role("note")],
    [
      html.div([], [
        html.p([attribute.class("type-meta-bold")], [element.text(title)]),
        ..list.append(list.map(lines, meta), [
          ai_prompt.view(
            prompt,
            clipboard.state(model.clipboard, key),
            Clipboard(clipboard.Copy(key, prompt)),
          ),
        ])
      ]),
    ],
  )
}

// ---------------------------------------------------------------------------
// 1. Metas
// ---------------------------------------------------------------------------

fn render_goals_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let body = case model.goals {
    NotAsked -> [common.not_asked_state("Metas", "Aguardando consulta.")]
    Loading -> [common.loading_state("metas")]
    Failed(err) -> [
      common.error_state("Não foi possível carregar as metas", err, RetryAll),
    ]
    Loaded(data) ->
      case data.items {
        [] -> [
          performance.render_warnings(data.warnings),
          prompt_notice(
            model,
            "goal",
            "Nenhuma meta registrada",
            [
              "As metas são registradas pelo cliente de IA. Cada uma mostra o progresso, a data projetada e o aporte necessário.",
            ],
            goal_prompt,
          ),
        ]
        items -> [
          performance.render_warnings(data.warnings),
          goals_table(model, items, discreet),
          performance.render_warnings(goal_warnings(items)),
          case data.assumptions_used {
            Some(used) ->
              case used.derived_monthly_contribution_brl {
                Some(amount) ->
                  html.p([attribute.class("type-meta")], [
                    element.text(
                      "Aporte mensal das projeções, pela média dos últimos 12 meses: ",
                    ),
                    common.money_view(amount, "BRL", discreet),
                  ])
                None -> element.none()
              }
            None -> element.none()
          },
        ]
      }
  }
  section("goals-list-title", "Metas", highlight_class, body)
}

/// The warnings of each goal, named, for the list under the table.
fn goal_warnings(items: List(GoalItem)) -> List(types.CalcWarning) {
  list.flat_map(items, fn(item) {
    list.map(item.warnings, fn(w) {
      types.CalcWarning(..w, message: item.goal.name <> ": " <> w.message)
    })
  })
}

fn simulation_of(model: Model) -> Option(SimulationView) {
  case model.projection {
    Loaded(p) -> p.simulation
    _ -> None
  }
}

fn goals_table(
  model: Model,
  items: List(GoalItem),
  discreet: Bool,
) -> Element(Msg) {
  let simulation = simulation_of(model)
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [element.text("Metas ativas, por prioridade")]),
      html.thead([], [
        html.tr(
          [],
          list.flatten([
            [
              text_th("Meta"),
              num_th("Alvo"),
              num_th("Atual"),
              num_th("Progresso"),
              text_th("Data desejada"),
              text_th("Data projetada"),
              num_th("Aporte necessário"),
              text_th("Folga"),
            ],
            case simulation {
              Some(_) -> [num_th("Chance de alcançar")]
              None -> []
            },
          ]),
        ),
      ]),
      html.tbody(
        [],
        list.map(items, fn(item) {
          html.tr(
            [],
            list.flatten([
              [
                html.th([attribute.scope("row")], [
                  html.span([attribute.class("type-ui-bold")], [
                    element.text(item.goal.name),
                  ]),
                  html.br([]),
                  html.span([attribute.class("type-meta")], [
                    element.text(goal_kind_label(item.goal.kind)),
                  ]),
                ]),
                money_td(item.target_brl, discreet),
                money_td(Some(item.current_brl), discreet),
                html.td([attribute.class("pfip-num")], [
                  element.text(pct_text(item.progress_pct)),
                ]),
                html.td([], [
                  element.text(case item.goal.target_date {
                    Some(date) -> format.format_date(date)
                    None -> "—"
                  }),
                ]),
                html.td([], [projected_list(item.projected)]),
                money_td(item.required_monthly_contribution_brl, discreet),
                html.td([], [element.text(slack_label(item.slack_months))]),
              ],
              case simulation {
                Some(sim) -> [
                  html.td([attribute.class("pfip-num")], [
                    element.text(
                      case
                        list.find(sim.goals, fn(g) { g.goal_id == item.goal.id })
                      {
                        Ok(g) -> pct_text(g.reach_share_pct)
                        Error(Nil) -> "—"
                      },
                    ),
                  ]),
                ]
                None -> []
              },
            ]),
          )
        }),
      ),
    ]),
  ])
}

fn projected_list(projected: List(#(String, Option(String)))) -> Element(Msg) {
  case projected {
    [] -> element.text("—")
    pairs ->
      html.ul(
        [attribute.class("pfip-plain-list")],
        list.map(pairs, fn(pair) {
          html.li([], [
            element.text(
              scenario_label(pair.0)
              <> ": "
              <> case pair.1 {
                Some(date) -> format.format_date(date)
                None -> "não alcança no horizonte"
              },
            ),
          ])
        }),
      )
  }
}

// ---------------------------------------------------------------------------
// 2. Projeção
// ---------------------------------------------------------------------------

fn render_projection_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let body = case model.projection {
    NotAsked -> [common.not_asked_state("Projeção", "Aguardando consulta.")]
    Loading -> [common.loading_state("projeção")]
    Failed(err) if err.code == assumptions_missing_code -> [
      prompt_notice(
        model,
        "assumptions",
        "Faltam premissas para projetar",
        [
          err.message,
          "A plataforma não traz valor de premissa: os retornos esperados são decididos por você e gravados na política.",
        ],
        assumptions_prompt,
      ),
    ]
    Failed(err) -> [
      common.error_state("Não foi possível projetar", err, RetryAll),
    ]
    Loaded(data) -> projection_body(model, data, discreet)
  }
  section(
    "goals-projection-title",
    "Projeção",
    highlight_class <> " pfip-region--delay-1",
    body,
  )
}

fn projection_body(
  model: Model,
  data: ProjectionRunResponse,
  discreet: Bool,
) -> List(Element(Msg)) {
  [
    performance.render_warnings(data.warnings),
    common.quality_meta_bar(data.quality),
    scenarios_table(data.scenarios, discreet),
    case data.scenarios {
      [] -> element.none()
      scenarios ->
        chart.view(
          projection_chart(data, scenarios),
          model.chart_mode,
          discreet,
          ToggleChartMode,
          [],
        )
    },
    case data.simulation, model.simulation_note {
      Some(sim), _ -> simulation_block(sim)
      None, Some(note) ->
        prompt_notice(
          model,
          "volatility",
          "Sem simulação",
          [note],
          volatility_prompt,
        )
      None, None -> element.none()
    },
  ]
}

fn scenarios_table(
  scenarios: List(ProjectionScenario),
  discreet: Bool,
) -> Element(Msg) {
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [element.text("Premissas de cada cenário")]),
      html.thead([], [
        html.tr([], [
          text_th("Cenário"),
          num_th("Retorno real ao ano"),
          num_th("Aporte mensal"),
          num_th("Crescimento real do aporte"),
          num_th("Inflação"),
        ]),
      ]),
      html.tbody(
        [],
        list.map(scenarios, fn(s) {
          html.tr([], [
            html.th([attribute.scope("row")], [
              element.text(scenario_label(s.name)),
            ]),
            html.td([attribute.class("pfip-num")], [
              element.text(format.format_percent(s.annual_return_pct)),
            ]),
            money_td(Some(s.monthly_contribution_brl), discreet),
            html.td([attribute.class("pfip-num")], [
              element.text(format.format_percent(s.contribution_growth_pct)),
            ]),
            html.td([attribute.class("pfip-num")], [
              element.text(pct_text(s.inflation_pct)),
            ]),
          ])
        }),
      ),
    ]),
  ])
}

/// One line per scenario of the real net worth, in reais de hoje, and the
/// band between the 10th and 90th percentiles of the simulation.
pub fn projection_chart(
  data: ProjectionRunResponse,
  scenarios: List(ProjectionScenario),
) -> chart.ChartSpec {
  let lines =
    list.map(scenarios, fn(s) {
      chart.SeriesLine(
        key: s.name,
        label: scenario_label(s.name),
        primary: s.name == "base",
        points: list.filter_map(s.points, fn(p) {
          case p.date {
            Some(date) ->
              Ok(chart.LinePoint(
                date: date,
                label: format.format_date(date),
                value: common.parse_plot_float(p.real),
                formatted_value: format.format_money(p.real, "BRL", False),
                partial_coverage: False,
              ))
            None -> Error(Nil)
          }
        }),
      )
    })
  let band = case data.simulation {
    Some(sim) ->
      list.filter_map(sim.bands, fn(b) {
        case
          b.date,
          common.parse_plot_float(b.p10),
          common.parse_plot_float(b.p90)
        {
          Some(date), Some(low), Some(high) ->
            Ok(chart.BandPoint(
              date: date,
              low: low,
              high: high,
              formatted: format.format_money(b.p10, "BRL", False)
                <> " a "
                <> format.format_money(b.p90, "BRL", False),
            ))
          _, _, _ -> Error(Nil)
        }
      })
    None -> []
  }
  let last_date = case list.first(scenarios) {
    Ok(s) ->
      case list.last(s.points) {
        Ok(p) -> option.unwrap(p.date, data.as_of)
        Error(Nil) -> data.as_of
      }
    Error(Nil) -> data.as_of
  }
  chart.Projection(chart.ProjectionSeries(
    id: "goals-projection",
    title: "Projeção do patrimônio investível",
    subtitle: "Em reais de hoje, descontada a inflação",
    period_label: format.format_date(data.as_of)
      <> " a "
      <> format.format_date(last_date),
    currency: "BRL",
    lines: lines,
    band: band,
    band_label: "Simulação: percentis 10 a 90",
    quality_notice: None,
  ))
}

fn simulation_block(sim: SimulationView) -> Element(Msg) {
  html.div([attribute.class("pfip-subsection")], [
    html.h3([attribute.class("type-ui-bold")], [
      element.text(
        "Simulação por sorteio (" <> int.to_string(sim.runs) <> " sorteios)",
      ),
    ]),
    case sim.goals {
      [] -> element.none()
      goals ->
        html.div([attribute.class("pfip-table-scroll")], [
          html.table([attribute.class("pfip-table")], [
            html.caption([], [element.text("Chance de alcançar cada meta")]),
            html.thead([], [
              html.tr([], [
                text_th("Meta"),
                num_th("Sorteios que alcançam na data"),
                text_th("Data mediana"),
              ]),
            ]),
            html.tbody(
              [],
              list.map(goals, fn(g) {
                html.tr([], [
                  html.th([attribute.scope("row")], [element.text(g.name)]),
                  html.td([attribute.class("pfip-num")], [
                    element.text(case g.reach_share_pct {
                      Some(pct) -> format.format_percent(pct)
                      None -> "Sem data desejada"
                    }),
                  ]),
                  html.td([], [
                    element.text(case g.median_date {
                      Some(date) -> format.format_date(date)
                      None -> "Não alcança no horizonte"
                    }),
                  ]),
                ])
              }),
            ),
          ]),
        ])
    },
    html.ul(
      [attribute.class("pfip-plain-list")],
      list.map(sim.notes, fn(note) {
        html.li([attribute.class("type-meta")], [element.text(note)])
      }),
    ),
  ])
}

// ---------------------------------------------------------------------------
// 3. Premissas
// ---------------------------------------------------------------------------

fn render_assumptions_section(model: Model, discreet: Bool) -> Element(Msg) {
  case model.projection {
    Loaded(data) ->
      section(
        "goals-assumptions-title",
        "Premissas usadas",
        " pfip-region--delay-2",
        assumptions_body(data.assumptions_used, discreet),
      )
    _ -> element.none()
  }
}

fn assumptions_body(
  used: AssumptionsUsed,
  discreet: Bool,
) -> List(Element(Msg)) {
  let source_of = fn(path: String) {
    let top = case string.split(path, ".") {
      [first, ..] -> first
      [] -> path
    }
    case list.key_find(used.sources, top) {
      Ok(source) -> source_label(source)
      Error(Nil) -> ""
    }
  }
  let value_rows =
    list.map(used.values, fn(pair) {
      let #(path, value) = pair
      let shown = case
        string.starts_with(path, "monthly_contribution"),
        common.parse_plot_float(value)
      {
        True, _ -> format.format_money(value, "BRL", discreet)
        False, Some(_) -> string.replace(value, ".", ",") <> "%"
        False, None -> value
      }
      #(assumption_path_label(path), shown, source_of(path))
    })
  let missing_rows =
    used.sources
    |> list.filter(fn(pair) { pair.1 == "missing" })
    |> list.map(fn(pair) {
      #(assumption_name(pair.0), "—", source_label(pair.1))
    })
  [
    meta(
      "Valores anuais, em percentual, e a origem de cada um: informada na chamada, da política, calculada pela plataforma ou padrão.",
    ),
    html.div([attribute.class("pfip-table-scroll")], [
      html.table([attribute.class("pfip-table")], [
        html.caption([attribute.class("sr-only")], [
          element.text("Premissas usadas na projeção"),
        ]),
        html.thead([], [
          html.tr([], [text_th("Premissa"), num_th("Valor"), text_th("Origem")]),
        ]),
        html.tbody(
          [],
          list.map(list.append(value_rows, missing_rows), fn(row) {
            let #(label, value, source) = row
            html.tr([], [
              html.th([attribute.scope("row")], [element.text(label)]),
              html.td([attribute.class("pfip-num")], [element.text(value)]),
              html.td([], [element.text(source)]),
            ])
          }),
        ),
      ]),
    ]),
  ]
}
