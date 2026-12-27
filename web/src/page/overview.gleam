//// Overview screen: net worth, evolution and composition, income and
//// liquidity, account checks, allocation, top positions and maturities.

import api/client
import api/types.{
  type AllocationGetResponse, type IncomeGetResponse, type LiquidityGetResponse,
  type NetWorthChange, type NetWorthGroup, type NetWorthHistoryResponse,
  type NetWorthResponse, type OverviewResponse, type PositionItem,
  type PositionListResponse, type QualityBlock,
}
import format
import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import page/common
import page/income
import page/performance
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import route
import ui/badge
import ui/browser
import ui/chart
import ui/clipboard
import ui/controls
import ui/detail_panel
import ui/icons

pub type Model {
  Model(
    period: String,
    group_by: String,
    selected_account: Option(Int),
    networth_by_class: Remote(NetWorthResponse),
    networth_by_account: Remote(NetWorthResponse),
    history: Remote(NetWorthHistoryResponse),
    positions: Remote(PositionListResponse),
    allocation: Remote(AllocationGetResponse),
    income: Remote(IncomeGetResponse),
    liquidity: Remote(LiquidityGetResponse),
    income_mode: chart.ViewMode,
    liquidity_mode: chart.ViewMode,
    overview: Remote(OverviewResponse),
    reloading: Bool,
    live_highlight: Bool,
    evolution_mode: chart.ViewMode,
    composition_mode: chart.ViewMode,
    clipboard: clipboard.Model(Int),
    removed_notice: Option(String),
  )
}

pub type Msg {
  GotNetWorthByClass(Result(NetWorthResponse, ApiError))
  GotNetWorthByAccount(Result(NetWorthResponse, ApiError))
  GotHistory(String, Result(NetWorthHistoryResponse, ApiError))
  GotPositions(Result(PositionListResponse, ApiError))
  GotAllocation(Result(AllocationGetResponse, ApiError))
  GotIncome(Result(IncomeGetResponse, ApiError))
  GotLiquidity(Result(LiquidityGetResponse, ApiError))
  ToggleIncomeMode
  ToggleLiquidityMode
  GotOverview(Result(OverviewResponse, ApiError))
  SelectAccount(Int)
  FocusAccountRow(Int)
  ChangePeriod(String)
  ToggleEvolutionMode
  ToggleCompositionMode
  Clipboard(clipboard.Msg(Int))
  RetryAll
}

pub fn init(
  period: String,
  group_by: String,
  selected_account: Option(Int),
) -> #(Model, Effect(Msg)) {
  let model =
    Model(
      period: period,
      group_by: group_by,
      selected_account: selected_account,
      networth_by_class: Loading,
      networth_by_account: Loading,
      history: Loading,
      positions: Loading,
      allocation: Loading,
      income: Loading,
      liquidity: Loading,
      income_mode: chart.ChartView,
      liquidity_mode: chart.ChartView,
      overview: Loading,
      reloading: False,
      live_highlight: False,
      evolution_mode: chart.ChartView,
      composition_mode: chart.ChartView,
      clipboard: clipboard.init(),
      removed_notice: None,
    )
  #(model, fetch_all(period))
}

/// Reloads live data in place without discarding currently displayed values,
/// preserving filters and selected account.
pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  let next_model = Model(..model, reloading: True, live_highlight: False)
  #(next_model, fetch_all(model.period))
}

/// Syncs URL-driven route changes (period, group_by, selected_account) into state.
pub fn sync_route(
  model: Model,
  period: String,
  group_by: String,
  selected_account: Option(Int),
) -> #(Model, Effect(Msg)) {
  let period_changed = period != model.period
  let updated =
    Model(
      ..model,
      period: period,
      group_by: group_by,
      selected_account: case selected_account {
        Some(id) -> Some(id)
        None -> model.selected_account
      },
    )
  case period_changed {
    True -> #(
      Model(..updated, history: Loading),
      fetch_history_for_period(period),
    )
    False -> #(updated, effect.none())
  }
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotNetWorthByClass(Ok(data)) -> #(
      Model(
        ..model,
        networth_by_class: Loaded(data),
        reloading: False,
        live_highlight: model.live_highlight || model.reloading,
      ),
      effect.none(),
    )

    GotNetWorthByClass(Error(err)) -> #(
      Model(..model, networth_by_class: Failed(err), reloading: False),
      effect.none(),
    )

    GotNetWorthByAccount(Ok(data)) -> {
      let ordered = sort_account_groups(data.groups)
      let #(next_selected, removed_notice) =
        reconcile_selected_account(model.selected_account, ordered)
      #(
        Model(
          ..model,
          networth_by_account: Loaded(data),
          selected_account: next_selected,
          removed_notice: removed_notice,
          reloading: False,
          live_highlight: model.live_highlight || model.reloading,
        ),
        effect.none(),
      )
    }

    GotNetWorthByAccount(Error(err)) -> #(
      Model(..model, networth_by_account: Failed(err), reloading: False),
      effect.none(),
    )

    GotHistory(period, _) if period != model.period -> #(model, effect.none())

    GotHistory(_, Ok(data)) -> #(
      Model(..model, history: Loaded(data), reloading: False),
      effect.none(),
    )

    GotHistory(_, Error(err)) -> #(
      Model(..model, history: Failed(err), reloading: False),
      effect.none(),
    )

    GotPositions(Ok(data)) -> #(
      Model(..model, positions: Loaded(data), reloading: False),
      effect.none(),
    )

    GotPositions(Error(err)) -> #(
      Model(..model, positions: Failed(err), reloading: False),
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

    GotIncome(Ok(data)) -> #(
      Model(..model, income: Loaded(data)),
      effect.none(),
    )
    GotIncome(Error(err)) -> #(
      Model(..model, income: Failed(err)),
      effect.none(),
    )
    GotLiquidity(Ok(data)) -> #(
      Model(..model, liquidity: Loaded(data)),
      effect.none(),
    )
    GotLiquidity(Error(err)) -> #(
      Model(..model, liquidity: Failed(err)),
      effect.none(),
    )

    GotOverview(Ok(data)) -> #(
      Model(..model, overview: Loaded(data)),
      effect.none(),
    )

    GotOverview(Error(err)) -> #(
      Model(..model, overview: Failed(err)),
      effect.none(),
    )

    SelectAccount(account_id) -> #(
      Model(
        ..model,
        selected_account: Some(account_id),
        clipboard: clipboard.clear(model.clipboard),
        removed_notice: None,
      ),
      effect.none(),
    )

    FocusAccountRow(account_id) -> #(
      Model(
        ..model,
        selected_account: Some(account_id),
        clipboard: clipboard.clear(model.clipboard),
        removed_notice: None,
      ),
      browser.scroll_and_focus_effect(account_row_btn_id(account_id)),
    )

    ChangePeriod(period) -> #(
      Model(..model, period: period, history: Loading),
      fetch_history_for_period(period),
    )

    ToggleEvolutionMode -> #(
      Model(..model, evolution_mode: toggle(model.evolution_mode)),
      effect.none(),
    )
    ToggleCompositionMode -> #(
      Model(..model, composition_mode: toggle(model.composition_mode)),
      effect.none(),
    )
    ToggleIncomeMode -> #(
      Model(..model, income_mode: toggle(model.income_mode)),
      effect.none(),
    )
    ToggleLiquidityMode -> #(
      Model(..model, liquidity_mode: toggle(model.liquidity_mode)),
      effect.none(),
    )

    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(Model(..model, clipboard: next), effect.map(fx, Clipboard))
    }

    RetryAll -> #(
      Model(
        ..model,
        networth_by_class: Loading,
        networth_by_account: Loading,
        history: Loading,
        positions: Loading,
        allocation: Loading,
        income: Loading,
        liquidity: Loading,
        overview: Loading,
      ),
      fetch_all(model.period),
    )
  }
}

