//// Server-Sent Events (`/api/v1/events`) subscription wrapper for Lustre.
////
//// Decodes `event: changed` payloads into `api/types.DashboardEvent` and maps
//// EventSource lifecycle states into `ui/shell.SseStatus`.

import api/types.{type DashboardEvent}
import gleam/json
import lustre/effect.{type Effect}
import ui/browser
import ui/shell.{type SseStatus}

/// Message emitted by the live SSE subscription.
pub type StreamEvent {
  Changed(DashboardEvent)
  StatusChanged(SseStatus)
}

/// Decodes a raw `event: changed` JSON string into `DashboardEvent`.
pub fn decode_event(
  payload: String,
) -> Result(DashboardEvent, json.DecodeError) {
  json.parse(payload, types.dashboard_event_decoder())
}

/// Maps raw JS FFI status strings into `shell.SseStatus`.
pub fn parse_status(status: String) -> SseStatus {
  case status {
    "connected" -> shell.Connected
    "reconnecting" -> shell.Reconnecting
    _ -> shell.Disconnected
  }
}

/// Opens `/api/v1/events` as a Lustre effect, forwarding decoded `DashboardEvent`s
/// and connection status transitions into `on_event`.
pub fn subscribe(on_event: fn(StreamEvent) -> msg) -> Effect(msg) {
  effect.from(fn(dispatch) {
    let _cleanup =
      browser.open_event_stream(
        "/api/v1/events",
        fn(raw_json) {
          case decode_event(raw_json) {
            Ok(ev) -> dispatch(on_event(Changed(ev)))
            Error(_) ->
              // Defensive fallback: if an unrecognized event arrives, ask for reload_all.
              dispatch(
                on_event(
                  Changed(types.DashboardEvent(
                    areas: [],
                    actor: "system",
                    at: "",
                    reload_all: True,
                  )),
                ),
              )
          }
        },
        fn(raw_status) {
          dispatch(on_event(StatusChanged(parse_status(raw_status))))
        },
      )
    Nil
  })
}
