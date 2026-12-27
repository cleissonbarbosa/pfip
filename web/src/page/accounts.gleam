//// Accounts screen (`/accounts`) and Account Detail screen (`/accounts/{id}`) · Fase 1.
////
//// - `/accounts`: accounts grouped by institution showing API-provided value,
////   tracking_mode, jurisdiction, last_updated_at, and history_complete_since.
//// - `/accounts/{id}`: preserves institution name and tracking_mode, exposes tabs
////   (Posições / Lançamentos / Valores declarados) and **Atualizar saldo** modal
////   (`valuation_record`) for `balance` accounts.
//// - Fase 8: on a connected account (self-custody wallet or Coinbase), the
////   **Conferência na rede** block (`wallet_balance_get`), with **Ler agora**.
//// - Fase 9: on an account linked to a Meu Pluggy item, the same block titled
////   **Conferência com a instituição**, without **Ler agora**: the item is not
////   read on demand, the routine `pluggy_sync` reads it.

import api/client
import api/types.{
  type AccountItem, type AccountListResponse, type DocumentListResponse,
  type EntryListResponse, type ImportBatchListResponse, type ImportBatchRecord,
  type InstitutionItem, type InstitutionListResponse, type NetWorthGroup,
  type NetWorthResponse, type PositionListResponse, type ValuationListResponse,
  type ValuationRecordResponse, type WalletAccountBalance,
  type WalletAssetBalance, type WalletBalanceGetResponse,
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
import ui/clipboard
import ui/controls
import ui/dialog

// ---------------------------------------------------------------------------
// Accounts List (`/accounts`)
// ---------------------------------------------------------------------------

pub type ListModel {
  ListModel(
    accounts: Remote(AccountListResponse),
    institutions: Remote(InstitutionListResponse),
    networth_by_account: Remote(NetWorthResponse),
    reloading: Bool,
  )
}

pub type ListMsg {
  GotAccounts(Result(AccountListResponse, ApiError))
  GotInstitutions(Result(InstitutionListResponse, ApiError))
  GotNetWorth(Result(NetWorthResponse, ApiError))
  RetryList
}

pub fn init_list() -> #(ListModel, Effect(ListMsg)) {
  let model =
    ListModel(
      accounts: Loading,
      institutions: Loading,
      networth_by_account: Loading,
      reloading: False,
    )
  #(model, fetch_list_all())
}

pub fn reload_list(model: ListModel) -> #(ListModel, Effect(ListMsg)) {
  #(ListModel(..model, reloading: True), fetch_list_all())
}

pub fn update_list(
  model: ListModel,
  msg: ListMsg,
) -> #(ListModel, Effect(ListMsg)) {
  case msg {
    GotAccounts(Ok(data)) -> #(
      ListModel(..model, accounts: Loaded(data), reloading: False),
      effect.none(),
    )
    GotAccounts(Error(err)) -> #(
      ListModel(..model, accounts: Failed(err), reloading: False),
      effect.none(),
    )
    GotInstitutions(Ok(data)) -> #(
      ListModel(..model, institutions: Loaded(data)),
      effect.none(),
    )
    GotInstitutions(Error(err)) -> #(
      ListModel(..model, institutions: Failed(err)),
      effect.none(),
    )
    GotNetWorth(Ok(data)) -> #(
      ListModel(..model, networth_by_account: Loaded(data), reloading: False),
      effect.none(),
    )
    GotNetWorth(Error(err)) -> #(
      ListModel(..model, networth_by_account: Failed(err), reloading: False),
      effect.none(),
    )
    RetryList -> #(
      ListModel(
        accounts: Loading,
        institutions: Loading,
        networth_by_account: Loading,
        reloading: False,
      ),
      fetch_list_all(),
    )
  }
}

pub fn view_list(
  model: ListModel,
  display: controls.Display,
) -> Element(ListMsg) {
  let discreet = display.discreet
  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [element.text("Contas")]),
        case model.networth_by_account {
          Loaded(nw) -> common.quality_meta_bar(nw.net_worth.quality)
          _ -> element.none()
        },
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let body = case model.accounts {
    NotAsked ->
      common.not_asked_state("Contas", "Aguardando consulta das contas.")
    Loading -> common.loading_state("contas")
    Failed(err) ->
      common.error_state("Não foi possível carregar as contas", err, RetryList)
    Loaded(acc_resp) ->
      case acc_resp.items {
        [] ->
          common.empty_state(
            "Nenhuma conta cadastrada",
            "Peça ao cliente de IA para cadastrar suas instituições e contas.",
            None,
          )
        items -> {
          let institutions = case model.institutions {
            Loaded(inst) -> inst.items
            _ -> []
          }
          let groups = case model.networth_by_account {
            Loaded(nw) -> nw.groups
            _ -> []
          }
          render_grouped_accounts(items, institutions, groups, discreet)
        }
      }
  }

  html.div([attribute.class("pfip-page-stack pfip-wide-page")], [header, body])
}

