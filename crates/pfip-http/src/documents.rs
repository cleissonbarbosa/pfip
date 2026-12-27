//! Document upload (`POST /api/v1/documents`) and authenticated binary download
//! (`GET /api/v1/documents/{id}/content`) endpoints for PFIP Phase 2.

use std::str::FromStr;

use axum::Json;
use axum::extract::{FromRequest, Multipart, Path, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use futures::StreamExt;
use jiff::civil::Date;
use pfip_app::capabilities::import::{DocumentRegister, DocumentRegisterInput};
use pfip_app::{Actor, AppError, DocumentKind, DocumentRecord, StoreExt, TokenProfile};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HttpState;
use crate::api::{HttpErrorBody, HttpErrorEnvelope, app_error_to_response};

/// Default maximum uploaded document size in bytes (20 MB, matching `docs/arquitetura/api-http.md`).
pub const DEFAULT_MAX_DOCUMENT_SIZE_BYTES: usize = 20 * 1024 * 1024;

/// Header carrying the original filename on raw binary uploads to `POST /api/v1/documents`.
pub const FILENAME_HEADER_NAME: &str = "X-PFIP-Filename";

/// Optional header carrying `DocumentKind` on raw binary uploads.
pub const DOCUMENT_KIND_HEADER_NAME: &str = "X-PFIP-Document-Kind";

/// Optional header carrying `account_id` on raw binary uploads.
pub const ACCOUNT_ID_HEADER_NAME: &str = "X-PFIP-Account-Id";

/// Optional header carrying `period_start` (`AAAA-MM-DD`) on raw binary uploads.
pub const PERIOD_START_HEADER_NAME: &str = "X-PFIP-Period-Start";

/// Optional header carrying `period_end` (`AAAA-MM-DD`) on raw binary uploads.
pub const PERIOD_END_HEADER_NAME: &str = "X-PFIP-Period-End";

/// Response returned by `POST /api/v1/documents`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentUploadResponse {
    /// Metadados do documento registrado ou já existente (sem bytes binários brutos).
    pub document: DocumentRecord,
    /// Verdadeiro quando o mesmo arquivo (mesmo SHA-256) já estava registrado no banco.
    pub already_existed: bool,
    /// Identificadores de lotes já originados deste documento, quando `already_existed == true`.
    pub existing_batch_ids: Vec<i64>,
    /// Nome do importador determinístico que reconheceu o arquivo, se houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recognized_importer: Option<String>,
    /// Sugestão pronta em português para pedir a leitura à IA quando nenhum importador determinístico reconhece o arquivo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_prompt: Option<String>,
    /// Identificador do registro na trilha de auditoria.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_id: Option<i64>,
}

/// Optional metadata query parameters accepted on raw binary uploads to `POST /api/v1/documents`.
#[derive(Debug, Default, Deserialize)]
struct UploadQueryMeta {
    kind: Option<String>,
    account_id: Option<String>,
    period_start: Option<String>,
    period_end: Option<String>,
}

struct ParsedUpload {
    filename: String,
    mime: Option<String>,
    bytes: Vec<u8>,
    kind: Option<DocumentKind>,
    account_id: Option<i64>,
    period_start: Option<Date>,
    period_end: Option<Date>,
}

fn payload_too_large_response(max_bytes: usize) -> Response {
    let max_mb = max_bytes.div_ceil(1024 * 1024);
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        Json(HttpErrorEnvelope {
            error: HttpErrorBody {
                code: "payload_too_large".to_string(),
                message: format!(
                    "O arquivo excede o limite máximo permitido ({max_bytes} bytes, aproximadamente {max_mb} MB)."
                ),
                field: Some("file".to_string()),
                hint: Some(
                    "Divida o documento em arquivos menores ou ajuste o limite configurado."
                        .to_string(),
                ),
                suggestions: Vec::new(),
            },
            quality: None,
        }),
    )
        .into_response()
}

fn parse_optional_kind(raw: Option<&str>) -> Result<Option<DocumentKind>, AppError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    DocumentKind::parse_str(trimmed).map(Some).ok_or_else(|| {
        AppError::validation(
            "kind",
            format!("Tipo de documento inválido: '{trimmed}'."),
            "Use um dos tipos válidos: position_statement, trade_statement, movement_statement, income_report, tax_report, balance_statement ou other.",
        )
    })
}

