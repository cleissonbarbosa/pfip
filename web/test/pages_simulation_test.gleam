//// Lustre application simulation tests (`init` -> `update` -> `view`) covering
//// all 6 Phase 1 screens, detail views, modals, discreet mode, SSE live reload,
//// and HTTP 401 -> `/login` transitions using real Rust API fixtures.

import api/events
import api/types
import gleam/dict
import gleam/json
import gleam/list
import gleam/option.{None, Some}
import gleam/string
import lustre/dev/query
import lustre/dev/simulate
import lustre/element
import page/accounts
import page/alerts
import page/allocation
import page/audit
import page/cashflow
import page/common
import page/entries
import page/goals
import page/imports
import page/income
import page/overview
import page/performance
import page/positions
import page/reports
import page/risk
import page/system
import page/tax
import pfip_web
import remote.{ApiError}
import route
import ui/clipboard

@external(javascript, "./test_fs.ffi.mjs", "readTextFile")
fn read_text_file(relative_path: String) -> String

fn fixture(name: String) -> String {
  let content = read_text_file("../fixtures/api/" <> name)
  assert content != ""
  content
}

fn decode_session() -> types.SessionInfo {
  let assert Ok(v) =
    json.parse(fixture("session.json"), types.session_info_decoder())
  v
}

fn decode_networth_class() -> types.NetWorthResponse {
  let assert Ok(v) =
    json.parse(fixture("networth_get.json"), types.networth_response_decoder())
  v
}

fn decode_history() -> types.NetWorthHistoryResponse {
  let assert Ok(v) =
    json.parse(
      fixture("networth_history.json"),
      types.networth_history_response_decoder(),
    )
  v
}

fn decode_positions() -> types.PositionListResponse {
  let assert Ok(v) =
    json.parse(
      fixture("position_list.json"),
      types.position_list_response_decoder(),
    )
  v
}

fn decode_accounts() -> types.AccountListResponse {
  let assert Ok(v) =
    json.parse(
      fixture("account_list.json"),
      types.account_list_response_decoder(),
    )
  v
}

fn decode_asset() -> types.AssetDetail {
  let assert Ok(v) =
    json.parse(fixture("asset_get.json"), types.asset_detail_decoder())
  v
}

fn decode_prices() -> types.PriceGetResponse {
  let assert Ok(v) =
    json.parse(fixture("price_get.json"), types.price_get_response_decoder())
  v
}

fn decode_entries() -> types.EntryListResponse {
  let assert Ok(v) =
    json.parse(fixture("entry_list.json"), types.entry_list_response_decoder())
  v
}

fn decode_valuations() -> types.ValuationListResponse {
  let assert Ok(v) =
    json.parse(
      fixture("valuation_list.json"),
      types.valuation_list_response_decoder(),
    )
  v
}

fn decode_audit() -> types.AuditListResponse {
  let assert Ok(v) =
    json.parse(fixture("audit_list.json"), types.audit_list_response_decoder())
  v
}

fn decode_data_quality() -> types.DataQualityResponse {
  let assert Ok(v) =
    json.parse(
      fixture("data_quality_get.json"),
      types.data_quality_response_decoder(),
    )
  v
}

fn decode_classes() -> types.AllocationClassListResponse {
  let assert Ok(v) =
    json.parse(
      fixture("allocation_class_list.json"),
      types.allocation_class_list_response_decoder(),
    )
  v
}

/// Synthetic `networth_get(group_by: "account")` response aligned with fixture accounts.
fn sample_networth_by_account() -> types.NetWorthResponse {
  let base = decode_networth_class()
  let ok_quality =
    types.QualityBlock(
      as_of: "2026-12-07",
      oldest_data: Some("2026-12-04"),
      stale: [],
      missing: [],
      incomplete_history: [],
    )
  let stale_quality =
    types.QualityBlock(
      as_of: "2026-12-07",
      oldest_data: Some("2026-08-15"),
      stale: base.net_worth.quality.stale,
      missing: [],
      incomplete_history: [],
    )
  let missing_quality =
    types.QualityBlock(
      as_of: "2026-12-07",
      oldest_data: Some("2026-12-07"),
      stale: [],
      missing: base.net_worth.quality.missing,
      incomplete_history: [],
    )

  types.NetWorthResponse(..base, groups: [
    types.NetWorthGroup(
      id: "2",
      name: "Conta Internacional Exemplo",
      amount: Some(types.Money("12470.00", "BRL")),
      pct: Some("33.99"),
      quality: ok_quality,
    ),
    types.NetWorthGroup(
      id: "3",
      name: "Reserva FGTS Exemplo",
      amount: Some(types.Money("15000.00", "BRL")),
      pct: Some("40.88"),
      quality: stale_quality,
    ),
    types.NetWorthGroup(
      id: "1",
      name: "Carteira B3 Exemplo",
      amount: Some(types.Money("9219.50", "BRL")),
      pct: Some("25.13"),
      quality: missing_quality,
    ),
  ])
}

fn sample_institutions() -> types.InstitutionListResponse {
  types.InstitutionListResponse(
    items: [
      types.InstitutionItem(
        1,
        "Corretora Exemplo",
        "broker",
        "BR",
        "2026-12-07T12:00:00Z",
      ),
      types.InstitutionItem(
        2,
        "Banco Horizonte",
        "bank",
        "BR",
        "2026-12-07T12:00:00Z",
      ),
    ],
    page: types.PageInfo(None),
  )
}

fn view_html(sim: simulate.Simulation(pfip_web.Model, pfip_web.Msg)) -> String {
  simulate.view(sim) |> element.to_string
}

/// The column headers aligned differently from their cells. A numeric column
/// (`pfip-num`) is right-aligned, so its header carries the class too. The
/// first body row stands for its column; a row with a different number of
/// cells (a group or empty row) is not compared.
fn misaligned_headers(html: String) -> List(String) {
  string.split(html, "<table")
  |> list.drop(1)
  |> list.flat_map(fn(table) {
    let table = before(table, "</table>")
    case string.split_once(table, "<tbody") {
      Error(_) -> []
      Ok(#(head, body)) -> {
        let headers = cell_tags(head)
        case string.split_once(body, "<tr") {
          Error(_) -> []
          Ok(#(_, row)) -> {
            let cells = cell_tags(before(row, "</tr>"))
            case list.length(cells) == list.length(headers) {
              False -> []
              True ->
                list.zip(headers, cells)
                |> list.filter_map(fn(pair) {
                  let #(#(header_numeric, label), #(cell_numeric, _)) = pair
                  case header_numeric == cell_numeric {
                    True -> Error(Nil)
                    False -> Ok(label)
                  }
                })
            }
          }
        }
      }
    }
  })
}

/// Each `th` or `td` in a fragment: whether it is numeric, and its text.
fn cell_tags(fragment: String) -> List(#(Bool, String)) {
  string.split(fragment, "<t")
  |> list.drop(1)
  |> list.filter_map(fn(piece) {
    case string.slice(piece, 0, 2) {
      "h " | "h>" | "d " | "d>" ->
        case string.split_once(piece, ">") {
          Ok(#(tag, rest)) ->
            Ok(#(string.contains(tag, "pfip-num"), before(rest, "<")))
          Error(_) -> Error(Nil)
        }
      _ -> Error(Nil)
    }
  })
}

fn before(text: String, marker: String) -> String {
  case string.split_once(text, marker) {
    Ok(#(head, _)) -> head
    Error(_) -> text
  }
}

// ---------------------------------------------------------------------------
// 1. Overview flow: Loading -> Loaded -> Selection -> SSE Live Reload -> Discreet
// ---------------------------------------------------------------------------

pub fn overview_ignores_history_from_a_previous_period_test() {
  let sim =
    simulate.start(pfip_web.app(), route.Overview("12m", "class", None))
    |> simulate.message(pfip_web.OverviewMsg(overview.ChangePeriod("3m")))
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotHistory("12m", Ok(decode_history()))),
    )
  let assert pfip_web.OverviewPage(page) = simulate.model(sim).page
  assert page.history == remote.Loading
  assert string.contains(view_html(sim), "Período do gráfico de evolução")
}

pub fn overview_full_lifecycle_sse_and_discreet_mode_test() {
  let sim0 = simulate.start(pfip_web.app(), pfip_web.default_route())
  let loading_html = view_html(sim0)
  assert string.contains(loading_html, "Visão geral")
  assert string.contains(loading_html, "Carregando")

  let sim1 =
    sim0
    |> simulate.message(pfip_web.GotSession(Ok(decode_session())))
    |> simulate.message(pfip_web.GotGlobalQuality(Ok(decode_data_quality())))
    |> simulate.message(
      pfip_web.OverviewMsg(
        overview.GotNetWorthByClass(Ok(decode_networth_class())),
      ),
    )
    |> simulate.message(
      pfip_web.OverviewMsg(
        overview.GotNetWorthByAccount(Ok(sample_networth_by_account())),
      ),
    )
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotHistory("12m", Ok(decode_history()))),
    )
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotPositions(Ok(decode_positions()))),
    )

  let loaded_html = view_html(sim1)
  // The same summary grid holds the balance and its history while loading.
  assert string.contains(loading_html, "pfip-overview-summary")
  assert string.contains(loaded_html, "pfip-overview-summary")
  assert string.contains(loaded_html, "pfip-card pfip-hero")
  // Headline total parts + investable + Q-79 oldest data + pending links
  assert string.contains(loaded_html, "36.689")
  assert string.contains(loaded_html, ",50")
  assert string.contains(loaded_html, "R$ 21.689,50")
  assert string.contains(loaded_html, "Dado mais antigo 15/08/2026")
  assert string.contains(loaded_html, "1 conta fora do total")
  assert string.contains(loaded_html, "1 avaliação vencida")
  assert string.contains(loaded_html, "Conferência por conta")
  assert string.contains(loaded_html, "Abrir conta")
  assert string.contains(loaded_html, "Copiar pedido para a IA")
  assert string.contains(loaded_html, "Maiores posições")

  // Pending accounts are sorted BEFORE up-to-date account (account 3 before account 2)
  let assert Ok(#(before_fgts, _)) =
    string.split_once(loaded_html, "Reserva FGTS Exemplo")
  assert !string.contains(before_fgts, "Conta Internacional Exemplo")

  // Default selected account is first pending account (id 3: Reserva FGTS Exemplo)
  let assert pfip_web.OverviewPage(ov_model1) = simulate.model(sim1).page
  assert ov_model1.selected_account == Some(3)
  assert string.contains(loaded_html, "aria-current=\"true\"")

  // Select account 1 and verify detail panel switches
  let sim2 =
    sim1
    |> simulate.message(pfip_web.OverviewMsg(overview.SelectAccount(1)))
  let assert pfip_web.OverviewPage(ov_model2) = simulate.model(sim2).page
  assert ov_model2.selected_account == Some(1)

  // SSE live change reloads Overview in place while PRESERVING selected account 1
  let sse_ev =
    types.DashboardEvent(
      areas: ["networth", "positions"],
      actor: "claude-code",
      at: "2026-12-07T14:00:00Z",
      reload_all: False,
    )
  let sim3 =
    sim2
    |> simulate.message(pfip_web.SseReceived(events.Changed(sse_ev)))
  let assert pfip_web.OverviewPage(ov_model3) = simulate.model(sim3).page
  assert ov_model3.reloading == True
  assert ov_model3.selected_account == Some(1)
  assert string.contains(view_html(sim3), "Atualizando")

  // New response finishes reload, keeps selection, triggers live highlight pulse
  let sim4 =
    sim3
    |> simulate.message(
      pfip_web.OverviewMsg(
        overview.GotNetWorthByClass(Ok(decode_networth_class())),
      ),
    )
    |> simulate.message(
      pfip_web.OverviewMsg(
        overview.GotNetWorthByAccount(Ok(sample_networth_by_account())),
      ),
    )
  let assert pfip_web.OverviewPage(ov_model4) = simulate.model(sim4).page
  assert ov_model4.selected_account == Some(1)
  assert ov_model4.live_highlight == True
  assert string.contains(view_html(sim4), "pfip-highlight")

  // Discreet mode masks ALL monetary values while keeping percentages & dates visible
  let sim5 = sim4 |> simulate.message(pfip_web.ToggleDiscreet)
  let discreet_html = view_html(sim5)
  assert !string.contains(discreet_html, "36.689")
  assert !string.contains(discreet_html, "21.689")
  assert !string.contains(discreet_html, "15.000,00")
  assert string.contains(discreet_html, "Valor oculto")
  assert string.contains(discreet_html, "Gráfico oculto no modo discreto")
  assert string.contains(discreet_html, "40,88%")
  assert string.contains(discreet_html, "15/08/2026")
}

pub fn overview_all_up_to_date_and_error_states_test() {
  let clean_quality =
    types.QualityBlock(
      as_of: "2026-12-07",
      oldest_data: Some("2026-12-07"),
      stale: [],
      missing: [],
      incomplete_history: [],
    )
  let clean_nw =
    types.NetWorthResponse(
      net_worth: types.NetWorthTotal(
        types.Money("10000.00", "BRL"),
        clean_quality,
      ),
      investable: types.NetWorthTotal(
        types.Money("10000.00", "BRL"),
        clean_quality,
      ),
      changes: [types.NetWorthChange("day", None, None, None)],
      groups: [
        types.NetWorthGroup(
          id: "1",
          name: "Conta Em Dia",
          amount: Some(types.Money("10000.00", "BRL")),
          pct: Some("100.00"),
          quality: clean_quality,
        ),
      ],
    )

  let sim =
    simulate.start(pfip_web.app(), pfip_web.default_route())
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotNetWorthByClass(Ok(clean_nw))),
    )
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotNetWorthByAccount(Ok(clean_nw))),
    )

  let html_ok = view_html(sim)
  assert string.contains(html_ok, "Todas as contas estão em dia")
  assert string.contains(html_ok, "Histórico incompleto")

  // Error state renders retry button
  let sim_err =
    simulate.start(pfip_web.app(), pfip_web.default_route())
    |> simulate.message(
      pfip_web.OverviewMsg(
        overview.GotNetWorthByClass(
          Error(ApiError("internal", "Erro interno simulado.", 500)),
        ),
      ),
    )
  let err_html = view_html(sim_err)
  assert string.contains(err_html, "Erro interno simulado.")
  assert string.contains(err_html, "Tentar novamente")
}

// ---------------------------------------------------------------------------
// 2. Audit screen + Undo modal validation, error preservation, and submit
// ---------------------------------------------------------------------------

pub fn audit_diff_table_and_undo_modal_flow_test() {
  let audit_route =
    route.Audit(actor: None, capability: None, selected_id: None)
  let audit_resp = decode_audit()
  let assert Ok(first_entry) = list.first(audit_resp.items)

  let sim =
    simulate.start(pfip_web.app(), audit_route)
    |> simulate.message(pfip_web.AuditMsg(audit.GotAudit(Ok(audit_resp))))

  let loaded_html = view_html(sim)
  assert string.contains(loaded_html, "Auditoria")
  assert string.contains(loaded_html, "Campo")
  assert string.contains(loaded_html, "Antes")
  assert string.contains(loaded_html, "Depois")
  assert string.contains(loaded_html, "15000.00")
  assert string.contains(loaded_html, "Desfazer")

  // Open Undo modal and try submitting with blank reason -> validation error
  let sim_modal =
    sim
    |> simulate.message(pfip_web.AuditMsg(audit.OpenUndoModal(first_entry)))
    |> simulate.message(pfip_web.AuditMsg(audit.ConfirmUndo))

  let modal_err_html = view_html(sim_modal)
  assert string.contains(modal_err_html, "Desfazer operação")

  // A press outside is refused and keeps the dialog with what was typed;
  // Escape, refused too, closes it (Gleass `on_dismiss_attempt`).
  let dialog_root = query.element(matching: query.tag("ui-dialog"))
  let refuse = fn(sim, reason) {
    simulate.event(sim, on: dialog_root, name: "dismissattempt", data: [
      #("detail", json.object([#("reason", json.string(reason))])),
    ])
  }
  let pressed_outside = refuse(sim_modal, "outside-press")
  let assert Ok(simulate.Event(name: "dismissattempt", ..)) =
    list.last(simulate.history(pressed_outside))
  assert string.contains(view_html(pressed_outside), "pfip-audit-undo-dialog")
  let escaped = refuse(sim_modal, "escape-key")
  let assert Ok(simulate.Event(name: "dismissattempt", ..)) =
    list.last(simulate.history(escaped))
  assert !string.contains(view_html(escaped), "pfip-audit-undo-dialog")
  assert string.contains(
    modal_err_html,
    "Informe o motivo para desfazer esta operação.",
  )

  // Type reason -> submit -> API error preserves reason
  let sim_pending =
    sim_modal
    |> simulate.message(
      pfip_web.AuditMsg(audit.UndoReasonInput("Lançamento duplicado no teste")),
    )
    |> simulate.message(pfip_web.AuditMsg(audit.ConfirmUndo))
  let ignored = refuse(sim_pending, "escape-key")
  assert string.contains(view_html(ignored), "Desfazendo…")
  assert string.contains(view_html(ignored), "aria-busy=\"true\"")
  let sim_failed =
    ignored
    |> simulate.message(
      pfip_web.AuditMsg(
        audit.GotUndoResult(
          Error(ApiError("conflict", "Já foi desfeito.", 409)),
        ),
      ),
    )
  let failed_html = view_html(sim_failed)
  assert string.contains(failed_html, "Já foi desfeito.")
  assert string.contains(failed_html, "Tentar desfazer")
  assert string.contains(failed_html, "Lançamento duplicado no teste")

  // Submit succeeds -> closes modal and displays restored summary
  let sim_done =
    sim_failed
    |> simulate.message(pfip_web.AuditMsg(audit.ConfirmUndo))
    |> simulate.message(
      pfip_web.AuditMsg(
        audit.GotUndoResult(
          Ok(types.AuditUndoResponse(
            undone_audit_id: 11,
            restored_summary: "Anulado o valor declarado #1.",
            dry_run: False,
            audit_id: Some(12),
          )),
        ),
      ),
    )
  let done_html = view_html(sim_done)
  assert !string.contains(done_html, "pfip-audit-undo-dialog")
  assert string.contains(done_html, "Anulado o valor declarado #1.")
}

// ---------------------------------------------------------------------------
// 3. Valuation record modal (Account Detail & Asset Detail) preserves input on error
// ---------------------------------------------------------------------------

pub fn valuation_modal_preserves_input_on_error_test() {
  let acc_route = route.AccountDetail(account_id: 3, tab: "valuations")

  let sim =
    simulate.start(pfip_web.app(), acc_route)
    |> simulate.message(
      pfip_web.AccountDetailMsg(
        accounts.GotDetailAccounts(Ok(decode_accounts())),
      ),
    )
    |> simulate.message(
      pfip_web.AccountDetailMsg(
        accounts.GotDetailInstitutions(Ok(sample_institutions())),
      ),
    )
    |> simulate.message(
      pfip_web.AccountDetailMsg(
        accounts.GotDetailPositions(Ok(decode_positions())),
      ),
    )
    |> simulate.message(
      pfip_web.AccountDetailMsg(
        accounts.GotDetailValuations(Ok(decode_valuations())),
      ),
    )

  let html0 = view_html(sim)
  assert string.contains(html0, "Reserva FGTS Exemplo")
  assert string.contains(html0, "Banco Horizonte")
  assert string.contains(html0, "Atualizar saldo")

  // Open modal, enter valid values, simulate server failure -> inputs MUST stay intact
  let sim_err =
    sim
    |> simulate.message(pfip_web.AccountDetailMsg(accounts.OpenBalanceModal))
    |> simulate.message(
      pfip_web.AccountDetailMsg(accounts.BalanceAmountInput("16250,40")),
    )
    |> simulate.message(
      pfip_web.AccountDetailMsg(accounts.BalanceDateInput("2026-12-07")),
    )
    |> simulate.message(
      pfip_web.AccountDetailMsg(accounts.BalanceNoteInput("Extrato de dezembro")),
    )
    |> simulate.message(pfip_web.AccountDetailMsg(accounts.SubmitBalance))
    |> simulate.message(
      pfip_web.AccountDetailMsg(
        accounts.GotBalanceRecorded(
          Error(ApiError("validation_failed", "Data futura não permitida.", 422)),
        ),
      ),
    )

  let err_html = view_html(sim_err)
  assert string.contains(err_html, "Data futura não permitida.")
  assert string.contains(err_html, "16250,40")
  assert string.contains(err_html, "2026-12-07")
  assert string.contains(err_html, "Extrato de dezembro")
}

// ---------------------------------------------------------------------------
// 4. All 6 screens render clean Portuguese HTML in Loading, Empty, Failed, Loaded
// ---------------------------------------------------------------------------

