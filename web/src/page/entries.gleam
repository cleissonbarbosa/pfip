//// Entries screen (`/entries` — Lançamentos · Fase 1).
////
//// Per `docs/interface/dashboard.md` and `telas-e-fluxos.md`:
//// - Filters by account, asset, entry type, and include_voided (synced to URL).
//// - Voided entries appear struck through with `Anulado` badge and reason.
//// - Selectable row opens opaque `detail_panel` showing all fields and
////   **Copiar pedido para a IA** ("Corrija o lançamento <id>: …").
//// - STRICTLY NO edit form or edit button in the dashboard.

import api/client
import api/types.{
  type AccountItem, type AccountListResponse, type EntryListResponse,
  type LedgerEntryItem, type PositionItem, type PositionListResponse,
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
import ui/browser
import ui/clipboard
import ui/controls
import ui/detail_panel

pub type Model {
  Model(
    account_id: Option(Int),
    asset_id: Option(Int),
    entry_type: Option(String),
    include_voided: Bool,
    selected_entry_id: Option(Int),
    entries: Remote(EntryListResponse),
    accounts: Remote(AccountListResponse),
    positions: Remote(PositionListResponse),
    reloading: Bool,
    clipboard: clipboard.Model(Int),
    more: controls.ActionState,
  )
}

pub type Msg {
  GotEntries(Result(EntryListResponse, ApiError))
  GotAccounts(Result(AccountListResponse, ApiError))
  GotPositions(Result(PositionListResponse, ApiError))
  SetAccountFilter(String)
  SetAssetFilter(String)
  SetTypeFilter(String)
  ToggleIncludeVoided
  ClearFilters
  SelectEntry(Int)
  FocusEntryRow(Int)
  Clipboard(clipboard.Msg(Int))
  LoadMoreEntries
  GotMoreEntries(route.Route, String, Result(EntryListResponse, ApiError))
  ResetMore(route.Route, Option(String))
  Retry
}

pub fn init(
  account_id: Option(Int),
  asset_id: Option(Int),
  entry_type: Option(String),
  include_voided: Bool,
) -> #(Model, Effect(Msg)) {
  let model =
    Model(
      account_id: account_id,
      asset_id: asset_id,
      entry_type: entry_type,
      include_voided: include_voided,
      selected_entry_id: None,
      entries: Loading,
      accounts: Loading,
      positions: Loading,
      reloading: False,
      clipboard: clipboard.init(),
      more: controls.Idle,
    )
  #(model, fetch_all(account_id, asset_id, entry_type, include_voided))
}

pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(
    Model(..model, reloading: True, more: controls.Idle),
    fetch_all(
      model.account_id,
      model.asset_id,
      model.entry_type,
      model.include_voided,
    ),
  )
}

