import api/types
import gleam/option.{None, Some}
import gleam/string
import lustre/element
import page/accounts
import page/alerts
import page/allocation
import page/cashflow
import page/entries
import remote.{ApiError}
import ui/controls

const display = controls.Display(False, True)

const offline = ApiError("offline", "Sem conexão.", 0)

pub fn contribution_and_rebalance_feedback_are_independent_test() {
  let #(start, _) = allocation.init()
  let quality = types.QualityBlock("2026-12-13", None, [], [], [])
  let alloc =
    types.AllocationGetResponse(
      "2026-12-13",
      Some(1),
      None,
      None,
      types.Money("100", "BRL"),
      0,
      "0",
      [],
      [],
      [],
      [],
      quality,
    )
  let #(loaded, _) =
    allocation.update(start, allocation.GotAllocation(Ok(alloc)))
  let #(ready, _) =
    allocation.update(loaded, allocation.ContributionAmountInput("20"))
  let #(pending, _) =
    allocation.update(ready, allocation.SubmitContributionSimulation)
  let html = element.to_string(allocation.view(pending, display))
  assert string.contains(html, "Simulando aporte…")
  assert !string.contains(html, "Simulando rebalanceamento…")
  let #(both, _) =
    allocation.update(pending, allocation.SubmitRebalanceSimulation)
  let #(failed, _) =
    allocation.update(both, allocation.GotRebalanceSimulation(Error(offline)))
  let result =
    types.ContributionSimulateResponse(
      "2026-12-13",
      1,
      "20",
      "100",
      "120",
      "0",
      "0",
      [],
      quality,
    )
  let #(done, _) =
    allocation.update(failed, allocation.GotContributionSimulation(Ok(result)))
  let rendered = element.to_string(allocation.view(done, display))
  assert string.contains(rendered, "Aporte simulado")
  assert string.contains(rendered, "Falhou. Tentar de novo")
  assert string.contains(rendered, "Sem conexão.")
  let #(reset, _) = allocation.update(done, allocation.ResetContribution)
  assert !string.contains(
    element.to_string(allocation.view(reset, display)),
    "Aporte simulado",
  )
  assert reset.contribution_result == remote.Loaded(result)
  assert reset.rebalance_result == remote.Failed(offline)
}

pub fn save_feedback_tracks_the_current_attempt_and_keeps_the_receipt_test() {
  let #(start, _) = cashflow.init(Some("2026-12"))
  let #(income, _) = cashflow.update(start, cashflow.IncomeInput("50"))
  let #(ready, _) = cashflow.update(income, cashflow.ExpensesInput("30"))
  let #(saving, _) = cashflow.update(ready, cashflow.SubmitForm)
  assert saving.save_state == controls.Pending
  let #(duplicate, _) = cashflow.update(saving, cashflow.SubmitForm)
  assert duplicate.save_attempt == saving.save_attempt
  let #(failed, _) =
    cashflow.update(saving, cashflow.GotRecordResult(Error(offline)))
  assert failed.save_state == controls.Failed
  assert failed.form_income == "50"
  let #(retry, _) = cashflow.update(failed, cashflow.SubmitForm)
  let month =
    types.CashflowMonthView(
      "2026-12",
      "50",
      "30",
      "0",
      "0",
      "20",
      Some("40"),
      "0",
      "20",
      "0",
      None,
      None,
    )
  let saved = types.CashflowRecordResponse(month, False, Some(1))
  let #(done, _) = cashflow.update(retry, cashflow.GotRecordResult(Ok(saved)))
  let #(still_done, _) =
    cashflow.update(done, cashflow.ResetSave(saving.save_attempt))
  assert still_done.save_state == controls.Success
  let #(idle, _) = cashflow.update(done, cashflow.ResetSave(retry.save_attempt))
  assert idle.save_state == controls.Idle
  assert idle.save_feedback != None
  let #(edited, _) = cashflow.update(done, cashflow.NotesInput("Exemplo"))
  assert edited.save_feedback == None
  assert edited.save_state == controls.Idle
}

