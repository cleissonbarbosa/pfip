//// Login / Session Expired screen (`/login`).
////
//// Per `docs/arquitetura/api-http.md#autenticação-do-dashboard` and
//// `docs/interface/design/componentes-e-estados.md`:
//// There is no password form. To open a new local session, the user runs `pfip open`.

import gleam/option.{type Option, Some}
import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import ui/controls
import ui/icons

/// Renders the opaque local session-expired / login card.
pub fn view(
  reason: Option(String),
  checking: Bool,
  on_retry_session: msg,
) -> Element(msg) {
  let subtitle = case reason {
    Some(msg_text) if msg_text != "" -> msg_text
    _ ->
      "Sua sessão local do dashboard foi encerrada ou ainda não foi iniciada."
  }

  html.main(
    [
      attribute.id("main-content"),
      attribute.class("pfip-login-wrap"),
      attribute.aria_labelledby("pfip-login-title"),
    ],
    [
      controls.card_as(html.section, "pfip-login-card pfip-region", [], [
        html.div([attribute.class("pfip-brand")], [
          icons.brand_mark(),
          html.span([], [element.text("PFIP")]),
        ]),
        html.h1(
          [
            attribute.id("pfip-login-title"),
            attribute.class("type-page-title"),
          ],
          [element.text("Sessão encerrada")],
        ),
        html.p([attribute.class("type-body")], [element.text(subtitle)]),
        html.div([attribute.class("pfip-login-command")], [
          html.span([attribute.class("type-meta-bold")], [
            element.text(
              "Para abrir o PFIP com segurança na sua máquina, execute:",
            ),
          ]),
          html.pre([attribute.class("pfip-code-block")], [
            html.code([], [element.text("pfip open")]),
          ]),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "O comando gera um código local de uso único e autentica o navegador automaticamente sem senha.",
          ),
        ]),
        html.div([attribute.class("pfip-detail-actions")], [
          controls.button(controls.Primary)
          |> controls.view(
            [
              attribute.type_("button"),
              attribute.disabled(checking),
              event.on_click(on_retry_session),
            ],
            [
              element.text(case checking {
                True -> "Verificando sessão…"
                False -> "Verificar sessão novamente"
              }),
            ],
          ),
        ]),
      ]),
    ],
  )
}
