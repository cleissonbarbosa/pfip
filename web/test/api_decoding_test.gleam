//// Shared contract tests decoding all 45 real API JSON fixtures emitted by Rust
//// in `../fixtures/api/*.json`, plus SSE `DashboardEvent` and `ApiErrorEnvelope`.

import api/client
import api/events
import api/types
import gleam/http/response
import gleam/json
import gleam/list
import gleam/option.{None, Some}
import gleam/string
import remote
import route
import ui/shell

@external(javascript, "./test_fs.ffi.mjs", "readTextFile")
fn read_text_file(relative_path: String) -> String

fn load_fixture(name: String) -> String {
  let content = read_text_file("../fixtures/api/" <> name)
  assert content != ""
  content
}

pub fn decode_database_file_fixture_test() {
  let assert Ok(file) =
    json.parse(
      load_fixture("database_file.json"),
      types.database_file_decoder(),
    )
  assert file == types.DatabaseFile(None, None)
}

pub fn decode_session_fixture_test() {
  let raw = load_fixture("session.json")
  let assert Ok(session) = json.parse(raw, types.session_info_decoder())
  assert session.actor == "dashboard"
  assert session.authenticated == True
  assert session.ferrousdb_version == "0.1.0"
  assert session.platform_version == "0.1.0"
  assert session.schema_version == 2
}

pub fn decode_overview_get_fixture_test() {
  let raw = load_fixture("overview_get.json")
  let assert Ok(overview) = json.parse(raw, types.overview_response_decoder())
  assert overview.net_worth.amount == "36689.50"
  assert overview.net_worth.currency == "BRL"
  assert overview.investable.amount == "21689.50"
  assert overview.change_30d_pct == Some("-16.99")
  assert overview.accounts.active == 3
  assert overview.accounts.stale == 2
  assert overview.quality.as_of == "2026-12-07"
  assert overview.quality.oldest_data == Some("2026-08-15")
  assert list.length(overview.quality.stale) == 1
  assert list.length(overview.quality.missing) == 1
  // Phase 5: `pending.alerts` is counted per severity, with the total.
  assert overview.pending.alerts
    == types.AlertCounts(urgent: 0, attention: 0, info: 0, total: 0)
  assert overview.pending.alerts_total == 0
  // Phase 6: no title matures in the next six months of the fixture.
  assert overview.next_maturities == []
}

pub fn decode_networth_get_fixture_test() {
  let raw = load_fixture("networth_get.json")
  let assert Ok(nw) = json.parse(raw, types.networth_response_decoder())
  assert nw.net_worth.value.amount == "36689.50"
  assert nw.net_worth.quality.oldest_data == Some("2026-08-15")
  assert nw.investable.value.amount == "21689.50"
  assert nw.investable.quality.oldest_data == Some("2026-12-04")
  assert list.length(nw.changes) == 3
  assert list.length(nw.groups) == 5

  // Verify missing-amount group (renda_fixa) decoded with amount=None, pct=None
  let assert Ok(rf) = list.find(nw.groups, fn(g) { g.id == "renda_fixa" })
  assert rf.amount == None
  assert rf.pct == None
  assert list.length(rf.quality.missing) == 1
}

pub fn decode_networth_history_fixture_test() {
  let raw = load_fixture("networth_history.json")
  let assert Ok(hist) =
    json.parse(raw, types.networth_history_response_decoder())
  assert hist.granularity == "day"
  assert list.length(hist.points) == 5
  assert list.length(hist.gaps) == 3
  let assert Ok(first) = list.first(hist.points)
  assert first.date == "2025-12-31"
  assert first.net_worth.amount == "40000.00"
  assert first.stale_count == 1
}

pub fn decode_position_list_fixture_test() {
  let raw = load_fixture("position_list.json")
  let assert Ok(pos) = json.parse(raw, types.position_list_response_decoder())
  assert list.length(pos.items) == 5
  assert pos.page.next_cursor == None
  assert pos.quality.oldest_data == Some("2026-08-15")

  let assert Ok(cdb) = list.find(pos.items, fn(p) { p.asset_id == 5 })
  assert cdb.freshness == "missing"
  assert cdb.value == None
  assert cdb.value_brl == None

  let assert Ok(fgts) = list.find(pos.items, fn(p) { p.asset_id == 1 })
  assert fgts.freshness == "stale"
  assert fgts.age_days == Some(114)
  assert fgts.value_brl == Some("15000.00")
}

pub fn decode_account_list_fixture_test() {
  let raw = load_fixture("account_list.json")
  let assert Ok(accs) = json.parse(raw, types.account_list_response_decoder())
  assert list.length(accs.items) == 3
  let assert Ok(fgts) = list.find(accs.items, fn(a) { a.id == 3 })
  assert fgts.tracking_mode == "balance"
  assert fgts.synthetic_asset_id == Some(1)
  assert fgts.last_updated_at == Some("2026-08-15")
}

pub fn decode_asset_get_fixture_test() {
  let raw = load_fixture("asset_get.json")
  let assert Ok(detail) = json.parse(raw, types.asset_detail_decoder())
  assert detail.asset.id == 2
  assert detail.asset.symbol == Some("ABCD3")
  assert detail.asset.name == "Companhia Exemplo ON"
  assert detail.asset.price_source == Some("brapi")
  assert detail.asset.reserved == False
}

pub fn decode_entry_list_fixture_test() {
  let raw = load_fixture("entry_list.json")
  let assert Ok(entries) = json.parse(raw, types.entry_list_response_decoder())
  assert list.length(entries.items) == 5
  let assert Ok(first) = list.first(entries.items)
  assert first.id == 1
  assert first.entry_type == "buy"
  assert first.fees == Some("5.00")
  assert first.net_amount == "3255.00"
  assert first.voided_at == None
}

pub fn decode_valuation_list_fixture_test() {
  let raw = load_fixture("valuation_list.json")
  let assert Ok(vals) = json.parse(raw, types.valuation_list_response_decoder())
  assert list.length(vals.items) == 1
  let assert Ok(v) = list.first(vals.items)
  assert v.id == 1
  assert v.account_id == 3
  assert v.asset_id == 1
  assert v.amount == "15000.00"
  assert v.source == "statement"
}

pub fn decode_audit_list_fixture_test() {
  let raw = load_fixture("audit_list.json")
  let assert Ok(audit) = json.parse(raw, types.audit_list_response_decoder())
  assert list.length(audit.items) == 11
  let assert Ok(latest) = list.first(audit.items)
  assert latest.id == 11
  assert latest.actor == "dashboard"
  assert latest.capability == "valuation_record"
  assert latest.level == "reversible"

  // Verify 3-column diff extraction on valuation_record (has created object)
  let diff_rows = types.extract_audit_diff_rows(latest.effect)
  assert list.length(diff_rows) >= 5
  assert list.any(diff_rows, fn(row) {
    row.field == "amount" && row.before == "—" && row.after == "15000.00"
  })
}

pub fn decode_data_quality_get_fixture_test() {
  let raw = load_fixture("data_quality_get.json")
  let assert Ok(dq) = json.parse(raw, types.data_quality_response_decoder())
  assert dq.as_of == "2026-12-07"
  assert dq.oldest_data == Some("2026-08-15")
  assert dq.total_issues == 5
  assert list.length(dq.incomplete_history) == 1
  assert list.length(dq.missing_prices) == 1
  assert list.length(dq.stale_valuations) == 1
  assert list.length(dq.suspect_prices) == 1
  assert list.length(dq.unexplained_adjustments) == 1
}

pub fn decode_allocation_class_list_fixture_test() {
  let raw = load_fixture("allocation_class_list.json")
  let assert Ok(classes) =
    json.parse(raw, types.allocation_class_list_response_decoder())
  assert list.length(classes.items) == 9
  let assert Ok(rf) = list.find(classes.items, fn(c) { c.code == "renda_fixa" })
  assert rf.name == "Renda fixa"
  assert list.length(rf.default_asset_kinds) == 5
}

pub fn decode_price_get_fixture_test() {
  let raw = load_fixture("price_get.json")
  let assert Ok(prices) = json.parse(raw, types.price_get_response_decoder())
  assert prices.asset_id == 2
  assert prices.asset_symbol == Some("ABCD3")
  assert list.length(prices.items) == 3
  let assert Ok(last) = list.last(prices.items)
  assert last.date == "2026-12-07"
  assert last.close == "37.25"
  assert last.suspect == False
}

pub fn decode_dashboard_event_and_error_envelope_test() {
  let sse_json =
    "{\"areas\":[\"entries\",\"positions\",\"networth\"],\"actor\":\"claude-code\",\"at\":\"2026-12-07T14:03:11Z\",\"reload_all\":false}"
  let assert Ok(ev) = events.decode_event(sse_json)
  assert ev.areas == ["entries", "positions", "networth"]
  assert ev.actor == "claude-code"
  assert ev.reload_all == False
  assert events.parse_status("connected") == shell.Connected
  assert events.parse_status("reconnecting") == shell.Reconnecting

  let err_resp =
    response.new(401)
    |> response.set_body(
      "{\"error\":{\"code\":\"unauthorized\",\"message\":\"Sessão expirada.\",\"suggestions\":[]}}",
    )
  let assert Error(api_err) =
    client.decode_http_response(err_resp, types.session_info_decoder())
  assert client.is_unauthorized(api_err)
  assert api_err == remote.ApiError("unauthorized", "Sessão expirada.", 401)
}

pub fn decode_phase2_document_list_fixture_test() {
  let raw = load_fixture("document_list.json")
  let assert Ok(docs) = json.parse(raw, types.document_list_response_decoder())
  assert list.length(docs.items) == 2
  let assert Ok(csv) = list.find(docs.items, fn(d) { d.id == 1 })
  assert csv.filename == "extrato-b3-exemplo-2026.csv"
  assert csv.kind == "trade_statement"
  assert csv.account_id == Some(1)
  assert csv.size_bytes == 170
  assert csv.text != None
}

