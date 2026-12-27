//// Positions screen (`/positions`) and Asset Detail screen (`/assets/{id}`) · Fase 1.
////
//// - `/positions`: grouping (`class`/`account`/`institution`/`kind`), filters
////   (account, kind, only_investable), comparable table with tabular figures,
////   badges (`Sem valor`, `Avaliação vencida`, `Em dia`), and links to `/assets/{id}`.
//// - `/assets/{id}`: asset metadata + terms, positions by account, price history
////   chart + equivalent table, entries, valuation history, and **Atualizar valor**
////   modal (`valuation_record`) preserving inputs on error.

import api/client
import api/types.{
  type AccountItem, type AccountListResponse, type AssetDetail,
  type EntryListResponse, type NetWorthResponse, type PositionItem,
  type PositionListResponse, type PriceGetResponse, type ValuationListResponse,
  type ValuationRecordResponse,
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
import ui/browser
import ui/chart
import ui/clipboard
import ui/controls
import ui/dialog

// ---------------------------------------------------------------------------
// Positions List (`/positions`)
// ---------------------------------------------------------------------------

pub type ListModel {
  ListModel(
    group_by: String,
    account_id: Option(Int),
    kind: Option(String),
    only_investable: Bool,
    positions: Remote(PositionListResponse),
    grouped_networth: Remote(NetWorthResponse),
    accounts: Remote(AccountListResponse),
    filters_expanded: Bool,
    summary_expanded: Bool,
    return_focus: Option(String),
    reloading: Bool,
  )
}

pub type PositionScope {
  PositionScope(
    account_id: Option(Int),
    kind: Option(String),
    only_investable: Bool,
  )
}

pub type ListMsg {
  GotPositions(PositionScope, Result(PositionListResponse, ApiError))
  GotGroupedNetWorth(String, Bool, Result(NetWorthResponse, ApiError))
  GotAccounts(Result(AccountListResponse, ApiError))
  SetGroupBy(String)
  SetAccountFilter(String)
  SetKindFilter(String)
  ToggleOnlyInvestable
  ToggleFilters
  ToggleSummary
  ClearFilters
  RetryList
}

pub fn init_list(
  group_by: String,
  account_id: Option(Int),
  kind: Option(String),
  only_investable: Bool,
) -> #(ListModel, Effect(ListMsg)) {
  let model =
    ListModel(
      group_by: group_by,
      account_id: account_id,
      kind: kind,
      only_investable: only_investable,
      positions: Loading,
      grouped_networth: Loading,
      accounts: Loading,
      filters_expanded: False,
      summary_expanded: False,
      return_focus: None,
      reloading: False,
    )
  #(model, fetch_list_all(group_by, account_id, kind, only_investable))
}

pub fn reload_list(model: ListModel) -> #(ListModel, Effect(ListMsg)) {
  #(
    ListModel(..model, reloading: True),
    fetch_list_all(
      model.group_by,
      model.account_id,
      model.kind,
      model.only_investable,
    ),
  )
}

pub fn current_list_route(model: ListModel) -> route.Route {
  route.Positions(
    group_by: model.group_by,
    account_id: model.account_id,
    kind: model.kind,
    only_investable: model.only_investable,
  )
}

pub fn restore_list_focus(
  model: ListModel,
  id: String,
) -> #(ListModel, Effect(ListMsg)) {
  case string.starts_with(id, "position-"), model.positions {
    True, Loaded(_) -> #(model, browser.focus_after_render_effect(id, True))
    True, _ -> #(ListModel(..model, return_focus: Some(id)), effect.none())
    False, _ -> #(model, effect.none())
  }
}

pub fn update_list(
  model: ListModel,
  msg: ListMsg,
) -> #(ListModel, Effect(ListMsg)) {
  let active_scope =
    PositionScope(model.account_id, model.kind, model.only_investable)
  case msg {
    GotPositions(scope, _) if scope != active_scope -> #(model, effect.none())
    GotPositions(_, Ok(data)) -> #(
      ListModel(
        ..model,
        positions: Loaded(data),
        return_focus: None,
        reloading: False,
      ),
      case model.return_focus {
        Some(id) -> browser.focus_after_render_effect(id, True)
        None -> effect.none()
      },
    )
    GotPositions(_, Error(err)) -> #(
      ListModel(..model, positions: Failed(err), reloading: False),
      effect.none(),
    )
    GotGroupedNetWorth(group_by, investable, _)
      if group_by != model.group_by || investable != model.only_investable
    -> #(model, effect.none())
    GotGroupedNetWorth(_, _, Ok(data)) -> #(
      ListModel(..model, grouped_networth: Loaded(data), reloading: False),
      effect.none(),
    )
    GotGroupedNetWorth(_, _, Error(err)) -> #(
      ListModel(..model, grouped_networth: Failed(err), reloading: False),
      effect.none(),
    )
    GotAccounts(Ok(data)) -> #(
      ListModel(..model, accounts: Loaded(data)),
      effect.none(),
    )
    GotAccounts(Error(err)) -> #(
      ListModel(..model, accounts: Failed(err)),
      effect.none(),
    )
    SetGroupBy(group_by) -> {
      #(
        ListModel(..model, group_by: group_by, grouped_networth: Loading),
        fetch_grouped_networth(group_by, model.only_investable),
      )
    }
    SetAccountFilter(raw) -> {
      let account_id = case int.parse(raw) {
        Ok(id) -> Some(id)
        Error(Nil) -> None
      }
      #(
        ListModel(..model, account_id: account_id, positions: Loading),
        fetch_positions(account_id, model.kind, model.only_investable),
      )
    }
    SetKindFilter(raw) -> {
      let kind = case string.trim(raw) {
        "" -> None
        k -> Some(k)
      }
      #(
        ListModel(..model, kind: kind, positions: Loading),
        fetch_positions(model.account_id, kind, model.only_investable),
      )
    }
    ToggleOnlyInvestable -> {
      let next_investable = !model.only_investable
      #(
        ListModel(
          ..model,
          only_investable: next_investable,
          positions: Loading,
          grouped_networth: Loading,
        ),
        effect.batch([
          fetch_positions(model.account_id, model.kind, next_investable),
          fetch_grouped_networth(model.group_by, next_investable),
        ]),
      )
    }
    ToggleFilters -> #(
      ListModel(..model, filters_expanded: !model.filters_expanded),
      effect.none(),
    )
    ToggleSummary -> #(
      ListModel(..model, summary_expanded: !model.summary_expanded),
      effect.none(),
    )
    ClearFilters -> #(
      ListModel(
        ..model,
        account_id: None,
        kind: None,
        only_investable: False,
        positions: Loading,
        grouped_networth: Loading,
      ),
      fetch_list_all(model.group_by, None, None, False),
    )
    RetryList -> #(
      ListModel(
        ..model,
        positions: Loading,
        grouped_networth: Loading,
        accounts: Loading,
      ),
      fetch_list_all(
        model.group_by,
        model.account_id,
        model.kind,
        model.only_investable,
      ),
    )
  }
}