/// Extracts the oldest_data date for the global topbar if loaded.
pub fn global_oldest_data(model: Model) -> Option(String) {
  case model.networth_by_class {
    Loaded(nw) -> nw.net_worth.quality.oldest_data
    _ -> None
  }
}

/// Renders the Overview (`/`) screen.
pub fn view(model: Model, display: controls.Display) -> Element(Msg) {
  let discreet = display.discreet
  let highlight_class = case model.live_highlight {
    True -> " pfip-highlight"
    False -> ""
  }

  let page_header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [
          element.text("Visão geral"),
        ]),
        case model.networth_by_class {
          Loaded(nw) ->
            html.p([attribute.class("type-meta")], [
              element.text(
                "Posição de " <> format.format_date(nw.net_worth.quality.as_of),
              ),
            ])
          Loading ->
            html.p([attribute.class("type-meta")], [
              common.skeleton_text("Posição de 00/00/0000"),
            ])
          _ -> element.none()
        },
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let hero_section = case model.networth_by_class {
    NotAsked ->
      common.not_asked_state(
        "Patrimônio consolidado",
        "Aguardando consulta de patrimônio.",
      )
    Loading -> render_hero_skeleton()
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar o patrimônio",
        err,
        RetryAll,
      )
    Loaded(nw) -> render_patrimony_hero(nw, discreet, highlight_class)
  }

  let accounts_section = render_account_check_section(model, discreet)
  let allocation_section =
    render_allocation_section(model, discreet, highlight_class)
  let top_positions_section = render_top_positions_section(model, discreet)
  let maturities_section = render_maturities_section(model.overview, discreet)

  html.div([attribute.class("pfip-page-stack pfip-overview")], [
    page_header,
    html.div([attribute.class("pfip-overview-summary")], [
      hero_section,
      render_evolution(model, discreet),
    ]),
    html.div([attribute.class("pfip-overview-insights pfip-region")], [
      render_composition(model, discreet),
      income_chart(model, discreet),
      liquidity_chart(model, discreet),
    ]),
    accounts_section,
    allocation_section,
    top_positions_section,
    maturities_section,
  ])
}

// ---------------------------------------------------------------------------
// 1. Patrimônio hero (total + Q-79 pending links + investable + changes)
// ---------------------------------------------------------------------------

fn render_patrimony_hero(
  nw: NetWorthResponse,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let total_pending_links = render_quality_links(nw.net_worth.quality)
  let investable_pending_links = render_quality_links(nw.investable.quality)

  controls.card_as(
    html.section,
    "pfip-hero pfip-region" <> highlight_class,
    [attribute.aria_label("Resumo patrimonial")],
    [
      html.div([attribute.class("pfip-hero-primary")], [
        html.span([attribute.class("type-meta-bold")], [
          element.text("Patrimônio total"),
        ]),
        html.a(
          [
            attribute.href(
              route.to_href(route.Positions(
                group_by: route.default_group_by,
                account_id: None,
                kind: None,
                only_investable: False,
              )),
            ),
            attribute.class("pfip-hero-total-link"),
            attribute.aria_label("Abrir posições do patrimônio total"),
          ],
          [
            common.total_money_view(
              nw.net_worth.value.amount,
              nw.net_worth.value.currency,
              discreet,
            ),
          ],
        ),
        html.div([attribute.class("pfip-quality-bar")], [
          total_pending_links,
          html.span([attribute.class("type-meta")], [
            element.text(common.oldest_data_label(
              nw.net_worth.quality.oldest_data,
            )),
          ]),
        ]),
      ]),
      html.div([attribute.class("pfip-hero-secondary")], [
        html.div([attribute.class("pfip-hero-investable")], [
          html.span([attribute.class("type-meta-bold")], [
            element.text("Carteira investível"),
          ]),
          html.a(
            [
              attribute.href(
                route.to_href(route.Positions(
                  group_by: route.default_group_by,
                  account_id: None,
                  kind: None,
                  only_investable: True,
                )),
              ),
              attribute.class("pfip-hero-metric-link type-metric"),
              attribute.aria_label("Abrir posições da carteira investível"),
            ],
            [
              common.money_view(
                nw.investable.value.amount,
                nw.investable.value.currency,
                discreet,
              ),
            ],
          ),
          html.div([attribute.class("pfip-quality-bar")], [
            investable_pending_links,
            html.span([attribute.class("type-meta")], [
              element.text(common.oldest_data_label(
                nw.investable.quality.oldest_data,
              )),
            ]),
          ]),
        ]),
        render_changes_row(nw.changes, discreet),
      ]),
    ],
  )
}

