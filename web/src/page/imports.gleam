//// Imports screen (`/imports`) and Batch Review screen (`/imports/{id}`) · Fase 2.
////
//// Follows `docs/interface/dashboard.md`, `docs/interface/design/telas-e-fluxos.md`,
//// and `docs/interface/design/componentes-e-estados.md`:
//// - `/imports`: file upload (dropzone + file picker) -> recognized importer or
////   ready-to-copy Portuguese AI prompt, full-text search (`search_text`),
////   staging/historical batches with URL-persisted status filter, and registered documents.
//// - `/imports/{id}`: strict reading order — batch identification, blockers & warnings,
////   position reconciliation (plus opening-position replacements), proposed entries &
////   new assets side-by-side with the opaque original document viewer, and decision bar
////   (**Confirmar lote** / **Descartar lote** + audit link).
//// - Discreet mode hides absolute values, quantities, search snippets, and the entire
////   unstructured original document text.

import api/client
import api/types.{
  type AccountItem, type AccountListResponse, type DocumentListResponse,
  type DocumentRecord, type DocumentUploadResponse,
  type ImportBatchCommitResponse, type ImportBatchDetailResponse,
  type ImportBatchDiscardResponse, type ImportBatchListResponse,
  type ImportBatchRecord, type ImportEntryRecord, type ImportRunResponse,
  type OpeningReplacement, type PositionReconciliation, type ProposedNewAsset,
  type SearchHit, type SearchTextResponse, type ValidationIssue,
}
import format
import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import page/common
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import route
import ui/ai_prompt
import ui/badge
import ui/browser
import ui/clipboard
import ui/controls
import ui/dialog
import ui/icons

pub const upload_input_id = "pfip-upload-file-input"

// ---------------------------------------------------------------------------
// 1. Imports List (`/imports`)
// ---------------------------------------------------------------------------

pub type ListModel {
  ListModel(
    status_filter: Option(String),
    documents: Remote(DocumentListResponse),
    batches: Remote(ImportBatchListResponse),
    accounts: Remote(AccountListResponse),
    reloading: Bool,
    // Upload form state
    selected_filename: Option(String),
    upload_account_id: Option(Int),
    upload_kind: Option(String),
    upload_state: controls.ActionState,
    upload_generation: Int,
    upload_error: Option(String),
    upload_result: Option(DocumentUploadResponse),
    // Running deterministic importer from upload or document table
    importer_target: Option(#(Int, Option(String))),
    importer_result: Remote(ImportRunResponse),
    // Text search (`search_text`)
    search_query: String,
    search_results: Remote(SearchTextResponse),
    search_generation: Int,
    show_search_success: Bool,
    // Clipboard confirmation key
    clipboard: clipboard.Model(String),
  )
}

pub type ListMsg {
  GotDocuments(Result(DocumentListResponse, ApiError))
  GotBatches(Result(ImportBatchListResponse, ApiError))
  GotAccounts(Result(AccountListResponse, ApiError))
  RetryList
  FileSelected(String)
  UploadAccountChanged(String)
  UploadKindChanged(String)
  SubmitUpload
  GotUploadResult(Result(DocumentUploadResponse, ApiError))
  ResetUploadButton(Int)
  ClearUploadResult
  RunImporter(document_id: Int, importer: Option(String))
  GotImportRun(Result(ImportRunResponse, ApiError))
  ResetImporterButton(Int)
  SearchQueryChanged(String)
  SubmitSearch
  ClearSearch
  GotSearchResult(Int, Result(SearchTextResponse, ApiError))
  ResetSearchButton(Int)
  Clipboard(clipboard.Msg(String))
}

pub fn init_list(
  status_filter: Option(String),
) -> #(ListModel, Effect(ListMsg)) {
  let model =
    ListModel(
      status_filter: status_filter,
      documents: Loading,
      batches: Loading,
      accounts: Loading,
      reloading: False,
      selected_filename: None,
      upload_account_id: None,
      upload_kind: None,
      upload_state: controls.Idle,
      upload_generation: 0,
      upload_error: None,
      upload_result: None,
      importer_target: None,
      importer_result: NotAsked,
      search_query: "",
      search_results: NotAsked,
      search_generation: 0,
      show_search_success: False,
      clipboard: clipboard.init(),
    )
  #(model, fetch_list_all(status_filter))
}

pub fn reload_list(model: ListModel) -> #(ListModel, Effect(ListMsg)) {
  #(ListModel(..model, reloading: True), fetch_list_all(model.status_filter))
}

pub fn sync_list_route(
  model: ListModel,
  status_filter: Option(String),
) -> #(ListModel, Effect(ListMsg)) {
  case model.status_filter == status_filter {
    True -> #(model, effect.none())
    False -> #(
      ListModel(..model, status_filter: status_filter, reloading: True),
      client.list_import_batches(
        status_filter,
        None,
        None,
        Some(100),
        GotBatches,
      ),
    )
  }
}

pub fn update_list(
  model: ListModel,
  msg: ListMsg,
) -> #(ListModel, Effect(ListMsg)) {
  case msg {
    GotDocuments(Ok(data)) -> #(
      ListModel(..model, documents: Loaded(data), reloading: False),
      effect.none(),
    )
    GotDocuments(Error(err)) -> #(
      ListModel(..model, documents: Failed(err), reloading: False),
      effect.none(),
    )
    GotBatches(Ok(data)) -> #(
      ListModel(..model, batches: Loaded(data), reloading: False),
      effect.none(),
    )
    GotBatches(Error(err)) -> #(
      ListModel(..model, batches: Failed(err), reloading: False),
      effect.none(),
    )
    GotAccounts(Ok(data)) -> #(
      ListModel(..model, accounts: Loaded(data)),
      effect.none(),
    )
    GotAccounts(Error(err)) -> #(
      ListModel(..model, accounts: Failed(err)),
      effect.none(),
    )
    RetryList -> #(
      ListModel(
        ..model,
        documents: Loading,
        batches: Loading,
        accounts: Loading,
        reloading: False,
      ),
      fetch_list_all(model.status_filter),
    )
    FileSelected(_) if model.upload_state == controls.Pending -> #(
      model,
      effect.none(),
    )
    FileSelected(raw_name) -> {
      let clean = extract_basename(raw_name)
      let name_opt = case clean {
        "" -> None
        n -> Some(n)
      }
      #(
        ListModel(
          ..model,
          selected_filename: name_opt,
          upload_error: None,
          upload_state: controls.Idle,
        ),
        effect.none(),
      )
    }
    UploadAccountChanged(raw) -> {
      let parsed = case int.parse(string.trim(raw)) {
        Ok(id) -> Some(id)
        Error(Nil) -> None
      }
      #(ListModel(..model, upload_account_id: parsed), effect.none())
    }
    UploadKindChanged(raw) -> {
      let trimmed = string.trim(raw)
      let kind = case trimmed {
        "" -> None
        v -> Some(v)
      }
      #(ListModel(..model, upload_kind: kind), effect.none())
    }
    SubmitUpload
      if model.upload_state == controls.Pending
      || model.upload_state == controls.Success
    -> #(model, effect.none())
    SubmitUpload -> #(
      ListModel(
        ..clear_finished_import(model),
        upload_state: controls.Pending,
        upload_generation: model.upload_generation + 1,
        upload_error: None,
      ),
      client.upload_document_from_input(
        upload_input_id,
        model.upload_account_id,
        model.upload_kind,
        GotUploadResult,
      ),
    )
    GotUploadResult(Ok(resp)) -> #(
      ListModel(
        ..model,
        upload_state: controls.Success,
        selected_filename: None,
        upload_error: None,
        upload_result: Some(resp),
        reloading: True,
      ),
      effect.batch([
        fetch_list_all(model.status_filter),
        controls.reset_after(ResetUploadButton(model.upload_generation)),
      ]),
    )
    GotUploadResult(Error(err)) -> #(
      ListModel(
        ..model,
        upload_state: controls.Failed,
        upload_error: Some(err.message),
      ),
      effect.none(),
    )
    ResetUploadButton(generation)
      if generation == model.upload_generation
      && model.upload_state == controls.Success
    -> #(ListModel(..model, upload_state: controls.Idle), effect.none())
    ResetUploadButton(_) -> #(model, effect.none())
    ClearUploadResult -> #(
      ListModel(..clear_finished_import(model), upload_result: None),
      effect.none(),
    )
    RunImporter(_, _) if model.importer_result == Loading -> #(
      model,
      effect.none(),
    )
    RunImporter(doc_id, importer) -> #(
      ListModel(
        ..model,
        importer_target: Some(#(doc_id, importer)),
        importer_result: Loading,
      ),
      client.run_importer(doc_id, importer, GotImportRun),
    )
    GotImportRun(Ok(resp)) -> #(
      ListModel(..model, importer_result: Loaded(resp), reloading: True),
      effect.batch([
        client.list_import_batches(
          model.status_filter,
          None,
          None,
          Some(100),
          GotBatches,
        ),
        controls.reset_after(ResetImporterButton(resp.batch.id)),
      ]),
    )
    GotImportRun(Error(err)) -> #(
      ListModel(..model, importer_result: Failed(err)),
      effect.none(),
    )
    ResetImporterButton(id) ->
      case model.importer_result {
        Loaded(result) if result.batch.id == id -> #(
          ListModel(..model, importer_target: None),
          effect.none(),
        )
        _ -> #(model, effect.none())
      }
    SearchQueryChanged(q) -> #(
      ListModel(
        ..model,
        search_query: q,
        search_results: NotAsked,
        show_search_success: False,
      ),
      effect.none(),
    )
    SubmitSearch if model.search_results == Loading -> #(model, effect.none())
    SubmitSearch -> {
      let q = string.trim(model.search_query)
      let generation = model.search_generation + 1
      case q {
        "" -> #(ListModel(..model, search_results: NotAsked), effect.none())
        _ -> #(
          ListModel(
            ..model,
            search_results: Loading,
            search_generation: generation,
            show_search_success: False,
          ),
          client.search_text(q, None, Some(25), GotSearchResult(generation, _)),
        )
      }
    }
    ClearSearch -> update_list(model, SearchQueryChanged(""))
    GotSearchResult(generation, _)
      if generation != model.search_generation || model.search_results != Loading
    -> #(model, effect.none())
    GotSearchResult(generation, Ok(resp)) -> #(
      ListModel(
        ..model,
        search_results: Loaded(resp),
        show_search_success: True,
      ),
      controls.reset_after(ResetSearchButton(generation)),
    )
    GotSearchResult(_, Error(err)) -> #(
      ListModel(..model, search_results: Failed(err)),
      effect.none(),
    )
    ResetSearchButton(generation) if generation == model.search_generation -> #(
      ListModel(..model, show_search_success: False),
      effect.none(),
    )
    ResetSearchButton(_) -> #(model, effect.none())
    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(ListModel(..model, clipboard: next), effect.map(fx, Clipboard))
    }
  }
}

