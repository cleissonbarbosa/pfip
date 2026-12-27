//// Cashflow screen (`/cashflow` — Fluxo de caixa · Fase 3).
////
//// Canonical reading order per `docs/interface/design/telas-e-fluxos.md`:
//// 1. Resumo e mês selecionado (KPIs + aviso de baixa confiança < 3 meses)
//// 2. Histórico mensal (tabela clicável de meses AAAA-MM)
//// 3. Registrar ou corrigir mês (`cashflow_record`, preservando mês e entradas)
////
//// ZERO financial calculations happen here — formatting only (`AGENTS.md` rules 2 & 3).

import api/client
import api/types.{
  type CashflowGetResponse, type CashflowMonthView, type CashflowRecordResponse,
  type CashflowSummary,
}
import format
import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/order
import gleam/string
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import page/common
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import route.{type Route}
import ui/badge
import ui/browser
import ui/controls
import ui/icons

pub type Model {
  Model(
    selected_month: Option(String),
    cashflow: Remote(CashflowGetResponse),
    reloading: Bool,
    live_highlight: Bool,
    // Record / edit form state (`cashflow_record`)
    form_month: String,
    form_income: String,
    form_expenses: String,
    form_extra_income: String,
    form_extra_expenses: String,
    form_notes: String,
    form_dirty: Bool,
    form_month_error: Option(String),
    form_income_error: Option(String),
    form_expenses_error: Option(String),
    form_extra_income_error: Option(String),
    form_extra_expenses_error: Option(String),
    submit_error: Option(String),
    save_state: controls.ActionState,
    save_attempt: Int,
    save_feedback: Option(String),
  )
}

pub type Msg {
  GotCashflow(Result(CashflowGetResponse, ApiError))
  SelectMonth(String)
  FocusRecordForm
  MonthInput(String)
  IncomeInput(String)
  ExpensesInput(String)
  ExtraIncomeInput(String)
  ExtraExpensesInput(String)
  NotesInput(String)
  SubmitForm
  GotRecordResult(Result(CashflowRecordResponse, ApiError))
  ResetSave(Int)
  RetryLoad
}

pub fn init(month: Option(String)) -> #(Model, Effect(Msg)) {
  let initial_month = option.unwrap(month, "")
  let model =
    Model(
      selected_month: month,
      cashflow: Loading,
      reloading: False,
      live_highlight: False,
      form_month: initial_month,
      form_income: "",
      form_expenses: "",
      form_extra_income: "",
      form_extra_expenses: "",
      form_notes: "",
      form_dirty: False,
      form_month_error: None,
      form_income_error: None,
      form_expenses_error: None,
      form_extra_income_error: None,
      form_extra_expenses_error: None,
      submit_error: None,
      save_state: controls.Idle,
      save_attempt: 0,
      save_feedback: None,
    )
  #(model, client.get_cashflow(None, None, GotCashflow))
}

/// Reloads monthly cashflow in place while preserving selected month and unsaved form edits.
pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(
    Model(..model, reloading: True, live_highlight: False),
    client.get_cashflow(None, None, GotCashflow),
  )
}

/// Syncs URL-driven `?month=AAAA-MM` changes into state without refetching.
pub fn sync_route(
  model: Model,
  month: Option(String),
) -> #(Model, Effect(Msg)) {
  case month {
    None -> #(model, effect.none())
    Some(m)
      if model.selected_month == Some(m) || model.save_state == controls.Pending
    -> #(model, effect.none())
    Some(m) -> #(
      apply_selected_month(clear_save_feedback(model), m),
      effect.none(),
    )
  }
}

/// Returns the canonical route reflecting the currently selected month.
pub fn current_route(model: Model) -> Route {
  route.Cashflow(month: model.selected_month)
}

fn clear_save_feedback(model: Model) -> Model {
  Model(
    ..model,
    save_state: controls.Idle,
    save_feedback: None,
    submit_error: None,
  )
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    MonthInput(_)
    | IncomeInput(_)
    | ExpensesInput(_)
    | ExtraIncomeInput(_)
    | ExtraExpensesInput(_)
    | NotesInput(_)
    | SelectMonth(_) ->
      case model.save_state {
        controls.Pending -> #(model, effect.none())
        _ -> handle(clear_save_feedback(model), msg)
      }
    _ -> handle(model, msg)
  }
}

