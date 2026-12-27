//! PFIP Model Context Protocol (MCP) server, Streamable HTTP transport, security middleware,
//! resources/templates/prompts, and `stdio <-> HTTP` bridge for `pfip mcp`.

pub mod bridge;
pub mod http;
pub mod prompts;
pub mod resources;
pub mod server;

pub use bridge::{
    BridgeConfig, BridgeError, run_bridge_io, run_bridge_io_with_client, run_stdio_bridge,
};
pub use http::{
    AuthenticatedClient, DEFAULT_MCP_PORT, HealthResponse, McpHttpConfig, build_router,
    build_router_with_shutdown, serve_http, serve_listener, serve_listener_with_shutdown,
};
pub use prompts::{
    PROMPT_IMPORT_STATEMENT, PROMPT_MONTHLY_CLOSE, PROMPT_ONBOARDING, PROMPT_PLAN_CONTRIBUTION,
    PROMPT_POLICY_REVIEW, PROMPT_RISK_REVIEW, PROMPT_TAX_MONTH, PROMPT_TAX_YEAR, get_phase0_prompt,
    get_prompt, list_phase0_prompts, list_prompts,
};
pub use resources::{
    GLOSSARY_MARKDOWN, URI_GLOSSARY, URI_GUIDE, URI_POLICY_CURRENT, URI_SCHEMA,
    URI_TEMPLATE_DOCUMENT_TEXT, URI_TEMPLATE_REPORT, format_untrusted_document_text,
    glossary_markdown, guide_markdown, list_phase0_resources, list_resource_templates,
    list_resources, parse_document_text_uri, parse_report_uri, read_phase0_resource, read_resource,
};
pub use server::{PFIP_SERVER_NAME, PfipMcpServer, mcp_tool_from_meta, mcp_tool_list_for_registry};
