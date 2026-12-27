//// Allocation screen (`/allocation` — Alocação · Fase 3).
////
//// Canonical reading order per `docs/interface/design/telas-e-fluxos.md`:
//// 1. Política ativa e data (versão, vigência, regras, texto em bloco opaco e histórico)
//// 2. Atual e alvo por classe (tabela + visualização `.pfip-alloc-bar`, alternável)
//// 3. Simulação de aporte (`contribution_simulate`, somente leitura, selo Simulação)
//// 4. Simulação de rebalanceamento (`rebalance_simulate`, com o imposto estimado
////    por classe, o total e as posições sem estimativa · Fase 7)
////
//// ZERO financial calculations happen here — formatting and visual coordinate
//// plotting only (`AGENTS.md` rules 2 and 3).

import api/client
import api/types.{
  type AllocationGetResponse, type AllocationPolicyRecord,
  type AllocationPolicySummary, type ClassAllocationItem, type ClassPositionItem,
  type ContributionClassItem, type ContributionSimulateResponse,
  type PolicyGetResponse, type RebalanceClassItem,
  type RebalanceSimulateResponse, type TaxNotEstimatedItem,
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
import ui/ai_prompt
import ui/badge
import ui/chart
import ui/clipboard
import ui/controls
import ui/icons

pub type Model {
  Model(
    policy: Remote(PolicyGetResponse),
    allocation: Remote(AllocationGetResponse),
    view_mode: chart.ViewMode,
    reloading: Bool,
    live_highlight: Bool,
    // Contribution simulation form & result
    contribution_amount: String,
    contribution_amount_error: Option(String),
    excluded_classes: List(String),
    contribution_result: Remote(ContributionSimulateResponse),
    contribution_success: Bool,
    // Rebalance simulation form & result
    rebalance_mode: String,
    rebalance_result: Remote(RebalanceSimulateResponse),
    rebalance_success: Bool,
    // Clipboard feedback key ("policy" | "contribution" | "rebalance")
    clipboard: clipboard.Model(String),
  )
}

pub type Msg {
  GotPolicy(Result(PolicyGetResponse, ApiError))
  GotAllocation(Result(AllocationGetResponse, ApiError))
  ToggleViewMode
  ContributionAmountInput(String)
  ToggleExcludeClass(String)
  SubmitContributionSimulation
  GotContributionSimulation(Result(ContributionSimulateResponse, ApiError))
  ResetContribution
  SelectRebalanceMode(String)
  SubmitRebalanceSimulation
  GotRebalanceSimulation(Result(RebalanceSimulateResponse, ApiError))
  ResetRebalance
  Clipboard(clipboard.Msg(String))
  RetryAll
}

pub fn init() -> #(Model, Effect(Msg)) {
  let model =
    Model(
      policy: Loading,
      allocation: Loading,
      view_mode: chart.TableView,
      reloading: False,
      live_highlight: False,
      contribution_amount: "",
      contribution_amount_error: None,
      excluded_classes: [],
      contribution_result: NotAsked,
      contribution_success: False,
      rebalance_mode: "to_target",
      rebalance_result: NotAsked,
      rebalance_success: False,
      clipboard: clipboard.init(),
    )
  #(model, fetch_all())
}

