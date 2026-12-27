//// Audit screen (`/audit` — Auditoria · Fase 1).
////
//// Per `docs/interface/dashboard.md` and `telas-e-fluxos.md`:
//// - Timeline of writes with actor and capability filters (synced to URL).
//// - Selectable row opens opaque `detail_panel` showing timestamp & actor separated
////   from effect, input parameters, reason (when present), and a 3-column
////   **Campo / Antes / Depois** diff table.
//// - **Desfazer** button opens `dialog.audit_undo_dialog` (confirmation + required
////   `reason` -> calls `audit_undo`) and reloads the timeline on completion.

import api/client
import api/types.{
  type AuditEntryItem, type AuditListResponse, type AuditUndoResponse,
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
import ui/controls
import ui/detail_panel
import ui/dialog
import ui/icons

pub type UndoModalState {
  UndoModalState(
    entry: AuditEntryItem,
    reason: String,
    reason_error: Option(String),
    submit_error: Option(String),
    submitting: Bool,
  )
}

pub type Model {
  Model(
    actor_filter: Option(String),
    capability_filter: Option(String),
    selected_id: Option(Int),
    audit: Remote(AuditListResponse),
    reloading: Bool,
    undo_modal: Option(UndoModalState),
    undo_success: Option(String),
  )
}

pub type Msg {
  GotAudit(Result(AuditListResponse, ApiError))
  SetActorFilter(String)
  SetCapabilityFilter(String)
  ClearFilters
  SelectAudit(Int)
  FocusAuditRow(Int)
  OpenUndoModal(AuditEntryItem)
  CloseUndoModal
  /// A press outside the dialog: it stays open, with what was typed.
  DialogKeptOpen
  UndoReasonInput(String)
  ConfirmUndo
  GotUndoResult(Result(AuditUndoResponse, ApiError))
  Retry
}

pub fn init(
  actor: Option(String),
  capability: Option(String),
  selected_id: Option(Int),
) -> #(Model, Effect(Msg)) {
  let model =
    Model(
      actor_filter: actor,
      capability_filter: capability,
      selected_id: selected_id,
      audit: Loading,
      reloading: False,
      undo_modal: None,
      undo_success: None,
    )
  #(model, client.list_audit(actor, capability, Some(100), GotAudit))
}

pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(
    Model(..model, reloading: True),
    client.list_audit(
      model.actor_filter,
      model.capability_filter,
      Some(100),
      GotAudit,
    ),
  )
}