fn clear_finished_import(model: ListModel) -> ListModel {
  case model.importer_result {
    Loading -> model
    _ -> ListModel(..model, importer_target: None, importer_result: NotAsked)
  }
}

// Both entry points can refer to the same document. Only the pressed button
// owns the feedback, and the shared result belongs to one request at a time.
fn importer_button(
  model: ListModel,
  document_id: Int,
  importer: Option(String),
) -> Element(ListMsg) {
  let target = model.importer_target == Some(#(document_id, importer))
  let state = case target, model.importer_result {
    True, Loading -> controls.Pending
    True, Loaded(_) -> controls.Success
    True, Failed(_) -> controls.Failed
    _, _ -> controls.Idle
  }
  let #(button, label, pending) = case importer {
    Some(_) -> #(
      controls.button(controls.Primary),
      "Criar lote em conferência",
      "Criando lote…",
    )
    None -> #(
      controls.button(controls.Secondary) |> controls.compact,
      "Rodar importador",
      "Executando…",
    )
  }
  button
  |> controls.action(
    state,
    label,
    pending,
    "Lote criado",
    "Falhou. Tentar de novo",
    RunImporter(document_id, importer),
    !target && model.importer_result == Loading,
    [],
  )
}

pub fn view_list(
  model: ListModel,
  display: controls.Display,
) -> Element(ListMsg) {
  let discreet = display.discreet
  let accounts = case model.accounts {
    Loaded(resp) -> resp.items
    _ -> []
  }
  let docs = case model.documents {
    Loaded(resp) -> resp.items
    _ -> []
  }
  let all_batches = case model.batches {
    Loaded(resp) -> resp.items
    _ -> []
  }

  let header =
    html.div([attribute.class("pfip-page-header")], [
      html.div([attribute.class("pfip-page-header-titles")], [
        html.h1([attribute.class("type-page-title")], [
          element.text("Importações"),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "Envie extratos ou planilhas, confira os lançamentos propostos e confirme apenas quando estiver tudo certo.",
          ),
        ]),
      ]),
      case model.reloading {
        True -> common.updating_badge()
        False -> element.none()
      },
    ])

  let upload_section = render_upload_section(model, accounts, display)
  let search_section = render_search_section(model, discreet)
  let batches_section = render_batches_section(model, docs)
  let docs_section =
    render_documents_section(model, docs, accounts, all_batches)

  html.div([attribute.class("pfip-page-stack")], [
    header,
    upload_section,
    batches_section,
    docs_section,
    search_section,
  ])
}

fn render_upload_section(
  model: ListModel,
  accounts: List(AccountItem),
  display: controls.Display,
) -> Element(ListMsg) {
  let file_label = case model.selected_filename {
    Some(name) -> "Arquivo selecionado: " <> name
    None ->
      "Nenhum arquivo selecionado. Aceita .xlsx (B3), .csv (Coinbase), .pdf, imagens ou texto (até 20 MB)."
  }

  let upload_error_node = case model.upload_error {
    Some(err) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--critical"),
          attribute.role("alert"),
        ],
        [icons.error(icons.Inline), html.span([], [element.text(err)])],
      )
    None -> element.none()
  }

  let run_error_node = case model.importer_result {
    Failed(err) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--critical"),
          attribute.role("alert"),
        ],
        [icons.error(icons.Inline), html.span([], [element.text(err.message)])],
      )
    _ -> element.none()
  }

  let last_run_node = case model.importer_result {
    Loaded(run) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--positive"),
          attribute.role("status"),
        ],
        [
          icons.check(icons.Inline),
          html.div([attribute.class("pfip-page-header-titles")], [
            html.span([], [
              element.text(
                "Lote #"
                <> int.to_string(run.batch.id)
                <> " criado em conferência com "
                <> int.to_string(list.length(run.entries))
                <> " lançamento(s) proposto(s).",
              ),
            ]),
            html.a(
              [
                attribute.href(
                  route.to_href(route.ImportBatchDetail(run.batch.id)),
                ),
                attribute.class("pfip-link"),
              ],
              [
                element.text(
                  "Abrir conferência do lote #" <> int.to_string(run.batch.id),
                ),
              ],
            ),
          ]),
        ],
      )
    _ -> element.none()
  }

  let upload_result_node = case model.upload_result {
    None -> element.none()
    Some(res) -> render_upload_result_card(res, model)
  }

  html.section(
    [
      attribute.class("pfip-section pfip-region"),
      attribute.aria_label("Envio de documento"),
    ],
    [
      html.h2([attribute.class("type-section-title")], [
        element.text("Enviar documento"),
      ]),
      controls.card("pfip-upload-card", [], [
        html.div(
          [
            attribute.id("pfip-upload-dropzone"),
            attribute.class("pfip-dropzone"),
          ],
          [
            html.div([attribute.class("pfip-badge-row")], [
              icons.upload(icons.Nav),
              html.span([attribute.class("type-ui")], [
                element.text(
                  "Escolha um arquivo para registrar no banco criptografado",
                ),
              ]),
            ]),
            html.input([
              attribute.id(upload_input_id),
              attribute.type_("file"),
              attribute.class("pfip-input"),
              attribute.aria_label("Escolher arquivo de documento"),
              attribute.disabled(model.upload_state == controls.Pending),
              event.on_change(FileSelected),
            ]),
            html.span([attribute.class("type-meta")], [
              element.text(file_label),
            ]),
          ],
        ),
        html.div([attribute.class("pfip-upload-meta")], [
          html.div([attribute.class("pfip-field")], [
            controls.select(
              display,
              "Conta (opcional)",
              [
                #("", "Detectar ou várias contas"),
                ..list.map(accounts, fn(acc) {
                  #(int.to_string(acc.id), acc.name)
                })
              ],
              case model.upload_account_id {
                Some(id) -> int.to_string(id)
                None -> ""
              },
              UploadAccountChanged,
            ),
          ]),
          html.div([attribute.class("pfip-field")], [
            controls.select(
              display,
              "Tipo (opcional)",
              [
                #("", "Automático / outro"),
                #("position_statement", "Extrato de posição"),
                #("trade_statement", "Extrato de negociação"),
                #("movement_statement", "Extrato de movimentação"),
                #("income_report", "Informe de rendimentos"),
                #("tax_report", "Relatório fiscal"),
                #("balance_statement", "Extrato de saldo"),
                #("other", "Outro documento"),
              ],
              option.unwrap(model.upload_kind, ""),
              UploadKindChanged,
            ),
          ]),
          controls.button(controls.Primary)
            |> controls.action(
              model.upload_state,
              "Enviar documento",
              "Enviando…",
              "Documento enviado",
              "Falhou. Reenviar",
              SubmitUpload,
              False,
              [],
            ),
        ]),
        upload_error_node,
        run_error_node,
        last_run_node,
        upload_result_node,
      ]),
    ],
  )
}

