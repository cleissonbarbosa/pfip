//// Accessible modal confirmation and form dialogs.
////
//// Per `docs/interface/design/componentes-e-estados.md` and `fundamentos-visuais.md`:
//// - Gleass dialog pane and backdrop. UI SDK names and describes the pane
////   from its title and description parts, traps focus and returns it to
////   where it was when the dialog leaves the page.
//// - Specific title, clear effect summary, explicit action labels, and
////   preserved inputs on validation or API failure.
//// - Includes ready-to-use dialogs for Phase 1 mutations:
////   1. `audit_undo_dialog` (`audit_undo`, sensitive action requiring `reason`)
////   2. `valuation_record_dialog` (`valuation_record`, updating declared value/balance)
////   3. `discard_batch_dialog` (`import_batch_discard`, sensitive action requiring `reason`)

import gleam/option.{type Option, None, Some}
import gleam/string
import gleass/dialog as glass_dialog
import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import ui/controls
import ui/icons

/// Configuration for the `audit_undo` confirmation dialog.
pub type UndoDialogConfig(msg) {
  UndoDialogConfig(
    audit_id_label: String,
    capability_label: String,
    effect_summary: String,
    reason: String,
    reason_error: Option(String),
    submit_error: Option(String),
    submitting: Bool,
    on_reason_input: fn(String) -> msg,
    on_confirm: msg,
    on_cancel: msg,
    on_dismiss_refused: msg,
  )
}

/// Configuration for the `valuation_record` modal form dialog.
pub type ValuationDialogConfig(msg) {
  ValuationDialogConfig(
    title: String,
    target_label: String,
    currency: String,
    amount: String,
    amount_error: Option(String),
    as_of: String,
    as_of_error: Option(String),
    fx_rate: String,
    fx_rate_error: Option(String),
    note: String,
    submit_error: Option(String),
    submitting: Bool,
    submit_label: String,
    on_amount_input: fn(String) -> msg,
    on_as_of_input: fn(String) -> msg,
    on_fx_rate_input: fn(String) -> msg,
    on_note_input: fn(String) -> msg,
    on_submit: msg,
    on_cancel: msg,
    on_dismiss_refused: msg,
  )
}

/// Configuration for the `import_batch_discard` sensitive confirmation dialog.
pub type DiscardBatchDialogConfig(msg) {
  DiscardBatchDialogConfig(
    batch_id_label: String,
    document_name: String,
    reason: String,
    reason_error: Option(String),
    submit_error: Option(String),
    submitting: Bool,
    on_reason_input: fn(String) -> msg,
    on_confirm: msg,
    on_cancel: msg,
    on_dismiss_refused: msg,
  )
}

/// Shared Gleass dialog with locally managed actions and validation.
///
/// The dialog is on the page while the screen's model holds it, and leaves
/// with it. A press outside does not close it, so what was typed stays.
/// The Gleass dialog refuses every dismissal (`dismissible(False)`) and says
/// why (`on_dismiss_attempt`): Escape closes through `on_close`, as the close
/// button does; any other refused dismissal, such as a press outside, sends
/// `on_dismiss_refused`, and the screen keeps the dialog as it is.
pub fn modal(
  id: String,
  title: String,
  description: Option(String),
  submitting: Bool,
  on_close: msg,
  on_dismiss_refused: msg,
  body: List(Element(msg)),
  actions: List(Element(msg)),
) -> Element(msg) {
  let dialog =
    glass_dialog.new()
    |> glass_dialog.open(True)
    |> glass_dialog.dismissible(False)
    |> glass_dialog.on_dismiss_attempt(fn(reason) {
      case reason {
        glass_dialog.EscapeKey -> on_close
        _ -> on_dismiss_refused
      }
    })
    |> glass_dialog.class("pfip-gleass-dialog")

  let description_node = case description {
    Some(text) ->
      glass_dialog.description(
        dialog,
        [attribute.class("type-body pfip-dialog-description")],
        [element.text(text)],
      )
    None -> element.none()
  }

  glass_dialog.view(dialog, [
    glass_dialog.content(dialog, [attribute.id(id)], [
      html.div([attribute.class("pfip-dialog-layout")], [
        html.div([attribute.class("pfip-dialog-header")], [
          glass_dialog.title(
            dialog,
            [attribute.class("type-section-title pfip-dialog-title")],
            [element.text(title)],
          ),
          controls.button(controls.Ghost)
            |> controls.compact
            |> controls.view(
              [
                attribute.type_("button"),
                attribute.aria_label("Fechar diálogo"),
                attribute.disabled(submitting),
                event.on_click(on_close),
              ],
              [icons.close(icons.Nav)],
            ),
        ]),
        html.div([attribute.class("pfip-dialog-body")], [
          description_node,
          ..body
        ]),
        html.div([attribute.class("pfip-dialog-actions")], actions),
      ]),
    ]),
  ])
}