pub fn view_list(
  model: ListModel,
  display: controls.Display,
) -> Element(ListMsg) {
  let discreet = display.discreet
  let accounts_list = case model.accounts {
    Loaded(resp) -> resp.items
    _ -> []
  }

  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [
          element.text("Posições"),
        ]),
        case model.positions {
          Loaded(pos) ->
            html.div([attribute.class("pfip-page-subtitle-row")], [
              html.span([attribute.class("type-meta")], [
                element.text(
                  "Posição de " <> format.format_date(pos.quality.as_of),
                ),
              ]),
              common.quality_meta_bar(pos.quality),
            ])
          Loading ->
            html.div([attribute.class("pfip-page-subtitle-row")], [
              html.span([attribute.class("type-meta")], [
                common.skeleton_text("Posição de 00/00/0000"),
              ]),
              html.span(
                [attribute.class("pfip-badge pfip-shimmer pfip-skeleton-text")],
                [element.text("2 avaliações vencidas")],
              ),
              html.span([attribute.class("type-meta")], [
                common.skeleton_text("Dado mais antigo 00/00/0000"),
              ]),
            ])
          _ -> element.none()
        },
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let filters = render_list_filters(model, accounts_list, display)

  let groups_summary = case model.grouped_networth {
    NotAsked -> element.none()
    Loading -> common.loading_state("agrupamento")
    Failed(err) ->
      common.error_state("Erro ao carregar agrupamento", err, RetryList)
    Loaded(nw) -> render_groups_summary(nw, model, discreet)
  }

  let table_block = case model.positions {
    NotAsked ->
      common.not_asked_state(
        "Posições",
        "Escolha um recorte para consultar suas posições.",
      )
    Loading -> common.loading_state("posições")
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar as posições",
        err,
        RetryList,
      )
    Loaded(pos_resp) ->
      case pos_resp.items {
        [] ->
          common.empty_state(
            "Nenhuma posição neste recorte",
            "Ajuste os filtros aplicados ou registre lançamentos pelo cliente de IA.",
            Some(
              controls.button(controls.Secondary)
              |> controls.compact
              |> controls.view(
                [
                  attribute.type_("button"),
                  event.on_click(ClearFilters),
                ],
                [element.text("Limpar filtros")],
              ),
            ),
          )
        items -> render_positions_table(items, model, discreet)
      }
  }

  let has_filter =
    option.is_some(model.account_id)
    || option.is_some(model.kind)
    || model.only_investable
  html.div([attribute.class("pfip-page-stack")], [
    header,
    html.div([attribute.class("pfip-position-controls")], [
      mobile_disclosure(
        "positions-filters",
        case has_filter {
          True -> "Filtros · recorte ativo"
          False -> "Filtros"
        },
        model.filters_expanded,
        ToggleFilters,
        filters,
      ),
      mobile_disclosure(
        "positions-summary",
        "Resumo por " <> string.lowercase(common.group_by_label(model.group_by)),
        model.summary_expanded,
        ToggleSummary,
        groups_summary,
      ),
    ]),
    table_block,
  ])
}

fn mobile_disclosure(
  id: String,
  label: String,
  expanded: Bool,
  toggle: ListMsg,
  content: Element(ListMsg),
) -> Element(ListMsg) {
  html.div([attribute.class("pfip-mobile-disclosure")], [
    controls.button(controls.Secondary)
      |> controls.class("pfip-mobile-disclosure-toggle")
      |> controls.view(
        [
          attribute.type_("button"),
          attribute.aria_expanded(expanded),
          attribute.aria_controls(id),
          event.on_click(toggle),
        ],
        [
          html.span([], [element.text(label)]),
          html.span([attribute.aria_hidden(True)], [
            element.text(case expanded {
              True -> "−"
              False -> "+"
            }),
          ]),
        ],
      ),
    html.div(
      [
        attribute.id(id),
        attribute.class(case expanded {
          True -> "pfip-mobile-disclosure-content"
          False ->
            "pfip-mobile-disclosure-content pfip-mobile-disclosure-content--collapsed"
        }),
      ],
      [content],
    ),
  ])
}