pub fn current_route(model: Model) -> route.Route {
  route.Entries(
    account_id: model.account_id,
    asset_id: model.asset_id,
    entry_type: model.entry_type,
    include_voided: model.include_voided,
  )
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotEntries(Ok(resp)) -> {
      let next_selected = case model.selected_entry_id {
        Some(id) ->
          case list.any(resp.items, fn(e) { e.id == id }) {
            True -> Some(id)
            False ->
              list.first(resp.items)
              |> option.from_result
              |> option.map(fn(e) { e.id })
          }
        None ->
          list.first(resp.items)
          |> option.from_result
          |> option.map(fn(e) { e.id })
      }
      #(
        Model(
          ..model,
          entries: Loaded(resp),
          selected_entry_id: next_selected,
          reloading: False,
          more: controls.Idle,
        ),
        effect.none(),
      )
    }

    LoadMoreEntries ->
      case model.entries, model.more {
        Loaded(types.EntryListResponse(
          page: types.PageInfo(next_cursor: Some(cursor)),
          ..,
        )),
          state
          if !model.reloading
          && state != controls.Pending
          && state != controls.Success
        -> #(
          Model(..model, more: controls.Pending),
          client.list_entries_page(
            model.account_id,
            model.asset_id,
            model.entry_type,
            model.include_voided,
            Some(page_size),
            Some(cursor),
            fn(result) { GotMoreEntries(current_route(model), cursor, result) },
          ),
        )
        _, _ -> #(model, effect.none())
      }

    // A result belongs only to the filters and cursor that requested it.
    GotMoreEntries(requested, cursor, result) ->
      case model.entries, model.more, current_route(model) == requested {
        Loaded(resp), controls.Pending, True
          if resp.page.next_cursor == Some(cursor)
        ->
          case result {
            Ok(more) -> #(
              Model(
                ..model,
                entries: Loaded(types.EntryListResponse(
                  items: list.append(resp.items, more.items),
                  page: more.page,
                )),
                more: controls.Success,
              ),
              controls.reset_after(ResetMore(requested, more.page.next_cursor)),
            )
            Error(_) -> #(Model(..model, more: controls.Failed), effect.none())
          }
        _, _, _ -> #(model, effect.none())
      }

    ResetMore(requested, cursor) ->
      case model.entries, model.more, current_route(model) == requested {
        Loaded(resp), controls.Success, True
          if resp.page.next_cursor == cursor
        -> #(Model(..model, more: controls.Idle), effect.none())
        _, _, _ -> #(model, effect.none())
      }

    GotEntries(Error(err)) -> #(
      Model(..model, entries: Failed(err), reloading: False),
      effect.none(),
    )

    GotAccounts(Ok(resp)) -> #(
      Model(..model, accounts: Loaded(resp)),
      effect.none(),
    )
    GotAccounts(Error(err)) -> #(
      Model(..model, accounts: Failed(err)),
      effect.none(),
    )

    GotPositions(Ok(resp)) -> #(
      Model(..model, positions: Loaded(resp)),
      effect.none(),
    )
    GotPositions(Error(err)) -> #(
      Model(..model, positions: Failed(err)),
      effect.none(),
    )

    SetAccountFilter(raw) -> {
      let account_id = case int.parse(raw) {
        Ok(id) -> Some(id)
        Error(Nil) -> None
      }
      #(
        Model(..model, account_id: account_id, entries: Loading),
        client.list_entries(
          account_id,
          model.asset_id,
          model.entry_type,
          model.include_voided,
          Some(page_size),
          GotEntries,
        ),
      )
    }

    SetAssetFilter(raw) -> {
      let asset_id = case int.parse(raw) {
        Ok(id) -> Some(id)
        Error(Nil) -> None
      }
      #(
        Model(..model, asset_id: asset_id, entries: Loading),
        client.list_entries(
          model.account_id,
          asset_id,
          model.entry_type,
          model.include_voided,
          Some(page_size),
          GotEntries,
        ),
      )
    }

    SetTypeFilter(raw) -> {
      let entry_type = case string.trim(raw) {
        "" -> None
        t -> Some(t)
      }
      #(
        Model(..model, entry_type: entry_type, entries: Loading),
        client.list_entries(
          model.account_id,
          model.asset_id,
          entry_type,
          model.include_voided,
          Some(page_size),
          GotEntries,
        ),
      )
    }

    ToggleIncludeVoided -> {
      let next_voided = !model.include_voided
      #(
        Model(..model, include_voided: next_voided, entries: Loading),
        client.list_entries(
          model.account_id,
          model.asset_id,
          model.entry_type,
          next_voided,
          Some(page_size),
          GotEntries,
        ),
      )
    }

    ClearFilters -> #(
      Model(
        ..model,
        account_id: None,
        asset_id: None,
        entry_type: None,
        include_voided: False,
        entries: Loading,
      ),
      client.list_entries(None, None, None, False, Some(page_size), GotEntries),
    )

    SelectEntry(id) -> #(
      Model(
        ..model,
        selected_entry_id: Some(id),
        clipboard: clipboard.clear(model.clipboard),
      ),
      effect.none(),
    )

    FocusEntryRow(id) -> #(
      Model(..model, selected_entry_id: Some(id)),
      browser.scroll_and_focus_effect(entry_row_btn_id(id)),
    )

    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(Model(..model, clipboard: next), effect.map(fx, Clipboard))
    }

    Retry -> #(
      Model(..model, entries: Loading, accounts: Loading, positions: Loading),
      fetch_all(
        model.account_id,
        model.asset_id,
        model.entry_type,
        model.include_voided,
      ),
    )
  }
}

