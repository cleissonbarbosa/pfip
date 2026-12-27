import api/types
import gleam/list
import gleam/option.{None, Some}
import gleam/string
import lustre/attribute
import lustre/element
import lustre/element/html
import page/common
import route
import ui/ai_prompt
import ui/badge
import ui/browser
import ui/chart
import ui/controls
import ui/detail_panel
import ui/dialog
import ui/shell

type TestMsg {
  ToggleChart
  CopyPrompt
  BackToRow
  SelectTheme(shell.ThemePref)
  ToggleReducedTransparency
  SetThemeMenuOpen(Bool)
  ToggleDiscreet
  ToggleMobileNav
  CloseMobileNav
  InputText(String)
  ConfirmAction
  CancelAction
  KeepDialog
}

@external(javascript, "./test_fs.ffi.mjs", "fileExists")
fn file_exists(relative_path: String) -> Bool

@external(javascript, "./test_fs.ffi.mjs", "readTextFile")
fn read_text_file(relative_path: String) -> String

// ---------------------------------------------------------------------------
// Badge tests
// ---------------------------------------------------------------------------

pub fn badge_renders_accessible_portuguese_labels_and_icons_test() {
  let cases = [
    #(badge.up_to_date(), "Em dia", "pfip-badge--positive"),
    #(badge.stale_valuation(), "Avaliação vencida", "pfip-badge--warning"),
    #(badge.missing_balance(), "Saldo ausente", "pfip-badge--warning"),
    #(badge.closed_account(), "Encerrada", "pfip-badge--neutral"),
    #(badge.stale_price(), "Cotação vencida", "pfip-badge--warning"),
    #(badge.incomplete_history(), "Histórico incompleto", "pfip-badge--warning"),
    #(badge.voided(), "Anulado", "pfip-badge--critical"),
    #(badge.reserved(), "Reservado", "pfip-badge--info"),
  ]

  cases
  |> check_badges
}