/// The hero while `networth_get` is on its way: the same grid, type and
/// cards as `render_patrimony_hero`, with placeholders where the figures go,
/// so the sections below are already where they will stay.
fn render_hero_skeleton() -> Element(Msg) {
  let quality_bar =
    html.div([attribute.class("pfip-quality-bar")], [
      html.span(
        [attribute.class("pfip-badge pfip-shimmer pfip-skeleton-text")],
        [
          element.text("2 avaliações vencidas"),
        ],
      ),
      html.span([attribute.class("type-meta")], [
        common.skeleton_text("Dado mais antigo 00/00/0000"),
      ]),
    ])
  let change_card = fn(period) {
    html.div([attribute.class("pfip-change-card")], [
      html.span([attribute.class("type-meta-bold")], [
        element.text(common.period_label(period)),
      ]),
      html.div([attribute.class("pfip-change-values")], [
        html.span([attribute.class("type-ui-bold pfip-num")], [
          common.skeleton_text("+0,00%"),
        ]),
        html.span([attribute.class("type-meta pfip-num")], [
          common.skeleton_text("+R$ 00.000,00"),
        ]),
      ]),
      html.span([attribute.class("type-meta")], [
        common.skeleton_text("desde 00/00/0000"),
      ]),
    ])
  }

  controls.card_as(
    html.section,
    "pfip-hero",
    [
      attribute.role("status"),
      attribute.aria_live("polite"),
      attribute.aria_label("Carregando patrimônio"),
    ],
    [
      html.div([attribute.class("pfip-hero-primary")], [
        html.span([attribute.class("type-meta-bold")], [
          element.text("Patrimônio total"),
        ]),
        html.span(
          [
            attribute.class("type-total"),
            attribute.style("--total-chars", "7"),
          ],
          [common.skeleton_text("R$ 000.000,00")],
        ),
        quality_bar,
      ]),
      html.div([attribute.class("pfip-hero-secondary")], [
        html.div([attribute.class("pfip-hero-investable")], [
          html.span([attribute.class("type-meta-bold")], [
            element.text("Carteira investível"),
          ]),
          html.span([attribute.class("type-metric")], [
            common.skeleton_text("R$ 000.000,00"),
          ]),
          quality_bar,
        ]),
        html.div(
          [attribute.class("pfip-changes-grid")],
          list.map(["day", "month", "year"], change_card),
        ),
      ]),
    ],
  )
}

fn render_quality_links(quality: QualityBlock) -> Element(Msg) {
  let missing_n = list.length(quality.missing)
  let stale_n = list.length(quality.stale)

  case missing_n, stale_n {
    0, 0 -> badge.up_to_date()
    _, _ -> {
      let missing_node = case quality.missing {
        [] -> None
        [first, ..] -> {
          let label = case missing_n {
            1 -> "1 conta fora do total"
            n -> int.to_string(n) <> " itens fora do total"
          }
          Some(
            html.button(
              [
                attribute.type_("button"),
                attribute.class("pfip-pending-inline-btn"),
                event.on_click(FocusAccountRow(first.account_id)),
              ],
              [icons.warning(icons.Inline), element.text(label)],
            ),
          )
        }
      }

      let stale_node = case quality.stale {
        [] -> None
        [first, ..] -> {
          let label = case stale_n {
            1 -> "1 avaliação vencida"
            n -> int.to_string(n) <> " avaliações vencidas"
          }
          Some(
            html.button(
              [
                attribute.type_("button"),
                attribute.class("pfip-pending-inline-btn"),
                event.on_click(FocusAccountRow(first.account_id)),
              ],
              [icons.warning(icons.Inline), element.text(label)],
            ),
          )
        }
      }

      let nodes =
        [missing_node, stale_node]
        |> list.filter_map(fn(opt) {
          case opt {
            Some(el) -> Ok(el)
            None -> Error(Nil)
          }
        })

      html.div([attribute.class("pfip-pending-inline-group")], nodes)
    }
  }
}