fn parse_optional_account_id(raw: Option<&str>) -> Result<Option<i64>, AppError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    trimmed.parse::<i64>().map(Some).map_err(|_| {
        AppError::validation(
            "account_id",
            format!("Identificador de conta inválido: '{trimmed}'."),
            "Informe um número inteiro válido para `account_id`.",
        )
    })
}

fn parse_optional_date(field: &str, raw: Option<&str>) -> Result<Option<Date>, AppError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    Date::from_str(trimmed).map(Some).map_err(|_| {
        AppError::validation(
            field,
            format!("Data inválida em `{field}`: '{trimmed}'."),
            "Use o formato ISO `AAAA-MM-DD`.",
        )
    })
}

fn normalize_optional_mime(raw: Option<&str>) -> Option<String> {
    let value = raw?.split(';').next()?.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("application/octet-stream") {
        None
    } else {
        Some(value.to_string())
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

async fn parse_multipart_upload(
    req: Request,
    state: &HttpState,
    max_bytes: usize,
) -> Result<ParsedUpload, Response> {
    let mut multipart = Multipart::from_request(req, state).await.map_err(|err| {
        app_error_to_response(AppError::validation(
            "file",
            format!("Corpo multipart inválido: {err}"),
            "Envie o arquivo no campo `file` usando `multipart/form-data`.",
        ))
    })?;

    let mut file_bytes: Option<Vec<u8>> = None;
    let mut filename: Option<String> = None;
    let mut mime: Option<String> = None;
    let mut kind_raw: Option<String> = None;
    let mut account_id_raw: Option<String> = None;
    let mut period_start_raw: Option<String> = None;
    let mut period_end_raw: Option<String> = None;

    while let Some(mut field) = multipart.next_field().await.map_err(|err| {
        app_error_to_response(AppError::validation(
            "file",
            format!("Falha ao ler campo multipart: {err}"),
            "Verifique o formulário enviado e tente novamente.",
        ))
    })? {
        let field_name = field.name().unwrap_or("").to_string();
        match field_name.as_str() {
            "file" => {
                if filename.is_none()
                    && let Some(fname) = field.file_name().map(str::trim).filter(|s| !s.is_empty())
                {
                    filename = Some(fname.to_string());
                }
                if mime.is_none() {
                    mime = normalize_optional_mime(field.content_type());
                }
                let mut buf = Vec::new();
                while let Some(chunk) = field.chunk().await.map_err(|err| {
                    app_error_to_response(AppError::validation(
                        "file",
                        format!("Falha ao ler conteúdo do arquivo: {err}"),
                        "Envie o arquivo novamente.",
                    ))
                })? {
                    if buf.len().saturating_add(chunk.len()) > max_bytes {
                        return Err(payload_too_large_response(max_bytes));
                    }
                    buf.extend_from_slice(&chunk);
                }
                file_bytes = Some(buf);
            }
            "filename" => {
                let text = field.text().await.map_err(|err| {
                    app_error_to_response(AppError::validation(
                        "filename",
                        format!("Falha ao ler campo `filename`: {err}"),
                        "Envie um nome de arquivo válido em UTF-8.",
                    ))
                })?;
                if !text.trim().is_empty() {
                    filename = Some(text.trim().to_string());
                }
            }
            "kind" => {
                kind_raw = Some(field.text().await.map_err(|err| {
                    app_error_to_response(AppError::validation(
                        "kind",
                        format!("Falha ao ler campo `kind`: {err}"),
                        "Informe um tipo de documento válido.",
                    ))
                })?);
            }
            "account_id" => {
                account_id_raw = Some(field.text().await.map_err(|err| {
                    app_error_to_response(AppError::validation(
                        "account_id",
                        format!("Falha ao ler campo `account_id`: {err}"),
                        "Informe um identificador inteiro de conta.",
                    ))
                })?);
            }
            "period_start" => {
                period_start_raw = Some(field.text().await.map_err(|err| {
                    app_error_to_response(AppError::validation(
                        "period_start",
                        format!("Falha ao ler campo `period_start`: {err}"),
                        "Informe a data no formato `AAAA-MM-DD`.",
                    ))
                })?);
            }
            "period_end" => {
                period_end_raw = Some(field.text().await.map_err(|err| {
                    app_error_to_response(AppError::validation(
                        "period_end",
                        format!("Falha ao ler campo `period_end`: {err}"),
                        "Informe a data no formato `AAAA-MM-DD`.",
                    ))
                })?);
            }
            _ => {
                // Drain unrecognized form fields cleanly without failing the upload.
                while field.chunk().await.ok().flatten().is_some() {}
            }
        }
    }

    let bytes = file_bytes.ok_or_else(|| {
        app_error_to_response(AppError::validation(
            "file",
            "O campo obrigatório `file` não foi enviado no formulário.",
            "Anexe um arquivo no campo `file` da requisição `multipart/form-data`.",
        ))
    })?;
    let filename = filename.ok_or_else(|| {
        app_error_to_response(AppError::validation(
            "filename",
            "Nome do arquivo ausente no envio multipart.",
            "Informe o nome do arquivo no atributo `filename` da parte `file` ou no campo `filename`.",
        ))
    })?;

    let kind = parse_optional_kind(kind_raw.as_deref()).map_err(app_error_to_response)?;
    let account_id =
        parse_optional_account_id(account_id_raw.as_deref()).map_err(app_error_to_response)?;
    let period_start = parse_optional_date("period_start", period_start_raw.as_deref())
        .map_err(app_error_to_response)?;
    let period_end = parse_optional_date("period_end", period_end_raw.as_deref())
        .map_err(app_error_to_response)?;

    Ok(ParsedUpload {
        filename,
        mime,
        bytes,
        kind,
        account_id,
        period_start,
        period_end,
    })
}

async fn parse_raw_binary_upload(req: Request, max_bytes: usize) -> Result<ParsedUpload, Response> {
    let query_meta: UploadQueryMeta = req
        .uri()
        .query()
        .and_then(|q| serde_json::from_value(parse_query_map(q)).ok())
        .unwrap_or_default();

    let headers = req.headers();
    let filename = header_str(headers, FILENAME_HEADER_NAME)
        .map(str::to_string)
        .ok_or_else(|| {
            app_error_to_response(AppError::validation(
                "filename",
                format!(
                    "Cabeçalho `{FILENAME_HEADER_NAME}` obrigatório para envio binário direto."
                ),
                "Envie `X-PFIP-Filename: extrato.csv` ou utilize `multipart/form-data`.",
            ))
        })?;

    let mime = normalize_optional_mime(header_str(headers, CONTENT_TYPE.as_str()));
    let kind_raw = header_str(headers, DOCUMENT_KIND_HEADER_NAME)
        .map(str::to_string)
        .or(query_meta.kind);
    let account_id_raw = header_str(headers, ACCOUNT_ID_HEADER_NAME)
        .map(str::to_string)
        .or(query_meta.account_id);
    let period_start_raw = header_str(headers, PERIOD_START_HEADER_NAME)
        .map(str::to_string)
        .or(query_meta.period_start);
    let period_end_raw = header_str(headers, PERIOD_END_HEADER_NAME)
        .map(str::to_string)
        .or(query_meta.period_end);

    let kind = parse_optional_kind(kind_raw.as_deref()).map_err(app_error_to_response)?;
    let account_id =
        parse_optional_account_id(account_id_raw.as_deref()).map_err(app_error_to_response)?;
    let period_start = parse_optional_date("period_start", period_start_raw.as_deref())
        .map_err(app_error_to_response)?;
    let period_end = parse_optional_date("period_end", period_end_raw.as_deref())
        .map_err(app_error_to_response)?;

    let mut stream = req.into_body().into_data_stream();
    let mut bytes = Vec::new();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|err| {
            app_error_to_response(AppError::validation(
                "file",
                format!("Falha ao ler corpo do arquivo: {err}"),
                "Envie o arquivo novamente.",
            ))
        })?;
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(payload_too_large_response(max_bytes));
        }
        bytes.extend_from_slice(&chunk);
    }

    Ok(ParsedUpload {
        filename,
        mime,
        bytes,
        kind,
        account_id,
        period_start,
        period_end,
    })
}

