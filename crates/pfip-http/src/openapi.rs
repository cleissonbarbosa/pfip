//! OpenAPI 3.1.0 specification generator (`GET /api/v1/openapi.json`) built from
//! `CapabilityRegistry` (`schemars` JSON Schemas) and `utoipa` HTTP endpoint metadata.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use pfip_app::{CapabilityRegistry, Toolset};
use serde_json::{Map, Value, json};
use utoipa::PartialSchema;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::openapi::{ComponentsBuilder, InfoBuilder, OpenApiBuilder, ServerBuilder};

use crate::HttpState;
use crate::api::{HealthResponse, HttpErrorBody, HttpErrorEnvelope};
use crate::auth::{
    CSRF_HEADER_NAME, DEFAULT_HTTP_PORT, LogoutResponse, SESSION_COOKIE_NAME, SessionResponse,
};
use crate::documents::{DocumentUploadResponse, FILENAME_HEADER_NAME};
use crate::events::DashboardEvent;

fn to_pascal_case(snake: &str) -> String {
    let mut out = String::with_capacity(snake.len());
    for part in snake.split('_') {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    out
}

fn toolset_tag(toolset: Toolset) -> &'static str {
    match toolset {
        Toolset::Core => "core",
        Toolset::Market => "market",
        Toolset::Import => "import",
        Toolset::Allocation => "allocation",
        Toolset::Routines => "routines",
        Toolset::Risk => "risk",
        Toolset::Tax => "tax",
        Toolset::Connections => "connections",
    }
}

/// Rewrites `schemars` JSON Schema (`#/$defs/...` or `#/definitions/...`) into
/// OpenAPI 3.1 `#/components/schemas/...` and collects nested definitions into `schemas`.
fn normalize_schemars_schema(raw: &Value, schemas: &mut BTreeMap<String, Value>) -> Value {
    let mut cloned = raw.clone();
    if let Some(obj) = cloned.as_object_mut() {
        obj.remove("$schema");
        if let Some(Value::Object(defs)) = obj.remove("$defs") {
            for (name, def_val) in defs {
                let normalized = normalize_schemars_schema(&def_val, schemas);
                schemas.entry(name).or_insert(normalized);
            }
        }
        if let Some(Value::Object(defs)) = obj.remove("definitions") {
            for (name, def_val) in defs {
                let normalized = normalize_schemars_schema(&def_val, schemas);
                schemas.entry(name).or_insert(normalized);
            }
        }
    }
    rewrite_refs(&mut cloned);
    cloned
}

fn rewrite_refs(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(ref_str)) = map.get_mut("$ref") {
                if let Some(rest) = ref_str.strip_prefix("#/$defs/") {
                    *ref_str = format!("#/components/schemas/{rest}");
                } else if let Some(rest) = ref_str.strip_prefix("#/definitions/") {
                    *ref_str = format!("#/components/schemas/{rest}");
                }
            }
            for child in map.values_mut() {
                rewrite_refs(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_refs(item);
            }
        }
        _ => {}
    }
}

fn utoipa_schema_value<T: PartialSchema>() -> Value {
    let mut val =
        serde_json::to_value(T::schema()).expect("utoipa schema serialization never fails");
    rewrite_refs(&mut val);
    val
}