fn render_grouped_accounts(
  accounts: List(AccountItem),
  institutions: List(InstitutionItem),
  networth_groups: List(NetWorthGroup),
  discreet: Bool,
) -> Element(ListMsg) {
  let inst_ids =
    accounts
    |> list.map(fn(a) { a.institution_id })
    |> list.unique

  let groups =
    list.map(inst_ids, fn(inst_id) {
      let inst_accounts =
        list.filter(accounts, fn(a) { a.institution_id == inst_id })
      let #(inst_title, inst_meta) = case
        list.find(institutions, fn(i) { i.id == inst_id })
      {
        Ok(inst) -> #(
          inst.name,
          common.institution_kind_label(inst.kind) <> " · " <> inst.country,
        )
        Error(Nil) -> #("Instituição #" <> int.to_string(inst_id), "")
      }

      let rows =
        list.map(inst_accounts, fn(acc) {
          let nw_group =
            list.find(networth_groups, fn(g) { g.id == int.to_string(acc.id) })
            |> option.from_result

          // A closed account is out of the net worth: `networth_get` leaves it
          // out of the per-account breakdown, so its absence there is expected,
          // not a missing balance.
          let closed = acc.status == "closed"

          let value_cell = case closed, nw_group {
            True, _ ->
              html.span(
                [attribute.aria_label("Conta encerrada, fora do patrimônio")],
                [element.text("—")],
              )
            False, Some(g) ->
              common.optional_money_view(g.amount, discreet, "Saldo ausente")
            False, None ->
              html.span([attribute.aria_label("Sem valor")], [element.text("—")])
          }

          let status_cell = case closed, nw_group {
            True, _ -> badge.closed_account()
            False, Some(g) ->
              case g.quality.missing, g.quality.stale, g.amount {
                [_, ..], _, None -> badge.missing_balance()
                [_, ..], _, Some(_) -> badge.missing_value()
                [], [_, ..], _ -> badge.stale_valuation()
                [], [], None -> badge.missing_balance()
                [], [], Some(_) -> badge.up_to_date()
              }
            False, None -> badge.missing_balance()
          }

          let last_upd = case acc.last_updated_at {
            Some(d) -> format.format_date(d)
            None -> "—"
          }

          let complete_since = case acc.history_complete_since {
            Some(d) -> format.format_date(d)
            None ->
              case acc.tracking_mode {
                "ledger" -> "Não confirmada"
                _ -> "—"
              }
          }

          html.tr([], [
            html.td([], [
              html.a(
                [
                  attribute.href(
                    route.to_href(route.AccountDetail(
                      account_id: acc.id,
                      tab: route.default_account_tab,
                    )),
                  ),
                  attribute.class("pfip-link"),
                ],
                [element.text(acc.name)],
              ),
              html.div([attribute.class("type-meta")], [
                element.text(
                  common.account_kind_label(acc.kind) <> " · " <> acc.currency,
                ),
              ]),
              html.div([attribute.class("type-meta pfip-account-compact")], [
                html.div([], [
                  element.text(
                    common.tracking_mode_label(acc.tracking_mode)
                    <> " · "
                    <> common.jurisdiction_label(acc.jurisdiction),
                  ),
                ]),
                case acc.last_updated_at {
                  Some(_) ->
                    html.div([], [element.text("Atualização " <> last_upd)])
                  None -> element.none()
                },
                case acc.tracking_mode {
                  "ledger" ->
                    html.div([], [element.text("Histórico: " <> complete_since)])
                  _ -> element.none()
                },
              ]),
              html.div([attribute.class("pfip-compact-status")], [status_cell]),
            ]),
            html.td([attribute.class("pfip-num")], [value_cell]),
            html.td([], [
              element.text(common.tracking_mode_label(acc.tracking_mode)),
            ]),
            html.td([], [
              element.text(common.jurisdiction_label(acc.jurisdiction)),
            ]),
            html.td([attribute.class("pfip-num")], [element.text(last_upd)]),
            html.td([attribute.class("pfip-num")], [
              element.text(complete_since),
            ]),
            html.td([], [status_cell]),
          ])
        })

      html.tbody([], [
        html.tr([attribute.class("pfip-accounts-group-row")], [
          html.th([attribute.colspan(7), attribute.scope("rowgroup")], [
            html.div([attribute.class("pfip-accounts-group")], [
              html.span([attribute.class("type-ui-bold")], [
                element.text(inst_title),
              ]),
              case inst_meta {
                "" -> element.none()
                meta ->
                  html.span([attribute.class("type-meta")], [element.text(meta)])
              },
            ]),
          ]),
        ]),
        ..rows
      ])
    })

  html.div([attribute.class("pfip-table-scroll pfip-region")], [
    html.table([attribute.class("pfip-table pfip-accounts-list")], [
      html.caption([], [element.text("Contas por instituição")]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Conta")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Valor (BRL)"),
          ]),
          html.th([attribute.scope("col")], [element.text("Modo")]),
          html.th([attribute.scope("col")], [element.text("Jurisdição")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Última atualização"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Histórico completo desde"),
          ]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
        ]),
      ]),
      ..groups
    ]),
  ])
}

fn fetch_list_all() -> Effect(ListMsg) {
  effect.batch([
    client.list_accounts(GotAccounts),
    client.list_institutions(GotInstitutions),
    client.get_networth("account", "total", GotNetWorth),
  ])
}

// ---------------------------------------------------------------------------
// Account Detail (`/accounts/{id}`)
// ---------------------------------------------------------------------------

pub type BalanceModalState {
  BalanceModalState(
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
    account_id: Int,
    tab: String,
    accounts: Remote(AccountListResponse),
    institutions: Remote(InstitutionListResponse),
    positions: Remote(PositionListResponse),
    entries: Remote(EntryListResponse),
    valuations: Remote(ValuationListResponse),
    documents: Remote(DocumentListResponse),
    batches: Remote(ImportBatchListResponse),
    balance_modal: Option(BalanceModalState),
    balance_success: Option(String),
    /// Readings stored by `wallet_sync`, `coinbase_sync` and `pluggy_sync`,
    /// for every connected account: the account is connected when it is
    /// listed here.
    conference: Remote(WalletBalanceGetResponse),
    /// The **Ler agora** reading of this account, never stored. `NotAsked`
    /// shows the stored reading.
    live_reading: Remote(WalletBalanceGetResponse),
    reading_success: Bool,
    /// Assets whose quantities per network are open.
    expanded_assets: List(Int),
    /// The AI request last copied from the block.
    clipboard: clipboard.Model(String),
    /// A live update (SSE) is reloading the screen.
    reloading: Bool,
  )
}

pub type DetailMsg {
  GotDetailAccounts(Result(AccountListResponse, ApiError))
  GotDetailInstitutions(Result(InstitutionListResponse, ApiError))
  GotDetailPositions(Result(PositionListResponse, ApiError))
  GotDetailEntries(Result(EntryListResponse, ApiError))
  GotDetailValuations(Result(ValuationListResponse, ApiError))
  GotDetailDocuments(Result(DocumentListResponse, ApiError))
  GotDetailBatches(Result(ImportBatchListResponse, ApiError))
  SelectTab(String)
  OpenBalanceModal
  CloseBalanceModal
  /// A press outside the dialog: it stays open, with what was typed.
  DialogKeptOpen
  BalanceAmountInput(String)
  BalanceDateInput(String)
  BalanceFxRateInput(String)
  BalanceNoteInput(String)
  SubmitBalance
  GotBalanceRecorded(Result(ValuationRecordResponse, ApiError))
  GotDetailConference(Result(WalletBalanceGetResponse, ApiError))
  ReadNow
  GotLiveReading(Result(WalletBalanceGetResponse, ApiError))
  ResetReading(Int)
  ShowStoredReading
  ToggleConferenceAsset(Int)
  Clipboard(clipboard.Msg(String))
  RetryDetail
}

pub fn init_detail(
  account_id: Int,
  tab: String,
) -> #(DetailModel, Effect(DetailMsg)) {
  let model =
    DetailModel(
      account_id: account_id,
      tab: normalize_tab(tab),
      accounts: Loading,
      institutions: Loading,
      positions: Loading,
      entries: Loading,
      valuations: Loading,
      documents: Loading,
      batches: Loading,
      balance_modal: None,
      balance_success: None,
      conference: Loading,
      live_reading: NotAsked,
      reading_success: False,
      expanded_assets: [],
      clipboard: clipboard.init(),
      reloading: False,
    )
  #(model, fetch_detail_all(account_id))
}

pub fn reload_detail(model: DetailModel) -> #(DetailModel, Effect(DetailMsg)) {
  #(DetailModel(..model, reloading: True), fetch_detail_all(model.account_id))
}

pub fn current_detail_route(model: DetailModel) -> route.Route {
  route.AccountDetail(account_id: model.account_id, tab: model.tab)
}

