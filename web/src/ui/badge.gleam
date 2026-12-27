//// Semantic status badges for the PFIP dashboard.
////
//// Per `docs/interface/design/fundamentos-visuais.md` and `componentes-e-estados.md`,
//// color is NEVER the sole indicator: every semantic badge pairs a semantic token
//// class, an inline 16 px icon, and a clear Portuguese label.

import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import ui/icons

/// Semantic visual tone mapped to PFIP design tokens.
pub type Tone {
  Neutral
  Info
  Warning
  Critical
  Positive
}

/// Renders a semantic badge with color class, matching inline icon, and label.
pub fn view(tone: Tone, label: String) -> Element(msg) {
  let #(tone_class, icon) = case tone {
    Neutral -> #("pfip-badge--neutral", icons.info(icons.Inline))
    Info -> #("pfip-badge--info", icons.info(icons.Inline))
    Warning -> #("pfip-badge--warning", icons.warning(icons.Inline))
    Critical -> #("pfip-badge--critical", icons.error(icons.Inline))
    Positive -> #("pfip-badge--positive", icons.check(icons.Inline))
  }

  html.span([attribute.class("pfip-badge " <> tone_class)], [
    icon,
    html.span([], [element.text(label)]),
  ])
}

/// Positive badge: "Em dia".
pub fn up_to_date() -> Element(msg) {
  view(Positive, "Em dia")
}

/// Warning badge: "Avaliação vencida".
pub fn stale_valuation() -> Element(msg) {
  view(Warning, "Avaliação vencida")
}

/// Neutral badge: "Encerrada". A closed account is out of the net worth, so it
/// carries no missing-balance warning.
pub fn closed_account() -> Element(msg) {
  view(Neutral, "Encerrada")
}

/// Warning badge: "Saldo ausente".
pub fn missing_balance() -> Element(msg) {
  view(Warning, "Saldo ausente")
}

/// Warning badge: "Cotação vencida".
pub fn stale_price() -> Element(msg) {
  view(Warning, "Cotação vencida")
}

/// Warning badge: "Sem valor".
pub fn missing_value() -> Element(msg) {
  view(Warning, "Sem valor")
}

/// Warning badge: "Histórico incompleto".
pub fn incomplete_history() -> Element(msg) {
  view(Warning, "Histórico incompleto")
}

/// Warning badge: "Cobertura parcial".
pub fn partial_coverage() -> Element(msg) {
  view(Warning, "Cobertura parcial")
}

/// Critical badge: "Anulado".
pub fn voided() -> Element(msg) {
  view(Critical, "Anulado")
}

/// Info badge: "Reservado".
pub fn reserved() -> Element(msg) {
  view(Info, "Reservado")
}

/// Maps a canonical API status/quality code to its standard Portuguese badge.
pub fn from_status(status: String) -> Element(msg) {
  case status {
    "ok" | "fresh" | "up_to_date" -> up_to_date()
    "stale_valuation" -> stale_valuation()
    "stale_price" | "stale" -> stale_price()
    "missing_balance" -> missing_balance()
    "missing" | "missing_value" -> missing_value()
    "incomplete_history" -> incomplete_history()
    "partial_coverage" -> partial_coverage()
    "voided" -> voided()
    "reserved" -> reserved()
    other -> view(Neutral, other)
  }
}