fn render_list_filters(
  model: ListModel,
  accounts: List(AccountItem),
  display: controls.Display,
) -> Element(ListMsg) {
  let group_options = [
    #("class", "Por classe"),
    #("account", "Por conta"),
    #("institution", "Por instituição"),
    #("kind", "Por tipo"),
  ]

  let kind_options = [
    #("", "Todos os tipos"),
    #("stock_br", "Ação Brasil"),
    #("fii", "FII"),
    #("etf_br", "ETF Brasil"),
    #("etf_foreign", "ETF exterior"),
    #("stock_foreign", "Ação exterior"),
    #("treasury", "Tesouro Direto"),
    #("bank_bond", "CDB / RDB"),
    #("exempt_bond", "LCI / LCA / CRI / CRA"),
    #("fund", "Fundo"),
    #("pension", "Previdência"),
    #("crypto", "Criptoativo"),
    #("cash", "Caixa"),
    #("fgts", "FGTS"),
    #("real_estate", "Imóvel"),
    #("vehicle", "Veículo"),
  ]

  let current_account_str = case model.account_id {
    Some(id) -> int.to_string(id)
    None -> ""
  }
  let current_kind_str = option.unwrap(model.kind, "")

  html.section(
    [
      attribute.class("pfip-filter-bar"),
      attribute.aria_label("Filtros e agrupamento de posições"),
    ],
    [
      html.div([attribute.class("pfip-filter-field")], [
        controls.select(
          display,
          "Agrupamento",
          group_options,
          model.group_by,
          SetGroupBy,
        ),
      ]),
      html.div([attribute.class("pfip-filter-field")], [
        controls.select(
          display,
          "Conta",
          [
            #("", "Todas as contas"),
            ..list.map(accounts, fn(acc) { #(int.to_string(acc.id), acc.name) })
          ],
          current_account_str,
          SetAccountFilter,
        ),
      ]),
      html.div([attribute.class("pfip-filter-field")], [
        controls.select(
          display,
          "Tipo de ativo",
          kind_options,
          current_kind_str,
          SetKindFilter,
        ),
      ]),
      html.div([attribute.class("pfip-filter-actions")], [
        controls.button(controls.Secondary)
          |> controls.compact
          |> controls.pressed(model.only_investable)
          |> controls.view(
            [
              attribute.type_("button"),
              event.on_click(ToggleOnlyInvestable),
            ],
            [element.text("Só carteira investível")],
          ),
        case
          option.is_some(model.account_id)
          || option.is_some(model.kind)
          || model.only_investable
        {
          True ->
            controls.button(controls.Ghost)
            |> controls.compact
            |> controls.view(
              [
                attribute.type_("button"),
                event.on_click(ClearFilters),
              ],
              [element.text("Limpar filtros")],
            )
          False -> element.none()
        },
      ]),
    ],
  )
}

fn render_groups_summary(
  nw: NetWorthResponse,
  model: ListModel,
  discreet: Bool,
) -> Element(ListMsg) {
  let group_by = model.group_by
  let scope_label = case model.only_investable {
    True -> "Participação na carteira investível"
    False -> "Participação no patrimônio total"
  }

  let scope_label = case model.account_id, model.kind {
    None, None -> scope_label
    _, _ -> scope_label <> " · todas as contas e tipos"
  }

  let rows =
    list.map(nw.groups, fn(g) {
      let pct_text = case g.pct {
        Some(p) -> format.format_percent(p)
        None -> "—"
      }
      let status_badge = case g.quality.missing, g.quality.stale {
        [_, ..], _ -> badge.missing_value()
        [], [_, ..] -> badge.stale_valuation()
        [], [] -> badge.up_to_date()
      }
      html.tr([], [
        html.td([attribute.class("type-ui-bold")], [element.text(g.name)]),
        html.td([attribute.class("pfip-num")], [
          common.optional_money_view(g.amount, discreet, "Sem valor"),
        ]),
        html.td([attribute.class("pfip-num")], [element.text(pct_text)]),
        html.td([], [status_badge]),
      ])
    })

  html.section(
    [
      attribute.class("pfip-section pfip-region"),
      attribute.aria_labelledby("positions-groups-title"),
    ],
    [
      html.h2(
        [
          attribute.id("positions-groups-title"),
          attribute.class("type-section-title"),
        ],
        [
          element.text(
            "Resumo por " <> string.lowercase(common.group_by_label(group_by)),
          ),
        ],
      ),
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [element.text(scope_label)]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [
                element.text(common.group_by_label(group_by)),
              ]),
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
      ]),
    ],
  )
}