pub fn update_detail(
  model: DetailModel,
  msg: DetailMsg,
) -> #(DetailModel, Effect(DetailMsg)) {
  case msg {
    GotDetailAccounts(Ok(data)) -> #(
      DetailModel(..model, accounts: Loaded(data), reloading: False),
      effect.none(),
    )
    GotDetailAccounts(Error(err)) -> #(
      DetailModel(..model, accounts: Failed(err), reloading: False),
      effect.none(),
    )
    GotDetailInstitutions(Ok(data)) -> #(
      DetailModel(..model, institutions: Loaded(data)),
      effect.none(),
    )
    GotDetailInstitutions(Error(err)) -> #(
      DetailModel(..model, institutions: Failed(err)),
      effect.none(),
    )
    GotDetailPositions(Ok(data)) -> #(
      DetailModel(..model, positions: Loaded(data)),
      effect.none(),
    )
    GotDetailPositions(Error(err)) -> #(
      DetailModel(..model, positions: Failed(err)),
      effect.none(),
    )
    GotDetailEntries(Ok(data)) -> #(
      DetailModel(..model, entries: Loaded(data)),
      effect.none(),
    )
    GotDetailEntries(Error(err)) -> #(
      DetailModel(..model, entries: Failed(err)),
      effect.none(),
    )
    GotDetailValuations(Ok(data)) -> #(
      DetailModel(..model, valuations: Loaded(data)),
      effect.none(),
    )
    GotDetailValuations(Error(err)) -> #(
      DetailModel(..model, valuations: Failed(err)),
      effect.none(),
    )
    GotDetailDocuments(Ok(data)) -> #(
      DetailModel(..model, documents: Loaded(data)),
      effect.none(),
    )
    GotDetailDocuments(Error(err)) -> #(
      DetailModel(..model, documents: Failed(err)),
      effect.none(),
    )
    GotDetailBatches(Ok(data)) -> #(
      DetailModel(..model, batches: Loaded(data)),
      effect.none(),
    )
    GotDetailBatches(Error(err)) -> #(
      DetailModel(..model, batches: Failed(err)),
      effect.none(),
    )
    SelectTab(tab) -> #(
      DetailModel(..model, tab: normalize_tab(tab)),
      effect.none(),
    )
    OpenBalanceModal -> {
      let default_date = case model.positions {
        Loaded(p) -> p.quality.as_of
        _ -> ""
      }
      #(
        DetailModel(
          ..model,
          balance_success: None,
          balance_modal: Some(BalanceModalState(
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
    CloseBalanceModal ->
      case model.balance_modal {
        Some(BalanceModalState(submitting: True, ..)) -> #(model, effect.none())
        _ -> #(DetailModel(..model, balance_modal: None), effect.none())
      }
    BalanceAmountInput(v) -> #(
      DetailModel(
        ..model,
        balance_modal: option.map(model.balance_modal, fn(m) {
          BalanceModalState(
            ..m,
            amount: v,
            amount_error: None,
            submit_error: None,
          )
        }),
      ),
      effect.none(),
    )
    BalanceDateInput(v) -> #(
      DetailModel(
        ..model,
        balance_modal: option.map(model.balance_modal, fn(m) {
          BalanceModalState(
            ..m,
            as_of: v,
            as_of_error: None,
            submit_error: None,
          )
        }),
      ),
      effect.none(),
    )
    BalanceFxRateInput(v) -> #(
      DetailModel(
        ..model,
        balance_modal: option.map(model.balance_modal, fn(m) {
          BalanceModalState(
            ..m,
            fx_rate: v,
            fx_rate_error: None,
            submit_error: None,
          )
        }),
      ),
      effect.none(),
    )
    BalanceNoteInput(v) -> #(
      DetailModel(
        ..model,
        balance_modal: option.map(model.balance_modal, fn(m) {
          BalanceModalState(..m, note: v, submit_error: None)
        }),
      ),
      effect.none(),
    )
    SubmitBalance ->
      case model.balance_modal, find_account(model) {
        Some(modal), Some(acc) if !modal.submitting ->
          case acc.synthetic_asset_id {
            Some(asset_id) -> {
              let amt_res =
                common.validate_valuation_amount(modal.amount, acc.currency)
              let date_res = common.validate_iso_date(modal.as_of)
              let fx_res =
                common.validate_valuation_fx_rate(modal.fx_rate, acc.currency)
              case amt_res, date_res, fx_res {
                Ok(canonical_amount), Ok(canonical_date), Ok(fx_rate) -> {
                  let notes = case string.trim(modal.note) {
                    "" -> None
                    n -> Some(n)
                  }
                  #(
                    DetailModel(
                      ..model,
                      balance_modal: Some(
                        BalanceModalState(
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
                      acc.id,
                      asset_id,
                      canonical_date,
                      canonical_amount,
                      acc.currency,
                      fx_rate,
                      "statement",
                      notes,
                      GotBalanceRecorded,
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
                      balance_modal: Some(
                        BalanceModalState(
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
            None -> #(
              DetailModel(
                ..model,
                balance_modal: Some(
                  BalanceModalState(
                    ..modal,
                    submit_error: Some(
                      "Esta conta não possui ativo sintético para registro de saldo.",
                    ),
                  ),
                ),
              ),
              effect.none(),
            )
          }
        _, _ -> #(model, effect.none())
      }

    GotBalanceRecorded(Ok(_resp)) -> #(
      DetailModel(
        ..model,
        balance_modal: None,
        balance_success: Some("Saldo atualizado com sucesso."),
      ),
      fetch_detail_all(model.account_id),
    )

    GotBalanceRecorded(Error(err)) -> #(
      DetailModel(
        ..model,
        // Preserve ALL entered form fields on API error
        balance_modal: option.map(model.balance_modal, fn(m) {
          BalanceModalState(
            ..m,
            submitting: False,
            submit_error: Some(err.message),
          )
        }),
      ),
      effect.none(),
    )

    GotDetailConference(Ok(data)) -> #(
      DetailModel(..model, conference: Loaded(data)),
      effect.none(),
    )
    GotDetailConference(Error(err)) -> #(
      DetailModel(..model, conference: Failed(err)),
      effect.none(),
    )

    // One live reading at a time: the button is disabled while it runs. An
    // Open Finance account is never read on demand (Fase 9).
    ReadNow if model.reading_success -> #(model, effect.none())
    ReadNow ->
      case model.live_reading, stored_is_pluggy(model) {
        Loading, _ | _, True -> #(model, effect.none())
        _, False -> #(
          DetailModel(
            ..model,
            live_reading: Loading,
            clipboard: clipboard.clear(model.clipboard),
          ),
          client.get_wallet_balance(
            Some(model.account_id),
            True,
            GotLiveReading,
          ),
        )
      }
    GotLiveReading(_) if model.live_reading != Loading -> #(model, effect.none())
    GotLiveReading(Ok(data)) ->
      case data.refreshed, find_conference(data, model.account_id) {
        True, Some(_) -> #(
          DetailModel(
            ..model,
            live_reading: Loaded(data),
            reading_success: True,
          ),
          controls.reset_after(ResetReading(model.account_id)),
        )
        _, _ ->
          update_detail(
            model,
            GotLiveReading(
              Error(remote.ApiError(
                "missing_reading",
                "A resposta não trouxe uma leitura nova desta conta.",
                0,
              )),
            ),
          )
      }
    ResetReading(id) if id == model.account_id -> #(
      DetailModel(..model, reading_success: False),
      effect.none(),
    )
    ResetReading(_) -> #(model, effect.none())
    GotLiveReading(Error(err)) -> #(
      DetailModel(..model, live_reading: Failed(err)),
      effect.none(),
    )
    ShowStoredReading -> #(
      DetailModel(
        ..model,
        live_reading: NotAsked,
        clipboard: clipboard.clear(model.clipboard),
      ),
      effect.none(),
    )
    ToggleConferenceAsset(asset_id) -> {
      let expanded = case list.contains(model.expanded_assets, asset_id) {
        True -> list.filter(model.expanded_assets, fn(id) { id != asset_id })
        False -> [asset_id, ..model.expanded_assets]
      }
      #(DetailModel(..model, expanded_assets: expanded), effect.none())
    }
    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(DetailModel(..model, clipboard: next), effect.map(fx, Clipboard))
    }

    RetryDetail -> #(
      DetailModel(
        ..model,
        accounts: Loading,
        institutions: Loading,
        positions: Loading,
        entries: Loading,
        valuations: Loading,
        documents: Loading,
        batches: Loading,
        conference: Loading,
      ),
      fetch_detail_all(model.account_id),
    )
  }
}