fn render_upload_result_card(
  res: DocumentUploadResponse,
  model: ListModel,
) -> Element(ListMsg) {
  let doc = res.document

  let dup_notice = case res.already_existed {
    True -> {
      let batch_links = case res.existing_batch_ids {
        [] -> [element.text(" Nenhum lote criado ainda.")]
        ids -> [
          element.text(" Lotes já originados: "),
          ..list.intersperse(
            list.map(ids, fn(bid) {
              html.a(
                [
                  attribute.href(route.to_href(route.ImportBatchDetail(bid))),
                  attribute.class("pfip-link"),
                ],
                [element.text("Lote #" <> int.to_string(bid))],
              )
            }),
            element.text(", "),
          )
        ]
      }
      html.div([attribute.class("pfip-notice pfip-notice--warning")], [
        icons.warning(icons.Inline),
        html.span([], [
          element.text(
            "Este arquivo já estava guardado (mesmo SHA-256) como documento #"
            <> int.to_string(doc.id)
            <> ".",
          ),
          ..batch_links
        ]),
      ])
    }
    False -> element.none()
  }

  let next_step = case res.recognized_importer {
    Some(importer) ->
      html.div([attribute.class("pfip-badge-row")], [
        badge.view(
          badge.Positive,
          "Importador reconhecido: " <> common.importer_label(importer),
        ),
        importer_button(model, doc.id, Some(importer)),
      ])
    None -> {
      let prompt =
        option.unwrap(
          res.ai_prompt,
          "Leia o documento "
            <> int.to_string(doc.id)
            <> " e crie o lote de importação.",
        )
      let key = "upload-doc-" <> int.to_string(doc.id)
      html.div([attribute.class("pfip-page-header-titles")], [
        html.span([attribute.class("type-meta")], [
          element.text(
            "Nenhum importador determinístico reconheceu este formato. Copie o pedido abaixo para a IA ler o documento e montar o lote em conferência:",
          ),
        ]),
        ai_prompt.view_with_preview(
          prompt,
          clipboard.state(model.clipboard, key),
          Clipboard(clipboard.Copy(key, prompt)),
        ),
      ])
    }
  }

  html.div([attribute.class("pfip-upload-result")], [
    html.div([attribute.class("pfip-section-header")], [
      html.strong([], [
        element.text(
          "Documento #"
          <> int.to_string(doc.id)
          <> " — "
          <> doc.filename
          <> " ("
          <> common.format_bytes(doc.size_bytes)
          <> ")",
        ),
      ]),
      controls.button(controls.Secondary)
        |> controls.compact
        |> controls.view(
          [
            attribute.type_("button"),
            event.on_click(ClearUploadResult),
          ],
          [element.text("Fechar aviso")],
        ),
    ]),
    dup_notice,
    next_step,
  ])
}

fn render_batches_section(
  model: ListModel,
  docs: List(DocumentRecord),
) -> Element(ListMsg) {
  let filters = [
    #(None, "Todos"),
    #(Some("draft"), "Rascunho"),
    #(Some("validated"), "Validados"),
    #(Some("committed"), "Confirmados"),
    #(Some("discarded"), "Descartados"),
    #(Some("reverted"), "Desfeitos"),
  ]

  let filter_bar =
    html.div(
      [
        attribute.class("pfip-filter-bar"),
        attribute.role("navigation"),
        attribute.aria_label("Filtrar lotes por situação"),
      ],
      list.map(filters, fn(item) {
        let #(status_opt, label) = item
        let is_active = model.status_filter == status_opt
        let kind = case is_active {
          True -> controls.Primary
          False -> controls.Secondary
        }
        controls.button(kind)
        |> controls.compact
        |> controls.view_link(
          [
            attribute.href(route.to_href(route.Imports(status: status_opt))),
            case is_active {
              True -> attribute.aria_current("page")
              False -> attribute.none()
            },
          ],
          [element.text(label)],
        )
      }),
    )

  let body = case model.batches {
    NotAsked ->
      common.not_asked_state(
        "Lotes de importação",
        "Aguardando consulta de lotes.",
      )
    Loading -> common.loading_state("lotes de importação")
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar os lotes de importação",
        err,
        RetryList,
      )
    Loaded(resp) ->
      case resp.items {
        [] ->
          common.empty_state(
            "Nenhum lote neste recorte",
            "Envie um arquivo acima ou peça à IA para montar um lote a partir de um documento.",
            case model.status_filter {
              Some(_) ->
                Some(
                  controls.button(controls.Secondary)
                  |> controls.compact
                  |> controls.view_link(
                    [
                      attribute.href(route.to_href(route.Imports(None))),
                    ],
                    [element.text("Mostrar todos os lotes")],
                  ),
                )
              None -> None
            },
          )
        items -> render_batches_table(items, docs)
      }
  }

  html.section([attribute.class("pfip-section pfip-region")], [
    html.div([attribute.class("pfip-section-header")], [
      html.h2([attribute.class("type-section-title")], [
        element.text("Lotes de importação"),
      ]),
      filter_bar,
    ]),
    body,
  ])
}

fn render_batches_table(
  batches: List(ImportBatchRecord),
  docs: List(DocumentRecord),
) -> Element(ListMsg) {
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.thead([], [
        html.tr([], [
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Lote"),
          ]),
          html.th([attribute.scope("col")], [element.text("Documento")]),
          html.th([attribute.scope("col")], [element.text("Situação")]),
          html.th([attribute.scope("col")], [element.text("Origem")]),
          html.th([attribute.scope("col"), attribute.class("pfip-num")], [
            element.text("Período"),
          ]),
          html.th([attribute.scope("col")], [element.text("Validação")]),
          html.th([attribute.scope("col")], [element.text("Ação")]),
        ]),
      ]),
      html.tbody(
        [],
        list.map(batches, fn(batch) {
          let doc_label = find_document_name(docs, batch.document_id)
          // The Open Finance routine's batches show the routine (Fase 9).
          let origin_label = case
            common.batch_routine_origin(batch.created_by),
            batch.importer
          {
            Some(origin), _ -> origin
            None, Some(imp) -> common.importer_label(imp)
            None, None -> batch.created_by
          }
          let blockers_n = list.length(batch.validation.blockers)
          let warnings_n = list.length(batch.validation.warnings)
          let val_summary = case blockers_n, warnings_n {
            0, 0 -> badge.view(badge.Positive, "Sem pendências")
            0, w -> badge.view(badge.Warning, int.to_string(w) <> " aviso(s)")
            b, 0 ->
              badge.view(badge.Critical, int.to_string(b) <> " bloqueio(s)")
            b, w ->
              badge.view(
                badge.Critical,
                int.to_string(b)
                  <> " bloqueio(s) · "
                  <> int.to_string(w)
                  <> " aviso(s)",
              )
          }
          let action_label = case batch.status {
            "draft" | "validated" -> "Conferir lote"
            _ -> "Ver lote"
          }
          html.tr([], [
            html.td([attribute.class("pfip-num")], [
              element.text("#" <> int.to_string(batch.id)),
            ]),
            html.td([], [element.text(doc_label)]),
            html.td([], [common.batch_status_badge(batch.status)]),
            html.td([], [element.text(origin_label)]),
            html.td([attribute.class("pfip-num")], [
              element.text(common.period_range_label(
                batch.period_start,
                batch.period_end,
              )),
            ]),
            html.td([], [val_summary]),
            html.td([], [
              html.a(
                [
                  attribute.href(
                    route.to_href(route.ImportBatchDetail(batch.id)),
                  ),
                  attribute.class("pfip-link"),
                ],
                [element.text(action_label)],
              ),
            ]),
          ])
        }),
      ),
    ]),
  ])
}