fn check_badges(
  items: List(#(element.Element(TestMsg), String, String)),
) -> Nil {
  case items {
    [] -> Nil
    [#(el, expected_label, expected_class), ..rest] -> {
      let html_str = element.to_string(el)
      assert string.contains(html_str, expected_label)
      assert string.contains(html_str, expected_class)
      assert string.contains(html_str, "<svg")
      assert string.contains(html_str, "aria-hidden=\"true\"")
      check_badges(rest)
    }
  }
}

pub fn badge_from_status_maps_canonical_codes_test() {
  assert string.contains(
    element.to_string(badge.from_status("stale_valuation")),
    "Avaliação vencida",
  )
  assert string.contains(
    element.to_string(badge.from_status("missing_balance")),
    "Saldo ausente",
  )
  assert string.contains(element.to_string(badge.from_status("ok")), "Em dia")
}

// ---------------------------------------------------------------------------
// AI prompt shortcut tests
// ---------------------------------------------------------------------------

pub fn ai_prompt_shows_copy_button_and_inline_confirmation_test() {
  let idle_html =
    ai_prompt.view("Atualize o saldo da conta 3", controls.Idle, CopyPrompt)
    |> element.to_string
  assert string.contains(idle_html, "Copiar pedido para a IA")
  assert !string.contains(idle_html, "Pedido copiado")

  let copied_html =
    ai_prompt.view("Atualize o saldo da conta 3", controls.Success, CopyPrompt)
    |> element.to_string
  assert string.contains(copied_html, "Copiar pedido para a IA")
  assert string.contains(copied_html, "Pedido copiado")
  assert string.contains(copied_html, "role=\"status\"")
}

// ---------------------------------------------------------------------------
// Chart & equivalent table tests (including discreet mode non-leakage)
// ---------------------------------------------------------------------------

fn sample_line_spec() -> chart.ChartSpec {
  chart.Line(chart.LineSeries(
    id: "networth-evolution",
    title: "Evolução do patrimônio",
    subtitle: "Patrimônio total em reais",
    period_label: "12 meses",
    currency: "BRL",
    points: [
      chart.LinePoint(
        date: "2026-10-01",
        label: "Out",
        value: Some(980_500.25),
        formatted_value: "R$ 980.500,25",
        partial_coverage: False,
      ),
      chart.LinePoint(
        date: "2026-11-01",
        label: "Nov",
        value: None,
        formatted_value: "—",
        partial_coverage: False,
      ),
      chart.LinePoint(
        date: "2026-12-07",
        label: "Dez",
        value: Some(1_234_567.89),
        formatted_value: "R$ 1.234.567,89",
        partial_coverage: True,
      ),
    ],
    quality_notice: Some("Histórico completo a partir de 01/10/2026."),
  ))
}

fn sample_bar_spec() -> chart.ChartSpec {
  chart.HorizontalBar(chart.HorizontalBarSeries(
    id: "composition-class",
    title: "Composição por classe",
    subtitle: "Participação no patrimônio total",
    denominator_label: "Participação no patrimônio total",
    items: [
      chart.BarItem(
        label: "Renda fixa",
        share_pct: 55.2,
        formatted_pct: "55,20%",
        formatted_value: "R$ 681.481,48",
        has_value: True,
      ),
      chart.BarItem(
        label: "Ações",
        share_pct: 44.8,
        formatted_pct: "44,80%",
        formatted_value: "R$ 553.086,41",
        has_value: True,
      ),
    ],
    quality_notice: None,
  ))
}

pub fn chart_line_toggles_between_custom_element_and_table_test() {
  let spec = sample_line_spec()

  let chart_html =
    chart.view(spec, chart.ChartView, False, ToggleChart, [])
    |> element.to_string
  assert string.contains(chart_html, "<pfip-chart")
  assert string.contains(chart_html, "Ver tabela")
  assert !string.contains(chart_html, "<table")
  assert string.contains(
    chart_html,
    "Histórico completo a partir de 01/10/2026.",
  )

  let table_html =
    chart.view(spec, chart.TableView, False, ToggleChart, [])
    |> element.to_string
  assert !string.contains(table_html, "<pfip-chart")
  assert string.contains(table_html, "<table")
  assert string.contains(table_html, "Ver gráfico")
  assert string.contains(table_html, "07/12/2026")
  assert string.contains(table_html, "R$ 1.234.567,89")
  assert string.contains(table_html, "Cobertura parcial")
  assert string.contains(table_html, "Sem retrato")
}

pub fn chart_line_discreet_hides_chart_and_leaks_zero_raw_amounts_test() {
  let spec = sample_line_spec()

  let discreet_chart_html =
    chart.view(spec, chart.ChartView, True, ToggleChart, [])
    |> element.to_string
  assert string.contains(discreet_chart_html, "Gráfico oculto no modo discreto")
  assert !string.contains(discreet_chart_html, "1.234.567")
  assert !string.contains(discreet_chart_html, "1234567")
  assert !string.contains(discreet_chart_html, "980.500")
  assert !string.contains(discreet_chart_html, "980500")

  let discreet_table_html =
    chart.view(spec, chart.TableView, True, ToggleChart, [])
    |> element.to_string
  assert string.contains(discreet_table_html, "<table")
  assert string.contains(discreet_table_html, "Valor oculto")
  assert string.contains(discreet_table_html, "•••")
  assert string.contains(discreet_table_html, "07/12/2026")
  assert !string.contains(discreet_table_html, "1.234.567")
  assert !string.contains(discreet_table_html, "980.500")
}

pub fn chart_bar_discreet_preserves_percentages_and_leaks_zero_amounts_test() {
  let spec = sample_bar_spec()

  let discreet_chart_html =
    chart.view(spec, chart.ChartView, True, ToggleChart, [])
    |> element.to_string
  assert string.contains(discreet_chart_html, "<pfip-chart")
  assert string.contains(discreet_chart_html, "55,20%")
  assert string.contains(discreet_chart_html, "44,80%")
  assert !string.contains(discreet_chart_html, "681.481")
  assert !string.contains(discreet_chart_html, "553.086")

  let discreet_table_html =
    chart.view(spec, chart.TableView, True, ToggleChart, [])
    |> element.to_string
  assert string.contains(discreet_table_html, "55,20%")
  assert string.contains(discreet_table_html, "44,80%")
  assert string.contains(discreet_table_html, "Valor oculto")
  assert !string.contains(discreet_table_html, "681.481")
  assert !string.contains(discreet_table_html, "553.086")
}

fn sample_projection_spec() -> chart.ChartSpec {
  let point = fn(date: String, value: Float, formatted: String) {
    chart.LinePoint(
      date: date,
      label: date,
      value: Some(value),
      formatted_value: formatted,
      partial_coverage: False,
    )
  }
  chart.Projection(chart.ProjectionSeries(
    id: "goals-projection",
    title: "Projeção do patrimônio investível",
    subtitle: "Em reais de hoje",
    period_label: "07/12/2026 a 07/12/2027",
    currency: "BRL",
    lines: [
      chart.SeriesLine(key: "base", label: "Base", primary: True, points: [
        point("2026-12-07", 31_701.9, "R$ 31.701,90"),
        point("2027-12-07", 53_055.04, "R$ 53.055,04"),
      ]),
      chart.SeriesLine(
        key: "pessimistic",
        label: "Pessimista",
        primary: False,
        points: [
          point("2026-12-07", 31_701.9, "R$ 31.701,90"),
          point("2027-12-07", 51_900.0, "R$ 51.900,00"),
        ],
      ),
    ],
    band: [
      chart.BandPoint(
        date: "2027-12-07",
        low: 49_424.43,
        high: 56_169.23,
        formatted: "R$ 49.424,43 a R$ 56.169,23",
      ),
    ],
    band_label: "Simulação: percentis 10 a 90",
    quality_notice: None,
  ))
}

pub fn chart_projection_lines_band_and_equivalent_table_test() {
  let spec = sample_projection_spec()

  let chart_html =
    chart.view(spec, chart.ChartView, False, ToggleChart, [])
    |> element.to_string
  assert string.contains(chart_html, "<pfip-chart")
  assert string.contains(chart_html, "&quot;unit&quot;:&quot;money&quot;")
  assert string.contains(chart_html, "Simulação: percentis 10 a 90")

  let table_html =
    chart.view(spec, chart.TableView, False, ToggleChart, [])
    |> element.to_string
  assert string.contains(table_html, "<table")
  assert string.contains(table_html, ">Base<")
  assert string.contains(table_html, ">Pessimista<")
  assert string.contains(table_html, "R$ 53.055,04")
  assert string.contains(table_html, "R$ 49.424,43 a R$ 56.169,23")
  // The first date has no band: the cell says so.
  assert string.contains(table_html, "07/12/2026")
}

pub fn chart_projection_discreet_hides_chart_and_amounts_test() {
  let spec = sample_projection_spec()

  let discreet_chart_html =
    chart.view(spec, chart.ChartView, True, ToggleChart, [])
    |> element.to_string
  assert string.contains(discreet_chart_html, "Gráfico oculto no modo discreto")
  assert !string.contains(discreet_chart_html, "53.055")
  assert !string.contains(discreet_chart_html, "53055")
  assert !string.contains(discreet_chart_html, "49.424")

  let discreet_table_html =
    chart.view(spec, chart.TableView, True, ToggleChart, [])
    |> element.to_string
  assert string.contains(discreet_table_html, "Valor oculto")
  assert !string.contains(discreet_table_html, "53.055")
  assert !string.contains(discreet_table_html, "49.424")
}

// ---------------------------------------------------------------------------
// Shell tests (Phase 1 6-item sidebar, active aria-current, discreet aria-pressed)
// ---------------------------------------------------------------------------

fn sample_shell_config(
  current: route.Route,
  discreet: Bool,
  theme_menu_open: Bool,
  sse_status: shell.SseStatus,
) -> shell.ShellConfig(TestMsg) {
  shell.ShellConfig(
    current_route: current,
    oldest_data: Some("2026-12-05"),
    quality: shell.QualityKnown(2),
    pending_imports_count: 2,
    open_alerts: None,
    alert_preview: element.none(),
    theme: shell.System,
    reduced_transparency: False,
    solid_glass: False,
    discreet: discreet,
    theme_menu_open: theme_menu_open,
    mobile_nav_open: False,
    sse_status: sse_status,
    on_select_theme: SelectTheme,
    on_toggle_reduced_transparency: ToggleReducedTransparency,
    on_theme_menu_open: SetThemeMenuOpen,
    on_toggle_discreet: ToggleDiscreet,
    on_toggle_mobile_nav: ToggleMobileNav,
    on_close_mobile_nav: CloseMobileNav,
  )
}

pub fn shell_renders_seventeen_nav_items_in_three_groups_and_active_route_test() {
  let config =
    sample_shell_config(
      route.Positions(
        group_by: "class",
        account_id: None,
        kind: None,
        only_investable: False,
      ),
      True,
      True,
      shell.Connected,
    )
  let rendered =
    shell.view(config, html.h1([], [element.text("Posições")]))
    |> element.to_string

  // Skip link, brand, freshness, pending count
  assert string.contains(rendered, "Ir para o conteúdo")
  assert string.contains(rendered, "PFIP — Ir para Visão geral")
  assert string.contains(rendered, "/pfip-icon-glass.png")
  assert string.contains(rendered, "Dado mais antigo 05/12/2026")
  assert string.contains(rendered, "2 pendências")
  assert string.contains(rendered, "2 lotes em conferência")

  assert string.contains(rendered, "stroke-linecap=\"round\"")
  assert string.contains(rendered, "pfip-nav-label")
  // Q-80: 16 items in three titled groups, always open, in this order.
  assert shell.nav_group_labels()
    == [
      #("Patrimônio", [
        #("/", "Visão geral"),
        #("/accounts", "Contas"),
        #("/positions", "Posições"),
        #("/entries", "Lançamentos"),
        #("/performance", "Rentabilidade"),
        #("/income", "Proventos"),
      ]),
      #("Planejamento", [
        #("/allocation", "Alocação"),
        #("/cashflow", "Fluxo de caixa"),
        #("/risk", "Risco"),
        #("/goals", "Metas"),
        #("/tax", "Impostos"),
      ]),
      #("Operação", [
        #("/imports", "Importações"),
        #("/reports", "Relatórios"),
        #("/alerts", "Alertas"),
        #("/audit", "Auditoria"),
        #("/system", "Sistema"),
      ]),
    ]

  // Each group renders its title and a labelled list, in order.
  let assert [_, after_patrimony] = string.split(rendered, ">Patrimônio<")
  let assert [patrimony, after_planning] =
    string.split(after_patrimony, ">Planejamento<")
  let assert [planning, operation] = string.split(after_planning, ">Operação<")
  assert string.contains(patrimony, ">Rentabilidade<")
  assert string.contains(patrimony, ">Proventos<")
  assert !string.contains(patrimony, ">Alocação<")
  assert string.contains(planning, ">Risco<")
  assert string.contains(planning, ">Metas<")
  assert string.contains(planning, ">Impostos<")
  assert string.contains(planning, ">Fluxo de caixa<")
  assert string.contains(operation, ">Importações<")
  assert string.contains(operation, ">Alertas<")
  assert string.contains(operation, ">Sistema<")
  assert string.contains(rendered, "aria-label=\"Planejamento\"")

  // Active route aria-current="page"
  assert string.contains(rendered, "aria-current=\"page\"")

  // Discreet mode aria-pressed="true"
  assert string.contains(rendered, "aria-pressed=\"true\"")

  // Theme menu options including Reduzir transparência
  assert string.contains(rendered, "<ui-menu-content")
  assert string.contains(rendered, "Claro")
  assert string.contains(rendered, "Escuro")
  assert string.contains(rendered, "Reduzir transparência")
}