pub fn decode_phase2_import_batch_list_and_get_fixtures_test() {
  let raw_list = load_fixture("import_batch_list.json")
  let assert Ok(batches) =
    json.parse(raw_list, types.import_batch_list_response_decoder())
  assert list.length(batches.items) == 2
  let assert Ok(draft) = list.find(batches.items, fn(b) { b.id == 1 })
  assert draft.status == "draft"
  assert draft.validation.valid_for_commit == False
  assert list.length(draft.validation.blockers) == 1
  assert list.length(draft.validation.reconciliations) == 2
  assert list.length(draft.new_assets) == 1

  let raw_get = load_fixture("import_batch_get.json")
  let assert Ok(detail) =
    json.parse(raw_get, types.import_batch_detail_response_decoder())
  assert detail.batch.id == 1
  assert detail.document.filename == "extrato-b3-exemplo-2026.csv"
  assert list.length(detail.entries) == 4
  assert list.length(detail.declared_positions) == 2
  let assert Ok(dup) = list.find(detail.entries, fn(e) { e.line_no == 3 })
  assert dup.status == "duplicate"
  assert dup.source_ref == Some("linha 4")
}

pub fn decode_phase2_search_text_fixture_test() {
  let raw = load_fixture("search_text.json")
  let assert Ok(search) = json.parse(raw, types.search_text_response_decoder())
  assert search.query == "bonificação"
  assert search.normalized_query == "bonificacao"
  assert search.total == 2
  assert list.length(search.items) == 2
}

pub fn decode_phase2_upload_and_decision_payloads_test() {
  let upload_json =
    "{\"document\":{\"id\":7,\"sha256\":\"abc\",\"filename\":\"coinbase.csv\",\"mime\":\"text/csv\",\"size_bytes\":512,\"kind\":\"trade_statement\",\"registered_by\":\"dashboard\",\"registered_at\":\"2026-12-08T12:00:00Z\"},\"already_existed\":false,\"existing_batch_ids\":[],\"recognized_importer\":\"coinbase_csv\",\"audit_id\":42}"
  let assert Ok(up) =
    json.parse(upload_json, types.document_upload_response_decoder())
  assert up.document.id == 7
  assert up.recognized_importer == Some("coinbase_csv")
  assert up.already_existed == False

  let discard_json =
    "{\"batch\":{\"id\":1,\"document_id\":1,\"status\":\"discarded\",\"created_by\":\"ai:claude\",\"created_at\":\"2026-12-08T12:00:00Z\",\"new_assets\":[],\"validation\":{\"valid_for_commit\":false,\"blockers\":[],\"warnings\":[],\"reconciliations\":[],\"opening_replacements\":[],\"unresolved_divergence\":false}},\"dry_run\":false,\"audit_id\":99}"
  let assert Ok(disc) =
    json.parse(discard_json, types.import_batch_discard_response_decoder())
  assert disc.batch.status == "discarded"
  assert disc.audit_id == Some(99)
}

pub fn decode_phase3_policy_and_allocation_payloads_test() {
  let policy_json =
    "{\"policy\":{\"id\":1,\"version\":2,\"status\":\"active\",\"effective_from\":\"2026-06-01\",\"rules\":{\"band_type\":\"absolute\",\"rebalance_rule\":\"band_breach\"},\"text\":\"Carteira de longo prazo.\",\"reason\":\"Ajuste anual\",\"created_by\":\"ai:claude\",\"created_at\":\"2026-06-01T10:00:00Z\",\"targets\":[{\"allocation_class_id\":1,\"class_code\":\"renda_fixa\",\"class_name\":\"Renda fixa\",\"target_pct\":\"60.00\",\"band_pct\":\"5.00\"},{\"allocation_class_id\":2,\"class_code\":\"acoes_br\",\"class_name\":\"Ações Brasil\",\"target_pct\":\"40.00\",\"band_pct\":\"5.00\"}]},\"history\":[{\"id\":1,\"version\":2,\"status\":\"active\",\"effective_from\":\"2026-06-01\",\"reason\":\"Ajuste anual\",\"created_by\":\"ai:claude\",\"created_at\":\"2026-06-01T10:00:00Z\"}]}"
  let assert Ok(pol) =
    json.parse(policy_json, types.policy_get_response_decoder())
  let assert Some(active) = pol.policy
  assert active.version == 2
  assert active.status == "active"
  assert list.length(active.targets) == 2
  assert list.length(pol.history) == 1

  let allocation_json =
    "{\"as_of\":\"2026-12-08\",\"policy_version\":2,\"effective_from\":\"2026-06-01\",\"band_type\":\"absolute\",\"investable_total\":{\"amount\":\"100000.00\",\"currency\":\"BRL\"},\"classes_out_of_band\":2,\"total_abs_deviation_pct\":\"20.00\",\"classes\":[{\"allocation_class_id\":1,\"class_code\":\"renda_fixa\",\"class_name\":\"Renda fixa\",\"value_brl\":\"50000.00\",\"actual_pct\":\"50.00\",\"target_pct\":\"60.00\",\"band_pct\":\"5.00\",\"lower_bound_pct\":\"55.00\",\"upper_bound_pct\":\"65.00\",\"deviation_pct\":\"-10.00\",\"deviation_amount_brl\":\"-10000.00\",\"status\":\"underweight\"}],\"by_kind\":[{\"key\":\"stock_br\",\"label\":\"Ação Brasil\",\"value_brl\":\"50000.00\",\"pct\":\"50.00\"}],\"by_currency\":[{\"id\":\"BRL\",\"name\":\"BRL\",\"value_brl\":\"100000.00\",\"pct\":\"100.00\"}],\"by_institution\":[],\"quality\":{\"as_of\":\"2026-12-08\",\"oldest_data\":\"2026-12-07\",\"stale\":[],\"missing\":[],\"incomplete_history\":[]}}"
  let assert Ok(alloc) =
    json.parse(allocation_json, types.allocation_get_response_decoder())
  assert alloc.policy_version == Some(2)
  assert alloc.band_type == Some("absolute")
  assert alloc.classes_out_of_band == 2
  assert alloc.total_abs_deviation_pct == "20.00"
  assert list.length(alloc.classes) == 1
  assert list.length(alloc.by_kind) == 1
  assert list.length(alloc.by_currency) == 1
}

pub fn decode_phase3_simulations_payloads_test() {
  let contrib_json =
    "{\"as_of\":\"2026-12-08\",\"policy_version\":2,\"amount\":\"10000.00\",\"investable_before_brl\":\"100000.00\",\"investable_after_brl\":\"110000.00\",\"total_abs_deviation_before_pct\":\"20.00\",\"total_abs_deviation_after_pct\":\"10.90\",\"classes\":[{\"allocation_class_id\":1,\"class_code\":\"renda_fixa\",\"class_name\":\"Renda fixa\",\"current_value_brl\":\"50000.00\",\"allocated_amount_brl\":\"10000.00\",\"pct_before\":\"50.00\",\"pct_after\":\"54.55\",\"target_pct\":\"60.00\",\"deviation_before_pct\":\"-10.00\",\"deviation_after_pct\":\"-5.45\",\"locked\":false,\"excluded\":false,\"positions\":[{\"asset_id\":5,\"symbol\":\"TESOURO\",\"name\":\"Tesouro Selic\",\"value_brl\":\"50000.00\",\"weight_in_class_pct\":\"100.00\"}]}],\"quality\":{\"as_of\":\"2026-12-08\",\"oldest_data\":\"2026-12-07\",\"stale\":[],\"missing\":[],\"incomplete_history\":[]}}"
  let assert Ok(sim) =
    json.parse(contrib_json, types.contribution_simulate_response_decoder())
  assert sim.amount == "10000.00"
  assert sim.investable_after_brl == "110000.00"
  let assert Ok(cls) = list.first(sim.classes)
  assert cls.allocated_amount_brl == "10000.00"
  assert list.length(cls.positions) == 1

  let rebal_json =
    "{\"as_of\":\"2026-12-08\",\"policy_version\":2,\"mode\":\"to_band\",\"investable_total_brl\":\"100000.00\",\"total_sell_brl\":\"5000.00\",\"total_buy_brl\":\"5000.00\",\"estimated_tax_brl\":null,\"tax_estimate_available\":false,\"tax_note\":\"Estimativa de imposto disponível a partir da Fase 7.\",\"months_of_contribution_equivalent\":\"2.5\",\"total_abs_deviation_before_pct\":\"20.00\",\"total_abs_deviation_after_pct\":\"10.00\",\"classes\":[{\"allocation_class_id\":2,\"class_code\":\"acoes_br\",\"class_name\":\"Ações Brasil\",\"current_value_brl\":\"50000.00\",\"sellable_value_brl\":\"50000.00\",\"sell_amount_brl\":\"5000.00\",\"buy_amount_brl\":\"0.00\",\"non_adjustable_by_sale\":false,\"pct_before\":\"50.00\",\"pct_after\":\"45.00\",\"target_pct\":\"40.00\",\"deviation_before_pct\":\"10.00\",\"deviation_after_pct\":\"5.00\",\"status_before\":\"overweight\"}],\"quality\":{\"as_of\":\"2026-12-08\",\"oldest_data\":\"2026-12-07\",\"stale\":[],\"missing\":[],\"incomplete_history\":[]}}"
  let assert Ok(reb) =
    json.parse(rebal_json, types.rebalance_simulate_response_decoder())
  assert reb.mode == "to_band"
  assert reb.tax_estimate_available == False
  assert reb.estimated_tax_brl == None
  assert reb.months_of_contribution_equivalent == Some("2.5")
  assert list.length(reb.classes) == 1
}