fn render_changes_row(
  changes: List(NetWorthChange),
  discreet: Bool,
) -> Element(Msg) {
  let items = case changes {
    [] -> [
      types.NetWorthChange("day", None, None, None),
      types.NetWorthChange("month", None, None, None),
      types.NetWorthChange("year", None, None, None),
    ]
    _ -> changes
  }

  html.div(
    [
      attribute.class("pfip-changes-grid"),
      attribute.aria_label("Variação do patrimônio"),
    ],
    list.map(items, fn(change) {
      let label = common.period_label(change.period)
      let from_text = case change.from {
        Some(iso) -> "desde " <> format.format_date(iso)
        None -> "Sem retrato inicial"
      }

      let value_block = case change.amount, change.pct {
        Some(amt), Some(pct) ->
          html.div([attribute.class("pfip-change-values")], [
            html.span([attribute.class("type-ui-bold pfip-num")], [
              element.text(format.format_signed_percent(pct)),
            ]),
            html.span([attribute.class("type-meta pfip-num")], [
              common.signed_money_view(amt.amount, amt.currency, discreet),
            ]),
          ])
        _, _ ->
          html.div([attribute.class("pfip-change-values")], [
            html.span(
              [
                attribute.class("type-ui-bold"),
                attribute.aria_label("Variação indisponível"),
              ],
              [element.text("—")],
            ),
            badge.incomplete_history(),
          ])
      }

      html.div([attribute.class("pfip-change-card")], [
        html.span([attribute.class("type-meta-bold")], [element.text(label)]),
        value_block,
        html.span([attribute.class("type-meta")], [element.text(from_text)]),
      ])
    }),
  )
}

// ---------------------------------------------------------------------------
// 2. Conferência por conta (table + opaque detail panel)
// ---------------------------------------------------------------------------

fn render_account_check_section(model: Model, discreet: Bool) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-1"),
      attribute.aria_labelledby("overview-accounts-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("overview-accounts-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Conferência por conta")],
        ),
        html.a([attribute.href("/accounts"), attribute.class("pfip-link")], [
          element.text("Ver todas as contas"),
        ]),
      ]),
      case model.networth_by_account {
        NotAsked ->
          common.not_asked_state(
            "Conferência por conta",
            "Aguardando consulta das contas.",
          )
        Loading -> common.loading_state("contas")
        Failed(err) ->
          common.error_state("Erro ao carregar contas", err, RetryAll)
        Loaded(nw) ->
          case nw.groups {
            [] ->
              common.empty_state(
                "Nenhuma conta cadastrada",
                "Cadastre suas contas pelo cliente de IA para consolidar o patrimônio.",
                None,
              )
            groups -> {
              let ordered = sort_account_groups(groups)
              let selected_group = case model.selected_account {
                Some(sel_id) ->
                  list.find(ordered, fn(g) {
                    parse_group_id(g.id) == Some(sel_id)
                  })
                  |> option.from_result
                None -> None
              }
              let detail_item =
                option.map(selected_group, fn(g) {
                  build_account_detail_item(g, model.clipboard)
                })
              let oldest = nw.net_worth.quality.oldest_data

              html.div([attribute.class("pfip-master-detail")], [
                render_account_table(ordered, model.selected_account, discreet),
                detail_panel.view(detail_panel.DetailPanelConfig(
                  selected: detail_item,
                  oldest_data: oldest,
                  empty_heading: detail_panel.default_empty_heading,
                  removed_notice: model.removed_notice,
                )),
              ])
            }
          }
      },
    ],
  )
}

fn render_account_table(
  groups: List(NetWorthGroup),
  selected_account: Option(Int),
  discreet: Bool,
) -> Element(Msg) {
  let rows =
    list.map(groups, fn(group) {
      let acc_id = parse_group_id(group.id) |> option.unwrap(0)
      let is_selected = selected_account == Some(acc_id)
      let row_class = case is_selected {
        True -> "pfip-row--selected"
        False -> ""
      }
      let oldest_cell = case group.quality.oldest_data {
        Some(iso) -> format.format_date(iso)
        None -> "—"
      }

      html.tr([attribute.class(row_class)], [
        html.td([], [
          html.button(
            [
              attribute.type_("button"),
              attribute.id(account_row_btn_id(acc_id)),
              attribute.class("pfip-row-select-btn"),
              case is_selected {
                True -> attribute.aria_current("true")
                False -> attribute.none()
              },
              event.on_click(SelectAccount(acc_id)),
            ],
            [element.text(group.name)],
          ),
        ]),
        html.td([attribute.class("pfip-num")], [
          common.optional_money_view(group.amount, discreet, "Saldo ausente"),
        ]),
        html.td([attribute.class("pfip-num")], [element.text(oldest_cell)]),
        html.td([], [group_status_badge(group)]),
      ])
    })

  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text(
          "Contas ordenadas com pendências primeiro — selecione uma conta para conferir o detalhe",
        ),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Conta")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Valor"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Dado mais antigo"),
          ]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
        ]),
      ]),
      html.tbody([], rows),
    ]),
  ])
}

