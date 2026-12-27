//// Copy a ready-to-use request without leaving the current page.

import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import ui/controls

pub fn view(
  prompt: String,
  state: controls.ActionState,
  on_copy: msg,
) -> Element(msg) {
  html.div([attribute.class("pfip-ai-prompt-controls")], [
    controls.button(controls.Secondary)
    |> controls.compact
    |> controls.action(
      state,
      "Copiar pedido para a IA",
      "Copiando…",
      "Pedido copiado",
      "Falha ao copiar. Tentar de novo",
      on_copy,
      False,
      [attribute.title(prompt)],
    ),
  ])
}

pub fn view_with_preview(
  prompt: String,
  state: controls.ActionState,
  on_copy: msg,
) -> Element(msg) {
  html.div([attribute.class("pfip-ai-prompt")], [
    html.p([attribute.class("pfip-ai-prompt-box")], [element.text(prompt)]),
    view(prompt, state, on_copy),
  ])
}