pub fn positions_and_asset_detail_screens_test() {
  // Loading -> Loaded -> Empty on /positions
  let pos_route =
    route.Positions(
      group_by: "class",
      account_id: None,
      kind: None,
      only_investable: False,
    )
  let sim_pos =
    simulate.start(pfip_web.app(), pos_route)
    |> simulate.message(
      pfip_web.PositionsListMsg(positions.GotPositions(
        positions.PositionScope(None, None, False),
        Ok(decode_positions()),
      )),
    )
    |> simulate.message(
      pfip_web.PositionsListMsg(positions.GotGroupedNetWorth(
        "class",
        False,
        Ok(decode_networth_class()),
      )),
    )
    |> simulate.message(
      pfip_web.PositionsListMsg(positions.GotAccounts(Ok(decode_accounts()))),
    )

  let pos_html = view_html(sim_pos)
  assert string.contains(pos_html, "Posições")
  assert string.contains(pos_html, "ABCD3 — ")
  assert string.contains(pos_html, "Companhia Exemplo ON")
  assert string.contains(pos_html, "CDB Banco Horizonte 110% CDI")
  assert string.contains(pos_html, "Sem valor")
  assert string.contains(pos_html, "Avaliação vencida")

  // Empty positions state
  let empty_pos =
    types.PositionListResponse(
      items: [],
      quality: decode_positions().quality,
      page: types.PageInfo(None),
    )
  let sim_empty =
    sim_pos
    |> simulate.message(
      pfip_web.PositionsListMsg(positions.GotPositions(
        positions.PositionScope(None, None, False),
        Ok(empty_pos),
      )),
    )
  assert string.contains(view_html(sim_empty), "Nenhuma posição neste recorte")

  // Asset detail `/assets/2`
  let sim_asset =
    simulate.start(pfip_web.app(), route.AssetDetail(2, Some(1), None))
    |> simulate.message(
      pfip_web.AssetDetailMsg(positions.GotAsset(Ok(decode_asset()))),
    )
    |> simulate.message(
      pfip_web.AssetDetailMsg(
        positions.GotAssetPositions(Ok(decode_positions())),
      ),
    )
    |> simulate.message(
      pfip_web.AssetDetailMsg(positions.GotAssetPrices(Ok(decode_prices()))),
    )
    |> simulate.message(
      pfip_web.AssetDetailMsg(positions.GotAssetEntries(Ok(decode_entries()))),
    )
    |> simulate.message(
      pfip_web.AssetDetailMsg(
        positions.GotAssetValuations(Ok(decode_valuations())),
      ),
    )
  let asset_html = view_html(sim_asset)
  assert string.contains(asset_html, "ABCD3 — Companhia Exemplo ON")
  assert string.contains(asset_html, "Histórico de cotações")
  assert string.contains(asset_html, "Fonte: brapi")
  assert string.contains(asset_html, "Extrato sintetico de agosto")
  let discreet_html =
    sim_asset |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(discreet_html, "Extrato sintetico de agosto")
  assert string.contains(discreet_html, "Valor oculto")
}

pub fn accounts_list_and_entries_voided_screens_test() {
  // Accounts list grouped by institution
  let sim_acc =
    simulate.start(pfip_web.app(), route.Accounts(None))
    |> simulate.message(
      pfip_web.AccountsListMsg(accounts.GotAccounts(Ok(decode_accounts()))),
    )
    |> simulate.message(
      pfip_web.AccountsListMsg(
        accounts.GotInstitutions(Ok(sample_institutions())),
      ),
    )
    |> simulate.message(
      pfip_web.AccountsListMsg(
        accounts.GotNetWorth(Ok(sample_networth_by_account())),
      ),
    )
  let acc_html = view_html(sim_acc)
  assert string.contains(acc_html, "Corretora Exemplo")
  assert string.contains(acc_html, "Banco Horizonte")
  assert string.contains(acc_html, "Saldo periódico")
  assert string.contains(acc_html, "Lançamentos")
  assert !string.contains(acc_html, "Saldo ausente")
  assert !string.contains(acc_html, "Encerrada")

  // Entries screen with voided entry struck through + AI prompt + NO edit button
  let base_entries = decode_entries()
  let assert Ok(first_e) = list.first(base_entries.items)
  let voided_entry =
    types.LedgerEntryItem(
      ..first_e,
      id: 99,
      voided_at: Some("2026-12-07T13:00:00Z"),
      voided_by: Some("claude-code"),
      void_reason: Some("Lançamento duplicado"),
    )
  let entries_with_voided =
    types.EntryListResponse(
      items: [voided_entry, ..base_entries.items],
      page: types.PageInfo(None),
    )

  let sim_ent =
    simulate.start(pfip_web.app(), route.Entries(None, None, None, True))
    |> simulate.message(
      pfip_web.EntriesMsg(entries.GotEntries(Ok(entries_with_voided))),
    )
    |> simulate.message(
      pfip_web.EntriesMsg(entries.GotAccounts(Ok(decode_accounts()))),
    )
    |> simulate.message(
      pfip_web.EntriesMsg(entries.GotPositions(Ok(decode_positions()))),
    )

  let ent_html = view_html(sim_ent)
  assert string.contains(ent_html, "pfip-row--voided")
  assert string.contains(ent_html, "Anulado")
  assert string.contains(ent_html, "Lançamento duplicado")
  assert string.contains(ent_html, "Corrija o lançamento 99:")
  assert !string.contains(ent_html, "Editar lançamento")
}

/// A closed account is out of `networth_get`'s per-account breakdown: the list
/// marks it "Encerrada", never "Saldo ausente", which stays for an active
/// account without value.
pub fn accounts_list_marks_closed_account_without_missing_balance_test() {
  let base = decode_accounts()
  let assert Ok(first) = list.first(base.items)
  let closed_account =
    types.AccountItem(
      ..first,
      id: 4,
      name: "Corretora Antiga Exemplo",
      status: "closed",
      history_complete_since: None,
      last_updated_at: Some("2021-07-02"),
    )
  let active_without_value =
    types.AccountItem(
      ..closed_account,
      id: 5,
      name: "Corretora Nova Exemplo",
      status: "active",
    )

  let render = fn(extra: types.AccountItem) {
    simulate.start(pfip_web.app(), route.Accounts(None))
    |> simulate.message(
      pfip_web.AccountsListMsg(
        accounts.GotAccounts(Ok(
          types.AccountListResponse(
            ..base,
            items: list.append(base.items, [extra]),
          ),
        )),
      ),
    )
    |> simulate.message(
      pfip_web.AccountsListMsg(
        accounts.GotInstitutions(Ok(sample_institutions())),
      ),
    )
    |> simulate.message(
      pfip_web.AccountsListMsg(
        accounts.GotNetWorth(Ok(sample_networth_by_account())),
      ),
    )
    |> view_html
  }

  let closed_html = render(closed_account)
  assert string.contains(closed_html, "Corretora Antiga Exemplo")
  assert string.contains(closed_html, "Encerrada")
  assert string.contains(closed_html, "Conta encerrada, fora do patrimônio")
  assert !string.contains(closed_html, "Saldo ausente")

  let active_html = render(active_without_value)
  assert string.contains(active_html, "Corretora Nova Exemplo")
  assert string.contains(active_html, "Saldo ausente")
  assert !string.contains(active_html, "Encerrada")
}

pub fn system_database_file_and_copy_test() {
  let assert Ok(file) =
    json.parse(
      "{\"database_file\":{\"path\":\"/teste local/base.ferrous\",\"size_mb\":\"12.35\"}}",
      types.database_file_decoder(),
    )
  let sim =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(pfip_web.GotSession(Ok(decode_session())))
    |> simulate.message(pfip_web.SystemMsg(system.GotDatabaseFile(Ok(file))))
  let html = view_html(sim)
  assert string.contains(html, "12,35 MB")
  assert string.contains(html, "/teste local/base.ferrous")
  assert string.contains(html, "Copiar caminho")
  assert !string.contains(html, "Caminho copiado")

  let copying =
    sim
    |> simulate.message(
      pfip_web.SystemMsg(
        system.Clipboard(clipboard.Copy(Nil, "/teste local/base.ferrous")),
      ),
    )
  assert string.contains(view_html(copying), "Copiando…")
  assert !string.contains(view_html(copying), "Caminho copiado")
  let copied =
    copying
    |> simulate.message(
      pfip_web.SystemMsg(system.Clipboard(clipboard.Completed(1, True))),
    )
    |> view_html
  assert string.contains(copied, "Caminho copiado")
  let denied =
    copying
    |> simulate.message(
      pfip_web.SystemMsg(system.Clipboard(clipboard.Completed(1, False))),
    )
    |> view_html
  assert string.contains(denied, "Não foi possível copiar")

  let hidden = sim |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(hidden, "/teste local/base.ferrous")
  assert !string.contains(hidden, "Copiar caminho")

  let missing =
    sim
    |> simulate.message(
      pfip_web.SystemMsg(
        system.GotDatabaseFile(Ok(types.DatabaseFile(None, None))),
      ),
    )
    |> view_html
  assert string.contains(missing, "Indisponível")
  assert !string.contains(missing, "Copiar caminho")
  assert !string.contains(missing, "12,35 MB")
}

pub fn system_screen_order_and_session_401_login_flow_test() {
  let sim_sys =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(pfip_web.GotSession(Ok(decode_session())))
    |> simulate.message(
      pfip_web.SystemMsg(system.GotDataQuality(Ok(decode_data_quality()))),
    )
    |> simulate.message(
      pfip_web.SystemMsg(system.GotAllocationClasses(Ok(decode_classes()))),
    )

  let sys_html = view_html(sim_sys)
  assert string.contains(sys_html, "Qualidade dos dados")
  assert string.contains(sys_html, "Classes de alocação")
  assert string.contains(sys_html, "FerrousDB 0.1.0")
  assert string.contains(sys_html, "Encerrar sessão")
  assert string.contains(sys_html, "5 pendências")

  // Data quality MUST appear BEFORE allocation classes and versions
  let assert Ok(#(before_classes, _)) =
    string.split_once(sys_html, "Classes de alocação")
  assert string.contains(before_classes, "Qualidade dos dados")

  // HTTP 401 transitions cleanly to `/login` ("Sessão encerrada — execute `pfip open`")
  let sim_401 =
    sim_sys
    |> simulate.message(
      pfip_web.GotSession(
        Error(ApiError("unauthorized", "Sessão encerrada.", 401)),
      ),
    )
  let login_html = view_html(sim_401)
  assert simulate.model(sim_401).current_route == route.Login
  assert string.contains(login_html, "Sessão encerrada")
  assert string.contains(login_html, "pfip open")

  // Successful re-auth recovers cleanly back to `/`
  let sim_recovered =
    sim_401
    |> simulate.message(pfip_web.GotSession(Ok(decode_session())))
  assert simulate.model(sim_recovered).current_route == pfip_web.default_route()
}

pub fn overview_table_toggles_and_system_logout_and_failed_states_test() {
  // Overview chart <-> table toggle
  let sim_ov =
    simulate.start(pfip_web.app(), pfip_web.default_route())
    |> simulate.message(
      pfip_web.OverviewMsg(
        overview.GotNetWorthByClass(Ok(decode_networth_class())),
      ),
    )
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotHistory("12m", Ok(decode_history()))),
    )
    |> simulate.message(pfip_web.OverviewMsg(overview.ToggleEvolutionMode))
    |> simulate.message(pfip_web.OverviewMsg(overview.ToggleCompositionMode))
  let table_html = view_html(sim_ov)
  assert string.contains(table_html, "Ver gráfico")
  assert string.contains(table_html, "31/12/2025")

  // System logout transitions to /login
  let sim_logout =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(pfip_web.SystemMsg(system.GotLogoutResult(Ok(Nil))))
  assert simulate.model(sim_logout).current_route == route.Login
  assert string.contains(view_html(sim_logout), "Sessão encerrada")

  // Asset detail declared valuation modal preserves input on API error
  let declared_asset =
    types.AssetDetail(types.AssetRecord(
      id: 1,
      symbol: None,
      name: "Saldo — Reserva FGTS Exemplo",
      kind: "fgts",
      currency: "BRL",
      price_source: None,
      reserved: False,
      status: "active",
      identifiers: types.JsonNull,
      terms: types.JsonNull,
      created_at: "2026-12-07T12:00:00Z",
      updated_at: "2026-12-07T12:00:00Z",
    ))
  let sim_val =
    simulate.start(pfip_web.app(), route.AssetDetail(1, Some(3), None))
    |> simulate.message(
      pfip_web.AssetDetailMsg(positions.GotAsset(Ok(declared_asset))),
    )
    |> simulate.message(
      pfip_web.AssetDetailMsg(
        positions.GotAssetPositions(Ok(decode_positions())),
      ),
    )
    |> simulate.message(
      pfip_web.AssetDetailMsg(positions.OpenValuationModal(
        3,
        "Reserva FGTS Exemplo",
      )),
    )
    |> simulate.message(
      pfip_web.AssetDetailMsg(positions.ValuationAmountInput("15800,00")),
    )
    |> simulate.message(
      pfip_web.AssetDetailMsg(positions.ValuationDateInput("2026-12-07")),
    )
    |> simulate.message(pfip_web.AssetDetailMsg(positions.SubmitValuation))
    |> simulate.message(
      pfip_web.AssetDetailMsg(
        positions.GotValuationRecorded(
          Error(ApiError("internal", "Falha temporária ao gravar.", 500)),
        ),
      ),
    )
  let val_err_html = view_html(sim_val)
  assert string.contains(val_err_html, "Falha temporária ao gravar.")
  assert string.contains(val_err_html, "15800,00")
}

fn decode_documents() -> types.DocumentListResponse {
  let assert Ok(v) =
    json.parse(
      fixture("document_list.json"),
      types.document_list_response_decoder(),
    )
  v
}

fn decode_import_batches() -> types.ImportBatchListResponse {
  let assert Ok(v) =
    json.parse(
      fixture("import_batch_list.json"),
      types.import_batch_list_response_decoder(),
    )
  v
}

fn decode_import_batch_detail() -> types.ImportBatchDetailResponse {
  let assert Ok(v) =
    json.parse(
      fixture("import_batch_get.json"),
      types.import_batch_detail_response_decoder(),
    )
  v
}

fn decode_search_text() -> types.SearchTextResponse {
  let assert Ok(v) =
    json.parse(
      fixture("search_text.json"),
      types.search_text_response_decoder(),
    )
  v
}

pub fn phase2_imports_list_upload_and_search_simulation_test() {
  let docs = decode_documents()
  let batches = decode_import_batches()
  let search_res = decode_search_text()
  let assert Ok(first_doc) = list.first(docs.items)

  let sim =
    simulate.start(pfip_web.app(), route.Imports(status: None))
    |> simulate.message(pfip_web.ImportsListMsg(imports.GotDocuments(Ok(docs))))
    |> simulate.message(
      pfip_web.ImportsListMsg(imports.GotBatches(Ok(batches))),
    )
    |> simulate.message(
      pfip_web.ImportsListMsg(imports.GotAccounts(Ok(decode_accounts()))),
    )
    // Upload result without deterministic importer shows Portuguese AI prompt
    |> simulate.message(
      pfip_web.ImportsListMsg(
        imports.GotUploadResult(
          Ok(types.DocumentUploadResponse(
            document: first_doc,
            already_existed: True,
            existing_batch_ids: [2],
            recognized_importer: None,
            ai_prompt: Some("Leia o documento 2 e crie o lote de importação."),
            audit_id: Some(15),
          )),
        ),
      ),
    )
    // Search text returns Portuguese accent-normalized hits
    |> simulate.message(
      pfip_web.ImportsListMsg(imports.SearchQueryChanged("bonificação")),
    )
    |> simulate.message(pfip_web.ImportsListMsg(imports.SubmitSearch))
    |> simulate.message(
      pfip_web.ImportsListMsg(imports.GotSearchResult(1, Ok(search_res))),
    )

  let html_str = view_html(sim)
  assert string.contains(html_str, "Importações")
  assert string.contains(html_str, "extrato-b3-exemplo-2026.csv")
  assert string.contains(html_str, "informe-horizonte-2026.pdf")
  assert string.contains(
    html_str,
    "Leia o documento 2 e crie o lote de importação.",
  )
  assert string.contains(html_str, "Lote #2")
  assert string.contains(html_str, "Ajuste de bonificacao ficticia")
  // Lote and Período are numeric columns: header and cells align right.
  assert misaligned_headers(html_str) == []
  // Pending imports badge updated to 2 (1 draft + 1 validated)
  assert simulate.model(sim).global_pending_imports_count == 2

  // Discreet mode hides search snippets
  let discreet_sim = sim |> simulate.message(pfip_web.ToggleDiscreet)
  let discreet_html = view_html(discreet_sim)
  assert string.contains(discreet_html, "Trecho oculto no modo discreto.")
  assert !string.contains(discreet_html, "Ajuste de bonificacao ficticia")
}