fn render_documents_section(
  model: ListModel,
  docs: List(DocumentRecord),
  accounts: List(AccountItem),
  batches: List(ImportBatchRecord),
) -> Element(ListMsg) {
  let body = case model.documents {
    NotAsked ->
      common.not_asked_state("Documentos", "Aguardando consulta de documentos.")
    Loading -> common.loading_state("documentos")
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar os documentos",
        err,
        RetryList,
      )
    Loaded(_) ->
      case docs {
        [] ->
          common.empty_state(
            "Nenhum documento guardado",
            "Envie um extrato ou planilha acima. Os arquivos originais ficam criptografados dentro do banco.",
            None,
          )
        items ->
          html.div([attribute.class("pfip-table-scroll")], [
            html.table([attribute.class("pfip-table")], [
              html.thead([], [
                html.tr([], [
                  html.th([attribute.scope("col")], [element.text("Documento")]),
                  html.th([attribute.scope("col")], [element.text("Tipo")]),
                  html.th([attribute.scope("col")], [element.text("Conta")]),
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [element.text("Período")],
                  ),
                  html.th([attribute.scope("col")], [element.text("Lotes")]),
                  html.th([attribute.scope("col")], [element.text("Ações")]),
                ]),
              ]),
              html.tbody(
                [],
                list.map(items, fn(doc) {
                  let doc_batches =
                    list.filter(batches, fn(b) { b.document_id == doc.id })
                  let account_cell = case doc.account_id {
                    None -> element.text("Múltiplas / não definida")
                    Some(aid) ->
                      html.a(
                        [
                          attribute.href(
                            route.to_href(route.AccountDetail(
                              aid,
                              route.default_account_tab,
                            )),
                          ),
                          attribute.class("pfip-link"),
                        ],
                        [element.text(find_account_name(accounts, aid))],
                      )
                  }
                  let batches_cell = case doc_batches {
                    [] ->
                      html.span([attribute.class("type-meta")], [
                        element.text("Nenhum lote"),
                      ])
                    bs ->
                      html.div(
                        [attribute.class("pfip-badge-row")],
                        list.map(bs, fn(b) {
                          html.a(
                            [
                              attribute.href(
                                route.to_href(route.ImportBatchDetail(b.id)),
                              ),
                              attribute.class("pfip-link"),
                            ],
                            [element.text("#" <> int.to_string(b.id))],
                          )
                        }),
                      )
                  }
                  let prompt =
                    "Leia o documento "
                    <> int.to_string(doc.id)
                    <> " e crie o lote de importação."
                  let copy_key = "doc-" <> int.to_string(doc.id)
                  html.tr([], [
                    html.td([], [
                      html.div([attribute.class("pfip-page-header-titles")], [
                        html.strong([], [element.text(doc.filename)]),
                        html.span([attribute.class("type-meta")], [
                          element.text(
                            "#"
                            <> int.to_string(doc.id)
                            <> " · "
                            <> common.format_bytes(doc.size_bytes)
                            <> " · "
                            <> format.format_datetime(doc.registered_at),
                          ),
                        ]),
                      ]),
                    ]),
                    html.td([], [
                      element.text(common.document_kind_label(doc.kind)),
                    ]),
                    html.td([], [account_cell]),
                    html.td([attribute.class("pfip-num")], [
                      element.text(common.period_range_label(
                        doc.period_start,
                        doc.period_end,
                      )),
                    ]),
                    html.td([], [batches_cell]),
                    html.td([], [
                      html.div([attribute.class("pfip-badge-row")], [
                        controls.button(controls.Secondary)
                          |> controls.compact
                          |> controls.view_link(
                            [
                              attribute.href(
                                "/api/v1/documents/"
                                <> int.to_string(doc.id)
                                <> "/content",
                              ),
                              attribute.attribute("download", doc.filename),
                            ],
                            [element.text("Baixar original")],
                          ),
                        importer_button(model, doc.id, None),
                        ai_prompt.view(
                          prompt,
                          clipboard.state(model.clipboard, copy_key),
                          Clipboard(clipboard.Copy(copy_key, prompt)),
                        ),
                      ]),
                    ]),
                  ])
                }),
              ),
            ]),
          ])
      }
  }

  html.section([attribute.class("pfip-section pfip-region")], [
    html.h2([attribute.class("type-section-title")], [
      element.text("Documentos guardados"),
    ]),
    body,
  ])
}

fn render_search_section(model: ListModel, discreet: Bool) -> Element(ListMsg) {
  let results_node = case model.search_results {
    NotAsked -> element.none()
    Loading -> common.loading_state("busca textual")
    Failed(err) -> common.error_notice("Falha na busca textual", err)
    Loaded(resp) ->
      case resp.items {
        [] ->
          html.p([attribute.class("type-meta")], [
            element.text(
              "Nenhum resultado encontrado para \"" <> resp.query <> "\".",
            ),
          ])
        hits ->
          html.div([attribute.class("pfip-section")], [
            html.span([attribute.class("type-meta")], [
              element.text(
                int.to_string(resp.total)
                <> " resultado(s) para \""
                <> resp.query
                <> "\"",
              ),
            ]),
            html.ul(
              [attribute.class("pfip-search-results")],
              list.map(hits, fn(hit) { render_search_hit(hit, discreet) }),
            ),
          ])
      }
  }

  html.section([attribute.class("pfip-section pfip-region")], [
    html.h2([attribute.class("type-section-title")], [
      element.text("Busca em documentos, notas e ativos"),
    ]),
    html.div([attribute.class("pfip-search-bar")], [
      html.div([attribute.class("pfip-search-input-wrap")], [
        html.label(
          [
            attribute.for("pfip-search-text-input"),
            attribute.class("pfip-field-label"),
          ],
          [element.text("Termo de busca (ignora acentos)")],
        ),
        controls.input([
          attribute.id("pfip-search-text-input"),
          attribute.type_("search"),
          attribute.placeholder("Ex.: bonificação, informe, ABCD3…"),
          attribute.value(model.search_query),
          event.on_input(SearchQueryChanged),
        ]),
      ]),
      controls.button(controls.Primary)
        |> controls.action(
          case model.search_results {
            Loading -> controls.Pending
            Failed(_) -> controls.Failed
            Loaded(_) if model.show_search_success -> controls.Success
            _ -> controls.Idle
          },
          "Buscar",
          "Buscando…",
          "Busca concluída",
          "Falhou. Buscar de novo",
          SubmitSearch,
          string.trim(model.search_query) == "",
          [],
        ),
      case model.search_query != "" || model.search_results != NotAsked {
        True ->
          controls.button(controls.Secondary)
          |> controls.view(
            [
              attribute.type_("button"),
              event.on_click(ClearSearch),
            ],
            [element.text("Limpar")],
          )
        False -> element.none()
      },
    ]),
    results_node,
  ])
}

fn render_search_hit(hit: SearchHit, discreet: Bool) -> Element(ListMsg) {
  let #(entity_badge, href) = case hit.entity_type {
    "document" -> #(
      badge.view(badge.Info, "Documento"),
      "/api/v1/documents/" <> int.to_string(hit.entity_id) <> "/content",
    )
    "ledger_entry" -> #(
      badge.view(badge.Neutral, "Lançamento"),
      route.to_href(route.Entries(None, None, None, False)),
    )
    "asset" -> #(
      badge.view(badge.Positive, "Ativo"),
      route.to_href(route.AssetDetail(hit.entity_id, None, None)),
    )
    other -> #(
      badge.view(badge.Neutral, other),
      route.to_href(route.Imports(None)),
    )
  }

  let snippet_view = case discreet {
    True ->
      html.span([attribute.class("type-meta")], [
        element.text("Trecho oculto no modo discreto."),
      ])
    False -> html.p([attribute.class("type-meta")], [element.text(hit.snippet)])
  }

  html.li([attribute.class("pfip-search-hit")], [
    html.div([attribute.class("pfip-badge-row")], [
      entity_badge,
      html.a([attribute.href(href), attribute.class("pfip-link")], [
        element.text(hit.title),
      ]),
    ]),
    snippet_view,
  ])
}

// ---------------------------------------------------------------------------
// 2. Batch Review (`/imports/{id}`)
// ---------------------------------------------------------------------------

pub type DetailModel {
  DetailModel(
    batch_id: Int,
    detail: Remote(ImportBatchDetailResponse),
    accounts: Remote(AccountListResponse),
    reloading: Bool,
    selected_entry_line: Option(Int),
    // Commit controls (including optional allow_mismatch when only position_mismatch blockers exist)
    allow_mismatch: Bool,
    mismatch_reason: String,
    committing: Bool,
    commit_error: Option(String),
    commit_result: Option(ImportBatchCommitResponse),
    // Discard dialog (`import_batch_discard` sensitive write)
    discard_open: Bool,
    discard_reason: String,
    discard_reason_error: Option(String),
    discard_submit_error: Option(String),
    discarding: Bool,
    discard_result: Option(ImportBatchDiscardResponse),
    clipboard: clipboard.Model(Nil),
  )
}

pub type DetailMsg {
  GotDetail(Result(ImportBatchDetailResponse, ApiError))
  GotDetailAccounts(Result(AccountListResponse, ApiError))
  RetryDetail
  SelectEntryLine(Int)
  ReturnToSelectedRow(Int)
  ToggleAllowMismatch
  MismatchReasonInput(String)
  CommitBatch
  GotCommitResult(Result(ImportBatchCommitResponse, ApiError))
  OpenDiscardDialog
  CloseDiscardDialog
  /// A press outside the dialog: it stays open, with what was typed.
  DialogKeptOpen
  DiscardReasonInput(String)
  ConfirmDiscardBatch
  GotDiscardResult(Result(ImportBatchDiscardResponse, ApiError))
  BatchClipboard(clipboard.Msg(Nil))
}

pub fn init_detail(batch_id: Int) -> #(DetailModel, Effect(DetailMsg)) {
  let model =
    DetailModel(
      batch_id: batch_id,
      detail: Loading,
      accounts: Loading,
      reloading: False,
      selected_entry_line: None,
      allow_mismatch: False,
      mismatch_reason: "",
      committing: False,
      commit_error: None,
      commit_result: None,
      discard_open: False,
      discard_reason: "",
      discard_reason_error: None,
      discard_submit_error: None,
      discarding: False,
      discard_result: None,
      clipboard: clipboard.init(),
    )
  #(model, fetch_detail_all(batch_id))
}

pub fn reload_detail(model: DetailModel) -> #(DetailModel, Effect(DetailMsg)) {
  #(DetailModel(..model, reloading: True), fetch_detail_all(model.batch_id))
}

