//// Icons and the shared brand mark for the PFIP dashboard.
////
//// Per `docs/interface/design/fundamentos-visuais.md`:
//// - Navigation and action icons are 20 px (`Nav`).
//// - Inline icons alongside `type_ui` / `type_meta` text are 16 px (`Inline`).
//// - Brand mark is a folded white P on sapphire glass (>= 20 px).
//// - Decorative SVG icons carry `aria-hidden="true"` and `focusable="false"`.

import gleam/int
import lustre/attribute.{type Attribute}
import lustre/element.{type Element}
import lustre/element/html
import lustre/element/svg

/// Standard PFIP icon sizes (`20px` for navigation/actions, `16px` inline).
pub type IconSize {
  Nav
  Inline
}

fn size_px(size: IconSize) -> Int {
  case size {
    Nav -> 20
    Inline -> 16
  }
}

fn icon_svg(size: IconSize, paths: List(Element(msg))) -> Element(msg) {
  let px = int.to_string(size_px(size))
  svg.svg(
    [
      attribute.class("pfip-icon"),
      attribute.attribute("viewBox", "0 0 24 24"),
      attribute.attribute("width", px),
      attribute.attribute("height", px),
      attribute.attribute("fill", "currentColor"),
      attribute.attribute("focusable", "false"),
      attribute.aria_hidden(True),
    ],
    paths,
  )
}

fn path_d(d: String) -> Element(msg) {
  svg.path([attribute.attribute("d", d)])
}

/// Rounded, single-stroke navigation symbols. The adjacent label names the link.
pub fn navigation(path: String) -> Element(msg) {
  icon_svg(Nav, [
    svg.path([
      attribute.attribute("d", path),
      attribute.attribute("fill", "none"),
      attribute.attribute("stroke", "currentColor"),
      attribute.attribute("stroke-width", "1.8"),
      attribute.attribute("stroke-linecap", "round"),
      attribute.attribute("stroke-linejoin", "round"),
    ]),
  ])
}

/// Decorative PFIP brand mark, displayed beside the product name.
pub fn brand_mark() -> Element(msg) {
  html.img([
    attribute.class("pfip-brand-mark"),
    attribute.src("/pfip-icon-glass.png"),
    attribute.alt(""),
    attribute.width(24),
    attribute.height(24),
  ])
}

/// Hamburger menu icon (narrow-screen navigation trigger).
pub fn menu(size: IconSize) -> Element(msg) {
  icon_svg(size, [path_d("M3 6h18v2H3V6zm0 5h18v2H3v-2zm0 5h18v2H3v-2z")])
}

/// Close (X) icon for dialogs and mobile drawer.
pub fn close(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M19 6.41L17.59 5 12 10.59 6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 12 13.41 17.59 19 19 17.59 13.41 12 19 6.41z",
    ),
  ])
}

/// Half-filled circle contrast/theme icon.
pub fn theme(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 18V4c4.41 0 8 3.59 8 8s-3.59 8-8 8z",
    ),
  ])
}

/// Open eye icon (discreet mode inactive / visible values).
pub fn eye(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M12 4.5C7 4.5 2.73 7.61 1 12c1.73 4.39 6 7.5 11 7.5s9.27-3.11 11-7.5c-1.73-4.39-6-7.5-11-7.5zM12 17c-2.76 0-5-2.24-5-5s2.24-5 5-5 5 2.24 5 5-2.24 5-5 5zm0-8c-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3-1.34-3-3-3z",
    ),
  ])
}

/// Slashed eye icon (discreet mode active / hidden values).
pub fn eye_off(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M12 7c2.76 0 5 2.24 5 5 0 .65-.13 1.26-.36 1.83l2.92 2.92c1.51-1.26 2.7-2.89 3.43-4.75-1.73-4.39-6-7.5-11-7.5-1.4 0-2.74.25-3.98.7l2.16 2.16C10.74 7.13 11.35 7 12 7zM2 4.27l2.28 2.28.46.46A11.8 11.8 0 0 0 1 12c1.73 4.39 6 7.5 11 7.5 1.55 0 3.03-.3 4.38-.84l.42.42L19.73 22 21 20.73 3.27 3 2 4.27zM7.53 9.8l1.55 1.55c-.05.21-.08.43-.08.65 0 1.66 1.34 3 3 3 .22 0 .44-.03.65-.08l1.55 1.55c-.67.33-1.41.53-2.2.53-2.76 0-5-2.24-5-5 0-.79.2-1.53.53-2.2zm4.31-.78l3.15 3.15.02-.16c0-1.66-1.34-3-3-3l-.17.01z",
    ),
  ])
}