pub fn view(model: Model, display: controls.Display) -> Element(Msg) {
  let discreet = display.discreet
  let accounts = case model.accounts {
    Loaded(resp) -> resp.items
    _ -> []
  }
  let positions = case model.positions {
    Loaded(resp) -> resp.items
    _ -> []
  }

  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [
          element.text("Lançamentos"),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "Fonte da verdade do patrimônio. Para registrar ou corrigir lançamentos, utilize o cliente de IA.",
          ),
        ]),
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let filters = render_filters(model, accounts, positions, display)

  let body = case model.entries {
    NotAsked ->
      common.not_asked_state(
        "Lançamentos",
        "Selecione um recorte para listar lançamentos.",
      )
    Loading -> common.loading_state("lançamentos")
    Failed(err) ->
      common.error_state("Não foi possível carregar os lançamentos", err, Retry)
    Loaded(resp) ->
      case resp.items {
        [] ->
          common.empty_state(
            "Nenhum lançamento encontrado",
            "Ajuste os filtros ou peça ao cliente de IA para registrar novos lançamentos.",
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
        items -> {
          let selected = case model.selected_entry_id {
            Some(id) ->
              list.find(items, fn(e) { e.id == id }) |> option.from_result
            None -> None
          }
          let detail_item =
            option.map(selected, fn(entry) {
              build_entry_detail_item(
                entry,
                accounts,
                positions,
                discreet,
                model.clipboard,
              )
            })

          html.div([attribute.class("pfip-master-detail pfip-region")], [
            html.div([attribute.class("pfip-list-with-more")], [
              render_entries_table(
                items,
                accounts,
                positions,
                model.selected_entry_id,
                discreet,
              ),
              render_load_more(model, list.length(items), resp.page),
            ]),
            detail_panel.view(detail_panel.DetailPanelConfig(
              selected: detail_item,
              oldest_data: None,
              empty_heading: "Selecione um lançamento para inspecionar",
              removed_notice: None,
            )),
          ])
        }
      }
  }

  html.div([attribute.class("pfip-page-stack")], [header, filters, body])
}

/// Footer of a paged list: how many entries are on screen and, while the
/// server has more, the button that brings the next page.
fn render_load_more(
  model: Model,
  shown: Int,
  page: types.PageInfo,
) -> Element(Msg) {
  let shown_label = case shown {
    1 -> "1 lançamento na lista"
    n -> int.to_string(n) <> " lançamentos na lista"
  }
  case page.next_cursor {
    None ->
      html.p([attribute.class("type-meta pfip-list-more")], [
        element.text(shown_label),
      ])
    Some(_) ->
      html.div([attribute.class("pfip-list-more")], [
        html.p([attribute.class("type-meta")], [
          element.text(case model.more == controls.Failed {
            True -> shown_label <> ". Não foi possível carregar os seguintes."
            False -> shown_label <> ", do mais antigo para o mais recente."
          }),
        ]),
        controls.button(controls.Secondary)
          |> controls.compact
          |> controls.action(
            model.more,
            "Carregar mais",
            "Carregando…",
            "Lançamentos carregados",
            "Falhou. Tentar de novo",
            LoadMoreEntries,
            model.reloading,
            [],
          ),
      ])
  }
}

