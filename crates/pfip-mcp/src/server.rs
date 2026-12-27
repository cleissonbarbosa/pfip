//! `rmcp::ServerHandler` implementation dynamically driven by [`pfip_app::CapabilityRegistry`].

use std::sync::Arc;

use pfip_app::{AppService, CapabilityMeta, CapabilityRegistry};
use rmcp::ErrorData as McpError;
use rmcp::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, GetPromptRequestParams,
    GetPromptResponse, Implementation, JsonObject, ListPromptsResult, ListResourceTemplatesResult,
    ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
    ReadResourceResponse, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use serde_json::Value;

use crate::http::AuthenticatedClient;
use crate::prompts::{get_prompt, list_prompts};
use crate::resources::{list_resource_templates, list_resources, read_resource};

/// Canonical MCP server name declared in `docs/ia/servidor-mcp.md`.
pub const PFIP_SERVER_NAME: &str = "pfip";

const SERVER_INSTRUCTIONS: &str = "Comece toda conversa chamando `overview_get` e relate pendências ou dados desatualizados antes de responder. Nunca calcule números por conta própria: cite apenas valores devolvidos pelas ferramentas. Consulte `pfip://guide` para o guia completo de operação.";

/// PFIP MCP server handler exposing every registered capability, Phase 0 resource, and prompt.
#[derive(Clone)]
pub struct PfipMcpServer {
    service: Arc<AppService>,
    default_identity: Option<AuthenticatedClient>,
}

impl PfipMcpServer {
    /// Creates a new MCP server handler backed by [`AppService`].
    ///
    /// When served over HTTP, caller identity is extracted from the authenticated HTTP request
    /// extensions injected by the Bearer token middleware.
    pub fn new(service: Arc<AppService>) -> Self {
        Self {
            service,
            default_identity: None,
        }
    }

    /// Creates a server handler with a fallback caller identity (used in direct in-process tests).
    pub fn with_default_identity(service: Arc<AppService>, identity: AuthenticatedClient) -> Self {
        Self {
            service,
            default_identity: Some(identity),
        }
    }

    /// Returns the underlying [`AppService`].
    pub fn service(&self) -> &Arc<AppService> {
        &self.service
    }

    /// Returns the fallback caller identity, if configured.
    pub fn default_identity(&self) -> Option<&AuthenticatedClient> {
        self.default_identity.as_ref()
    }

    fn resolve_identity(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> Result<AuthenticatedClient, McpError> {
        if let Some(parts) = context.extensions.get::<http::request::Parts>()
            && let Some(identity) = parts.extensions.get::<AuthenticatedClient>()
        {
            return Ok(identity.clone());
        }
        if let Some(identity) = &self.default_identity {
            return Ok(identity.clone());
        }
        Err(McpError::internal_error(
            "Identidade do cliente autenticado ausente no contexto da requisição MCP.",
            None,
        ))
    }
}

fn schema_value_to_object(schema: &Value) -> Arc<JsonObject> {
    let mut obj = match schema {
        Value::Object(map) => map.clone(),
        _ => JsonObject::new(),
    };
    obj.entry("type".to_string())
        .or_insert_with(|| Value::String("object".to_string()));
    Arc::new(obj)
}

/// Converts a single [`CapabilityMeta`] into its MCP [`Tool`] definition, preserving schemas and
/// protocol annotations (`title`, `readOnlyHint`, `destructiveHint`, `idempotentHint`, `openWorldHint`).
pub fn mcp_tool_from_meta(meta: &CapabilityMeta) -> Tool {
    let input_schema = schema_value_to_object(&meta.input_schema);
    let output_schema = schema_value_to_object(&meta.output_schema);
    let annotations = ToolAnnotations::with_title(meta.annotations.title)
        .read_only(meta.annotations.read_only_hint)
        .destructive(meta.annotations.destructive_hint)
        .idempotent(meta.annotations.idempotent_hint)
        .open_world(meta.open_world_hint);

    Tool::new(meta.name, meta.description, input_schema)
        .with_title(meta.title)
        .with_raw_output_schema(output_schema)
        .with_annotations(annotations)
}

/// Dynamically builds the complete MCP tool list from a [`CapabilityRegistry`] (Principle 1).
pub fn mcp_tool_list_for_registry(registry: &CapabilityRegistry) -> Vec<Tool> {
    registry.list().iter().map(mcp_tool_from_meta).collect()
}

impl ServerHandler for PfipMcpServer {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .enable_prompts()
            .build();
        let implementation = Implementation::new(PFIP_SERVER_NAME, env!("CARGO_PKG_VERSION"))
            .with_title("PFIP — Plataforma Pessoal de Inteligência Financeira")
            .with_description(
                "Consolidação patrimonial pessoal e apoio determinístico à decisão via MCP.",
            );
        ServerConfig::new(capabilities)
            .with_server_info(implementation)
            .with_instructions(SERVER_INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(mcp_tool_list_for_registry(
            self.service.registry(),
        )))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.service.registry().get(name).map(mcp_tool_from_meta)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let identity = self.resolve_identity(&context)?;
        let raw_input = Value::Object(request.arguments.unwrap_or_default());

        match self
            .service
            .call_json(
                request.name.as_ref(),
                identity.actor,
                identity.profile,
                raw_input,
            )
            .await
        {
            Ok(output) => Ok(CallToolResult::structured(output).into()),
            Err(app_err) => {
                let err_json = serde_json::to_value(&app_err).map_err(|ser_err| {
                    McpError::internal_error(
                        format!("Falha ao serializar erro da ferramenta: {ser_err}"),
                        None,
                    )
                })?;
                Ok(CallToolResult::structured_error(err_json).into())
            }
        }
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(ListResourcesResult::with_all_items(list_resources()))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpError> {
        Ok(ListResourceTemplatesResult::with_all_items(
            list_resource_templates(),
        ))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let identity = self.resolve_identity(&context)?;
        let result = read_resource(
            &self.service,
            identity.actor,
            identity.profile,
            &request.uri,
        )
        .await?;
        Ok(result.into())
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        Ok(ListPromptsResult::with_all_items(list_prompts()))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        Ok(get_prompt(&request)?.into())
    }
}