fn build_account_detail_item(
  group: NetWorthGroup,
  copy: clipboard.Model(Int),
) -> detail_panel.DetailItem(Msg) {
  let acc_id = parse_group_id(group.id) |> option.unwrap(0)
  let pending = is_group_pending(group)
  let status = group_status_badge(group)

  let effect_summary = case group.quality.missing, group.quality.stale {
    [first_missing, ..], _ ->
      "Item fora do patrimônio total: " <> first_missing.reason
    [], [first_stale, ..] ->
      "Valor incluído com data vencida: " <> first_stale.reason
    [], [] ->
      case group.amount {
        None -> "A conta está fora do patrimônio total por ausência de saldo."
        Some(_) ->
          "Conta em dia. Todos os ativos e saldos desta conta compõem o patrimônio."
      }
  }

  let origin = case group.quality.oldest_data {
    Some(iso) ->
      Some(
        "Dado mais antigo da conta: "
        <> format.format_date(iso)
        <> " (referência "
        <> format.format_date(group.quality.as_of)
        <> ").",
      )
    None ->
      Some("Nenhum dado de avaliação disponível até a data de referência.")
  }

  let ai_prompt_action = case pending {
    False -> None
    True -> {
      let prompt =
        "Atualize os dados pendentes da conta "
        <> group.name
        <> " (conta "
        <> int.to_string(acc_id)
        <> ")."
      let copied = clipboard.state(copy, acc_id)
      Some(#(prompt, copied, Clipboard(clipboard.Copy(acc_id, prompt))))
    }
  }

  let open_link =
    controls.button(controls.Primary)
    |> controls.compact
    |> controls.view_link(
      [
        attribute.href(
          route.to_href(route.AccountDetail(
            account_id: acc_id,
            tab: route.default_account_tab,
          )),
        ),
      ],
      [element.text("Abrir conta")],
    )

  detail_panel.DetailItem(
    key: "account-" <> int.to_string(acc_id),
    title: group.name,
    status: status,
    effect_summary: effect_summary,
    origin: origin,
    body: [],
    primary_action: Some(open_link),
    ai_prompt_action: ai_prompt_action,
    on_back_to_row: Some(FocusAccountRow(acc_id)),
  )
}

fn group_status_badge(group: NetWorthGroup) -> Element(Msg) {
  case group.quality.missing, group.quality.stale, group.amount {
    [_, ..], _, None -> badge.missing_balance()
    [_, ..], _, Some(_) -> badge.missing_value()
    [], [_, ..], _ -> badge.stale_valuation()
    [], [], None -> badge.missing_balance()
    [], [], Some(_) -> badge.up_to_date()
  }
}

fn is_group_pending(group: NetWorthGroup) -> Bool {
  !list.is_empty(group.quality.missing)
  || !list.is_empty(group.quality.stale)
  || option.is_none(group.amount)
}

/// Keeps pending accounts first while preserving API order within each group.
pub fn sort_account_groups(groups: List(NetWorthGroup)) -> List(NetWorthGroup) {
  let pending = list.filter(groups, is_group_pending)
  let ok = list.filter(groups, fn(g) { !is_group_pending(g) })
  list.append(pending, ok)
}

fn reconcile_selected_account(
  current: Option(Int),
  ordered: List(NetWorthGroup),
) -> #(Option(Int), Option(String)) {
  let first_pending_id =
    ordered
    |> list.find(is_group_pending)
    |> option.from_result
    |> option.then(fn(g) { parse_group_id(g.id) })

  case current {
    Some(id) -> {
      let still_present =
        list.any(ordered, fn(g) { parse_group_id(g.id) == Some(id) })
      case still_present {
        True -> #(Some(id), None)
        False -> #(
          first_pending_id,
          Some(
            "A conta selecionada anteriormente não está mais nesta lista. Exibindo o estado inicial.",
          ),
        )
      }
    }
    None -> #(first_pending_id, None)
  }
}

fn parse_group_id(raw: String) -> Option(Int) {
  case int.parse(raw) {
    Ok(id) -> Some(id)
    Error(Nil) -> None
  }
}

fn account_row_btn_id(account_id: Int) -> String {
  "overview-account-btn-" <> int.to_string(account_id)
}

// ---------------------------------------------------------------------------
// 3. Evolução e Composição por classe
// ---------------------------------------------------------------------------

const evolution_id = "overview-evolution"

const evolution_title = "Evolução do patrimônio"

const evolution_subtitle = "Patrimônio total em reais (inclui aportes)"

fn render_evolution_state(
  period: String,
  content: Element(Msg),
) -> Element(Msg) {
  chart.frame(
    evolution_id,
    evolution_title,
    evolution_subtitle,
    [render_period_selector(period)],
    [content],
  )
}

fn render_evolution(model: Model, discreet: Bool) -> Element(Msg) {
  case model.history {
    NotAsked | Loading ->
      chart.frame(
        evolution_id,
        evolution_title,
        evolution_subtitle,
        [
          render_period_selector(model.period),
          chart.toggle_placeholder(model.evolution_mode),
        ],
        [common.loading_state("evolução do patrimônio")],
      )
    Failed(err) ->
      render_evolution_state(
        model.period,
        common.error_state(
          "Erro ao carregar evolução do patrimônio",
          err,
          RetryAll,
        ),
      )
    Loaded(hist) if hist.points == [] ->
      render_evolution_state(
        model.period,
        common.empty_state(
          "Nenhum retrato neste período",
          "Escolha outro período para consultar a evolução.",
          None,
        ),
      )
    Loaded(hist) -> {
      let gap_notice = case hist.gaps {
        [] -> None
        gaps -> {
          let n = list.length(gaps)
          let label = case n {
            1 -> "Há 1 lacuna sem retrato diário no período selecionado."
            _ ->
              "Há "
              <> int.to_string(n)
              <> " lacunas sem retrato diário no período selecionado."
          }
          Some(label)
        }
      }

      let points =
        list.map(hist.points, fn(pt) {
          chart.LinePoint(
            date: pt.date,
            label: common.short_month_label(pt.date),
            value: common.parse_plot_float(pt.net_worth.amount),
            formatted_value: format.format_money(
              pt.net_worth.amount,
              pt.net_worth.currency,
              False,
            ),
            partial_coverage: pt.missing_count > 0 || pt.stale_count > 0,
          )
        })

      let spec =
        chart.Line(chart.LineSeries(
          id: evolution_id,
          title: evolution_title,
          subtitle: evolution_subtitle,
          period_label: common.period_label(model.period),
          currency: "BRL",
          points: points,
          quality_notice: gap_notice,
        ))

      chart.view(spec, model.evolution_mode, discreet, ToggleEvolutionMode, [
        render_period_selector(model.period),
      ])
    }
  }
}