fn render_filters(
  model: Model,
  accounts: List(AccountItem),
  positions: List(PositionItem),
  display: controls.Display,
) -> Element(Msg) {
  let type_options = [
    #("", "Todos os tipos"),
    #("buy", "Compra"),
    #("sell", "Venda"),
    #("dividend", "Dividendo"),
    #("jcp", "JCP"),
    #("fund_distribution", "Rendimento de fundo"),
    #("interest", "Juros"),
    #("lending_fee", "Aluguel de ações"),
    #("deposit", "Depósito"),
    #("withdrawal", "Retirada"),
    #("adjustment", "Ajuste"),
    #("opening_position", "Posição inicial"),
  ]

  let unique_assets =
    positions
    |> list.map(fn(p) {
      let label = case p.asset_symbol {
        Some(s) if s != "" -> s <> " — " <> p.asset_name
        _ -> p.asset_name
      }
      #(p.asset_id, label)
    })
    |> list.unique

  let current_account = case model.account_id {
    Some(id) -> int.to_string(id)
    None -> ""
  }
  let current_asset = case model.asset_id {
    Some(id) -> int.to_string(id)
    None -> ""
  }
  let current_type = option.unwrap(model.entry_type, "")

  html.section(
    [
      attribute.class("pfip-filter-bar"),
      attribute.aria_label("Filtros de lançamentos"),
    ],
    [
      html.div([attribute.class("pfip-filter-field")], [
        controls.select(
          display,
          "Conta",
          [
            #("", "Todas as contas"),
            ..list.map(accounts, fn(acc) { #(int.to_string(acc.id), acc.name) })
          ],
          current_account,
          SetAccountFilter,
        ),
      ]),
      html.div([attribute.class("pfip-filter-field")], [
        controls.select(
          display,
          "Ativo",
          [
            #("", "Todos os ativos"),
            ..list.map(unique_assets, fn(pair) {
              #(int.to_string(pair.0), pair.1)
            })
          ],
          current_asset,
          SetAssetFilter,
        ),
      ]),
      html.div([attribute.class("pfip-filter-field")], [
        controls.select(
          display,
          "Tipo",
          type_options,
          current_type,
          SetTypeFilter,
        ),
      ]),
      html.div([attribute.class("pfip-filter-actions")], [
        controls.button(controls.Secondary)
          |> controls.compact
          |> controls.pressed(model.include_voided)
          |> controls.view(
            [
              attribute.type_("button"),
              event.on_click(ToggleIncludeVoided),
            ],
            [element.text("Incluir anulados")],
          ),
        case
          option.is_some(model.account_id)
          || option.is_some(model.asset_id)
          || option.is_some(model.entry_type)
          || model.include_voided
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

fn render_entries_table(
  items: List(LedgerEntryItem),
  accounts: List(AccountItem),
  positions: List(PositionItem),
  selected_id: Option(Int),
  discreet: Bool,
) -> Element(Msg) {
  let rows =
    list.map(items, fn(entry) {
      let is_selected = selected_id == Some(entry.id)
      let is_voided = option.is_some(entry.voided_at)
      let row_class = case is_selected, is_voided {
        True, True -> "pfip-row--selected pfip-row--voided"
        True, False -> "pfip-row--selected"
        False, True -> "pfip-row--voided"
        False, False -> ""
      }

      let acc_name = resolve_account_name(accounts, entry.account_id)
      let asset_label = case entry.asset_id {
        Some(aid) -> resolve_asset_name(positions, aid)
        None -> "—"
      }

      html.tr([attribute.class(row_class)], [
        html.td([], [
          html.button(
            [
              attribute.type_("button"),
              attribute.id(entry_row_btn_id(entry.id)),
              attribute.class("pfip-row-select-btn"),
              case is_selected {
                True -> attribute.aria_current("true")
                False -> attribute.none()
              },
              event.on_click(SelectEntry(entry.id)),
            ],
            [element.text(format.format_date(entry.date))],
          ),
        ]),
        html.td([], [
          element.text(common.entry_type_label(entry.entry_type)),
          case is_voided {
            True ->
              html.div([], [
                badge.voided(),
                case entry.void_reason {
                  Some(r) ->
                    html.span([attribute.class("type-meta")], [
                      element.text(" " <> r),
                    ])
                  None -> element.none()
                },
              ])
            False -> element.none()
          },
        ]),
        html.td([], [element.text(acc_name)]),
        html.td([], [element.text(asset_label)]),
        html.td([attribute.class("pfip-num")], [
          case entry.quantity {
            Some(q) -> common.quantity_view(q, discreet)
            None -> element.text("—")
          },
        ]),
        html.td([attribute.class("pfip-num")], [
          common.money_view(entry.net_amount, entry.currency, discreet),
        ]),
      ])
    })

  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text(
          "Lançamentos registrados — selecione uma linha para inspecionar os campos",
        ),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Data")]),
          html.th([attribute.scope("col")], [element.text("Tipo")]),
          html.th([attribute.scope("col")], [element.text("Conta")]),
          html.th([attribute.scope("col")], [element.text("Ativo")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Quantidade"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Valor líquido"),
          ]),
        ]),
      ]),
      html.tbody([], rows),
    ]),
  ])
}