pub fn current_route(model: Model) -> route.Route {
  route.Audit(
    actor: model.actor_filter,
    capability: model.capability_filter,
    selected_id: model.selected_id,
  )
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    GotAudit(Ok(resp)) -> {
      let next_selected = case model.selected_id {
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
          audit: Loaded(resp),
          selected_id: next_selected,
          reloading: False,
        ),
        effect.none(),
      )
    }

    GotAudit(Error(err)) -> #(
      Model(..model, audit: Failed(err), reloading: False),
      effect.none(),
    )

    SetActorFilter(raw) -> {
      let actor = case string.trim(raw) {
        "" -> None
        a -> Some(a)
      }
      #(
        Model(..model, actor_filter: actor, audit: Loading),
        client.list_audit(actor, model.capability_filter, Some(100), GotAudit),
      )
    }

    SetCapabilityFilter(raw) -> {
      let capability = case string.trim(raw) {
        "" -> None
        c -> Some(c)
      }
      #(
        Model(..model, capability_filter: capability, audit: Loading),
        client.list_audit(model.actor_filter, capability, Some(100), GotAudit),
      )
    }

    ClearFilters -> #(
      Model(
        ..model,
        actor_filter: None,
        capability_filter: None,
        audit: Loading,
      ),
      client.list_audit(None, None, Some(100), GotAudit),
    )

    SelectAudit(id) -> #(Model(..model, selected_id: Some(id)), effect.none())

    FocusAuditRow(id) -> #(
      Model(..model, selected_id: Some(id)),
      browser.scroll_and_focus_effect(audit_row_btn_id(id)),
    )

    OpenUndoModal(entry) -> #(
      Model(
        ..model,
        undo_success: None,
        undo_modal: Some(UndoModalState(
          entry: entry,
          reason: "",
          reason_error: None,
          submit_error: None,
          submitting: False,
        )),
      ),
      effect.none(),
    )

    DialogKeptOpen -> #(model, effect.none())
    CloseUndoModal ->
      case model.undo_modal {
        Some(modal) if modal.submitting -> #(model, effect.none())
        _ -> #(Model(..model, undo_modal: None), effect.none())
      }

    UndoReasonInput(val) -> #(
      Model(
        ..model,
        undo_modal: option.map(model.undo_modal, fn(m) {
          UndoModalState(
            ..m,
            reason: val,
            reason_error: None,
            submit_error: None,
          )
        }),
      ),
      effect.none(),
    )

    ConfirmUndo ->
      case model.undo_modal {
        None -> #(model, effect.none())
        Some(modal) if modal.submitting -> #(model, effect.none())
        Some(modal) -> {
          let trimmed = string.trim(modal.reason)
          case trimmed {
            "" -> #(
              Model(
                ..model,
                undo_modal: Some(
                  UndoModalState(
                    ..modal,
                    reason_error: Some(
                      "Informe o motivo para desfazer esta operação.",
                    ),
                  ),
                ),
              ),
              effect.none(),
            )
            reason -> #(
              Model(
                ..model,
                undo_modal: Some(
                  UndoModalState(
                    ..modal,
                    reason_error: None,
                    submit_error: None,
                    submitting: True,
                  ),
                ),
              ),
              client.undo_audit(modal.entry.id, reason, GotUndoResult),
            )
          }
        }
      }

    GotUndoResult(Ok(resp)) -> #(
      Model(
        ..model,
        undo_modal: None,
        undo_success: Some(resp.restored_summary),
        reloading: True,
      ),
      client.list_audit(
        model.actor_filter,
        model.capability_filter,
        Some(100),
        GotAudit,
      ),
    )

    GotUndoResult(Error(err)) -> #(
      Model(
        ..model,
        // Preserve typed reason on API error
        undo_modal: option.map(model.undo_modal, fn(m) {
          UndoModalState(
            ..m,
            submitting: False,
            submit_error: Some(err.message),
          )
        }),
      ),
      effect.none(),
    )

    Retry -> #(
      Model(..model, audit: Loading),
      client.list_audit(
        model.actor_filter,
        model.capability_filter,
        Some(100),
        GotAudit,
      ),
    )
  }
}

pub fn view(model: Model, display: controls.Display) -> Element(Msg) {
  let discreet = display.discreet
  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [
          element.text("Auditoria"),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "Registro completo de todas as escritas executadas na plataforma e suas inversas.",
          ),
        ]),
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let success_banner = case model.undo_success {
    Some(summary) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--positive"),
          attribute.role("status"),
        ],
        [icons.check(icons.Inline), html.span([], [element.text(summary)])],
      )
    None -> element.none()
  }

  let filters = render_filters(model, display)

  let body = case model.audit {
    NotAsked ->
      common.not_asked_state(
        "Auditoria",
        "Aguardando consulta da trilha de auditoria.",
      )
    Loading -> common.loading_state("trilha de auditoria")
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar a trilha de auditoria",
        err,
        Retry,
      )
    Loaded(resp) ->
      case resp.items {
        [] ->
          common.empty_state(
            "Nenhum registro de auditoria neste recorte",
            "Limpe os filtros para consultar todas as operações registradas.",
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
          let selected = case model.selected_id {
            Some(id) ->
              list.find(items, fn(e) { e.id == id }) |> option.from_result
            None -> None
          }
          let detail_item =
            option.map(selected, fn(entry) {
              build_audit_detail_item(entry, discreet)
            })

          html.div([attribute.class("pfip-master-detail pfip-region")], [
            render_audit_table(items, model.selected_id),
            detail_panel.view(detail_panel.DetailPanelConfig(
              selected: detail_item,
              oldest_data: None,
              empty_heading: "Selecione uma operação para conferir antes e depois",
              removed_notice: None,
            )),
          ])
        }
      }
  }

  let modal_node = case model.undo_modal {
    None -> element.none()
    Some(modal) ->
      dialog.audit_undo_dialog(dialog.UndoDialogConfig(
        audit_id_label: "#" <> int.to_string(modal.entry.id),
        capability_label: modal.entry.capability,
        effect_summary: "Será aplicada a operação inversa de "
          <> modal.entry.capability
          <> " (executada por "
          <> modal.entry.actor
          <> " em "
          <> format.format_datetime(modal.entry.at)
          <> "). O registro original permanece consultável na auditoria.",
        reason: modal.reason,
        reason_error: modal.reason_error,
        submit_error: modal.submit_error,
        submitting: modal.submitting,
        on_reason_input: UndoReasonInput,
        on_confirm: ConfirmUndo,
        on_cancel: CloseUndoModal,
        on_dismiss_refused: DialogKeptOpen,
      ))
  }

  html.div([attribute.class("pfip-page-stack")], [
    header,
    success_banner,
    filters,
    body,
    modal_node,
  ])
}