fn render_positions_table(
  items: List(PositionItem),
  model: ListModel,
  discreet: Bool,
) -> Element(ListMsg) {
  let caption_text = case model.only_investable {
    True -> "Posições da carteira investível"
    False -> "Todas as posições consolidadas"
  }

  let rows =
    list.map(items, fn(item) {
      let id =
        "position-"
        <> int.to_string(item.account_id)
        <> "-"
        <> int.to_string(item.asset_id)
      let href =
        route.to_href(route.AssetDetail(
          asset_id: item.asset_id,
          account_id: Some(item.account_id),
          return_to: Some(route.to_href(current_list_route(model)) <> "#" <> id),
        ))
      let ticker = case item.asset_symbol {
        Some(sym) if sym != "" ->
          html.span([attribute.class("pfip-position-symbol")], [
            element.text(sym <> " — "),
          ])
        _ -> element.none()
      }
      let date_text = case item.data_date {
        Some(iso) -> format.format_date(iso)
        None -> "—"
      }
      let gain_cell = case item.unrealized_gain_brl {
        Some(g) -> common.signed_money_view(g, "BRL", discreet)
        None ->
          html.span([attribute.aria_label("Ganho indisponível")], [
            element.text("—"),
          ])
      }

      html.tr([], [
        html.td([], [
          html.a(
            [
              attribute.id(id),
              attribute.href(href),
              attribute.class("pfip-link"),
            ],
            [
              ticker,
              element.text(item.asset_name),
            ],
          ),
          html.div([attribute.class("type-meta pfip-position-kind")], [
            element.text(
              common.asset_kind_label(item.asset_kind) <> " · " <> item.currency,
            ),
          ]),
          html.div([attribute.class("type-meta pfip-position-account")], [
            element.text(item.account_name),
          ]),
          html.div([attribute.class("pfip-compact-status")], [
            common.freshness_badge(item.freshness),
          ]),
        ]),
        html.td([], [
          html.a(
            [
              attribute.href(
                route.to_href(route.AccountDetail(
                  account_id: item.account_id,
                  tab: route.default_account_tab,
                )),
              ),
              attribute.class("pfip-link"),
            ],
            [element.text(item.account_name)],
          ),
        ]),
        html.td([attribute.class("pfip-num")], [
          common.quantity_view(item.quantity, discreet),
        ]),
        html.td([attribute.class("pfip-num")], [
          common.optional_brl_view(
            item.avg_price_brl,
            discreet,
            "Preço médio indisponível",
          ),
        ]),
        html.td([attribute.class("pfip-num")], [element.text(date_text)]),
        html.td([attribute.class("pfip-num")], [
          common.optional_brl_view(item.value_brl, discreet, "Sem valor"),
        ]),
        html.td([attribute.class("pfip-num")], [
          common.optional_brl_view(
            item.total_cost_brl,
            discreet,
            "Custo indisponível",
          ),
        ]),
        html.td([attribute.class("pfip-num")], [gain_cell]),
        html.td([], [common.freshness_badge(item.freshness)]),
      ])
    })

  html.div(
    [attribute.class("pfip-table-scroll pfip-region pfip-region--delay-1")],
    [
      html.table([attribute.class("pfip-table pfip-positions-table")], [
        html.caption([], [element.text(caption_text)]),
        html.thead([], [
          html.tr([], [
            html.th([attribute.scope("col")], [element.text("Ativo")]),
            html.th([attribute.scope("col")], [element.text("Conta")]),
            html.th([attribute.scope("col"), attribute.class("pfip-num")], [
              element.text("Quantidade"),
            ]),
            html.th([attribute.scope("col"), attribute.class("pfip-num")], [
              element.text("Preço médio (BRL)"),
            ]),
            html.th([attribute.scope("col"), attribute.class("pfip-num")], [
              element.text("Data do dado"),
            ]),
            html.th([attribute.scope("col"), attribute.class("pfip-num")], [
              element.text("Valor (BRL)"),
            ]),
            html.th([attribute.scope("col"), attribute.class("pfip-num")], [
              element.text("Custo (BRL)"),
            ]),
            html.th([attribute.scope("col"), attribute.class("pfip-num")], [
              element.text("Ganho não realizado"),
            ]),
            html.th([attribute.scope("col")], [element.text("Situação")]),
          ]),
        ]),
        html.tbody([], rows),
      ]),
    ],
  )
}

fn scope_for(only_investable: Bool) -> String {
  case only_investable {
    True -> "investable"
    False -> "total"
  }
}

fn fetch_positions(
  account_id: Option(Int),
  kind: Option(String),
  only_investable: Bool,
) -> Effect(ListMsg) {
  client.list_scoped_positions(
    account_id,
    kind,
    scope_for(only_investable),
    GotPositions(PositionScope(account_id, kind, only_investable), _),
  )
}

fn fetch_grouped_networth(
  group_by: String,
  only_investable: Bool,
) -> Effect(ListMsg) {
  client.get_networth(group_by, scope_for(only_investable), GotGroupedNetWorth(
    group_by,
    only_investable,
    _,
  ))
}

fn fetch_list_all(
  group_by: String,
  account_id: Option(Int),
  kind: Option(String),
  only_investable: Bool,
) -> Effect(ListMsg) {
  effect.batch([
    fetch_positions(account_id, kind, only_investable),
    fetch_grouped_networth(group_by, only_investable),
    client.list_accounts(GotAccounts),
  ])
}

// ---------------------------------------------------------------------------
// Asset Detail (`/assets/{id}`)
// ---------------------------------------------------------------------------

pub type ValuationModalState {
  ValuationModalState(
    account_id: Int,
    account_name: String,
    amount: String,
    amount_error: Option(String),
    as_of: String,
    as_of_error: Option(String),
    fx_rate: String,
    fx_rate_error: Option(String),
    note: String,
    submit_error: Option(String),
    submitting: Bool,
  )
}

pub type DetailModel {
  DetailModel(
    asset_id: Int,
    account_context: Option(Int),
    return_to: Option(String),
    asset: Remote(AssetDetail),
    positions: Remote(PositionListResponse),
    prices: Remote(PriceGetResponse),
    entries: Remote(EntryListResponse),
    valuations: Remote(ValuationListResponse),
    price_chart_mode: chart.ViewMode,
    valuation_modal: Option(ValuationModalState),
    valuation_success: Option(String),
    clipboard: clipboard.Model(Nil),
  )
}

pub type DetailMsg {
  GotAsset(Result(AssetDetail, ApiError))
  GotAssetPositions(Result(PositionListResponse, ApiError))
  GotAssetPrices(Result(PriceGetResponse, ApiError))
  GotAssetEntries(Result(EntryListResponse, ApiError))
  GotAssetValuations(Result(ValuationListResponse, ApiError))
  TogglePriceChartMode
  OpenValuationModal(Int, String)
  CloseValuationModal
  /// A press outside the dialog: it stays open, with what was typed.
  DialogKeptOpen
  ValuationAmountInput(String)
  ValuationDateInput(String)
  ValuationFxRateInput(String)
  ValuationNoteInput(String)
  SubmitValuation
  GotValuationRecorded(Result(ValuationRecordResponse, ApiError))
  Clipboard(clipboard.Msg(Nil))
  RetryDetail
}

pub fn init_detail(
  asset_id: Int,
  account_context: Option(Int),
  return_to: Option(String),
) -> #(DetailModel, Effect(DetailMsg)) {
  let model =
    DetailModel(
      asset_id: asset_id,
      account_context: account_context,
      return_to: return_to,
      asset: Loading,
      positions: Loading,
      prices: Loading,
      entries: Loading,
      valuations: Loading,
      price_chart_mode: chart.ChartView,
      valuation_modal: None,
      valuation_success: None,
      clipboard: clipboard.init(),
    )
  #(model, fetch_detail_all(asset_id))
}

