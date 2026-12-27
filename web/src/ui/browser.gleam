//// Typed Gleam bindings over the minimal browser FFI modules:
//// - `src/ffi/events.ffi.mjs`
//// - `src/ffi/chart_element.ffi.mjs`

import lustre/effect.{type Effect}

/// Opens an SSE stream on `url` (`/api/v1/events`), invoking `on_changed` with
/// raw event data and `on_status` with `"connected"` or `"reconnecting"`.
/// Returns a cleanup closure that closes the EventSource.
@external(javascript, "../ffi/events.ffi.mjs", "openEventStream")
pub fn open_event_stream(
  url: String,
  on_changed: fn(String) -> Nil,
  on_status: fn(String) -> Nil,
) -> fn() -> Nil

/// Reads persisted theme preference (`"system"`, `"light"`, or `"dark"`).
@external(javascript, "../ffi/events.ffi.mjs", "loadTheme")
pub fn load_theme() -> String

/// Persists theme preference in `localStorage`.
@external(javascript, "../ffi/events.ffi.mjs", "saveTheme")
pub fn save_theme(theme: String) -> Nil

/// Reads persisted discreet mode preference.
@external(javascript, "../ffi/events.ffi.mjs", "loadDiscreet")
pub fn load_discreet() -> Bool

/// Persists discreet mode preference in `localStorage`.
@external(javascript, "../ffi/events.ffi.mjs", "saveDiscreet")
pub fn save_discreet(enabled: Bool) -> Nil

/// Reads persisted reduced-transparency preference.
@external(javascript, "../ffi/events.ffi.mjs", "loadReducedTransparency")
pub fn load_reduced_transparency() -> Bool

/// Persists reduced-transparency preference in `localStorage`.
@external(javascript, "../ffi/events.ffi.mjs", "saveReducedTransparency")
pub fn save_reduced_transparency(enabled: Bool) -> Nil

/// Applies `data-theme`, `data-glass-solid` and `data-discreet` on `<html>`,
/// with the `dark` class Gleass reads.
@external(javascript, "../ffi/events.ffi.mjs", "applyDocumentPrefs")
pub fn apply_document_prefs(
  theme: String,
  solid_glass: Bool,
  discreet: Bool,
) -> Nil

/// Whether the system asks for less transparency or more contrast.
@external(javascript, "../ffi/events.ffi.mjs", "systemPrefersSolidGlass")
pub fn system_prefers_solid_glass() -> Bool

@external(javascript, "../ffi/events.ffi.mjs", "watchSystemSolidGlass")
fn watch_system_solid_glass(on_change: fn(Bool) -> Nil) -> Nil

/// Sends `to_msg(solid)` whenever the system transparency or contrast
/// preference changes.
pub fn watch_system_solid_glass_effect(to_msg: fn(Bool) -> msg) -> Effect(msg) {
  effect.from(fn(dispatch) {
    watch_system_solid_glass(fn(solid) { dispatch(to_msg(solid)) })
  })
}

/// Reports whether the clipboard write or the browser fallback succeeded.
@external(javascript, "../ffi/events.ffi.mjs", "copyWithResult")
pub fn copy_with_result(text: String, on_done: fn(Bool) -> Nil) -> Nil

/// Scrolls to the element with `id`, respecting `prefers-reduced-motion`.
@external(javascript, "../ffi/events.ffi.mjs", "scrollToElement")
pub fn scroll_to_element(id: String) -> Nil

/// Moves keyboard focus to the element with `id`.
@external(javascript, "../ffi/events.ffi.mjs", "focusElement")
pub fn focus_element(id: String) -> Nil

@external(javascript, "../ffi/events.ffi.mjs", "openNavigationDrawer")
fn open_navigation_drawer(dismiss: fn() -> Nil) -> Nil

@external(javascript, "../ffi/events.ffi.mjs", "closeNavigationDrawer")
fn close_navigation_drawer(done: fn() -> Nil) -> Nil

@external(javascript, "../ffi/events.ffi.mjs", "focusAfterRender")
fn focus_after_render(id: String, scroll: Bool) -> Nil

pub fn open_navigation_effect(dismiss: msg) -> Effect(msg) {
  effect.from(fn(dispatch) {
    open_navigation_drawer(fn() { dispatch(dismiss) })
  })
}

/// Plays the drawer's exit, then dispatches `done` so the model removes it.
pub fn close_navigation_effect(done: msg) -> Effect(msg) {
  effect.from(fn(dispatch) { close_navigation_drawer(fn() { dispatch(done) }) })
}

pub fn focus_after_render_effect(id: String, scroll: Bool) -> Effect(msg) {
  effect.from(fn(_dispatch) { focus_after_render(id, scroll) })
}

/// Registers the `<pfip-chart>` custom element if running in a browser.
@external(javascript, "../ffi/chart_element.ffi.mjs", "registerChartElement")
pub fn register_chart_element() -> Nil

/// Clears any stashed dropped file and resets the `<input type="file">` with `input_id`.
@external(javascript, "../ffi/events.ffi.mjs", "clearSelectedFile")
pub fn clear_selected_file(input_id: String) -> Nil

/// Uploads the selected file from `<input id={input_id}>` (or dropped file) to
/// `POST /api/v1/documents` via `multipart/form-data`, invoking `on_done(status, body)`.
@external(javascript, "../ffi/events.ffi.mjs", "uploadDocumentFile")
pub fn upload_document_file(
  input_id: String,
  account_id: String,
  kind: String,
  on_done: fn(Int, String) -> Nil,
) -> Nil

/// Lustre effect wrapper to scroll to and focus an element by ID.
pub fn scroll_and_focus_effect(id: String) -> Effect(msg) {
  effect.from(fn(_dispatch) {
    scroll_to_element(id)
    focus_element(id)
  })
}

/// Lustre effect wrapper to persist the visual preferences in the browser.
pub fn save_prefs_effect(
  theme: String,
  reduced_transparency: Bool,
  discreet: Bool,
) -> Effect(msg) {
  effect.from(fn(_dispatch) {
    save_theme(theme)
    save_reduced_transparency(reduced_transparency)
    save_discreet(discreet)
  })
}

/// Lustre effect wrapper to apply the visual state on `<html>`.
pub fn apply_document_effect(
  theme: String,
  solid_glass: Bool,
  discreet: Bool,
) -> Effect(msg) {
  effect.from(fn(_dispatch) {
    apply_document_prefs(theme, solid_glass, discreet)
  })
}