fn handle(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotCashflow(Ok(data)) -> {
      let ordered = sort_months_desc(data.months)
      let resolved_month = case model.selected_month {
        Some(m) -> Some(m)
        None ->
          case list.first(ordered) {
            Ok(latest) -> Some(latest.month)
            Error(Nil) -> None
          }
      }
      let base =
        Model(
          ..model,
          selected_month: resolved_month,
          cashflow: Loaded(data),
          reloading: False,
          live_highlight: model.live_highlight || model.reloading,
        )
      let synced = case model.form_dirty, resolved_month {
        False, Some(m) -> prefill_form_from_months(base, m, ordered)
        _, _ -> base
      }
      #(synced, effect.none())
    }

    GotCashflow(Error(err)) -> #(
      Model(..model, cashflow: Failed(err), reloading: False),
      effect.none(),
    )

    SelectMonth(month) -> #(
      apply_selected_month(model, month),
      browser.focus_after_render_effect("cashflow-summary-title", True),
    )
    FocusRecordForm -> #(
      model,
      browser.focus_after_render_effect("cashflow-form-title", True),
    )

    MonthInput(v) -> #(
      Model(..model, form_month: v, form_dirty: True, form_month_error: None),
      effect.none(),
    )

    IncomeInput(v) -> #(
      Model(..model, form_income: v, form_dirty: True, form_income_error: None),
      effect.none(),
    )

    ExpensesInput(v) -> #(
      Model(
        ..model,
        form_expenses: v,
        form_dirty: True,
        form_expenses_error: None,
      ),
      effect.none(),
    )

    ExtraIncomeInput(v) -> #(
      Model(
        ..model,
        form_extra_income: v,
        form_dirty: True,
        form_extra_income_error: None,
      ),
      effect.none(),
    )

    ExtraExpensesInput(v) -> #(
      Model(
        ..model,
        form_extra_expenses: v,
        form_dirty: True,
        form_extra_expenses_error: None,
      ),
      effect.none(),
    )

    NotesInput(v) -> #(
      Model(..model, form_notes: v, form_dirty: True),
      effect.none(),
    )

    SubmitForm
      if model.save_state == controls.Pending
      || model.save_state == controls.Success
    -> #(model, effect.none())
    SubmitForm -> validate_and_submit(model)
    ResetSave(attempt)
      if attempt == model.save_attempt && model.save_state == controls.Success
    -> #(Model(..model, save_state: controls.Idle), effect.none())
    ResetSave(_) -> #(model, effect.none())

    GotRecordResult(Ok(resp)) -> {
      let saved = resp.cashflow
      let audit_suffix = case resp.audit_id {
        Some(aid) -> " (Auditoria #" <> int.to_string(aid) <> ")"
        None -> ""
      }
      let next_model =
        Model(
          ..model,
          selected_month: Some(saved.month),
          form_month: saved.month,
          form_income: saved.income,
          form_expenses: saved.expenses,
          form_extra_income: non_zero_or_empty(saved.extraordinary_income),
          form_extra_expenses: non_zero_or_empty(saved.extraordinary_expenses),
          form_notes: option.unwrap(saved.notes, ""),
          form_dirty: False,
          form_month_error: None,
          form_income_error: None,
          form_expenses_error: None,
          form_extra_income_error: None,
          form_extra_expenses_error: None,
          submit_error: None,
          save_state: controls.Success,
          reloading: True,
          save_feedback: Some(
            "Fluxo de caixa de "
            <> saved.month
            <> " salvo com sucesso"
            <> audit_suffix
            <> ".",
          ),
        )
      #(
        next_model,
        effect.batch([
          client.get_cashflow(None, None, GotCashflow),
          controls.reset_after(ResetSave(model.save_attempt)),
        ]),
      )
    }

    GotRecordResult(Error(err)) -> #(
      // Preserve ALL user form inputs on server error!
      Model(
        ..model,
        save_state: controls.Failed,
        submit_error: Some(err.message),
        save_feedback: None,
      ),
      effect.none(),
    )

    RetryLoad -> #(
      Model(..model, cashflow: Loading),
      client.get_cashflow(None, None, GotCashflow),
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
          element.text("Fluxo de caixa"),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(case model.selected_month {
            Some(m) if m != "" -> "Mês selecionado: " <> m
            _ ->
              "Receita, despesa, poupança, aporte líquido e cobertura por renda passiva."
          }),
        ]),
      ]),
      html.div([attribute.class("pfip-filter-actions")], [
        case model.reloading {
          True -> common.updating_badge()
          False -> element.none()
        },
        case discreet {
          True -> element.none()
          False ->
            controls.button(controls.Secondary)
            |> controls.view(
              [
                attribute.type_("button"),
                event.on_click(FocusRecordForm),
              ],
              [element.text("Registrar ou corrigir mês")],
            )
        },
      ]),
    ])

  let record_form = render_record_form_section(model, discreet)
  let body_sections = case model.cashflow {
    NotAsked -> [
      common.not_asked_state(
        "Fluxo de caixa",
        "Aguardando consulta dos meses registrados.",
      ),
      record_form,
    ]
    Loading -> [common.loading_state("fluxo de caixa"), record_form]
    Failed(err) -> [
      common.error_state(
        "Não foi possível carregar o fluxo de caixa",
        err,
        RetryLoad,
      ),
      record_form,
    ]
    Loaded(resp) -> {
      let ordered = sort_months_desc(resp.months)
      let current_month_view = case model.selected_month {
        Some(m) ->
          list.find(ordered, fn(item) { item.month == m })
          |> option.from_result
        None -> list.first(ordered) |> option.from_result
      }
      [
        render_summary_and_selected_section(
          current_month_view,
          resp.summary,
          model.selected_month,
          discreet,
          highlight_class,
        ),
        html.div([attribute.class("pfip-cashflow-records")], [
          render_history_section(
            ordered,
            model.selected_month,
            model.save_state == controls.Pending,
            discreet,
          ),
          record_form,
        ]),
      ]
    }
  }

  html.div([attribute.class("pfip-page-stack pfip-wide-page")], [
    header,
    ..body_sections
  ])
}