pub fn reload_detail(model: DetailModel) -> #(DetailModel, Effect(DetailMsg)) {
  #(model, fetch_detail_all(model.asset_id))
}

pub fn update_detail(
  model: DetailModel,
  msg: DetailMsg,
) -> #(DetailModel, Effect(DetailMsg)) {
  case msg {
    GotAsset(Ok(data)) -> #(
      DetailModel(..model, asset: Loaded(data)),
      effect.none(),
    )
    GotAsset(Error(err)) -> #(
      DetailModel(..model, asset: Failed(err)),
      effect.none(),
    )

    GotAssetPositions(Ok(data)) -> #(
      DetailModel(..model, positions: Loaded(data)),
      effect.none(),
    )
    GotAssetPositions(Error(err)) -> #(
      DetailModel(..model, positions: Failed(err)),
      effect.none(),
    )

    GotAssetPrices(Ok(data)) -> #(
      DetailModel(..model, prices: Loaded(data)),
      effect.none(),
    )
    GotAssetPrices(Error(err)) -> #(
      DetailModel(..model, prices: Failed(err)),
      effect.none(),
    )

    GotAssetEntries(Ok(data)) -> #(
      DetailModel(..model, entries: Loaded(data)),
      effect.none(),
    )
    GotAssetEntries(Error(err)) -> #(
      DetailModel(..model, entries: Failed(err)),
      effect.none(),
    )

    GotAssetValuations(Ok(data)) -> #(
      DetailModel(..model, valuations: Loaded(data)),
      effect.none(),
    )
    GotAssetValuations(Error(err)) -> #(
      DetailModel(..model, valuations: Failed(err)),
      effect.none(),
    )

    TogglePriceChartMode -> {
      let next = case model.price_chart_mode {
        chart.ChartView -> chart.TableView
        chart.TableView -> chart.ChartView
      }
      #(DetailModel(..model, price_chart_mode: next), effect.none())
    }

    OpenValuationModal(account_id, account_name) -> {
      let default_date = case model.positions {
        Loaded(p) -> p.quality.as_of
        _ -> ""
      }
      #(
        DetailModel(
          ..model,
          valuation_success: None,
          valuation_modal: Some(ValuationModalState(
            account_id: account_id,
            account_name: account_name,
            amount: "",
            amount_error: None,
            as_of: default_date,
            as_of_error: None,
            fx_rate: "",
            fx_rate_error: None,
            note: "",
            submit_error: None,
            submitting: False,
          )),
        ),
        effect.none(),
      )
    }

    DialogKeptOpen -> #(model, effect.none())
    CloseValuationModal ->
      case model.valuation_modal {
        Some(modal) if modal.submitting -> #(model, effect.none())
        _ -> #(DetailModel(..model, valuation_modal: None), effect.none())
      }

    ValuationAmountInput(v) -> #(
      DetailModel(
        ..model,
        valuation_modal: option.map(model.valuation_modal, fn(m) {
          ValuationModalState(
            ..m,
            amount: v,
            amount_error: None,
            submit_error: None,
          )
        }),
      ),
      effect.none(),
    )

    ValuationDateInput(v) -> #(
      DetailModel(
        ..model,
        valuation_modal: option.map(model.valuation_modal, fn(m) {
          ValuationModalState(
            ..m,
            as_of: v,
            as_of_error: None,
            submit_error: None,
          )
        }),
      ),
      effect.none(),
    )

    ValuationFxRateInput(v) -> #(
      DetailModel(
        ..model,
        valuation_modal: option.map(model.valuation_modal, fn(m) {
          ValuationModalState(
            ..m,
            fx_rate: v,
            fx_rate_error: None,
            submit_error: None,
          )
        }),
      ),
      effect.none(),
    )
    ValuationNoteInput(v) -> #(
      DetailModel(
        ..model,
        valuation_modal: option.map(model.valuation_modal, fn(m) {
          ValuationModalState(..m, note: v, submit_error: None)
        }),
      ),
      effect.none(),
    )

    SubmitValuation ->
      case model.valuation_modal, model.asset {
        Some(modal), _ if modal.submitting -> #(model, effect.none())
        Some(modal), Loaded(detail) -> {
          let currency = detail.asset.currency
          let amt_res = common.validate_valuation_amount(modal.amount, currency)
          let date_res = common.validate_iso_date(modal.as_of)
          let fx_res =
            common.validate_valuation_fx_rate(modal.fx_rate, currency)
          case amt_res, date_res, fx_res {
            Ok(canonical_amount), Ok(canonical_date), Ok(fx_rate) -> {
              let notes = case string.trim(modal.note) {
                "" -> None
                n -> Some(n)
              }
              #(
                DetailModel(
                  ..model,
                  valuation_modal: Some(
                    ValuationModalState(
                      ..modal,
                      amount_error: None,
                      as_of_error: None,
                      fx_rate_error: None,
                      submit_error: None,
                      submitting: True,
                    ),
                  ),
                ),
                client.record_valuation(
                  modal.account_id,
                  model.asset_id,
                  canonical_date,
                  canonical_amount,
                  currency,
                  fx_rate,
                  "manual",
                  notes,
                  GotValuationRecorded,
                ),
              )
            }
            _, _, _ -> {
              let amt_err = case amt_res {
                Ok(_) -> None
                Error(e) -> Some(e)
              }
              let date_err = case date_res {
                Ok(_) -> None
                Error(e) -> Some(e)
              }
              let fx_rate_error = case fx_res {
                Ok(_) -> None
                Error(e) -> Some(e)
              }
              #(
                DetailModel(
                  ..model,
                  valuation_modal: Some(
                    ValuationModalState(
                      ..modal,
                      amount_error: amt_err,
                      as_of_error: date_err,
                      fx_rate_error:,
                    ),
                  ),
                ),
                effect.none(),
              )
            }
          }
        }
        _, _ -> #(model, effect.none())
      }

    GotValuationRecorded(Ok(_resp)) -> #(
      DetailModel(
        ..model,
        valuation_modal: None,
        valuation_success: Some("Valor declarado gravado com sucesso."),
      ),
      fetch_detail_all(model.asset_id),
    )

    GotValuationRecorded(Error(err)) -> #(
      DetailModel(
        ..model,
        // Preserve ALL form inputs when API fails!
        valuation_modal: option.map(model.valuation_modal, fn(m) {
          ValuationModalState(
            ..m,
            submitting: False,
            submit_error: Some(err.message),
          )
        }),
      ),
      effect.none(),
    )

    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(DetailModel(..model, clipboard: next), effect.map(fx, Clipboard))
    }

    RetryDetail -> #(
      DetailModel(
        ..model,
        asset: Loading,
        positions: Loading,
        prices: Loading,
        entries: Loading,
        valuations: Loading,
      ),
      fetch_detail_all(model.asset_id),
    )
  }
}