/// Reloads policy and allocation in place without discarding currently displayed
/// values or simulation inputs.
pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(Model(..model, reloading: True, live_highlight: False), fetch_all())
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotPolicy(Ok(data)) -> #(
      Model(
        ..model,
        policy: Loaded(data),
        reloading: False,
        live_highlight: model.live_highlight || model.reloading,
      ),
      effect.none(),
    )

    GotPolicy(Error(err)) -> #(
      Model(..model, policy: Failed(err), reloading: False),
      effect.none(),
    )

    GotAllocation(Ok(data)) -> #(
      Model(
        ..model,
        allocation: Loaded(data),
        reloading: False,
        live_highlight: model.live_highlight || model.reloading,
      ),
      effect.none(),
    )

    GotAllocation(Error(err)) -> #(
      Model(..model, allocation: Failed(err), reloading: False),
      effect.none(),
    )

    ToggleViewMode -> {
      let next_mode = case model.view_mode {
        chart.TableView -> chart.ChartView
        chart.ChartView -> chart.TableView
      }
      #(Model(..model, view_mode: next_mode), effect.none())
    }

    ContributionAmountInput(raw) -> #(
      Model(
        ..model,
        contribution_amount: raw,
        contribution_amount_error: None,
        clipboard: clipboard.clear(model.clipboard),
      ),
      effect.none(),
    )

    ToggleExcludeClass(code) -> {
      let next_excluded = case list.contains(model.excluded_classes, code) {
        True -> list.filter(model.excluded_classes, fn(c) { c != code })
        False -> list.append(model.excluded_classes, [code])
      }
      #(
        Model(
          ..model,
          excluded_classes: next_excluded,
          clipboard: clipboard.clear(model.clipboard),
        ),
        effect.none(),
      )
    }

    SubmitContributionSimulation
      if model.contribution_result == Loading || model.contribution_success
    -> #(model, effect.none())
    SubmitContributionSimulation ->
      case validate_positive_brl(model.contribution_amount) {
        Error(err_msg) -> #(
          Model(..model, contribution_amount_error: Some(err_msg)),
          effect.none(),
        )
        Ok(canonical_amount) -> #(
          Model(
            ..model,
            contribution_amount_error: None,
            contribution_result: Loading,
            clipboard: clipboard.clear(model.clipboard),
          ),
          client.simulate_contribution(
            canonical_amount,
            model.excluded_classes,
            [],
            None,
            GotContributionSimulation,
          ),
        )
      }

    GotContributionSimulation(Ok(res)) -> #(
      Model(
        ..model,
        contribution_result: Loaded(res),
        contribution_success: True,
      ),
      controls.reset_after(ResetContribution),
    )
    ResetContribution -> #(
      Model(..model, contribution_success: False),
      effect.none(),
    )

    GotContributionSimulation(Error(err)) -> #(
      Model(..model, contribution_result: Failed(err)),
      effect.none(),
    )

    SelectRebalanceMode(mode) -> #(
      Model(
        ..model,
        rebalance_mode: mode,
        clipboard: clipboard.clear(model.clipboard),
      ),
      effect.none(),
    )

    SubmitRebalanceSimulation
      if model.rebalance_result == Loading || model.rebalance_success
    -> #(model, effect.none())
    SubmitRebalanceSimulation -> #(
      Model(
        ..model,
        rebalance_result: Loading,
        clipboard: clipboard.clear(model.clipboard),
      ),
      client.simulate_rebalance(
        model.rebalance_mode,
        None,
        GotRebalanceSimulation,
      ),
    )

    GotRebalanceSimulation(Ok(res)) -> #(
      Model(..model, rebalance_result: Loaded(res), rebalance_success: True),
      controls.reset_after(ResetRebalance),
    )
    ResetRebalance -> #(Model(..model, rebalance_success: False), effect.none())

    GotRebalanceSimulation(Error(err)) -> #(
      Model(..model, rebalance_result: Failed(err)),
      effect.none(),
    )

    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(Model(..model, clipboard: next), effect.map(fx, Clipboard))
    }

    RetryAll -> #(
      Model(..model, policy: Loading, allocation: Loading),
      fetch_all(),
    )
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
          element.text("Alocação"),
        ]),
        case model.allocation {
          Loaded(alloc) ->
            html.p([attribute.class("type-meta")], [
              element.text(
                "Posição investível em " <> format.format_date(alloc.as_of),
              ),
            ])
          Loading ->
            html.p([attribute.class("type-meta")], [
              common.skeleton_text("Posição investível em 00/00/0000"),
            ])
          _ ->
            html.p([attribute.class("type-meta")], [
              element.text(
                "Política de alocação, desvios por classe e simulações de aporte e rebalanceamento.",
              ),
            ])
        },
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let has_active_policy = case model.policy {
    Loaded(resp) -> option.is_some(resp.policy)
    _ ->
      case model.allocation {
        Loaded(alloc) -> option.is_some(alloc.policy_version)
        _ -> False
      }
  }

  html.div([attribute.class("pfip-page-stack pfip-wide-page")], [
    header,
    render_policy_section(model, discreet, highlight_class),
    render_actual_vs_target_section(model, discreet, highlight_class),
    render_contribution_section(model, has_active_policy, discreet),
    render_rebalance_section(model, has_active_policy, discreet, display),
  ])
}

// ---------------------------------------------------------------------------
// 1. Política ativa e data (+ histórico de versões)
// ---------------------------------------------------------------------------

fn render_policy_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region" <> highlight_class),
      attribute.aria_labelledby("alloc-policy-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("alloc-policy-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Política ativa e vigência")],
        ),
      ]),
      case model.policy {
        NotAsked ->
          common.not_asked_state(
            "Política de alocação",
            "Aguardando consulta da política ativa.",
          )
        Loading -> common.loading_state("política de alocação")
        Failed(err) ->
          common.error_state(
            "Não foi possível carregar a política de alocação",
            err,
            RetryAll,
          )
        Loaded(pol_resp) ->
          case pol_resp.policy {
            None -> {
              let prompt =
                "Defina minha política de alocação inicial com metas e bandas por classe."
              common.empty_state(
                "Nenhuma política de alocação ativa",
                "Cadastre a política de alocação pelo cliente de IA para acompanhar alvos, bandas e simular aportes e rebalanceamentos.",
                Some(ai_prompt.view_with_preview(
                  prompt,
                  clipboard.state(model.clipboard, "policy"),
                  Clipboard(clipboard.Copy("policy", prompt)),
                )),
              )
            }
            Some(active) ->
              render_active_policy_card(
                active,
                pol_resp.history,
                model.allocation,
                clipboard.state(model.clipboard, "policy"),
                discreet,
              )
          }
      },
    ],
  )
}

