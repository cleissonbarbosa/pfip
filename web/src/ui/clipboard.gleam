//// Clipboard feedback belongs to the originating button. Ignore late results
//// and expiry messages after switching to another request or retrying.

import gleam/option.{type Option, None, Some}
import lustre/effect.{type Effect}
import ui/browser
import ui/controls

pub opaque type Model(key) {
  Model(target: Option(key), state: controls.ActionState, attempt: Int)
}

pub type Msg(key) {
  Copy(key, String)
  Completed(Int, Bool)
  Expired(Int)
}

pub fn init() -> Model(key) {
  Model(None, controls.Idle, 0)
}

pub fn clear(model: Model(key)) -> Model(key) {
  Model(..model, target: None, state: controls.Idle)
}

pub fn state(model: Model(key), key: key) -> controls.ActionState {
  case model.target == Some(key) {
    True -> model.state
    False -> controls.Idle
  }
}

pub fn update(
  model: Model(key),
  msg: Msg(key),
) -> #(Model(key), Effect(Msg(key))) {
  case msg {
    Copy(key, text) -> {
      case state(model, key) {
        controls.Success | controls.Pending -> #(model, effect.none())
        _ -> {
          let attempt = model.attempt + 1
          #(
            Model(Some(key), controls.Pending, attempt),
            effect.from(fn(dispatch) {
              browser.copy_with_result(text, fn(ok) {
                dispatch(Completed(attempt, ok))
              })
            }),
          )
        }
      }
    }
    Completed(id, ok)
      if id == model.attempt && model.state == controls.Pending
    ->
      case ok {
        True -> #(
          Model(..model, state: controls.Success),
          controls.reset_after(Expired(id)),
        )
        False -> #(Model(..model, state: controls.Failed), effect.none())
      }
    Expired(id) if id == model.attempt && model.state == controls.Success -> #(
      clear(model),
      effect.none(),
    )
    _ -> #(model, effect.none())
  }
}
