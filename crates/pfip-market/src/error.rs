use thiserror::Error;

use crate::types::MarketSource;

/// Errors produced while querying, parsing, or enforcing budgets on market data sources.
#[derive(Debug, Error)]
pub enum MarketError {
    /// HTTP transport failure or unexpected non-success HTTP status code.
    #[error("Erro HTTP na fonte '{source_name}': {message}")]
    Http {
        source_name: String,
        status: Option<u16>,
        message: String,
    },

    /// Malformed payload, unexpected schema, or invalid decimal/date value.
    #[error("Erro ao interpretar resposta da fonte '{source_name}': {message}")]
    Parse {
        source_name: String,
        message: String,
    },

    /// Monthly call budget for a source has been reached or exceeded.
    #[error(
        "Orçamento mensal da fonte '{source_name}' esgotado ({used}/{limit} chamadas em {month})."
    )]
    BudgetExceeded {
        source_name: String,
        month: String,
        used: u32,
        limit: u32,
    },

    /// Required API key for an authenticated market source is missing.
    #[error(
        "Chave de API ausente para a fonte '{source_name}'. Configure o segredo '{secret_name}'."
    )]
    MissingApiKey {
        source_name: String,
        secret_name: String,
    },

    /// Requested symbol, series, or archive was not found at the upstream source.
    #[error("Recurso não encontrado na fonte '{source_name}': {resource}")]
    NotFound {
        source_name: String,
        resource: String,
    },

    /// Upstream rate limit reached (HTTP 429 or API quota error).
    #[error("Limite de taxa atingido na fonte '{source_name}'{retry_after_hint}.")]
    RateLimited {
        source_name: String,
        retry_after_secs: Option<u64>,
        retry_after_hint: String,
    },
}

impl MarketError {
    /// Creates an [`MarketError::Http`] error for `source`.
    pub fn http(source: MarketSource, status: Option<u16>, message: impl Into<String>) -> Self {
        Self::Http {
            source_name: source.as_str().to_string(),
            status,
            message: message.into(),
        }
    }

    /// Creates a [`MarketError::Parse`] error for `source`.
    pub fn parse(source: MarketSource, message: impl Into<String>) -> Self {
        Self::Parse {
            source_name: source.as_str().to_string(),
            message: message.into(),
        }
    }

    /// Creates a [`MarketError::Parse`] error not tied to a specific upstream source.
    pub fn parse_generic(source_name: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Parse {
            source_name: source_name.into(),
            message: message.into(),
        }
    }

    /// Creates a [`MarketError::BudgetExceeded`] error.
    pub fn budget_exceeded(
        source: MarketSource,
        month: impl Into<String>,
        used: u32,
        limit: u32,
    ) -> Self {
        Self::BudgetExceeded {
            source_name: source.as_str().to_string(),
            month: month.into(),
            used,
            limit,
        }
    }

    /// Creates a [`MarketError::MissingApiKey`] error.
    pub fn missing_api_key(source: MarketSource, secret_name: impl Into<String>) -> Self {
        Self::MissingApiKey {
            source_name: source.as_str().to_string(),
            secret_name: secret_name.into(),
        }
    }

    /// Creates a [`MarketError::NotFound`] error.
    pub fn not_found(source: MarketSource, resource: impl Into<String>) -> Self {
        Self::NotFound {
            source_name: source.as_str().to_string(),
            resource: resource.into(),
        }
    }

    /// Creates a [`MarketError::RateLimited`] error.
    pub fn rate_limited(source: MarketSource, retry_after_secs: Option<u64>) -> Self {
        let retry_after_hint = match retry_after_secs {
            Some(secs) => format!(" (tente novamente em {secs}s)"),
            None => String::new(),
        };
        Self::RateLimited {
            source_name: source.as_str().to_string(),
            retry_after_secs,
            retry_after_hint,
        }
    }

    /// Returns the source identifier associated with this error.
    pub fn source_name(&self) -> &str {
        match self {
            Self::Http { source_name, .. }
            | Self::Parse { source_name, .. }
            | Self::BudgetExceeded { source_name, .. }
            | Self::MissingApiKey { source_name, .. }
            | Self::NotFound { source_name, .. }
            | Self::RateLimited { source_name, .. } => source_name,
        }
    }

    /// Returns `true` when the failure may be transient (5xx, transport failure, or 429).
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::RateLimited { .. } => true,
            Self::Http { status: None, .. } => true,
            Self::Http {
                status: Some(code), ..
            } => *code >= 500,
            _ => false,
        }
    }
}

impl From<MarketError> for pfip_app::AppError {
    fn from(err: MarketError) -> Self {
        let message = err.to_string();
        match err {
            MarketError::BudgetExceeded { .. } | MarketError::RateLimited { .. } => {
                pfip_app::AppError::limit_exceeded(
                    "market_source",
                    message,
                    "Aguarde a renovação do orçamento/limite ou registre a cotação manualmente via price_record.",
                )
            }
            MarketError::NotFound { .. } => pfip_app::AppError::not_found(message, Vec::new()),
            MarketError::MissingApiKey { secret_name, .. } => pfip_app::AppError::validation(
                secret_name,
                message,
                "Configure a chave com `pfip secret set <nome>` e tente novamente.",
            ),
            MarketError::Http { .. } | MarketError::Parse { .. } => {
                pfip_app::AppError::internal("market", message)
            }
        }
    }
}