pub fn update_detail(
  model: DetailModel,
  msg: DetailMsg,
) -> #(DetailModel, Effect(DetailMsg)) {
  case msg {
    GotDetail(Ok(data)) if data.batch.id != model.batch_id -> #(
      model,
      effect.none(),
    )
    GotDetail(Ok(data)) -> {
      let next_selected = case model.selected_entry_line {
        Some(line) ->
          case list.any(data.entries, fn(e) { e.line_no == line }) {
            True -> Some(line)
            False -> first_line_with_source(data.entries)
          }
        None -> first_line_with_source(data.entries)
      }
      #(
        DetailModel(
          ..model,
          detail: Loaded(data),
          reloading: False,
          selected_entry_line: next_selected,
          // Undoing a discard reopens the batch and its decision controls.
          discard_result: case data.batch.status {
            "draft" | "validated" -> None
            _ -> model.discard_result
          },
        ),
        effect.none(),
      )
    }
    GotDetail(Error(err)) -> #(
      DetailModel(..model, detail: Failed(err), reloading: False),
      effect.none(),
    )
    GotDetailAccounts(Ok(data)) -> #(
      DetailModel(..model, accounts: Loaded(data)),
      effect.none(),
    )
    GotDetailAccounts(Error(err)) -> #(
      DetailModel(..model, accounts: Failed(err)),
      effect.none(),
    )
    RetryDetail -> #(
      DetailModel(..model, detail: Loading, accounts: Loading, reloading: False),
      fetch_detail_all(model.batch_id),
    )
    SelectEntryLine(line_no) -> #(
      DetailModel(..model, selected_entry_line: Some(line_no)),
      effect.none(),
    )
    ReturnToSelectedRow(line_no) -> #(
      model,
      browser.scroll_and_focus_effect(
        "pfip-import-entry-row-" <> int.to_string(line_no),
      ),
    )
    ToggleAllowMismatch -> #(
      DetailModel(
        ..model,
        allow_mismatch: !model.allow_mismatch,
        commit_error: None,
      ),
      effect.none(),
    )
    MismatchReasonInput(reason) -> #(
      DetailModel(..model, mismatch_reason: reason, commit_error: None),
      effect.none(),
    )
    CommitBatch
      | OpenDiscardDialog
      | ConfirmDiscardBatch
      if model.committing
      || model.discarding
      || model.commit_result != None
      || model.discard_result != None
    -> #(model, effect.none())
    CloseDiscardDialog if model.discarding -> #(model, effect.none())
    CommitBatch -> {
      let reason_opt = case model.allow_mismatch {
        True -> {
          let trimmed = string.trim(model.mismatch_reason)
          case trimmed {
            "" -> None
            r -> Some(r)
          }
        }
        False -> None
      }
      case model.allow_mismatch && reason_opt == None {
        True -> #(
          DetailModel(
            ..model,
            commit_error: Some(
              "Informe o motivo para confirmar com divergência conhecida.",
            ),
          ),
          effect.none(),
        )
        False -> #(
          DetailModel(..model, committing: True, commit_error: None),
          client.commit_import_batch(
            model.batch_id,
            model.allow_mismatch,
            reason_opt,
            GotCommitResult,
          ),
        )
      }
    }
    GotCommitResult(Ok(resp)) if resp.batch.id != model.batch_id -> #(
      model,
      effect.none(),
    )
    GotCommitResult(Ok(resp)) -> #(
      DetailModel(
        ..model,
        committing: False,
        commit_error: None,
        commit_result: Some(resp),
        reloading: True,
      ),
      client.get_import_batch(model.batch_id, GotDetail),
    )
    GotCommitResult(Error(err)) -> #(
      DetailModel(..model, committing: False, commit_error: Some(err.message)),
      effect.none(),
    )
    OpenDiscardDialog -> #(
      DetailModel(
        ..model,
        discard_open: True,
        discard_reason: "",
        discard_reason_error: None,
        discard_submit_error: None,
      ),
      effect.none(),
    )
    DialogKeptOpen -> #(model, effect.none())
    CloseDiscardDialog -> #(
      DetailModel(..model, discard_open: False, discarding: False),
      effect.none(),
    )
    DiscardReasonInput(reason) -> #(
      DetailModel(
        ..model,
        discard_reason: reason,
        discard_reason_error: None,
        discard_submit_error: None,
      ),
      effect.none(),
    )
    ConfirmDiscardBatch -> {
      let trimmed = string.trim(model.discard_reason)
      case trimmed {
        "" -> #(
          DetailModel(
            ..model,
            discard_reason_error: Some("Informe o motivo do descarte."),
          ),
          effect.none(),
        )
        reason -> #(
          DetailModel(
            ..model,
            discarding: True,
            discard_reason_error: None,
            discard_submit_error: None,
          ),
          client.discard_import_batch(model.batch_id, reason, GotDiscardResult),
        )
      }
    }
    GotDiscardResult(Ok(resp)) if resp.batch.id != model.batch_id -> #(
      model,
      effect.none(),
    )
    GotDiscardResult(Ok(resp)) -> #(
      DetailModel(
        ..model,
        discarding: False,
        discard_open: False,
        discard_result: Some(resp),
        reloading: True,
      ),
      client.get_import_batch(model.batch_id, GotDetail),
    )
    GotDiscardResult(Error(err)) -> #(
      DetailModel(
        ..model,
        discarding: False,
        discard_submit_error: Some(err.message),
      ),
      effect.none(),
    )
    BatchClipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(DetailModel(..model, clipboard: next), effect.map(fx, BatchClipboard))
    }
  }
}

pub fn view_detail(
  model: DetailModel,
  display: controls.Display,
) -> Element(DetailMsg) {
  let discreet = display.discreet
  let accounts = case model.accounts {
    Loaded(resp) -> resp.items
    _ -> []
  }

  case model.detail {
    NotAsked ->
      common.not_asked_state(
        "Conferência de lote",
        "Aguardando carregamento do lote.",
      )
    Loading -> common.loading_state("lote de importação")
    Failed(err) ->
      common.error_state(
        "Não foi possível carregar o lote #" <> int.to_string(model.batch_id),
        err,
        RetryDetail,
      )
    Loaded(data) -> render_detail_loaded(model, data, accounts, discreet)
  }
}

fn render_detail_loaded(
  model: DetailModel,
  data: ImportBatchDetailResponse,
  accounts: List(AccountItem),
  discreet: Bool,
) -> Element(DetailMsg) {
  let batch = data.batch
  let doc = data.document

  // 1. Identificação do lote
  let header = render_batch_header(model, batch, doc, accounts)

  // Outcome banners (commit / discard)
  let outcome_banner = render_decision_outcome(model)

  // 2. Bloqueios e avisos (no topo, em linguagem direta)
  let validation_section =
    render_validation_summary(batch, clipboard.state(model.clipboard, Nil))

  // 3. Conferência de posição (e substituição de posições iniciais)
  let reconciliation_section =
    render_reconciliation_section(batch, accounts, discreet)

  // 4. Lançamentos propostos e ativos novos lado a lado com o documento original (superfície opaca)
  let review_split =
    render_entries_and_document_split(model, data, accounts, discreet)

  // 5. Decisão (Confirmar lote / Descartar lote)
  let decision_section = render_decision_section(model, batch)

  // Modal de descarte (ação sensível)
  let discard_modal = case model.discard_open {
    True ->
      dialog.discard_batch_dialog(dialog.DiscardBatchDialogConfig(
        batch_id_label: "#" <> int.to_string(batch.id),
        document_name: doc.filename,
        reason: model.discard_reason,
        reason_error: model.discard_reason_error,
        submit_error: model.discard_submit_error,
        submitting: model.discarding,
        on_reason_input: DiscardReasonInput,
        on_confirm: ConfirmDiscardBatch,
        on_cancel: CloseDiscardDialog,
        on_dismiss_refused: DialogKeptOpen,
      ))
    False -> element.none()
  }

  html.div([attribute.class("pfip-page-stack")], [
    header,
    outcome_banner,
    validation_section,
    reconciliation_section,
    review_split,
    decision_section,
    discard_modal,
  ])
}

fn render_batch_header(
  model: DetailModel,
  batch: ImportBatchRecord,
  doc: DocumentRecord,
  accounts: List(AccountItem),
) -> Element(DetailMsg) {
  let account_text = case doc.account_id {
    Some(aid) -> find_account_name(accounts, aid)
    None -> "Múltiplas contas / conforme lançamentos"
  }
  let importer_suffix = case batch.importer {
    Some(imp) -> " (" <> common.importer_label(imp) <> ")"
    None -> ""
  }
  // A batch written by a connection routine is signed `system:<routine>`.
  let origin_text = case
    common.routine_author(batch.created_by),
    batch.importer
  {
    Some(routine), _ ->
      common.created_by_routine_label(routine) <> importer_suffix
    None, Some(imp) ->
      "Criado por: "
      <> common.importer_label(imp)
      <> " ("
      <> batch.created_by
      <> ")"
    None, None -> "Criado por: " <> batch.created_by
  }

  html.div([attribute.class("pfip-page-header")], [
    html.div([attribute.class("pfip-page-header-titles")], [
      html.a(
        [
          attribute.href(route.to_href(route.Imports(None))),
          attribute.class("pfip-link"),
        ],
        [element.text("← Importações")],
      ),
      html.div([attribute.class("pfip-badge-row")], [
        html.h1([attribute.class("type-page-title")], [
          element.text("Lote de importação #" <> int.to_string(batch.id)),
        ]),
        common.batch_status_badge(batch.status),
      ]),
      html.div([attribute.class("pfip-page-subtitle-row type-meta")], [
        html.span([], [element.text("Documento: " <> doc.filename)]),
        html.span([], [element.text("· Conta: " <> account_text)]),
        html.span([], [
          element.text(
            "· Período: "
            <> common.period_range_label(batch.period_start, batch.period_end),
          ),
        ]),
        html.span([], [element.text("· " <> origin_text)]),
        html.span([], [
          element.text(
            "· Criado em " <> format.format_datetime(batch.created_at),
          ),
        ]),
        case batch.committed_at {
          Some(at) ->
            html.span([], [
              element.text("· Confirmado em " <> format.format_datetime(at)),
            ])
          None -> element.none()
        },
      ]),
    ]),
    case model.reloading {
      True -> common.updating_badge()
      False -> element.none()
    },
  ])
}