fn render_active_policy_card(
  pol: AllocationPolicyRecord,
  history: List(AllocationPolicySummary),
  allocation_remote: Remote(AllocationGetResponse),
  copied_policy_prompt: controls.ActionState,
  discreet: Bool,
) -> Element(Msg) {
  let band_type = case common.json_object_string(pol.rules, "band_type") {
    Some(bt) -> Some(bt)
    None ->
      case allocation_remote {
        Loaded(a) -> a.band_type
        _ -> None
      }
  }
  let band_type_text = case band_type {
    Some(bt) -> common.band_type_label(bt)
    None -> "—"
  }
  let rebalance_rule_text = case
    common.json_object_string(pol.rules, "rebalance_rule")
  {
    Some(rule) -> common.rebalance_rule_label(rule)
    None -> "—"
  }

  let policy_text_block = case discreet {
    True ->
      html.div([attribute.class("pfip-discreet-doc-mask")], [
        html.p([attribute.class("type-ui-bold")], [
          element.text("Texto da política oculto no modo discreto"),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "O texto livre da política pode conter observações pessoais ou valores. Desative o modo discreto na barra superior para lê-lo.",
          ),
        ]),
      ])
    False ->
      controls.card(
        "pfip-markdown-reader",
        [
          attribute.aria_label("Texto da política ativa"),
        ],
        case string.trim(pol.text) {
          "" -> [
            html.p([attribute.class("type-meta")], [
              element.text("Nenhum texto descritivo registrado nesta versão."),
            ]),
          ]
          text ->
            text
            |> string.split("\n")
            |> list.filter(fn(line) { string.trim(line) != "" })
            |> list.map(fn(line) { html.p([], [element.text(line)]) })
        },
      )
  }

  let review_prompt =
    "Revise minha política de alocação (versão "
    <> int.to_string(pol.version)
    <> ") considerando a posição atual."

  let history_block = case history {
    [] -> element.none()
    items -> render_policy_history_table(items, discreet)
  }

  controls.card("pfip-info-card pfip-allocation-policy", [], [
    html.div([attribute.class("pfip-section-header")], [
      html.div([attribute.class("pfip-pending-inline-group")], [
        html.span([attribute.class("type-ui-bold")], [
          element.text("Versão " <> int.to_string(pol.version)),
        ]),
        common.policy_status_badge(pol.status),
      ]),
      html.span([attribute.class("type-meta")], [
        element.text(
          "Vigência a partir de " <> format.format_date(pol.effective_from),
        ),
      ]),
    ]),
    html.details([attribute.class("pfip-policy-disclosure")], [
      html.summary([attribute.class("pfip-link")], [
        element.text("Detalhes da política e histórico"),
      ]),
      html.div([attribute.class("pfip-policy-details")], [
        html.dl([attribute.class("pfip-kv-list")], [
          kv_row("Tipo de banda", band_type_text),
          kv_row("Regra de rebalanceamento", rebalance_rule_text),
          kv_row("Registrada por", pol.created_by),
          kv_row("Registrada em", format.format_datetime(pol.created_at)),
          case pol.reason {
            Some(reason) if reason != "" ->
              kv_row("Motivo", case discreet {
                True -> "Oculto no modo discreto"
                False -> reason
              })
            _ -> element.none()
          },
        ]),
        policy_text_block,
        ai_prompt.view(
          review_prompt,
          copied_policy_prompt,
          Clipboard(clipboard.Copy("policy", review_prompt)),
        ),
        history_block,
      ]),
    ]),
  ])
}

fn render_policy_history_table(
  history: List(AllocationPolicySummary),
  discreet: Bool,
) -> Element(Msg) {
  let rows =
    list.map(history, fn(item) {
      let reason_text = case item.reason, discreet {
        Some(_), True -> "Oculto no modo discreto"
        Some(r), False if r != "" -> r
        _, _ -> "—"
      }
      html.tr([], [
        html.td([attribute.class("pfip-num")], [
          element.text("v" <> int.to_string(item.version)),
        ]),
        html.td([], [common.policy_status_badge(item.status)]),
        html.td([attribute.class("pfip-num")], [
          element.text(format.format_date(item.effective_from)),
        ]),
        html.td([], [element.text(item.created_by)]),
        html.td([], [element.text(reason_text)]),
        html.td([attribute.class("pfip-num")], [
          element.text(format.format_datetime(item.created_at)),
        ]),
      ])
    })

  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [element.text("Histórico de versões da política")]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Versão"),
          ]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Vigência"),
          ]),
          html.th([attribute.scope("col")], [element.text("Autor")]),
          html.th([attribute.scope("col")], [element.text("Motivo")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Data de registro"),
          ]),
        ]),
      ]),
      html.tbody([], rows),
    ]),
  ])
}

// ---------------------------------------------------------------------------
// 2. Atual e alvo por classe (Tabela + Gráfico `.pfip-alloc-bar`)
// ---------------------------------------------------------------------------

fn render_actual_vs_target_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let toggle_label = case model.view_mode {
    chart.TableView -> "Ver gráfico"
    chart.ChartView -> "Ver tabela"
  }
  let toggle_icon = case model.view_mode {
    chart.TableView -> icons.chart(icons.Inline)
    chart.ChartView -> icons.table(icons.Inline)
  }

  html.section(
    [
      attribute.class(
        "pfip-section pfip-region pfip-region--delay-1" <> highlight_class,
      ),
      attribute.aria_labelledby("alloc-actual-target-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("alloc-actual-target-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Atual e alvo")],
        ),
        controls.button(controls.Secondary)
          |> controls.compact
          |> controls.view(
            [
              attribute.type_("button"),
              event.on_click(ToggleViewMode),
            ],
            [toggle_icon, html.span([], [element.text(toggle_label)])],
          ),
      ]),
      case model.allocation {
        NotAsked ->
          common.not_asked_state(
            "Atual e alvo",
            "Aguardando consulta da alocação atual.",
          )
        Loading -> common.loading_state("alocação atual e alvos")
        Failed(err) ->
          common.error_state(
            "Não foi possível carregar a alocação atual",
            err,
            RetryAll,
          )
        Loaded(alloc) ->
          case alloc.classes {
            [] ->
              common.empty_state(
                "Sem classes com alvo para comparar",
                "Quando houver uma política ativa e posições na carteira investível, a comparação por classe aparecerá aqui.",
                None,
              )
            classes ->
              render_allocation_loaded(
                alloc,
                classes,
                model.view_mode,
                discreet,
              )
          }
      },
    ],
  )
}