// ---------------------------------------------------------------------------
// 1. Resumo e mês selecionado
// ---------------------------------------------------------------------------

fn render_summary_and_selected_section(
  selected: Option(CashflowMonthView),
  summary: CashflowSummary,
  selected_month_key: Option(String),
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let low_confidence_banner = case summary.low_confidence_averages {
    True ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--warning"),
          attribute.role("note"),
        ],
        [
          icons.warning(icons.Inline),
          html.span([], [
            element.text(
              "Menos de 3 meses registrados — médias marcadas como pouco confiáveis.",
            ),
          ]),
        ],
      )
    False -> element.none()
  }

  let coverage_text = case summary.expense_coverage_pct {
    Some(pct) -> format.format_percent(pct)
    None -> "—"
  }

  let month_kpis = case selected {
    None ->
      common.empty_state(
        case selected_month_key {
          Some(m) -> "Nenhum registro encontrado para " <> m
          None -> "Nenhum mês de fluxo de caixa registrado"
        },
        "Use o formulário abaixo para registrar receita e despesa de um mês (AAAA-MM).",
        None,
      )
    Some(m) -> {
      let savings_rate_text = case m.savings_rate_pct {
        Some(pct) -> format.format_percent(pct)
        None -> "—"
      }

      let notes_block = case m.notes {
        Some(note) if note != "" ->
          controls.card("pfip-info-card pfip-cashflow-note", [], [
            html.span([attribute.class("type-meta-bold")], [
              element.text("Observação do mês " <> m.month),
            ]),
            case discreet {
              True ->
                html.p([attribute.class("type-meta")], [
                  element.text("Observação oculta no modo discreto."),
                ])
              False ->
                html.p([attribute.class("type-body")], [element.text(note)])
            },
          ])
        _ -> element.none()
      }

      html.div([attribute.class("pfip-cashflow-month")], [
        html.div([attribute.class("pfip-cashflow-month-kpis")], [
          kpi_card(
            "Receita",
            common.money_view(m.income, "BRL", discreet),
            case non_zero_or_empty(m.extraordinary_income) {
              "" -> None
              ext ->
                Some(
                  html.span([attribute.class("type-meta")], [
                    element.text("Extraordinária: "),
                    common.money_view(ext, "BRL", discreet),
                  ]),
                )
            },
          ),
          kpi_card(
            "Despesa",
            common.money_view(m.expenses, "BRL", discreet),
            case non_zero_or_empty(m.extraordinary_expenses) {
              "" -> None
              ext ->
                Some(
                  html.span([attribute.class("type-meta")], [
                    element.text("Extraordinária: "),
                    common.money_view(ext, "BRL", discreet),
                  ]),
                )
            },
          ),
          kpi_card(
            "Poupança",
            common.signed_money_view(m.savings, "BRL", discreet),
            None,
          ),
          kpi_card(
            "Taxa de poupança",
            element.text(savings_rate_text),
            Some(
              html.span([attribute.class("type-meta")], [
                element.text("Poupança sobre receita do mês"),
              ]),
            ),
          ),
          kpi_card(
            "Aporte líquido",
            common.signed_money_view(m.net_contribution, "BRL", discreet),
            Some(
              html.span([attribute.class("type-meta")], [
                element.text("Derivado dos lançamentos do mês"),
              ]),
            ),
          ),
          kpi_card(
            "Diferença",
            common.signed_money_view(m.difference, "BRL", discreet),
            Some(
              html.span([attribute.class("type-meta")], [
                element.text("Poupança menos aporte líquido"),
              ]),
            ),
          ),
          kpi_card(
            "Renda passiva",
            common.money_view(m.passive_income, "BRL", discreet),
            Some(
              html.span([attribute.class("type-meta")], [
                element.text("Proventos recebidos no mês"),
              ]),
            ),
          ),
          kpi_card(
            "Cobertura da despesa",
            element.text(coverage_text),
            Some(
              html.span([attribute.class("type-meta")], [
                element.text("Renda passiva média / despesa recorrente (12m)"),
              ]),
            ),
          ),
        ]),
        notes_block,
      ])
    }
  }

  let averages_card =
    controls.card("pfip-info-card", [], [
      html.div([attribute.class("pfip-section-header")], [
        html.span([attribute.class("type-ui-bold")], [
          element.text("Médias de 12 meses"),
        ]),
        badge.view(
          case summary.low_confidence_averages {
            True -> badge.Warning
            False -> badge.Positive
          },
          int.to_string(summary.months_recorded)
            <> case summary.months_recorded {
            1 -> " mês registrado"
            _ -> " meses registrados"
          },
        ),
      ]),
      html.dl([attribute.class("pfip-kv-list")], [
        html.div([attribute.class("pfip-kv-row")], [
          html.dt([attribute.class("type-meta-bold")], [
            element.text("Despesa recorrente média (12m)"),
          ]),
          html.dd([attribute.class("type-ui pfip-num")], [
            common.optional_brl_view(
              summary.recurring_expenses_12m_avg,
              discreet,
              "Indisponível",
            ),
          ]),
        ]),
        html.div([attribute.class("pfip-kv-row")], [
          html.dt([attribute.class("type-meta-bold")], [
            element.text("Renda passiva média (12m)"),
          ]),
          html.dd([attribute.class("type-ui pfip-num")], [
            common.optional_brl_view(
              summary.passive_income_12m_avg,
              discreet,
              "Indisponível",
            ),
          ]),
        ]),
        html.div([attribute.class("pfip-kv-row")], [
          html.dt([attribute.class("type-meta-bold")], [
            element.text("Aporte líquido médio (12m)"),
          ]),
          html.dd([attribute.class("type-ui pfip-num")], [
            common.optional_brl_view(
              summary.avg_monthly_net_contribution_12m,
              discreet,
              "Indisponível",
            ),
          ]),
        ]),
        html.div([attribute.class("pfip-kv-row")], [
          html.dt([attribute.class("type-meta-bold")], [
            element.text("Cobertura da despesa"),
          ]),
          html.dd([attribute.class("type-ui pfip-num")], [
            element.text(coverage_text),
          ]),
        ]),
      ]),
    ])

  html.section(
    [
      attribute.class("pfip-section pfip-region" <> highlight_class),
      attribute.aria_labelledby("cashflow-summary-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("cashflow-summary-title"),
            attribute.tabindex(-1),
            attribute.class("type-section-title"),
          ],
          [
            element.text(case selected {
              Some(m) -> "Resumo de " <> m.month
              None -> "Resumo e mês selecionado"
            }),
          ],
        ),
      ]),
      low_confidence_banner,
      html.div([attribute.class("pfip-cashflow-summary")], [
        month_kpis,
        averages_card,
      ]),
    ],
  )
}