pub fn view_detail(
  model: DetailModel,
  display: controls.Display,
) -> Element(DetailMsg) {
  let discreet = display.discreet
  let back_link =
    html.a(
      [
        attribute.href(option.unwrap(model.return_to, "/positions")),
        attribute.class("pfip-link"),
      ],
      [
        element.text("← Voltar para Posições"),
      ],
    )

  let body = case model.asset {
    NotAsked -> common.not_asked_state("Ativo", "Selecione um ativo.")
    Loading -> common.loading_state("detalhes do ativo")
    Failed(err) ->
      common.error_state("Não foi possível carregar o ativo", err, RetryDetail)
    Loaded(detail) -> render_asset_detail_body(model, detail, discreet)
  }

  let modal_node = case model.valuation_modal, model.asset {
    Some(modal), Loaded(detail) ->
      dialog.valuation_record_dialog(dialog.ValuationDialogConfig(
        title: "Atualizar valor declarado",
        target_label: detail.asset.name <> " · " <> modal.account_name,
        currency: detail.asset.currency,
        amount: modal.amount,
        amount_error: modal.amount_error,
        as_of: modal.as_of,
        as_of_error: modal.as_of_error,
        fx_rate: modal.fx_rate,
        fx_rate_error: modal.fx_rate_error,
        note: modal.note,
        submit_error: modal.submit_error,
        submitting: modal.submitting,
        submit_label: "Salvar valor",
        on_amount_input: ValuationAmountInput,
        on_as_of_input: ValuationDateInput,
        on_fx_rate_input: ValuationFxRateInput,
        on_note_input: ValuationNoteInput,
        on_submit: SubmitValuation,
        on_cancel: CloseValuationModal,
        on_dismiss_refused: DialogKeptOpen,
      ))
    _, _ -> element.none()
  }

  html.div([attribute.class("pfip-page-stack")], [
    back_link,
    body,
    modal_node,
  ])
}

fn render_asset_detail_body(
  model: DetailModel,
  detail: AssetDetail,
  discreet: Bool,
) -> Element(DetailMsg) {
  let asset = detail.asset
  let title_str = case asset.symbol {
    Some(sym) if sym != "" -> sym <> " — " <> asset.name
    _ -> asset.name
  }

  let can_declare = common.supports_declared_valuation(asset.kind)
  let primary_position_account = case model.positions {
    Loaded(pos_resp) ->
      case model.account_context {
        Some(ctx_id) ->
          case list.find(pos_resp.items, fn(p) { p.account_id == ctx_id }) {
            Ok(p) -> Some(#(p.account_id, p.account_name))
            Error(Nil) ->
              list.first(pos_resp.items)
              |> option.from_result
              |> option.map(fn(p) { #(p.account_id, p.account_name) })
          }
        None ->
          list.first(pos_resp.items)
          |> option.from_result
          |> option.map(fn(p) { #(p.account_id, p.account_name) })
      }
    _ -> None
  }

  let update_val_button = case can_declare, primary_position_account {
    True, Some(#(acc_id, acc_name)) ->
      controls.button(controls.Primary)
      |> controls.view(
        [
          attribute.type_("button"),
          event.on_click(OpenValuationModal(acc_id, acc_name)),
        ],
        [element.text("Atualizar valor")],
      )
    _, _ -> element.none()
  }

  let success_notice = case model.valuation_success {
    Some(msg_text) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--positive"),
          attribute.role("status"),
        ],
        [element.text(msg_text)],
      )
    None -> element.none()
  }

  let terms_pairs =
    types.json_object_pairs(asset.terms)
    |> list.map(term_display)
  let terms_section = case terms_pairs {
    [] -> element.none()
    pairs ->
      controls.card_as(html.section, "pfip-info-card", [], [
        html.h2([attribute.class("type-section-title")], [
          element.text("Condições do ativo"),
        ]),
        html.dl(
          [attribute.class("pfip-kv-list")],
          list.flat_map(pairs, fn(pair) {
            [
              html.dt([attribute.class("type-meta-bold")], [
                element.text(pair.0),
              ]),
              html.dd([attribute.class("type-ui")], [element.text(pair.1)]),
            ]
          }),
        ),
      ])
  }

  let prompt_text =
    "Revise os dados e lançamentos do ativo "
    <> title_str
    <> " (ativo "
    <> int.to_string(asset.id)
    <> ")."

  html.div([attribute.class("pfip-page-stack")], [
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [element.text(title_str)]),
        html.div([attribute.class("pfip-badge-row")], [
          badge.view(badge.Neutral, common.asset_kind_label(asset.kind)),
          badge.view(badge.Neutral, asset.currency),
          case asset.price_source {
            Some(src) -> badge.view(badge.Info, "Fonte: " <> src)
            None -> badge.view(badge.Neutral, "Valor declarado")
          },
          case asset.reserved {
            True -> badge.reserved()
            False -> element.none()
          },
        ]),
      ]),
      update_val_button,
    ]),
    success_notice,
    render_asset_positions_section(model.positions, discreet),
    terms_section,
    render_asset_prices_section(model.prices, model.price_chart_mode, discreet),
    render_asset_valuations_section(model.valuations, discreet),
    render_asset_entries_section(model.entries, asset.id, discreet),
    controls.card_as(html.section, "pfip-info-card", [], [
      html.h2([attribute.class("type-section-title")], [
        element.text("Atalho para a IA"),
      ]),
      ai_prompt.view_with_preview(
        prompt_text,
        clipboard.state(model.clipboard, Nil),
        Clipboard(clipboard.Copy(Nil, prompt_text)),
      ),
    ]),
  ])
}