fn build_entry_detail_item(
  entry: LedgerEntryItem,
  accounts: List(AccountItem),
  positions: List(PositionItem),
  discreet: Bool,
  copy: clipboard.Model(Int),
) -> detail_panel.DetailItem(Msg) {
  let is_voided = option.is_some(entry.voided_at)
  let status = case is_voided {
    True -> badge.voided()
    False ->
      badge.view(badge.Neutral, common.entry_type_label(entry.entry_type))
  }
  let acc_name = resolve_account_name(accounts, entry.account_id)
  let asset_name = case entry.asset_id {
    Some(aid) -> resolve_asset_name(positions, aid)
    None -> "—"
  }

  let effect_summary = case is_voided, entry.void_reason {
    True, Some(reason) -> "Lançamento anulado. Motivo: " <> reason
    True, None -> "Lançamento anulado."
    False, _ ->
      common.entry_type_label(entry.entry_type)
      <> " em "
      <> acc_name
      <> " na data "
      <> format.format_date(entry.date)
      <> "."
  }

  let fields =
    html.dl([attribute.class("pfip-kv-list")], [
      kv_row("Conta", element.text(acc_name)),
      kv_row("Ativo", element.text(asset_name)),
      kv_row("Data", element.text(format.format_date(entry.date))),
      kv_row("Quantidade", case entry.quantity {
        Some(q) -> common.quantity_view(q, discreet)
        None -> element.text("—")
      }),
      kv_row("Preço unitário", case entry.unit_price {
        Some(p) -> common.money_view(p, entry.currency, discreet)
        None -> element.text("—")
      }),
      kv_row("Valor bruto", case entry.gross_amount {
        Some(g) -> common.money_view(g, entry.currency, discreet)
        None -> element.text("—")
      }),
      kv_row("Taxas", case entry.fees {
        Some(f) -> common.money_view(f, entry.currency, discreet)
        None -> element.text("—")
      }),
      kv_row(
        "Valor líquido",
        common.money_view(entry.net_amount, entry.currency, discreet),
      ),
      kv_row("Origem", element.text(entry.source <> " · " <> entry.created_by)),
      case entry.import_batch_id {
        Some(bid) ->
          kv_row(
            "Lote de origem",
            html.a(
              [
                attribute.href(route.to_href(route.ImportBatchDetail(bid))),
                attribute.class("pfip-link"),
              ],
              [element.text("Lote #" <> int.to_string(bid))],
            ),
          )
        None -> element.none()
      },
      case entry.document_id {
        Some(did) ->
          kv_row(
            "Documento de origem",
            html.a(
              [
                attribute.href(
                  "/api/v1/documents/" <> int.to_string(did) <> "/content",
                ),
                attribute.attribute(
                  "download",
                  "documento-" <> int.to_string(did),
                ),
                attribute.class("pfip-link"),
              ],
              [element.text("Baixar documento #" <> int.to_string(did))],
            ),
          )
        None -> element.none()
      },
      kv_row("Observação", case entry.notes, discreet {
        Some(_), True -> common.discreet_mask()
        Some(n), False -> element.text(n)
        None, _ -> element.text("—")
      }),
    ])

  let prompt = "Corrija o lançamento " <> int.to_string(entry.id) <> ": "
  let copied = clipboard.state(copy, entry.id)

  detail_panel.DetailItem(
    key: "entry-" <> int.to_string(entry.id),
    title: "Lançamento #" <> int.to_string(entry.id),
    status: status,
    effect_summary: effect_summary,
    origin: Some(
      "Registrado em "
      <> format.format_datetime(entry.created_at)
      <> " por "
      <> entry.created_by
      <> ".",
    ),
    body: [fields],
    primary_action: case entry.asset_id {
      Some(aid) ->
        Some(
          controls.button(controls.Secondary)
          |> controls.compact
          |> controls.view_link(
            [
              attribute.href(
                route.to_href(route.AssetDetail(
                  asset_id: aid,
                  account_id: Some(entry.account_id),
                  return_to: None,
                )),
              ),
            ],
            [element.text("Abrir ativo")],
          ),
        )
      None -> None
    },
    ai_prompt_action: Some(#(
      prompt,
      copied,
      Clipboard(clipboard.Copy(entry.id, prompt)),
    )),
    on_back_to_row: Some(FocusEntryRow(entry.id)),
  )
}

fn kv_row(label: String, value: Element(Msg)) -> Element(Msg) {
  html.div([attribute.class("pfip-kv-row")], [
    html.dt([attribute.class("type-meta-bold")], [element.text(label)]),
    html.dd([attribute.class("type-ui")], [value]),
  ])
}

fn resolve_account_name(accounts: List(AccountItem), id: Int) -> String {
  case list.find(accounts, fn(a) { a.id == id }) {
    Ok(a) -> a.name
    Error(Nil) -> "Conta #" <> int.to_string(id)
  }
}

fn resolve_asset_name(positions: List(PositionItem), id: Int) -> String {
  case list.find(positions, fn(p) { p.asset_id == id }) {
    Ok(p) ->
      case p.asset_symbol {
        Some(s) if s != "" -> s <> " — " <> p.asset_name
        _ -> p.asset_name
      }
    Error(Nil) -> "Ativo #" <> int.to_string(id)
  }
}

/// Entries per page; `entry_list` accepts up to 200.
const page_size = 100

fn entry_row_btn_id(id: Int) -> String {
  "entry-row-btn-" <> int.to_string(id)
}

fn fetch_all(
  account_id: Option(Int),
  asset_id: Option(Int),
  entry_type: Option(String),
  include_voided: Bool,
) -> Effect(Msg) {
  effect.batch([
    client.list_entries(
      account_id,
      asset_id,
      entry_type,
      include_voided,
      Some(page_size),
      GotEntries,
    ),
    client.list_accounts(GotAccounts),
    client.list_positions(None, None, None, Some(200), GotPositions),
  ])
}