fn render_composition(model: Model, discreet: Bool) -> Element(Msg) {
  case model.networth_by_class {
    NotAsked ->
      common.not_asked_state(
        "Composição por classe",
        "Aguardando dados de composição.",
      )
    Loading -> common.loading_state("composição por classe")
    Failed(err) ->
      common.error_state(
        "Erro ao carregar composição por classe",
        err,
        RetryAll,
      )
    Loaded(nw) -> {
      let items =
        list.map(nw.groups, fn(g) {
          let pct_float =
            g.pct
            |> option.then(common.parse_plot_float)
            |> option.unwrap(0.0)
          let formatted_pct = case g.pct {
            Some(p) -> format.format_percent(p)
            None -> "—"
          }
          let #(has_val, formatted_val) = case g.amount {
            Some(m) -> #(True, format.format_money(m.amount, m.currency, False))
            None -> #(False, "—")
          }
          chart.BarItem(
            label: g.name,
            share_pct: pct_float,
            formatted_pct: formatted_pct,
            formatted_value: formatted_val,
            has_value: has_val,
          )
        })

      let notice = case list.is_empty(nw.net_worth.quality.missing) {
        True -> None
        False ->
          Some("Itens sem valor aparecem fora do total e sem participação.")
      }

      let spec =
        chart.HorizontalBar(chart.HorizontalBarSeries(
          id: "overview-composition",
          title: "Composição por classe",
          subtitle: "Participação no patrimônio total",
          denominator_label: "Participação no patrimônio total",
          items: items,
          quality_notice: notice,
        ))

      chart.view(
        spec,
        model.composition_mode,
        discreet,
        ToggleCompositionMode,
        [],
      )
    }
  }
}

fn toggle(mode: chart.ViewMode) -> chart.ViewMode {
  case mode {
    chart.ChartView -> chart.TableView
    chart.TableView -> chart.ChartView
  }
}

fn metric(label: String, amount: String, discreet: Bool) -> Element(Msg) {
  html.div([], [
    html.span([attribute.class("type-meta")], [element.text(label)]),
    html.strong([attribute.class("type-metric pfip-num")], [
      common.money_view(amount, "BRL", discreet),
    ]),
  ])
}

fn detail_link(destination: route.Route, label: String) -> Element(Msg) {
  html.a(
    [attribute.class("pfip-link"), attribute.href(route.to_href(destination))],
    [
      element.text(label),
    ],
  )
}

fn income_chart(model: Model, discreet: Bool) -> Element(Msg) {
  let title = "Proventos por mês"
  let tools = [detail_link(route.Income, "Ver proventos")]
  case model.income {
    NotAsked | Loading ->
      chart.frame("income-by-month", title, "", tools, [
        common.loading_state("proventos"),
      ])
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar os proventos",
        err,
        RetryAll,
      )
    Loaded(data) -> {
      let series = income.monthly_series(data)
      let subtitle = "Valores líquidos de " <> series.period_label
      let summary = [
        html.div([attribute.class("pfip-insight-metrics")], [
          metric("Líquido em 12 meses", data.income_12m, discreet),
          metric("Média mensal em 12 meses", data.monthly_avg_12m, discreet),
        ]),
        common.quality_meta_bar(data.quality),
        case data.warnings, data.low_confidence_average {
          [], False -> element.none()
          [], True -> badge.view(badge.Warning, "Média com baixa confiança")
          warnings, low_confidence ->
            html.details([attribute.class("pfip-income-warnings")], [
              html.summary([attribute.class("type-meta-bold")], [
                element.text(case low_confidence {
                  True -> "Média com baixa confiança"
                  False -> "Avisos sobre os proventos"
                }),
              ]),
              performance.render_warnings(warnings),
            ])
        },
      ]
      case data.by_month {
        [] ->
          chart.frame(
            series.id,
            title,
            subtitle,
            tools,
            list.append(summary, [
              common.empty_state(
                "Nenhum provento no período",
                "Os proventos registrados nos lançamentos aparecem aqui.",
                None,
              ),
            ]),
          )
        _ ->
          chart.view_with_summary(
            chart.StackedBar(
              chart.StackedBarSeries(..series, title:, subtitle:),
            ),
            model.income_mode,
            discreet,
            ToggleIncomeMode,
            tools,
            summary,
          )
      }
    }
  }
}

fn liquidity_chart(model: Model, discreet: Bool) -> Element(Msg) {
  let title = "Liquidez por prazo"
  let id = "overview-liquidity"
  let tools = [
    detail_link(
      route.Risk("liquidity", route.default_exposure_scope),
      "Ver risco",
    ),
  ]
  case model.liquidity {
    NotAsked | Loading ->
      chart.frame(id, title, "", tools, [common.loading_state("liquidez")])
    Failed(err) ->
      common.error_state("Não foi possível carregar a liquidez", err, RetryAll)
    Loaded(data) -> {
      let items =
        list.map(data.buckets, fn(bucket) {
          chart.BarItem(
            label: bucket.label,
            share_pct: option.unwrap(
              common.parse_plot_float(bucket.share_pct),
              0.0,
            ),
            formatted_pct: format.format_percent(bucket.share_pct),
            formatted_value: format.format_money(bucket.value_brl, "BRL", False),
            has_value: True,
          )
        })
      let subtitle =
        "Participação no patrimônio em " <> format.format_date(data.as_of)
      let summary = [
        html.div([attribute.class("pfip-insight-metrics")], [
          metric("Disponível na hora", data.available_immediate_brl, discreet),
          metric(
            "Em até 5 dias úteis",
            data.available_5_business_days_brl,
            discreet,
          ),
        ]),
        common.quality_meta_bar(data.quality),
      ]
      case items {
        [] ->
          chart.frame(
            id,
            title,
            subtitle,
            tools,
            list.append(summary, [
              common.empty_state(
                "Sem dados de liquidez",
                "Não há posições avaliadas neste recorte.",
                None,
              ),
            ]),
          )
        _ ->
          chart.view_with_summary(
            chart.HorizontalBar(
              chart.HorizontalBarSeries(
                id:,
                title:,
                subtitle:,
                denominator_label: "Participação no patrimônio total",
                items:,
                quality_notice: case data.incomplete {
                  [] -> None
                  _ -> Some("Cadastro incompleto. Confira os ativos em Risco.")
                },
              ),
            ),
            model.liquidity_mode,
            discreet,
            ToggleLiquidityMode,
            tools,
            summary,
          )
      }
    }
  }
}