fn render_allocation_loaded(
  alloc: AllocationGetResponse,
  classes: List(ClassAllocationItem),
  mode: chart.ViewMode,
  discreet: Bool,
) -> Element(Msg) {
  let out_badge = case alloc.classes_out_of_band {
    0 -> badge.view(badge.Positive, "Todas na banda")
    1 -> badge.view(badge.Warning, "1 classe fora da banda")
    n -> badge.view(badge.Warning, int.to_string(n) <> " classes fora da banda")
  }

  let summary_strip =
    html.div([attribute.class("pfip-allocation-summary")], [
      controls.card("pfip-change-card", [], [
        html.span([attribute.class("type-meta-bold")], [
          element.text("Carteira investível"),
        ]),
        html.span(
          [attribute.class("type-metric pfip-num pfip-allocation-metric")],
          [
            common.money_view(
              alloc.investable_total.amount,
              alloc.investable_total.currency,
              discreet,
            ),
          ],
        ),
        common.quality_meta_bar(alloc.quality),
      ]),
      controls.card("pfip-change-card", [], [
        html.span([attribute.class("type-meta-bold")], [
          element.text("Situação das bandas"),
        ]),
        html.div([], [out_badge]),
        html.span([attribute.class("type-meta")], [
          element.text("Referência: " <> format.format_date(alloc.as_of)),
        ]),
      ]),
      controls.card("pfip-change-card", [], [
        html.span([attribute.class("type-meta-bold")], [
          element.text("Desvio absoluto total"),
        ]),
        html.span(
          [attribute.class("type-metric pfip-num pfip-allocation-metric")],
          [
            element.text(format.format_percent(alloc.total_abs_deviation_pct)),
          ],
        ),
        html.span([attribute.class("type-meta")], [
          element.text(case alloc.band_type {
            Some(bt) -> "Banda: " <> common.band_type_label(bt)
            None -> "Soma dos desvios absolutos"
          }),
        ]),
      ]),
    ])

  let body = case mode {
    chart.TableView -> render_allocation_table(classes, discreet)
    chart.ChartView -> render_allocation_bars_view(classes, discreet)
  }

  html.div([attribute.class("pfip-page-stack")], [summary_strip, body])
}

fn render_allocation_table(
  classes: List(ClassAllocationItem),
  discreet: Bool,
) -> Element(Msg) {
  let rows =
    list.map(classes, fn(c) {
      let band_range =
        "["
        <> format.format_percent(c.lower_bound_pct)
        <> " – "
        <> format.format_percent(c.upper_bound_pct)
        <> "]"
      html.tr([], [
        html.td([], [
          html.span([attribute.class("type-ui-bold")], [
            element.text(c.class_name),
          ]),
        ]),
        html.td([attribute.class("pfip-num")], [
          element.text(format.format_percent(c.target_pct)),
        ]),
        html.td([attribute.class("pfip-num")], [element.text(band_range)]),
        html.td([attribute.class("pfip-num")], [
          element.text(format.format_percent(c.actual_pct)),
        ]),
        html.td([attribute.class("pfip-num")], [
          common.money_view(c.value_brl, "BRL", discreet),
        ]),
        html.td([attribute.class("pfip-num")], [
          element.text(common.format_signed_pp(c.deviation_pct)),
        ]),
        html.td([attribute.class("pfip-num")], [
          common.signed_money_view(c.deviation_amount_brl, "BRL", discreet),
        ]),
        html.td([], [
          common.render_alloc_bar(
            c.class_name,
            c.actual_pct,
            c.target_pct,
            c.lower_bound_pct,
            c.upper_bound_pct,
            c.status,
          ),
        ]),
        html.td([], [common.allocation_status_badge(c.status)]),
      ])
    })

  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text(
          "Alocação atual comparada ao alvo e às bandas da política ativa",
        ),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Classe")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Alvo"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Banda"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Atual (%)"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Atual (R$)"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Desvio (p.p.)"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Desvio (R$)"),
          ]),
          html.th([attribute.scope("col")], [element.text("Faixa")]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
        ]),
      ]),
      html.tbody([], rows),
    ]),
  ])
}

fn render_allocation_bars_view(
  classes: List(ClassAllocationItem),
  discreet: Bool,
) -> Element(Msg) {
  controls.card(
    "pfip-info-card pfip-allocation-bars",
    [
      attribute.aria_label("Gráfico de barras de alocação atual e alvo"),
    ],
    [
      html.p([attribute.class("type-meta")], [
        element.text(
          "Preenchimento: atual · Faixa: banda · Traço: alvo da política",
        ),
      ]),
      ..list.map(classes, fn(c) {
        let band_range =
          format.format_percent(c.lower_bound_pct)
          <> " a "
          <> format.format_percent(c.upper_bound_pct)
        html.div([attribute.class("pfip-allocation-row")], [
          html.div([attribute.class("pfip-section-header")], [
            html.span([attribute.class("type-ui-bold")], [
              element.text(c.class_name),
            ]),
            common.allocation_status_badge(c.status),
          ]),
          common.render_alloc_bar(
            c.class_name,
            c.actual_pct,
            c.target_pct,
            c.lower_bound_pct,
            c.upper_bound_pct,
            c.status,
          ),
          html.dl([attribute.class("pfip-allocation-measures")], [
            allocation_measure(
              "Atual",
              element.text(format.format_percent(c.actual_pct)),
            ),
            allocation_measure(
              "Alvo",
              element.text(format.format_percent(c.target_pct)),
            ),
            allocation_measure("Banda", element.text(band_range)),
            allocation_measure(
              "Desvio",
              element.text(common.format_signed_pp(c.deviation_pct)),
            ),
            allocation_measure(
              "Valor atual",
              common.money_view(c.value_brl, "BRL", discreet),
            ),
            allocation_measure(
              "Desvio financeiro",
              common.signed_money_view(c.deviation_amount_brl, "BRL", discreet),
            ),
          ]),
        ])
      })
    ],
  )
}

