//! Embedded static dashboard assets (`web/priv/static`) and SPA fallback handler.

use axum::Json;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use crate::api::{HttpErrorBody, HttpErrorEnvelope};
use crate::auth::apply_html_security_headers;

/// Static assets compiled by the Gleam/Lustre frontend into `web/priv/static`.
#[derive(RustEmbed)]
#[folder = "../../web/priv/static"]
pub struct DashboardAssets;

const FALLBACK_INDEX_HTML: &str = r#"<!doctype html>
<html lang="pt-BR">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>PFIP — Plataforma Pessoal de Inteligência Financeira</title>
  <link rel="stylesheet" href="/pfip.css" />
</head>
<body>
  <div id="app">
    <main>
      <h1>PFIP</h1>
      <p>Dashboard aguardando compilação dos arquivos estáticos em <code>web/</code>.</p>
    </main>
  </div>
</body>
</html>
"#;

/// Serves `index.html` from embedded assets (or a safe Portuguese fallback if not yet built),
/// always attaching the restrictive Content-Security-Policy header.
pub fn serve_spa_index() -> Response {
    let body = match DashboardAssets::get("index.html") {
        Some(file) => file.data.into_owned(),
        None => FALLBACK_INDEX_HTML.as_bytes().to_vec(),
    };

    let mut response = (
        StatusCode::OK,
        [(
            CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        )],
        body,
    )
        .into_response();
    apply_html_security_headers(&mut response);
    response
}

fn looks_like_static_file(path: &str) -> bool {
    let Some(last_segment) = path.rsplit('/').next() else {
        return false;
    };
    last_segment.contains('.')
}

/// Fallback handler serving embedded static files or the SPA `index.html` for client routes.
///
/// Unknown `/api/...` and `/mcp...` paths always return `404 Not Found` JSON rather than HTML.
pub async fn serve_asset_or_spa(uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');

    if raw_path == "api"
        || raw_path.starts_with("api/")
        || raw_path == "mcp"
        || raw_path.starts_with("mcp/")
    {
        return (
            StatusCode::NOT_FOUND,
            Json(HttpErrorEnvelope {
                error: HttpErrorBody {
                    code: "not_found".to_string(),
                    message: format!("Rota '/{raw_path}' não encontrada."),
                    field: None,
                    hint: None,
                    suggestions: Vec::new(),
                },
                quality: None,
            }),
        )
            .into_response();
    }

    if raw_path.contains("..") {
        return (
            StatusCode::NOT_FOUND,
            Json(HttpErrorEnvelope {
                error: HttpErrorBody {
                    code: "not_found".to_string(),
                    message: "Caminho inválido.".to_string(),
                    field: None,
                    hint: None,
                    suggestions: Vec::new(),
                },
                quality: None,
            }),
        )
            .into_response();
    }

    if raw_path.is_empty() {
        return serve_spa_index();
    }

    // Try exact path first, then allow `/static/<file>` prefix used by some builds.
    let candidate = if DashboardAssets::get(raw_path).is_some() {
        Some(raw_path)
    } else if let Some(stripped) = raw_path.strip_prefix("static/")
        && DashboardAssets::get(stripped).is_some()
    {
        Some(stripped)
    } else {
        None
    };

    if let Some(asset_path) = candidate
        && let Some(file) = DashboardAssets::get(asset_path)
    {
        let mime = mime_guess::from_path(asset_path).first_or_octet_stream();
        let is_html = mime.type_() == "text" && mime.subtype() == "html";
        let content_type = if is_html {
            HeaderValue::from_static("text/html; charset=utf-8")
        } else {
            HeaderValue::from_str(mime.as_ref())
                .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"))
        };

        let mut response = (
            StatusCode::OK,
            [(CONTENT_TYPE, content_type)],
            file.data.into_owned(),
        )
            .into_response();
        if is_html {
            apply_html_security_headers(&mut response);
        }
        return response;
    }

    if looks_like_static_file(raw_path) {
        return (StatusCode::NOT_FOUND, "Arquivo estático não encontrado.").into_response();
    }

    serve_spa_index()
}