/// Copy to clipboard icon.
pub fn copy(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M16 1H4c-1.1 0-2 .9-2 2v14h2V3h12V1zm3 4H8c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h11c1.1 0 2-.9 2-2V7c0-1.1-.9-2-2-2zm0 16H8V7h11v14z",
    ),
  ])
}

/// Checkmark icon (confirmation, "Em dia", selected menu option).
pub fn check(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d("M9 16.17L4.83 12l-1.42 1.41L9 19 21 7l-1.41-1.41L9 16.17z"),
  ])
}

/// Warning triangle icon (pending items, stale valuation/price, missing balance).
pub fn warning(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d("M1 21h22L12 2 1 21zm12-3h-2v-2h2v2zm0-4h-2v-4h2v4z"),
  ])
}

/// Error / critical icon (voided entry, blocking error, failed call).
pub fn error(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm1 15h-2v-2h2v2zm0-4h-2V7h2v6z",
    ),
  ])
}

/// Info icon (informational status, reserved asset).
pub fn info(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm1 15h-2v-6h2v6zm0-8h-2V7h2v2z",
    ),
  ])
}

/// Bell icon (alerts in the top bar).
pub fn bell(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M12 22c1.1 0 2-.9 2-2h-4c0 1.1.89 2 2 2zm6-6v-5c0-3.07-1.64-5.64-4.5-6.32V4c0-.83-.67-1.5-1.5-1.5s-1.5.67-1.5 1.5v.68C7.63 5.36 6 7.92 6 11v5l-2 2v1h16v-1l-2-2z",
    ),
  ])
}

/// Refresh / updating progress icon.
pub fn refresh(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M17.65 6.35A7.958 7.958 0 0 0 12 4c-4.42 0-7.99 3.58-7.99 8s3.57 8 7.99 8c3.73 0 6.84-2.55 7.73-6h-2.08A5.99 5.99 0 0 1 12 18c-3.31 0-6-2.69-6-6s2.69-6 6-6c1.66 0 3.14.69 4.22 1.78L13 11h7V4l-2.35 2.35z",
    ),
  ])
}

/// Undo icon (audit undo action).
pub fn undo(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M12.5 8c-2.65 0-5.05.99-6.9 2.6L2 7v9h9l-3.62-3.62c1.39-1.16 3.16-1.88 5.12-1.88 3.54 0 6.55 2.31 7.6 5.5l2.37-.78C21.08 11.03 17.15 8 12.5 8z",
    ),
  ])
}

/// Arrow up-right icon (external links only, per design guide).
pub fn arrow_up_right(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d("M6 6v2h8.59L5 17.59 6.41 19 16 9.41V18h2V6H6z"),
  ])
}

/// Table icon ("Ver tabela" toggle).
pub fn table(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M3 3v18h18V3H3zm8 16H5v-6h6v6zm0-8H5V5h6v6zm8 8h-6v-6h6v6zm0-8h-6V5h6v6z",
    ),
  ])
}

/// Chart icon ("Ver gráfico" toggle).
pub fn chart(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M3.5 18.49l6-6.01 4 4L22 6.92l-1.41-1.41-7.09 7.97-4-4L2 16.99l1.5 1.5z",
    ),
  ])
}

/// Upload icon (document upload zone).
pub fn upload(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d("M9 16h6v-6h4l-7-7-7 7h4v6zm-4 2h14v2H5v-2z"),
  ])
}

/// Download icon (original document download link).
pub fn download(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d("M19 9h-4V3H9v6H5l7 7 7-7zM5 18v2h14v-2H5z"),
  ])
}

/// Search icon (text search input).
pub fn search(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M15.5 14h-.79l-.28-.27A6.471 6.471 0 0 0 16 9.5 6.5 6.5 0 1 0 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z",
    ),
  ])
}

/// Document / statement file icon.
pub fn document(size: IconSize) -> Element(msg) {
  icon_svg(size, [
    path_d(
      "M14 2H6c-1.1 0-1.99.9-1.99 2L4 20c0 1.1.89 2 1.99 2H18c1.1 0 2-.9 2-2V8l-6-6zm2 16H8v-2h8v2zm0-4H8v-2h8v2zm-3-5V3.5L18.5 9H13z",
    ),
  ])
}

/// Helper attribute for wrapping `refresh` in a 5-second bounded spinner class.
pub fn spinner_class() -> Attribute(msg) {
  attribute.class("pfip-spin")
}