fn kpi_card(
  label: String,
  value: Element(Msg),
  subtitle: Option(Element(Msg)),
) -> Element(Msg) {
  controls.card("pfip-change-card", [], [
    html.span([attribute.class("type-meta-bold")], [element.text(label)]),
    html.span([attribute.class("type-metric pfip-num pfip-cashflow-metric")], [
      value,
    ]),
    case subtitle {
      Some(el) -> el
      None -> element.none()
    },
  ])
}

// ---------------------------------------------------------------------------
// 2. Histórico mensal
// ---------------------------------------------------------------------------

fn render_history_section(
  months: List(CashflowMonthView),
  selected_month: Option(String),
  saving: Bool,
  discreet: Bool,
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-1"),
      attribute.aria_labelledby("cashflow-history-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("cashflow-history-title"),
            attribute.class("type-section-title"),
          ],
          [element.text("Histórico mensal")],
        ),
      ]),
      case months {
        [] ->
          common.empty_state(
            "Sem histórico mensal",
            "Os meses registrados aparecerão aqui para seleção e conferência.",
            None,
          )
        items -> {
          let rows =
            list.map(items, fn(m) {
              let is_selected = selected_month == Some(m.month)
              let row_class = case is_selected {
                True -> "pfip-row--selected"
                False -> ""
              }
              let rate_text = case m.savings_rate_pct {
                Some(pct) -> format.format_percent(pct)
                None -> "—"
              }
              html.tr([attribute.class(row_class)], [
                html.td([], [
                  html.button(
                    [
                      attribute.type_("button"),
                      attribute.class("pfip-row-select-btn pfip-num"),
                      attribute.disabled(saving),
                      case is_selected {
                        True -> attribute.aria_current("true")
                        False -> attribute.none()
                      },
                      event.on_click(SelectMonth(m.month)),
                    ],
                    [element.text(m.month)],
                  ),
                ]),
                html.td([attribute.class("pfip-num")], [
                  common.money_view(m.income, "BRL", discreet),
                ]),
                html.td([attribute.class("pfip-num")], [
                  common.money_view(m.expenses, "BRL", discreet),
                ]),
                html.td([attribute.class("pfip-num")], [
                  common.signed_money_view(m.savings, "BRL", discreet),
                ]),
                html.td([attribute.class("pfip-num")], [
                  element.text(rate_text),
                ]),
                html.td([attribute.class("pfip-num")], [
                  common.signed_money_view(m.net_contribution, "BRL", discreet),
                ]),
                html.td([attribute.class("pfip-num")], [
                  common.signed_money_view(m.difference, "BRL", discreet),
                ]),
                html.td([attribute.class("pfip-num")], [
                  common.money_view(m.passive_income, "BRL", discreet),
                ]),
              ])
            })

          html.div([attribute.class("pfip-table-scroll")], [
            html.table([attribute.class("pfip-table pfip-cashflow-history")], [
              html.caption([], [
                element.text(
                  "Meses registrados — selecione um mês para visualizar detalhes ou corrigir valores",
                ),
              ]),
              html.thead([], [
                html.tr([], [
                  html.th([attribute.scope("col")], [element.text("Mês")]),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Receita"),
                    ],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Despesa"),
                    ],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Poupança"),
                    ],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Taxa de poupança"),
                    ],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Aporte líquido"),
                    ],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Diferença"),
                    ],
                  ),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [
                      element.text("Renda passiva"),
                    ],
                  ),
                ]),
              ]),
              html.tbody([], rows),
            ]),
          ])
        }
      },
    ],
  )
}