fn allocation_measure(label: String, value: Element(Msg)) -> Element(Msg) {
  html.div([], [
    html.dt([attribute.class("type-meta")], [element.text(label)]),
    html.dd([attribute.class("type-ui-bold")], [value]),
  ])
}

// ---------------------------------------------------------------------------
// 3. Simulação de aporte (`contribution_simulate`)
// ---------------------------------------------------------------------------

fn simulation_state(result: Remote(a), success: Bool) -> controls.ActionState {
  case result {
    Loading -> controls.Pending
    Failed(_) -> controls.Failed
    Loaded(_) if success -> controls.Success
    _ -> controls.Idle
  }
}

fn render_contribution_section(
  model: Model,
  has_active_policy: Bool,
  discreet: Bool,
) -> Element(Msg) {
  let available_classes = extract_class_options(model)
  let state =
    simulation_state(model.contribution_result, model.contribution_success)

  let exclude_checkboxes = case available_classes {
    [] -> element.none()
    opts ->
      html.fieldset([attribute.class("pfip-field")], [
        html.legend([attribute.class("pfip-field-label")], [
          element.text("Excluir classes desta simulação (opcional)"),
        ]),
        html.div(
          [attribute.class("pfip-filter-actions")],
          list.map(opts, fn(pair) {
            let #(code, name) = pair
            let checked = list.contains(model.excluded_classes, code)
            html.label([attribute.class("pfip-pending-inline-group")], [
              html.input([
                attribute.type_("checkbox"),
                attribute.checked(checked),
                attribute.disabled(state == controls.Pending),
                event.on_check(fn(_) { ToggleExcludeClass(code) }),
              ]),
              html.span([attribute.class("type-ui")], [element.text(name)]),
            ])
          }),
        ),
      ])
  }

  let form_block =
    controls.card_as(
      html.form,
      "pfip-cashflow-form",
      [
        event.on_submit(fn(_) { SubmitContributionSimulation }),
      ],
      [
        html.div([attribute.class("pfip-filter-bar")], [
          html.div([attribute.class("pfip-filter-field")], [
            html.label(
              [
                attribute.for("alloc-contribution-amount"),
                attribute.class("pfip-field-label"),
              ],
              [element.text("Valor do aporte (R$)")],
            ),
            controls.input([
              attribute.id("alloc-contribution-amount"),
              attribute.name("amount"),
              attribute.type_("text"),
              attribute.inputmode("decimal"),
              attribute.placeholder("Ex.: 5000,00"),
              attribute.value(model.contribution_amount),
              attribute.readonly(state == controls.Pending),
              case model.contribution_amount_error {
                Some(_) -> attribute.aria_invalid("true")
                None -> attribute.none()
              },
              event.on_input(ContributionAmountInput),
            ]),
            case model.contribution_amount_error {
              Some(err_msg) ->
                html.span(
                  [attribute.class("pfip-field-error"), attribute.role("alert")],
                  [icons.error(icons.Inline), element.text(err_msg)],
                )
              None ->
                html.span([attribute.class("pfip-field-hint")], [
                  element.text(
                    "Simulação somente leitura: nenhum lançamento será criado.",
                  ),
                ])
            },
          ]),
          html.div([attribute.class("pfip-filter-actions")], [
            controls.button(controls.Primary)
            |> controls.submit(
              state,
              "Simular aporte",
              "Simulando aporte…",
              "Aporte simulado",
              "Falhou. Tentar de novo",
              SubmitContributionSimulation,
              !has_active_policy,
            ),
          ]),
        ]),
        exclude_checkboxes,
      ],
    )

  let result_block = case model.contribution_result {
    NotAsked -> element.none()
    Loading -> common.loading_state("simulação de aporte")
    Failed(err) -> common.error_notice("Não foi possível simular o aporte", err)
    Loaded(res) ->
      render_contribution_result(
        res,
        clipboard.state(model.clipboard, "contribution"),
        discreet,
      )
  }

  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-2"),
      attribute.aria_labelledby("alloc-contrib-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("alloc-contrib-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Simulação de aporte")],
        ),
      ]),
      form_block,
      result_block,
    ],
  )
}