pub fn decode_phase3_cashflow_decisions_and_reports_payloads_test() {
  let cf_json =
    "{\"months\":[{\"month\":\"2026-11\",\"income\":\"15000.00\",\"expenses\":\"9000.00\",\"extraordinary_income\":\"0.00\",\"extraordinary_expenses\":\"0.00\",\"savings\":\"6000.00\",\"savings_rate_pct\":\"40.00\",\"net_contribution\":\"5500.00\",\"difference\":\"500.00\",\"passive_income\":\"450.00\",\"notes\":\"Mês regular\",\"updated_at\":\"2026-12-01T12:00:00Z\"}],\"summary\":{\"months_recorded\":1,\"low_confidence_averages\":true,\"recurring_expenses_12m_avg\":\"9000.00\",\"passive_income_12m_avg\":\"450.00\",\"expense_coverage_pct\":\"5.00\",\"avg_monthly_net_contribution_12m\":\"5500.00\"}}"
  let assert Ok(cf) = json.parse(cf_json, types.cashflow_get_response_decoder())
  assert cf.summary.months_recorded == 1
  assert cf.summary.low_confidence_averages == True
  assert cf.summary.expense_coverage_pct == Some("5.00")
  let assert Ok(m) = list.first(cf.months)
  assert m.month == "2026-11"
  assert m.savings == "6000.00"

  // Exact shape returned by Rust `CashflowRecordOutput`: the saved month lives under `month`.
  let cf_rec_json =
    "{\"month\":{\"month\":\"2026-12\",\"income\":\"16000.00\",\"expenses\":\"9500.00\",\"extraordinary_income\":\"0.00\",\"extraordinary_expenses\":\"0.00\",\"savings\":\"6500.00\",\"savings_rate_pct\":\"40.63\",\"net_contribution\":\"6000.00\",\"difference\":\"500.00\",\"passive_income\":\"480.00\"},\"created\":true,\"dry_run\":false,\"audit_id\":101}"
  let assert Ok(cf_rec) =
    json.parse(cf_rec_json, types.cashflow_record_response_decoder())
  assert cf_rec.cashflow.month == "2026-12"
  assert cf_rec.audit_id == Some(101)

  let dec_json =
    "{\"items\":[{\"id\":1,\"date\":\"2026-12-08\",\"title\":\"Aporte de dezembro\",\"body\":\"Seguir simulação para renda fixa.\",\"context\":{\"amount\":\"10000.00\"},\"report_id\":3,\"review_on\":\"2027-01-05\",\"created_by\":\"ai:claude\",\"created_at\":\"2026-12-08T14:00:00Z\"}],\"page\":{\"next_cursor\":null}}"
  let assert Ok(decs) =
    json.parse(dec_json, types.decision_list_response_decoder())
  assert list.length(decs.items) == 1
  let assert Ok(dec) = list.first(decs.items)
  assert dec.report_id == Some(3)
  assert dec.review_on == Some("2027-01-05")

  let rep_list_json =
    "{\"items\":[{\"id\":3,\"kind\":\"monthly_close\",\"title\":\"Fechamento 2026-11\",\"period\":\"2026-11\",\"created_by\":\"ai:claude\",\"created_at\":\"2026-12-01T18:00:00Z\"}],\"page\":{\"next_cursor\":null}}"
  let assert Ok(reps) =
    json.parse(rep_list_json, types.report_list_response_decoder())
  assert list.length(reps.items) == 1

  let rep_get_json =
    "{\"report\":{\"id\":3,\"kind\":\"monthly_close\",\"title\":\"Fechamento 2026-11\",\"period\":\"2026-11\",\"body\":\"# Fechamento\\n\\nTudo conferido.\",\"data\":{\"net_worth\":\"100000.00\"},\"created_by\":\"ai:claude\",\"created_at\":\"2026-12-01T18:00:00Z\"},\"decisions\":[{\"id\":1,\"date\":\"2026-12-08\",\"title\":\"Aporte de dezembro\",\"body\":\"Seguir simulação.\",\"context\":{},\"report_id\":3,\"created_by\":\"ai:claude\",\"created_at\":\"2026-12-08T14:00:00Z\"}]}"
  let assert Ok(rep) =
    json.parse(rep_get_json, types.report_get_response_decoder())
  assert rep.report.id == 3
  assert rep.report.kind == "monthly_close"
  assert list.length(rep.decisions) == 1
}

// ---------------------------------------------------------------------------
// Phase 3: the 8 canonical fixtures captured from the live Rust HTTP API
// ---------------------------------------------------------------------------

pub fn decode_phase3_policy_get_fixture_test() {
  let raw = load_fixture("policy_get.json")
  let assert Ok(resp) = json.parse(raw, types.policy_get_response_decoder())
  let assert Some(policy) = resp.policy
  assert policy.version == 2
  assert policy.status == "active"
  assert policy.effective_from == "2026-06-01"
  assert list.length(policy.targets) == 4
  let assert Ok(rf) =
    list.find(policy.targets, fn(t) { t.class_code == "renda_fixa" })
  assert rf.target_pct == "45"
  assert rf.band_pct == "5"
  assert list.length(resp.history) == 2
  let assert Ok(archived) = list.find(resp.history, fn(h) { h.version == 1 })
  assert archived.status == "archived"
}

pub fn decode_phase3_allocation_get_fixture_test() {
  let raw = load_fixture("allocation_get.json")
  let assert Ok(alloc) =
    json.parse(raw, types.allocation_get_response_decoder())
  assert alloc.as_of == "2026-12-07"
  assert alloc.policy_version == Some(2)
  assert alloc.band_type == Some("absolute")
  assert alloc.investable_total.amount == "21689.50"
  assert alloc.classes_out_of_band == 4
  assert alloc.total_abs_deviation_pct == "104.96"
  assert list.length(alloc.classes) == 4
  let assert Ok(ext) =
    list.find(alloc.classes, fn(c) { c.class_code == "exterior" })
  assert ext.value_brl == "12470.00"
  assert ext.actual_pct == "57.49"
  assert ext.deviation_amount_brl == "9216.58"
  assert ext.status == "overweight"
  let assert Ok(usd) = list.find(alloc.by_currency, fn(b) { b.key == "USD" })
  assert usd.value_brl == "12470.00"
  assert list.length(alloc.by_institution) == 1
  assert list.length(alloc.quality.missing) == 1
}

pub fn decode_phase3_contribution_simulate_fixture_test() {
  let raw = load_fixture("contribution_simulate.json")
  let assert Ok(sim) =
    json.parse(raw, types.contribution_simulate_response_decoder())
  assert sim.amount == "2000.00"
  assert sim.investable_before_brl == "21689.50"
  assert sim.investable_after_brl == "23689.50"
  assert sim.total_abs_deviation_after_pct == "91.04"
  let assert Ok(rf) =
    list.find(sim.classes, fn(c) { c.class_code == "renda_fixa" })
  assert rf.allocated_amount_brl == "1667.86"
  let assert Ok(acoes) =
    list.find(sim.classes, fn(c) { c.class_code == "acoes_br" })
  assert acoes.allocated_amount_brl == "332.14"
  let assert Ok(pos) = list.first(acoes.positions)
  assert pos.symbol == Some("ABCD3")
  assert pos.name == "Companhia Exemplo ON"
  assert pos.account_name == Some("Carteira B3 Exemplo")
  assert pos.weight_in_class_pct == "100"
}

pub fn decode_phase3_rebalance_simulate_fixture_test() {
  let raw = load_fixture("rebalance_simulate.json")
  let assert Ok(reb) =
    json.parse(raw, types.rebalance_simulate_response_decoder())
  assert reb.mode == "to_target"
  // Phase 7: the estimate comes with the total and per class.
  assert reb.tax_estimate_available == True
  assert reb.estimated_tax_brl == Some("188.55")
  assert reb.tax_estimate_partial == False
  assert reb.tax_not_estimated == []
  assert string.starts_with(reb.tax_note, "Estimativa")
  assert reb.months_of_contribution_equivalent == None
  assert reb.total_sell_brl == "11383.16"
  assert reb.total_buy_brl == "11194.61"
  assert reb.total_abs_deviation_after_pct == "0.71"
  let assert Ok(fiis) = list.find(reb.classes, fn(c) { c.class_code == "fiis" })
  assert fiis.sell_amount_brl == "2166.58"
  assert fiis.status_before == "overweight"
  assert fiis.estimated_tax_brl == Some("25.58")
  let assert Ok(exterior) =
    list.find(reb.classes, fn(c) { c.class_code == "exterior" })
  assert exterior.estimated_tax_brl == Some("162.97")
}

/// A partial estimate lists the sales without one, with the reason.
pub fn decode_phase7_rebalance_partial_estimate_test() {
  let raw =
    "{\"as_of\":\"2026-12-08\",\"policy_version\":2,\"mode\":\"to_band\","
    <> "\"investable_total_brl\":\"1000.00\",\"total_sell_brl\":\"100.00\","
    <> "\"total_buy_brl\":\"100.00\",\"estimated_tax_brl\":\"5.00\","
    <> "\"tax_estimate_available\":true,\"tax_estimate_partial\":true,"
    <> "\"tax_not_estimated\":[{\"allocation_class_id\":3,\"asset_id\":9,"
    <> "\"asset_name\":\"Fundo Exemplo\",\"account_id\":2,"
    <> "\"account_name\":\"Conta Exemplo\",\"sale_brl\":\"40.00\","
    <> "\"reason\":\"Sem regra de imposto para esta classe de ativo.\"}],"
    <> "\"tax_note\":\"Estimativa.\",\"total_abs_deviation_before_pct\":\"10\","
    <> "\"total_abs_deviation_after_pct\":\"5\",\"classes\":[{"
    <> "\"allocation_class_id\":3,\"class_code\":\"fundos\","
    <> "\"class_name\":\"Fundos\",\"current_value_brl\":\"500.00\","
    <> "\"sellable_value_brl\":\"500.00\",\"sell_amount_brl\":\"100.00\","
    <> "\"buy_amount_brl\":\"0\",\"non_adjustable_by_sale\":false,"
    <> "\"pct_before\":\"50\",\"pct_after\":\"40\",\"target_pct\":\"40\","
    <> "\"deviation_before_pct\":\"10\",\"deviation_after_pct\":\"0\","
    <> "\"status_before\":\"overweight\",\"estimated_tax_brl\":null}],"
    <> "\"quality\":{\"as_of\":\"2026-12-08\",\"stale\":[],\"missing\":[],"
    <> "\"incomplete_history\":[]}}"
  let assert Ok(reb) =
    json.parse(raw, types.rebalance_simulate_response_decoder())
  assert reb.tax_estimate_partial == True
  let assert [item] = reb.tax_not_estimated
  assert item
    == types.TaxNotEstimatedItem(
      allocation_class_id: 3,
      asset_id: 9,
      asset_name: "Fundo Exemplo",
      account_id: 2,
      account_name: "Conta Exemplo",
      sale_brl: "40.00",
      reason: "Sem regra de imposto para esta classe de ativo.",
    )
  let assert [class] = reb.classes
  assert class.estimated_tax_brl == None
}