fn render_period_selector(current: String) -> Element(Msg) {
  let options = [
    #("3m", "3m"),
    #("6m", "6m"),
    #("12m", "12m"),
    #("ytd", "Ano"),
    #("all", "Tudo"),
  ]

  controls.segmented(
    "Período do gráfico de evolução",
    options,
    current,
    ChangePeriod,
  )
}

// ---------------------------------------------------------------------------
// 3b. Alocação e alvo (Fase 3 — destaque para classes fora da banda)
// ---------------------------------------------------------------------------

fn render_allocation_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  case model.allocation {
    NotAsked | Loading -> element.none()
    Failed(err) ->
      html.section(
        [
          attribute.class("pfip-section pfip-region pfip-region--delay-2"),
          attribute.aria_labelledby("overview-allocation-title"),
        ],
        [
          html.div([attribute.class("pfip-section-header")], [
            html.h2(
              [
                attribute.id("overview-allocation-title"),
                attribute.class("type-section-title"),
              ],
              [element.text("Alocação e alvo")],
            ),
            html.a(
              [attribute.href("/allocation"), attribute.class("pfip-link")],
              [element.text("Abrir Alocação")],
            ),
          ]),
          common.error_state("Erro ao carregar alocação e alvo", err, RetryAll),
        ],
      )
    Loaded(alloc) -> {
      let summary_badge = case alloc.policy_version, alloc.classes_out_of_band {
        None, _ -> badge.view(badge.Neutral, "Sem política ativa")
        Some(_), 0 -> badge.view(badge.Positive, "Todas na banda")
        Some(_), 1 -> badge.view(badge.Warning, "1 classe fora da banda")
        Some(_), n ->
          badge.view(
            badge.Warning,
            int.to_string(n) <> " classes fora da banda",
          )
      }

      let content = case alloc.policy_version, alloc.classes {
        None, [] ->
          common.empty_state(
            "Nenhuma política de alocação ativa",
            "Cadastre a política de alocação pelo cliente de IA para acompanhar alvos e bandas na Visão geral.",
            Some(
              controls.button(controls.Secondary)
              |> controls.compact
              |> controls.view_link(
                [
                  attribute.href("/allocation"),
                ],
                [element.text("Abrir Alocação")],
              ),
            ),
          )
        _, [] ->
          common.empty_state(
            "Sem classes na carteira investível",
            "Quando houver posições investíveis classificadas, o comparativo com o alvo aparecerá aqui.",
            None,
          )
        _, classes -> {
          let rows =
            list.map(classes, fn(c) {
              let out_of_band = c.status != "within_band"
              let row_class = case out_of_band {
                True -> "pfip-row--selected"
                False -> ""
              }
              html.tr([attribute.class(row_class)], [
                html.td([], [
                  html.span([attribute.class("type-ui-bold")], [
                    element.text(c.class_name),
                  ]),
                ]),
                html.td([attribute.class("pfip-num")], [
                  element.text(format.format_percent(c.target_pct)),
                ]),
                html.td([attribute.class("pfip-num")], [
                  element.text(format.format_percent(c.actual_pct)),
                ]),
                html.td([attribute.class("pfip-num")], [
                  element.text(common.format_signed_pp(c.deviation_pct)),
                ]),
                html.td([attribute.class("pfip-num")], [
                  common.signed_money_view(
                    c.deviation_amount_brl,
                    "BRL",
                    discreet,
                  ),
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
                  "Atual, alvo e desvio por classe — classes fora da banda em destaque",
                ),
              ]),
              html.thead([], [
                html.tr([], [
                  html.th([attribute.scope("col")], [element.text("Classe")]),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Alvo"),
                    ],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Atual"),
                    ],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Desvio (p.p.)"),
                    ],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Desvio (R$)"),
                    ],
                  ),
                  html.th([attribute.scope("col")], [element.text("Faixa")]),
                  html.th([attribute.scope("col")], [element.text("Situação")]),
                ]),
              ]),
              html.tbody([], rows),
            ]),
          ])
        }
      }

      html.section(
        [
          attribute.class(
            "pfip-section pfip-region pfip-region--delay-2" <> highlight_class,
          ),
          attribute.aria_labelledby("overview-allocation-title"),
        ],
        [
          html.div([attribute.class("pfip-section-header")], [
            html.div([attribute.class("pfip-pending-inline-group")], [
              html.h2(
                [
                  attribute.id("overview-allocation-title"),
                  attribute.class("type-section-title"),
                ],
                [element.text("Alocação e alvo")],
              ),
              summary_badge,
            ]),
            html.a(
              [attribute.href("/allocation"), attribute.class("pfip-link")],
              [element.text("Abrir Alocação")],
            ),
          ]),
          content,
        ],
      )
    }
  }
}

// ---------------------------------------------------------------------------
// 4. Maiores posições (Top 10 linking to /assets/{id})
// ---------------------------------------------------------------------------

