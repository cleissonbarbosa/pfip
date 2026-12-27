//! Capability execution endpoint (`POST /api/v1/call/{capability}`),
//! unauthenticated health probe (`GET /healthz`), and structured HTTP error mapping.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use pfip_app::{Actor, AppError, AppErrorCode, TokenProfile};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::HttpState;

/// Response body returned by `GET /healthz` (unauthenticated, zero financial data).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HealthResponse {
    /// Estado de saúde do processo (`"ok"`).
    pub status: String,
    /// Versão da plataforma PFIP em execução.
    pub version: String,
}

/// Structured error body nested inside [`HttpErrorEnvelope`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HttpErrorBody {
    /// Código estruturado do erro em `snake_case`.
    pub code: String,
    /// Mensagem legível em português para exibição na tela.
    pub message: String,
    /// Campo de entrada associado ao erro, quando aplicável.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Orientação em português sobre como corrigir ou prosseguir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Sugestões de identificadores ou nomes parecidos (ex.: em `not_found`).
    #[serde(default)]
    pub suggestions: Vec<String>,
}

/// Top-level error envelope returned by the HTTP API (`docs/arquitetura/api-http.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct HttpErrorEnvelope {
    /// Detalhes estruturados do erro.
    pub error: HttpErrorBody,
    /// Bloco de aviso de qualidade incluído quando um código `stale_data` retorna `200 OK`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<Value>,
}

/// Maps a PFIP [`AppErrorCode`] to the exact HTTP status code specified in
/// `docs/arquitetura/api-http.md`.
pub fn app_error_status(code: AppErrorCode) -> StatusCode {
    match code {
        AppErrorCode::ValidationFailed => StatusCode::UNPROCESSABLE_ENTITY,
        AppErrorCode::NotFound => StatusCode::NOT_FOUND,
        AppErrorCode::Duplicate | AppErrorCode::Conflict => StatusCode::CONFLICT,
        AppErrorCode::InsufficientPosition => StatusCode::UNPROCESSABLE_ENTITY,
        AppErrorCode::ConfirmationRequired => StatusCode::PRECONDITION_REQUIRED,
        AppErrorCode::StaleData => StatusCode::OK,
        AppErrorCode::LimitExceeded => StatusCode::TOO_MANY_REQUESTS,
        AppErrorCode::AssumptionsMissing => StatusCode::UNPROCESSABLE_ENTITY,
        AppErrorCode::RulesUnavailable => StatusCode::UNPROCESSABLE_ENTITY,
        AppErrorCode::NotSupported => StatusCode::NOT_IMPLEMENTED,
        AppErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// Converts an [`AppError`] into the canonical HTTP status and JSON envelope.
pub fn app_error_to_response(err: AppError) -> Response {
    let status = app_error_status(err.code);
    let quality = if err.code == AppErrorCode::StaleData {
        Some(json!({
            "warnings": [err.message.clone()],
            "hint": err.hint.clone(),
        }))
    } else {
        None
    };

    let envelope = HttpErrorEnvelope {
        error: HttpErrorBody {
            code: err.code.as_str().to_string(),
            message: err.message,
            field: err.field,
            hint: err.hint,
            suggestions: err.suggestions,
        },
        quality,
    };

    (status, Json(envelope)).into_response()
}

/// Handler for `GET /healthz`: unauthenticated liveness check containing zero financial data.
pub async fn healthz_handler() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

/// Handler for `POST /api/v1/call/{capability}`.
///
/// Validates that the capability exists and declares `HTTP = true`, parses JSON input
/// (treating an empty request body as `{}`), invokes `AppService::call_json` as
/// `Actor::dashboard()`, and maps any [`AppError`] to its documented HTTP status code.
pub async fn call_capability_handler(
    State(state): State<HttpState>,
    Path(capability): Path<String>,
    body: Bytes,
) -> Response {
    let Some(meta) = state.service.registry().get(&capability) else {
        let suggestions: Vec<String> = state
            .service
            .registry()
            .list()
            .iter()
            .filter(|m| m.http && (m.name.contains(&capability) || capability.contains(m.name)))
            .map(|m| m.name.to_string())
            .take(5)
            .collect();
        return app_error_to_response(AppError::not_found(
            format!("Capacidade '{capability}' não encontrada."),
            suggestions,
        ));
    };

    if !meta.http {
        return (
            StatusCode::FORBIDDEN,
            Json(HttpErrorEnvelope {
                error: HttpErrorBody {
                    code: "forbidden".to_string(),
                    message: format!(
                        "A capacidade '{capability}' não está disponível pela API HTTP do dashboard."
                    ),
                    field: None,
                    hint: Some(
                        "Execute esta operação por um cliente MCP autorizado ou pela linha de comando."
                            .to_string(),
                    ),
                    suggestions: Vec::new(),
                },
                quality: None,
            }),
        )
            .into_response();
    }

    let input: Value = if body.iter().all(u8::is_ascii_whitespace) {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(Value::Null) => json!({}),
            Ok(val) => val,
            Err(err) => {
                return app_error_to_response(AppError::validation(
                    "body",
                    format!("Corpo JSON inválido para '{capability}': {err}"),
                    "Envie um objeto JSON válido com `Content-Type: application/json`.",
                ));
            }
        }
    };

    match state
        .service
        .call_json(&capability, Actor::dashboard(), TokenProfile::Full, input)
        .await
    {
        Ok(output) => (StatusCode::OK, Json(output)).into_response(),
        Err(err) => app_error_to_response(err),
    }
}