pub fn phase2_batch_review_order_blockers_discreet_and_discard_test() {
  let detail = decode_import_batch_detail()

  let sim =
    simulate.start(pfip_web.app(), route.ImportBatchDetail(batch_id: 1))
    |> simulate.message(
      pfip_web.ImportBatchDetailMsg(imports.GotDetail(Ok(detail))),
    )
    |> simulate.message(
      pfip_web.ImportBatchDetailMsg(
        imports.GotDetailAccounts(Ok(decode_accounts())),
      ),
    )

  let html_str = view_html(sim)
  // Data and Linha are numeric columns: header and cells align right.
  assert misaligned_headers(html_str) == []
  // Verify canonical reading order: Bloqueios -> Conferência de posição -> Lançamentos/Documento -> Decisão
  let assert Ok(#(before_rec, after_rec)) =
    string.split_once(html_str, "Conferência de posição")
  assert string.contains(before_rec, "Bloqueios e avisos")
  assert string.contains(before_rec, "Confirmação bloqueada")
  let assert Ok(#(between_rec_and_dec, after_dec)) =
    string.split_once(after_rec, "Lançamentos propostos e documento original")
  assert string.contains(between_rec_and_dec, "NOVO3")
  assert string.contains(between_rec_and_dec, "Divergência")
  assert string.contains(after_dec, "Nova Empresa Exemplo ON")
  assert string.contains(after_dec, "pfip-doc-line--highlight")
  assert string.contains(after_dec, "Confirmar lote")
  assert string.contains(after_dec, "Descartar lote")
  // Confirmar lote disabled while blocked by position_mismatch without allow_mismatch
  assert string.contains(after_dec, "disabled")
  // Original document text visible when discreet is False
  assert string.contains(after_dec, "Aporte mensal Companhia Exemplo ON")

  // Discreet mode hides entire original document text and masks values
  let discreet_sim = sim |> simulate.message(pfip_web.ToggleDiscreet)
  let discreet_html = view_html(discreet_sim)
  assert string.contains(
    discreet_html,
    "Documento original oculto no modo discreto",
  )
  assert !string.contains(discreet_html, "Aporte mensal Companhia Exemplo ON")

  // Discard modal requires non-empty reason, then records discard + audit link
  let discarded_batch =
    types.ImportBatchRecord(..detail.batch, status: "discarded")
  let sim_discard =
    sim
    |> simulate.message(pfip_web.ImportBatchDetailMsg(imports.OpenDiscardDialog))
    |> simulate.message(pfip_web.ImportBatchDetailMsg(
      imports.ConfirmDiscardBatch,
    ))
  assert string.contains(
    view_html(sim_discard),
    "Informe o motivo do descarte.",
  )

  let sim_discarded =
    sim_discard
    |> simulate.message(
      pfip_web.ImportBatchDetailMsg(imports.DiscardReasonInput(
        "Extrato substituído por versão revisada",
      )),
    )
    |> simulate.message(
      pfip_web.ImportBatchDetailMsg(
        imports.GotDiscardResult(
          Ok(types.ImportBatchDiscardResponse(
            batch: discarded_batch,
            dry_run: False,
            audit_id: Some(77),
          )),
        ),
      ),
    )
  let discarded_html = view_html(sim_discarded)
  assert string.contains(discarded_html, "Lote #1 descartado.")
  assert string.contains(discarded_html, "Auditoria (#77)")

  // SSE event on `"imports"` area triggers reload on active ImportBatchDetailPage
  let sim_sse =
    sim
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["imports"],
          actor: "ai:claude-code",
          at: "2026-12-08T14:00:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.ImportBatchDetailPage(sub_after_sse) =
    simulate.model(sim_sse).page
  assert sub_after_sse.reloading == True

  // Helper test for source_ref line extraction
  assert imports.parse_source_ref_line("linha 4") == Some(4)
  assert imports.parse_source_ref_line("aba Posição, linha 12") == Some(12)
  assert imports.parse_source_ref_line("line 7") == Some(7)
  assert imports.parse_source_ref_line("sem numero") == None
}

// ---------------------------------------------------------------------------
// 5. Phase 3 — Allocation, Cashflow, Reports & Overview "Alocação e alvo"
// ---------------------------------------------------------------------------

fn sample_phase3_policy() -> types.PolicyGetResponse {
  types.PolicyGetResponse(
    policy: Some(
      types.AllocationPolicyRecord(
        id: 2,
        version: 2,
        status: "active",
        effective_from: "2026-06-01",
        rules: types.JsonObject(
          dict.from_list([
            #("band_type", types.JsonString("absolute")),
            #("rebalance_rule", types.JsonString("band_breach")),
          ]),
        ),
        text: "Carteira de longo prazo focada em disciplina e reserva de 50000.",
        reason: Some("Revisão anual da carteira"),
        created_by: "ai:claude-code",
        created_at: "2026-06-01T10:00:00Z",
        targets: [
          types.PolicyTargetItem(1, "renda_fixa", "Renda fixa", "60.00", "5.00"),
          types.PolicyTargetItem(2, "acoes_br", "Ações Brasil", "40.00", "5.00"),
        ],
      ),
    ),
    history: [
      types.AllocationPolicySummary(
        id: 2,
        version: 2,
        status: "active",
        effective_from: "2026-06-01",
        reason: Some("Revisão anual da carteira"),
        created_by: "ai:claude-code",
        created_at: "2026-06-01T10:00:00Z",
      ),
      types.AllocationPolicySummary(
        id: 1,
        version: 1,
        status: "archived",
        effective_from: "2026-01-01",
        reason: Some("Política inicial"),
        created_by: "ai:claude-code",
        created_at: "2026-01-01T09:00:00Z",
      ),
    ],
  )
}

fn sample_phase3_allocation() -> types.AllocationGetResponse {
  let quality =
    types.QualityBlock(
      as_of: "2026-12-08",
      oldest_data: Some("2026-12-07"),
      stale: [],
      missing: [],
      incomplete_history: [],
    )
  types.AllocationGetResponse(
    as_of: "2026-12-08",
    policy_version: Some(2),
    effective_from: Some("2026-06-01"),
    band_type: Some("absolute"),
    investable_total: types.Money("100000.00", "BRL"),
    classes_out_of_band: 2,
    total_abs_deviation_pct: "20.00",
    classes: [
      types.ClassAllocationItem(
        allocation_class_id: 1,
        class_code: "renda_fixa",
        class_name: "Renda fixa",
        value_brl: "50000.00",
        actual_pct: "50.00",
        target_pct: "60.00",
        band_pct: "5.00",
        lower_bound_pct: "55.00",
        upper_bound_pct: "65.00",
        deviation_pct: "-10.00",
        deviation_amount_brl: "-10000.00",
        status: "underweight",
      ),
      types.ClassAllocationItem(
        allocation_class_id: 2,
        class_code: "acoes_br",
        class_name: "Ações Brasil",
        value_brl: "50000.00",
        actual_pct: "50.00",
        target_pct: "40.00",
        band_pct: "5.00",
        lower_bound_pct: "35.00",
        upper_bound_pct: "45.00",
        deviation_pct: "10.00",
        deviation_amount_brl: "10000.00",
        status: "overweight",
      ),
    ],
    by_kind: [],
    by_currency: [],
    by_institution: [],
    quality: quality,
  )
}

fn sample_phase3_contribution_sim() -> types.ContributionSimulateResponse {
  let quality =
    types.QualityBlock(
      as_of: "2026-12-08",
      oldest_data: Some("2026-12-07"),
      stale: [],
      missing: [],
      incomplete_history: [],
    )
  types.ContributionSimulateResponse(
    as_of: "2026-12-08",
    policy_version: 2,
    amount: "10000.00",
    investable_before_brl: "100000.00",
    investable_after_brl: "110000.00",
    total_abs_deviation_before_pct: "20.00",
    total_abs_deviation_after_pct: "10.90",
    classes: [
      types.ContributionClassItem(
        allocation_class_id: 1,
        class_code: "renda_fixa",
        class_name: "Renda fixa",
        current_value_brl: "50000.00",
        allocated_amount_brl: "10000.00",
        pct_before: "50.00",
        pct_after: "54.55",
        target_pct: "60.00",
        deviation_before_pct: "-10.00",
        deviation_after_pct: "-5.45",
        locked: False,
        excluded: False,
        positions: [
          types.ClassPositionItem(
            asset_id: 5,
            symbol: Some("LFT-2029"),
            name: "Tesouro Selic Exemplo",
            account_id: Some(1),
            account_name: Some("Carteira B3 Exemplo"),
            value_brl: "50000.00",
            weight_in_class_pct: "100.00",
          ),
        ],
      ),
      types.ContributionClassItem(
        allocation_class_id: 2,
        class_code: "acoes_br",
        class_name: "Ações Brasil",
        current_value_brl: "50000.00",
        allocated_amount_brl: "0.00",
        pct_before: "50.00",
        pct_after: "45.45",
        target_pct: "40.00",
        deviation_before_pct: "10.00",
        deviation_after_pct: "5.45",
        locked: False,
        excluded: True,
        positions: [],
      ),
    ],
    quality: quality,
  )
}

fn sample_phase3_rebalance_sim() -> types.RebalanceSimulateResponse {
  let quality =
    types.QualityBlock(
      as_of: "2026-12-08",
      oldest_data: Some("2026-12-07"),
      stale: [],
      missing: [],
      incomplete_history: [],
    )
  types.RebalanceSimulateResponse(
    as_of: "2026-12-08",
    policy_version: 2,
    mode: "to_band",
    investable_total_brl: "100000.00",
    total_sell_brl: "5000.00",
    total_buy_brl: "5000.00",
    estimated_tax_brl: None,
    tax_estimate_available: False,
    tax_estimate_partial: False,
    tax_not_estimated: [],
    tax_note: "Estimativa de imposto disponível a partir da Fase 7.",
    months_of_contribution_equivalent: Some("2.5"),
    total_abs_deviation_before_pct: "20.00",
    total_abs_deviation_after_pct: "10.00",
    classes: [
      types.RebalanceClassItem(
        allocation_class_id: 2,
        class_code: "acoes_br",
        class_name: "Ações Brasil",
        current_value_brl: "50000.00",
        sellable_value_brl: "50000.00",
        sell_amount_brl: "5000.00",
        buy_amount_brl: "0.00",
        non_adjustable_by_sale: False,
        pct_before: "50.00",
        pct_after: "45.00",
        target_pct: "40.00",
        deviation_before_pct: "10.00",
        deviation_after_pct: "5.00",
        status_before: "overweight",
        estimated_tax_brl: None,
      ),
      types.RebalanceClassItem(
        allocation_class_id: 1,
        class_code: "renda_fixa",
        class_name: "Renda fixa",
        current_value_brl: "50000.00",
        sellable_value_brl: "0.00",
        sell_amount_brl: "0.00",
        buy_amount_brl: "5000.00",
        non_adjustable_by_sale: True,
        pct_before: "50.00",
        pct_after: "55.00",
        target_pct: "60.00",
        deviation_before_pct: "-10.00",
        deviation_after_pct: "-5.00",
        status_before: "underweight",
        estimated_tax_brl: None,
      ),
    ],
    quality: quality,
  )
}

pub fn phase3_allocation_screen_simulations_discreet_and_sse_test() {
  // Empty policy state offers AI prompt
  let sim_empty =
    simulate.start(pfip_web.app(), route.Allocation)
    |> simulate.message(
      pfip_web.AllocationMsg(
        allocation.GotPolicy(Ok(types.PolicyGetResponse(None, []))),
      ),
    )
  let empty_html = view_html(sim_empty)
  assert string.contains(empty_html, "Nenhuma política de alocação ativa")
  assert string.contains(empty_html, "Copiar pedido para a IA")

  // Loaded policy + actual/target + simulations
  let sim =
    simulate.start(pfip_web.app(), route.Allocation)
    |> simulate.message(
      pfip_web.AllocationMsg(allocation.GotPolicy(Ok(sample_phase3_policy()))),
    )
    |> simulate.message(
      pfip_web.AllocationMsg(
        allocation.GotAllocation(Ok(sample_phase3_allocation())),
      ),
    )

  let loaded_html = view_html(sim)
  // Verify canonical reading order: Política -> Atual e alvo -> Simulação de aporte -> Simulação de rebalanceamento
  let assert Ok(#(before_actual, after_actual)) =
    string.split_once(loaded_html, "Atual e alvo")
  assert string.contains(before_actual, "Política ativa e vigência")
  assert string.contains(before_actual, "Versão 2")
  assert string.contains(before_actual, "01/06/2026")
  assert string.contains(before_actual, "Histórico de versões da política")
  let assert Ok(#(between_actual_and_contrib, after_contrib)) =
    string.split_once(after_actual, "Simulação de aporte")
  assert string.contains(between_actual_and_contrib, "[55,00% – 65,00%]")
  assert string.contains(between_actual_and_contrib, "-10,00 p.p.")
  assert string.contains(between_actual_and_contrib, "Abaixo da banda")
  assert string.contains(between_actual_and_contrib, "Acima da banda")
  assert string.contains(between_actual_and_contrib, "pfip-alloc-bar")
  assert string.contains(after_contrib, "Simulação de rebalanceamento")

  // Toggle table -> chart view
  let sim_chart =
    sim |> simulate.message(pfip_web.AllocationMsg(allocation.ToggleViewMode))
  assert string.contains(view_html(sim_chart), "Ver tabela")

  // Contribution validation error preserves input
  let sim_invalid =
    sim
    |> simulate.message(
      pfip_web.AllocationMsg(allocation.ContributionAmountInput("0")),
    )
    |> simulate.message(pfip_web.AllocationMsg(
      allocation.SubmitContributionSimulation,
    ))
  assert string.contains(
    view_html(sim_invalid),
    "Informe um valor de aporte maior que zero em reais.",
  )

  // Contribution & Rebalance simulation results
  let sim_with_results =
    sim
    |> simulate.message(
      pfip_web.AllocationMsg(allocation.ContributionAmountInput("10000,00")),
    )
    |> simulate.message(
      pfip_web.AllocationMsg(allocation.ToggleExcludeClass("acoes_br")),
    )
    |> simulate.message(pfip_web.AllocationMsg(
      allocation.SubmitContributionSimulation,
    ))
    |> simulate.message(
      pfip_web.AllocationMsg(
        allocation.GotContributionSimulation(
          Ok(sample_phase3_contribution_sim()),
        ),
      ),
    )
    |> simulate.message(
      pfip_web.AllocationMsg(allocation.SelectRebalanceMode("to_band")),
    )
    |> simulate.message(pfip_web.AllocationMsg(
      allocation.SubmitRebalanceSimulation,
    ))
    |> simulate.message(
      pfip_web.AllocationMsg(
        allocation.GotRebalanceSimulation(Ok(sample_phase3_rebalance_sim())),
      ),
    )

  let sim_html = view_html(sim_with_results)
  assert string.contains(sim_html, "pfip-sim-badge")
  assert string.contains(sim_html, "Simulação")
  assert string.contains(sim_html, "20,00% → 10,90%")
  assert string.contains(sim_html, "Tesouro Selic Exemplo")
  assert string.contains(sim_html, "Registre minha decisão de aporte:")
  assert string.contains(
    sim_html,
    "Estimativa de imposto disponível a partir da Fase 7.",
  )
  assert string.contains(sim_html, "2,5 meses")
  assert string.contains(sim_html, "Não ajustável por venda")
  assert string.contains(sim_html, "R$ 100.000,00")

  // Discreet mode hides ALL R$ values and free-form policy text while keeping % visible
  let sim_discreet =
    sim_with_results |> simulate.message(pfip_web.ToggleDiscreet)
  let discreet_html = view_html(sim_discreet)
  assert !string.contains(discreet_html, "100.000,00")
  assert !string.contains(discreet_html, "50.000,00")
  assert !string.contains(discreet_html, "5.000,00")
  assert !string.contains(discreet_html, "reserva de 50000")
  assert string.contains(
    discreet_html,
    "Texto da política oculto no modo discreto",
  )
  assert string.contains(discreet_html, "Valor oculto")
  assert string.contains(discreet_html, "50,00%")
  assert string.contains(discreet_html, "60,00%")
  assert string.contains(discreet_html, "-10,00 p.p.")
  assert string.contains(discreet_html, "20,00% → 10,90%")

  // SSE "policy" event triggers live reload on AllocationPage
  let sim_sse =
    sim_with_results
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["policy"],
          actor: "ai:claude-code",
          at: "2026-12-08T15:00:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.AllocationPage(alloc_after_sse) =
    simulate.model(sim_sse).page
  assert alloc_after_sse.reloading == True
}

fn sample_phase3_cashflow() -> types.CashflowGetResponse {
  types.CashflowGetResponse(
    months: [
      types.CashflowMonthView(
        month: "2026-11",
        income: "15000.00",
        expenses: "9000.00",
        extraordinary_income: "0.00",
        extraordinary_expenses: "0.00",
        savings: "6000.00",
        savings_rate_pct: Some("40.00"),
        net_contribution: "5500.00",
        difference: "500.00",
        passive_income: "450.00",
        notes: Some("Mês regular com bônus zero"),
        updated_at: Some("2026-12-01T12:00:00Z"),
      ),
      types.CashflowMonthView(
        month: "2026-10",
        income: "14000.00",
        expenses: "8500.00",
        extraordinary_income: "0.00",
        extraordinary_expenses: "0.00",
        savings: "5500.00",
        savings_rate_pct: Some("39.29"),
        net_contribution: "5000.00",
        difference: "500.00",
        passive_income: "420.00",
        notes: None,
        updated_at: Some("2026-11-01T12:00:00Z"),
      ),
    ],
    summary: types.CashflowSummary(
      months_recorded: 2,
      low_confidence_averages: True,
      recurring_expenses_12m_avg: Some("8750.00"),
      passive_income_12m_avg: Some("435.00"),
      expense_coverage_pct: Some("4.97"),
      avg_monthly_net_contribution_12m: Some("5250.00"),
    ),
  )
}

pub fn phase3_cashflow_screen_kpis_form_and_discreet_test() {
  let sim =
    simulate.start(pfip_web.app(), route.Cashflow(month: Some("2026-11")))
    |> simulate.message(
      pfip_web.CashflowMsg(cashflow.GotCashflow(Ok(sample_phase3_cashflow()))),
    )

  let loaded_html = view_html(sim)
  assert string.contains(loaded_html, "Fluxo de caixa")
  assert string.contains(
    loaded_html,
    "Menos de 3 meses registrados — médias marcadas como pouco confiáveis.",
  )
  assert string.contains(loaded_html, "R$ 15.000,00")
  assert string.contains(loaded_html, "R$ 9.000,00")
  assert string.contains(loaded_html, "40,00%")
  assert string.contains(loaded_html, "4,97%")
  assert string.contains(loaded_html, "Histórico mensal")
  assert string.contains(loaded_html, "Mês regular com bônus zero")

  // Discreet mode hides monetary values, notes, and form while keeping % and month visible
  let sim_discreet = sim |> simulate.message(pfip_web.ToggleDiscreet)
  let discreet_html = view_html(sim_discreet)
  assert !string.contains(discreet_html, "15.000,00")
  assert !string.contains(discreet_html, "15000.00")
  assert !string.contains(discreet_html, "Mês regular com bônus zero")
  assert string.contains(discreet_html, "Valor oculto")
  assert string.contains(discreet_html, "Formulário oculto no modo discreto")
  assert string.contains(discreet_html, "40,00%")
  assert string.contains(discreet_html, "4,97%")
  assert string.contains(discreet_html, "2026-11")

  // Validation error preserves inputs
  let sim_invalid =
    sim
    |> simulate.message(pfip_web.CashflowMsg(cashflow.MonthInput("2026-99")))
    |> simulate.message(pfip_web.CashflowMsg(cashflow.IncomeInput("abc")))
    |> simulate.message(pfip_web.CashflowMsg(cashflow.SubmitForm))
  let invalid_html = view_html(sim_invalid)
  assert string.contains(
    invalid_html,
    "Informe o mês no formato AAAA-MM (ex.: 2026-12).",
  )
  assert string.contains(invalid_html, "2026-99")
  assert string.contains(invalid_html, "abc")

  // Valid submit -> server error preserves inputs -> retry succeeds & preserves saved month 2026-12
  let sim_err =
    sim
    |> simulate.message(pfip_web.CashflowMsg(cashflow.MonthInput("2026-12")))
    |> simulate.message(pfip_web.CashflowMsg(cashflow.IncomeInput("16000,00")))
    |> simulate.message(pfip_web.CashflowMsg(cashflow.ExpensesInput("9500,00")))
    |> simulate.message(
      pfip_web.CashflowMsg(cashflow.NotesInput("Décimo terceiro")),
    )
    |> simulate.message(pfip_web.CashflowMsg(cashflow.SubmitForm))
    |> simulate.message(
      pfip_web.CashflowMsg(
        cashflow.GotRecordResult(
          Error(ApiError("internal", "Erro temporário ao salvar.", 500)),
        ),
      ),
    )
  let err_html = view_html(sim_err)
  assert string.contains(err_html, "Erro temporário ao salvar.")
  assert string.contains(err_html, "2026-12")
  assert string.contains(err_html, "16000,00")
  assert string.contains(err_html, "Décimo terceiro")

  let saved_month =
    types.CashflowMonthView(
      month: "2026-12",
      income: "16000.00",
      expenses: "9500.00",
      extraordinary_income: "0.00",
      extraordinary_expenses: "0.00",
      savings: "6500.00",
      savings_rate_pct: Some("40.63"),
      net_contribution: "6000.00",
      difference: "500.00",
      passive_income: "480.00",
      notes: Some("Décimo terceiro"),
      updated_at: Some("2026-12-08T16:00:00Z"),
    )
  let sim_saved =
    sim_err
    |> simulate.message(pfip_web.CashflowMsg(cashflow.SubmitForm))
    |> simulate.message(
      pfip_web.CashflowMsg(
        cashflow.GotRecordResult(
          Ok(types.CashflowRecordResponse(
            cashflow: saved_month,
            dry_run: False,
            audit_id: Some(101),
          )),
        ),
      ),
    )
  assert simulate.model(sim_saved).current_route
    == route.Cashflow(month: Some("2026-12"))
  let saved_html = view_html(sim_saved)
  assert string.contains(
    saved_html,
    "Fluxo de caixa de 2026-12 salvo com sucesso (Auditoria #101).",
  )

  // SSE "policy" reloads CashflowPage
  let sim_sse =
    sim
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["policy"],
          actor: "ai:claude-code",
          at: "2026-12-08T16:05:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.CashflowPage(cf_after_sse) = simulate.model(sim_sse).page
  assert cf_after_sse.reloading == True
}

pub fn phase3_reports_safe_markdown_decisions_discreet_and_sse_test() {
  let report_summary =
    types.ReportSummary(
      id: 3,
      kind: "monthly_close",
      title: "Fechamento 2026-11",
      period: Some("2026-11"),
      created_by: "ai:claude-code",
      created_at: "2026-12-01T18:00:00Z",
    )
  let decision =
    types.DecisionRecord(
      id: 1,
      date: "2026-12-08",
      title: "Aporte de dezembro em Renda fixa",
      body: "Seguir simulação para reduzir desvio de **Renda fixa** com `contribution_simulate`.",
      context: types.JsonObject(
        dict.from_list([#("amount_brl", types.JsonString("10000.00"))]),
      ),
      report_id: Some(3),
      review_on: Some("2027-01-05"),
      created_by: "ai:claude-code",
      created_at: "2026-12-08T14:00:00Z",
    )
  let report_detail =
    types.ReportGetResponse(
      report: types.ReportRecord(
        id: 3,
        kind: "monthly_close",
        title: "Fechamento 2026-11",
        period: Some("2026-11"),
        body: "# Resumo Mensal\n\n## Pontos principais\n\n- Carteira **conferida** com `policy_get`\n- Texto malicioso: <script>alert('xss')</script>\n\n1. Revisar aportes\n2. Conferir reserva",
        data: types.JsonNull,
        created_by: "ai:claude-code",
        created_at: "2026-12-01T18:00:00Z",
      ),
      decisions: [decision],
    )

  let sim =
    simulate.start(
      pfip_web.app(),
      route.Reports(tab: "reports", kind: None, selected_id: Some(3)),
    )
    |> simulate.message(
      pfip_web.ReportsMsg(
        reports.GotReports(
          Ok(types.ReportListResponse([report_summary], types.PageInfo(None))),
        ),
      ),
    )
    |> simulate.message(
      pfip_web.ReportsMsg(reports.GotSelectedReport(Ok(report_detail))),
    )
    |> simulate.message(
      pfip_web.ReportsMsg(
        reports.GotDecisions(
          Ok(types.DecisionListResponse([decision], types.PageInfo(None))),
        ),
      ),
    )

  let html_str = view_html(sim)
  assert string.contains(html_str, "pfip-markdown-reader")
  assert string.contains(html_str, "<h1>Resumo Mensal</h1>")
  assert string.contains(html_str, "<h2>Pontos principais</h2>")
  assert string.contains(html_str, "<strong>conferida</strong>")
  assert string.contains(html_str, "<code>policy_get</code>")
  assert string.contains(html_str, "<ol>")
  assert string.contains(html_str, "Decisões vinculadas")
  // XSS verification: raw <script> tag MUST NEVER appear unescaped!
  assert !string.contains(html_str, "<script>")
  assert string.contains(html_str, "&lt;script&gt;alert(")

  // Discreet mode hides free-form report Markdown body and linked decision body
  let sim_discreet = sim |> simulate.message(pfip_web.ToggleDiscreet)
  let discreet_html = view_html(sim_discreet)
  assert string.contains(
    discreet_html,
    "Conteúdo do relatório oculto no modo discreto",
  )
  assert string.contains(
    discreet_html,
    "Corpo e contexto da decisão ocultos no modo discreto.",
  )
  assert !string.contains(discreet_html, "Resumo Mensal")
  assert !string.contains(discreet_html, "10000.00")

  // Switch to Decisions tab -> verify review date + linked report button -> click switches back
  let sim_dec =
    sim |> simulate.message(pfip_web.ReportsMsg(reports.SelectTab("decisions")))
  assert simulate.model(sim_dec).current_route
    == route.Reports(tab: "decisions", kind: None, selected_id: Some(3))
  let dec_html = view_html(sim_dec)
  assert string.contains(dec_html, "Aporte de dezembro em Renda fixa")
  assert string.contains(dec_html, "Revisão em 05/01/2027")
  assert string.contains(dec_html, "Abrir relatório #3")

  let sim_back =
    sim_dec
    |> simulate.message(pfip_web.ReportsMsg(reports.OpenLinkedReport(3)))
  assert simulate.model(sim_back).current_route
    == route.Reports(tab: "reports", kind: None, selected_id: Some(3))

  // SSE "reports" event triggers live reload on ReportsPage
  let sim_sse =
    sim
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["reports"],
          actor: "ai:claude-code",
          at: "2026-12-08T16:10:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.ReportsPage(rep_after_sse) = simulate.model(sim_sse).page
  assert rep_after_sse.reloading == True
}

pub fn phase3_overview_allocation_block_and_policy_sse_test() {
  let sim =
    simulate.start(pfip_web.app(), pfip_web.default_route())
    |> simulate.message(
      pfip_web.OverviewMsg(
        overview.GotNetWorthByClass(Ok(decode_networth_class())),
      ),
    )
    |> simulate.message(
      pfip_web.OverviewMsg(
        overview.GotAllocation(Ok(sample_phase3_allocation())),
      ),
    )

  let html_str = view_html(sim)
  assert string.contains(html_str, "Alocação e alvo")
  assert string.contains(html_str, "Abrir Alocação")
  assert string.contains(html_str, "2 classes fora da banda")
  assert string.contains(html_str, "Abaixo da banda")
  assert string.contains(html_str, "Acima da banda")
  assert string.contains(html_str, "pfip-alloc-bar")

  // Discreet mode hides deviation R$ while keeping % and statuses visible
  let sim_discreet = sim |> simulate.message(pfip_web.ToggleDiscreet)
  let discreet_html = view_html(sim_discreet)
  assert !string.contains(discreet_html, "10.000,00")
  assert string.contains(discreet_html, "50,00%")
  assert string.contains(discreet_html, "-10,00 p.p.")

  // SSE "policy" event triggers live reload on OverviewPage
  let sim_sse =
    sim
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["policy"],
          actor: "ai:claude-code",
          at: "2026-12-08T16:15:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.OverviewPage(ov_after_sse) = simulate.model(sim_sse).page
  assert ov_after_sse.reloading == True
}

// ---------------------------------------------------------------------------
// Phase 4 — Rentabilidade (`/performance`) and Proventos (`/income`)
// ---------------------------------------------------------------------------

fn decode_performance() -> types.PerformanceGetResponse {
  let assert Ok(data) =
    json.parse(
      fixture("performance_get.json"),
      types.performance_get_response_decoder(),
    )
  data
}

fn decode_networth_change() -> types.NetworthChangeResponse {
  let assert Ok(data) =
    json.parse(
      fixture("networth_change_get.json"),
      types.networth_change_response_decoder(),
    )
  data
}

fn decode_income() -> types.IncomeGetResponse {
  let assert Ok(data) =
    json.parse(fixture("income_get.json"), types.income_get_response_decoder())
  data
}

pub fn phase4_performance_screen_order_benchmarks_and_change_test() {
  let sim =
    simulate.start(pfip_web.app(), route.Performance(period: "12m"))
    |> simulate.message(
      pfip_web.PerformanceMsg(performance.GotPerformance(
        "12m",
        Ok(decode_performance()),
      )),
    )

  let html = view_html(sim)
  assert string.contains(html, "Rentabilidade")
  assert string.contains(html, "Carteira · 12 meses · 03/12/2026 a 07/12/2026")

  // Reading order: coverage → chart → periods → breakdown → change.
  let assert Ok(#(_, after_coverage)) =
    string.split_once(html, "Recorte e cobertura do histórico")
  let assert Ok(#(_, after_chart)) =
    string.split_once(after_coverage, "Carteira e referências")
  let assert Ok(#(_, after_periods)) =
    string.split_once(after_chart, "Desempenho por período")
  let assert Ok(#(_, after_breakdown)) =
    string.split_once(after_periods, "Recortes por classe e por conta")
  assert string.contains(after_breakdown, "Variação do patrimônio")

  // Headline numbers come formatted from the domain.
  assert string.contains(html, "Rentabilidade no período (TWR)")
  assert string.contains(html, "+0,59%")
  assert string.contains(html, "+R$ 162,90")
  assert string.contains(html, "R$ 18.651,60")
  assert string.contains(html, "Sem solução")

  // References: label, difference in p.p., unavailable note.
  assert string.contains(html, "Ibovespa")
  assert string.contains(html, "-0,91 p.p.")
  assert string.contains(html, "Nenhum mês inteiro de IPCA no período.")

  // Period table and breakdown.
  assert string.contains(html, "Desde o início")
  assert string.contains(html, "36 meses")
  assert string.contains(html, "FIIs e Fiagros")
  assert string.contains(html, "Posições sem valor")

  // Every warning from the domain is shown.
  assert string.contains(html, "data-code=\"incomplete_history\"")
  assert string.contains(html, "data-code=\"benchmark_unavailable\"")
  assert string.contains(html, "data-code=\"partial_valuation\"")

  // The decomposition is requested for the same window.
  let assert pfip_web.PerformancePage(m) = simulate.model(sim).page
  assert m.change == remote.Loading

  let sim_change =
    sim
    |> simulate.message(
      pfip_web.PerformanceMsg(performance.GotChange(
        "12m",
        Ok(decode_networth_change()),
      )),
    )
  let change_html = view_html(sim_change)
  assert string.contains(change_html, "Decomposição da variação")
  assert string.contains(change_html, "+R$ 18.037,90")
  assert string.contains(change_html, "+96,71%")
  assert string.contains(change_html, "posição(ões) sem valor no retrato")

  // Equivalent tables for both charts.
  let table_html =
    sim_change
    |> simulate.message(pfip_web.PerformanceMsg(performance.ToggleChartMode))
    |> simulate.message(pfip_web.PerformanceMsg(performance.ToggleWaterfallMode))
    |> view_html
  assert string.contains(
    table_html,
    "Carteira e referências — 12 meses (acumulado, %)",
  )
  assert string.contains(table_html, "+1,50%")
  assert string.contains(table_html, "Resultado dos ativos")
  assert string.contains(table_html, "+R$ 18.052,90")
  assert string.contains(table_html, "Patrimônio em 07/12/2026")

  // Discreet mode hides money and the waterfall, keeps percentages.
  let discreet_html =
    sim_change |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(discreet_html, "162,90")
  assert !string.contains(discreet_html, "18.037,90")
  assert !string.contains(discreet_html, "18052.9")
  assert string.contains(discreet_html, "+0,59%")
  assert string.contains(discreet_html, "Gráfico oculto no modo discreto")
}

pub fn phase4_performance_period_change_stale_answers_and_sse_test() {
  let sim =
    simulate.start(pfip_web.app(), route.Performance(period: "12m"))
    |> simulate.message(
      pfip_web.PerformanceMsg(performance.ChangePeriod("ytd")),
    )
  assert simulate.model(sim).current_route == route.Performance(period: "ytd")

  // A late answer for the previous period is ignored.
  let sim_stale =
    sim
    |> simulate.message(
      pfip_web.PerformanceMsg(performance.GotPerformance(
        "12m",
        Ok(decode_performance()),
      )),
    )
  let assert pfip_web.PerformancePage(stale) = simulate.model(sim_stale).page
  assert stale.period == "ytd"
  assert stale.performance == remote.Loading

  let sim_loaded =
    sim_stale
    |> simulate.message(
      pfip_web.PerformanceMsg(performance.GotPerformance(
        "ytd",
        Ok(decode_performance()),
      )),
    )
  assert string.contains(view_html(sim_loaded), "Carteira · Ano")

  // SSE `prices` reloads in place.
  let sim_sse =
    sim_loaded
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["prices"],
          actor: "routine:prices",
          at: "2026-12-08T18:00:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.PerformancePage(reloading) = simulate.model(sim_sse).page
  assert reloading.reloading == True

  // Errors are explained with a retry; 401 goes to login.
  let failed_html =
    sim
    |> simulate.message(
      pfip_web.PerformanceMsg(performance.GotPerformance(
        "ytd",
        Error(ApiError("validation_failed", "Período inválido.", 400)),
      )),
    )
    |> view_html
  assert string.contains(
    failed_html,
    "Não foi possível calcular a rentabilidade",
  )
  assert string.contains(failed_html, "Período inválido.")

  let sim_401 =
    sim
    |> simulate.message(
      pfip_web.PerformanceMsg(performance.GotPerformance(
        "ytd",
        Error(ApiError("unauthorized", "Sessão encerrada.", 401)),
      )),
    )
  assert simulate.model(sim_401).current_route == route.Login
}

pub fn phase4_income_screen_bars_tables_and_discreet_test() {
  let sim =
    simulate.start(pfip_web.app(), route.Income)
    |> simulate.message(
      pfip_web.IncomeMsg(income.GotIncome(Ok(decode_income()))),
    )

  let html = view_html(sim)
  assert string.contains(html, "Proventos")
  assert string.contains(html, "De 08/12/2025 a 07/12/2026")

  // Period and average first, then bars, then tables.
  let assert Ok(#(_, after_summary)) =
    string.split_once(html, "Período e média")
  let assert Ok(#(_, after_bars)) =
    string.split_once(after_summary, "Proventos por mês e tipo")
  assert string.contains(after_bars, "Por ativo e por classe")

  assert string.contains(html, "R$ 85,00")
  assert string.contains(html, "R$ 4,50")
  assert string.contains(html, "R$ 80,50")
  assert string.contains(html, "R$ 6,71")
  assert string.contains(html, "Média com baixa confiança")
  assert string.contains(html, "data-code=\"incomplete_history\"")

  // Tables by asset and class with both yield bases.
  assert string.contains(html, "ABCD3 · Companhia Exemplo ON")
  assert string.contains(html, "Ações Brasil")
  assert string.contains(html, "Sobre o custo")
  assert string.contains(html, "1,22%")
  assert string.contains(html, "0,74%")

  // The chart's equivalent table has the exact amounts by month and type.
  let table_html =
    sim
    |> simulate.message(pfip_web.IncomeMsg(income.ToggleChartMode))
    |> view_html
  assert string.contains(table_html, "11/2026")
  assert string.contains(table_html, "JCP")
  assert string.contains(table_html, "Rendimento de fundo")
  assert string.contains(table_html, "R$ 25,50")
  assert string.contains(table_html, "R$ 65,50")

  // Discreet mode hides amounts, keeps yields.
  let discreet_html =
    sim |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(discreet_html, "85,00")
  assert !string.contains(discreet_html, "65,50")
  assert !string.contains(discreet_html, "3325")
  assert string.contains(discreet_html, "1,22%")
  assert string.contains(discreet_html, "Gráfico oculto no modo discreto")

  // SSE `entries` reloads in place.
  let sim_sse =
    sim
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["entries"],
          actor: "ai:claude-code",
          at: "2026-12-08T18:00:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.IncomePage(reloading) = simulate.model(sim_sse).page
  assert reloading.reloading == True
}

// ---------------------------------------------------------------------------
// Phase 5: Alertas screen, Sistema routines and the bell
// ---------------------------------------------------------------------------

fn decode_alert_list() -> types.AlertListResponse {
  let assert Ok(data) =
    json.parse(fixture("alert_list.json"), types.alert_list_response_decoder())
  data
}

fn decode_alert_ack() -> types.AlertAckResponse {
  let assert Ok(data) =
    json.parse(fixture("alert_ack.json"), types.alert_ack_response_decoder())
  data
}

fn decode_routine_list() -> types.RoutineListResponse {
  let assert Ok(data) =
    json.parse(
      fixture("routine_list.json"),
      types.routine_list_response_decoder(),
    )
  data
}

fn decode_routine_run() -> types.RoutineRunResponse {
  let assert Ok(data) =
    json.parse(
      fixture("routine_run.json"),
      types.routine_run_response_decoder(),
    )
  data
}

fn alerts_sse(areas: List(String)) -> pfip_web.Msg {
  pfip_web.SseReceived(
    events.Changed(types.DashboardEvent(
      areas: areas,
      actor: "routine:drift_check",
      at: "2026-12-08T20:20:00Z",
      reload_all: False,
    )),
  )
}

pub fn phase5_alerts_screen_list_links_discreet_and_ack_test() {
  let start = route.Alerts(tab: "open", severity: None, kind: None)
  let sim =
    simulate.start(pfip_web.app(), start)
    |> simulate.message(
      pfip_web.AlertsMsg(alerts.GotAlerts(Ok(decode_alert_list()))),
    )
  let html = view_html(sim)

  // Header, tabs, filters and counts written out.
  assert string.contains(html, "Alertas")
  assert string.contains(html, ">Abertos<")
  assert string.contains(html, ">Histórico<")
  assert string.contains(html, "Todas as severidades")
  assert string.contains(html, "Desvio de alocação")
  assert string.contains(html, "1 urgente, 9 de atenção, 2 informativos")

  // The platform's order is kept: the urgent routine failure comes first.
  let assert Ok(#(before_drift, _)) =
    string.split_once(html, "A classe Exterior está acima da banda")
  assert string.contains(before_drift, "A rotina backup falhou")
  assert string.contains(html, "Urgente")
  assert string.contains(html, "Atenção")
  // 2026-12-07T12:00:00Z shown in America/Sao_Paulo (UTC-3).
  assert string.contains(html, "Desde 07/12/2026 09:00")

  // Subject links per the spec table.
  assert string.contains(html, "href=\"/system\"")
  assert string.contains(html, "href=\"/allocation\"")
  assert string.contains(html, "href=\"/assets/5?account_id=1\"")
  assert string.contains(html, "Abrir posição")

  // Money from `data`, formatted here and hidden in discreet mode.
  assert string.contains(html, "Valor: R$ 12.470,00")
  assert string.contains(html, "Diferença para o alvo: R$ 9.216,58")
  let discreet_html =
    sim |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(discreet_html, "12.470,00")
  assert !string.contains(discreet_html, "9.216,58")
  assert string.contains(discreet_html, "Valor oculto")
  assert string.contains(discreet_html, "Atual 57,49%")

  // Open alerts offer both actions.
  assert string.contains(html, "Marcar como visto")
  assert string.contains(html, "Dispensar")

  // Mark as seen: the dialog explains the effect, takes an optional reason.
  let assert [first, ..] = decode_alert_list().items
  let sim_modal =
    sim
    |> simulate.message(pfip_web.AlertsMsg(alerts.OpenAck(first, "seen")))
    |> simulate.message(
      pfip_web.AlertsMsg(alerts.AckReasonInput("Conferido no dashboard")),
    )
  let modal_html = view_html(sim_modal)
  assert string.contains(modal_html, "Marcar alerta como visto")
  assert string.contains(modal_html, "Motivo (opcional)")
  assert string.contains(modal_html, "trilha de auditoria")

  // An error keeps the dialog and the typed reason.
  let sim_error =
    sim_modal
    |> simulate.message(pfip_web.AlertsMsg(alerts.ConfirmAck))
    |> simulate.message(
      pfip_web.AlertsMsg(
        alerts.GotAckResult(
          Error(ApiError("not_found", "Alerta não encontrado: 7.", 404)),
        ),
      ),
    )
  let error_html = view_html(sim_error)
  assert string.contains(error_html, "Alerta não encontrado: 7.")
  assert string.contains(error_html, "Conferido no dashboard")

  // Success closes the dialog, says what happened and reloads the list.
  let sim_done =
    sim_modal
    |> simulate.message(pfip_web.AlertsMsg(alerts.ConfirmAck))
    |> simulate.message(
      pfip_web.AlertsMsg(alerts.GotAckResult(Ok(decode_alert_ack()))),
    )
  let done_html = view_html(sim_done)
  assert string.contains(
    done_html,
    "Alerta marcado como visto: A rotina backup falhou.",
  )
  assert !string.contains(done_html, "Motivo (opcional)")
  let assert pfip_web.AlertsPage(done_model) = simulate.model(sim_done).page
  assert done_model.reloading == True

  // A 401 on the list sends the person to the login screen.
  let sim_401 =
    sim
    |> simulate.message(
      pfip_web.AlertsMsg(
        alerts.GotAlerts(
          Error(ApiError("unauthorized", "Sessão encerrada.", 401)),
        ),
      ),
    )
  assert simulate.model(sim_401).current_route == route.Login
}

pub fn phase5_alerts_filters_tabs_url_and_sse_test() {
  let sim =
    simulate.start(
      pfip_web.app(),
      route.Alerts(tab: "open", severity: None, kind: None),
    )
    |> simulate.message(
      pfip_web.AlertsMsg(alerts.GotAlerts(Ok(decode_alert_list()))),
    )

  // Filters and tab live in the route.
  let sim_filtered =
    sim
    |> simulate.message(pfip_web.AlertsMsg(alerts.SetSeverity("urgent")))
    |> simulate.message(pfip_web.AlertsMsg(alerts.SetKind("routine_failed")))
  assert simulate.model(sim_filtered).current_route
    == route.Alerts(
      tab: "open",
      severity: Some("urgent"),
      kind: Some("routine_failed"),
    )
  let sim_history =
    sim_filtered
    |> simulate.message(pfip_web.AlertsMsg(alerts.SelectTab("history")))
  assert simulate.model(sim_history).current_route
    == route.Alerts(
      tab: "history",
      severity: Some("urgent"),
      kind: Some("routine_failed"),
    )
  assert alerts.tab_statuses("history") == ["dismissed", "resolved"]
  assert alerts.tab_statuses("open") == []

  // The history tab: an empty answer says so, without actions.
  let empty =
    types.AlertListResponse(
      items: [],
      counts: types.AlertCounts(urgent: 0, attention: 0, info: 0, total: 0),
      page: types.PageInfo(next_cursor: None),
    )
  let history_html =
    sim_history
    |> simulate.message(pfip_web.AlertsMsg(alerts.GotAlerts(Ok(empty))))
    |> view_html
  assert string.contains(history_html, "Nenhum alerta no histórico")
  assert !string.contains(history_html, "Marcar como visto")

  // SSE `alerts` reloads the screen in place; other areas do not.
  let assert pfip_web.AlertsPage(reloaded) =
    simulate.model(sim |> simulate.message(alerts_sse(["alerts"]))).page
  assert reloaded.reloading == True
  let assert pfip_web.AlertsPage(untouched) =
    simulate.model(sim |> simulate.message(alerts_sse(["prices"]))).page
  assert untouched.reloading == False
}

pub fn overview_income_and_liquidity_charts_test() {
  let income_data = decode_income()
  let liquidity =
    decode_fixture("liquidity_get.json", types.liquidity_get_response_decoder())
  let sim =
    simulate.start(pfip_web.app(), pfip_web.default_route())
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotIncome(Ok(income_data))),
    )
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotLiquidity(Ok(liquidity))),
    )
  let html = view_html(sim)
  assert string.contains(html, "Proventos por mês")
  assert string.contains(html, "Liquidez por prazo")
  assert string.contains(html, "R$ 80,50")
  assert string.contains(html, "R$ 6,71")
  assert string.contains(html, "R$ 21.689,50")
  assert string.contains(html, "href=\"/risk?dimension=liquidity\"")
  let tables =
    sim
    |> simulate.message(pfip_web.OverviewMsg(overview.ToggleIncomeMode))
    |> simulate.message(pfip_web.OverviewMsg(overview.ToggleLiquidityMode))
  let table_html = view_html(tables)
  assert string.contains(table_html, "Em poucos dias")
  assert string.contains(table_html, "46,44%")
  assert string.contains(table_html, "R$ 65,50")
  let hidden = tables |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(hidden, "21.689,50")
  assert !string.contains(hidden, "80,50")
  assert !string.contains(hidden, "65,50")
  let empty =
    sim
    |> simulate.message(
      pfip_web.OverviewMsg(
        overview.GotIncome(Ok(
          types.IncomeGetResponse(..income_data, by_month: []),
        )),
      ),
    )
    |> view_html
  assert string.contains(empty, "Nenhum provento no período")
  assert string.contains(empty, "Liquidez por prazo")
}

pub fn alerts_load_more_preserves_filter_and_ignores_stale_page_test() {
  let data = decode_alert_list()
  let first =
    types.AlertListResponse(
      ..data,
      items: list.take(data.items, 1),
      page: types.PageInfo(Some("next")),
    )
  let remaining =
    types.AlertListResponse(
      ..data,
      items: list.drop(data.items, 1),
      page: types.PageInfo(None),
    )
  let destination = route.Alerts("open", None, None)
  let sim =
    simulate.start(pfip_web.app(), destination)
    |> simulate.message(pfip_web.AlertsMsg(alerts.GotAlerts(Ok(first))))
  assert string.contains(view_html(sim), "Carregar mais")
  let loading = sim |> simulate.message(pfip_web.AlertsMsg(alerts.LoadMore))
  let more =
    pfip_web.AlertsMsg(alerts.GotMore(destination, "next", Ok(remaining)))
  let loaded = loading |> simulate.message(more)
  let assert pfip_web.AlertsPage(page) = simulate.model(loaded).page
  let assert remote.Loaded(all) = page.alerts
  assert all.items == data.items
  assert !string.contains(view_html(loaded), "Carregar mais")
  let filtered =
    loading
    |> simulate.message(pfip_web.AlertsMsg(alerts.SetSeverity("info")))
    |> simulate.message(more)
  let assert pfip_web.AlertsPage(changed) = simulate.model(filtered).page
  assert changed.alerts == remote.Loading
}

pub fn phase5_bell_counts_and_recent_alerts_test() {
  let data = decode_alert_list()
  let five =
    types.AlertListResponse(
      ..data,
      items: list.take(list.filter(data.items, fn(a) { a.status == "open" }), 5),
    )
  let sim =
    simulate.start(pfip_web.app(), pfip_web.default_route())
    |> simulate.message(pfip_web.GotGlobalAlerts(Ok(five)))
  let html = view_html(sim)
  assert string.contains(html, "12 alertas abertos")
  assert string.contains(html, "pfip-bell--critical")
  assert string.contains(html, "aria-controls=\"alert-preview\"")
  assert string.contains(html, "Alertas recentes")
  assert string.contains(html, "Ver todos os alertas")
  assert string.contains(html, "07/12/2026 09:00")
  assert string.contains(html, "A classe Exterior está acima da banda")
  assert string.contains(html, "href=\"/system#system-connections\"")
  assert !string.contains(html, "A classe Ações Brasil está abaixo da banda")
  assert !string.contains(html, "Marcar como visto")
  assert !string.contains(html, "pfip-overview-alerts")
  let assert Ok(#(header, body)) = string.split_once(html, "</header>")
  assert string.contains(header, "Alertas recentes")
  assert !string.contains(body, "A classe Exterior está acima da banda")
  let empty =
    types.AlertListResponse(
      ..data,
      items: [],
      counts: types.AlertCounts(0, 0, 0, 0),
    )
  let empty_html =
    sim |> simulate.message(pfip_web.GotGlobalAlerts(Ok(empty))) |> view_html
  assert string.contains(empty_html, "Nenhum alerta aberto.")
  let failed =
    sim
    |> simulate.message(
      pfip_web.GotGlobalAlerts(Error(ApiError("error", "Erro", 500))),
    )
    |> view_html
  assert string.contains(failed, "Não foi possível carregar os alertas.")
  // The bell updates independently of the portfolio.
  let assert pfip_web.OverviewPage(stable) =
    simulate.model(sim |> simulate.message(alerts_sse(["alerts"]))).page
  assert stable.reloading == False
  let assert pfip_web.OverviewPage(reloading) =
    simulate.model(sim |> simulate.message(alerts_sse(["risk"]))).page
  assert reloading.reloading == True

  // A 401 on the bell sends the person to the login screen.
  let sim_401 =
    sim
    |> simulate.message(
      pfip_web.GotGlobalAlerts(
        Error(ApiError("unauthorized", "Sessão encerrada.", 401)),
      ),
    )
  assert simulate.model(sim_401).current_route == route.Login
}

pub fn phase5_system_routines_block_and_run_now_test() {
  let sim =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(pfip_web.GotSession(Ok(decode_session())))
    |> simulate.message(
      pfip_web.SystemMsg(system.GotRoutines(Ok(decode_routine_list()))),
    )
  let html = view_html(sim)

  // Routines with Portuguese names, schedule, result, failing badge, error.
  assert string.contains(html, ">Rotinas<")
  assert string.contains(html, "Desvio de alocação")
  assert string.contains(html, "drift_check")
  assert string.contains(html, "Todo dia às 20:20")
  assert string.contains(html, "Domingo às 21:15")
  assert string.contains(html, "Dia 1 de cada mês às 08:00")
  // 2026-12-05T23:30:00Z shown in America/Sao_Paulo (UTC-3).
  assert string.contains(html, "Falhando desde 05/12/2026 20:30")
  assert string.contains(html, "Falha ao gravar o backup.")
  assert string.contains(html, "4 tentativas")
  assert string.contains(html, "Nunca executada")
  assert string.contains(html, "Executar agora")

  // Routines come after the classes and before the session block.
  let assert Ok(#(_, after_classes)) =
    string.split_once(html, "Classes de alocação")
  let assert Ok(#(between, _)) =
    string.split_once(after_classes, "Encerrar sessão")
  assert string.contains(between, ">Rotinas<")

  // Run now: buttons are disabled while it runs; the summary shows at the end.
  let sim_running =
    sim
    |> simulate.message(pfip_web.SystemMsg(system.RunRoutine("drift_check")))
  let running_html = view_html(sim_running)
  assert string.contains(running_html, "Executando…")
  let assert pfip_web.SystemPage(running_model) =
    simulate.model(sim_running).page
  assert running_model.running_routine == Some("drift_check")

  let sim_done =
    sim_running
    |> simulate.message(
      pfip_web.SystemMsg(system.GotRunResult(
        "drift_check",
        Ok(decode_routine_run()),
      )),
    )
  let done_html = view_html(sim_done)
  assert string.contains(done_html, "Desvio de alocação: execução concluída.")
  assert string.contains(done_html, "Resumo: Data de referência: 07/12/2026")
  assert string.contains(done_html, "Alertas criados: 0")
  assert string.contains(done_html, "Avaliou: sim")
  assert !string.contains(done_html, "as_of")
  assert !string.contains(done_html, "Executando…")

  // A refusal is shown with the platform's message and can be closed.
  let sim_refused =
    sim
    |> simulate.message(pfip_web.SystemMsg(system.RunRoutine("backup")))
    |> simulate.message(
      pfip_web.SystemMsg(system.GotRunResult(
        "backup",
        Error(ApiError("conflict", "A rotina backup já está em execução.", 409)),
      )),
    )
  let refused_html = view_html(sim_refused)
  assert string.contains(
    refused_html,
    "Backup: não foi possível executar agora.",
  )
  assert string.contains(refused_html, "A rotina backup já está em execução.")
  let closed_html =
    sim_refused
    |> simulate.message(pfip_web.SystemMsg(system.DismissRunResult))
    |> view_html
  assert !string.contains(closed_html, "não foi possível executar agora")

  // Labels for the schedule forms and an unknown one shown as is.
  assert system.schedule_label("weekdays 19:30") == "Dias úteis às 19:30"
  assert system.schedule_label("0 2 * * *") == "0 2 * * *"
  assert system.summary_text([#("created", "1"), #("resolved", "2")])
    == "Alertas criados: 1 · Resolvidos: 2"
  // An unknown key is shown as it came.
  assert system.summary_text([#("new_counter", "3")]) == "new_counter: 3"
}

// ---------------------------------------------------------------------------
// Phase 6 — Risco (`/risk`), Metas (`/goals`), Próximos vencimentos and the
// links of the risk alerts
// ---------------------------------------------------------------------------

fn decode_fixture(name: String, decoder) {
  let assert Ok(data) = json.parse(fixture(name), decoder)
  data
}

fn risk_loaded() -> simulate.Simulation(pfip_web.Model, pfip_web.Msg) {
  simulate.start(
    pfip_web.app(),
    route.Risk(dimension: "issuer", scope: "total"),
  )
  |> simulate.message(
    pfip_web.RiskMsg(risk.GotExposure(
      "issuer",
      "total",
      Ok(decode_fixture(
        "exposure_get.json",
        types.exposure_get_response_decoder(),
      )),
    )),
  )
  |> simulate.message(
    pfip_web.RiskMsg(
      risk.GotConcentration(
        Ok(decode_fixture(
          "concentration_get.json",
          types.concentration_get_response_decoder(),
        )),
      ),
    ),
  )
  |> simulate.message(
    pfip_web.RiskMsg(
      risk.GotLiquidity(
        Ok(decode_fixture(
          "liquidity_get.json",
          types.liquidity_get_response_decoder(),
        )),
      ),
    ),
  )
  |> simulate.message(
    pfip_web.RiskMsg(
      risk.GotStress(
        Ok(decode_fixture(
          "stress_test_run.json",
          types.stress_test_run_response_decoder(),
        )),
      ),
    ),
  )
  |> simulate.message(
    pfip_web.RiskMsg(
      risk.GotHistory(
        Ok(decode_fixture(
          "risk_history_get.json",
          types.risk_history_get_response_decoder(),
        )),
      ),
    ),
  )
}

pub fn phase6_risk_screen_sections_values_and_prompts_test() {
  let html = risk_loaded() |> view_html

  // Reading order: exposure, concentration, FGC, liquidity, stress, history.
  let assert Ok(#(_, rest)) = string.split_once(html, ">Exposição<")
  let assert Ok(#(_, rest)) = string.split_once(rest, ">Concentração<")
  let assert Ok(#(_, rest)) = string.split_once(rest, ">FGC<")
  let assert Ok(#(_, rest)) = string.split_once(rest, ">Liquidez<")
  let assert Ok(#(_, rest)) = string.split_once(rest, ">Estresse<")
  assert string.contains(rest, ">Histórico<")

  // Exposure by issuer, with the override marked.
  assert string.contains(html, "Exposição por emissor")
  assert string.contains(html, "Banco Horizonte (ajustado)")
  assert string.contains(html, "53,56%")

  // Concentration and the policy ceilings exceeded.
  assert string.contains(html, "0,2981")
  assert string.contains(html, "Excessos sobre os tetos da política")
  assert string.contains(html, "R$ 6.129,62")
  assert string.contains(html, "39,34%")

  // FGC by issuer group, with the rule and its check date.
  assert string.contains(html, "R$ 250.000,00")
  assert string.contains(html, "Regra conferida em 08/12/2026")
  assert string.contains(html, "R$ 10.012,40")

  // Liquidity, reserve and maturities.
  assert string.contains(html, "Reserva abaixo do mínimo")
  assert string.contains(html, "6 meses de despesa")
  assert string.contains(html, "R$ 54.600,00")
  assert string.contains(html, "12/2028")
  assert string.contains(html, "CDB Banco Horizonte 110% CDI · 03/12/2028")

  // Stress: one row per filled scenario; the empty ones with the AI request.
  assert string.contains(html, "Queda da bolsa e do dolar")
  assert string.contains(html, "Ações no Brasil −30%")
  assert string.contains(html, "Juros +2 p.p.")
  assert string.contains(html, "R$ 4.631,45")
  assert string.contains(html, "9,92%")
  assert string.contains(html, "Cenários sem percentuais")
  assert string.contains(html, "Queda forte de bolsa")
  assert string.contains(html, "Copiar pedido para a IA")
  let prompt =
    risk.empty_scenarios_prompt([
      "Queda forte de bolsa", "Disparada do dólar", "Queda do dólar",
      "Alta de juros", "Inverno cripto",
    ])
  assert string.contains(prompt, "stress_scenario_upsert")
  assert string.contains(prompt, "Não sugira números")

  // History without enough daily returns.
  assert string.contains(
    html,
    "Histórico insuficiente para: volatilidade, maior queda.",
  )
  assert string.contains(html, "01/2026")
}

pub fn phase6_risk_screen_discreet_hides_values_keeps_percentages_test() {
  let html =
    risk_loaded()
    |> simulate.message(pfip_web.ToggleDiscreet)
    |> view_html
  assert !string.contains(html, "4.631,45")
  assert !string.contains(html, "6.129,62")
  assert !string.contains(html, "54.600,00")
  assert !string.contains(html, "10.012,40")
  assert !string.contains(html, "25.012,40")
  assert !string.contains(html, "25012.40")
  assert string.contains(html, "9,92%")
  assert string.contains(html, "53,56%")
  assert string.contains(html, "39,34%")
}

pub fn phase6_risk_dimension_url_stale_reply_and_sse_test() {
  let sim =
    risk_loaded()
    |> simulate.message(pfip_web.RiskMsg(risk.ChangeDimension("currency")))
  let model = simulate.model(sim)
  assert model.current_route
    == route.Risk(dimension: "currency", scope: "total")
  let assert pfip_web.RiskPage(page) = model.page
  assert page.exposure == remote.Loading

  // A late reply for the previous dimension is dropped.
  let stale =
    sim
    |> simulate.message(
      pfip_web.RiskMsg(risk.GotExposure(
        "issuer",
        "total",
        Ok(decode_fixture(
          "exposure_get.json",
          types.exposure_get_response_decoder(),
        )),
      )),
    )
  let assert pfip_web.RiskPage(page) = simulate.model(stale).page
  assert page.exposure == remote.Loading

  let scoped =
    risk_loaded()
    |> simulate.message(pfip_web.RiskMsg(risk.ChangeScope("investable")))
  assert simulate.model(scoped).current_route
    == route.Risk(dimension: "issuer", scope: "investable")

  // SSE `risk` (a stress scenario changed) reloads in place.
  let sse =
    risk_loaded()
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["risk"],
          actor: "ai:claude-code",
          at: "2026-12-09T10:00:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.RiskPage(page) = simulate.model(sse).page
  assert page.reloading == True
  assert page.concentration != remote.Loading
}

fn decode_goal_list() -> types.GoalListResponse {
  decode_fixture("goal_list.json", types.goal_list_response_decoder())
}

fn decode_projection() -> types.ProjectionRunResponse {
  decode_fixture("projection_run.json", types.projection_run_response_decoder())
}

pub fn phase6_goals_screen_table_projection_and_assumptions_test() {
  let sim =
    simulate.start(pfip_web.app(), route.Goals)
    |> simulate.message(
      pfip_web.GoalsMsg(goals.GotGoals(Ok(decode_goal_list()))),
    )
    |> simulate.message(
      pfip_web.GoalsMsg(goals.GotProjection(True, Ok(decode_projection()))),
    )
  let html = view_html(sim)

  // Goals table: progress, dates per scenario, contribution and slack.
  assert string.contains(html, "Entrada do apartamento")
  assert string.contains(html, "Independência financeira")
  assert string.contains(html, "6,34%")
  assert string.contains(html, "07/12/2030")
  assert string.contains(html, "Base: 07/02/2042")
  assert string.contains(html, "Pessimista: 07/10/2044")
  assert string.contains(html, "R$ 8.704,40")
  assert string.contains(html, "134 meses de atraso")
  assert string.contains(html, "Chance de alcançar")

  // Projection: scenarios, the chart and the simulation.
  assert string.contains(html, "Premissas de cada cenário")
  assert string.contains(html, "5,10%")
  assert string.contains(html, "R$ 1.607,46")
  assert string.contains(html, "<pfip-chart")
  assert string.contains(html, "Simulação por sorteio (200 sorteios)")
  assert string.contains(html, "sem correlação entre elas")

  // Assumptions in view, with their source.
  assert string.contains(html, "Retorno real esperado · acoes_br")
  assert string.contains(html, ">6%<")
  assert string.contains(html, ">política<")
  assert string.contains(html, "Pessimista · Retorno real esperado · fiis")
  assert string.contains(html, "Valorização real dos bens")
  assert string.contains(html, "não definida")

  // The equivalent table has the dated points and the band.
  let table_html =
    sim
    |> simulate.message(pfip_web.GoalsMsg(goals.ToggleChartMode))
    |> view_html
  assert string.contains(table_html, "07/12/2027")
  assert string.contains(table_html, "R$ 53.055,04")
  assert string.contains(table_html, "R$ 49.424,43 a R$ 56.169,23")

  // Discreet mode hides amounts and the chart, keeps percentages.
  let discreet_html =
    sim |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(discreet_html, "8.704,40")
  assert !string.contains(discreet_html, "1.607,46")
  assert !string.contains(discreet_html, "53.055")
  assert string.contains(discreet_html, "Gráfico oculto no modo discreto")
  assert string.contains(discreet_html, "6,34%")
  assert string.contains(discreet_html, "5,10%")

  // SSE `goals` reloads in place.
  let sse =
    sim
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["goals"],
          actor: "ai:claude-code",
          at: "2026-12-09T10:00:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.GoalsPage(page) = simulate.model(sse).page
  assert page.reloading == True
}

pub fn phase6_goals_without_volatility_falls_back_and_explains_test() {
  let without_simulation =
    types.ProjectionRunResponse(..decode_projection(), simulation: None)
  let sim =
    simulate.start(pfip_web.app(), route.Goals)
    |> simulate.message(
      pfip_web.GoalsMsg(goals.GotGoals(Ok(decode_goal_list()))),
    )
    |> simulate.message(
      pfip_web.GoalsMsg(goals.GotProjection(
        True,
        Error(ApiError(
          code: "assumptions_missing",
          message: "A simulação pede o desvio padrão anual do retorno real das classes: fiis.",
          status: 422,
        )),
      )),
    )
  let assert pfip_web.GoalsPage(page) = simulate.model(sim).page
  assert page.projection == remote.Loading
  assert page.simulation_note != None

  let html =
    sim
    |> simulate.message(
      pfip_web.GoalsMsg(goals.GotProjection(False, Ok(without_simulation))),
    )
    |> view_html
  assert string.contains(html, "<pfip-chart")
  assert string.contains(html, "Sem simulação")
  assert string.contains(html, "classes: fiis")
  assert !string.contains(html, "Chance de alcançar")
  assert string.contains(goals.volatility_prompt, "expected_volatility")
}

pub fn phase6_goals_without_assumptions_explains_and_suggests_test() {
  let missing =
    ApiError(
      code: "assumptions_missing",
      message: "Falta o retorno real esperado das classes: acoes_br.",
      status: 422,
    )
  let html =
    simulate.start(pfip_web.app(), route.Goals)
    |> simulate.message(
      pfip_web.GoalsMsg(
        goals.GotGoals(Ok(
          types.GoalListResponse(..decode_goal_list(), items: []),
        )),
      ),
    )
    |> simulate.message(
      pfip_web.GoalsMsg(goals.GotProjection(True, Error(missing))),
    )
    |> simulate.message(
      pfip_web.GoalsMsg(goals.GotProjection(False, Error(missing))),
    )
    |> view_html
  assert string.contains(html, "Faltam premissas para projetar")
  assert string.contains(
    html,
    "Falta o retorno real esperado das classes: acoes_br.",
  )
  assert string.contains(html, "Nenhuma meta registrada")
  assert string.contains(goals.assumptions_prompt, "policy_set")
  assert string.contains(goals.goal_prompt, "goal_upsert")
  assert !string.contains(html, "<pfip-chart")
}

pub fn phase6_overview_lists_next_maturities_test() {
  let overview_data =
    decode_fixture("overview_get.json", types.overview_response_decoder())
  let with_maturity =
    types.OverviewResponse(..overview_data, next_maturities: [
      types.MaturityItem(
        account_id: 1,
        asset_id: 5,
        asset_name: "CDB Banco Horizonte 110% CDI",
        maturity_date: "2027-03-03",
        value_brl: "10012.40",
        matured: False,
      ),
    ])
  let start = simulate.start(pfip_web.app(), pfip_web.default_route())

  // Nothing maturing: no block.
  let empty_html =
    start
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotOverview(Ok(overview_data))),
    )
    |> view_html
  assert !string.contains(empty_html, "Próximos vencimentos")

  let sim =
    start
    |> simulate.message(
      pfip_web.OverviewMsg(overview.GotOverview(Ok(with_maturity))),
    )
  let html = view_html(sim)
  assert string.contains(html, "Próximos vencimentos")
  assert string.contains(html, "03/03/2027")
  assert string.contains(html, "CDB Banco Horizonte 110% CDI")
  assert string.contains(html, "R$ 10.012,40")
  assert string.contains(html, "href=\"/risk\"")

  let discreet_html =
    sim |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(discreet_html, "10.012,40")
}

pub fn phase6_risk_alert_subjects_open_risk_test() {
  assert alerts.subject_link(types.AlertSubject(
      kind: "issuer",
      reference: "banco horizonte",
      label: "Banco Horizonte",
    ))
    == Some(#("/risk?dimension=issuer", "Abrir risco"))
  assert alerts.subject_link(types.AlertSubject(
      kind: "institution",
      reference: "3",
      label: "Corretora Exemplo",
    ))
    == Some(#("/risk?dimension=institution", "Abrir risco"))
  assert alerts.subject_link(types.AlertSubject(
      kind: "portfolio",
      reference: "portfolio",
      label: "Carteira",
    ))
    == Some(#("/risk", "Abrir risco"))

  // The four risk kinds have labels and appear in the type filter.
  assert alerts.kind_label("concentration_limit")
    == "Concentração acima do teto"
  assert alerts.kind_label("fgc_limit") == "Acima do limite do FGC"
  assert alerts.kind_label("reserve_shortfall") == "Reserva insuficiente"
  assert alerts.kind_label("sharp_drop") == "Queda acentuada"
}

pub fn phase6_risk_incomplete_registrations_once_with_prompt_test() {
  let lca =
    types.RiskIncompleteItem(
      account_id: 2,
      asset_id: 8,
      asset_name: "LCA Exemplo 92% CDI",
      missing: "product",
    )
  let cdb =
    types.RiskIncompleteItem(
      account_id: 1,
      asset_id: 5,
      asset_name: "CDB Exemplo",
      missing: "issuer",
    )
  let exposure =
    types.ExposureGetResponse(
      ..decode_fixture(
        "exposure_get.json",
        types.exposure_get_response_decoder(),
      ),
      incomplete: [lca, cdb],
    )
  let concentration =
    types.ConcentrationGetResponse(
      ..decode_fixture(
        "concentration_get.json",
        types.concentration_get_response_decoder(),
      ),
      incomplete: [lca],
    )
  let html =
    risk_loaded()
    |> simulate.message(
      pfip_web.RiskMsg(risk.GotExposure("issuer", "total", Ok(exposure))),
    )
    |> simulate.message(
      pfip_web.RiskMsg(risk.GotConcentration(Ok(concentration))),
    )
    |> view_html
  let assert [_, _] = string.split(html, "Cadastro incompleto")
  assert string.contains(html, "LCA Exemplo 92% CDI (ativo 8): falta produto")
  assert string.contains(html, "CDB Exemplo (ativo 5): falta emissor")
  let prompt = risk.incomplete_prompt([lca, cdb])
  assert string.contains(prompt, "asset_upsert")
  assert string.contains(prompt, "LCA Exemplo 92% CDI (ativo 8): falta produto")
}

// ---------------------------------------------------------------------------
// Phase 7 — Impostos (`/tax`), the DARF alert and the tax estimate of the
// rebalance simulation
// ---------------------------------------------------------------------------

fn tax_month_fixture() -> types.TaxMonthResponse {
  decode_fixture("tax_month_get.json", types.tax_month_response_decoder())
}

fn tax_darfs_fixture() -> types.TaxDarfListResponse {
  decode_fixture("tax_darf_list.json", types.tax_darf_list_response_decoder())
}

fn tax_year_fixture() -> types.TaxYearResponse {
  decode_fixture("tax_year_get.json", types.tax_year_response_decoder())
}

fn tax_loaded() -> simulate.Simulation(pfip_web.Model, pfip_web.Msg) {
  simulate.start(pfip_web.app(), route.Tax(month: Some("2026-11"), year: None))
  |> simulate.message(
    pfip_web.TaxMsg(tax.GotDarfs(None, Ok(tax_darfs_fixture()))),
  )
  |> simulate.message(
    pfip_web.TaxMsg(tax.GotMonth("2026-11", Ok(tax_month_fixture()))),
  )
  |> simulate.message(
    pfip_web.TaxMsg(tax.GotYear(2026, Ok(tax_year_fixture()))),
  )
}

fn rules_unavailable_error(period: String) -> remote.ApiError {
  ApiError(
    code: "rules_unavailable",
    message: "Não há regras de imposto para "
      <> period
      <> ": a apuração começa em 2024-01-01. Para períodos anteriores, informe só o saldo de prejuízo com `tax_carryforward_set`.",
    status: 422,
  )
}

pub fn phase7_tax_screen_sections_values_and_prompts_test() {
  let html = tax_loaded() |> view_html
  // Código and Grupo e código are numeric columns: header and cells align.
  assert misaligned_headers(html) == []

  // Reading order: header, month, DARFs, losses, year.
  let assert Ok(#(header, rest)) =
    string.split_once(html, ">Apuração de 11/2026<")
  let assert Ok(#(month, rest)) = string.split_once(rest, ">DARFs<")
  let assert Ok(#(darfs, rest)) =
    string.split_once(rest, ">Prejuízos a compensar<")
  let assert Ok(#(losses, year)) = string.split_once(rest, ">Ano de 2026<")

  // Header: the rule set with its check date, the selectors and the notice.
  assert string.contains(header, ">Impostos<")
  assert string.contains(
    header,
    "Conjunto de regras br-2026-07, conferido em 09/12/2026.",
  )
  assert string.contains(header, "type=\"month\"")
  assert string.contains(header, "value=\"2026-11\"")
  assert string.contains(header, "value=\"2026\"")
  assert string.contains(header, "Apuração de apoio")

  // Month: one row per category, the IRRF and the operations.
  assert string.contains(month, "Bolsa, operações comuns")
  assert string.contains(month, "Ações")
  assert string.contains(month, "ETFs e BDRs")
  assert string.contains(month, "Bolsa, day trade")
  assert string.contains(month, "FIIs e Fiagros")
  assert string.contains(month, "Criptoativos")
  assert string.contains(month, "R$ 1.100,00")
  assert string.contains(month, "R$ 80,00")
  assert string.contains(month, "20,00%")
  assert string.contains(month, "R$ 16,00")
  assert string.contains(month, "R$ 20.000,00")
  assert string.contains(month, "R$ 35.000,00")
  assert string.contains(month, "Registrado nos lançamentos")
  assert string.contains(month, "Esperado pela regra, só informativo")
  assert string.contains(month, "1 operação no mês.")
  assert string.contains(month, "XPTO11")
  assert string.contains(month, "18/11/2026")
  assert string.contains(month, "R$ 1.020,00")

  // DARFs: period link, code, due date and status; the payment by the AI.
  assert string.contains(darfs, "href=\"/tax?month=2026-09\"")
  assert string.contains(darfs, "href=\"/tax?month=2026-11\"")
  assert string.contains(darfs, "6015")
  assert string.contains(darfs, "Renda variável na bolsa")
  assert string.contains(darfs, "30/12/2026")
  assert string.contains(darfs, "em 28/10/2026")
  assert string.contains(darfs, "A pagar")
  assert string.contains(darfs, ">Pago<")
  assert string.contains(darfs, "R$ 11,89")
  assert !string.contains(darfs, "Vencido")
  assert string.contains(darfs, "tax_payment_record")
  assert string.contains(darfs, "Copiar pedido para a IA")

  // Losses at the end of the month, without crypto, and the AI request.
  assert string.contains(losses, "Saldo de cada categoria no fim de 11/2026.")
  assert string.contains(losses, "FIIs e Fiagros")
  assert !string.contains(losses, "Criptoativos")
  assert string.contains(losses, "tax_carryforward_set")

  // Year: each block opens and closes; the empty optional ones are left out.
  assert string.contains(year, "<details")
  assert string.contains(year, "Bens e Direitos")
  assert string.contains(year, "03/01")
  assert string.contains(year, "07/99")
  assert string.contains(year, "Número em fonte secundária")
  assert string.contains(year, "R$ 3.325,00")
  assert string.contains(year, "Rendimentos isentos")
  assert string.contains(year, "R$ 55,00")
  assert string.contains(year, "Tributação exclusiva")
  assert string.contains(year, "Juros sobre capital próprio")
  assert string.contains(year, "R$ 4,50")
  assert string.contains(year, "Renda variável")
  assert string.contains(year, "09/2026")
  assert string.contains(year, "Exterior")
  assert string.contains(year, "Conferência das retenções")
  assert string.contains(year, "R$ 5,25")
  assert string.contains(year, "R$ 0,75")
  assert string.contains(year, "25/11/2026")
  assert string.contains(year, "Componentes do imposto mínimo")
  assert string.contains(year, "R$ 140,00")
  assert !string.contains(year, "Rendimentos a conferir")
  assert !string.contains(year, "come-cotas")

  // "A conferir" with the reason's text, next to the block and the item.
  assert string.contains(year, "A conferir")
  assert string.contains(year, "(Conta Internacional Exemplo)")
  assert string.contains(year, "(03/01, 04/02, 07/03, 07/99)")
  assert string.contains(year, "O nome do código foi conferido na Receita")

  // The screen only suggests the writes: no form posts them.
  assert !string.contains(html, "<form")
}

pub fn phase7_tax_screen_discreet_hides_money_keeps_rates_dates_and_status_test() {
  let html =
    tax_loaded()
    |> simulate.message(pfip_web.ToggleDiscreet)
    |> view_html
  assert !string.contains(html, "1.100,00")
  assert !string.contains(html, "1.020,00")
  assert !string.contains(html, "16,00")
  assert !string.contains(html, "11,89")
  assert !string.contains(html, "3.325,00")
  assert !string.contains(html, "55,00")
  assert !string.contains(html, "140,00")
  assert !string.contains(html, "0,75")
  assert string.contains(html, "Valor oculto")
  // Rates, dates and statuses stay.
  assert string.contains(html, "20,00%")
  assert string.contains(html, "15,00%")
  assert string.contains(html, "30/12/2026")
  assert string.contains(html, "A pagar")
  assert string.contains(html, "A conferir")
  // The payment request names periods and codes, never amounts.
  let prompt = tax.payment_prompt(tax_darfs_fixture().items)
  assert string.contains(prompt, "11/2026 (código 6015)")
  assert !string.contains(prompt, "16")
  assert !string.contains(prompt, "09/2026")
}

pub fn phase7_tax_overdue_darf_is_highlighted_test() {
  let darfs = tax_darfs_fixture()
  let assert [paid, due] = darfs.items
  let overdue =
    types.TaxDarfListResponse(..darfs, items: [
      paid,
      types.Darf(..due, overdue: True),
    ])
  let html =
    simulate.start(
      pfip_web.app(),
      route.Tax(month: Some("2026-11"), year: None),
    )
    |> simulate.message(pfip_web.TaxMsg(tax.GotDarfs(None, Ok(overdue))))
    |> view_html
  assert string.contains(html, "pfip-row--overdue")
  assert string.contains(html, "Vencido")
  assert string.contains(html, "multa e juros, que a plataforma não calcula")
}

pub fn phase7_tax_rules_unavailable_says_since_when_test() {
  let html =
    simulate.start(
      pfip_web.app(),
      route.Tax(month: Some("2023-12"), year: None),
    )
    |> simulate.message(
      pfip_web.TaxMsg(tax.GotMonth(
        "2023-12",
        Error(rules_unavailable_error("2023-12")),
      )),
    )
    |> simulate.message(
      pfip_web.TaxMsg(tax.GotYear(2023, Error(rules_unavailable_error("2023")))),
    )
    |> view_html
  assert string.contains(html, "Sem apuração para 12/2023")
  assert string.contains(
    html,
    "a apuração começa em 01/01/2024. Para períodos anteriores, informe só o saldo de prejuízo com tax_carryforward_set.",
  )
  assert !string.contains(html, "`")
  assert string.contains(html, "Sem relatório anual para 2023")
  assert !string.contains(html, "Não foi possível carregar a apuração do mês")
  assert !string.contains(html, "Não foi possível carregar a visão anual")
  assert tax.humanize_periods("para 2023-12: começa em 2024-01-01.")
    == "para 12/2023: começa em 01/01/2024."
}

pub fn phase7_tax_default_month_comes_from_the_platform_date_test() {
  let sim = simulate.start(pfip_web.app(), route.Tax(month: None, year: None))
  let assert pfip_web.TaxPage(page) = simulate.model(sim).page
  assert page.month == None
  assert page.darfs == remote.Loading

  let sim =
    sim
    |> simulate.message(
      pfip_web.TaxMsg(tax.GotDarfs(None, Ok(tax_darfs_fixture()))),
    )
  let model = simulate.model(sim)
  // `as_of` 2026-12-07: the screen opens on 2026-12 and keeps it in the URL.
  assert model.current_route == route.Tax(month: Some("2026-12"), year: None)
  let assert pfip_web.TaxPage(page) = model.page
  assert page.month == Some("2026-12")
  assert page.month_data == remote.Loading
  assert page.year_data == remote.Loading
  assert tax.effective_year(page) == Some(2026)
}

pub fn phase7_tax_selectors_url_stale_reply_and_sse_test() {
  let sim =
    tax_loaded()
    |> simulate.message(pfip_web.TaxMsg(tax.ChangeMonth("2026-10")))
  let model = simulate.model(sim)
  assert model.current_route == route.Tax(month: Some("2026-10"), year: None)
  let assert pfip_web.TaxPage(page) = model.page
  assert page.month_data == remote.Loading
  // Same year: the annual blocks and the DARFs stay.
  assert page.year_data != remote.Loading
  assert page.darfs != remote.Loading

  // A late reply for the previous month is dropped.
  let stale =
    sim
    |> simulate.message(
      pfip_web.TaxMsg(tax.GotMonth("2026-11", Ok(tax_month_fixture()))),
    )
  let assert pfip_web.TaxPage(page) = simulate.model(stale).page
  assert page.month_data == remote.Loading

  // An invalid month changes nothing.
  let invalid =
    tax_loaded()
    |> simulate.message(pfip_web.TaxMsg(tax.ChangeMonth("2026-13")))
  assert simulate.model(invalid).current_route
    == route.Tax(month: Some("2026-11"), year: None)

  // Another year reads the DARFs and the annual blocks of that year.
  let other_year =
    tax_loaded()
    |> simulate.message(pfip_web.TaxMsg(tax.ChangeYear("2025")))
  let model = simulate.model(other_year)
  assert model.current_route
    == route.Tax(month: Some("2026-11"), year: Some(2025))
  let assert pfip_web.TaxPage(page) = model.page
  assert page.darfs == remote.Loading
  assert page.year_data == remote.Loading
  assert page.month_data != remote.Loading

  // SSE `tax` (a payment or a carryforward recorded) reloads in place.
  let sse =
    tax_loaded()
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["tax"],
          actor: "ai:claude-code",
          at: "2026-12-09T10:00:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.TaxPage(page) = simulate.model(sse).page
  assert page.reloading == True
  assert page.month_data != remote.Loading

  // An unrelated area leaves the screen alone.
  let unrelated =
    tax_loaded()
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["goals"],
          actor: "ai:claude-code",
          at: "2026-12-09T10:00:00Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.TaxPage(page) = simulate.model(unrelated).page
  assert page.reloading == False
}

fn darf_alert() -> types.AlertItem {
  let raw =
    "{\"id\":31,\"kind\":\"darf_due\",\"severity\":\"attention\","
    <> "\"status\":\"open\",\"subject\":{\"kind\":\"month\","
    <> "\"ref\":\"2026-11\",\"label\":\"11/2026\"},"
    <> "\"title\":\"DARF de 11/2026 a pagar\",\"body\":\"Código 6015, vence em 30/12/2026.\","
    <> "\"data\":{\"period\":\"2026-11\",\"revenue_code\":\"6015\","
    <> "\"due_date\":\"2026-12-30\",\"days_left\":5,\"overdue\":false,"
    <> "\"total_brl\":\"16.00\",\"balance_brl\":\"16.00\"},"
    <> "\"created_at\":\"2026-12-25T12:00:00Z\"}"
  let assert Ok(alert) = json.parse(raw, types.alert_item_decoder())
  alert
}

pub fn phase7_darf_alert_opens_the_tax_screen_on_its_period_test() {
  let alert = darf_alert()
  assert alerts.alert_link(alert)
    == Some(#("/tax?month=2026-11", "Abrir impostos"))
  // Other month alerts still open Fluxo de caixa.
  assert alerts.alert_link(types.AlertItem(..alert, kind: "month_close"))
    == Some(#("/cashflow?month=2026-11", "Abrir fluxo de caixa"))
  assert alerts.kind_label("darf_due") == "DARF a pagar"
  assert list.key_find(alerts.kind_options, "darf_due") == Ok("DARF a pagar")

  let list_resp = decode_alert_list()
  let with_darf =
    types.AlertListResponse(..list_resp, items: [alert, ..list_resp.items])
  let sim =
    simulate.start(
      pfip_web.app(),
      route.Alerts(route.default_alerts_tab, None, None),
    )
    |> simulate.message(pfip_web.AlertsMsg(alerts.GotAlerts(Ok(with_darf))))
  let html = view_html(sim)
  assert string.contains(html, "href=\"/tax?month=2026-11\"")
  assert string.contains(html, "Abrir impostos")
  assert string.contains(html, "Saldo a pagar: R$ 16,00")
  let discreet_html =
    sim |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert string.contains(discreet_html, "Saldo a pagar: Valor oculto")
}

pub fn phase7_rebalance_shows_the_tax_estimate_per_class_test() {
  let fixture_sim =
    decode_fixture(
      "rebalance_simulate.json",
      types.rebalance_simulate_response_decoder(),
    )
  let start = fn(res: types.RebalanceSimulateResponse) {
    simulate.start(pfip_web.app(), route.Allocation)
    |> simulate.message(
      pfip_web.AllocationMsg(allocation.GotPolicy(Ok(sample_phase3_policy()))),
    )
    |> simulate.message(
      pfip_web.AllocationMsg(
        allocation.GotAllocation(Ok(sample_phase3_allocation())),
      ),
    )
    |> simulate.message(
      pfip_web.AllocationMsg(allocation.SelectRebalanceMode("to_target")),
    )
    |> simulate.message(pfip_web.AllocationMsg(
      allocation.SubmitRebalanceSimulation,
    ))
    |> simulate.message(
      pfip_web.AllocationMsg(allocation.GotRebalanceSimulation(Ok(res))),
    )
  }

  let sim = start(fixture_sim)
  let html = view_html(sim)
  assert string.contains(html, "Imposto estimado: R$ 188,55")
  assert string.contains(html, ">Imposto estimado<")
  assert string.contains(html, "R$ 25,58")
  assert string.contains(html, "R$ 162,97")
  assert string.contains(html, fixture_sim.tax_note)
  assert !string.contains(html, "Estimativa parcial")
  let discreet_html =
    sim |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(discreet_html, "188,55")
  assert !string.contains(discreet_html, "25,58")

  // A partial estimate names the sales left out, with the reason.
  let partial =
    types.RebalanceSimulateResponse(
      ..fixture_sim,
      tax_estimate_partial: True,
      tax_not_estimated: [
        types.TaxNotEstimatedItem(
          allocation_class_id: 0,
          asset_id: 9,
          asset_name: "Fundo Exemplo",
          account_id: 2,
          account_name: "Conta Exemplo",
          sale_brl: "40.00",
          reason: "Sem regra de imposto para esta classe de ativo.",
        ),
      ],
    )
  let partial_html = start(partial) |> view_html
  assert string.contains(partial_html, "Estimativa parcial")
  assert string.contains(partial_html, "Fundo Exemplo")
  assert string.contains(partial_html, "Conta Exemplo")
  assert string.contains(partial_html, "R$ 40,00")
  assert string.contains(
    partial_html,
    "Sem regra de imposto para esta classe de ativo.",
  )
}

// ---------------------------------------------------------------------------
// Phase 8 — Conferência na rede (account detail), Conexões (Sistema), the
// routine batch header, and the connection alerts
// ---------------------------------------------------------------------------

fn wallet_balances() -> types.WalletBalanceGetResponse {
  decode_fixture(
    "wallet_balance_get.json",
    types.wallet_balance_get_response_decoder(),
  )
}

fn connections_fixture() -> types.ConnectionListResponse {
  decode_fixture(
    "connection_list.json",
    types.connection_list_response_decoder(),
  )
}

/// `account_list.json` was captured before the connections existed; the
/// connected accounts of the fixtures are added with the same names and ids:
/// the wallet (4), the Coinbase account (5) and, Fase 9, the account linked
/// to a Meu Pluggy item (6).
fn accounts_with_connections() -> types.AccountListResponse {
  let base = decode_accounts()
  let assert [first, ..] = base.items
  let wallet =
    types.AccountItem(
      ..first,
      id: 4,
      name: "Carteira propria Exemplo",
      kind: "crypto_wallet",
      currency: "BRL",
      history_complete_since: None,
    )
  let coinbase =
    types.AccountItem(
      ..first,
      id: 5,
      name: "Coinbase Exemplo",
      kind: "crypto_exchange",
      currency: "BRL",
      history_complete_since: None,
    )
  let open_finance =
    types.AccountItem(
      ..first,
      id: 6,
      name: "Corretora Exemplo (Open Finance)",
      kind: "brokerage",
      currency: "BRL",
      history_complete_since: None,
    )
  types.AccountListResponse(
    ..base,
    items: list.append(base.items, [wallet, coinbase, open_finance]),
  )
}

fn account_detail_loaded(
  account_id: Int,
  conference: Result(types.WalletBalanceGetResponse, remote.ApiError),
) -> simulate.Simulation(pfip_web.Model, pfip_web.Msg) {
  simulate.start(
    pfip_web.app(),
    route.AccountDetail(account_id: account_id, tab: "positions"),
  )
  |> simulate.message(
    pfip_web.AccountDetailMsg(
      accounts.GotDetailAccounts(Ok(accounts_with_connections())),
    ),
  )
  |> simulate.message(
    pfip_web.AccountDetailMsg(
      accounts.GotDetailInstitutions(Ok(sample_institutions())),
    ),
  )
  |> simulate.message(
    pfip_web.AccountDetailMsg(accounts.GotDetailConference(conference)),
  )
}

fn account_detail_msg(msg: accounts.DetailMsg) -> pfip_web.Msg {
  pfip_web.AccountDetailMsg(msg)
}

pub fn phase8_wallet_block_table_expand_prompt_and_discreet_test() {
  let sim = account_detail_loaded(4, Ok(wallet_balances()))
  let html = view_html(sim)

  // The block comes between the account header and the tabs.
  let assert Ok(#(before_tabs, _)) = string.split_once(html, "Seções da conta")
  assert string.contains(before_tabs, ">Conferência na rede<")
  // Per asset: on the network, in the ledger, the difference and the status,
  // with the reading date in America/Sao_Paulo.
  assert string.contains(html, "Na rede")
  assert string.contains(html, "No registro")
  assert string.contains(html, "Diferença (rede − registro)")
  assert string.contains(
    html,
    "Leitura gravada pela rotina wallet_sync em 07/12/2026 09:00.",
  )
  assert string.contains(html, "Conferência por ativo na leitura de 07/12/2026")
  assert string.contains(html, ">1,25<")
  assert string.contains(html, ">1,2491<")
  assert string.contains(html, ">0,0009<")
  assert string.contains(html, ">500<")
  assert string.contains(html, "Diverge")
  assert string.contains(html, "Confere")
  // Read now warns before the call that the address leaves the machine.
  assert string.contains(html, "Ler agora")
  assert string.contains(
    html,
    "Consulta o provedor com o endereço da carteira.",
  )
  // `mismatch` suggests the request for the AI, with the platform's names.
  assert string.contains(
    html,
    "Explique a diferença de ETH na Carteira propria Exemplo",
  )
  assert !string.contains(html, "Explique a diferença de USDX")
  // The wallet has no routine batches block; that is the Coinbase account's.
  assert !string.contains(html, "Lotes criados pela rotina")

  // The quantities per network stay closed until the row is opened.
  assert !string.contains(html, "bloco 280000000")
  assert string.contains(html, "aria-expanded=\"false\"")
  let opened =
    sim
    |> simulate.message(account_detail_msg(accounts.ToggleConferenceAsset(7)))
  let opened_html = view_html(opened)
  assert string.contains(opened_html, "aria-expanded=\"true\"")
  assert string.contains(opened_html, "Quantidades por rede de Ether")
  assert string.contains(opened_html, ">Arbitrum<")
  assert string.contains(opened_html, ">Ethereum<")
  assert string.contains(opened_html, "bloco 280000000")
  assert string.contains(opened_html, ">0,25<")
  let closed =
    opened
    |> simulate.message(account_detail_msg(accounts.ToggleConferenceAsset(7)))
  assert !string.contains(view_html(closed), "bloco 280000000")

  // Only the browser can confirm that a clipboard write succeeded.
  let prompt = "Explique a diferença de ETH na Carteira propria Exemplo"
  let copying =
    opened
    |> simulate.message(
      account_detail_msg(accounts.Clipboard(clipboard.Copy(prompt, prompt))),
    )
  assert !string.contains(view_html(copying), "Pedido copiado")
  let copied =
    copying
    |> simulate.message(
      account_detail_msg(accounts.Clipboard(clipboard.Completed(1, True))),
    )
  assert string.contains(view_html(copied), "Pedido copiado")

  // The discreet mode hides every quantity, on the table and per network, and
  // keeps the statuses.
  let discreet_html =
    opened |> simulate.message(pfip_web.ToggleDiscreet) |> view_html
  assert !string.contains(discreet_html, ">1,25<")
  assert !string.contains(discreet_html, ">1,2491<")
  assert !string.contains(discreet_html, ">0,0009<")
  assert !string.contains(discreet_html, ">0,25<")
  assert !string.contains(discreet_html, ">500<")
  assert string.contains(discreet_html, "Diverge")
  assert string.contains(discreet_html, "Valor oculto")
}

pub fn phase8_read_now_shows_the_live_reading_without_storing_it_test() {
  let sim = account_detail_loaded(4, Ok(wallet_balances()))
  let reading = sim |> simulate.message(account_detail_msg(accounts.ReadNow))
  let assert pfip_web.AccountDetailPage(page) = simulate.model(reading).page
  assert page.live_reading == remote.Loading
  let reading_html = view_html(reading)
  assert string.contains(reading_html, "Lendo…")
  // The stored reading stays on screen while the provider answers.
  assert string.contains(
    reading_html,
    "Leitura gravada pela rotina wallet_sync",
  )

  // A live answer: the ETH balance now matches and nothing was stored.
  let stored = wallet_balances()
  let assert [wallet, ..] = stored.accounts
  let assert [eth, usdx] = wallet.assets
  let live_eth =
    types.WalletAssetBalance(
      ..eth,
      chain_quantity: Some("1.249100000000000000"),
      difference: Some("0.000000000000000000"),
      status: "match",
    )
  let live =
    types.WalletBalanceGetResponse(refreshed: True, accounts: [
      types.WalletAccountBalance(
        ..wallet,
        read_at: Some("2026-12-10T23:10:03Z"),
        assets: [live_eth, usdx],
      ),
    ])
  let arrived =
    reading
    |> simulate.message(account_detail_msg(accounts.GotLiveReading(Ok(live))))
  let live_html = view_html(arrived)
  assert string.contains(live_html, "Leitura feita agora, sem gravar.")
  assert string.contains(
    live_html,
    "A próxima execução da rotina wallet_sync grava a leitura e atualiza os alertas.",
  )
  assert string.contains(live_html, "Leitura feita agora, em 10/12/2026 20:10.")
  assert !string.contains(live_html, "Explique a diferença de ETH")
  assert !string.contains(live_html, "Diverge")
  assert string.contains(live_html, "Ver a leitura gravada")

  // Going back shows the stored reading again.
  let back_html =
    arrived
    |> simulate.message(account_detail_msg(accounts.ShowStoredReading))
    |> view_html
  assert string.contains(back_html, "Leitura gravada pela rotina wallet_sync")
  assert string.contains(back_html, "Diverge")
  assert !string.contains(back_html, "Leitura feita agora")

  // A refused read keeps the stored reading and says why.
  let failed_html =
    reading
    |> simulate.message(
      account_detail_msg(
        accounts.GotLiveReading(
          Error(ApiError("internal", "O provedor da rede não respondeu.", 500)),
        ),
      ),
    )
    |> view_html
  assert string.contains(failed_html, "Não foi possível ler agora.")
  assert string.contains(failed_html, "O provedor da rede não respondeu.")
  assert string.contains(failed_html, "A leitura gravada continua abaixo.")
  assert string.contains(failed_html, "Diverge")

  // A live update about connections reloads the block's data.
  let reloaded =
    sim
    |> simulate.message(
      pfip_web.SseReceived(
        events.Changed(types.DashboardEvent(
          areas: ["connections"],
          actor: "system:wallet_sync",
          at: "2026-12-10T23:10:05Z",
          reload_all: False,
        )),
      ),
    )
  let assert pfip_web.AccountDetailPage(reloaded_page) =
    simulate.model(reloaded).page
  assert reloaded_page.reloading == True
  assert string.contains(view_html(reloaded), "Atualizando")
}

pub fn phase8_coinbase_block_lists_only_the_routine_batches_test() {
  let assert [batch, ..] = decode_import_batches().items
  let routine_batch =
    types.ImportBatchRecord(
      ..batch,
      id: 3,
      status: "validated",
      importer: Some("coinbase_api"),
      created_by: "system:coinbase_sync",
    )
  let csv_batch =
    types.ImportBatchRecord(
      ..batch,
      id: 2,
      status: "committed",
      importer: Some("coinbase_csv"),
      created_by: "claude-code",
    )
  let sim =
    account_detail_loaded(5, Ok(wallet_balances()))
    |> simulate.message(
      account_detail_msg(
        accounts.GotDetailBatches(
          Ok(types.ImportBatchListResponse(
            items: [routine_batch, csv_batch],
            page: types.PageInfo(None),
          )),
        ),
      ),
    )
  let html = view_html(sim)
  assert string.contains(html, ">Conferência na rede<")
  assert string.contains(
    html,
    "Leitura gravada pela rotina coinbase_sync em 07/12/2026 09:00.",
  )
  assert string.contains(html, "Saldo de cada moeda lido na Coinbase")
  assert string.contains(html, "Consulta a Coinbase com a chave só de leitura.")
  assert !string.contains(
    html,
    "Consulta o provedor com o endereço da carteira",
  )
  // The batches the routine created, and only those.
  assert string.contains(html, "Lotes criados pela rotina coinbase_sync")
  assert string.contains(html, "href=\"/imports/3\"")
  assert string.contains(html, "Conferir lote")
  assert !string.contains(html, "href=\"/imports/2\"")
  // The balance read on the Coinbase account opens under the `coinbase` name.
  let opened_html =
    sim
    |> simulate.message(account_detail_msg(accounts.ToggleConferenceAsset(7)))
    |> view_html
  assert string.contains(opened_html, ">Coinbase<")

  // Without routine batches, the block says so.
  let none_html =
    account_detail_loaded(5, Ok(wallet_balances()))
    |> simulate.message(
      account_detail_msg(
        accounts.GotDetailBatches(
          Ok(types.ImportBatchListResponse(
            items: [csv_batch],
            page: types.PageInfo(None),
          )),
        ),
      ),
    )
    |> view_html
  assert string.contains(
    none_html,
    "Nenhum lote criado pela rotina coinbase_sync nesta conta.",
  )

  // The Documentos e lotes tab names the routine as the batch's author.
  let tab_html =
    sim
    |> simulate.message(account_detail_msg(accounts.SelectTab("documents")))
    |> view_html
  assert string.contains(tab_html, "Criado pela rotina coinbase_sync")
  assert string.contains(tab_html, "claude-code")
}

pub fn phase8_block_absent_without_connection_and_explicit_states_test() {
  // An account the platform does not list as connected has no block.
  let brokerage_html =
    account_detail_loaded(1, Ok(wallet_balances())) |> view_html
  assert !string.contains(brokerage_html, "Conferência na rede")
  let brokerage_failed_html =
    account_detail_loaded(
      1,
      Error(ApiError("internal", "Falha ao ler as conexões.", 500)),
    )
    |> view_html
  assert !string.contains(brokerage_failed_html, "Conferência na rede")
  // On a crypto account, a failure is explicit.
  let wallet_failed_html =
    account_detail_loaded(
      4,
      Error(ApiError("internal", "Falha ao ler as conexões.", 500)),
    )
    |> view_html
  assert string.contains(
    wallet_failed_html,
    "Não foi possível carregar a conferência na rede",
  )

  // No reading yet: the suggestion to run the routine, and where.
  let stored = wallet_balances()
  let assert [wallet, ..] = stored.accounts
  let unread =
    types.WalletBalanceGetResponse(refreshed: False, accounts: [
      types.WalletAccountBalance(
        ..wallet,
        read_at: None,
        assets: [],
        suggestion: Some("Rode a rotina wallet_sync com `routine_run`."),
      ),
    ])
  let unread_html = account_detail_loaded(4, Ok(unread)) |> view_html
  assert string.contains(unread_html, "Nenhuma leitura gravada")
  assert string.contains(
    unread_html,
    "A rotina wallet_sync grava a primeira leitura na próxima execução.",
  )
  assert string.contains(unread_html, "Abrir Sistema")
  assert string.contains(unread_html, "Ler agora")

  // Unreadable networks show the platform's reason, or the code in Portuguese.
  let sol =
    types.WalletAssetBalance(
      asset_id: 40,
      symbol: Some("SOL"),
      name: "Solana Exemplo",
      chain_quantity: None,
      ledger_quantity: "2",
      difference: None,
      status: "unreadable",
      networks: [],
      unreadable_networks: ["solana", "bitcoin"],
    )
  let unreadable =
    types.WalletBalanceGetResponse(refreshed: False, accounts: [
      types.WalletAccountBalance(..wallet, assets: [sol], unreadable: [
        types.WalletUnreadable(
          asset_id: 40,
          symbol: Some("SOL"),
          network: "solana",
          reason: "rate_limited",
          message: "O provedor da rede limitou as chamadas (HTTP 429).",
        ),
        types.WalletUnreadable(
          asset_id: 40,
          symbol: Some("SOL"),
          network: "bitcoin",
          reason: "budget_exhausted",
          message: "",
        ),
      ]),
    ])
  let unreadable_sim = account_detail_loaded(4, Ok(unreadable))
  let unreadable_html = view_html(unreadable_sim)
  assert string.contains(unreadable_html, "Sem leitura")
  assert string.contains(unreadable_html, "Sem conclusão")
  assert string.contains(unreadable_html, "Redes sem leitura")
  assert string.contains(unreadable_html, "SOL na Solana")
  assert string.contains(
    unreadable_html,
    "O provedor da rede limitou as chamadas (HTTP 429).",
  )
  assert string.contains(
    unreadable_html,
    "O orçamento mensal do provedor acabou.",
  )
  let opened_html =
    unreadable_sim
    |> simulate.message(account_detail_msg(accounts.ToggleConferenceAsset(40)))
    |> view_html
  assert string.contains(opened_html, "Quantidades por rede de Solana Exemplo")

  // The six statuses in Portuguese.
  assert list.map(
      [
        "match", "mismatch", "not_in_ledger", "not_on_chain", "unreadable",
        "not_tracked",
      ],
      common.wallet_status_label,
    )
    == [
      "Confere", "Diverge", "Só na rede", "Só no registro", "Sem leitura",
      "Não acompanhado",
    ]
}

pub fn phase8_system_connections_block_test() {
  let sim =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(pfip_web.GotSession(Ok(decode_session())))
    |> simulate.message(
      pfip_web.SystemMsg(system.GotRoutines(Ok(decode_routine_list()))),
    )
    |> simulate.message(
      pfip_web.SystemMsg(system.GotConnections(Ok(connections_fixture()))),
    )
  let html = view_html(sim)

  // After the routines and before the session block.
  let assert Ok(#(_, after_routines)) = string.split_once(html, ">Rotinas<")
  let assert Ok(#(between, _)) =
    string.split_once(after_routines, "Encerrar sessão")
  assert string.contains(between, ">Conexões<")

  // One row per connection, with what `connection_list` says.
  assert string.contains(html, "Carteira de autocustódia")
  assert string.contains(html, "Carteira propria Exemplo")
  assert string.contains(html, "href=\"/accounts/4\"")
  assert string.contains(html, "Configurada")
  assert string.contains(html, ">Ethereum<")
  assert string.contains(html, ">Arbitrum<")
  assert string.contains(html, ">Alchemy<")
  assert string.contains(html, "Ver: sim · Negociar: não · Transferir: não")
  assert string.contains(html, "Verificadas em 07/12/2026 09:00")
  assert string.contains(html, "Desligada")
  assert string.contains(html, "Ativos lidos: 2")
  assert string.contains(html, "Lote em conferência: 3")
  // A batch status in the summary is shown by its label, not its code.
  assert string.contains(html, "Situação do lote: Validado para confirmar")
  assert !string.contains(html, "Situação do lote: validated")
  assert string.contains(html, "Saldo diferente na rede: 1")
  assert string.contains(html, "Lote em conferência: 1")
  assert string.contains(html, "kind=wallet_mismatch")
  assert string.contains(html, "kind=batch_review")
  assert !string.contains(html, "Chave não é só de leitura")
  // Configuring is by the command line and the AI: the screen shows the commands.
  assert string.contains(html, "pfip secret set alchemy")
  assert string.contains(html, "pfip connect coinbase")
  assert string.contains(html, "pfip connect status")
  assert string.contains(html, "account_upsert")
  // The two routines have Portuguese names in Rotinas.
  assert string.contains(html, "Conferência da carteira na rede")
  assert string.contains(html, "Sincronização da Coinbase")

  // Not configured: the missing provider and the command that fixes it; a key
  // kept with no account marked; a provider configured with no wallet account.
  let raw =
    "{\"connections\":["
    <> "{\"kind\":\"wallet\",\"account_id\":12,\"account_name\":\"Carteira Exemplo\","
    <> "\"configured\":false,\"networks\":[{\"network\":\"bnb\",\"provider\":null}],"
    <> "\"last_run\":null,\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0}},"
    <> "{\"kind\":\"wallet\",\"account_id\":null,\"account_name\":null,"
    <> "\"configured\":true,\"networks\":[{\"network\":\"ethereum\",\"provider\":\"alchemy\"}],"
    <> "\"last_run\":null,\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0}},"
    <> "{\"kind\":\"coinbase\",\"account_id\":null,\"account_name\":null,"
    <> "\"configured\":true,\"networks\":[],"
    <> "\"permissions\":{\"can_view\":true,\"can_trade\":true,\"can_transfer\":false,"
    <> "\"checked_at\":\"2026-12-09T12:00:00Z\"},\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0}}]}"
  let assert Ok(unconfigured) =
    json.parse(raw, types.connection_list_response_decoder())
  let unconfigured_html =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(
      pfip_web.SystemMsg(system.GotConnections(Ok(unconfigured))),
    )
    |> view_html
  assert string.contains(unconfigured_html, "Não configurada")
  assert string.contains(unconfigured_html, "BNB Chain")
  assert string.contains(unconfigured_html, "Sem provedor")
  assert string.contains(
    unconfigured_html,
    "Chave guardada, sem conta marcada com sync",
  )
  assert string.contains(
    unconfigured_html,
    "Provedor configurado, sem carteira cadastrada",
  )
  assert string.contains(unconfigured_html, "Chave não é só de leitura")
  assert string.contains(unconfigured_html, "Nunca executada")
  assert string.contains(unconfigured_html, ">Nenhum<")

  // No connection at all, and a failure, are explicit.
  let empty_html =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(
      pfip_web.SystemMsg(
        system.GotConnections(Ok(types.ConnectionListResponse(connections: []))),
      ),
    )
    |> view_html
  assert string.contains(empty_html, "Nenhuma conexão")
  assert string.contains(empty_html, "pfip connect status")
  let failed_html =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(
      pfip_web.SystemMsg(
        system.GotConnections(
          Error(ApiError("internal", "Falha ao listar as conexões.", 500)),
        ),
      ),
    )
    |> view_html
  assert string.contains(failed_html, "Erro ao carregar as conexões")
}

pub fn phase8_connection_alerts_labels_filter_and_links_test() {
  let start = route.Alerts(tab: "open", severity: None, kind: None)
  let html =
    simulate.start(pfip_web.app(), start)
    |> simulate.message(
      pfip_web.AlertsMsg(alerts.GotAlerts(Ok(decode_alert_list()))),
    )
    |> view_html
  assert list.key_find(alerts.kind_options, "wallet_mismatch")
    == Ok("Saldo diferente na rede")
  assert list.key_find(alerts.kind_options, "batch_review")
    == Ok("Lote em conferência")
  // Both are in the type filter and on their rows.
  assert string.contains(html, "value=\"wallet_mismatch\"")
  assert string.contains(html, "value=\"batch_review\"")
  assert string.contains(
    html,
    "Saldo de ETH na Carteira propria Exemplo diferente do registro",
  )
  assert string.contains(html, "Lote da Coinbase aguardando conferência")
  // `wallet_mismatch` opens the account's detail; `batch_review`, the batch.
  assert string.contains(html, "href=\"/accounts/4\"")
  assert string.contains(html, "Abrir conferência na rede")
  assert string.contains(html, "href=\"/imports/3\"")
  assert string.contains(html, "Abrir lote")
}

pub fn phase8_routine_batch_header_names_the_routine_test() {
  let detail = decode_import_batch_detail()
  let routine_detail =
    types.ImportBatchDetailResponse(
      ..detail,
      batch: types.ImportBatchRecord(
        ..detail.batch,
        importer: Some("coinbase_api"),
        created_by: "system:coinbase_sync",
      ),
    )
  let html =
    simulate.start(pfip_web.app(), route.ImportBatchDetail(batch_id: 1))
    |> simulate.message(
      pfip_web.ImportBatchDetailMsg(imports.GotDetail(Ok(routine_detail))),
    )
    |> view_html
  assert string.contains(
    html,
    "Criado pela rotina coinbase_sync (Coinbase — API)",
  )
  assert !string.contains(html, "Criado por:")

  // A batch from a person or an AI keeps its author.
  let person_html =
    simulate.start(pfip_web.app(), route.ImportBatchDetail(batch_id: 1))
    |> simulate.message(
      pfip_web.ImportBatchDetailMsg(imports.GotDetail(Ok(detail))),
    )
    |> view_html
  assert string.contains(person_html, "Criado por: ")
  assert !string.contains(person_html, "Criado pela rotina")
  assert common.routine_author("system:coinbase_sync") == Some("coinbase_sync")
  assert common.routine_author("claude-code") == None
  assert common.routine_author("system:") == None
}

// ---------------------------------------------------------------------------
// Phase 9 — Open Finance: Conexões (Sistema), Conferência com a instituição
// (account detail), the routine's origin in Importações, and the
// `connection_attention` alerts
// ---------------------------------------------------------------------------

pub fn phase9_system_open_finance_block_test() {
  let sim =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(pfip_web.GotSession(Ok(decode_session())))
    |> simulate.message(
      pfip_web.SystemMsg(system.GotRoutines(Ok(decode_routine_list()))),
    )
    |> simulate.message(
      pfip_web.SystemMsg(system.GotConnections(Ok(connections_fixture()))),
    )
  let html = view_html(sim)

  // The section is the target of the connection alerts.
  assert string.contains(html, "id=\"system-connections\"")
  // The Open Finance has its own block, after the wallet and Coinbase table.
  let assert Ok(#(before_block, block)) =
    string.split_once(html, ">Open Finance (Meu Pluggy)<")
  assert string.contains(before_block, "Coinbase Exemplo")
  assert !string.contains(before_block, "Corretora Exemplo (Open Finance)")
  // The credential line: configured, no registration date, the payment check.
  assert string.contains(block, "Configurada")
  assert string.contains(
    block,
    "Data do cadastro não registrada. O segredo vale 180 dias.",
  )
  assert string.contains(block, "Sem consulta que confira")
  assert string.contains(
    block,
    "A API não tem consulta só de leitura que confira o pagamento; vale a confirmação por escrito da Pluggy.",
  )
  assert string.contains(block, "Conferida em 07/12/2026 09:00.")
  // The last run of the routine, with its summary in Portuguese.
  assert string.contains(
    block,
    "Última execução de Sincronização do Open Finance",
  )
  assert string.contains(
    block,
    "Conferência de pagamento: Sem consulta que confira",
  )
  assert string.contains(block, "Itens do Meu Pluggy: 1")
  assert string.contains(block, "Resultado: Concluída")
  // One row per linked account: the item, its last update and the consent
  // expiry, in São Paulo time, and what the routine did.
  assert string.contains(block, "Contas ligadas a um item do Meu Pluggy")
  assert string.contains(block, "href=\"/accounts/6\"")
  assert string.contains(block, "Corretora Exemplo (Open Finance)")
  assert string.contains(block, "Atualizado")
  assert string.contains(block, "Execução: Sucesso")
  assert string.contains(block, ">07/12/2026 06:00<")
  assert string.contains(block, ">27/12/2026<")
  assert string.contains(block, "Lido")
  assert string.contains(block, "Vista em 07/12/2026 09:00")
  assert string.contains(block, "Desligada")
  // The open alerts, with the connection ones.
  assert string.contains(block, "Atenção à conexão: 1")
  assert string.contains(block, "kind=connection_attention")
  assert string.contains(block, "Lote em conferência: 1")
  // The command that keeps the credential, and the routine's Portuguese name.
  assert string.contains(html, "pfip connect pluggy")
  assert string.contains(html, "Sincronização do Open Finance")
}

pub fn phase9_system_open_finance_credential_and_item_states_test() {
  // A credential no longer kept (only its registration date remains), one
  // account with an item in error, one not read yet. Never an item id.
  let raw =
    "{\"connections\":["
    <> "{\"kind\":\"pluggy\",\"account_id\":21,\"account_name\":\"Banco Ficticio\","
    <> "\"configured\":false,\"networks\":[],\"auto_commit\":true,"
    <> "\"pluggy\":{\"secret_registered_on\":\"2026-06-20\",\"secret_age_days\":173,"
    <> "\"payment_check\":\"payments_allowed\","
    <> "\"payment_checked_at\":\"2026-12-10T23:15:00Z\","
    <> "\"item\":{\"item_status\":\"LOGIN_ERROR\",\"execution_status\":null,"
    <> "\"error_code\":\"USER_AUTHORIZATION_EXPIRED\",\"last_updated_at\":null,"
    <> "\"consent_expires_at\":null,\"outcome\":\"attention\","
    <> "\"checked_at\":\"2026-12-10T23:15:01Z\"}},"
    <> "\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0,\"connection_attention\":2}},"
    <> "{\"kind\":\"pluggy\",\"account_id\":22,\"account_name\":\"Corretora Ficticia\","
    <> "\"configured\":false,\"networks\":[],\"auto_commit\":false,"
    <> "\"pluggy\":{\"secret_registered_on\":\"2026-06-20\",\"secret_age_days\":173,"
    <> "\"payment_check\":\"payments_allowed\","
    <> "\"payment_checked_at\":\"2026-12-10T23:15:00Z\",\"item\":null},"
    <> "\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0,\"connection_attention\":1}}]}"
  let assert Ok(resp) =
    json.parse(raw, types.connection_list_response_decoder())
  let html =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(pfip_web.SystemMsg(system.GotConnections(Ok(resp))))
    |> view_html
  // Only the Open Finance: no wallet and Coinbase table, no "no connection".
  assert !string.contains(html, "Nenhuma conexão")
  assert !string.contains(html, "Redes e provedores")
  assert string.contains(html, "Não configurada")
  assert string.contains(html, "pfip connect pluggy")
  assert string.contains(
    html,
    "Cadastrada em 20/06/2026, há 173 dias. O segredo vale 180 dias.",
  )
  assert string.contains(html, "Pagamento habilitado")
  assert string.contains(
    html,
    "A aplicação pode iniciar pagamento: a credencial fica barrada e a rotina não lê nada.",
  )
  assert string.contains(html, "Nunca executada")
  // The item in error, with its code; the item not read yet.
  assert string.contains(html, "Erro de acesso à instituição")
  assert string.contains(html, "Código do erro: USER_AUTHORIZATION_EXPIRED")
  assert string.contains(html, "Precisa de ação no Meu Pluggy")
  assert string.contains(html, "Ainda não lido pela rotina.")
  assert string.contains(html, "Ligada")
  assert string.contains(html, "Atenção à conexão: 2")
  assert !string.contains(html, "7c4f0b6e")

  // The credential kept with no linked account: the hint to link one, and the
  // credential's own alert on the credential line.
  let credential_raw =
    "{\"connections\":[{\"kind\":\"pluggy\",\"account_id\":null,"
    <> "\"account_name\":null,\"configured\":true,\"networks\":[],"
    <> "\"pluggy\":{\"secret_registered_on\":\"2026-12-01\",\"secret_age_days\":1,"
    <> "\"payment_check\":\"payments_not_allowed\","
    <> "\"payment_checked_at\":\"2026-12-01T12:00:00Z\",\"item\":null},"
    <> "\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0,\"connection_attention\":1}}]}"
  let assert Ok(credential_only) =
    json.parse(credential_raw, types.connection_list_response_decoder())
  let credential_html =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(
      pfip_web.SystemMsg(system.GotConnections(Ok(credential_only))),
    )
    |> view_html
  assert string.contains(credential_html, "Configurada")
  assert string.contains(credential_html, "Cadastrada em 01/12/2026, há 1 dia.")
  assert string.contains(credential_html, "Sem iniciação de pagamento")
  assert string.contains(
    credential_html,
    "Nenhuma conta ligada a um item do Meu Pluggy.",
  )
  assert string.contains(credential_html, "Atenção à conexão: 1")
  assert !string.contains(
    credential_html,
    "Contas ligadas a um item do Meu Pluggy",
  )

  // The labels of the codes the platform sends.
  assert list.map(
      [
        "read", "partial", "waiting", "attention", "error", "error_transient",
        "budget_exhausted",
      ],
      system.pluggy_outcome_label,
    )
    == [
      "Lido", "Leitura parcial", "Aguardando o Meu Pluggy atualizar",
      "Precisa de ação no Meu Pluggy", "Erro na leitura",
      "Falha passageira: tenta de novo na próxima execução",
      "Teto mensal de chamadas atingido",
    ]
  assert system.routine_label("pluggy_sync") == "Sincronização do Open Finance"
}

pub fn phase9_open_finance_conference_block_without_read_now_test() {
  let assert [batch, ..] = decode_import_batches().items
  let routine_batch =
    types.ImportBatchRecord(
      ..batch,
      id: 4,
      status: "validated",
      importer: Some("pluggy_api"),
      created_by: "system:pluggy_sync",
    )
  let sim =
    account_detail_loaded(6, Ok(wallet_balances()))
    |> simulate.message(
      account_detail_msg(
        accounts.GotDetailBatches(
          Ok(types.ImportBatchListResponse(
            items: [routine_batch],
            page: types.PageInfo(None),
          )),
        ),
      ),
    )
  let html = view_html(sim)
  // The block of the institution, before the tabs, without Ler agora.
  let assert Ok(#(before_tabs, _)) = string.split_once(html, "Seções da conta")
  assert string.contains(before_tabs, ">Conferência com a instituição<")
  assert !string.contains(html, "Conferência na rede")
  assert !string.contains(html, "Ler agora")
  assert !string.contains(html, "Consulta o provedor")
  assert string.contains(html, "O item do Meu Pluggy não se lê sob demanda.")
  assert string.contains(html, "Sincronização do Open Finance (pluggy_sync)")
  assert string.contains(html, "href=\"/system\"")
  // The stored reading, dated by the item's last update.
  assert string.contains(
    html,
    "Leitura gravada pela rotina pluggy_sync, com os dados que o Meu Pluggy atualizou em 07/12/2026 06:00.",
  )
  assert string.contains(html, "Na instituição")
  assert string.contains(html, "Diferença (instituição − registro)")
  assert string.contains(html, "EXPL3")
  assert string.contains(html, "Confere")
  // The routine's batches.
  assert string.contains(html, "Lotes criados pela rotina pluggy_sync")
  assert string.contains(html, "href=\"/imports/4\"")
  // The quantity read at the institution opens under its name.
  let opened_html =
    sim
    |> simulate.message(account_detail_msg(accounts.ToggleConferenceAsset(6)))
    |> view_html
  assert string.contains(opened_html, "Instituição (Open Finance)")
  assert string.contains(opened_html, "Quantidade na instituição de Exemplo ON")
  // A stray ReadNow does nothing: the item is not read on demand.
  let read = sim |> simulate.message(account_detail_msg(accounts.ReadNow))
  let assert pfip_web.AccountDetailPage(page) = simulate.model(read).page
  assert page.live_reading == remote.NotAsked
  // The Documentos e lotes tab names the routine.
  let tab_html =
    sim
    |> simulate.message(account_detail_msg(accounts.SelectTab("documents")))
    |> view_html
  assert string.contains(tab_html, "Rotina do Open Finance")

  // An asset that does not appear at the institution, and no reading yet.
  let stored = wallet_balances()
  let assert [_, _, open_finance] = stored.accounts
  let assert [stock] = open_finance.assets
  let missing =
    types.WalletBalanceGetResponse(refreshed: False, accounts: [
      types.WalletAccountBalance(..open_finance, assets: [
        types.WalletAssetBalance(
          ..stock,
          chain_quantity: Some("0"),
          difference: Some("-10"),
          status: "not_on_chain",
          networks: [],
        ),
      ]),
    ])
  let missing_html = account_detail_loaded(6, Ok(missing)) |> view_html
  assert string.contains(missing_html, "Não aparece na instituição")
  assert !string.contains(missing_html, "Só no registro")
  let unread =
    types.WalletBalanceGetResponse(refreshed: False, accounts: [
      types.WalletAccountBalance(
        ..open_finance,
        read_at: None,
        assets: [],
        suggestion: Some("Rode a rotina pluggy_sync com `routine_run`."),
      ),
    ])
  let unread_html = account_detail_loaded(6, Ok(unread)) |> view_html
  assert string.contains(unread_html, "Nenhuma leitura gravada")
  assert string.contains(
    unread_html,
    "A rotina pluggy_sync grava a primeira leitura na próxima execução.",
  )
  assert !string.contains(unread_html, "Ler agora")
  // On the wallet the labels of the network stay.
  assert common.reading_status_label("wallet_sync", "not_on_chain")
    == "Só no registro"
  assert common.reading_status_label("pluggy_sync", "not_on_chain")
    == "Não aparece na instituição"
  assert common.network_label("pluggy") == "Instituição (Open Finance)"
}

pub fn phase9_open_finance_routine_origin_in_imports_test() {
  let assert [batch, ..] = decode_import_batches().items
  let pluggy_batch =
    types.ImportBatchRecord(
      ..batch,
      id: 4,
      importer: Some("pluggy_api"),
      created_by: "system:pluggy_sync",
    )
  let coinbase_batch =
    types.ImportBatchRecord(
      ..batch,
      id: 3,
      importer: Some("coinbase_api"),
      created_by: "system:coinbase_sync",
    )
  let html =
    simulate.start(pfip_web.app(), route.Imports(status: None))
    |> simulate.message(
      pfip_web.ImportsListMsg(imports.GotDocuments(Ok(decode_documents()))),
    )
    |> simulate.message(
      pfip_web.ImportsListMsg(
        imports.GotBatches(
          Ok(types.ImportBatchListResponse(
            items: [pluggy_batch, coinbase_batch],
            page: types.PageInfo(None),
          )),
        ),
      ),
    )
    |> view_html
  assert string.contains(html, ">Rotina do Open Finance<")
  assert string.contains(html, ">Coinbase — API<")
  assert common.importer_label("pluggy_api") == "Open Finance — API"
  assert common.batch_routine_origin("system:pluggy_sync")
    == Some("Rotina do Open Finance")
  assert common.batch_routine_origin("system:coinbase_sync") == None

  // The batch header names the routine and the importer.
  let detail = decode_import_batch_detail()
  let routine_detail =
    types.ImportBatchDetailResponse(
      ..detail,
      batch: types.ImportBatchRecord(
        ..detail.batch,
        importer: Some("pluggy_api"),
        created_by: "system:pluggy_sync",
      ),
    )
  let detail_html =
    simulate.start(pfip_web.app(), route.ImportBatchDetail(batch_id: 1))
    |> simulate.message(
      pfip_web.ImportBatchDetailMsg(imports.GotDetail(Ok(routine_detail))),
    )
    |> view_html
  assert string.contains(
    detail_html,
    "Rotina do Open Finance (Open Finance — API)",
  )
}

pub fn phase9_connection_attention_alerts_labels_and_links_test() {
  let start = route.Alerts(tab: "open", severity: None, kind: None)
  let list_resp = decode_alert_list()
  let html =
    simulate.start(pfip_web.app(), start)
    |> simulate.message(pfip_web.AlertsMsg(alerts.GotAlerts(Ok(list_resp))))
    |> view_html
  // The kind in the filter and on its row, with the reason's label.
  assert list.key_find(alerts.kind_options, "connection_attention")
    == Ok("Atenção à conexão")
  assert string.contains(html, "value=\"connection_attention\"")
  assert string.contains(
    html,
    "Autorização da Corretora Exemplo (Open Finance) no Open Finance perto de vencer",
  )
  assert string.contains(html, "Autorização perto de vencer")
  // The subject is the linked account; the link goes to Sistema → Conexões.
  assert string.contains(html, "Conta ligada: ")
  assert string.contains(html, "href=\"/accounts/6\"")
  assert string.contains(html, "href=\"/system#system-connections\"")
  assert string.contains(html, "Abrir Conexões em Sistema")
  // The Open Finance batch in review opens its batch.
  assert string.contains(html, "Lote do Open Finance aguardando conferência")
  assert string.contains(html, "href=\"/imports/4\"")

  // The secret alert has no account: its subject is the credential.
  let assert Ok(attention) =
    list.find(list_resp.items, fn(a) { a.kind == "connection_attention" })
  let secret =
    types.AlertItem(
      ..attention,
      id: 30,
      severity: "urgent",
      subject: types.AlertSubject(
        kind: "system",
        reference: "pluggy",
        label: "Conexão com a Pluggy",
      ),
      title: "Segredo da Pluggy perto de vencer",
      body: "O segredo do cliente da Pluggy foi guardado há 176 dias e vale 180.",
      reason: Some("secret_expiring"),
    )
  let secret_html =
    simulate.start(pfip_web.app(), start)
    |> simulate.message(
      pfip_web.AlertsMsg(
        alerts.GotAlerts(Ok(
          types.AlertListResponse(..list_resp, items: [secret]),
        )),
      ),
    )
    |> view_html
  assert string.contains(
    secret_html,
    "Conexão com a Pluggy: a credencial, sem conta ligada.",
  )
  assert string.contains(secret_html, "Segredo da Pluggy perto de vencer")
  assert !string.contains(secret_html, "Conta ligada: ")
  assert !string.contains(secret_html, "href=\"/accounts/")
  assert string.contains(secret_html, "href=\"/system#system-connections\"")
  assert alerts.alert_link(secret)
    == Some(#("/system#system-connections", "Abrir Conexões em Sistema"))

  // Every reason in Portuguese.
  assert list.map(
      ["consent_expiring", "item_error", "stale_item", "secret_expiring"],
      alerts.connection_reason_label,
    )
    == [
      "Autorização perto de vencer", "Conexão com erro no Meu Pluggy",
      "Dados parados no Meu Pluggy", "Segredo da Pluggy perto de vencer",
    ]
}

/// Fase 9, section 2.12: Sistema → Conexões lists the investments the routine
/// found no asset for, by account, with the hint to link them through the AI;
/// the conference block labels the new unreadable reason.
pub fn phase9_unresolved_investments_are_listed_test() {
  let raw =
    "{\"connections\":[{\"kind\":\"pluggy\",\"account_id\":21,"
    <> "\"account_name\":\"Banco Ficticio\",\"configured\":true,\"networks\":[],"
    <> "\"auto_commit\":false,"
    <> "\"pluggy\":{\"payment_check\":\"no_check\","
    <> "\"item\":{\"item_status\":\"UPDATED\",\"outcome\":\"read\","
    <> "\"checked_at\":\"2026-12-10T23:15:01Z\","
    <> "\"unresolved_investments\":[{\"investment_id\":\"7c4f0b6e-0000-4000-8000-0000000000a1\","
    <> "\"name\":\"Tesouro IPCA+ 2029\",\"kind\":\"treasury\","
    <> "\"maturity_date\":\"2029-05-15\",\"issuer\":\"Tesouro Nacional\"}]}},"
    <> "\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0,\"connection_attention\":0}}]}"
  let assert Ok(resp) =
    json.parse(raw, types.connection_list_response_decoder())
  let html =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(pfip_web.SystemMsg(system.GotConnections(Ok(resp))))
    |> view_html
  assert string.contains(html, "Investimentos sem ativo")
  assert string.contains(html, "Tesouro IPCA+ 2029")
  assert string.contains(html, "vence em 15/05/2029")
  assert string.contains(html, "emissor Tesouro Nacional")
  assert string.contains(html, "Peça à IA para ligar cada um ao ativo certo.")
  assert !string.contains(html, "7c4f0b6e-0000-4000-8000-0000000000a1")

  // Nothing to link: no block.
  let linked_raw =
    string.replace(raw, "\"unresolved_investments\":[{", "\"x\":[{")
  let assert Ok(linked) =
    json.parse(linked_raw, types.connection_list_response_decoder())
  let linked_html =
    simulate.start(pfip_web.app(), route.System)
    |> simulate.message(pfip_web.SystemMsg(system.GotConnections(Ok(linked))))
    |> view_html
  assert !string.contains(linked_html, "Investimentos sem ativo")

  assert string.starts_with(
    common.chain_read_failure_label("unresolved_investment"),
    "A instituição mostra um investimento desta classe ainda sem ativo",
  )
}

// ---------------------------------------------------------------------------
// Opaque glass follows the model
// ---------------------------------------------------------------------------

pub fn glass_is_solid_follows_preference_system_and_document_test() {
  let model =
    simulate.model(simulate.start(pfip_web.app(), pfip_web.default_route()))
  let base =
    pfip_web.Model(
      ..model,
      reduced_transparency: False,
      system_solid_glass: False,
      discreet: False,
    )
  assert !pfip_web.glass_is_solid(base)
  assert pfip_web.glass_is_solid(
    pfip_web.Model(..base, reduced_transparency: True),
  )
  assert pfip_web.glass_is_solid(
    pfip_web.Model(..base, system_solid_glass: True),
  )
  assert pfip_web.glass_is_solid(
    pfip_web.Model(..base, current_route: route.ImportBatchDetail(7)),
  )

  // Discreet mode keeps the navigation's glass but drops it from popups.
  let discreet = pfip_web.Model(..base, discreet: True)
  assert !pfip_web.glass_is_solid(discreet)
  assert pfip_web.display(discreet).solid
  assert pfip_web.display(discreet).discreet
  assert !pfip_web.display(base).solid
}
