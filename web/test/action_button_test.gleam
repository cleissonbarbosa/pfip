import gleam/string
import lustre/element
import ui/ai_prompt
import ui/clipboard
import ui/controls

pub fn copy_waits_for_confirmation_and_can_retry_test() {
  let copy = clipboard.Copy("a", "Pedido A")
  let #(pending, _) = clipboard.update(clipboard.init(), copy)
  assert clipboard.state(pending, "a") == controls.Pending
  let #(duplicate, _) = clipboard.update(pending, copy)
  assert duplicate == pending
  let #(failed, _) = clipboard.update(pending, clipboard.Completed(1, False))
  assert clipboard.state(failed, "a") == controls.Failed
  let html =
    ai_prompt.view("Pedido A", clipboard.state(failed, "a"), copy)
    |> element.to_string
  assert string.contains(html, "Falha ao copiar")
  assert !string.contains(html, "Pedido copiado")
  let #(retry, _) = clipboard.update(failed, copy)
  let #(success, _) = clipboard.update(retry, clipboard.Completed(2, True))
  assert clipboard.state(success, "a") == controls.Success
  let #(idle, _) = clipboard.update(success, clipboard.Expired(2))
  assert clipboard.state(idle, "a") == controls.Idle
}

pub fn previous_copy_cannot_confirm_or_reset_a_different_button_test() {
  let #(a, _) = clipboard.update(clipboard.init(), clipboard.Copy(1, "A"))
  let #(b, _) = clipboard.update(a, clipboard.Copy(2, "B"))
  let #(late, _) = clipboard.update(b, clipboard.Completed(1, True))
  assert clipboard.state(late, 1) == controls.Idle
  assert clipboard.state(late, 2) == controls.Pending
  let #(success, _) = clipboard.update(late, clipboard.Completed(2, True))
  let #(other, _) = clipboard.update(success, clipboard.Copy(1, "A"))
  let #(done, _) = clipboard.update(other, clipboard.Completed(3, True))
  let #(after, _) = clipboard.update(done, clipboard.Expired(2))
  assert clipboard.state(after, 1) == controls.Success
  assert clipboard.state(after, 2) == controls.Idle
}

pub fn action_announces_progress_and_preserves_toggle_state_test() {
  let html =
    controls.button(controls.Secondary)
    |> controls.pressed(True)
    |> controls.action(
      controls.Pending,
      "Observar",
      "Atualizando…",
      "Atualizado",
      "Repetir",
      Nil,
      False,
      [],
    )
    |> element.to_string
  assert string.contains(html, "aria-pressed=\"true\"")
  assert string.contains(html, "aria-busy=\"true\"")
  assert string.contains(html, "aria-disabled=\"true\"")
  assert string.contains(html, "role=\"status\"")
  assert string.contains(html, "Atualizando…")
}

pub fn form_has_one_native_submitter_and_blocks_enter_while_busy_test() {
  let render = fn(state) {
    controls.button(controls.Primary)
    |> controls.submit(
      state,
      "Salvar",
      "Salvando…",
      "Salvo",
      "Tentar salvar",
      Nil,
      False,
    )
    |> element.to_string
  }
  let idle = render(controls.Idle)
  let assert [_, _] = string.split(idle, "type=\"submit\"")
  assert string.contains(idle, "<input hidden type=\"submit\"")
  assert string.contains(idle, "type=\"button\"")
  assert string.contains(render(controls.Pending), "<input disabled hidden")
  assert string.contains(render(controls.Success), "<input disabled hidden")
  assert string.contains(render(controls.Failed), "<input hidden")
}