pub fn decode_phase3_cashflow_get_fixture_test() {
  let raw = load_fixture("cashflow_get.json")
  let assert Ok(cf) = json.parse(raw, types.cashflow_get_response_decoder())
  assert list.length(cf.months) == 2
  let assert Ok(nov) = list.find(cf.months, fn(m) { m.month == "2026-11" })
  assert nov.savings == "6000.00"
  assert nov.savings_rate_pct == Some("40")
  assert nov.extraordinary_expenses == "300.00"
  assert nov.notes == Some("Mes sintetico com bonus")
  assert cf.summary.months_recorded == 2
  assert cf.summary.low_confidence_averages == True
  assert cf.summary.recurring_expenses_12m_avg == Some("9100.00")
}

pub fn decode_phase3_decision_and_report_fixtures_test() {
  let assert Ok(decs) =
    json.parse(
      load_fixture("decision_list.json"),
      types.decision_list_response_decoder(),
    )
  let assert Ok(dec) = list.first(decs.items)
  assert dec.title == "Aporte sintetico de dezembro"
  assert dec.report_id == Some(1)
  assert dec.review_on == Some("2027-01-05")

  let assert Ok(reps) =
    json.parse(
      load_fixture("report_list.json"),
      types.report_list_response_decoder(),
    )
  let assert Ok(summary) = list.first(reps.items)
  assert summary.kind == "monthly_close"
  assert summary.period == Some("2026-11")

  let assert Ok(rep) =
    json.parse(
      load_fixture("report_get.json"),
      types.report_get_response_decoder(),
    )
  assert rep.report.id == 1
  assert rep.report.title == "Fechamento sintetico de novembro"
  assert list.length(rep.decisions) == 1
}

pub fn decode_phase4_performance_get_fixture_test() {
  let raw = load_fixture("performance_get.json")
  let assert Ok(perf) =
    json.parse(raw, types.performance_get_response_decoder())
  assert perf.as_of == "2026-12-07"
  assert perf.from == Some("2026-12-03")
  assert perf.effective_from == Some("2026-12-03")
  assert perf.scope.kind == "portfolio"
  assert perf.scope.id == None
  assert perf.start_value == "18651.60"
  assert perf.end_value == "36689.50"
  assert perf.net_flows == "-15.00"
  assert perf.result == "162.90"
  assert perf.twr_pct == Some("0.59")
  assert perf.twr_annualized_pct == None
  assert perf.mwr.status == "no_solution"
  assert perf.mwr.annual_pct == None

  // Benchmarks keep the server order and the unavailable IPCA note.
  assert list.map(perf.benchmarks, fn(b) { b.code }) == ["CDI", "IPCA", "IBOV"]
  let assert Ok(ibov) = list.find(perf.benchmarks, fn(b) { b.code == "IBOV" })
  assert ibov.label == "Ibovespa"
  assert ibov.return_pct == Some("1.50")
  assert ibov.difference_pp == Some("-0.91")
  let assert Ok(ipca) = list.find(perf.benchmarks, fn(b) { b.code == "IPCA" })
  assert ipca.available == False
  assert ipca.note == Some("Nenhum mês inteiro de IPCA no período.")

  // Period table: six standard rows, 12m without numbers.
  assert list.map(perf.periods, fn(p) { p.period })
    == ["month", "ytd", "12m", "24m", "36m", "inception"]
  let assert Ok(twelve) = list.find(perf.periods, fn(p) { p.period == "12m" })
  assert twelve.twr_pct == None
  let assert Ok(inception) =
    list.find(perf.periods, fn(p) { p.period == "inception" })
  assert inception.cdi_pct == Some("0.08")

  // Breakdown and series.
  assert list.length(perf.breakdown.by_class) == 4
  assert list.length(perf.breakdown.by_account) == 3
  let assert Ok(fiis) =
    list.find(perf.breakdown.by_class, fn(r) { r.name == "FIIs e Fiagros" })
  assert fiis.twr_pct == None
  assert fiis.warnings == ["partial_valuation"]
  assert list.length(perf.series) == 5
  let assert Ok(last) = list.last(perf.series)
  assert last.date == "2026-12-07"
  assert last.portfolio_pct == "0.59"
  assert list.key_find(last.benchmarks, "IBOV") == Ok("1.50")
  assert list.key_find(last.benchmarks, "CDI") == Ok("0.08")

  assert list.map(perf.warnings, fn(w) { w.code })
    == [
      "benchmark_unavailable", "incomplete_history", "partial_valuation",
      "balance_accounts_declared",
    ]
  assert perf.quality.oldest_data == Some("2026-08-15")
}

pub fn decode_phase4_income_get_fixture_test() {
  let raw = load_fixture("income_get.json")
  let assert Ok(inc) = json.parse(raw, types.income_get_response_decoder())
  assert inc.from == "2025-12-08"
  assert inc.to == "2026-12-07"
  assert inc.total_gross == "85.00"
  assert inc.total_net == "80.50"
  assert inc.total_withheld == "4.50"
  assert inc.income_12m == "80.50"
  assert inc.monthly_avg_12m == "6.71"
  assert inc.low_confidence_average == True

  // Every month of the window, zero when empty.
  assert list.length(inc.by_month) == 13
  let assert Ok(first) = list.first(inc.by_month)
  assert first.month == "2025-12"
  assert first.net == "0.00"
  assert first.by_type == []
  let assert Ok(nov) = list.find(inc.by_month, fn(m) { m.month == "2026-11" })
  let assert Ok(dec) = list.last(inc.by_month)
  assert nov.gross == "70.00"
  assert nov.net == "65.50"
  assert list.map(nov.by_type, fn(t) { t.entry_type })
    == ["jcp", "fund_distribution"]
  let assert Ok(jcp) = list.find(nov.by_type, fn(t) { t.entry_type == "jcp" })
  assert jcp.gross == "30.00"
  assert jcp.net == "25.50"
  assert dec.month == "2026-12"

  let assert Ok(abcd) =
    list.find(inc.by_asset, fn(a) { a.symbol == Some("ABCD3") })
  assert abcd.asset_id == Some(2)
  assert abcd.class_code == Some("acoes_br")
  assert abcd.cost_brl == Some("3325.00")
  assert abcd.yield_on_cost_pct == Some("1.22")
  assert abcd.yield_on_value_pct == Some("1.07")

  let assert Ok(fiis) =
    list.find(inc.by_class, fn(c) { c.class_code == Some("fiis") })
  assert fiis.allocation_class_id == Some(4)
  assert fiis.name == "FIIs e Fiagros"
  assert fiis.yield_on_value_pct == Some("0.74")

  assert list.map(inc.warnings, fn(w) { w.code }) == ["incomplete_history"]
  assert list.length(inc.quality.incomplete_history) == 2
}

pub fn decode_phase4_networth_change_get_fixture_test() {
  let raw = load_fixture("networth_change_get.json")
  let assert Ok(ch) = json.parse(raw, types.networth_change_response_decoder())
  assert ch.available == True
  assert ch.reason == None
  assert ch.from == "2026-12-03"
  assert ch.to == "2026-12-07"
  assert ch.start_net_worth == Some("18651.60")
  assert ch.end_net_worth == Some("36689.50")
  assert ch.change == Some("18037.90")
  assert ch.change_pct == Some("96.71")
  let assert Some(c) = ch.components
  assert c.net_contributions == "-15.00"
  assert c.asset_result == "18052.90"
  assert c.fx_effect == "0.00"
  assert c.revaluation == "0.00"
  assert c.cash_change == "0.00"
  assert list.map(ch.warnings, fn(w) { w.code }) == ["partial_valuation"]
}

pub fn decode_phase4_unavailable_change_payload_test() {
  let raw =
    "{\"from\":\"2026-02-28\",\"to\":\"2026-03-31\",\"start_net_worth\":null,\"end_net_worth\":null,\"change\":null,\"change_pct\":null,\"components\":null,\"available\":false,\"reason\":\"Não há retrato de partida em 28/02/2026.\",\"warnings\":[],\"quality\":{\"as_of\":\"2026-03-31\",\"oldest_data\":null,\"stale\":[],\"missing\":[],\"incomplete_history\":[]}}"
  let assert Ok(ch) = json.parse(raw, types.networth_change_response_decoder())
  assert ch.available == False
  assert ch.components == None
  assert ch.reason == Some("Não há retrato de partida em 28/02/2026.")
}

// ---------------------------------------------------------------------------
// Phase 5: alerts and routines
// ---------------------------------------------------------------------------

pub fn decode_phase5_alert_list_fixture_test() {
  let raw = load_fixture("alert_list.json")
  let assert Ok(resp) = json.parse(raw, types.alert_list_response_decoder())
  assert resp.counts
    == types.AlertCounts(urgent: 1, attention: 9, info: 2, total: 12)
  assert list.length(resp.items) == 12
  let assert [first, ..] = resp.items
  let assert Ok(second) = list.find(resp.items, fn(a) { a.id == 6 })
  // Routine failure first (urgent, seen by `alert_ack`), with no money in `data`.
  assert first.id == 7
  assert first.kind == "routine_failed"
  assert first.severity == "urgent"
  assert first.status == "seen"
  assert first.subject
    == types.AlertSubject(kind: "routine", reference: "backup", label: "backup")
  assert first.title == "A rotina backup falhou"
  assert first.value_brl == None
  assert first.deviation_amount_brl == None
  assert first.seen_at == Some("2026-12-07T12:00:00Z")
  // Drift carries its money apart from the text, as decimal strings.
  assert second.kind == "allocation_drift"
  assert second.subject.kind == "class"
  assert second.subject.reference == "5"
  assert second.value_brl == Some("12470.00")
  assert second.deviation_amount_brl == Some("9216.58")
  assert !string.contains(second.title, "R$")
  assert !string.contains(second.body, "R$")
  // Position subjects keep `account:asset`.
  assert list.any(resp.items, fn(a) {
    a.subject.kind == "position" && a.subject.reference == "1:5"
  })
  // Phase 8: the wallet difference is about the account; the batch in review, its batch.
  assert list.any(resp.items, fn(a) {
    a.kind == "wallet_mismatch" && a.subject.kind == "account"
  })
  assert list.any(resp.items, fn(a) {
    a.kind == "batch_review"
    && a.subject.kind == "import_batch"
    && a.severity == "info"
  })
  // Phase 9: the Open Finance connection needs the person; the reason comes
  // from `data`, and the subject is the linked account.
  let assert Ok(attention) =
    list.find(resp.items, fn(a) { a.kind == "connection_attention" })
  assert attention.reason == Some("consent_expiring")
  assert attention.subject
    == types.AlertSubject(
      kind: "account",
      reference: "6",
      label: "Corretora Exemplo (Open Finance)",
    )
  assert attention.value_brl == None
  // Other alerts keep no connection reason; a text `data.reason` of another
  // kind is read as is, and never hides the alert.
  assert first.reason == None
  assert list.any(resp.items, fn(a) {
    a.kind == "batch_review"
    && a.title == "Lote do Open Finance aguardando conferência"
  })
}