pub fn entry_page_feedback_ignores_responses_for_old_filters_test() {
  let #(start, _) = entries.init(None, None, None, False)
  let page = types.EntryListResponse([], types.PageInfo(Some("cursor")))
  let #(loaded, _) = entries.update(start, entries.GotEntries(Ok(page)))
  let #(first, _) = entries.update(loaded, entries.LoadMoreEntries)
  let #(filtered, _) = entries.update(first, entries.SetTypeFilter("buy"))
  let #(reloaded, _) = entries.update(filtered, entries.GotEntries(Ok(page)))
  let #(pending, _) = entries.update(reloaded, entries.LoadMoreEntries)
  let old =
    entries.GotMoreEntries(
      entries.current_route(first),
      "cursor",
      Error(offline),
    )
  let #(unchanged, _) = entries.update(pending, old)
  assert unchanged.more == controls.Pending
  let route = entries.current_route(pending)
  let #(failed, _) =
    entries.update(
      unchanged,
      entries.GotMoreEntries(route, "cursor", Error(offline)),
    )
  assert failed.more == controls.Failed
  let #(retry, _) = entries.update(failed, entries.LoadMoreEntries)
  let next = types.EntryListResponse([], types.PageInfo(Some("next")))
  let #(done, _) =
    entries.update(retry, entries.GotMoreEntries(route, "cursor", Ok(next)))
  assert done.more == controls.Success
  let #(idle, _) = entries.update(done, entries.ResetMore(route, Some("next")))
  assert idle.more == controls.Idle
}

pub fn alert_confirmation_cannot_close_mid_request_test() {
  let #(start, _) = alerts.init("open", None, None)
  let alert =
    types.AlertItem(
      1,
      "stale_valuation",
      "info",
      "open",
      types.AlertSubject("account", "1", "Conta"),
      "Valor vencido",
      "Atualize o saldo.",
      None,
      None,
      None,
      None,
      "2026-12-01",
      "2026-12-01",
      None,
      None,
      None,
    )
  let #(opened, _) = alerts.update(start, alerts.OpenAck(alert, "seen"))
  let #(pending, _) = alerts.update(opened, alerts.ConfirmAck)
  let #(blocked, _) = alerts.update(pending, alerts.CloseAck)
  assert blocked.modal == pending.modal
  assert string.contains(
    element.to_string(alerts.view(blocked, display)),
    "Gravando…",
  )
  let #(failed, _) = alerts.update(blocked, alerts.GotAckResult(Error(offline)))
  assert string.contains(
    element.to_string(alerts.view(failed, display)),
    "Falhou. Tentar de novo",
  )
  let #(retry, _) = alerts.update(failed, alerts.ConfirmAck)
  let assert Some(modal) = retry.modal
  assert modal.submit_error == None
  let success =
    types.AlertAckResponse(
      types.AlertItem(..alert, status: "seen"),
      False,
      Some(1),
    )
  let #(done, _) = alerts.update(retry, alerts.GotAckResult(Ok(success)))
  assert done.modal == None
  assert done.notice != None
}

pub fn live_reading_only_confirms_a_new_reading_for_this_account_test() {
  let #(start, _) = accounts.init_detail(4, "positions")
  let #(pending, _) = accounts.update_detail(start, accounts.ReadNow)
  let no_reading = types.WalletBalanceGetResponse(False, [])
  let #(failed, _) =
    accounts.update_detail(pending, accounts.GotLiveReading(Ok(no_reading)))
  let assert remote.Failed(_) = failed.live_reading
  assert !failed.reading_success
  let #(retry, _) = accounts.update_detail(failed, accounts.ReadNow)
  let account =
    types.WalletAccountBalance(
      4,
      "Exemplo",
      "wallet_sync",
      Some("2026-12-13T12:00:00Z"),
      [],
      [],
      None,
    )
  let data = types.WalletBalanceGetResponse(True, [account])
  let #(done, _) =
    accounts.update_detail(retry, accounts.GotLiveReading(Ok(data)))
  assert done.reading_success
  let #(idle, _) = accounts.update_detail(done, accounts.ResetReading(4))
  assert !idle.reading_success
  assert idle.live_reading == remote.Loaded(data)
}