// ---------------------------------------------------------------------------
// 3. Registrar ou corrigir mês (`cashflow_record`)
// ---------------------------------------------------------------------------

fn render_record_form_section(model: Model, discreet: Bool) -> Element(Msg) {
  let saving = model.save_state == controls.Pending
  let content = case discreet {
    True ->
      html.div([attribute.class("pfip-discreet-doc-mask")], [
        html.p([attribute.class("type-ui-bold")], [
          element.text("Formulário oculto no modo discreto"),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "Desative o modo discreto na barra superior para registrar ou corrigir valores de receita e despesa.",
          ),
        ]),
      ])
    False ->
      controls.card_as(
        html.form,
        "pfip-cashflow-form",
        [
          event.on_submit(fn(_) { SubmitForm }),
        ],
        [
          case model.save_feedback {
            Some(msg) ->
              html.div(
                [
                  attribute.class("pfip-notice pfip-notice--positive"),
                  attribute.role("status"),
                ],
                [icons.check(icons.Inline), html.span([], [element.text(msg)])],
              )
            None -> element.none()
          },
          case model.submit_error {
            Some(err_msg) ->
              html.div(
                [
                  attribute.class("pfip-notice pfip-notice--critical"),
                  attribute.role("alert"),
                ],
                [
                  icons.error(icons.Inline),
                  html.span([], [element.text(err_msg)]),
                ],
              )
            None -> element.none()
          },
          html.div([attribute.class("pfip-cashflow-fields")], [
            text_field(
              "cashflow-month",
              "Mês (AAAA-MM)",
              "Ex.: 2026-12",
              model.form_month,
              model.form_month_error,
              saving,
              MonthInput,
            ),
            money_field(
              "cashflow-income",
              "Receita total (R$)",
              "Ex.: 15000,00",
              model.form_income,
              model.form_income_error,
              saving,
              IncomeInput,
            ),
            money_field(
              "cashflow-expenses",
              "Despesa total (R$)",
              "Ex.: 9000,00",
              model.form_expenses,
              model.form_expenses_error,
              saving,
              ExpensesInput,
            ),
            money_field(
              "cashflow-extra-income",
              "Receita extraordinária (R$, opcional)",
              "Ex.: 0,00",
              model.form_extra_income,
              model.form_extra_income_error,
              saving,
              ExtraIncomeInput,
            ),
            money_field(
              "cashflow-extra-expenses",
              "Despesa extraordinária (R$, opcional)",
              "Ex.: 0,00",
              model.form_extra_expenses,
              model.form_extra_expenses_error,
              saving,
              ExtraExpensesInput,
            ),
          ]),
          controls.field(
            id: "cashflow-notes",
            label: "Observação (opcional)",
            hint: None,
            error: None,
            control: fn(aria) {
              controls.textarea(model.form_notes, [
                attribute.readonly(saving),
                attribute.placeholder(
                  "Contexto relevante do mês (bônus, viagem, ajuste pontual)…",
                ),
                event.on_input(NotesInput),
                ..aria
              ])
            },
          ),
          html.div([attribute.class("pfip-state-actions")], [
            controls.button(controls.Primary)
            |> controls.submit(
              model.save_state,
              "Salvar fluxo do mês",
              "Salvando…",
              "Fluxo salvo",
              "Falhou. Tentar de novo",
              SubmitForm,
              False,
            ),
          ]),
        ],
      )
  }

  html.section(
    [
      attribute.class("pfip-section pfip-region pfip-region--delay-2"),
      attribute.aria_labelledby("cashflow-form-title"),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2(
          [
            attribute.id("cashflow-form-title"),
            attribute.tabindex(-1),
            attribute.class("type-section-title"),
          ],
          [element.text("Registrar ou corrigir mês")],
        ),
      ]),
      content,
    ],
  )
}