pub fn view_detail(
  model: DetailModel,
  display: controls.Display,
) -> Element(DetailMsg) {
  let discreet = display.discreet
  let back_link =
    html.a([attribute.href("/accounts"), attribute.class("pfip-link")], [
      element.text("← Voltar para Contas"),
    ])

  let body = case model.accounts {
    NotAsked -> common.not_asked_state("Conta", "Selecione uma conta.")
    Loading -> common.loading_state("detalhes da conta")
    Failed(err) ->
      common.error_state("Não foi possível carregar a conta", err, RetryDetail)
    Loaded(_) ->
      case find_account(model) {
        None ->
          common.empty_state(
            "Conta não encontrada",
            "A conta solicitada não está disponível.",
            None,
          )
        Some(acc) -> render_account_detail_body(model, acc, discreet)
      }
  }

  let modal_node = case model.balance_modal, find_account(model) {
    Some(modal), Some(acc) ->
      dialog.valuation_record_dialog(dialog.ValuationDialogConfig(
        title: "Atualizar saldo",
        target_label: acc.name,
        currency: acc.currency,
        amount: modal.amount,
        amount_error: modal.amount_error,
        as_of: modal.as_of,
        as_of_error: modal.as_of_error,
        fx_rate: modal.fx_rate,
        fx_rate_error: modal.fx_rate_error,
        note: modal.note,
        submit_error: modal.submit_error,
        submitting: modal.submitting,
        submit_label: "Salvar saldo",
        on_amount_input: BalanceAmountInput,
        on_as_of_input: BalanceDateInput,
        on_fx_rate_input: BalanceFxRateInput,
        on_note_input: BalanceNoteInput,
        on_submit: SubmitBalance,
        on_cancel: CloseBalanceModal,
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

fn render_account_detail_body(
  model: DetailModel,
  acc: AccountItem,
  discreet: Bool,
) -> Element(DetailMsg) {
  let inst_name = case model.institutions {
    Loaded(resp) ->
      case list.find(resp.items, fn(i) { i.id == acc.institution_id }) {
        Ok(i) -> i.name
        Error(Nil) -> "Instituição #" <> int.to_string(acc.institution_id)
      }
    _ -> "Instituição #" <> int.to_string(acc.institution_id)
  }

  let is_balance = acc.tracking_mode == "balance"
  let update_balance_btn = case
    is_balance && option.is_some(acc.synthetic_asset_id)
  {
    True ->
      controls.button(controls.Primary)
      |> controls.view(
        [
          attribute.type_("button"),
          event.on_click(OpenBalanceModal),
        ],
        [element.text("Atualizar saldo")],
      )
    False -> element.none()
  }

  let success_notice = case model.balance_success {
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

  let tabs = [
    #("positions", "Posições"),
    #("entries", "Lançamentos"),
    #("valuations", "Valores declarados"),
    #("documents", "Documentos e lotes"),
  ]

  let #(selected, tab_panel) = case model.tab {
    "entries" -> #(
      "entries",
      render_account_entries_tab(model.entries, discreet),
    )
    "valuations" -> #(
      "valuations",
      render_account_valuations_tab(model.valuations, discreet),
    )
    "documents" -> #(
      "documents",
      render_account_documents_tab(model.documents, model.batches),
    )
    _ -> #("positions", render_account_positions_tab(model.positions, discreet))
  }

  html.div([attribute.class("pfip-page-stack")], [
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.span([attribute.class("type-meta-bold")], [
          element.text(inst_name),
        ]),
        html.h1([attribute.class("type-page-title")], [element.text(acc.name)]),
        html.div([attribute.class("pfip-badge-row")], [
          badge.view(badge.Info, common.tracking_mode_label(acc.tracking_mode)),
          badge.view(badge.Neutral, common.account_kind_label(acc.kind)),
          badge.view(badge.Neutral, common.jurisdiction_label(acc.jurisdiction)),
          badge.view(badge.Neutral, acc.currency),
          case acc.history_complete_since {
            Some(iso) ->
              html.span([attribute.class("type-meta")], [
                element.text(
                  "Histórico completo desde " <> format.format_date(iso),
                ),
              ])
            None ->
              case acc.tracking_mode {
                "ledger" -> badge.incomplete_history()
                _ -> element.none()
              }
          },
        ]),
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
      update_balance_btn,
    ]),
    success_notice,
    render_conference_block(model, acc, discreet),
    controls.tab_panels("Seções da conta", tabs, selected, SelectTab, [
      tab_panel,
    ]),
  ])
}

// ---------------------------------------------------------------------------
// Conferência na rede (Fase 8)
// ---------------------------------------------------------------------------

/// Only these kinds can carry a connection: `external_refs.wallet` on a
/// `crypto_wallet`, `external_refs.coinbase` on a `crypto_exchange`.
fn may_be_connected(acc: AccountItem) -> Bool {
  acc.kind == "crypto_wallet" || acc.kind == "crypto_exchange"
}

fn find_conference(
  resp: WalletBalanceGetResponse,
  account_id: Int,
) -> Option(WalletAccountBalance) {
  list.find(resp.accounts, fn(a) { a.account_id == account_id })
  |> option.from_result
}

/// The block shows on a connected account: one that `wallet_balance_get`
/// lists. Without a connection it does not appear (`dashboard.md`).
fn render_conference_block(
  model: DetailModel,
  acc: AccountItem,
  discreet: Bool,
) -> Element(DetailMsg) {
  case model.conference {
    Loaded(resp) ->
      case find_conference(resp, model.account_id) {
        Some(stored) -> render_conference_section(model, stored, discreet)
        None -> element.none()
      }
    Failed(err) ->
      case may_be_connected(acc) {
        True ->
          conference_section_shell("Conferência na rede", [
            common.error_state(
              "Não foi possível carregar a conferência na rede",
              err,
              RetryDetail,
            ),
          ])
        False -> element.none()
      }
    NotAsked | Loading -> element.none()
  }
}