fn error_responses_json() -> Map<String, Value> {
    let err_ref = |desc: &str| {
        json!({
            "description": desc,
            "content": {
                "application/json": {
                    "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                }
            }
        })
    };

    let mut map = Map::new();
    map.insert(
        "401".to_string(),
        err_ref("Sessão do dashboard ausente, inválida ou expirada."),
    );
    map.insert(
        "403".to_string(),
        err_ref("Requisição recusada (Host, Origin, cabeçalho CSRF ou capacidade não exposta por HTTP)."),
    );
    map.insert(
        "404".to_string(),
        err_ref("Recurso ou capacidade não encontrado."),
    );
    map.insert(
        "409".to_string(),
        err_ref("Registro duplicado ou conflito de estado."),
    );
    map.insert(
        "422".to_string(),
        err_ref("Erro de validação ou posição insuficiente."),
    );
    map.insert(
        "428".to_string(),
        err_ref(
            "Operação sensível exige confirmação explícita (`confirm: true`) e motivo (`reason`).",
        ),
    );
    map.insert("429".to_string(), err_ref("Limite configurado excedido."));
    map.insert("500".to_string(), err_ref("Erro interno do servidor."));
    map.insert("501".to_string(), err_ref("Operação não suportada."));
    map
}

/// Generates a deterministic OpenAPI 3.1.0 specification covering all HTTP-exposed
/// capabilities from `registry` (`meta.http == true`) plus the fixed HTTP endpoints
/// (`/healthz`, `/login`, `/logout`, `/api/v1/session`, `/api/v1/events`, `/api/v1/openapi.json`).
pub fn generate_openapi_spec(registry: &CapabilityRegistry) -> Value {
    let base_doc = OpenApiBuilder::new()
        .info(
            InfoBuilder::new()
                .title("PFIP HTTP API")
                .version(env!("CARGO_PKG_VERSION"))
                .description(Some(
                    "API HTTP local do dashboard PFIP. Cada capacidade exposta responde em `POST /api/v1/call/{capacidade}` com os mesmos esquemas das ferramentas MCP.",
                ))
                .build(),
        )
        .servers(Some(vec![
            ServerBuilder::new()
                .url(format!("http://127.0.0.1:{DEFAULT_HTTP_PORT}"))
                .description(Some("Servidor local PFIP (loopback)".to_string()))
                .build(),
        ]))
        .components(Some(
            ComponentsBuilder::new()
                .security_scheme(
                    "session_cookie",
                    SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(SESSION_COOKIE_NAME))),
                )
                .security_scheme(
                    "csrf_header",
                    SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new(CSRF_HEADER_NAME))),
                )
                .build(),
        ))
        .build();

    let mut root =
        serde_json::to_value(base_doc).expect("OpenApi document serialization never fails");

    let mut schemas: BTreeMap<String, Value> = BTreeMap::new();
    schemas.insert(
        "HealthResponse".to_string(),
        utoipa_schema_value::<HealthResponse>(),
    );
    schemas.insert(
        "HttpErrorBody".to_string(),
        utoipa_schema_value::<HttpErrorBody>(),
    );
    schemas.insert(
        "HttpErrorEnvelope".to_string(),
        utoipa_schema_value::<HttpErrorEnvelope>(),
    );
    schemas.insert(
        "SessionResponse".to_string(),
        utoipa_schema_value::<SessionResponse>(),
    );
    schemas.insert(
        "LogoutResponse".to_string(),
        utoipa_schema_value::<LogoutResponse>(),
    );
    schemas.insert(
        "DashboardEvent".to_string(),
        utoipa_schema_value::<DashboardEvent>(),
    );
    let upload_schema_raw = serde_json::to_value(schemars::schema_for!(DocumentUploadResponse))
        .expect("DocumentUploadResponse schema serialization never fails");
    let upload_schema = normalize_schemars_schema(&upload_schema_raw, &mut schemas);
    schemas.insert("DocumentUploadResponse".to_string(), upload_schema);

    let mut paths: BTreeMap<String, Value> = BTreeMap::new();

    // Fixed HTTP endpoints
    paths.insert(
        "/healthz".to_string(),
        json!({
            "get": {
                "operationId": "healthz",
                "summary": "Verificação de saúde do serviço",
                "description": "Retorna status do processo sem autenticação e sem dados financeiros.",
                "tags": ["system"],
                "responses": {
                    "200": {
                        "description": "Serviço operacional.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HealthResponse" }
                            }
                        }
                    }
                }
            }
        }),
    );

    paths.insert(
        "/login".to_string(),
        json!({
            "get": {
                "operationId": "login",
                "summary": "Autenticação do dashboard por código de uso único",
                "description": "Quando chamado com `?code=<hex>`, valida o código de uso único gerado por `pfip open`, cria uma sessão, define o cookie `pfip_session` (`HttpOnly; SameSite=Strict`) e redireciona (`303 See Other`) para `/`. Sem `code`, entrega a tela de login do dashboard.",
                "tags": ["auth"],
                "parameters": [
                    {
                        "name": "code",
                        "in": "query",
                        "required": false,
                        "description": "Código hexadecimal de uso único gerado por `pfip open` (válido por 1 minuto).",
                        "schema": { "type": "string" }
                    }
                ],
                "responses": {
                    "200": {
                        "description": "Página HTML da aplicação web (quando `code` não é informado).",
                        "content": {
                            "text/html": {
                                "schema": { "type": "string" }
                            }
                        }
                    },
                    "303": {
                        "description": "Sessão autenticada criada; redireciona para `/` com `Set-Cookie`."
                    },
                    "401": {
                        "description": "Código inválido, expirado ou já utilizado.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    }
                }
            }
        }),
    );

    paths.insert(
        "/logout".to_string(),
        json!({
            "post": {
                "operationId": "logout",
                "summary": "Encerrar sessão do dashboard",
                "description": "Revoga a sessão ativa do dashboard e remove o cookie `pfip_session`.",
                "tags": ["auth"],
                "security": [
                    { "session_cookie": [], "csrf_header": [] }
                ],
                "responses": {
                    "200": {
                        "description": "Sessão encerrada com sucesso.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/LogoutResponse" }
                            }
                        }
                    },
                    "401": {
                        "description": "Sessão ausente ou inválida.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    },
                    "403": {
                        "description": "Cabeçalho CSRF, Host ou Origin recusado.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    }
                }
            }
        }),
    );

    paths.insert(
        "/api/v1/session".to_string(),
        json!({
            "get": {
                "operationId": "session_get",
                "summary": "Dados da sessão atual do dashboard",
                "description": "Retorna informações da sessão autenticada e versões da plataforma, do FerrousDB e do esquema.",
                "tags": ["auth"],
                "security": [
                    { "session_cookie": [] }
                ],
                "responses": {
                    "200": {
                        "description": "Sessão válida.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/SessionResponse" }
                            }
                        }
                    },
                    "401": {
                        "description": "Sessão ausente, expirada ou revogada.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    }
                }
            }
        }),
    );

    paths.insert(
        "/api/v1/documents".to_string(),
        json!({
            "post": {
                "operationId": "document_upload",
                "summary": "Enviar e registrar documento de origem",
                "description": format!(
                    "Recebe um documento original via `multipart/form-data` (campo `file` + campos opcionais `kind`, `account_id`, `period_start`, `period_end`) ou corpo binário com o cabeçalho `{FILENAME_HEADER_NAME}`, aplica o limite de 20 MB, armazena no banco e retorna o importador determinístico reconhecido ou a instrução pronta para a IA."
                ),
                "tags": ["import"],
                "security": [
                    { "session_cookie": [], "csrf_header": [] }
                ],
                "requestBody": {
                    "required": true,
                    "content": {
                        "multipart/form-data": {
                            "schema": {
                                "type": "object",
                                "required": ["file"],
                                "properties": {
                                    "file": {
                                        "type": "string",
                                        "format": "binary",
                                        "description": "Arquivo original (limite padrão de 20 MB)."
                                    },
                                    "kind": {
                                        "$ref": "#/components/schemas/DocumentKind",
                                        "description": "Classificação opcional do documento."
                                    },
                                    "account_id": {
                                        "type": "integer",
                                        "format": "int64",
                                        "description": "Conta associada opcional."
                                    },
                                    "period_start": {
                                        "type": "string",
                                        "description": "Data inicial opcional do período (`AAAA-MM-DD`)."
                                    },
                                    "period_end": {
                                        "type": "string",
                                        "description": "Data final opcional do período (`AAAA-MM-DD`)."
                                    }
                                }
                            }
                        },
                        "application/octet-stream": {
                            "schema": {
                                "type": "string",
                                "format": "binary"
                            }
                        }
                    }
                },
                "responses": {
                    "200": {
                        "description": "Documento registrado (ou reutilizado por SHA-256) com metadados e indicação de importador ou pedido para a IA.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/DocumentUploadResponse" }
                            }
                        }
                    },
                    "401": {
                        "description": "Sessão do dashboard ausente, inválida ou expirada.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    },
                    "403": {
                        "description": "Cabeçalho CSRF, Host ou Origin recusado.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    },
                    "413": {
                        "description": "Arquivo acima do limite máximo configurado (padrão 20 MB).",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    },
                    "422": {
                        "description": "Erro de validação nos campos ou cabeçalhos enviados.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    },
                    "429": {
                        "description": "Limite de tamanho configurado no banco excedido.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    },
                    "500": {
                        "description": "Erro interno do servidor.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    }
                }
            }
        }),
    );

    paths.insert(
        "/api/v1/documents/{id}/content".to_string(),
        json!({
            "get": {
                "operationId": "document_content_get",
                "summary": "Baixar conteúdo original do documento",
                "description": "Retorna os bytes originais armazenados para o documento com `Content-Disposition: attachment`, `X-Content-Type-Options: nosniff` e `Cache-Control: no-store`.",
                "tags": ["import"],
                "security": [
                    { "session_cookie": [] }
                ],
                "parameters": [
                    {
                        "name": "id",
                        "in": "path",
                        "required": true,
                        "description": "Identificador numérico do documento registrado.",
                        "schema": { "type": "integer", "format": "int64" }
                    }
                ],
                "responses": {
                    "200": {
                        "description": "Conteúdo binário original do documento.",
                        "content": {
                            "application/octet-stream": {
                                "schema": { "type": "string", "format": "binary" }
                            }
                        }
                    },
                    "401": {
                        "description": "Sessão do dashboard ausente, inválida ou expirada.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    },
                    "404": {
                        "description": "Documento não encontrado.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    },
                    "422": {
                        "description": "Identificador de documento inválido.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    }
                }
            }
        }),
    );

    paths.insert(
        "/api/v1/events".to_string(),
        json!({
            "get": {
                "operationId": "events_stream",
                "summary": "Fluxo de eventos ao vivo (SSE)",
                "description": "Abre um fluxo Server-Sent Events (`event: changed`) alimentado pela captura de alterações (CDC) do FerrousDB, com sinal de vida a cada 30 segundos.",
                "tags": ["events"],
                "security": [
                    { "session_cookie": [] }
                ],
                "responses": {
                    "200": {
                        "description": "Fluxo SSE com payloads JSON de `DashboardEvent`.",
                        "content": {
                            "text/event-stream": {
                                "schema": { "$ref": "#/components/schemas/DashboardEvent" }
                            }
                        }
                    },
                    "401": {
                        "description": "Sessão ausente, expirada ou revogada.",
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/HttpErrorEnvelope" }
                            }
                        }
                    }
                }
            }
        }),
    );

    paths.insert(
        "/api/v1/openapi.json".to_string(),
        json!({
            "get": {
                "operationId": "openapi_spec",
                "summary": "Especificação OpenAPI 3.1.0 gerada do código",
                "description": "Retorna este documento OpenAPI gerado a partir do catálogo de capacidades do backend.",
                "tags": ["system"],
                "responses": {
                    "200": {
                        "description": "Documento OpenAPI 3.1.0 em JSON.",
                        "content": {
                            "application/json": {
                                "schema": { "type": "object" }
                            }
                        }
                    }
                }
            }
        }),
    );

    // Every HTTP-exposed capability from CapabilityRegistry
    for meta in registry.list().iter().filter(|m| m.http) {
        let pascal = to_pascal_case(meta.name);
        let input_schema_name = format!("{pascal}Input");
        let output_schema_name = format!("{pascal}Output");

        let input_schema = normalize_schemars_schema(&meta.input_schema, &mut schemas);
        let output_schema = normalize_schemars_schema(&meta.output_schema, &mut schemas);
        schemas.insert(input_schema_name.clone(), input_schema);
        schemas.insert(output_schema_name.clone(), output_schema);

        let mut responses = error_responses_json();
        responses.insert(
            "200".to_string(),
            json!({
                "description": format!("Resultado de `{}`.", meta.name),
                "content": {
                    "application/json": {
                        "schema": { "$ref": format!("#/components/schemas/{output_schema_name}") }
                    }
                }
            }),
        );

        paths.insert(
            format!("/api/v1/call/{}", meta.name),
            json!({
                "post": {
                    "operationId": meta.name,
                    "summary": meta.title,
                    "description": meta.description,
                    "tags": [toolset_tag(meta.toolset)],
                    "x-pfip-level": meta.level.as_str(),
                    "x-pfip-phase": meta.phase,
                    "security": [
                        { "session_cookie": [], "csrf_header": [] }
                    ],
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": format!("#/components/schemas/{input_schema_name}") }
                            }
                        }
                    },
                    "responses": Value::Object(responses),
                }
            }),
        );
    }

    if let Some(root_obj) = root.as_object_mut() {
        root_obj.insert("openapi".to_string(), Value::String("3.1.0".to_string()));
        root_obj.insert(
            "paths".to_string(),
            Value::Object(paths.into_iter().collect()),
        );
        let components = root_obj
            .entry("components".to_string())
            .or_insert_with(|| json!({}));
        if let Some(comp_obj) = components.as_object_mut() {
            comp_obj.insert(
                "schemas".to_string(),
                Value::Object(schemas.into_iter().collect()),
            );
        }
    }

    root
}

/// Handler for `GET /api/v1/openapi.json`.
pub async fn openapi_handler(State(state): State<HttpState>) -> Json<Value> {
    Json(generate_openapi_spec(state.service.registry()))
}
