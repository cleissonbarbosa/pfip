//// Shared Gleass controls. Screens reach Gleass only through this module.
////
//// Native buttons, links and inputs keep their HTML behavior: a button is the
//// Gleass glass on a native `<button>` or `<a>`, so `type`, `disabled`, focus
//// and the click event stay the browser's own.

import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string
import gleass/action_button as glass_action
import gleass/button as glass_button
import gleass/card as glass_card
import gleass/glass
import gleass/input as glass_input
import gleass/select as glass_select
import gleass/tab_panels as glass_tab_panels
import gleass/tabs as glass_tabs
import gleass/textarea as glass_textarea
import lustre/attribute.{type Attribute}
import lustre/effect
import lustre/element.{type Element}
import lustre/element/html
import ui/icons

// ---------------------------------------------------------------------------
// Display
// ---------------------------------------------------------------------------

/// What every screen needs from the model to draw: whether values are hidden,
/// and whether glass gives way to opaque surfaces (`solid`).
pub type Display {
  Display(discreet: Bool, solid: Bool)
}

// ---------------------------------------------------------------------------
// Buttons
// ---------------------------------------------------------------------------

/// What a button does on the screen, which sets its look.
pub type Kind {
  /// The main action of a form or a screen.
  Primary
  /// Any other action.
  Secondary
  /// A quiet action beside others, such as closing or clearing filters.
  Ghost
  /// An action that voids, discards or undoes something.
  Danger
}

pub opaque type Button {
  Button(kind: Kind, compact: Bool, pressed: Option(Bool), class: String)
}

/// A regular button of this kind.
pub fn button(kind: Kind) -> Button {
  Button(kind:, compact: False, pressed: None, class: "")
}

/// The smaller size, for toolbars, filters and table rows.
pub fn compact(button: Button) -> Button {
  Button(..button, compact: True)
}

/// A toggle button: `aria-pressed` follows `pressed`.
pub fn pressed(button: Button, pressed: Bool) -> Button {
  Button(..button, pressed: Some(pressed))
}

/// A class of the screen's own, for layout or a screen-specific look.
pub fn class(button: Button, class: String) -> Button {
  Button(..button, class: string.trim(button.class <> " " <> class))
}

/// Only the operation that owns the response can confirm success.
pub type ActionState {
  Idle
  Pending
  Success
  Failed
}

pub fn action(
  button: Button,
  state: ActionState,
  label: String,
  pending: String,
  success: String,
  error: String,
  on_press: msg,
  disabled: Bool,
  attributes: List(Attribute(msg)),
) -> Element(msg) {
  glass_action.new(label)
  |> glass_action.size(case button.compact {
    True -> glass_action.Sm
    False -> glass_action.Md
  })
  |> glass_action.material(material(button))
  |> glass_action.class(button_classes(button))
  |> glass_action.state(case state {
    Idle | Failed -> glass_action.Idle
    Pending -> glass_action.Pending
    Success -> glass_action.Success
  })
  |> glass_action.failed(state == Failed)
  |> glass_action.pending_label(pending)
  |> glass_action.success_label(success)
  |> glass_action.error_label(error)
  |> glass_action.disabled(disabled)
  |> glass_action.on_press(on_press)
  |> glass_action.view(list.append(pressed_attributes(button), attributes))
}

/// Gleass emits type="button". A native submitter keeps implicit Enter
/// submission in multi-field forms. Both paths send the same message.
pub fn submit(
  button: Button,
  state: ActionState,
  label: String,
  pending: String,
  success: String,
  error: String,
  on_submit: msg,
  disabled: Bool,
) -> Element(msg) {
  element.fragment([
    html.input([
      attribute.type_("submit"),
      attribute.hidden(True),
      attribute.disabled(disabled || state == Pending || state == Success),
    ]),
    action(
      button,
      state,
      label,
      pending,
      success,
      error,
      on_submit,
      disabled,
      [],
    ),
  ])
}

/// Return a successful action to its idle state without clearing its result.
pub fn reset_after(msg: msg) -> effect.Effect(msg) {
  effect.from(fn(dispatch) { after_success(fn() { dispatch(msg) }) })
}