fn render_contribution_result(
  res: ContributionSimulateResponse,
  copied: controls.ActionState,
  discreet: Bool,
) -> Element(Msg) {
  let prompt = case discreet {
    True ->
      "Registre minha decisão de aporte conforme a simulação de alocação de "
      <> format.format_date(res.as_of)
      <> "."
    False ->
      "Registre minha decisão de aporte: "
      <> format.format_money(res.amount, "BRL", False)
      <> " conforme a simulação da política v"
      <> int.to_string(res.policy_version)
      <> " ("
      <> format.format_date(res.as_of)
      <> ")."
  }

  let rows =
    list.map(res.classes, fn(c) { render_contribution_class_row(c, discreet) })

  controls.card(
    "pfip-sim-card",
    [
      attribute.aria_label("Resultado da simulação de aporte"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.span([attribute.class("pfip-sim-badge")], [
          icons.info(icons.Inline),
          element.text("Simulação"),
        ]),
        html.span([attribute.class("type-meta")], [
          element.text(
            "Somente leitura · Política v"
            <> int.to_string(res.policy_version)
            <> " · "
            <> format.format_date(res.as_of),
          ),
        ]),
      ]),
      html.div([attribute.class("pfip-cashflow-kpis")], [
        html.div([attribute.class("pfip-change-card")], [
          html.span([attribute.class("type-meta-bold")], [
            element.text("Valor simulado"),
          ]),
          html.span([attribute.class("type-metric pfip-num")], [
            common.money_view(res.amount, "BRL", discreet),
          ]),
        ]),
        html.div([attribute.class("pfip-change-card")], [
          html.span([attribute.class("type-meta-bold")], [
            element.text("Investível antes → depois"),
          ]),
          html.span([attribute.class("type-ui-bold pfip-num")], [
            common.money_view(res.investable_before_brl, "BRL", discreet),
            element.text(" → "),
            common.money_view(res.investable_after_brl, "BRL", discreet),
          ]),
        ]),
        html.div([attribute.class("pfip-change-card")], [
          html.span([attribute.class("type-meta-bold")], [
            element.text("Desvio total antes → depois"),
          ]),
          html.span([attribute.class("type-metric pfip-num")], [
            element.text(
              format.format_percent(res.total_abs_deviation_before_pct)
              <> " → "
              <> format.format_percent(res.total_abs_deviation_after_pct),
            ),
          ]),
        ]),
      ]),
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [
            element.text(
              "Distribuição simulada do aporte por classe e posições atuais de apoio",
            ),
          ]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Classe")]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Valor a aportar"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Antes → Depois"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Alvo"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Desvio antes → depois"),
              ]),
              html.th([attribute.scope("col")], [
                element.text("Posições atuais na classe"),
              ]),
            ]),
          ]),
          html.tbody([], rows),
        ]),
      ]),
      ai_prompt.view_with_preview(
        prompt,
        copied,
        Clipboard(clipboard.Copy("contribution", prompt)),
      ),
    ],
  )
}

fn render_contribution_class_row(
  c: ContributionClassItem,
  discreet: Bool,
) -> Element(Msg) {
  let flags =
    []
    |> fn(acc) {
      case c.excluded {
        True -> [badge.view(badge.Neutral, "Excluída"), ..acc]
        False -> acc
      }
    }
    |> fn(acc) {
      case c.locked {
        True -> [badge.view(badge.Info, "Travada"), ..acc]
        False -> acc
      }
    }

  let positions_cell = case c.positions {
    [] ->
      html.span([attribute.class("type-meta")], [
        element.text("Sem posições nesta classe"),
      ])
    pos_list ->
      html.div(
        [attribute.class("pfip-pending-inline-group")],
        list.map(pos_list, fn(p) { render_class_position_chip(p, discreet) }),
      )
  }

  html.tr([], [
    html.td([], [
      html.div([attribute.class("pfip-pending-inline-group")], [
        html.span([attribute.class("type-ui-bold")], [
          element.text(c.class_name),
        ]),
        ..flags
      ]),
    ]),
    html.td([attribute.class("pfip-num")], [
      common.money_view(c.allocated_amount_brl, "BRL", discreet),
    ]),
    html.td([attribute.class("pfip-num")], [
      element.text(
        format.format_percent(c.pct_before)
        <> " → "
        <> format.format_percent(c.pct_after),
      ),
    ]),
    html.td([attribute.class("pfip-num")], [
      element.text(format.format_percent(c.target_pct)),
    ]),
    html.td([attribute.class("pfip-num")], [
      element.text(
        common.format_signed_pp(c.deviation_before_pct)
        <> " → "
        <> common.format_signed_pp(c.deviation_after_pct),
      ),
    ]),
    html.td([], [positions_cell]),
  ])
}

fn render_class_position_chip(
  p: ClassPositionItem,
  discreet: Bool,
) -> Element(Msg) {
  let label = case p.symbol {
    Some(sym) if sym != "" -> sym <> " (" <> p.name <> ")"
    _ -> p.name
  }
  let href =
    route.to_href(route.AssetDetail(
      asset_id: p.asset_id,
      account_id: p.account_id,
      return_to: None,
    ))
  html.span([attribute.class("type-meta")], [
    html.a([attribute.href(href), attribute.class("pfip-link")], [
      element.text(label),
    ]),
    element.text(" · " <> format.format_percent(p.weight_in_class_pct) <> " · "),
    common.money_view(p.value_brl, "BRL", discreet),
  ])
}

// ---------------------------------------------------------------------------
// 4. Simulação de rebalanceamento (`rebalance_simulate`)
// ---------------------------------------------------------------------------

