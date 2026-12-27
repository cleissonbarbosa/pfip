import api/types
import gleam/json
import gleam/option.{None, Some}
import gleam/string
import lustre/element
import page/imports
import page/system
import remote.{ApiError}
import ui/controls

@external(javascript, "./test_fs.ffi.mjs", "readTextFile")
fn read_text_file(relative_path: String) -> String

const display = controls.Display(False, False)

const failure = ApiError("conflict", "O arquivo está em uso.", 409)

fn batch() -> types.ImportBatchDetailResponse {
  let assert Ok(detail) =
    json.parse(
      read_text_file("../fixtures/api/import_batch_get.json"),
      types.import_batch_detail_response_decoder(),
    )
  detail
}

fn list_html(model: imports.ListModel) -> String {
  imports.view_list(model, display) |> element.to_string
}

pub fn upload_then_run_only_on_the_requested_button_test() {
  let detail = batch()
  let doc = detail.document
  let docs = types.DocumentListResponse([doc], types.PageInfo(None))
  let upload =
    types.DocumentUploadResponse(doc, False, [], Some("b3_trades"), None, None)
  let #(initial, _) = imports.init_list(None)
  let #(listed, _) =
    imports.update_list(initial, imports.GotDocuments(Ok(docs)))
  let #(sending, _) = imports.update_list(listed, imports.SubmitUpload)
  assert string.contains(list_html(sending), "Enviando…")
  let #(failed, _) =
    imports.update_list(sending, imports.GotUploadResult(Error(failure)))
  assert string.contains(list_html(failed), "Falhou. Reenviar")
  let #(retry, _) = imports.update_list(failed, imports.SubmitUpload)
  let #(done, _) =
    imports.update_list(retry, imports.GotUploadResult(Ok(upload)))
  assert string.contains(list_html(done), "Documento enviado")
  let #(ready, _) =
    imports.update_list(done, imports.ResetUploadButton(done.upload_generation))
  assert !string.contains(list_html(ready), "Documento enviado")

  // The upload card and the table both reference this document.
  let #(creating, _) =
    imports.update_list(ready, imports.RunImporter(doc.id, Some("b3_trades")))
  assert string.contains(list_html(creating), "Criando lote…")
  assert !string.contains(list_html(creating), "Executando…")
  let #(duplicate, _) =
    imports.update_list(creating, imports.RunImporter(doc.id, None))
  assert duplicate == creating
  let run = types.ImportRunResponse(detail.batch, [], [], False, None)
  let #(created, _) =
    imports.update_list(creating, imports.GotImportRun(Ok(run)))
  assert string.contains(list_html(created), "Lote criado")
  let #(reset, _) =
    imports.update_list(created, imports.ResetImporterButton(run.batch.id))
  assert !string.contains(list_html(reset), "Lote criado")
  assert string.contains(list_html(reset), "Abrir conferência do lote")
}

pub fn stale_document_search_does_not_replace_new_button_feedback_test() {
  let #(initial, _) = imports.init_list(None)
  let #(query, _) =
    imports.update_list(initial, imports.SearchQueryChanged("exemplo"))
  let #(old, _) = imports.update_list(query, imports.SubmitSearch)
  assert string.contains(list_html(old), "Buscando…")
  let #(cleared, _) = imports.update_list(old, imports.ClearSearch)
  let #(new_query, _) =
    imports.update_list(cleared, imports.SearchQueryChanged("teste"))
  let #(new, _) = imports.update_list(new_query, imports.SubmitSearch)
  let result = types.SearchTextResponse("teste", "teste", 0, [])
  let #(done, _) =
    imports.update_list(
      new,
      imports.GotSearchResult(new.search_generation, Ok(result)),
    )
  let #(stale, _) =
    imports.update_list(
      done,
      imports.GotSearchResult(old.search_generation, Error(failure)),
    )
  assert stale == done
  assert string.contains(list_html(done), "Busca concluída")
  let #(ready, _) =
    imports.update_list(done, imports.ResetSearchButton(new.search_generation))
  assert string.contains(list_html(ready), "Nenhum resultado")
  assert !string.contains(list_html(ready), "Busca concluída")
}

pub fn pending_decision_cannot_be_resubmitted_or_cancelled_test() {
  let detail = batch()
  let #(initial, _) = imports.init_detail(detail.batch.id)
  let #(view, _) = imports.update_detail(initial, imports.GotDetail(Ok(detail)))
  let #(open, _) = imports.update_detail(view, imports.OpenDiscardDialog)
  let #(reason, _) =
    imports.update_detail(open, imports.DiscardReasonInput("Duplicado"))
  let #(pending, _) = imports.update_detail(reason, imports.ConfirmDiscardBatch)
  assert pending.discarding
  let #(escape, _) = imports.update_detail(pending, imports.CloseDiscardDialog)
  assert escape == pending
  let #(confirm, _) = imports.update_detail(pending, imports.CommitBatch)
  assert confirm == pending
  let #(retry, _) = imports.update_detail(pending, imports.ConfirmDiscardBatch)
  assert retry == pending
}

pub fn run_feedback_depends_on_report_status_and_keeps_summary_test() {
  let assert Ok(routines) =
    json.parse(
      read_text_file("../fixtures/api/routine_list.json"),
      types.routine_list_response_decoder(),
    )
  let #(initial, _) = system.init()
  let #(ready, _) = system.update(initial, system.GotRoutines(Ok(routines)))
  let #(pending, _) = system.update(ready, system.RunRoutine("drift_check"))
  let report =
    types.RoutineRunResponse("drift_check", "ok", Some(9), 1, [], None, None)
  let #(done, _) =
    system.update(pending, system.GotRunResult(report.routine, Ok(report)))
  assert string.contains(
    element.to_string(system.view(done, None, display)),
    "data-state=\"success\"",
  )
  let #(reset, _) =
    system.update(done, system.ResetRunButton(report.routine, report.run_id))
  assert !reset.show_run_success
  assert reset.run_result == Some(Ok(report))

  let failed =
    types.RoutineRunResponse(
      ..report,
      status: "error",
      error: Some("Sem resposta."),
    )
  let #(rejected, _) =
    system.update(pending, system.GotRunResult(report.routine, Ok(failed)))
  let html = element.to_string(system.view(rejected, None, display))
  assert string.contains(html, "Falhou. Tentar de novo")
  assert string.contains(html, "Sem resposta.")
  assert !string.contains(html, "data-state=\"success\"")
}