/// Confirmation dialog for `audit_undo` with effect summary and required `reason`.
pub fn audit_undo_dialog(config: UndoDialogConfig(msg)) -> Element(msg) {
  let can_submit = string.trim(config.reason) != ""

  modal(
    "pfip-audit-undo-dialog",
    "Desfazer operação",
    Some(
      "Operação "
      <> config.audit_id_label
      <> " ("
      <> config.capability_label
      <> ").",
    ),
    config.submitting,
    config.on_cancel,
    config.on_dismiss_refused,
    [
      warning_notice(config.effect_summary),
      submit_error_notice(config.submit_error),
      reason_field(
        id: "pfip-undo-reason",
        hint: "Obrigatório. Fica gravado no novo registro da trilha de auditoria.",
        placeholder: "Explique por que está desfazendo esta operação",
        value: config.reason,
        error: config.reason_error,
        submitting: config.submitting,
        on_input: config.on_reason_input,
      ),
    ],
    [
      cancel_button(config.submitting, config.on_cancel),
      controls.button(controls.Danger)
        |> controls.action(
          submit_state(config.submitting, config.submit_error),
          "Desfazer operação",
          "Desfazendo…",
          "Operação desfeita",
          "Tentar desfazer",
          config.on_confirm,
          !can_submit,
          [],
        ),
    ],
  )
}

/// Modal form dialog for `valuation_record` (updating declared value or account balance).
pub fn valuation_record_dialog(
  config: ValuationDialogConfig(msg),
) -> Element(msg) {
  let currency_hint = case config.currency {
    "BRL" -> "Informe um valor em reais com até duas casas decimais."
    other -> "Informe um valor em " <> other <> " com até duas casas decimais."
  }

  modal(
    "pfip-valuation-dialog",
    config.title,
    Some(config.target_label <> " (" <> config.currency <> ")."),
    config.submitting,
    config.on_cancel,
    config.on_dismiss_refused,
    [
      submit_error_notice(config.submit_error),
      controls.field(
        id: "pfip-valuation-amount",
        label: "Valor (" <> config.currency <> ")",
        hint: Some(currency_hint),
        error: config.amount_error,
        control: fn(aria) {
          controls.input([
            attribute.name("amount"),
            attribute.type_("text"),
            attribute.inputmode("decimal"),
            attribute.required(True),
            attribute.disabled(config.submitting),
            attribute.value(config.amount),
            attribute.placeholder("0,00"),
            event.on_input(config.on_amount_input),
            ..aria
          ])
        },
      ),
      controls.field(
        id: "pfip-valuation-date",
        label: "Data de referência",
        hint: None,
        error: config.as_of_error,
        control: fn(aria) {
          controls.input([
            attribute.name("as_of"),
            attribute.type_("date"),
            attribute.required(True),
            attribute.disabled(config.submitting),
            attribute.value(config.as_of),
            event.on_input(config.on_as_of_input),
            ..aria
          ])
        },
      ),
      case config.currency {
        "BRL" -> element.none()
        currency ->
          controls.field(
            id: "pfip-valuation-ptax",
            label: "Taxa PTAX (BRL por " <> currency <> ")",
            hint: None,
            error: config.fx_rate_error,
            control: fn(aria) {
              controls.input([
                attribute.name("fx_rate"),
                attribute.type_("text"),
                attribute.inputmode("decimal"),
                attribute.required(True),
                attribute.disabled(config.submitting),
                attribute.value(config.fx_rate),
                event.on_input(config.on_fx_rate_input),
                ..aria
              ])
            },
          )
      },
      controls.field(
        id: "pfip-valuation-note",
        label: "Observação (opcional)",
        hint: None,
        error: None,
        control: fn(aria) {
          controls.input([
            attribute.name("note"),
            attribute.type_("text"),
            attribute.disabled(config.submitting),
            attribute.value(config.note),
            attribute.placeholder("Ex.: extrato mensal ou avaliação"),
            event.on_input(config.on_note_input),
            ..aria
          ])
        },
      ),
    ],
    [
      cancel_button(config.submitting, config.on_cancel),
      controls.button(controls.Primary)
        |> controls.action(
          submit_state(config.submitting, config.submit_error),
          config.submit_label,
          "Gravando…",
          "Gravado",
          "Tentar gravar",
          config.on_submit,
          False,
          [],
        ),
    ],
  )
}