fn conference_section_shell(
  title: String,
  children: List(Element(DetailMsg)),
) -> Element(DetailMsg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region"),
      attribute.aria_labelledby("account-conference-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("account-conference-title"),
            attribute.class("type-section-title"),
          ],
          [element.text(title)],
        ),
      ]),
      ..children
    ],
  )
}

/// Whether the stored reading of this account comes from `pluggy_sync`.
fn stored_is_pluggy(model: DetailModel) -> Bool {
  case model.conference {
    Loaded(resp) ->
      case find_conference(resp, model.account_id) {
        Some(view) -> is_pluggy(view)
        None -> False
      }
    _ -> False
  }
}

fn is_coinbase(view: WalletAccountBalance) -> Bool {
  view.source == "coinbase_sync"
}

/// An account linked to a Meu Pluggy item (Fase 9): the institution plays the
/// part of the network, and nothing is read on demand.
fn is_pluggy(view: WalletAccountBalance) -> Bool {
  view.source == common.pluggy_reading_source
}

fn conference_title(view: WalletAccountBalance) -> String {
  case is_pluggy(view) {
    True -> "Conferência com a instituição"
    False -> "Conferência na rede"
  }
}

fn render_conference_section(
  model: DetailModel,
  stored: WalletAccountBalance,
  discreet: Bool,
) -> Element(DetailMsg) {
  // A live reading replaces the stored one until the person goes back to it.
  // The Open Finance has no live reading.
  let live = case is_pluggy(stored), model.live_reading {
    False, Loaded(resp) -> find_conference(resp, model.account_id)
    _, _ -> None
  }
  let shown = option.unwrap(live, stored)
  let is_live = option.is_some(live)
  let reading = case model.live_reading {
    Loading -> controls.Pending
    Failed(_) -> controls.Failed
    _ if model.reading_success -> controls.Success
    _ -> controls.Idle
  }

  let intro = case is_coinbase(stored), is_pluggy(stored) {
    True, _ ->
      "Saldo de cada moeda lido na Coinbase, comparado com a posição pelos lançamentos até a data da leitura."
    _, True ->
      "Quantidade de cada investimento que a instituição mostra pelo Open Finance, comparada com a posição pelos lançamentos na data da última atualização do Meu Pluggy."
    _, _ ->
      "Saldo lido em cada rede, somado por ativo, comparado com a posição pelos lançamentos até a data da leitura."
  }
  let read_now_note = case is_coinbase(stored) {
    True -> "Consulta a Coinbase com a chave só de leitura."
    False -> "Consulta o provedor com o endereço da carteira."
  }

  let read_now = case is_pluggy(stored) {
    True -> routine_only_note(stored)
    False -> read_now_button(reading, read_now_note)
  }

  let live_notice = case is_pluggy(stored), model.live_reading, is_live {
    True, _, _ -> element.none()
    False, Failed(err), _ ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--critical"),
          attribute.role("alert"),
        ],
        [
          html.div([], [
            html.p([attribute.class("type-ui-bold")], [
              element.text("Não foi possível ler agora."),
            ]),
            html.p([attribute.class("type-meta")], [element.text(err.message)]),
            html.p([attribute.class("type-meta")], [
              element.text("A leitura gravada continua abaixo."),
            ]),
          ]),
          show_stored_button("Fechar"),
        ],
      )
    False, _, True ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--info"),
          attribute.role("status"),
        ],
        [
          html.div([], [
            html.p([attribute.class("type-ui-bold")], [
              element.text("Leitura feita agora, sem gravar."),
            ]),
            html.p([attribute.class("type-meta")], [
              element.text(
                "A próxima execução da rotina "
                <> shown.source
                <> " grava a leitura e atualiza os alertas.",
              ),
            ]),
          ]),
          show_stored_button("Ver a leitura gravada"),
        ],
      )
    False, _, False -> element.none()
  }

  let batches = case is_coinbase(stored) || is_pluggy(stored) {
    True -> render_routine_batches(model.batches, stored.source)
    False -> element.none()
  }

  conference_section_shell(conference_title(stored), [
    html.p([attribute.class("type-meta")], [element.text(intro)]),
    read_now,
    live_notice,
    render_conference_reading(model, shown, is_live, discreet),
    batches,
  ])
}

/// The Open Finance item is not read on demand (`fase-9-open-finance.md`,
/// 3.5): instead of **Ler agora**, where a new reading comes from.
fn routine_only_note(view: WalletAccountBalance) -> Element(DetailMsg) {
  html.div([attribute.class("pfip-filter-actions")], [
    html.span([attribute.class("type-meta")], [
      element.text(
        "O item do Meu Pluggy não se lê sob demanda. A leitura vem da rotina Sincronização do Open Finance ("
        <> view.source
        <> "), uma vez por dia; para uma leitura nova, rode a rotina em Sistema, com Executar agora.",
      ),
    ]),
    controls.button(controls.Secondary)
      |> controls.compact
      |> controls.view_link(
        [
          attribute.href(route.to_href(route.System)),
        ],
        [element.text("Abrir Sistema")],
      ),
  ])
}

fn read_now_button(
  reading: controls.ActionState,
  read_now_note: String,
) -> Element(DetailMsg) {
  html.div([attribute.class("pfip-filter-actions")], [
    controls.button(controls.Secondary)
      |> controls.compact
      |> controls.action(
        reading,
        "Ler agora",
        "Lendo…",
        "Leitura concluída",
        "Falhou. Tentar de novo",
        ReadNow,
        False,
        [attribute.aria_describedby("account-conference-read-now-note")],
      ),
    html.span(
      [
        attribute.id("account-conference-read-now-note"),
        attribute.class("type-meta"),
      ],
      [element.text(read_now_note)],
    ),
  ])
}

fn show_stored_button(label: String) -> Element(DetailMsg) {
  controls.button(controls.Secondary)
  |> controls.compact
  |> controls.view(
    [
      attribute.type_("button"),
      event.on_click(ShowStoredReading),
    ],
    [element.text(label)],
  )
}