fn render_rebalance_section(
  model: Model,
  has_active_policy: Bool,
  discreet: Bool,
  display: controls.Display,
) -> Element(Msg) {
  let state = simulation_state(model.rebalance_result, model.rebalance_success)

  let controls =
    html.div([attribute.class("pfip-filter-bar")], [
      html.div(
        [
          attribute.class("pfip-filter-field"),
          attribute.inert(state == controls.Pending),
        ],
        [
          controls.select(
            display,
            "Modo de rebalanceamento",
            [#("to_target", "Ao alvo"), #("to_band", "À borda da banda")],
            model.rebalance_mode,
            SelectRebalanceMode,
          ),
        ],
      ),
      html.div([attribute.class("pfip-filter-actions")], [
        controls.button(controls.Primary)
        |> controls.action(
          state,
          "Simular rebalanceamento",
          "Simulando rebalanceamento…",
          "Rebalanceamento simulado",
          "Falhou. Tentar de novo",
          SubmitRebalanceSimulation,
          !has_active_policy,
          [],
        ),
      ]),
    ])

  let result_block = case model.rebalance_result {
    NotAsked -> element.none()
    Loading -> common.loading_state("simulação de rebalanceamento")
    Failed(err) ->
      common.error_notice("Não foi possível simular o rebalanceamento", err)
    Loaded(res) ->
      render_rebalance_result(
        res,
        clipboard.state(model.clipboard, "rebalance"),
        discreet,
      )
  }

  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-3"),
      attribute.aria_labelledby("alloc-rebalance-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("alloc-rebalance-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Simulação de rebalanceamento")],
        ),
      ]),
      controls,
      result_block,
    ],
  )
}

fn render_rebalance_result(
  res: RebalanceSimulateResponse,
  copied: controls.ActionState,
  discreet: Bool,
) -> Element(Msg) {
  let tax_notice_text = case string.trim(res.tax_note) {
    "" -> "Estimativa de imposto indisponível nesta simulação."
    note -> note
  }

  let tax_banner = case res.tax_estimate_available {
    False ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--warning"),
          attribute.role("note"),
        ],
        [
          icons.warning(icons.Inline),
          html.span([], [element.text(tax_notice_text)]),
        ],
      )
    True ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--info"),
          attribute.role("note"),
        ],
        [
          icons.info(icons.Inline),
          html.div([], [
            html.p([attribute.class("type-ui-bold")], [
              element.text("Imposto estimado: "),
              common.optional_brl_view(
                res.estimated_tax_brl,
                discreet,
                "Indisponível",
              ),
            ]),
            case string.trim(res.tax_note) {
              "" -> element.none()
              note ->
                html.p([attribute.class("type-meta")], [element.text(note)])
            },
          ]),
        ],
      )
  }

  // Phase 7: positions whose simulated sale has no tax estimate.
  let tax_partial_notice = case
    res.tax_estimate_available,
    res.tax_estimate_partial || res.tax_not_estimated != []
  {
    True, True ->
      render_tax_not_estimated(res.tax_not_estimated, res.classes, discreet)
    _, _ -> element.none()
  }

  let months_card = case res.months_of_contribution_equivalent {
    Some(months) if months != "" ->
      html.div([attribute.class("pfip-change-card")], [
        html.span([attribute.class("type-meta-bold")], [
          element.text("Equivalente em aportes"),
        ]),
        html.span([attribute.class("type-metric pfip-num")], [
          element.text(format.format_quantity(months, False) <> " meses"),
        ]),
        html.span([attribute.class("type-meta")], [
          element.text("Tempo estimado para corrigir sem vender"),
        ]),
      ])
    _ -> element.none()
  }

  let prompt = case discreet {
    True ->
      "Registre minha decisão de rebalanceamento ("
      <> common.rebalance_mode_label(res.mode)
      <> ") conforme a simulação de "
      <> format.format_date(res.as_of)
      <> "."
    False ->
      "Registre minha decisão de rebalanceamento ("
      <> common.rebalance_mode_label(res.mode)
      <> "): vender "
      <> format.format_money(res.total_sell_brl, "BRL", False)
      <> " e comprar "
      <> format.format_money(res.total_buy_brl, "BRL", False)
      <> " ("
      <> format.format_date(res.as_of)
      <> ")."
  }

  let rows =
    list.map(res.classes, fn(c) { render_rebalance_class_row(c, discreet) })

  controls.card(
    "pfip-sim-card",
    [
      attribute.aria_label("Resultado da simulação de rebalanceamento"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.span([attribute.class("pfip-sim-badge")], [
          icons.info(icons.Inline),
          element.text("Simulação"),
        ]),
        html.span([attribute.class("type-meta")], [
          element.text(
            "Modo: "
            <> common.rebalance_mode_label(res.mode)
            <> " · Política v"
            <> int.to_string(res.policy_version)
            <> " · "
            <> format.format_date(res.as_of),
          ),
        ]),
      ]),
      tax_banner,
      tax_partial_notice,
      html.div([attribute.class("pfip-cashflow-kpis")], [
        html.div([attribute.class("pfip-change-card")], [
          html.span([attribute.class("type-meta-bold")], [
            element.text("Total a vender"),
          ]),
          html.span([attribute.class("type-metric pfip-num")], [
            common.money_view(res.total_sell_brl, "BRL", discreet),
          ]),
        ]),
        html.div([attribute.class("pfip-change-card")], [
          html.span([attribute.class("type-meta-bold")], [
            element.text("Total a comprar"),
          ]),
          html.span([attribute.class("type-metric pfip-num")], [
            common.money_view(res.total_buy_brl, "BRL", discreet),
          ]),
        ]),
        html.div([attribute.class("pfip-change-card")], [
          html.span([attribute.class("type-meta-bold")], [
            element.text("Desvio total antes → depois"),
          ]),
          html.span([attribute.class("type-metric pfip-num")], [
            element.text(
              format.format_percent(res.total_abs_deviation_before_pct)
              <> " → "
              <> format.format_percent(res.total_abs_deviation_after_pct),
            ),
          ]),
        ]),
        months_card,
      ]),
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [
            element.text("Vendas e compras simuladas por classe de alocação"),
          ]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Classe")]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Vender"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Comprar"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Imposto estimado"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Antes → Depois"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Alvo"),
              ]),
              html.th([attribute.scope("col")], [
                element.text("Situação inicial"),
              ]),
              html.th([attribute.scope("col")], [element.text("Liquidez")]),
            ]),
          ]),
          html.tbody([], rows),
        ]),
      ]),
      ai_prompt.view_with_preview(
        prompt,
        copied,
        Clipboard(clipboard.Copy("rebalance", prompt)),
      ),
    ],
  )
}

