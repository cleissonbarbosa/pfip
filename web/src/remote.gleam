import gleam/option.{type Option, None, Some}

/// Structured HTTP/API error returned by the PFIP backend.
pub type ApiError {
  ApiError(code: String, message: String, status: Int)
}

/// Lifecycle state of data fetched from the server.
/// Every screen handles all four states explicitly.
pub type Remote(data) {
  NotAsked
  Loading
  Loaded(data)
  Failed(ApiError)
}

/// Returns True only while a request is in flight.
pub fn is_loading(remote: Remote(a)) -> Bool {
  case remote {
    Loading -> True
    NotAsked | Loaded(_) | Failed(_) -> False
  }
}

/// Extracts the loaded payload if present.
pub fn to_option(remote: Remote(a)) -> Option(a) {
  case remote {
    Loaded(data) -> Some(data)
    NotAsked | Loading | Failed(_) -> None
  }
}

/// Transforms a loaded value without altering other states.
pub fn map(remote: Remote(a), with transform: fn(a) -> b) -> Remote(b) {
  case remote {
    Loaded(data) -> Loaded(transform(data))
    NotAsked -> NotAsked
    Loading -> Loading
    Failed(err) -> Failed(err)
  }
}