fn text_field(
  id: String,
  label: String,
  placeholder: String,
  value: String,
  error: Option(String),
  saving: Bool,
  on_input: fn(String) -> Msg,
) -> Element(Msg) {
  controls.field(id:, label:, hint: None, error:, control: fn(aria) {
    controls.input([
      attribute.type_("text"),
      attribute.readonly(saving),
      attribute.placeholder(placeholder),
      attribute.value(value),
      event.on_input(on_input),
      ..aria
    ])
  })
}

/// An amount in reais: the phone opens the keypad with the decimal comma.
fn money_field(
  id: String,
  label: String,
  placeholder: String,
  value: String,
  error: Option(String),
  saving: Bool,
  on_input: fn(String) -> Msg,
) -> Element(Msg) {
  controls.field(id:, label:, hint: None, error:, control: fn(aria) {
    controls.input([
      attribute.type_("text"),
      attribute.inputmode("decimal"),
      attribute.readonly(saving),
      attribute.placeholder(placeholder),
      attribute.value(value),
      event.on_input(on_input),
      ..aria
    ])
  })
}

// ---------------------------------------------------------------------------
// Validation & state helpers
// ---------------------------------------------------------------------------

fn validate_and_submit(model: Model) -> #(Model, Effect(Msg)) {
  let month_res = common.validate_year_month(model.form_month)
  let income_res = common.validate_valuation_amount(model.form_income, "BRL")
  let expenses_res =
    common.validate_valuation_amount(model.form_expenses, "BRL")
  let extra_income_res = validate_optional_brl(model.form_extra_income)
  let extra_expenses_res = validate_optional_brl(model.form_extra_expenses)

  let month_err = result_err(month_res)
  let income_err = result_err(income_res)
  let expenses_err = result_err(expenses_res)
  let extra_income_err = result_err(extra_income_res)
  let extra_expenses_err = result_err(extra_expenses_res)

  case
    month_res,
    income_res,
    expenses_res,
    extra_income_res,
    extra_expenses_res
  {
    Ok(month), Ok(income), Ok(expenses), Ok(ext_inc), Ok(ext_exp) -> {
      let notes_opt = case string.trim(model.form_notes) {
        "" -> None
        trimmed -> Some(trimmed)
      }
      let next_model =
        Model(
          ..model,
          form_month_error: None,
          form_income_error: None,
          form_expenses_error: None,
          form_extra_income_error: None,
          form_extra_expenses_error: None,
          submit_error: None,
          save_feedback: None,
          save_state: controls.Pending,
          save_attempt: model.save_attempt + 1,
        )
      #(
        next_model,
        client.record_cashflow(
          month,
          income,
          expenses,
          ext_inc,
          ext_exp,
          notes_opt,
          GotRecordResult,
        ),
      )
    }
    _, _, _, _, _ -> #(
      Model(
        ..model,
        form_month_error: month_err,
        form_income_error: income_err,
        form_expenses_error: expenses_err,
        form_extra_income_error: extra_income_err,
        form_extra_expenses_error: extra_expenses_err,
        submit_error: None,
        save_feedback: None,
      ),
      effect.none(),
    )
  }
}