fn render_asset_positions_section(
  positions: Remote(PositionListResponse),
  discreet: Bool,
) -> Element(DetailMsg) {
  html.section([attribute.class("pfip-section")], [
    html.h2([attribute.class("type-section-title")], [
      element.text("Posições por conta"),
    ]),
    case positions {
      NotAsked -> element.none()
      Loading -> common.loading_state("posições do ativo")
      Failed(err) ->
        common.error_state(
          "Erro ao carregar posições do ativo",
          err,
          RetryDetail,
        )
      Loaded(pos_resp) ->
        case pos_resp.items {
          [] ->
            common.empty_state(
              "Sem posição aberta",
              "Este ativo não possui quantidade em aberto no momento.",
              None,
            )
          items ->
            html.div([attribute.class("pfip-table-scroll")], [
              html.table([attribute.class("pfip-table")], [
                html.caption([], [
                  element.text("Posições abertas deste ativo por conta"),
                ]),
                html.thead([], [
                  html.tr([], [
                    html.th([attribute.scope("col")], [element.text("Conta")]),
                    html.th(
                      [attribute.scope("col"), attribute.class("pfip-num")],
                      [element.text("Quantidade")],
                    ),
                    html.th(
                      [attribute.scope("col"), attribute.class("pfip-num")],
                      [element.text("Preço médio (BRL)")],
                    ),
                    html.th(
                      [attribute.scope("col"), attribute.class("pfip-num")],
                      [element.text("Custo (BRL)")],
                    ),
                    html.th(
                      [attribute.scope("col"), attribute.class("pfip-num")],
                      [element.text("Valor (BRL)")],
                    ),
                    html.th(
                      [attribute.scope("col"), attribute.class("pfip-num")],
                      [element.text("Ganho")],
                    ),
                    html.th([attribute.scope("col")], [element.text("Situação")]),
                  ]),
                ]),
                html.tbody(
                  [],
                  list.map(items, fn(p) {
                    html.tr([], [
                      html.td([], [
                        html.a(
                          [
                            attribute.href(
                              route.to_href(route.AccountDetail(
                                account_id: p.account_id,
                                tab: route.default_account_tab,
                              )),
                            ),
                            attribute.class("pfip-link"),
                          ],
                          [element.text(p.account_name)],
                        ),
                      ]),
                      html.td([attribute.class("pfip-num")], [
                        common.quantity_view(p.quantity, discreet),
                      ]),
                      html.td([attribute.class("pfip-num")], [
                        common.optional_brl_view(
                          p.avg_price_brl,
                          discreet,
                          "Indisponível",
                        ),
                      ]),
                      html.td([attribute.class("pfip-num")], [
                        common.optional_brl_view(
                          p.total_cost_brl,
                          discreet,
                          "Indisponível",
                        ),
                      ]),
                      html.td([attribute.class("pfip-num")], [
                        common.optional_brl_view(
                          p.value_brl,
                          discreet,
                          "Sem valor",
                        ),
                      ]),
                      html.td([attribute.class("pfip-num")], [
                        case p.unrealized_gain_brl {
                          Some(g) ->
                            common.signed_money_view(g, "BRL", discreet)
                          None -> element.text("—")
                        },
                      ]),
                      html.td([], [common.freshness_badge(p.freshness)]),
                    ])
                  }),
                ),
              ]),
            ])
        }
    },
  ])
}

fn render_asset_prices_section(
  prices: Remote(PriceGetResponse),
  mode: chart.ViewMode,
  discreet: Bool,
) -> Element(DetailMsg) {
  case prices {
    NotAsked -> element.none()
    Loading -> common.loading_state("histórico de cotações")
    Failed(err) ->
      common.error_state("Erro ao carregar cotações", err, RetryDetail)
    Loaded(resp) ->
      case resp.items {
        [] -> element.none()
        items -> {
          let currency = case list.first(items) {
            Ok(first) -> first.currency
            Error(Nil) -> "BRL"
          }
          let points =
            list.map(items, fn(p) {
              chart.LinePoint(
                date: p.date,
                label: format.format_date(p.date),
                value: common.parse_plot_float(p.close),
                formatted_value: format.format_money(p.close, p.currency, False),
                partial_coverage: p.suspect,
              )
            })
          let has_suspect = list.any(items, fn(p) { p.suspect })
          let notice = case has_suspect {
            True -> Some("Há cotação marcada como suspeita neste histórico.")
            False -> None
          }
          let spec =
            chart.Line(chart.LineSeries(
              id: "asset-price-history",
              title: "Histórico de cotações",
              subtitle: "Fechamento registrado por data",
              period_label: "Histórico disponível",
              currency: currency,
              points: points,
              quality_notice: notice,
            ))
          chart.view(spec, mode, discreet, TogglePriceChartMode, [])
        }
      }
  }
}