fn render_decision_outcome(model: DetailModel) -> Element(DetailMsg) {
  case model.commit_result, model.discard_result {
    Some(res), _ -> {
      let audit_link = case res.audit_id {
        Some(aid) ->
          html.a(
            [
              attribute.href(route.to_href(route.Audit(None, None, Some(aid)))),
              attribute.class("pfip-link"),
            ],
            [
              element.text(
                "Ver efeito na Auditoria (#" <> int.to_string(aid) <> ")",
              ),
            ],
          )
        None ->
          html.a(
            [
              attribute.href(route.to_href(route.Audit(None, None, None))),
              attribute.class("pfip-link"),
            ],
            [element.text("Abrir Auditoria")],
          )
      }
      let rp_note = case res.restore_point {
        Some(rp) -> " Ponto de restauração criado: " <> rp <> "."
        None -> ""
      }
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--positive"),
          attribute.role("status"),
        ],
        [
          icons.check(icons.Inline),
          html.div([attribute.class("pfip-page-header-titles")], [
            html.strong([], [
              element.text(
                "Lote confirmado: "
                <> int.to_string(list.length(res.committed_entry_ids))
                <> " lançamento(s) gravado(s), "
                <> int.to_string(res.skipped_duplicate_count)
                <> " duplicata(s) ignorada(s), "
                <> int.to_string(list.length(res.created_asset_ids))
                <> " ativo(s) novo(s)."
                <> rp_note,
              ),
            ]),
            audit_link,
          ]),
        ],
      )
    }
    None, Some(res) -> {
      let audit_link = case res.audit_id {
        Some(aid) ->
          html.a(
            [
              attribute.href(route.to_href(route.Audit(None, None, Some(aid)))),
              attribute.class("pfip-link"),
            ],
            [
              element.text(
                "Ver registro na Auditoria (#" <> int.to_string(aid) <> ")",
              ),
            ],
          )
        None ->
          html.a(
            [
              attribute.href(route.to_href(route.Audit(None, None, None))),
              attribute.class("pfip-link"),
            ],
            [element.text("Abrir Auditoria")],
          )
      }
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--info"),
          attribute.role("status"),
        ],
        [
          icons.info(icons.Inline),
          html.div([attribute.class("pfip-page-header-titles")], [
            html.strong([], [
              element.text(
                "Lote #"
                <> int.to_string(res.batch.id)
                <> " descartado. Nenhum lançamento foi gravado no registro principal.",
              ),
            ]),
            audit_link,
          ]),
        ],
      )
    }
    None, None -> element.none()
  }
}

fn render_validation_summary(
  batch: ImportBatchRecord,
  copy_state: controls.ActionState,
) -> Element(DetailMsg) {
  let blockers = batch.validation.blockers
  let warnings = batch.validation.warnings

  let blockers_node = case blockers {
    [] ->
      html.div([attribute.class("pfip-notice pfip-notice--positive")], [
        icons.check(icons.Inline),
        html.span([], [
          element.text(
            "Nenhum bloqueio encontrado na validação determinística.",
          ),
        ]),
      ])
    items -> {
      let fix_prompt =
        "Confira e corrija os bloqueios no lote de importação "
        <> int.to_string(batch.id)
        <> "."
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--critical"),
          attribute.role("alert"),
        ],
        [
          icons.error(icons.Inline),
          html.div([attribute.class("pfip-section")], [
            html.strong([], [
              element.text(
                "Confirmação bloqueada: "
                <> int.to_string(list.length(items))
                <> " bloqueio(s) precisam ser resolvidos",
              ),
            ]),
            html.ul([], list.map(items, render_issue_item)),
            ai_prompt.view(
              fix_prompt,
              copy_state,
              BatchClipboard(clipboard.Copy(Nil, fix_prompt)),
            ),
          ]),
        ],
      )
    }
  }

  let warnings_node = case warnings {
    [] -> element.none()
    items ->
      html.div([attribute.class("pfip-notice pfip-notice--warning")], [
        icons.warning(icons.Inline),
        html.div([attribute.class("pfip-section")], [
          html.strong([], [
            element.text(
              int.to_string(list.length(items)) <> " aviso(s) para conferência",
            ),
          ]),
          html.ul([], list.map(items, render_issue_item)),
        ]),
      ])
  }

  html.section([attribute.class("pfip-section pfip-region")], [
    html.h2([attribute.class("type-section-title")], [
      element.text("Bloqueios e avisos"),
    ]),
    blockers_node,
    warnings_node,
  ])
}

fn render_issue_item(issue: ValidationIssue) -> Element(DetailMsg) {
  let prefix = case issue.line_no {
    Some(n) -> "Linha " <> int.to_string(n) <> ": "
    None -> ""
  }
  html.li([], [element.text(prefix <> issue.message)])
}

fn render_reconciliation_section(
  batch: ImportBatchRecord,
  accounts: List(AccountItem),
  discreet: Bool,
) -> Element(DetailMsg) {
  let recs = batch.validation.reconciliations
  let replacements = batch.validation.opening_replacements

  let rec_body = case recs {
    [] ->
      html.p([attribute.class("type-meta")], [
        element.text(
          "Este documento não trouxe posição final declarada para conferência.",
        ),
      ])
    items ->
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Ativo")]),
              html.th([attribute.scope("col")], [element.text("Conta")]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Data"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Esperado"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Declarado"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Diferença"),
              ]),
              html.th([attribute.scope("col")], [element.text("Situação")]),
            ]),
          ]),
          html.tbody(
            [],
            list.map(items, fn(r) {
              render_reconciliation_row(r, accounts, discreet)
            }),
          ),
        ]),
      ])
  }

  let replacements_node = case replacements {
    [] -> element.none()
    items ->
      html.div([attribute.class("pfip-section")], [
        html.h3([attribute.class("type-subsection-title")], [
          element.text("Substituição de posições iniciais"),
        ]),
        html.div([attribute.class("pfip-table-scroll")], [
          html.table([attribute.class("pfip-table")], [
            html.thead([], [
              html.tr([], [
                html.th([attribute.scope("col")], [element.text("Conta")]),
                html.th([attribute.scope("col")], [element.text("Data inicial")]),
                html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                  element.text("Qtd. inicial / calculada"),
                ]),
                html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                  element.text("Custo inicial / calculado"),
                ]),
                html.th([attribute.scope("col")], [element.text("Situação")]),
              ]),
            ]),
            html.tbody(
              [],
              list.map(items, fn(rep) {
                render_opening_replacement_row(rep, accounts, discreet)
              }),
            ),
          ]),
        ]),
      ])
  }

  html.section([attribute.class("pfip-section pfip-region")], [
    html.h2([attribute.class("type-section-title")], [
      element.text("Conferência de posição"),
    ]),
    rec_body,
    replacements_node,
  ])
}

fn render_reconciliation_row(
  rec: PositionReconciliation,
  accounts: List(AccountItem),
  discreet: Bool,
) -> Element(DetailMsg) {
  let status_badge = case rec.matches {
    True -> badge.view(badge.Positive, "Conferida")
    False -> badge.view(badge.Critical, "Divergência")
  }
  html.tr([], [
    html.td([], [html.strong([], [element.text(rec.asset_ref)])]),
    html.td([], [element.text(find_account_name(accounts, rec.account_id))]),
    html.td([attribute.class("pfip-num")], [
      element.text(format.format_date(rec.date)),
    ]),
    html.td([attribute.class("pfip-num")], [
      common.quantity_view(rec.expected_quantity, discreet),
    ]),
    html.td([attribute.class("pfip-num")], [
      common.quantity_view(rec.declared_quantity, discreet),
    ]),
    html.td([attribute.class("pfip-num")], [
      common.quantity_view(rec.difference, discreet),
    ]),
    html.td([], [status_badge]),
  ])
}