/// Phase 9: the secret alert is about the connection, not an account; a
/// `data.reason` that is not text is ignored.
pub fn decode_phase9_connection_attention_secret_alert_test() {
  let raw =
    "{\"items\":["
    <> "{\"id\":30,\"kind\":\"connection_attention\",\"severity\":\"urgent\","
    <> "\"status\":\"open\",\"subject\":{\"kind\":\"system\",\"ref\":\"pluggy\","
    <> "\"label\":\"Conexão com a Pluggy\"},"
    <> "\"title\":\"Segredo da Pluggy perto de vencer\","
    <> "\"body\":\"O segredo do cliente da Pluggy foi guardado há 176 dias e vale 180.\","
    <> "\"data\":{\"reason\":\"secret_expiring\",\"item_status\":null,"
    <> "\"error_code\":null,\"consent_expires_at\":null,"
    <> "\"last_updated_at\":null,\"days\":176},"
    <> "\"created_at\":\"2026-12-10T23:15:02Z\"},"
    <> "{\"id\":31,\"kind\":\"integrity\",\"severity\":\"attention\","
    <> "\"status\":\"open\",\"subject\":{\"kind\":\"system\",\"ref\":\"db\","
    <> "\"label\":\"Banco\"},\"title\":\"Integridade\",\"body\":\"\","
    <> "\"data\":{\"reason\":{\"code\":1}},"
    <> "\"created_at\":\"2026-12-10T23:15:02Z\"}],"
    <> "\"counts\":{\"urgent\":1,\"attention\":1,\"info\":0,\"total\":2}}"
  let assert Ok(resp) = json.parse(raw, types.alert_list_response_decoder())
  let assert [secret, other] = resp.items
  assert secret.reason == Some("secret_expiring")
  assert secret.subject
    == types.AlertSubject(
      kind: "system",
      reference: "pluggy",
      label: "Conexão com a Pluggy",
    )
  assert other.reason == None
}

pub fn decode_phase5_alert_ack_fixture_test() {
  let raw = load_fixture("alert_ack.json")
  let assert Ok(resp) = json.parse(raw, types.alert_ack_response_decoder())
  assert resp.alert.id == 7
  assert resp.alert.status == "seen"
  assert resp.alert.seen_at == Some("2026-12-07T12:00:00Z")
  assert resp.dry_run == False
  assert resp.audit_id == Some(29)
}

pub fn decode_phase5_routine_list_fixture_test() {
  let raw = load_fixture("routine_list.json")
  let assert Ok(resp) = json.parse(raw, types.routine_list_response_decoder())
  let names = list.map(resp.items, fn(r) { r.name })
  assert list.contains(names, "drift_check")
  assert list.contains(names, "stale_data_check")
  assert list.contains(names, "maturity_check")
  assert list.contains(names, "month_close_ready")
  let assert Ok(backup) = list.find(resp.items, fn(r) { r.name == "backup" })
  assert backup.last_status == Some("error")
  assert backup.last_error == Some("Falha ao gravar o backup.")
  assert backup.attempts == Some(4)
  assert backup.failing_since == Some("2026-12-05T23:30:00Z")
  let assert Ok(snapshot) =
    list.find(resp.items, fn(r) { r.name == "daily_snapshot" })
  assert snapshot.depends_on == ["price_refresh", "crypto_price_refresh"]
  assert snapshot.last_status == None
  // Phase 8: the two connection routines, already run in the fixture.
  let assert Ok(wallet_sync) =
    list.find(resp.items, fn(r) { r.name == "wallet_sync" })
  assert wallet_sync.schedule == "daily 20:10"
  assert wallet_sync.last_status == Some("ok")
  let assert Ok(coinbase_sync) =
    list.find(resp.items, fn(r) { r.name == "coinbase_sync" })
  assert coinbase_sync.schedule == "daily 20:05"
}

pub fn decode_phase5_routine_run_fixture_test() {
  let raw = load_fixture("routine_run.json")
  let assert Ok(resp) = json.parse(raw, types.routine_run_response_decoder())
  assert resp.routine == "drift_check"
  assert resp.status == "ok"
  assert resp.run_id == Some(41)
  assert resp.attempts == 1
  assert resp.audit_id == Some(30)
  assert resp.error == None
  // Counts and flags become text, sorted by key; nothing is summed here.
  assert list.key_find(resp.summary, "as_of") == Ok("2026-12-07")
  assert list.key_find(resp.summary, "created") == Ok("0")
  assert list.key_find(resp.summary, "evaluated") == Ok("sim")
  let keys = list.map(resp.summary, fn(pair) { pair.0 })
  assert keys == list.sort(keys, string.compare)
}

// ---------------------------------------------------------------------------
// Phase 6 — risk, goals and projections
// ---------------------------------------------------------------------------

pub fn decode_phase6_exposure_get_fixture_test() {
  let raw = load_fixture("exposure_get.json")
  let assert Ok(resp) = json.parse(raw, types.exposure_get_response_decoder())
  assert resp.dimension == "issuer"
  assert resp.scope == "total"
  let assert [first, ..] = resp.items
  // The CDB issuer comes from the asset override.
  assert first
    == types.ExposureItem(
      key: "banco horizonte",
      label: "Banco Horizonte",
      value_brl: "25012.40",
      share_pct: "53.56",
      adjusted: True,
    )
  assert list.length(resp.items) == 4
  assert resp.incomplete == []
}

pub fn decode_phase6_concentration_get_fixture_test() {
  let raw = load_fixture("concentration_get.json")
  let assert Ok(resp) =
    json.parse(raw, types.concentration_get_response_decoder())
  assert resp.top5_share_pct == "100.00"
  assert resp.concentration_index == "0.2981"
  let assert Some(issuer) = resp.largest_issuer
  assert issuer.label == "Global Index ETF Exemplo"
  assert issuer.share_pct == "39.34"
  assert resp.limits.max_asset_pct == Some("20")
  assert resp.limits.max_issuer_pct == Some("25")
  assert resp.limits.max_institution_pct == None
  assert list.map(resp.limit_breaches, fn(b) { b.scope })
    == ["asset", "asset", "issuer", "issuer"]
  let assert [first_breach, ..] = resp.limit_breaches
  assert first_breach.excess_brl == "6129.62"
  let assert Some(fgc) = resp.fgc
  assert fgc.per_institution_limit == Some("250000")
  assert fgc.verified_on == Some("2026-12-08")
  assert fgc.global_cap_brl == "1000000.00"
  assert fgc.groups
    == [
      types.FgcGroup(
        key: "banco horizonte",
        issuer_group: "Banco Horizonte",
        covered_brl: "10012.40",
        within_limit_brl: "10012.40",
        above_limit_brl: "0.00",
      ),
    ]
}

pub fn decode_phase6_liquidity_get_fixture_test() {
  let raw = load_fixture("liquidity_get.json")
  let assert Ok(resp) = json.parse(raw, types.liquidity_get_response_decoder())
  assert resp.horizon_months == 36
  assert list.map(resp.buckets, fn(b) { b.band })
    == ["immediate", "days", "month", "at_maturity", "restricted", "illiquid"]
  assert resp.reserve
    == types.ReserveCheck(
      status: "short",
      rule_amount: None,
      rule_months: Some("6"),
      monthly_expense: Some("9100.00"),
      required: Some("54600.00"),
      available: "0.00",
      shortfall: Some("54600.00"),
    )
  let assert [month] = resp.maturities
  assert month.month == "2028-12"
  let assert [item] = month.items
  assert item.maturity_date == "2028-12-03"
  assert item.matured == False
}

pub fn decode_phase6_stress_test_run_fixture_test() {
  let raw = load_fixture("stress_test_run.json")
  let assert Ok(resp) =
    json.parse(raw, types.stress_test_run_response_decoder())
  // Five builtin examples without percentages (Q-62) and one filled scenario.
  let #(empty, filled) = list.partition(resp.results, fn(r) { r.empty })
  assert list.length(empty) == 5
  let assert [scenario] = filled
  let assert Some(ref) = scenario.stress_scenario
  assert ref.name == "Queda da bolsa e do dolar"
  assert ref.builtin == False
  assert scenario.shocks
    == [
      #("equity_br", "-30"),
      #("equity_foreign", "-20"),
      #("interest_rate_pp", "2"),
      #("usd_brl", "-10"),
    ]
  assert scenario.total
    == types.StressTotals(
      before: "46701.90",
      after: "42070.45",
      loss: "4631.45",
      loss_pct: "9.92",
    )
  assert list.map(scenario.top_contributors, fn(c) { c.asset_name })
    == ["Global Index ETF Exemplo", "Companhia Exemplo ON"]
  assert list.length(scenario.approximations) == 1
}

pub fn decode_phase6_risk_history_get_fixture_test() {
  let raw = load_fixture("risk_history_get.json")
  let assert Ok(resp) =
    json.parse(raw, types.risk_history_get_response_decoder())
  assert resp.period == "12m"
  assert resp.daily_returns == 7
  assert resp.complete_months == 11
  assert resp.volatility_pct == None
  assert resp.max_drawdown == None
  assert resp.worst_month
    == Some(types.MonthReturn(month: "2026-01", return_pct: "0.00"))
  assert resp.insufficient == ["volatility", "max_drawdown"]
}