fn parse_query_map(query: &str) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && !k.is_empty()
        {
            map.insert(k.to_string(), serde_json::Value::String(v.to_string()));
        }
    }
    serde_json::Value::Object(map)
}

/// Sanitizes a stored filename for safe inclusion inside `Content-Disposition: attachment; filename="..."`.
pub fn sanitize_disposition_filename(raw: &str, fallback_id: i64) -> String {
    let basename = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let mut sanitized = String::with_capacity(basename.len());
    for ch in basename.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ' ' | '(' | ')') {
            sanitized.push(ch);
        } else if !ch.is_control() {
            sanitized.push('_');
        }
    }
    let trimmed = sanitized.trim().trim_matches('.');
    if trimmed.is_empty() {
        format!("document-{fallback_id}")
    } else {
        trimmed.to_string()
    }
}

/// Handler for `POST /api/v1/documents`.
///
/// Accepts `multipart/form-data` (`file` + optional `kind`, `account_id`, `period_start`, `period_end`)
/// or raw binary upload with `X-PFIP-Filename`, enforces `max_document_size_bytes` (default 20 MB),
/// registers the document through `AppService::execute::<DocumentRegister>` as `Actor::dashboard()`,
/// and returns metadata plus recognized importer or ready-to-copy Portuguese AI prompt.
pub async fn upload_document_handler(State(state): State<HttpState>, req: Request) -> Response {
    let max_bytes = state.config.max_document_size_bytes;
    let is_multipart = req
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            ct.trim()
                .to_ascii_lowercase()
                .starts_with("multipart/form-data")
        });

    let parsed = if is_multipart {
        match parse_multipart_upload(req, &state, max_bytes).await {
            Ok(p) => p,
            Err(resp) => return resp,
        }
    } else {
        match parse_raw_binary_upload(req, max_bytes).await {
            Ok(p) => p,
            Err(resp) => return resp,
        }
    };

    let content_base64 = base64::engine::general_purpose::STANDARD.encode(&parsed.bytes);
    let max_size_mb = if max_bytes > DEFAULT_MAX_DOCUMENT_SIZE_BYTES {
        Some(
            u64::try_from(max_bytes)
                .unwrap_or(u64::MAX)
                .div_ceil(1024 * 1024),
        )
    } else {
        None
    };

    let input = DocumentRegisterInput {
        path: None,
        content_base64: Some(content_base64),
        filename: Some(parsed.filename),
        mime: parsed.mime,
        kind: parsed.kind,
        account_id: parsed.account_id,
        period_start: parsed.period_start,
        period_end: parsed.period_end,
        max_size_mb,
        dry_run: false,
        idempotency_key: None,
    };

    match state
        .service
        .execute::<DocumentRegister>(Actor::dashboard(), TokenProfile::Full, input)
        .await
    {
        Ok(out) => {
            let ai_prompt = if out.recognized_importer.is_none() {
                Some(format!(
                    "Leia o documento {} e crie o lote de importação.",
                    out.document.id
                ))
            } else {
                None
            };
            (
                StatusCode::OK,
                Json(DocumentUploadResponse {
                    document: out.document,
                    already_existed: out.already_existed,
                    existing_batch_ids: out.existing_batch_ids,
                    recognized_importer: out.recognized_importer,
                    ai_prompt,
                    audit_id: out.audit_id,
                }),
            )
                .into_response()
        }
        Err(err) => app_error_to_response(err),
    }
}