fn render_opening_replacement_row(
  rep: OpeningReplacement,
  accounts: List(AccountItem),
  discreet: Bool,
) -> Element(DetailMsg) {
  let status_badge = case rep.quantity_matches, rep.cost_matches {
    True, True -> badge.view(badge.Positive, "Substituição pronta")
    True, False -> badge.view(badge.Warning, "Custo diverge")
    False, _ -> badge.view(badge.Critical, "Quantidade diverge")
  }
  html.tr([], [
    html.td([], [element.text(find_account_name(accounts, rep.account_id))]),
    html.td([attribute.class("pfip-num")], [
      element.text(format.format_date(rep.opening_date)),
    ]),
    html.td([attribute.class("pfip-num")], [
      common.quantity_view(rep.opening_quantity, discreet),
      element.text(" / "),
      common.quantity_view(rep.computed_quantity, discreet),
    ]),
    html.td([attribute.class("pfip-num")], [
      common.money_view(rep.opening_cost, "BRL", discreet),
      element.text(" / "),
      common.money_view(rep.computed_cost, "BRL", discreet),
    ]),
    html.td([], [status_badge]),
  ])
}

fn render_entries_and_document_split(
  model: DetailModel,
  data: ImportBatchDetailResponse,
  accounts: List(AccountItem),
  discreet: Bool,
) -> Element(DetailMsg) {
  let new_assets_block = case data.batch.new_assets {
    [] -> element.none()
    assets ->
      html.div([attribute.class("pfip-section")], [
        html.h3([attribute.class("type-subsection-title")], [
          element.text(
            "Ativos novos que o lote cria ("
            <> int.to_string(list.length(assets))
            <> ")",
          ),
        ]),
        html.div([attribute.class("pfip-table-scroll")], [
          html.table([attribute.class("pfip-table")], [
            html.thead([], [
              html.tr([], [
                html.th([attribute.scope("col")], [element.text("Código")]),
                html.th([attribute.scope("col")], [element.text("Nome")]),
                html.th([attribute.scope("col")], [element.text("Tipo")]),
                html.th([attribute.scope("col")], [element.text("Moeda")]),
              ]),
            ]),
            html.tbody([], list.map(assets, render_new_asset_row)),
          ]),
        ]),
      ])
  }

  let entries_table = case data.entries {
    [] ->
      common.empty_state(
        "Nenhum lançamento proposto neste lote",
        "Use a IA (`import_batch_add_entries`) ou execute um importador para preencher o lote.",
        None,
      )
    entries ->
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Linha"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Data"),
              ]),
              html.th([attribute.scope("col")], [element.text("Tipo")]),
              html.th([attribute.scope("col")], [element.text("Ativo")]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Qtd."),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Valor"),
              ]),
              html.th([attribute.scope("col")], [element.text("Situação")]),
              html.th([attribute.scope("col")], [element.text("Origem")]),
            ]),
          ]),
          html.tbody(
            [],
            list.map(entries, fn(entry) {
              render_proposed_entry_row(
                entry,
                model.selected_entry_line == Some(entry.line_no),
                accounts,
                discreet,
              )
            }),
          ),
        ]),
      ])
  }

  let selected_entry = case model.selected_entry_line {
    Some(line) -> list.find(data.entries, fn(e) { e.line_no == line })
    None -> Error(Nil)
  }

  let doc_viewer =
    render_document_viewer(data.document, selected_entry, discreet)

  html.section([attribute.class("pfip-section pfip-region")], [
    html.h2([attribute.class("type-section-title")], [
      element.text("Lançamentos propostos e documento original"),
    ]),
    html.div([attribute.class("pfip-review-split")], [
      html.div([attribute.class("pfip-section")], [
        new_assets_block,
        entries_table,
      ]),
      doc_viewer,
    ]),
  ])
}

fn render_new_asset_row(asset: ProposedNewAsset) -> Element(DetailMsg) {
  html.tr([], [
    html.td([], [
      html.strong([], [
        element.text(option.unwrap(asset.symbol, asset.asset_ref)),
      ]),
    ]),
    html.td([], [element.text(asset.name)]),
    html.td([], [element.text(common.asset_kind_label(asset.kind))]),
    html.td([], [element.text(asset.currency)]),
  ])
}

fn render_proposed_entry_row(
  entry: ImportEntryRecord,
  selected: Bool,
  accounts: List(AccountItem),
  discreet: Bool,
) -> Element(DetailMsg) {
  let row_id = "pfip-import-entry-row-" <> int.to_string(entry.line_no)
  let date_str =
    common.json_object_string(entry.payload, "date")
    |> option.map(format.format_date)
    |> option.unwrap("—")
  let entry_type =
    common.json_object_string(entry.payload, "type")
    |> option.map(common.entry_type_label)
    |> option.unwrap("—")
  let asset_label = case common.json_object_string(entry.payload, "asset_ref") {
    Some(r) -> r
    None ->
      case common.json_object_int(entry.payload, "asset_id") {
        Some(aid) -> "Ativo #" <> int.to_string(aid)
        None -> "—"
      }
  }
  let acct_suffix = case common.json_object_int(entry.payload, "account_id") {
    Some(aid) -> " · " <> find_account_name(accounts, aid)
    None -> ""
  }
  let qty_cell = case common.json_object_string(entry.payload, "quantity") {
    Some(q) -> common.quantity_view(q, discreet)
    None -> element.text("—")
  }
  let currency =
    common.json_object_string(entry.payload, "currency")
    |> option.unwrap("BRL")
  let net_cell = case common.json_object_string(entry.payload, "net_amount") {
    Some(n) -> common.money_view(n, currency, discreet)
    None -> element.text("—")
  }
  let issues_note = case entry.issues {
    [] -> element.none()
    issues ->
      html.div([attribute.class("type-meta")], [
        element.text(string.join(list.map(issues, fn(i) { i.message }), " · ")),
      ])
  }
  let source_label =
    option.unwrap(entry.source_ref, "Linha " <> int.to_string(entry.line_no))

  html.tr(
    [
      attribute.class(case selected {
        True -> "pfip-row--selected"
        False -> ""
      }),
    ],
    [
      html.td([attribute.class("pfip-num")], [
        html.button(
          [
            attribute.id(row_id),
            attribute.type_("button"),
            attribute.class("pfip-row-select-btn"),
            case selected {
              True -> attribute.aria_current("true")
              False -> attribute.none()
            },
            event.on_click(SelectEntryLine(entry.line_no)),
          ],
          [element.text("#" <> int.to_string(entry.line_no))],
        ),
      ]),
      html.td([attribute.class("pfip-num")], [element.text(date_str)]),
      html.td([], [
        html.div([attribute.class("pfip-page-header-titles")], [
          html.span([], [element.text(entry_type)]),
          issues_note,
        ]),
      ]),
      html.td([], [element.text(asset_label <> acct_suffix)]),
      html.td([attribute.class("pfip-num")], [qty_cell]),
      html.td([attribute.class("pfip-num")], [net_cell]),
      html.td([], [common.import_entry_status_badge(entry.status)]),
      html.td([], [
        controls.button(controls.Secondary)
        |> controls.compact
        |> controls.view(
          [
            attribute.type_("button"),
            event.on_click(SelectEntryLine(entry.line_no)),
          ],
          [element.text(source_label)],
        ),
      ]),
    ],
  )
}

fn render_document_viewer(
  doc: DocumentRecord,
  selected_entry: Result(ImportEntryRecord, Nil),
  discreet: Bool,
) -> Element(DetailMsg) {
  let highlight_line_opt = case selected_entry {
    Ok(entry) ->
      entry.source_ref
      |> option.then(parse_source_ref_line)
    Error(Nil) -> None
  }

  let return_btn = case selected_entry {
    Ok(entry) ->
      controls.button(controls.Secondary)
      |> controls.compact
      |> controls.class("pfip-return-row-btn")
      |> controls.view(
        [
          attribute.type_("button"),
          event.on_click(ReturnToSelectedRow(entry.line_no)),
        ],
        [
          element.text("Voltar à linha #" <> int.to_string(entry.line_no)),
        ],
      )
    Error(Nil) -> element.none()
  }

  let content_body = case discreet {
    True ->
      html.div(
        [
          attribute.class("pfip-discreet-doc-mask"),
          attribute.aria_label("Documento original oculto no modo discreto"),
        ],
        [
          html.strong([], [
            element.text("Documento original oculto no modo discreto"),
          ]),
          html.p([attribute.class("type-meta")], [
            element.text(
              "O conteúdo bruto do extrato pode conter valores financeiros. Desative o Modo discreto na barra superior para inspecionar o documento.",
            ),
          ]),
        ],
      )
    False ->
      case doc.text {
        Some(raw_text) if raw_text != "" -> {
          let lines = string.split(raw_text, "\n")
          html.div(
            [
              attribute.class("pfip-doc-lines"),
              attribute.tabindex(0),
              attribute.aria_label("Texto extraído do documento original"),
            ],
            list.index_map(lines, fn(line, idx) {
              let line_num = idx + 1
              let highlighted = highlight_line_opt == Some(line_num)
              html.div(
                [
                  attribute.class(case highlighted {
                    True -> "pfip-doc-line pfip-doc-line--highlight"
                    False -> "pfip-doc-line"
                  }),
                ],
                [
                  html.span([attribute.class("pfip-doc-line-no")], [
                    element.text(int.to_string(line_num)),
                  ]),
                  html.span([], [element.text(line)]),
                ],
              )
            }),
          )
        }
        _ ->
          html.div([attribute.class("pfip-discreet-doc-mask")], [
            html.p([attribute.class("type-body")], [
              element.text(
                "Este arquivo não possui texto extraído em linha (ex.: PDF ou imagem). Use o botão acima para baixar e conferir o arquivo original.",
              ),
            ]),
          ])
      }
  }

  controls.card_as(
    html.aside,
    "pfip-doc-viewer",
    [
      attribute.aria_label("Documento original"),
    ],
    [
      html.div([attribute.class("pfip-doc-viewer-header")], [
        html.div([attribute.class("pfip-page-header-titles")], [
          html.strong([], [
            icons.document(icons.Inline),
            element.text(" " <> doc.filename),
          ]),
          html.span([attribute.class("type-meta")], [
            element.text(
              doc.mime <> " · " <> common.format_bytes(doc.size_bytes),
            ),
          ]),
        ]),
        html.div([attribute.class("pfip-badge-row")], [
          return_btn,
          controls.button(controls.Secondary)
            |> controls.compact
            |> controls.view_link(
              [
                attribute.href(
                  "/api/v1/documents/" <> int.to_string(doc.id) <> "/content",
                ),
                attribute.attribute("download", doc.filename),
              ],
              [element.text("Baixar original")],
            ),
        ]),
      ]),
      content_body,
    ],
  )
}