pub fn decode_phase6_goal_list_fixture_test() {
  let raw = load_fixture("goal_list.json")
  let assert Ok(resp) = json.parse(raw, types.goal_list_response_decoder())
  let assert [first, second] = resp.items
  assert first.goal.name == "Entrada do apartamento"
  assert first.goal.kind == "amount"
  assert first.goal.target_date == Some("2030-12-07")
  assert first.progress_pct == Some("6.34")
  // `base` first, then the other scenarios.
  assert first.projected
    == [#("base", Some("2042-02-07")), #("pessimistic", Some("2044-10-07"))]
  assert first.required_monthly_contribution_brl == Some("8704.40")
  assert first.slack_months == Some(-134)
  assert second.goal.kind == "financial_independence"
  let assert Some(used) = resp.assumptions_used
  assert list.key_find(used.sources, "expected_real_return") == Ok("policy")
}

pub fn decode_phase6_projection_run_fixture_test() {
  let raw = load_fixture("projection_run.json")
  let assert Ok(resp) = json.parse(raw, types.projection_run_response_decoder())
  assert resp.months == 120
  assert resp.granularity == "year"
  assert list.map(resp.scenarios, fn(s) { s.name }) == ["base", "pessimistic"]
  let assert [base, _] = resp.scenarios
  assert base.annual_return_pct == "5.10"
  assert base.monthly_contribution_brl == "1607.46"
  // Every point carries its date: the dashboard does not compute dates.
  let assert [_, year1, ..] = base.points
  assert year1.month == 12
  assert year1.date == Some("2027-12-07")
  assert year1.real == "53055.04"
  assert list.length(base.points) == 11
  let assert [goal, _] = base.goals
  assert goal.date == None
  let assert Some(warning) = goal.unavailable
  assert warning.code == "not_reached"
  let assert Some(sim) = resp.simulation
  assert sim.runs == 200
  let assert [_, band1, ..] = sim.bands
  assert band1
    == types.SimulationBand(
      month: 12,
      date: Some("2027-12-07"),
      p10: "49424.43",
      p50: "53139.39",
      p90: "56169.23",
    )
  assert list.length(sim.notes) == 2
  // Assumption values flattened into sorted paths.
  assert list.key_find(
      resp.assumptions_used.values,
      "expected_real_return.acoes_br",
    )
    == Ok("6")
  assert list.key_find(
      resp.assumptions_used.values,
      "scenarios.pessimistic.expected_real_return.fiis",
    )
    == Ok("2.5")
  assert resp.assumptions_used.derived_monthly_contribution_brl
    == Some("1607.46")
  let paths = list.map(resp.assumptions_used.values, fn(pair) { pair.0 })
  assert paths == list.sort(paths, string.compare)
  let assert [contribution_warning] = resp.warnings
  assert contribution_warning.code == "contribution_derived"
}

/// The dimensions and scopes the Risco screen offers are the ones
/// `exposure_get` accepts, as the MCP catalog snapshot shows them.
pub fn phase6_exposure_selectors_match_the_tool_schema_test() {
  let catalog =
    read_text_file(
      "../crates/pfip-mcp/tests/snapshots/mcp_compliance__phase8_mcp_tool_catalog.snap",
    )
  assert catalog != ""
  let assert Ok(#(_, after)) =
    string.split_once(catalog, "\"name\": \"exposure_get\"")
  let assert Ok(#(exposure_tool, _)) =
    string.split_once(after, "\"outputSchema\"")
  list.each(route.exposure_dimensions, fn(dimension) {
    assert string.contains(exposure_tool, "\"" <> dimension <> "\"")
  })
  assert string.contains(exposure_tool, "\"investable\"")
  assert string.contains(exposure_tool, "\"total\"")
}

// ---------------------------------------------------------------------------
// Phase 7 — taxes
// ---------------------------------------------------------------------------

pub fn decode_phase7_tax_month_get_fixture_test() {
  let raw = load_fixture("tax_month_get.json")
  let assert Ok(resp) = json.parse(raw, types.tax_month_response_decoder())
  assert resp.month == "2026-11"
  assert resp.closed == True
  assert resp.rule_set
    == types.TaxRuleSetRef(
      id: "br-2026-07",
      valid_from: "2026-07-01",
      valid_to: None,
      verified_on: "2026-12-09",
      verified_through: Some(2026),
    )
  assert list.map(resp.categories, fn(c) { c.category })
    == ["exchange_common", "day_trade", "fii_fiagro", "crypto"]
  let assert Ok(common) =
    list.find(resp.categories, fn(c) { c.category == "exchange_common" })
  assert list.map(common.lines, fn(l) { l.line }) == ["stocks", "etf_bdr"]
  let assert Some(exemption) = common.exemption
  assert exemption.limit_brl == "20000"
  assert exemption.applied == False
  assert common.reporting == None
  let assert Ok(fii) =
    list.find(resp.categories, fn(c) { c.category == "fii_fiagro" })
  assert fii.sales_total_brl == "1100.00"
  assert fii.result_brl == "80.00"
  assert fii.tax_base_brl == "80.00"
  assert fii.rate_pct == "20"
  assert fii.tax_brl == "16.00"
  assert fii.needs_review == False
  assert fii.review_reasons == []
  let assert Ok(crypto) =
    list.find(resp.categories, fn(c) { c.category == "crypto" })
  let assert Some(reporting) = crypto.reporting
  assert reporting.limit_brl == "35000"
  assert reporting.exceeded == False
  assert reporting.note != ""
  assert resp.irrf.recorded_brl == "0"
  assert resp.irrf.expected_brl == "0"
  assert resp.exchange_tax_due_brl == "16.00"
  assert resp.crypto_tax_due_brl == "0"
  assert resp.operations.count == 1
  assert resp.operations.truncated == False
  let assert [op] = resp.operations.items
  assert op.asset == "XPTO11"
  assert op.date == "2026-11-18"
  assert op.quantity == "10"
  assert op.sale_brl == "1100.00"
  assert op.cost_brl == "1020.00"
  assert op.result_brl == "80.00"
  assert op.line == None
  let assert [darf] = resp.darfs
  assert darf.period == "2026-11"
  assert darf.revenue_code == "6015"
  assert darf.amount_brl == "16.00"
  assert darf.due_date == "2026-12-30"
  assert darf.status == "due"
  assert darf.overdue == False
  assert resp.needs_review == False
  assert string.starts_with(resp.disclaimer, "Apuração de apoio")
}

pub fn decode_phase7_tax_darf_list_fixture_test() {
  let raw = load_fixture("tax_darf_list.json")
  let assert Ok(resp) = json.parse(raw, types.tax_darf_list_response_decoder())
  assert resp.as_of == "2026-12-07"
  assert resp.totals == types.TaxDarfTotals(due_brl: "16.00", paid_brl: "11.89")
  let assert [paid, due] = resp.items
  assert paid.period == "2026-09"
  assert paid.status == "paid"
  assert paid.paid_brl == "11.89"
  assert paid.balance_brl == "0"
  let assert [payment] = paid.payments
  assert payment.paid_on == "2026-10-28"
  assert due.period == "2026-11"
  assert due.status == "due"
  assert due.balance_brl == "16.00"
  assert due.due_date == "2026-12-30"
  assert due.payments == []
  assert resp.disclaimer != ""
}

pub fn decode_phase7_tax_year_get_fixture_test() {
  let raw = load_fixture("tax_year_get.json")
  let assert Ok(resp) = json.parse(raw, types.tax_year_response_decoder())
  assert resp.year == 2026
  assert resp.closed == False
  assert resp.rule_set_id == "br-2026-07"
  // Bens e Direitos: group/code with its status and reasons.
  assert list.map(resp.assets, fn(a) { a.asset })
    == ["ABCD3", "CDB-HORIZ-110", "XPTO11", "VOOX"]
  let assert [stock, ..] = resp.assets
  assert stock.group == "03"
  assert stock.code == "01"
  assert stock.code_status == "secondary_source"
  assert stock.quantity_end == "102"
  assert stock.cost_end_brl == "3325.00"
  assert stock.needs_review == True
  assert list.map(stock.review_reasons, fn(r) { r.code })
    == ["code_unverified", "rules_not_reverified"]
  // A reason without `refers_to` decodes with an empty list.
  assert list.all(stock.review_reasons, fn(r) { r.refers_to == [] })
  // Income blocks.
  assert resp.exempt_income.total_brl == "55.00"
  let assert [fii_income, dividends] = resp.exempt_income.items
  assert fii_income.asset == Some("XPTO11")
  assert fii_income.amount_brl == "40.00"
  assert fii_income.note != None
  assert dividends.amount_brl == "15.00"
  assert dividends.note == None
  assert resp.exclusive_income.total_brl == "25.50"
  let assert [jcp] = resp.exclusive_income.items
  assert jcp.line == "jcp"
  assert jcp.gross_brl == "30.00"
  assert jcp.withheld_brl == "4.50"
  assert jcp.amount_brl == "25.50"
  assert resp.review_income.items == []
  // Month by month.
  assert list.length(resp.variable_income) == 12
  let assert Ok(september) =
    list.find(resp.variable_income, fn(r) { r.month == "2026-09" })
  assert september.irrf_recorded_brl == "0.11"
  assert september.tax_due_brl == "11.89"
  assert september.paid_brl == "11.89"
  let assert Ok(fii_september) =
    list.find(september.categories, fn(c) { c.category == "fii_fiagro" })
  assert fii_september.result_brl == "60.00"
  assert fii_september.tax_brl == "12.00"
  assert list.length(resp.crypto) == 12
  // Exterior, with its own reasons.
  let assert Some(foreign) = resp.foreign
  assert foreign.year == 2026
  assert foreign.rate_pct == "15"
  assert foreign.needs_review == True
  let assert [incomplete] = foreign.review_reasons
  assert incomplete.code == "incomplete_history"
  assert incomplete.refers_to == ["Conta Internacional Exemplo"]
  // Balances, checks and components.
  assert list.map(resp.loss_balances, fn(b) { b.category })
    == ["exchange_common", "day_trade", "fii_fiagro", "foreign"]
  assert resp.irrf_unused_brl == "0"
  let assert [check] = resp.withholding_checks
  assert check.kind == "jcp"
  assert check.entry_ids == [7]
  assert check.asset == Some("ABCD3")
  assert check.period == "2026-11-25"
  assert check.expected_brl == "5.25"
  assert check.recorded_brl == "4.50"
  assert check.difference_brl == "0.75"
  assert resp.come_cotas == []
  assert resp.balance_accounts == []
  let assert Some(components) = resp.minimum_tax_components
  assert components.dividends_brl == "15.00"
  assert components.jcp_brl == "30.00"
  assert components.exchange_net_result_brl == "140.00"
  assert components.note != ""
  assert resp.needs_review == True
  assert list.map(resp.review_reasons, fn(r) { r.code })
    == [
      "incomplete_history",
      "code_unverified",
      "rules_not_reverified",
      "withholding_mismatch",
    ]
  let assert Ok(codes) =
    list.find(resp.review_reasons, fn(r) { r.code == "code_unverified" })
  assert codes.refers_to == ["03/01", "04/02", "07/03", "07/99"]
}

/// The `darf_due` alert keeps its subject month and its balance apart from
/// the text, like the other alerts.
pub fn decode_phase7_darf_due_alert_test() {
  let raw =
    "{\"id\":31,\"kind\":\"darf_due\",\"severity\":\"attention\","
    <> "\"status\":\"open\",\"subject\":{\"kind\":\"month\","
    <> "\"ref\":\"2026-11\",\"label\":\"11/2026\"},"
    <> "\"title\":\"DARF de 11/2026 vence em 30/12/2026\",\"body\":\"Código 6015.\","
    <> "\"data\":{\"tax\":\"exchange\",\"period\":\"2026-11\","
    <> "\"revenue_code\":\"6015\",\"due_date\":\"2026-12-30\","
    <> "\"days_left\":5,\"overdue\":false,\"total_brl\":\"16.00\","
    <> "\"balance_brl\":\"16.00\"},"
    <> "\"created_at\":\"2026-12-25T12:00:00Z\"}"
  let assert Ok(alert) = json.parse(raw, types.alert_item_decoder())
  assert alert.kind == "darf_due"
  assert alert.subject.kind == "month"
  assert alert.subject.reference == "2026-11"
  assert alert.balance_brl == Some("16.00")
  assert alert.value_brl == None
}

// ---------------------------------------------------------------------------
// Phase 8: connections (`wallet_balance_get`, `connection_list`)
// ---------------------------------------------------------------------------

pub fn decode_phase8_wallet_balance_get_fixture_test() {
  let raw = load_fixture("wallet_balance_get.json")
  let assert Ok(resp) =
    json.parse(raw, types.wallet_balance_get_response_decoder())
  // The stored readings: nothing was read now.
  assert resp.refreshed == False
  assert list.map(resp.accounts, fn(a) { a.account_id }) == [4, 5, 6]
  let assert [wallet, coinbase, open_finance] = resp.accounts
  assert wallet.account_name == "Carteira propria Exemplo"
  assert wallet.source == "wallet_sync"
  assert wallet.read_at == Some("2026-12-07T12:00:00Z")
  assert wallet.suggestion == None
  assert wallet.unreadable == []
  // ETH on two networks differs from the ledger; quantities stay as text, with
  // the token's scale on the network side.
  let assert [eth, usdx] = wallet.assets
  assert eth.asset_id == 7
  assert eth.symbol == Some("ETH")
  assert eth.name == "Ether"
  assert eth.status == "mismatch"
  assert eth.chain_quantity == Some("1.250000000000000000")
  assert eth.ledger_quantity == "1.2491"
  assert eth.difference == Some("0.000900000000000000")
  assert eth.unreadable_networks == []
  assert eth.networks
    == [
      types.WalletNetworkBalance(
        network: "arbitrum",
        quantity: "0.250000000000000000",
        block_ref: Some("280000000"),
      ),
      types.WalletNetworkBalance(
        network: "ethereum",
        quantity: "1.000000000000000000",
        block_ref: Some("21000000"),
      ),
    ]
  assert usdx.status == "match"
  assert usdx.difference == Some("0.000000")
  // The Coinbase account reads its balances on the `coinbase` network, with no
  // block.
  assert coinbase.account_name == "Coinbase Exemplo"
  assert coinbase.source == "coinbase_sync"
  let assert [cb_eth] = coinbase.assets
  assert cb_eth.symbol == Some("ETH")
  let assert [cb_network] = cb_eth.networks
  assert cb_network.network == "coinbase"
  assert cb_network.block_ref == None
  // Phase 9: the account linked to a Meu Pluggy item is read by `pluggy_sync`,
  // on the `pluggy` network (the institution), at the item's last update.
  assert open_finance.account_name == "Corretora Exemplo (Open Finance)"
  assert open_finance.source == "pluggy_sync"
  assert open_finance.read_at == Some("2026-12-07T09:00:00Z")
  let assert [stock] = open_finance.assets
  assert stock.symbol == Some("EXPL3")
  assert stock.status == "match"
  assert stock.chain_quantity == Some("10")
  assert stock.ledger_quantity == "10"
  let assert [institution] = stock.networks
  assert institution.network == "pluggy"
  assert institution.block_ref == None
}

/// Phase 9: a `pluggy_sync` account with no reading yet, and one whose asset
/// does not appear at the institution (`not_on_chain`).
pub fn decode_phase9_wallet_balance_pluggy_sync_test() {
  let raw =
    "{\"refreshed\":true,\"accounts\":["
    <> "{\"account_id\":21,\"account_name\":\"Banco Ficticio\","
    <> "\"source\":\"pluggy_sync\",\"read_at\":null,\"assets\":[],"
    <> "\"unreadable\":[],\"suggestion\":\"Rode a rotina pluggy_sync.\"},"
    <> "{\"account_id\":22,\"account_name\":\"Corretora Ficticia\","
    <> "\"source\":\"pluggy_sync\",\"read_at\":\"2026-12-10T12:12:00Z\","
    <> "\"assets\":[{\"asset_id\":50,\"symbol\":\"FICT11\",\"name\":\"Fundo Ficticio\","
    <> "\"chain_quantity\":\"0\",\"ledger_quantity\":\"3\",\"difference\":\"-3\","
    <> "\"status\":\"not_on_chain\",\"networks\":[],\"unreadable_networks\":[]}],"
    <> "\"unreadable\":[]}]}"
  let assert Ok(resp) =
    json.parse(raw, types.wallet_balance_get_response_decoder())
  let assert [unread, read] = resp.accounts
  assert unread.source == "pluggy_sync"
  assert unread.read_at == None
  assert unread.suggestion == Some("Rode a rotina pluggy_sync.")
  assert read.source == "pluggy_sync"
  let assert [fund] = read.assets
  assert fund.status == "not_on_chain"
  assert fund.difference == Some("-3")
  assert fund.networks == []
}

/// No reading yet: `read_at` is null, with the suggestion; an unreadable asset
/// has no `chain_quantity` nor `difference`, and its reason comes explained.
pub fn decode_phase8_wallet_balance_without_reading_and_unreadable_test() {
  let raw =
    "{\"refreshed\":true,\"accounts\":["
    <> "{\"account_id\":12,\"account_name\":\"Carteira Exemplo\","
    <> "\"source\":\"wallet_sync\",\"read_at\":null,\"assets\":[],"
    <> "\"unreadable\":[],\"suggestion\":\"Rode a rotina wallet_sync.\"},"
    <> "{\"account_id\":13,\"account_name\":\"Carteira Dois\","
    <> "\"source\":\"wallet_sync\",\"read_at\":\"2026-12-10T23:10:03Z\","
    <> "\"assets\":[{\"asset_id\":40,\"symbol\":\"SOL\",\"name\":\"Solana\","
    <> "\"ledger_quantity\":\"2\",\"status\":\"unreadable\",\"networks\":[],"
    <> "\"unreadable_networks\":[\"solana\"]}],"
    <> "\"unreadable\":[{\"asset_id\":40,\"symbol\":\"SOL\","
    <> "\"network\":\"solana\",\"reason\":\"not_configured\","
    <> "\"message\":\"Nenhum provedor configurado para a rede.\"}]}]}"
  let assert Ok(resp) =
    json.parse(raw, types.wallet_balance_get_response_decoder())
  assert resp.refreshed == True
  let assert [empty, unreadable] = resp.accounts
  assert empty.read_at == None
  assert empty.suggestion == Some("Rode a rotina wallet_sync.")
  let assert [sol] = unreadable.assets
  assert sol.chain_quantity == None
  assert sol.difference == None
  assert sol.unreadable_networks == ["solana"]
  assert unreadable.unreadable
    == [
      types.WalletUnreadable(
        asset_id: 40,
        symbol: Some("SOL"),
        network: "solana",
        reason: "not_configured",
        message: "Nenhum provedor configurado para a rede.",
      ),
    ]
}

pub fn decode_phase8_connection_list_fixture_test() {
  let raw = load_fixture("connection_list.json")
  let assert Ok(resp) =
    json.parse(raw, types.connection_list_response_decoder())
  let assert [wallet, coinbase, open_finance] = resp.connections
  // The wallet: every network has a provider, so it is configured.
  assert wallet.kind == "wallet"
  assert wallet.account_id == Some(4)
  assert wallet.account_name == Some("Carteira propria Exemplo")
  assert wallet.configured == True
  assert wallet.networks
    == [
      types.ConnectionNetwork(network: "ethereum", provider: Some("alchemy")),
      types.ConnectionNetwork(network: "arbitrum", provider: Some("alchemy")),
    ]
  assert wallet.permissions == None
  assert wallet.auto_commit == None
  assert wallet.open_alerts
    == types.ConnectionOpenAlerts(
      wallet_mismatch: 1,
      batch_review: 0,
      connection_attention: 0,
    )
  let assert Some(wallet_run) = wallet.last_run
  assert wallet_run.status == "ok"
  assert wallet_run.started_at == "2026-12-07T12:00:00Z"
  assert wallet_run.finished_at == Some("2026-12-07T12:00:02Z")
  // The summary keeps the scalar counts as text; nested objects stay out.
  assert list.key_find(wallet_run.summary, "assets_read") == Ok("2")
  assert list.key_find(wallet_run.summary, "partial") == Ok("não")
  assert list.key_find(wallet_run.summary, "alerts") == Error(Nil)
  assert list.key_find(wallet_run.summary, "statuses") == Error(Nil)
  // The Coinbase key: read-only permissions with the check date, never the key.
  assert coinbase.kind == "coinbase"
  assert coinbase.account_id == Some(5)
  assert coinbase.configured == True
  assert coinbase.networks == []
  assert coinbase.permissions
    == Some(types.ConnectionPermissions(
      can_view: True,
      can_trade: False,
      can_transfer: False,
      checked_at: "2026-12-07T12:00:00Z",
    ))
  assert coinbase.auto_commit == Some(False)
  assert coinbase.open_alerts
    == types.ConnectionOpenAlerts(
      wallet_mismatch: 0,
      batch_review: 1,
      connection_attention: 0,
    )
  let assert Some(coinbase_run) = coinbase.last_run
  assert list.key_find(coinbase_run.summary, "batch_id") == Ok("3")
  assert !string.contains(raw, "private")
  // Phase 9: the account linked to a Meu Pluggy item, with the credential and
  // the item's state at the last run; never the item id.
  assert coinbase.pluggy == None
  assert wallet.pluggy == None
  assert open_finance.kind == "pluggy"
  assert open_finance.account_id == Some(6)
  assert open_finance.account_name == Some("Corretora Exemplo (Open Finance)")
  assert open_finance.configured == True
  assert open_finance.auto_commit == Some(False)
  assert open_finance.open_alerts
    == types.ConnectionOpenAlerts(
      wallet_mismatch: 0,
      batch_review: 1,
      connection_attention: 1,
    )
  assert open_finance.pluggy
    == Some(types.PluggyConnectionView(
      secret_registered_on: None,
      secret_age_days: None,
      payment_check: Some("no_check"),
      payment_checked_at: Some("2026-12-07T12:00:00Z"),
      item: Some(
        types.PluggyItemView(
          item_status: Some("UPDATED"),
          execution_status: Some("SUCCESS"),
          error_code: None,
          last_updated_at: Some("2026-12-07T09:00:00Z"),
          consent_expires_at: Some("2026-12-27"),
          outcome: "read",
          checked_at: "2026-12-07T12:00:00Z",
          unresolved_investments: [],
        ),
      ),
    ))
  let assert Some(pluggy_run) = open_finance.last_run
  assert list.key_find(pluggy_run.summary, "payment_check") == Ok("no_check")
  assert list.key_find(pluggy_run.summary, "items") == Ok("1")
  assert list.key_find(pluggy_run.summary, "item_runs") == Error(Nil)
  assert !string.contains(raw, "item_id")
}

/// Phase 9: a Pluggy credential kept with no linked account (no item), and a
/// linked account whose item has an error, as `connection_list` sends them.
pub fn decode_phase9_connection_list_pluggy_entries_test() {
  let raw =
    "{\"connections\":["
    <> "{\"kind\":\"pluggy\",\"account_id\":null,\"account_name\":null,"
    <> "\"configured\":true,\"networks\":[],"
    <> "\"pluggy\":{\"secret_registered_on\":\"2026-06-20\",\"secret_age_days\":173,"
    <> "\"payment_check\":\"payments_not_allowed\","
    <> "\"payment_checked_at\":\"2026-12-10T23:15:00Z\",\"item\":null},"
    <> "\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0,\"connection_attention\":1}},"
    <> "{\"kind\":\"pluggy\",\"account_id\":21,\"account_name\":\"Banco Ficticio\","
    <> "\"configured\":false,\"networks\":[],\"auto_commit\":true,"
    <> "\"pluggy\":{\"secret_registered_on\":null,\"secret_age_days\":null,"
    <> "\"payment_check\":null,\"payment_checked_at\":null,"
    <> "\"item\":{\"item_status\":\"LOGIN_ERROR\",\"execution_status\":null,"
    <> "\"error_code\":\"USER_AUTHORIZATION_EXPIRED\",\"last_updated_at\":null,"
    <> "\"consent_expires_at\":null,\"outcome\":\"attention\","
    <> "\"checked_at\":\"2026-12-10T23:15:01Z\"}},"
    <> "\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0,\"connection_attention\":2}}]}"
  let assert Ok(resp) =
    json.parse(raw, types.connection_list_response_decoder())
  let assert [credential, linked] = resp.connections
  assert credential.kind == "pluggy"
  assert credential.account_id == None
  assert credential.auto_commit == None
  assert credential.open_alerts.connection_attention == 1
  let assert Some(view) = credential.pluggy
  assert view.secret_registered_on == Some("2026-06-20")
  assert view.secret_age_days == Some(173)
  assert view.payment_check == Some("payments_not_allowed")
  assert view.item == None
  assert linked.account_id == Some(21)
  assert linked.configured == False
  assert linked.auto_commit == Some(True)
  let assert Some(types.PluggyConnectionView(item: Some(item), ..)) =
    linked.pluggy
  assert item.item_status == Some("LOGIN_ERROR")
  assert item.execution_status == None
  assert item.error_code == Some("USER_AUTHORIZATION_EXPIRED")
  assert item.consent_expires_at == None
  assert item.outcome == "attention"
  assert item.unresolved_investments == []
  assert linked.open_alerts.connection_attention == 2
}

/// Fase 9, section 2.12: the investments the routine found no asset for, with
/// the fields the institution sent; never a quantity nor a value.
pub fn decode_phase9_connection_list_unresolved_investments_test() {
  let raw =
    "{\"connections\":["
    <> "{\"kind\":\"pluggy\",\"account_id\":21,\"account_name\":\"Banco Ficticio\","
    <> "\"configured\":true,\"networks\":[],\"auto_commit\":false,"
    <> "\"pluggy\":{\"payment_check\":\"no_check\","
    <> "\"item\":{\"item_status\":\"UPDATED\",\"outcome\":\"read\","
    <> "\"checked_at\":\"2026-12-10T23:15:01Z\","
    <> "\"unresolved_investments\":["
    <> "{\"investment_id\":\"7c4f0b6e-0000-4000-8000-0000000000a1\","
    <> "\"name\":\"Tesouro IPCA+ 2029\",\"kind\":\"treasury\","
    <> "\"isin\":\"BRFICTTESO01\",\"maturity_date\":\"2029-05-15\","
    <> "\"issuer\":\"Tesouro Nacional\",\"issuer_cnpj\":\"00000000000272\"},"
    <> "{\"investment_id\":\"7c4f0b6e-0000-4000-8000-0000000000a2\","
    <> "\"kind\":\"bank_bond\"}]}},"
    <> "\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0,\"connection_attention\":0}}]}"
  let assert Ok(resp) =
    json.parse(raw, types.connection_list_response_decoder())
  let assert [linked] = resp.connections
  let assert Some(types.PluggyConnectionView(item: Some(item), ..)) =
    linked.pluggy
  assert item.unresolved_investments
    == [
      types.UnresolvedInvestment(
        investment_id: "7c4f0b6e-0000-4000-8000-0000000000a1",
        name: Some("Tesouro IPCA+ 2029"),
        kind: "treasury",
        code: None,
        isin: Some("BRFICTTESO01"),
        maturity_date: Some("2029-05-15"),
        issuer: Some("Tesouro Nacional"),
      ),
      types.UnresolvedInvestment(
        investment_id: "7c4f0b6e-0000-4000-8000-0000000000a2",
        name: None,
        kind: "bank_bond",
        code: None,
        isin: None,
        maturity_date: None,
        issuer: None,
      ),
    ]
}

/// A `connection_list` from before Phase 9 (no `pluggy`, no
/// `connection_attention`, no `open_alerts` at all) still decodes.
pub fn decode_phase9_connection_list_old_payload_test() {
  let raw =
    "{\"connections\":["
    <> "{\"kind\":\"coinbase\",\"account_id\":5,\"account_name\":\"Coinbase Exemplo\","
    <> "\"configured\":true,\"networks\":[],\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":2}},"
    <> "{\"kind\":\"wallet\",\"account_id\":4,\"account_name\":\"Carteira Exemplo\","
    <> "\"configured\":true}]}"
  let assert Ok(resp) =
    json.parse(raw, types.connection_list_response_decoder())
  let assert [coinbase, wallet] = resp.connections
  assert coinbase.pluggy == None
  assert coinbase.open_alerts
    == types.ConnectionOpenAlerts(
      wallet_mismatch: 0,
      batch_review: 2,
      connection_attention: 0,
    )
  assert wallet.pluggy == None
  assert wallet.networks == []
  assert wallet.last_run == None
  assert wallet.open_alerts
    == types.ConnectionOpenAlerts(
      wallet_mismatch: 0,
      batch_review: 0,
      connection_attention: 0,
    )
}

/// A Coinbase key kept with no account marked `sync`, and a wallet network
/// with no provider.
pub fn decode_phase8_connection_without_account_or_provider_test() {
  let raw =
    "{\"connections\":["
    <> "{\"kind\":\"wallet\",\"account_id\":12,\"account_name\":\"Carteira Exemplo\","
    <> "\"configured\":false,\"networks\":[{\"network\":\"bnb\",\"provider\":null}],"
    <> "\"last_run\":null,\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":0}},"
    <> "{\"kind\":\"coinbase\",\"account_id\":null,\"account_name\":null,"
    <> "\"configured\":true,\"networks\":[],\"last_run\":null,"
    <> "\"open_alerts\":{\"wallet_mismatch\":0,\"batch_review\":2}}]}"
  let assert Ok(resp) =
    json.parse(raw, types.connection_list_response_decoder())
  let assert [wallet, key_only] = resp.connections
  assert wallet.configured == False
  assert wallet.networks
    == [types.ConnectionNetwork(network: "bnb", provider: None)]
  assert wallet.last_run == None
  assert key_only.account_id == None
  assert key_only.account_name == None
  assert key_only.permissions == None
  assert key_only.open_alerts.batch_review == 2
}