fn render_asset_valuations_section(
  valuations: Remote(ValuationListResponse),
  discreet: Bool,
) -> Element(DetailMsg) {
  html.section([attribute.class("pfip-section")], [
    html.h2([attribute.class("type-section-title")], [
      element.text("Histórico de valores declarados"),
    ]),
    case valuations {
      NotAsked -> element.none()
      Loading -> common.loading_state("valores declarados")
      Failed(err) ->
        common.error_state(
          "Erro ao carregar valores declarados",
          err,
          RetryDetail,
        )
      Loaded(resp) ->
        case resp.items {
          [] ->
            html.p([attribute.class("type-meta")], [
              element.text("Nenhum valor declarado registrado para este ativo."),
            ])
          items ->
            html.div([attribute.class("pfip-table-scroll")], [
              html.table([attribute.class("pfip-table")], [
                html.caption([], [
                  element.text(
                    "Valores declarados do ativo em ordem cronológica",
                  ),
                ]),
                html.thead([], [
                  html.tr([], [
                    html.th([attribute.scope("col")], [element.text("Data")]),
                    html.th(
                      [attribute.scope("col"), attribute.class("pfip-num")],
                      [element.text("Valor")],
                    ),
                    html.th([attribute.scope("col")], [element.text("Origem")]),
                    html.th([attribute.scope("col")], [element.text("Autor")]),
                    html.th([attribute.scope("col")], [
                      element.text("Observação"),
                    ]),
                  ]),
                ]),
                html.tbody(
                  [],
                  list.map(items, fn(v) {
                    html.tr([], [
                      html.td([], [element.text(format.format_date(v.date))]),
                      html.td([attribute.class("pfip-num")], [
                        common.money_view(v.amount, v.currency, discreet),
                      ]),
                      html.td([], [
                        element.text(common.valuation_source_label(v.source)),
                      ]),
                      html.td([], [element.text(v.created_by)]),
                      html.td([], [common.discreet_note(v.notes, discreet)]),
                    ])
                  }),
                ),
              ]),
            ])
        }
    },
  ])
}

fn render_asset_entries_section(
  entries: Remote(EntryListResponse),
  asset_id: Int,
  discreet: Bool,
) -> Element(DetailMsg) {
  html.section([attribute.class("pfip-section")], [
    html.div([attribute.class("pfip-section-header")], [
      html.h2([attribute.class("type-section-title")], [
        element.text("Lançamentos do ativo"),
      ]),
      html.a(
        [
          attribute.href(
            route.to_href(route.Entries(
              account_id: None,
              asset_id: Some(asset_id),
              entry_type: None,
              include_voided: False,
            )),
          ),
          attribute.class("pfip-link"),
        ],
        [element.text("Abrir em Lançamentos")],
      ),
    ]),
    case entries {
      NotAsked -> element.none()
      Loading -> common.loading_state("lançamentos")
      Failed(err) ->
        common.error_state("Erro ao carregar lançamentos", err, RetryDetail)
      Loaded(resp) ->
        case resp.items {
          [] ->
            html.p([attribute.class("type-meta")], [
              element.text("Nenhum lançamento encontrado para este ativo."),
            ])
          items ->
            html.div([attribute.class("pfip-table-scroll")], [
              html.table([attribute.class("pfip-table")], [
                html.caption([], [
                  element.text("Lançamentos recentes deste ativo"),
                ]),
                html.thead([], [
                  html.tr([], [
                    html.th([attribute.scope("col")], [element.text("Data")]),
                    html.th([attribute.scope("col")], [element.text("Tipo")]),
                    html.th(
                      [attribute.scope("col"), attribute.class("pfip-num")],
                      [element.text("Quantidade")],
                    ),
                    html.th(
                      [attribute.scope("col"), attribute.class("pfip-num")],
                      [element.text("Valor líquido")],
                    ),
                    html.th([attribute.scope("col")], [element.text("Origem")]),
                  ]),
                ]),
                html.tbody(
                  [],
                  list.map(items, fn(e) {
                    html.tr([], [
                      html.td([], [element.text(format.format_date(e.date))]),
                      html.td([], [
                        element.text(common.entry_type_label(e.entry_type)),
                      ]),
                      html.td([attribute.class("pfip-num")], [
                        case e.quantity {
                          Some(q) -> common.quantity_view(q, discreet)
                          None -> element.text("—")
                        },
                      ]),
                      html.td([attribute.class("pfip-num")], [
                        common.money_view(e.net_amount, e.currency, discreet),
                      ]),
                      html.td([], [element.text(e.created_by)]),
                    ])
                  }),
                ),
              ]),
            ])
        }
    },
  ])
}

fn fetch_detail_all(asset_id: Int) -> Effect(DetailMsg) {
  effect.batch([
    client.get_asset(asset_id, GotAsset),
    client.list_positions(
      None,
      Some(asset_id),
      None,
      Some(100),
      GotAssetPositions,
    ),
    client.get_prices(asset_id, Some(100), GotAssetPrices),
    client.list_entries(
      None,
      Some(asset_id),
      None,
      False,
      Some(50),
      GotAssetEntries,
    ),
    client.list_valuations(None, Some(asset_id), False, GotAssetValuations),
  ])
}

/// Asset terms arrive as the JSON the AI recorded. Known keys get their
/// Portuguese label and dates their pt-BR form; anything else shows as stored.
fn term_display(pair: #(String, String)) -> #(String, String) {
  let #(key, value) = pair
  case key {
    "issuer" -> #("Emissor", value)
    "indexer" -> #("Indexador", case value {
      "CDI_PCT" -> "Percentual do CDI"
      "IPCA_PLUS" -> "IPCA +"
      "SELIC" -> "Selic"
      "PREFIXADO" | "PRE" -> "Prefixado"
      other -> other
    })
    "rate" -> #("Taxa contratada", value)
    "maturity_date" -> #("Vencimento", format.format_date(value))
    "category" -> #("Categoria", value)
    "tax_regime" -> #("Regime de tributação", value)
    "plan_type" -> #("Tipo de plano", value)
    "insurer" -> #("Seguradora", value)
    "city" -> #("Cidade", value)
    "state" -> #("Estado", value)
    "model_year" -> #("Ano do modelo", value)
    "daily_liquidity" -> #("Liquidez diária", case value {
      "true" -> "Sim"
      "false" -> "Não"
      other -> other
    })
    _ -> pair
  }
}