fn render_conference_reading(
  model: DetailModel,
  view: WalletAccountBalance,
  is_live: Bool,
  discreet: Bool,
) -> Element(DetailMsg) {
  let read_now_hint = case is_pluggy(view) {
    True -> ""
    False -> " Ler agora mostra os saldos sem gravar."
  }
  case view.read_at {
    None ->
      common.empty_state(
        "Nenhuma leitura gravada",
        "A rotina "
          <> view.source
          <> " grava a primeira leitura na próxima execução. Para gravar agora, rode a rotina em Sistema, com Executar agora."
          <> read_now_hint,
        Some(
          controls.button(controls.Secondary)
          |> controls.compact
          |> controls.view_link(
            [
              attribute.href(route.to_href(route.System)),
            ],
            [element.text("Abrir Sistema")],
          ),
        ),
      )
    Some(read_at) -> {
      let when = format.format_datetime(read_at)
      let source_line = case is_live, is_pluggy(view) {
        True, _ -> "Leitura feita agora, em " <> when <> "."
        False, True ->
          "Leitura gravada pela rotina "
          <> view.source
          <> ", com os dados que o Meu Pluggy atualizou em "
          <> when
          <> "."
        False, False ->
          "Leitura gravada pela rotina " <> view.source <> " em " <> when <> "."
      }
      let no_assets = case is_pluggy(view) {
        True ->
          "Nenhum ativo acompanhado com quantidade na instituição ou posição no registro na data da leitura."
        False ->
          "Nenhum ativo acompanhado com saldo na rede ou posição no registro na data da leitura."
      }
      html.div([attribute.class("pfip-section")], [
        html.p([attribute.class("type-meta")], [element.text(source_line)]),
        case view.assets {
          [] ->
            html.p([attribute.class("type-meta")], [element.text(no_assets)])
          assets -> render_conference_table(model, view, assets, when, discreet)
        },
        render_unreadable(view),
        render_mismatch_prompts(model, view),
      ])
    }
  }
}

fn asset_label(asset: WalletAssetBalance) -> String {
  case asset.symbol {
    Some(s) if s != "" -> s
    _ -> asset.name
  }
}

fn optional_quantity(value: Option(String), discreet: Bool) -> Element(msg) {
  case value {
    Some(q) -> common.quantity_view(q, discreet)
    None ->
      html.span([attribute.aria_label("Sem conclusão")], [element.text("—")])
  }
}

fn render_conference_table(
  model: DetailModel,
  view: WalletAccountBalance,
  assets: List(WalletAssetBalance),
  when: String,
  discreet: Bool,
) -> Element(DetailMsg) {
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text("Conferência por ativo na leitura de " <> when),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Ativo")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text(case is_pluggy(view) {
              True -> "Na instituição"
              False -> "Na rede"
            }),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("No registro"),
          ]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text(case is_pluggy(view) {
              True -> "Diferença (instituição − registro)"
              False -> "Diferença (rede − registro)"
            }),
          ]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
        ]),
      ]),
      html.tbody(
        [],
        list.flat_map(assets, fn(asset) {
          conference_rows(model, view, asset, discreet)
        }),
      ),
    ]),
  ])
}

fn conference_rows(
  model: DetailModel,
  view: WalletAccountBalance,
  asset: WalletAssetBalance,
  discreet: Bool,
) -> List(Element(DetailMsg)) {
  let expanded = list.contains(model.expanded_assets, asset.asset_id)
  let detail_id = "conference-networks-" <> int.to_string(asset.asset_id)
  let main_row =
    html.tr([], [
      html.th([attribute.scope("row")], [
        html.button(
          [
            attribute.type_("button"),
            attribute.class("pfip-row-select-btn"),
            attribute.aria_expanded(expanded),
            attribute.aria_controls(detail_id),
            event.on_click(ToggleConferenceAsset(asset.asset_id)),
          ],
          [
            html.span([attribute.aria_hidden(True)], [
              element.text(case expanded {
                True -> "− "
                False -> "+ "
              }),
            ]),
            element.text(asset_label(asset)),
          ],
        ),
        html.div([attribute.class("type-meta")], [element.text(asset.name)]),
      ]),
      html.td([attribute.class("pfip-num")], [
        optional_quantity(asset.chain_quantity, discreet),
      ]),
      html.td([attribute.class("pfip-num")], [
        common.quantity_view(asset.ledger_quantity, discreet),
      ]),
      html.td([attribute.class("pfip-num")], [
        optional_quantity(asset.difference, discreet),
      ]),
      html.td([], [common.reading_status_badge(view.source, asset.status)]),
    ])
  case expanded {
    False -> [main_row]
    True -> [main_row, network_row(view, asset, detail_id, discreet)]
  }
}

fn block_ref_label(network: String, block_ref: String) -> String {
  case network {
    "solana" -> "slot " <> block_ref
    _ -> "bloco " <> block_ref
  }
}

/// The quantities per network of one asset, and the networks not read.
fn network_row(
  view: WalletAccountBalance,
  asset: WalletAssetBalance,
  detail_id: String,
  discreet: Bool,
) -> Element(DetailMsg) {
  let read =
    list.map(asset.networks, fn(n) {
      html.li([], [
        html.span([attribute.class("type-ui-bold")], [
          element.text(common.network_label(n.network)),
        ]),
        html.span([attribute.class("pfip-num")], [
          common.quantity_view(n.quantity, discreet),
        ]),
        case n.block_ref {
          Some(ref) ->
            html.span([attribute.class("type-meta")], [
              element.text(block_ref_label(n.network, ref)),
            ])
          None -> element.none()
        },
      ])
    })
  let not_read =
    list.map(asset.unreadable_networks, fn(network) {
      html.li([], [
        html.span([attribute.class("type-ui-bold")], [
          element.text(common.network_label(network)),
        ]),
        common.wallet_status_badge("unreadable"),
        html.span([attribute.class("type-meta")], [
          element.text(unreadable_reason(view, asset.asset_id, network)),
        ]),
      ])
    })
  html.tr([attribute.id(detail_id)], [
    html.td([attribute.colspan(5)], [
      case list.append(read, not_read) {
        [] ->
          html.p([attribute.class("type-meta")], [
            element.text(case is_pluggy(view) {
              True -> "Nenhuma quantidade lida na instituição."
              False -> "Nenhuma quantidade lida por rede."
            }),
          ])
        items ->
          html.ul(
            [
              attribute.class("pfip-plain-list"),
              attribute.aria_label(
                case is_pluggy(view) {
                  True -> "Quantidade na instituição de "
                  False -> "Quantidades por rede de "
                }
                <> asset.name,
              ),
            ],
            items,
          )
      },
    ]),
  ])
}

/// The platform's reason for a network not read, or the code in Portuguese.
fn unreadable_reason(
  view: WalletAccountBalance,
  asset_id: Int,
  network: String,
) -> String {
  case
    list.find(view.unreadable, fn(u) {
      u.asset_id == asset_id && u.network == network
    })
  {
    Ok(u) -> unreadable_message(u.message, u.reason)
    Error(Nil) -> "Sem leitura nesta rede."
  }
}

fn unreadable_message(message: String, reason: String) -> String {
  case string.trim(message) {
    "" -> common.chain_read_failure_label(reason)
    text -> text
  }
}

fn render_unreadable(view: WalletAccountBalance) -> Element(DetailMsg) {
  case view.unreadable {
    [] -> element.none()
    items ->
      html.div([attribute.class("pfip-subsection")], [
        html.h3([attribute.class("type-subsection-title")], [
          element.text(case is_pluggy(view) {
            True -> "Sem leitura da instituição"
            False -> "Redes sem leitura"
          }),
        ]),
        html.ul(
          [attribute.class("pfip-plain-list")],
          list.map(items, fn(u) {
            let what = case u.symbol {
              Some(s) if s != "" ->
                s <> " na " <> common.network_label(u.network)
              _ -> common.network_label(u.network)
            }
            html.li([], [
              common.wallet_status_badge("unreadable"),
              html.span([attribute.class("type-ui-bold")], [element.text(what)]),
              html.span([attribute.class("type-meta")], [
                element.text(unreadable_message(u.message, u.reason)),
              ]),
            ])
          }),
        ),
      ])
  }
}