fn render_rebalance_class_row(
  c: RebalanceClassItem,
  discreet: Bool,
) -> Element(Msg) {
  let liquidity_cell = case c.non_adjustable_by_sale {
    True -> badge.view(badge.Warning, "Não ajustável por venda")
    False ->
      html.span([attribute.class("type-meta")], [element.text("Ajustável")])
  }

  html.tr([], [
    html.td([], [
      html.span([attribute.class("type-ui-bold")], [element.text(c.class_name)]),
    ]),
    html.td([attribute.class("pfip-num")], [
      common.money_view(c.sell_amount_brl, "BRL", discreet),
    ]),
    html.td([attribute.class("pfip-num")], [
      common.money_view(c.buy_amount_brl, "BRL", discreet),
    ]),
    html.td([attribute.class("pfip-num")], [
      common.optional_brl_view(c.estimated_tax_brl, discreet, "Sem estimativa"),
    ]),
    html.td([attribute.class("pfip-num")], [
      element.text(
        format.format_percent(c.pct_before)
        <> " → "
        <> format.format_percent(c.pct_after),
      ),
    ]),
    html.td([attribute.class("pfip-num")], [
      element.text(format.format_percent(c.target_pct)),
    ]),
    html.td([], [common.allocation_status_badge(c.status_before)]),
    html.td([], [liquidity_cell]),
  ])
}

/// The estimate is partial: these sales have no tax estimate, each with the
/// platform's reason. The total above leaves them out.
fn render_tax_not_estimated(
  items: List(TaxNotEstimatedItem),
  classes: List(RebalanceClassItem),
  discreet: Bool,
) -> Element(Msg) {
  let class_name = fn(id: Int) {
    case list.find(classes, fn(c) { c.allocation_class_id == id }) {
      Ok(c) -> c.class_name
      Error(Nil) -> ""
    }
  }
  html.div(
    [
      attribute.class("pfip-notice pfip-notice--warning"),
      attribute.role("note"),
    ],
    [
      icons.warning(icons.Inline),
      html.div([], [
        html.p([attribute.class("type-ui-bold")], [
          element.text(
            "Estimativa parcial: o imposto estimado não inclui as vendas abaixo.",
          ),
        ]),
        case items {
          [] -> element.none()
          _ ->
            html.ul(
              [attribute.class("pfip-plain-list")],
              list.map(items, fn(item) {
                let context =
                  [class_name(item.allocation_class_id), item.account_name]
                  |> list.filter(fn(text) { text != "" })
                  |> string.join(" · ")
                html.li([attribute.class("type-meta")], [
                  html.span([attribute.class("type-meta-bold")], [
                    element.text(item.asset_name),
                  ]),
                  case context {
                    "" -> element.none()
                    text -> element.text(" (" <> text <> ")")
                  },
                  element.text(" · venda de "),
                  common.money_view(item.sale_brl, "BRL", discreet),
                  case string.trim(item.reason) {
                    "" -> element.none()
                    reason -> element.text(": " <> reason)
                  },
                ])
              }),
            )
        },
      ]),
    ],
  )
}

// ---------------------------------------------------------------------------
// Helpers & API effects
// ---------------------------------------------------------------------------

fn kv_row(label: String, value: String) -> Element(msg) {
  html.div([attribute.class("pfip-kv-row")], [
    html.dt([attribute.class("type-meta-bold")], [element.text(label)]),
    html.dd([attribute.class("type-ui")], [element.text(value)]),
  ])
}

fn extract_class_options(model: Model) -> List(#(String, String)) {
  case model.allocation {
    Loaded(alloc) if alloc.classes != [] ->
      list.map(alloc.classes, fn(c) { #(c.class_code, c.class_name) })
    _ ->
      case model.policy {
        Loaded(pol_resp) ->
          case pol_resp.policy {
            Some(pol) ->
              list.map(pol.targets, fn(t) { #(t.class_code, t.class_name) })
            None -> []
          }
        _ -> []
      }
  }
}

fn validate_positive_brl(raw: String) -> Result(String, String) {
  case common.validate_valuation_amount(raw, "BRL") {
    Error(msg) -> Error(msg)
    Ok(canonical) -> {
      let rounded = format.round_decimal_string(canonical, 2)
      case rounded == "0.00" || rounded == "0" {
        True -> Error("Informe um valor de aporte maior que zero em reais.")
        False -> Ok(canonical)
      }
    }
  }
}

fn fetch_all() -> Effect(Msg) {
  effect.batch([
    client.get_policy(None, GotPolicy),
    client.get_allocation(None, GotAllocation),
  ])
}