@external(javascript, "../ffi/events.ffi.mjs", "afterActionSuccess")
fn after_success(callback: fn() -> Nil) -> Nil

/// The button on a native `<button>`.
pub fn view(
  button: Button,
  attributes: List(Attribute(msg)),
  children: List(Element(msg)),
) -> Element(msg) {
  render_button(html.button, button, attributes, children)
}

/// The button's look on a link (`<a>`), for navigation.
pub fn view_link(
  button: Button,
  attributes: List(Attribute(msg)),
  children: List(Element(msg)),
) -> Element(msg) {
  render_button(html.a, button, attributes, children)
}

fn pressed_attributes(button: Button) -> List(Attribute(msg)) {
  case button.pressed {
    Some(True) -> [attribute.aria_pressed("true")]
    Some(False) -> [attribute.aria_pressed("false")]
    None -> []
  }
}

fn render_button(
  element: fn(List(Attribute(msg)), List(Element(msg))) -> Element(msg),
  button: Button,
  attributes: List(Attribute(msg)),
  children: List(Element(msg)),
) -> Element(msg) {
  let size = case button.compact {
    True -> glass_button.Sm
    False -> glass_button.Md
  }
  glass_button.new()
  |> glass_button.size(size)
  |> glass_button.material(material(button))
  |> glass_button.pull(False)
  |> glass_button.class(button_classes(button))
  |> glass_button.view_as(
    element,
    list.append(pressed_attributes(button), attributes),
    children,
  )
}

/// Tinted glass takes its colour from the button's CSS background, which
/// `pfip.css` sets for the main and the destructive kinds and for a pressed
/// toggle. Clear glass would drop that background, and with it the state.
fn material(button: Button) -> glass.Material {
  case button.kind, button.pressed {
    Primary, _ | Danger, _ | _, Some(True) -> glass.Tinted
    Secondary, _ | Ghost, _ -> glass.Clear
  }
}

fn button_classes(button: Button) -> String {
  let kind = case button.kind {
    Primary -> "pfip-btn--primary"
    Secondary -> ""
    Ghost -> "pfip-btn--ghost"
    Danger -> "pfip-btn--danger"
  }
  let size = case button.compact {
    True -> "pfip-btn--compact"
    False -> ""
  }
  ["pfip-btn", kind, size, button.class]
  |> list.filter(fn(part) { part != "" })
  |> string.join(" ")
}

// ---------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------

/// A content card: the Gleass card, always solid, because figures to check
/// never sit on glass (ADR 0015, ADR 0022). Its corners and shadow are the
/// card's own; `.pfip-card` gives it the guide's surface, line and text, and
/// `class` names the screen's own block (`pfip-info-card`, `pfip-chart-block`).
pub fn card(
  class: String,
  attributes: List(Attribute(msg)),
  children: List(Element(msg)),
) -> Element(msg) {
  glass_card.view(new_card(class), attributes, children)
}

/// A content card on an element of the screen's choosing, such as
/// `html.section` or `html.article`.
pub fn card_as(
  render: fn(List(Attribute(msg)), List(Element(msg))) -> Element(msg),
  class: String,
  attributes: List(Attribute(msg)),
  children: List(Element(msg)),
) -> Element(msg) {
  glass_card.view_as(new_card(class), render, attributes, children)
}

fn new_card(class: String) -> glass_card.Card {
  glass_card.new()
  |> glass_card.solid(True)
  |> glass_card.class(string.trim("pfip-card " <> class))
}

// ---------------------------------------------------------------------------
// Fields
// ---------------------------------------------------------------------------