/// The AI request for each asset that differs (`mismatch`), with the names the
/// platform sent: "Explique a diferença de ETH na Carteira própria".
pub fn mismatch_prompt(
  account_name: String,
  asset: WalletAssetBalance,
) -> String {
  "Explique a diferença de " <> asset_label(asset) <> " na " <> account_name
}

fn render_mismatch_prompts(
  model: DetailModel,
  view: WalletAccountBalance,
) -> Element(DetailMsg) {
  case list.filter(view.assets, fn(a) { a.status == "mismatch" }) {
    [] -> element.none()
    differing ->
      html.div([attribute.class("pfip-subsection")], [
        html.h3([attribute.class("type-subsection-title")], [
          element.text("Pedir à IA"),
        ]),
        ..list.map(differing, fn(asset) {
          let prompt = mismatch_prompt(view.account_name, asset)
          ai_prompt.view_with_preview(
            prompt,
            clipboard.state(model.clipboard, prompt),
            Clipboard(clipboard.Copy(prompt, prompt)),
          )
        })
      ])
  }
}

/// The account's batches written by the connection's routine
/// (`created_by = system:<routine>`). `import_batch_list` filters by account;
/// the routine is read from each batch's author.
fn render_routine_batches(
  batches: Remote(ImportBatchListResponse),
  routine: String,
) -> Element(DetailMsg) {
  let title =
    html.h3([attribute.class("type-subsection-title")], [
      element.text("Lotes criados pela rotina " <> routine),
    ])
  let body = case batches {
    NotAsked -> element.none()
    Loading -> common.loading_state("lotes da rotina")
    Failed(err) ->
      common.error_state("Erro ao carregar os lotes da conta", err, RetryDetail)
    Loaded(resp) ->
      case
        list.filter(resp.items, fn(b) {
          common.routine_author(b.created_by) == Some(routine)
        })
      {
        [] ->
          html.p([attribute.class("type-meta")], [
            element.text(
              "Nenhum lote criado pela rotina " <> routine <> " nesta conta.",
            ),
          ])
        items -> routine_batches_table(items)
      }
  }
  html.div([attribute.class("pfip-subsection")], [title, body])
}

fn routine_batches_table(items: List(ImportBatchRecord)) -> Element(DetailMsg) {
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Lote"),
          ]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Período"),
          ]),
          html.th([attribute.scope("col")], [element.text("Criado em")]),
          html.th([attribute.scope("col")], [element.text("Ação")]),
        ]),
      ]),
      html.tbody(
        [],
        list.map(items, fn(b) {
          html.tr([], [
            html.td([attribute.class("pfip-num")], [
              element.text("#" <> int.to_string(b.id)),
            ]),
            html.td([], [common.batch_status_badge(b.status)]),
            html.td([attribute.class("pfip-num")], [
              element.text(common.period_range_label(
                b.period_start,
                b.period_end,
              )),
            ]),
            html.td([], [element.text(format.format_datetime(b.created_at))]),
            html.td([], [
              html.a(
                [
                  attribute.href(route.to_href(route.ImportBatchDetail(b.id))),
                  attribute.class("pfip-link"),
                ],
                [
                  element.text(case b.status {
                    "draft" | "validated" -> "Conferir lote"
                    _ -> "Ver lote"
                  }),
                ],
              ),
            ]),
          ])
        }),
      ),
    ]),
  ])
}

fn render_account_positions_tab(
  positions: Remote(PositionListResponse),
  discreet: Bool,
) -> Element(DetailMsg) {
  case positions {
    NotAsked -> element.none()
    Loading -> common.loading_state("posições da conta")
    Failed(err) ->
      common.error_state("Erro ao carregar posições da conta", err, RetryDetail)
    Loaded(resp) ->
      case resp.items {
        [] ->
          common.empty_state(
            "Nenhuma posição nesta conta",
            "Ainda não há posições ou saldos avaliados nesta conta.",
            None,
          )
        items ->
          html.div([attribute.class("pfip-table-scroll")], [
            html.table([attribute.class("pfip-table")], [
              html.caption([], [element.text("Posições da conta")]),
              html.thead([], [
                html.tr([], [
                  html.th([attribute.scope("col")], [element.text("Ativo")]),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [element.text("Quantidade")],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [element.text("Valor (BRL)")],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [element.text("Data")],
                  ),
                  html.th([attribute.scope("col")], [element.text("Situação")]),
                ]),
              ]),
              html.tbody(
                [],
                list.map(items, fn(p) {
                  let label = case p.asset_symbol {
                    Some(s) if s != "" -> s <> " — " <> p.asset_name
                    _ -> p.asset_name
                  }
                  html.tr([], [
                    html.td([], [
                      html.a(
                        [
                          attribute.href(
                            route.to_href(route.AssetDetail(
                              asset_id: p.asset_id,
                              account_id: Some(p.account_id),
                              return_to: None,
                            )),
                          ),
                          attribute.class("pfip-link"),
                        ],
                        [element.text(label)],
                      ),
                    ]),
                    html.td([attribute.class("pfip-num")], [
                      common.quantity_view(p.quantity, discreet),
                    ]),
                    html.td([attribute.class("pfip-num")], [
                      common.optional_brl_view(
                        p.value_brl,
                        discreet,
                        "Sem valor",
                      ),
                    ]),
                    html.td([attribute.class("pfip-num")], [
                      element.text(case p.data_date {
                        Some(d) -> format.format_date(d)
                        None -> "—"
                      }),
                    ]),
                    html.td([], [common.freshness_badge(p.freshness)]),
                  ])
                }),
              ),
            ]),
          ])
      }
  }
}

fn render_account_entries_tab(
  entries: Remote(EntryListResponse),
  discreet: Bool,
) -> Element(DetailMsg) {
  case entries {
    NotAsked -> element.none()
    Loading -> common.loading_state("lançamentos da conta")
    Failed(err) ->
      common.error_state("Erro ao carregar lançamentos", err, RetryDetail)
    Loaded(resp) ->
      case resp.items {
        [] ->
          common.empty_state(
            "Nenhum lançamento nesta conta",
            "Contas acompanhadas por saldo periódico normalmente utilizam valores declarados.",
            None,
          )
        items ->
          html.div([attribute.class("pfip-table-scroll")], [
            html.table([attribute.class("pfip-table")], [
              html.caption([], [element.text("Lançamentos desta conta")]),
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
                  html.th([attribute.scope("col")], [element.text("Situação")]),
                ]),
              ]),
              html.tbody(
                [],
                list.map(items, fn(e) {
                  let is_voided = option.is_some(e.voided_at)
                  html.tr(
                    [
                      attribute.class(case is_voided {
                        True -> "pfip-row--voided"
                        False -> ""
                      }),
                    ],
                    [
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
                      html.td([], [
                        case is_voided {
                          True -> badge.voided()
                          False -> badge.view(badge.Neutral, "Ativo")
                        },
                      ]),
                    ],
                  )
                }),
              ),
            ]),
          ])
      }
  }
}