/// Confirmation dialog for `import_batch_discard` (sensitive write requiring `reason`).
pub fn discard_batch_dialog(
  config: DiscardBatchDialogConfig(msg),
) -> Element(msg) {
  let can_submit = string.trim(config.reason) != ""

  modal(
    "pfip-discard-batch-dialog",
    "Descartar lote de importação",
    Some(
      "Lote "
      <> config.batch_id_label
      <> " — documento "
      <> config.document_name
      <> ".",
    ),
    config.submitting,
    config.on_cancel,
    config.on_dismiss_refused,
    [
      warning_notice(
        "O lote será marcado como descartado. Nenhum lançamento será gravado no registro principal e o documento original permanecerá guardado.",
      ),
      submit_error_notice(config.submit_error),
      reason_field(
        id: "pfip-discard-reason",
        hint: "Obrigatório. Fica gravado na trilha de auditoria para rastreabilidade.",
        placeholder: "Explique por que está descartando este lote",
        value: config.reason,
        error: config.reason_error,
        submitting: config.submitting,
        on_input: config.on_reason_input,
      ),
    ],
    [
      cancel_button(config.submitting, config.on_cancel),
      controls.button(controls.Danger)
        |> controls.action(
          submit_state(config.submitting, config.submit_error),
          "Descartar lote",
          "Descartando…",
          "Lote descartado",
          "Tentar descartar",
          config.on_confirm,
          !can_submit,
          [],
        ),
    ],
  )
}

// ---------------------------------------------------------------------------
// Parts shared by the dialogs
// ---------------------------------------------------------------------------

fn reason_field(
  id id: String,
  hint hint: String,
  placeholder placeholder: String,
  value value: String,
  error error: Option(String),
  submitting submitting: Bool,
  on_input on_input: fn(String) -> msg,
) -> Element(msg) {
  controls.field(
    id:,
    label: "Motivo",
    hint: Some(hint),
    error:,
    control: fn(aria) {
      controls.textarea(value, [
        attribute.name("reason"),
        attribute.rows(3),
        attribute.required(True),
        attribute.disabled(submitting),
        attribute.placeholder(placeholder),
        event.on_input(on_input),
        ..aria
      ])
    },
  )
}

fn warning_notice(text: String) -> Element(msg) {
  html.div([attribute.class("pfip-notice pfip-notice--warning")], [
    icons.warning(icons.Inline),
    html.span([], [element.text(text)]),
  ])
}

fn submit_error_notice(error: Option(String)) -> Element(msg) {
  case error {
    Some(err) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--critical"),
          attribute.role("alert"),
        ],
        [icons.error(icons.Inline), html.span([], [element.text(err)])],
      )
    None -> element.none()
  }
}

fn cancel_button(submitting: Bool, on_cancel: msg) -> Element(msg) {
  controls.button(controls.Secondary)
  |> controls.view(
    [
      attribute.type_("button"),
      attribute.disabled(submitting),
      event.on_click(on_cancel),
    ],
    [element.text("Cancelar")],
  )
}

// Successful writes close the dialog and leave the result on the page.
pub fn submit_state(
  submitting: Bool,
  error: Option(String),
) -> controls.ActionState {
  case submitting, error {
    True, _ -> controls.Pending
    False, Some(_) -> controls.Failed
    False, None -> controls.Idle
  }
}
