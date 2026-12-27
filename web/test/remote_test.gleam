import gleam/option.{None, Some}
import remote.{ApiError, Failed, Loaded, Loading, NotAsked}

pub fn is_loading_test() {
  assert remote.is_loading(NotAsked) == False
  assert remote.is_loading(Loading) == True
  assert remote.is_loading(Loaded(42)) == False
  assert remote.is_loading(Failed(ApiError("err", "Falha", 500))) == False
}

pub fn to_option_test() {
  assert remote.to_option(NotAsked) == None
  assert remote.to_option(Loading) == None
  assert remote.to_option(Loaded("ok")) == Some("ok")
  assert remote.to_option(Failed(ApiError("not_found", "Ausente", 404))) == None
}

pub fn map_test() {
  let err = ApiError("unauthorized", "Sessão expirada", 401)
  assert remote.map(NotAsked, fn(x: Int) { x + 1 }) == NotAsked
  assert remote.map(Loading, fn(x: Int) { x + 1 }) == Loading
  assert remote.map(Loaded(21), fn(x: Int) { x * 2 }) == Loaded(42)
  assert remote.map(Failed(err), fn(x: Int) { x + 1 }) == Failed(err)
}