pub fn shell_marks_phase6_routes_as_current_page_test() {
  let risk_html =
    shell.view(
      sample_shell_config(
        route.Risk(dimension: "issuer", scope: "total"),
        False,
        False,
        shell.Connected,
      ),
      html.div([], []),
    )
    |> element.to_string
  let assert Ok(#(_, after_current)) =
    string.split_once(risk_html, "aria-current=\"page\"")
  let assert Ok(#(active_item, _)) = string.split_once(after_current, "</a>")
  assert string.contains(active_item, ">Risco<")

  let goals_html =
    shell.view(
      sample_shell_config(route.Goals, False, False, shell.Connected),
      html.div([], []),
    )
    |> element.to_string
  let assert Ok(#(_, after_current)) =
    string.split_once(goals_html, "aria-current=\"page\"")
  let assert Ok(#(active_item, _)) = string.split_once(after_current, "</a>")
  assert string.contains(active_item, ">Metas<")
}

pub fn shell_marks_the_tax_route_as_current_page_test() {
  let tax_html =
    shell.view(
      sample_shell_config(
        route.Tax(month: Some("2026-11"), year: Some(2026)),
        False,
        False,
        shell.Connected,
      ),
      html.div([], []),
    )
    |> element.to_string
  let assert Ok(#(_, after_current)) =
    string.split_once(tax_html, "aria-current=\"page\"")
  let assert Ok(#(active_item, _)) = string.split_once(after_current, "</a>")
  assert string.contains(active_item, ">Impostos<")
  assert string.contains(active_item, "href=\"/tax\"")
}

pub fn shell_marks_phase3_routes_as_current_page_test() {
  let alloc_html =
    shell.view(
      sample_shell_config(route.Allocation, False, False, shell.Connected),
      html.div([], []),
    )
    |> element.to_string
  assert string.contains(
    alloc_html,
    "aria-current=\"page\" class=\"pfip-nav-link pfip-nav-link--active \" href=\"/allocation\"",
  )

  let cashflow_html =
    shell.view(
      sample_shell_config(
        route.Cashflow(Some("2026-12")),
        False,
        False,
        shell.Connected,
      ),
      html.div([], []),
    )
    |> element.to_string
  assert string.contains(
    cashflow_html,
    "aria-current=\"page\" class=\"pfip-nav-link pfip-nav-link--active \" href=\"/cashflow\"",
  )

  let performance_html =
    shell.view(
      sample_shell_config(
        route.Performance("ytd"),
        False,
        False,
        shell.Connected,
      ),
      html.div([], []),
    )
    |> element.to_string
  assert string.contains(
    performance_html,
    "aria-current=\"page\" class=\"pfip-nav-link pfip-nav-link--active \" href=\"/performance\"",
  )

  let income_html =
    shell.view(
      sample_shell_config(route.Income, False, False, shell.Connected),
      html.div([], []),
    )
    |> element.to_string
  assert string.contains(
    income_html,
    "aria-current=\"page\" class=\"pfip-nav-link pfip-nav-link--active \" href=\"/income\"",
  )

  let reports_html =
    shell.view(
      sample_shell_config(
        route.Reports("decisions", None, Some(3)),
        False,
        False,
        shell.Connected,
      ),
      html.div([], []),
    )
    |> element.to_string
  assert string.contains(
    reports_html,
    "aria-current=\"page\" class=\"pfip-nav-link pfip-nav-link--active \" href=\"/reports\"",
  )
}

pub fn phase3_common_labels_and_badges_test() {
  assert common.allocation_status_label("within_band") == "Na banda"
  assert common.allocation_status_label("underweight") == "Abaixo da banda"
  assert common.allocation_status_label("overweight") == "Acima da banda"
  assert string.contains(
    element.to_string(common.allocation_status_badge("within_band")),
    "pfip-badge--positive",
  )
  assert string.contains(
    element.to_string(common.allocation_status_badge("underweight")),
    "pfip-badge--warning",
  )
  assert string.contains(
    element.to_string(common.allocation_status_badge("overweight")),
    "pfip-badge--warning",
  )
  assert common.band_type_label("absolute") == "Absoluta (p.p.)"
  assert common.band_type_label("relative") == "Relativa (% do alvo)"
  assert common.rebalance_mode_label("to_target") == "Até o alvo"
  assert common.rebalance_mode_label("to_band") == "Até a borda da banda"
  assert common.report_kind_label("monthly_close") == "Fechamento mensal"
  assert common.report_kind_label("policy_review") == "Revisão de política"
}

pub fn shell_renders_sse_reconnecting_banner_and_discreet_false_test() {
  let config =
    sample_shell_config(
      route.AccountDetail(7, "positions"),
      False,
      False,
      shell.Reconnecting,
    )
  let rendered =
    shell.view(config, html.div([], []))
    |> element.to_string

  assert string.contains(rendered, "aria-pressed=\"false\"")
  assert string.contains(rendered, "aria-current=\"page\"")
  assert string.contains(rendered, "Reconectando")
  assert string.contains(rendered, "05/12/2026")
}

// ---------------------------------------------------------------------------
// Detail panel tests
// ---------------------------------------------------------------------------

pub fn detail_panel_renders_empty_state_test() {
  let rendered =
    detail_panel.view(detail_panel.DetailPanelConfig(
      selected: None,
      oldest_data: Some("2025-08-12"),
      empty_heading: detail_panel.default_empty_heading,
      removed_notice: None,
    ))
    |> element.to_string

  assert string.contains(rendered, "Todas as contas estão em dia")
  assert string.contains(rendered, "Em dia")
  assert string.contains(rendered, "Dado mais antigo 12/08/2025")
  assert !string.contains(rendered, "pfip-detail-panel--selected")
}

pub fn detail_panel_renders_selected_item_with_ai_prompt_and_back_button_test() {
  let item =
    detail_panel.DetailItem(
      key: "account-3",
      title: "Conta Lume",
      status: badge.missing_balance(),
      effect_summary: "A conta está fora do patrimônio total e da carteira investível.",
      origin: Some("Sem saldo registrado."),
      body: [],
      primary_action: Some(
        html.a([attribute.href("/accounts/3"), attribute.class("pfip-link")], [
          element.text("Abrir conta"),
        ]),
      ),
      ai_prompt_action: Some(#(
        "Registre o saldo atual da conta 3 (Conta Lume).",
        controls.Idle,
        CopyPrompt,
      )),
      on_back_to_row: Some(BackToRow),
    )

  let rendered =
    detail_panel.view(detail_panel.DetailPanelConfig(
      selected: Some(item),
      oldest_data: Some("2025-08-12"),
      empty_heading: detail_panel.default_empty_heading,
      removed_notice: None,
    ))
    |> element.to_string

  assert string.contains(rendered, "pfip-detail-panel--selected")
  assert string.contains(rendered, "Conta Lume")
  assert string.contains(rendered, "Saldo ausente")
  assert string.contains(
    rendered,
    "A conta está fora do patrimônio total e da carteira investível.",
  )
  assert string.contains(rendered, "Abrir conta")
  assert string.contains(rendered, "Copiar pedido para a IA")
  assert string.contains(rendered, "Voltar à linha")
}

// ---------------------------------------------------------------------------
// Dialog tests
// ---------------------------------------------------------------------------

pub fn audit_undo_dialog_renders_effect_summary_and_required_reason_test() {
  let rendered =
    dialog.audit_undo_dialog(dialog.UndoDialogConfig(
      audit_id_label: "#42",
      capability_label: "valuation_record",
      effect_summary: "Restaura o valor declarado anterior do imóvel.",
      reason: "",
      reason_error: Some("Informe o motivo para desfazer."),
      submit_error: None,
      submitting: False,
      on_reason_input: InputText,
      on_confirm: ConfirmAction,
      on_cancel: CancelAction,
      on_dismiss_refused: KeepDialog,
    ))
    |> element.to_string

  // UI SDK gives the pane its role, `aria-modal` and its name and description
  // from these parts when it runs in the browser.
  assert string.contains(rendered, "<ui-dialog-content")
  assert string.contains(rendered, "<ui-dialog-title")
  assert string.contains(rendered, "<ui-dialog-description")
  assert !string.contains(rendered, "role=\"dialog\"")
  assert string.contains(rendered, "Desfazer operação")
  assert string.contains(
    rendered,
    "Restaura o valor declarado anterior do imóvel.",
  )
  assert string.contains(rendered, "Motivo")
  assert string.contains(rendered, "Informe o motivo para desfazer.")
  assert string.contains(rendered, "aria-invalid=\"true\"")
  assert string.contains(rendered, "<ui-textarea")
  assert string.contains(
    rendered,
    "aria-describedby=\"pfip-undo-reason-hint pfip-undo-reason-error\"",
  )
}

pub fn valuation_record_dialog_renders_fields_and_preserves_input_on_error_test() {
  let rendered =
    dialog.valuation_record_dialog(dialog.ValuationDialogConfig(
      title: "Atualizar valor",
      target_label: "Apartamento Centro",
      currency: "BRL",
      amount: "650000,50",
      amount_error: None,
      as_of: "2026-12-07",
      as_of_error: None,
      fx_rate: "",
      fx_rate_error: None,
      note: "Avaliação anual",
      submit_error: Some("Não foi possível gravar agora. Tente novamente."),
      submitting: False,
      submit_label: "Atualizar valor",
      on_amount_input: InputText,
      on_as_of_input: InputText,
      on_fx_rate_input: InputText,
      on_note_input: InputText,
      on_submit: ConfirmAction,
      on_cancel: CancelAction,
      on_dismiss_refused: KeepDialog,
    ))
    |> element.to_string

  assert string.contains(rendered, "Atualizar valor")
  assert string.contains(rendered, "Apartamento Centro")
  assert string.contains(rendered, "650000,50")
  assert string.contains(rendered, "2026-12-07")
  assert !string.contains(rendered, "pfip-valuation-ptax")
  assert string.contains(
    rendered,
    "Não foi possível gravar agora. Tente novamente.",
  )
}

pub fn valuation_fx_rate_requires_positive_exact_decimal_for_foreign_currency_test() {
  assert common.validate_valuation_fx_rate("", "BRL") == Ok(None)
  assert common.validate_valuation_fx_rate(" 5,1234 ", "USD")
    == Ok(Some("5.1234"))
  assert common.validate_valuation_fx_rate("0.0001", "USD")
    == Ok(Some("0.0001"))
  list.each(["", "0", "0,0000", "-1", "1e-4", "5.123,4"], fn(raw) {
    let assert Error(_) = common.validate_valuation_fx_rate(raw, "USD")
  })
}

// ---------------------------------------------------------------------------
// CSS design system verification
// ---------------------------------------------------------------------------

pub fn pfip_css_exists_and_contains_approved_tokens_test() {
  assert file_exists("priv/static/pfip.css")
  let css = read_text_file("priv/static/pfip.css")

  assert string.contains(css, "--color-background: #F3F5FA;")
  assert string.contains(css, "--color-background: #101216;")
  assert string.contains(css, "--color-accent: #0053B3;")
  assert string.contains(css, "--color-accent: #72B7FF;")
  assert string.contains(css, "--glass-tint: rgb(243 245 250 / 84%);")
  assert string.contains(css, "--glass-tint: rgb(16 18 22 / 84%);")
  assert string.contains(css, "--glass-blur: blur(28px) saturate(160%);")
  assert string.contains(css, "--duration-highlight: 1200ms;")
  assert string.contains(css, "scroll-padding-top:")
  assert string.contains(css, "prefers-reduced-transparency: reduce")
  assert string.contains(css, "prefers-reduced-motion: reduce")
  assert string.contains(css, "lining-nums tabular-nums")
  // Shape follows Gleass (ADR 0021): pill, 16px items, 24px surfaces,
  // concentric 8px inside a surface, and a rail for the indicator.
  assert string.contains(css, "--radius-pill: 999px;")
  assert string.contains(css, "--radius-item: 1rem;")
  assert string.contains(css, "--radius-surface: 1.5rem;")
  assert string.contains(css, "--radius-nested: 0.5rem;")
  assert string.contains(css, "--indicator-width: 3px;")
  // Content cards are the Gleass card (ADR 0022): its 28px corners, a 20px
  // inset that keeps inner blocks concentric, and the browser's defaults
  // brought back inside it, stopping at Gleass's own components.
  assert string.contains(css, "--radius-card: 1.75rem;")
  assert string.contains(
    css,
    "--card-padding: calc(var(--radius-card) - var(--radius-nested));",
  )
  assert string.contains(css, "@scope (.pfip-card) to ([data-glass-host]")
  assert !string.contains(css, "--radius-control")
  assert !string.contains(css, "--border-indicator")
  // Group titles are sentence case, like the Gleass group labels.
  assert !string.contains(css, "text-transform: uppercase")
  assert string.contains(css, "--font-sans: system-ui,")
  assert !string.contains(css, "--font-serif")
  assert string.contains(css, "font-optical-sizing: auto")
  assert string.contains(css, "prefers-contrast: more")
  assert string.contains(css, ".pfip-overview-summary")
  // Phase 3 Section 20 layout/component selectors
  assert string.contains(css, ".pfip-alloc-bar")
  assert string.contains(css, ".pfip-alloc-track")
  assert string.contains(css, ".pfip-alloc-band")
  assert string.contains(css, ".pfip-alloc-target-mark")
  assert string.contains(css, ".pfip-alloc-actual")
  assert string.contains(css, ".pfip-sim-card")
  assert string.contains(css, ".pfip-sim-badge")
  assert string.contains(css, ".pfip-cashflow-kpis")
  assert string.contains(css, ".pfip-cashflow-form")
  assert string.contains(css, ".pfip-markdown-reader")
}

// ---------------------------------------------------------------------------
// Content cards (ADR 0022)
// ---------------------------------------------------------------------------

pub fn content_card_is_the_solid_gleass_card_test() {
  let html_str =
    controls.card_as(html.section, "pfip-info-card", [attribute.id("c")], [
      html.p([], [element.text("Texto do cartão")]),
    ])
    |> element.to_string

  assert string.starts_with(html_str, "<section")
  assert string.contains(html_str, "data-glass-card")
  assert string.contains(html_str, "pfip-card pfip-info-card")
  // The card's own corners, and its glass turned off: figures never sit on
  // glass (ADR 0015), and no WebGL context is opened.
  assert string.contains(html_str, "rounded-[28px]")
  assert string.contains(html_str, "data-layer-disabled=\"true\"")
  assert !string.contains(html_str, "backdrop-blur")
  assert string.contains(html_str, "id=\"c\"")
  assert string.contains(html_str, "Texto do cartão")
}

pub fn state_and_chart_blocks_are_content_cards_test() {
  let empty =
    common.empty_state("Sem lançamentos", "Nada no período.", None)
    |> element.to_string
  assert string.contains(empty, "data-glass-card")
  assert string.contains(empty, "pfip-card pfip-state-card")

  let frame =
    chart.frame("demo", "Evolução", "", [], [])
    |> element.to_string
  assert string.contains(frame, "data-glass-card")
  assert string.contains(frame, "pfip-card pfip-chart-block")
  assert string.contains(frame, "id=\"chart-block-demo\"")
}

// ---------------------------------------------------------------------------
// JS FFI smoke tests (events.ffi.mjs + chart_element.ffi.mjs)
// ---------------------------------------------------------------------------

pub fn browser_ffi_loads_and_guards_non_browser_environment_test() {
  assert browser.load_theme() == "system"
  assert browser.load_discreet() == False
  assert browser.load_reduced_transparency() == False
  browser.save_theme("dark")
  browser.save_discreet(True)
  browser.save_reduced_transparency(True)
  browser.apply_document_prefs("system", False, False)
  browser.copy_with_result("teste", fn(_) { Nil })
  browser.scroll_to_element("main-content")
  browser.focus_element("main-content")
  browser.register_chart_element()
  let close =
    browser.open_event_stream("/api/v1/events", fn(_) { Nil }, fn(_) { Nil })
  close()
}

// ---------------------------------------------------------------------------
// Phase 5: the alert bell
// ---------------------------------------------------------------------------

pub fn shell_alert_bell_count_colour_and_written_number_test() {
  let bell = fn(counts) { shell.render_alert_bell(counts) |> element.to_string }

  // Not loaded yet: a neutral link to the screen. The count's slot is held,
  // hidden from sight and from screen readers, so nothing moves when it
  // arrives.
  let unknown = bell(None)
  assert string.contains(unknown, "href=\"/alerts\"")
  assert string.contains(unknown, "pfip-bell--neutral")
  assert string.contains(
    unknown,
    "<span aria-hidden=\"true\" class=\"pfip-bell-count pfip-bell-count--pending\">",
  )

  // Nothing open: neutral, said in words.
  let none_open =
    bell(Some(types.AlertCounts(urgent: 0, attention: 0, info: 0, total: 0)))
  assert string.contains(none_open, "pfip-bell--neutral")
  assert string.contains(none_open, "Nenhum alerta aberto")
  assert !string.contains(none_open, "pfip-bell-count")

  // The colour follows the highest severity; the number comes from `total`.
  let urgent =
    bell(Some(types.AlertCounts(urgent: 1, attention: 6, info: 0, total: 7)))
  assert string.contains(urgent, "pfip-bell--critical")
  assert string.contains(urgent, "7 alertas abertos")
  assert string.contains(urgent, ">7<")

  let attention =
    bell(Some(types.AlertCounts(urgent: 0, attention: 1, info: 2, total: 3)))
  assert string.contains(attention, "pfip-bell--warning")
  assert string.contains(attention, "3 alertas abertos")

  let info_only =
    bell(Some(types.AlertCounts(urgent: 0, attention: 0, info: 1, total: 1)))
  assert string.contains(info_only, "pfip-bell--info")
  assert string.contains(info_only, "1 alerta aberto")

  // The bell is in the top bar of the shell.
  let config =
    shell.ShellConfig(
      ..sample_shell_config(route.System, False, False, shell.Connected),
      open_alerts: Some(types.AlertCounts(
        urgent: 1,
        attention: 0,
        info: 0,
        total: 1,
      )),
    )
  let rendered =
    shell.view(config, html.h1([], [element.text("Sistema")]))
    |> element.to_string
  assert string.contains(rendered, "1 alerta aberto")
  assert string.contains(rendered, "pfip-bell--critical")
}

// ---------------------------------------------------------------------------
// Shared Gleass controls
// ---------------------------------------------------------------------------

fn render_button(button: controls.Button) -> String {
  button
  |> controls.view([attribute.type_("button")], [element.text("Ação")])
  |> element.to_string
}

pub fn button_kind_sets_class_and_glass_material_test() {
  let primary = render_button(controls.button(controls.Primary))
  assert string.contains(primary, "pfip-btn pfip-btn--primary")
  assert string.contains(primary, "data-layer-material=\"tinted\"")

  let danger =
    render_button(controls.button(controls.Danger) |> controls.compact)
  assert string.contains(danger, "pfip-btn pfip-btn--danger pfip-btn--compact")
  assert string.contains(danger, "data-layer-material=\"tinted\"")

  let secondary = render_button(controls.button(controls.Secondary))
  assert string.contains(secondary, "class=")
  assert !string.contains(secondary, "pfip-btn--")
  assert !string.contains(secondary, "tinted")

  let ghost =
    render_button(
      controls.button(controls.Ghost) |> controls.class("pfip-back-to-row"),
    )
  assert string.contains(ghost, "pfip-btn pfip-btn--ghost pfip-back-to-row")
  assert !string.contains(ghost, "tinted")
}

pub fn toggle_button_exposes_pressed_state_test() {
  let on =
    render_button(controls.button(controls.Secondary) |> controls.pressed(True))
  let off =
    render_button(
      controls.button(controls.Secondary) |> controls.pressed(False),
    )
  let plain = render_button(controls.button(controls.Secondary))
  assert string.contains(on, "aria-pressed=\"true\"")
  assert string.contains(off, "aria-pressed=\"false\"")
  assert !string.contains(plain, "aria-pressed")
  // A pressed toggle keeps its selected fill as tinted glass.
  assert string.contains(on, "data-layer-material=\"tinted\"")
  assert !string.contains(off, "tinted")
}

pub fn button_link_keeps_the_native_link_test() {
  let rendered =
    controls.button(controls.Primary)
    |> controls.view_link([attribute.href("/")], [element.text("Início")])
    |> element.to_string
  assert string.starts_with(rendered, "<a ")
  assert string.contains(rendered, "href=\"/\"")
}

pub fn select_list_is_solid_when_the_display_asks_test() {
  let render = fn(solid) {
    controls.select(
      controls.Display(discreet: False, solid:),
      "Conta",
      [#("", "Todas"), #("1", "Conta Exemplo")],
      "",
      InputText,
    )
    |> element.to_string
  }
  assert string.contains(render(True), "data-glass-popup-solid")
  assert !string.contains(render(False), "data-glass-popup-solid")
}

pub fn theme_menu_is_solid_when_the_shell_asks_test() {
  let config =
    sample_shell_config(
      route.Overview("12m", "class", None),
      False,
      False,
      shell.Connected,
    )
  let solid =
    shell.view(shell.ShellConfig(..config, solid_glass: True), html.div([], []))
    |> element.to_string
  let glass = shell.view(config, html.div([], [])) |> element.to_string
  assert string.contains(solid, "data-glass-popup-solid")
  assert !string.contains(glass, "data-glass-popup-solid")
}

pub fn field_ties_label_hint_and_error_to_the_control_test() {
  let with_error =
    controls.field(
      id: "exemplo-valor",
      label: "Valor",
      hint: Some("Até duas casas decimais."),
      error: Some("Informe um valor."),
      control: fn(aria) { controls.input([attribute.name("valor"), ..aria]) },
    )
    |> element.to_string
  assert string.contains(with_error, "for=\"exemplo-valor\"")
  assert string.contains(with_error, "id=\"exemplo-valor\"")
  assert string.contains(
    with_error,
    "aria-describedby=\"exemplo-valor-hint exemplo-valor-error\"",
  )
  assert string.contains(with_error, "aria-invalid=\"true\"")
  assert string.contains(with_error, "role=\"alert\"")

  let clean =
    controls.field(
      id: "exemplo-nota",
      label: "Nota",
      hint: None,
      error: None,
      control: fn(aria) { controls.input(aria) },
    )
    |> element.to_string
  assert !string.contains(clean, "aria-describedby")
  assert !string.contains(clean, "aria-invalid")
  assert !string.contains(clean, "role=\"alert\"")
}

pub fn tab_panels_render_only_the_selected_panel_test() {
  let rendered =
    controls.tab_panels(
      "Seções de exemplo",
      [#("one", "Primeira"), #("two", "Segunda")],
      "two",
      InputText,
      [html.p([], [element.text("Conteúdo da segunda")])],
    )
    |> element.to_string
  assert string.contains(rendered, "<ui-tabs")
  assert string.contains(rendered, "aria-label=\"Seções de exemplo\"")
  assert string.contains(rendered, "Primeira")
  assert string.contains(rendered, "Segunda")
  assert string.contains(rendered, "Conteúdo da segunda")
  assert string.contains(rendered, "activation=\"manual\"")
}

// Every data table sits in `pfip-table-scroll`, the wrapper that scrolls
// sideways and carries the table's surface. A table outside it overflows its
// column: the batch-line table, in an unstyled wrapper, ran under the
// original document in the batch review at 1024px.
pub fn every_data_table_sits_in_the_scrolling_wrapper_test() {
  let sources = [
    "src/page/accounts.gleam", "src/page/allocation.gleam",
    "src/page/audit.gleam", "src/page/cashflow.gleam", "src/page/entries.gleam",
    "src/page/goals.gleam", "src/page/imports.gleam", "src/page/income.gleam",
    "src/page/overview.gleam", "src/page/performance.gleam",
    "src/page/positions.gleam", "src/page/reports.gleam", "src/page/risk.gleam",
    "src/page/system.gleam", "src/page/tax.gleam", "src/ui/chart.gleam",
  ]
  list.each(sources, fn(path) {
    let source = read_text_file(path)
    assert source != ""
    let tables = occurrences(source, "html.table([attribute.class(\"pfip-table")
    let wrappers = occurrences(source, "attribute.class(\"pfip-table-scroll")
    assert #(path, tables) == #(path, wrappers)
    assert !string.contains(source, "pfip-table-wrap")
  })
}

fn occurrences(haystack: String, needle: String) -> Int {
  list.length(string.split(haystack, needle)) - 1
}