/// Handler for `GET /api/v1/documents/{id}/content`.
///
/// Streams the original stored bytes of document `{id}` with `Content-Disposition: attachment`,
/// `X-Content-Type-Options: nosniff`, and `Cache-Control: no-store`.
pub async fn download_document_content_handler(
    State(state): State<HttpState>,
    Path(raw_id): Path<String>,
) -> Response {
    let Ok(id) = raw_id.trim().parse::<i64>() else {
        return app_error_to_response(AppError::validation(
            "id",
            format!("Identificador de documento inválido: '{raw_id}'."),
            "Informe um identificador numérico inteiro válido.",
        ));
    };

    match state
        .service
        .store()
        .with_read(move |tx| tx.get_document_with_content(id))
        .await
    {
        Ok(Some(doc)) => {
            let content_type = HeaderValue::from_str(&doc.record.mime)
                .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
            let safe_name = sanitize_disposition_filename(&doc.record.filename, id);
            let disposition =
                HeaderValue::from_str(&format!("attachment; filename=\"{safe_name}\""))
                    .unwrap_or_else(|_| {
                        HeaderValue::from_static("attachment; filename=\"document\"")
                    });

            (
                StatusCode::OK,
                [
                    (CONTENT_TYPE, content_type),
                    (CONTENT_DISPOSITION, disposition),
                    (X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
                    (CACHE_CONTROL, HeaderValue::from_static("no-store")),
                ],
                doc.content,
            )
                .into_response()
        }
        Ok(None) => app_error_to_response(AppError::not_found(
            format!("Documento {id} não encontrado."),
            Vec::new(),
        )),
        Err(err) => app_error_to_response(err),
    }
}