fn render_account_valuations_tab(
  valuations: Remote(ValuationListResponse),
  discreet: Bool,
) -> Element(DetailMsg) {
  case valuations {
    NotAsked -> element.none()
    Loading -> common.loading_state("valores declarados da conta")
    Failed(err) ->
      common.error_state(
        "Erro ao carregar valores declarados",
        err,
        RetryDetail,
      )
    Loaded(resp) ->
      case resp.items {
        [] ->
          common.empty_state(
            "Nenhum valor declarado registrado",
            "Use o botão Atualizar saldo para registrar o saldo desta conta.",
            None,
          )
        items ->
          html.div([attribute.class("pfip-table-scroll")], [
            html.table([attribute.class("pfip-table")], [
              html.caption([], [element.text("Histórico de valores declarados")]),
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
                  let is_voided = option.is_some(v.voided_at)
                  html.tr(
                    [
                      attribute.class(case is_voided {
                        True -> "pfip-row--voided"
                        False -> ""
                      }),
                    ],
                    [
                      html.td([], [element.text(format.format_date(v.date))]),
                      html.td([attribute.class("pfip-num")], [
                        common.money_view(v.amount, v.currency, discreet),
                      ]),
                      html.td([], [
                        element.text(common.valuation_source_label(v.source)),
                      ]),
                      html.td([], [element.text(v.created_by)]),
                      html.td([], [common.discreet_note(v.notes, discreet)]),
                    ],
                  )
                }),
              ),
            ]),
          ])
      }
  }
}

fn render_account_documents_tab(
  documents: Remote(DocumentListResponse),
  batches: Remote(ImportBatchListResponse),
) -> Element(DetailMsg) {
  let docs_section = case documents {
    NotAsked -> common.not_asked_state("Documentos", "Aguardando documentos.")
    Loading -> common.loading_state("documentos da conta")
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar os documentos da conta",
        err,
        RetryDetail,
      )
    Loaded(resp) ->
      case resp.items {
        [] ->
          common.empty_state(
            "Nenhum documento associado a esta conta",
            "Envie extratos na tela de Importações para guardar os originais aqui.",
            Some(
              controls.button(controls.Secondary)
              |> controls.compact
              |> controls.view_link(
                [
                  attribute.href(route.to_href(route.Imports(None))),
                ],
                [element.text("Abrir Importações")],
              ),
            ),
          )
        items ->
          html.div([attribute.class("pfip-table-scroll")], [
            html.table([attribute.class("pfip-table")], [
              html.thead([], [
                html.tr([], [
                  html.th([attribute.scope("col")], [element.text("Arquivo")]),
                  html.th([attribute.scope("col")], [element.text("Tipo")]),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [element.text("Período")],
                  ),
                  html.th([attribute.scope("col")], [element.text("Ação")]),
                ]),
              ]),
              html.tbody(
                [],
                list.map(items, fn(doc) {
                  html.tr([], [
                    html.td([], [element.text(doc.filename)]),
                    html.td([], [
                      element.text(common.document_kind_label(doc.kind)),
                    ]),
                    html.td([attribute.class("pfip-num")], [
                      element.text(common.period_range_label(
                        doc.period_start,
                        doc.period_end,
                      )),
                    ]),
                    html.td([], [
                      html.a(
                        [
                          attribute.href(
                            "/api/v1/documents/"
                            <> int.to_string(doc.id)
                            <> "/content",
                          ),
                          attribute.attribute("download", doc.filename),
                          attribute.class("pfip-link"),
                        ],
                        [element.text("Baixar original")],
                      ),
                    ]),
                  ])
                }),
              ),
            ]),
          ])
      }
  }

  let batches_section = case batches {
    Loaded(resp) if resp.items != [] ->
      html.div([attribute.class("pfip-section")], [
        html.h3([attribute.class("type-subsection-title")], [
          element.text("Lotes desta conta"),
        ]),
        html.div([attribute.class("pfip-table-scroll")], [
          html.table([attribute.class("pfip-table")], [
            html.thead([], [
              html.tr([], [
                html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                  element.text("Lote"),
                ]),
                html.th([attribute.scope("col")], [element.text("Situação")]),
                html.th([attribute.scope("col")], [element.text("Origem")]),
                html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                  element.text("Período"),
                ]),
                html.th([attribute.scope("col")], [element.text("Ação")]),
              ]),
            ]),
            html.tbody(
              [],
              list.map(resp.items, fn(b) {
                html.tr([], [
                  html.td([attribute.class("pfip-num")], [
                    element.text("#" <> int.to_string(b.id)),
                  ]),
                  html.td([], [common.batch_status_badge(b.status)]),
                  html.td([], [
                    element.text(case common.routine_author(b.created_by) {
                      Some(routine) -> common.created_by_routine_label(routine)
                      None -> b.created_by
                    }),
                  ]),
                  html.td([attribute.class("pfip-num")], [
                    element.text(common.period_range_label(
                      b.period_start,
                      b.period_end,
                    )),
                  ]),
                  html.td([], [
                    html.a(
                      [
                        attribute.href(
                          route.to_href(route.ImportBatchDetail(b.id)),
                        ),
                        attribute.class("pfip-link"),
                      ],
                      [element.text("Abrir lote")],
                    ),
                  ]),
                ])
              }),
            ),
          ]),
        ]),
      ])
    _ -> element.none()
  }

  html.div([attribute.class("pfip-section")], [docs_section, batches_section])
}

fn find_account(model: DetailModel) -> Option(AccountItem) {
  case model.accounts {
    Loaded(resp) ->
      list.find(resp.items, fn(a) { a.id == model.account_id })
      |> option.from_result
    _ -> None
  }
}

fn normalize_tab(tab: String) -> String {
  case tab {
    "entries" | "valuations" | "documents" -> tab
    _ -> "positions"
  }
}

fn fetch_detail_all(account_id: Int) -> Effect(DetailMsg) {
  effect.batch([
    client.list_accounts(GotDetailAccounts),
    client.list_institutions(GotDetailInstitutions),
    client.list_positions(
      Some(account_id),
      None,
      None,
      Some(100),
      GotDetailPositions,
    ),
    client.list_entries(
      Some(account_id),
      None,
      None,
      True,
      Some(100),
      GotDetailEntries,
    ),
    client.list_valuations(Some(account_id), None, True, GotDetailValuations),
    client.list_documents(Some(account_id), None, Some(50), GotDetailDocuments),
    client.list_import_batches(
      None,
      None,
      Some(account_id),
      Some(50),
      GotDetailBatches,
    ),
    // Every connected account, so that an account without a connection is
    // simply absent instead of an error.
    client.get_wallet_balance(None, False, GotDetailConference),
  ])
}