/// A field in the guide's layout: its label, an optional hint, the control and
/// its error, tied together for screen readers. `control` receives the
/// attributes that name and describe it (`id`, `aria-describedby`,
/// `aria-invalid`).
///
/// The layout is local: Gleass shows a field's error as a pill that floats
/// over what is below and fades, and the guide keeps the message in place
/// next to the field.
pub fn field(
  id id: String,
  label label: String,
  hint hint: Option(String),
  error error: Option(String),
  control control: fn(List(Attribute(msg))) -> Element(msg),
) -> Element(msg) {
  let hint_id = id <> "-hint"
  let error_id = id <> "-error"
  let described_by =
    [option.map(hint, fn(_) { hint_id }), option.map(error, fn(_) { error_id })]
    |> option.values
  let aria = [
    attribute.id(id),
    case described_by {
      [] -> attribute.none()
      ids -> attribute.aria_describedby(string.join(ids, " "))
    },
    case error {
      Some(_) -> attribute.aria_invalid("true")
      None -> attribute.none()
    },
  ]
  html.div([attribute.class("pfip-field")], [
    html.label([attribute.for(id), attribute.class("pfip-field-label")], [
      element.text(label),
    ]),
    case hint {
      Some(text) ->
        html.span([attribute.id(hint_id), attribute.class("pfip-field-hint")], [
          element.text(text),
        ])
      None -> element.none()
    },
    control(aria),
    case error {
      Some(text) ->
        html.span(
          [
            attribute.id(error_id),
            attribute.class("pfip-field-error"),
            attribute.role("alert"),
          ],
          [icons.error(icons.Inline), element.text(text)],
        )
      None -> element.none()
    },
  ])
}

/// A text field of glass. Attributes go on the native `<input>`, so any
/// `type` works, `date` and `month` included.
pub fn input(attributes: List(Attribute(msg))) -> Element(msg) {
  glass_input.new()
  |> glass_input.class("pfip-gleass-input")
  |> glass_input.clearable(False)
  |> glass_input.shake(False)
  |> glass_input.view(attributes)
}

/// A text area of glass for more than one line. Attributes go on the native
/// `<textarea>`; its text is `value`.
pub fn textarea(
  value: String,
  attributes: List(Attribute(msg)),
) -> Element(msg) {
  glass_textarea.new()
  |> glass_textarea.value(value)
  |> glass_textarea.class("pfip-gleass-textarea")
  |> glass_textarea.shake(False)
  |> glass_textarea.view(attributes)
}

/// A select whose list is opaque when `display.solid` asks for it.
pub fn select(
  display: Display,
  label: String,
  choices: List(#(String, String)),
  value: String,
  on_change: fn(String) -> msg,
) -> Element(msg) {
  let options =
    list.map(choices, fn(pair) { glass_select.option(pair.0, pair.1) })
  glass_select.new(label, options)
  |> glass_select.class("pfip-gleass-select")
  |> glass_select.solid(display.solid)
  |> glass_select.value(Some(value))
  |> glass_select.on_change(fn(next) {
    case next {
      Some(value) -> on_change(value)
      _ -> on_change("")
    }
  })
  |> glass_select.view
}

/// A selected value that changes the current view, such as a chart period.
pub fn segmented(
  label: String,
  choices: List(#(String, String)),
  value: String,
  on_change: fn(String) -> msg,
) -> Element(msg) {
  let items = list.map(choices, fn(pair) { glass_tabs.tab(pair.0, pair.1) })
  html.div([attribute.class("pfip-period-group")], [
    glass_tabs.new(label, items)
    |> glass_tabs.size(glass_tabs.Sm)
    |> glass_tabs.value(Some(value))
    |> glass_tabs.on_change(on_change)
    |> glass_tabs.view,
  ])
}

/// Sections of one object, such as an account's positions and documents: a
/// tab strip with the tabs pattern, and the selected section's panel. Only
/// the selected panel is rendered; the others are empty until chosen. The
/// arrow keys move the focus and Enter or Space chooses, because choosing a
/// section can load its data.
pub fn tab_panels(
  label: String,
  tabs: List(#(String, String)),
  selected: String,
  on_change: fn(String) -> msg,
  panel: List(Element(msg)),
) -> Element(msg) {
  let items =
    list.map(tabs, fn(pair) {
      let #(value, tab_label) = pair
      let content = case value == selected {
        True -> panel
        False -> []
      }
      glass_tab_panels.tab(value, tab_label, content)
    })
  glass_tab_panels.new(label, items)
  |> glass_tab_panels.value(selected)
  |> glass_tab_panels.on_change(on_change)
  |> glass_tab_panels.activation(glass_tab_panels.Manual)
  |> glass_tab_panels.size(glass_tab_panels.Sm)
  |> glass_tab_panels.class("pfip-tab-panels")
  |> glass_tab_panels.list_class("pfip-tab-strip")
  |> glass_tab_panels.view
}
