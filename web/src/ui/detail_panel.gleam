//// Opaque `surface` detail panel accompanying selectable tables.
////
//// Per `docs/interface/design/componentes-e-estados.md` and `fundamentos-visuais.md`:
//// - Opaque `surface` with `divider` border and `border_indicator` when an item is selected.
//// - Uses `lustre/element/keyed` so each selection gets fresh content; it
////   changes at once, without animation, while the panel stays put.
//// - Empty state shows "Todas as contas estão em dia" + oldest data date.
//// - Narrow viewports expose "Voltar à linha" to return focus to the table row button.

import format
import gleam/option.{type Option, None, Some}
import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import lustre/element/keyed
import lustre/event
import ui/ai_prompt
import ui/badge
import ui/controls

/// Selected item content rendered inside the detail panel.
pub type DetailItem(msg) {
  DetailItem(
    key: String,
    title: String,
    status: Element(msg),
    effect_summary: String,
    origin: Option(String),
    body: List(Element(msg)),
    primary_action: Option(Element(msg)),
    ai_prompt_action: Option(#(String, controls.ActionState, msg)),
    on_back_to_row: Option(msg),
  )
}

/// Panel configuration supporting selected state, empty state, and live-removal notices.
pub type DetailPanelConfig(msg) {
  DetailPanelConfig(
    selected: Option(DetailItem(msg)),
    oldest_data: Option(String),
    empty_heading: String,
    removed_notice: Option(String),
  )
}

/// Default empty heading per design guide ("Todas as contas estão em dia").
pub const default_empty_heading = "Todas as contas estão em dia"

/// Renders the opaque detail panel `<aside>`.
pub fn view(config: DetailPanelConfig(msg)) -> Element(msg) {
  let is_selected = option.is_some(config.selected)
  let panel_classes = case is_selected {
    True -> "pfip-detail-panel pfip-detail-panel--selected"
    False -> "pfip-detail-panel"
  }

  let keyed_content = case config.selected {
    Some(item) -> #(item.key, render_selected(item))
    None -> #(
      "empty",
      render_empty(
        config.empty_heading,
        config.oldest_data,
        config.removed_notice,
      ),
    )
  }

  html.aside(
    [
      attribute.class(panel_classes),
      attribute.aria_label("Painel de detalhe"),
    ],
    [keyed.div([], [keyed_content])],
  )
}

fn render_selected(item: DetailItem(msg)) -> Element(msg) {
  let origin_node = case item.origin {
    Some(text) ->
      html.p([attribute.class("pfip-detail-origin")], [element.text(text)])
    None -> element.none()
  }

  let prompt_node = case item.ai_prompt_action {
    Some(#(prompt, copied, on_copy)) ->
      ai_prompt.view_with_preview(prompt, copied, on_copy)
    None -> element.none()
  }

  let back_button = case item.on_back_to_row {
    Some(on_back) ->
      controls.button(controls.Secondary)
      |> controls.compact
      |> controls.class("pfip-back-to-row")
      |> controls.view(
        [
          attribute.type_("button"),
          event.on_click(on_back),
        ],
        [element.text("Voltar à linha")],
      )
    None -> element.none()
  }

  let has_actions =
    option.is_some(item.primary_action) || option.is_some(item.on_back_to_row)

  let actions_node = case has_actions {
    True ->
      html.div([attribute.class("pfip-detail-actions")], [
        option.unwrap(item.primary_action, element.none()),
        back_button,
      ])
    False -> element.none()
  }

  html.div([attribute.class("pfip-detail-content")], [
    html.div([attribute.class("pfip-detail-header")], [
      html.h2([attribute.class("type-section-title")], [
        element.text(item.title),
      ]),
      html.div([], [item.status]),
    ]),
    html.p([attribute.class("pfip-detail-effect")], [
      element.text(item.effect_summary),
    ]),
    origin_node,
    element.fragment(item.body),
    prompt_node,
    actions_node,
  ])
}

fn render_empty(
  heading: String,
  oldest_data: Option(String),
  removed_notice: Option(String),
) -> Element(msg) {
  let freshness_text = case oldest_data {
    Some(iso) if iso != "" -> "Dado mais antigo " <> format.format_date(iso)
    _ -> "Dado mais antigo: Data indisponível"
  }

  let notice_node = case removed_notice {
    Some(msg_text) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--info"),
          attribute.role("status"),
          attribute.aria_live("polite"),
        ],
        [element.text(msg_text)],
      )
    None -> element.none()
  }

  html.div([attribute.class("pfip-detail-content")], [
    notice_node,
    html.div([attribute.class("pfip-detail-header")], [
      html.div([], [badge.up_to_date()]),
      html.h2([attribute.class("type-section-title")], [element.text(heading)]),
    ]),
    html.p([attribute.class("type-meta")], [element.text(freshness_text)]),
  ])
}