fn render_top_positions_section(model: Model, discreet: Bool) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-3"),
      attribute.aria_labelledby("overview-positions-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("overview-positions-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Maiores posições")],
        ),
        html.a([attribute.href("/positions"), attribute.class("pfip-link")], [
          element.text("Ver todas as posições"),
        ]),
      ]),
      case model.positions {
        NotAsked ->
          common.not_asked_state(
            "Maiores posições",
            "Aguardando lista de posições.",
          )
        Loading -> common.loading_state("posições")
        Failed(err) ->
          common.error_state("Erro ao carregar posições", err, RetryAll)
        Loaded(pos_resp) ->
          case
            list.filter(pos_resp.items, fn(item) {
              option.is_some(item.value_brl)
            })
          {
            [] ->
              common.empty_state(
                "Nenhuma posição avaliada",
                "Registre lançamentos ou atualize as avaliações pelo cliente de IA para visualizar suas maiores posições.",
                None,
              )
            items -> render_top_positions_table(items, discreet)
          }
      },
    ],
  )
}

fn render_top_positions_table(
  items: List(PositionItem),
  discreet: Bool,
) -> Element(Msg) {
  let rows =
    list.map(items, fn(item) {
      let href =
        route.to_href(route.AssetDetail(
          asset_id: item.asset_id,
          account_id: Some(item.account_id),
          return_to: None,
        ))
      let display_name = case item.asset_symbol {
        Some(sym) if sym != "" -> sym <> " — " <> item.asset_name
        _ -> item.asset_name
      }

      html.tr([], [
        html.td([], [
          html.a([attribute.href(href), attribute.class("pfip-link")], [
            element.text(display_name),
          ]),
        ]),
        html.td([], [element.text(item.account_name)]),
        html.td([], [element.text(common.asset_kind_label(item.asset_kind))]),
        html.td([attribute.class("pfip-num")], [
          common.optional_brl_view(item.value_brl, discreet, "Sem valor"),
        ]),
        html.td([attribute.class("pfip-num")], [
          element.text(case item.share_pct {
            Some(pct) -> format.format_percent(pct)
            None -> "—"
          }),
        ]),
        html.td([], [common.freshness_badge(item.freshness)]),
      ])
    })

  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text(
          "Até 10 posições por valor e participação no patrimônio total",
        ),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Ativo")]),
          html.th([attribute.scope("col")], [element.text("Conta")]),
          html.th([attribute.scope("col")], [element.text("Tipo")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Valor (BRL)"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Participação"),
          ]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
        ]),
      ]),
      html.tbody([], rows),
    ]),
  ])
}

// ---------------------------------------------------------------------------
// API effects
// ---------------------------------------------------------------------------

fn fetch_all(period: String) -> Effect(Msg) {
  effect.batch([
    client.get_networth("class", "total", GotNetWorthByClass),
    client.get_networth("account", "total", GotNetWorthByAccount),
    fetch_history_for_period(period),
    client.list_top_positions(GotPositions),
    client.get_allocation(None, GotAllocation),
    client.get_income(GotIncome),
    client.get_liquidity(GotLiquidity),
    client.get_overview(GotOverview),
  ])
}

/// Up to five titles maturing in the next six months, as `overview_get` lists
/// them. Quiet while loading or on error; hidden when
/// nothing matures.
fn render_maturities_section(
  remote_overview: Remote(OverviewResponse),
  discreet: Bool,
) -> Element(Msg) {
  case remote_overview {
    NotAsked | Loading | Failed(_) -> element.none()
    Loaded(resp) ->
      case resp.next_maturities {
        [] -> element.none()
        items ->
          html.section(
            [
              attribute.class("pfip-section pfip-region"),
              attribute.aria_labelledby("overview-maturities-title"),
            ],
            [
              html.div([attribute.class("pfip-section-header")], [
                html.h2(
                  [
                    attribute.id("overview-maturities-title"),
                    attribute.class("type-section-title"),
                  ],
                  [element.text("Próximos vencimentos")],
                ),
                html.a(
                  [
                    attribute.href(
                      route.to_href(route.Risk(
                        route.default_exposure_dimension,
                        route.default_exposure_scope,
                      )),
                    ),
                    attribute.class("pfip-link"),
                  ],
                  [
                    element.text("Abrir risco"),
                    icons.arrow_up_right(icons.Inline),
                  ],
                ),
              ]),
              html.div([attribute.class("pfip-table-scroll")], [
                html.table([attribute.class("pfip-table")], [
                  html.caption([attribute.class("sr-only")], [
                    element.text("Títulos que vencem nos próximos seis meses"),
                  ]),
                  html.thead([], [
                    html.tr([], [
                      html.th([attribute.scope("col")], [
                        element.text("Vencimento"),
                      ]),
                      html.th([attribute.scope("col")], [element.text("Ativo")]),
                      html.th(
                        [attribute.scope("col"), attribute.class("pfip-num")],
                        [element.text("Valor")],
                      ),
                    ]),
                  ]),
                  html.tbody(
                    [],
                    list.map(list.take(items, 5), fn(item) {
                      html.tr([], [
                        html.td([], [
                          element.text(format.format_date(item.maturity_date)),
                        ]),
                        html.th([attribute.scope("row")], [
                          html.a(
                            [
                              attribute.href(
                                route.to_href(route.AssetDetail(
                                  item.asset_id,
                                  Some(item.account_id),
                                  return_to: None,
                                )),
                              ),
                              attribute.class("pfip-link"),
                            ],
                            [element.text(item.asset_name)],
                          ),
                        ]),
                        html.td([attribute.class("pfip-num")], [
                          common.money_view(item.value_brl, "BRL", discreet),
                        ]),
                      ])
                    }),
                  ),
                ]),
              ]),
            ],
          )
      }
  }
}

fn fetch_history_for_period(period: String) -> Effect(Msg) {
  let granularity = case period {
    "all" -> "month"
    _ -> "day"
  }
  client.get_networth_history(period, granularity, GotHistory(period, _))
}