fn render_decision_section(
  model: DetailModel,
  batch: ImportBatchRecord,
) -> Element(DetailMsg) {
  let is_open = batch.status == "draft" || batch.status == "validated"
  case is_open {
    False ->
      controls.card_as(html.section, "pfip-decision-bar pfip-region", [], [
        html.div([attribute.class("pfip-section-header")], [
          html.div([attribute.class("pfip-badge-row")], [
            html.h2([attribute.class("type-section-title")], [
              element.text("Decisão"),
            ]),
            common.batch_status_badge(batch.status),
          ]),
          html.a(
            [
              attribute.href(route.to_href(route.Audit(None, None, None))),
              attribute.class("pfip-link"),
            ],
            [element.text("Consultar na Auditoria")],
          ),
        ]),
        html.p([attribute.class("type-meta")], [
          element.text(
            "Este lote já está encerrado na situação \""
            <> common.batch_status_label(batch.status)
            <> "\".",
          ),
        ]),
      ])
    True -> {
      let blockers = batch.validation.blockers
      let has_blockers = blockers != []
      let only_position_mismatch =
        has_blockers
        && list.all(blockers, fn(b) { b.code == "position_mismatch" })
      let decided = model.commit_result != None || model.discard_result != None
      let can_confirm =
        !model.discarding
        && model.discard_result == None
        && {
          !has_blockers
          || {
            only_position_mismatch
            && model.allow_mismatch
            && string.trim(model.mismatch_reason) != ""
          }
        }

      let status_explanation = case has_blockers, only_position_mismatch {
        False, _ ->
          html.span([attribute.class("type-meta")], [
            element.text(
              "Validação sem bloqueios. Ao confirmar, os lançamentos pendentes entram no registro principal em uma única transação auditada.",
            ),
          ])
        True, True ->
          html.span([attribute.class("type-meta")], [
            element.text(
              "Confirmação normal bloqueada por divergência de posição declarada. Corrija o lote ou aceite a divergência com motivo explícito (ela ficará visível em Qualidade dos dados).",
            ),
          ])
        True, False ->
          html.span([attribute.class("type-meta")], [
            element.text(
              "Confirmar lote está desabilitado enquanto houver bloqueio ("
              <> int.to_string(list.length(blockers))
              <> " bloqueio(s) acima).",
            ),
          ])
      }

      let mismatch_controls = case only_position_mismatch {
        False -> element.none()
        True ->
          html.div([attribute.class("pfip-section")], [
            html.label([attribute.class("pfip-checkbox-row")], [
              html.input([
                attribute.type_("checkbox"),
                attribute.checked(model.allow_mismatch),
                attribute.disabled(model.committing || decided),
                event.on_click(ToggleAllowMismatch),
              ]),
              html.span([], [
                element.text(
                  "Confirmar com divergência conhecida (allow_mismatch)",
                ),
              ]),
            ]),
            case model.allow_mismatch {
              True ->
                html.div([attribute.class("pfip-field")], [
                  html.label(
                    [
                      attribute.for("pfip-mismatch-reason"),
                      attribute.class("pfip-field-label"),
                    ],
                    [element.text("Motivo para aceitar a divergência")],
                  ),
                  controls.input([
                    attribute.id("pfip-mismatch-reason"),
                    attribute.type_("text"),
                    attribute.disabled(model.committing || decided),
                    attribute.placeholder(
                      "Ex.: Diferença pendente de evento societário em apuração",
                    ),
                    attribute.value(model.mismatch_reason),
                    event.on_input(MismatchReasonInput),
                  ]),
                ])
              False -> element.none()
            },
          ])
      }

      let commit_error_node = case model.commit_error {
        Some(err) ->
          html.div(
            [
              attribute.class("pfip-notice pfip-notice--critical"),
              attribute.role("alert"),
            ],
            [icons.error(icons.Inline), html.span([], [element.text(err)])],
          )
        None -> element.none()
      }

      controls.card_as(html.section, "pfip-decision-bar pfip-region", [], [
        html.h2([attribute.class("type-section-title")], [
          element.text("Decisão"),
        ]),
        status_explanation,
        mismatch_controls,
        commit_error_node,
        html.div([attribute.class("pfip-decision-actions")], [
          html.div([attribute.class("pfip-decision-primary")], [
            controls.button(controls.Primary)
            |> controls.action(
              case model.committing, model.commit_error, model.commit_result {
                True, _, _ -> controls.Pending
                _, Some(_), _ -> controls.Failed
                _, _, Some(_) -> controls.Success
                _, _, _ -> controls.Idle
              },
              "Confirmar lote",
              "Confirmando…",
              "Lote confirmado",
              "Falhou. Tentar de novo",
              CommitBatch,
              !can_confirm,
              [],
            ),
          ]),
          controls.button(controls.Danger)
            |> controls.view(
              [
                attribute.type_("button"),
                attribute.disabled(
                  model.committing || model.discarding || decided,
                ),
                event.on_click(OpenDiscardDialog),
              ],
              [
                icons.close(icons.Inline),
                html.span([], [element.text("Descartar lote")]),
              ],
            ),
        ]),
      ])
    }
  }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn fetch_list_all(status_filter: Option(String)) -> Effect(ListMsg) {
  effect.batch([
    client.list_documents(None, None, Some(100), GotDocuments),
    client.list_import_batches(status_filter, None, None, Some(100), GotBatches),
    client.list_accounts(GotAccounts),
  ])
}

fn fetch_detail_all(batch_id: Int) -> Effect(DetailMsg) {
  effect.batch([
    client.get_import_batch(batch_id, GotDetail),
    client.list_accounts(GotDetailAccounts),
  ])
}

fn find_document_name(docs: List(DocumentRecord), doc_id: Int) -> String {
  case list.find(docs, fn(d) { d.id == doc_id }) {
    Ok(doc) -> doc.filename
    Error(Nil) -> "Documento #" <> int.to_string(doc_id)
  }
}

fn find_account_name(accounts: List(AccountItem), account_id: Int) -> String {
  case list.find(accounts, fn(a) { a.id == account_id }) {
    Ok(acc) -> acc.name
    Error(Nil) -> "Conta #" <> int.to_string(account_id)
  }
}

fn extract_basename(path: String) -> String {
  path
  |> string.replace("\\", "/")
  |> string.split("/")
  |> list.last
  |> option.from_result
  |> option.unwrap("")
  |> string.trim
}

fn first_line_with_source(entries: List(ImportEntryRecord)) -> Option(Int) {
  case entries {
    [first, ..] -> Some(first.line_no)
    [] -> None
  }
}

/// Extracts a 1-based line number from common `source_ref` formats like
/// `"linha 3"`, `"Linha 12"`, `"line 4"`, or `"aba Posição, linha 7"`.
pub fn parse_source_ref_line(source_ref: String) -> Option(Int) {
  let lower = string.lowercase(source_ref)
  let after_marker = case string.split_once(lower, "linha") {
    Ok(#(_, rest)) -> Some(rest)
    Error(Nil) ->
      case string.split_once(lower, "line") {
        Ok(#(_, rest)) -> Some(rest)
        Error(Nil) -> None
      }
  }
  case after_marker {
    None -> None
    Some(rest) -> extract_first_int(rest)
  }
}

fn extract_first_int(text: String) -> Option(Int) {
  let digits =
    text
    |> string.to_graphemes
    |> list.drop_while(fn(c) { !is_digit(c) })
    |> list.take_while(is_digit)
    |> string.concat
  case int.parse(digits) {
    Ok(n) if n > 0 -> Some(n)
    _ -> None
  }
}

fn is_digit(c: String) -> Bool {
  case c {
    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" -> True
    _ -> False
  }
}