fn render_filters(model: Model, display: controls.Display) -> Element(Msg) {
  let actor_val = option.unwrap(model.actor_filter, "")
  let cap_val = option.unwrap(model.capability_filter, "")

  let capability_options = [
    #("", "Todas as capacidades"),
    #("valuation_record", "valuation_record"),
    #("entry_record", "entry_record"),
    #("entry_update", "entry_update"),
    #("entry_void", "entry_void"),
    #("account_upsert", "account_upsert"),
    #("asset_upsert", "asset_upsert"),
    #("institution_upsert", "institution_upsert"),
    #("price_record", "price_record"),
    #("audit_undo", "audit_undo"),
  ]

  html.section(
    [
      attribute.class("pfip-filter-bar"),
      attribute.aria_label("Filtros da trilha de auditoria"),
    ],
    [
      html.div([attribute.class("pfip-filter-field")], [
        html.label(
          [attribute.for("audit-actor"), attribute.class("pfip-field-label")],
          [element.text("Autor")],
        ),
        controls.input([
          attribute.id("audit-actor"),
          attribute.type_("text"),
          // Actors are identifiers such as `claude-code`.
          attribute.attribute("autocapitalize", "none"),
          attribute.attribute("autocorrect", "off"),
          attribute.attribute("spellcheck", "false"),
          attribute.value(actor_val),
          attribute.placeholder("Ex.: dashboard, claude-code, cli"),
          event.on_input(SetActorFilter),
        ]),
      ]),
      html.div([attribute.class("pfip-filter-field")], [
        controls.select(
          display,
          "Capacidade",
          capability_options,
          cap_val,
          SetCapabilityFilter,
        ),
      ]),
      case
        option.is_some(model.actor_filter)
        || option.is_some(model.capability_filter)
      {
        True ->
          html.div([attribute.class("pfip-filter-actions")], [
            controls.button(controls.Ghost)
            |> controls.compact
            |> controls.view(
              [
                attribute.type_("button"),
                event.on_click(ClearFilters),
              ],
              [element.text("Limpar filtros")],
            ),
          ])
        False -> element.none()
      },
    ],
  )
}

fn render_audit_table(
  items: List(AuditEntryItem),
  selected_id: Option(Int),
) -> Element(Msg) {
  let rows =
    list.map(items, fn(entry) {
      let is_selected = selected_id == Some(entry.id)
      let row_class = case is_selected {
        True -> "pfip-row--selected"
        False -> ""
      }

      html.tr([attribute.class(row_class)], [
        html.td([], [
          html.button(
            [
              attribute.type_("button"),
              attribute.id(audit_row_btn_id(entry.id)),
              attribute.class("pfip-row-select-btn"),
              case is_selected {
                True -> attribute.aria_current("true")
                False -> attribute.none()
              },
              event.on_click(SelectAudit(entry.id)),
            ],
            [
              element.text(
                "#" <> int.to_string(entry.id) <> " · " <> entry.capability,
              ),
            ],
          ),
        ]),
        html.td([attribute.class("pfip-num")], [
          element.text(format.format_datetime(entry.at)),
        ]),
        html.td([], [element.text(entry.actor)]),
        html.td([], [audit_status_badge(entry)]),
      ])
    })

  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text(
          "Linha do tempo de operações auditadas — selecione uma linha para ver Antes e Depois",
        ),
      ]),
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col")], [element.text("Operação")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Data e hora"),
          ]),
          html.th([attribute.scope("col")], [element.text("Autor")]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
        ]),
      ]),
      html.tbody([], rows),
    ]),
  ])
}