fn validate_optional_brl(raw: String) -> Result(Option(String), String) {
  case string.trim(raw) {
    "" -> Ok(None)
    non_empty ->
      case common.validate_valuation_amount(non_empty, "BRL") {
        Ok(canonical) -> Ok(Some(canonical))
        Error(msg) -> Error(msg)
      }
  }
}

fn result_err(res: Result(a, String)) -> Option(String) {
  case res {
    Ok(_) -> None
    Error(msg) -> Some(msg)
  }
}

fn apply_selected_month(model: Model, month: String) -> Model {
  let base = Model(..model, selected_month: Some(month), form_dirty: False)
  case model.cashflow {
    Loaded(resp) -> prefill_form_from_months(base, month, resp.months)
    _ -> Model(..base, form_month: month)
  }
}

fn prefill_form_from_months(
  model: Model,
  month: String,
  months: List(CashflowMonthView),
) -> Model {
  case list.find(months, fn(m) { m.month == month }) {
    Ok(m) ->
      Model(
        ..model,
        form_month: m.month,
        form_income: m.income,
        form_expenses: m.expenses,
        form_extra_income: non_zero_or_empty(m.extraordinary_income),
        form_extra_expenses: non_zero_or_empty(m.extraordinary_expenses),
        form_notes: option.unwrap(m.notes, ""),
        form_month_error: None,
        form_income_error: None,
        form_expenses_error: None,
        form_extra_income_error: None,
        form_extra_expenses_error: None,
        submit_error: None,
      )
    Error(Nil) -> Model(..model, form_month: month)
  }
}

fn non_zero_or_empty(raw: String) -> String {
  let rounded = format.round_decimal_string(raw, 2)
  case rounded == "0.00" || rounded == "0" || string.trim(raw) == "" {
    True -> ""
    False -> raw
  }
}

fn sort_months_desc(
  months: List(CashflowMonthView),
) -> List(CashflowMonthView) {
  list.sort(months, fn(a, b) {
    case string.compare(b.month, a.month) {
      order.Eq -> order.Eq
      other -> other
    }
  })
}