fn build_audit_detail_item(
  entry: AuditEntryItem,
  discreet: Bool,
) -> detail_panel.DetailItem(Msg) {
  let status = audit_status_badge(entry)
  let effect_kind =
    types.audit_effect_kind(entry.effect)
    |> option.unwrap(entry.capability)

  let effect_summary = case entry.undone_by_id, entry.undoes_id {
    Some(undo_id), _ ->
      "Operação "
      <> effect_kind
      <> " desfeita posteriormente pelo registro #"
      <> int.to_string(undo_id)
      <> "."
    None, Some(orig_id) ->
      "Operação inversa que desfez o registro #"
      <> int.to_string(orig_id)
      <> "."
    None, None -> "Efeito registrado para " <> effect_kind <> "."
  }

  let reason_node = case entry.reason {
    Some(r) if r != "" ->
      html.p([attribute.class("type-ui")], [
        html.strong([], [element.text("Motivo: ")]),
        element.text(r),
      ])
    _ -> element.none()
  }

  let diff_and_input_body = case discreet {
    True -> [
      reason_node,
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--info"),
          attribute.role("status"),
        ],
        [
          icons.eye_off(icons.Inline),
          html.span([], [
            element.text(
              "Entrada e comparação Campo / Antes / Depois ocultas no modo discreto para evitar exposição de valores.",
            ),
          ]),
        ],
      ),
    ]
    False -> {
      let diff_rows = types.extract_audit_diff_rows(entry.effect)
      let diff_table = case diff_rows {
        [] ->
          html.p([attribute.class("type-meta")], [
            element.text("Sem campos comparáveis no efeito desta operação."),
          ])
        rows ->
          html.div([attribute.class("pfip-table-scroll")], [
            html.table([attribute.class("pfip-table pfip-diff-table")], [
              html.caption([], [element.text("Alterações registradas")]),
              html.thead([], [
                html.tr([], [
                  html.th([attribute.scope("col")], [element.text("Campo")]),
                  html.th([attribute.scope("col")], [element.text("Antes")]),
                  html.th([attribute.scope("col")], [element.text("Depois")]),
                ]),
              ]),
              html.tbody(
                [],
                list.map(rows, fn(r) {
                  html.tr([], [
                    html.td([attribute.class("type-meta-bold")], [
                      element.text(r.field),
                    ]),
                    html.td([], [element.text(r.before)]),
                    html.td([], [element.text(r.after)]),
                  ])
                }),
              ),
            ]),
          ])
      }

      [reason_node, diff_table]
    }
  }

  let undo_action = case can_undo(entry) {
    True ->
      Some(
        controls.button(controls.Danger)
        |> controls.compact
        |> controls.view(
          [
            attribute.type_("button"),
            event.on_click(OpenUndoModal(entry)),
          ],
          [
            icons.undo(icons.Inline),
            html.span([], [element.text("Desfazer")]),
          ],
        ),
      )
    False -> None
  }

  detail_panel.DetailItem(
    key: "audit-" <> int.to_string(entry.id),
    title: "Operação #" <> int.to_string(entry.id) <> " — " <> entry.capability,
    status: status,
    effect_summary: effect_summary,
    origin: Some(
      "Autor: "
      <> entry.actor
      <> " · "
      <> format.format_datetime(entry.at)
      <> ".",
    ),
    body: diff_and_input_body,
    primary_action: undo_action,
    ai_prompt_action: None,
    on_back_to_row: Some(FocusAuditRow(entry.id)),
  )
}

fn can_undo(entry: AuditEntryItem) -> Bool {
  case entry.undone_by_id, entry.capability {
    Some(_), _ -> False
    None, "audit_undo" -> False
    None, "price_refresh" -> False
    None, "restore_point_create" -> False
    None, _ -> True
  }
}

fn audit_status_badge(entry: AuditEntryItem) -> Element(Msg) {
  case entry.undone_by_id, entry.undoes_id {
    Some(_), _ -> badge.view(badge.Warning, "Desfeito")
    None, Some(_) -> badge.view(badge.Info, "Desfazimento")
    None, None -> badge.view(badge.Positive, "Aplicado")
  }
}

fn audit_row_btn_id(id: Int) -> String {
  "audit-row-btn-" <> int.to_string(id)
}
