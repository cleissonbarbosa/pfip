use pfip_domain::{DomainError, DomainErrorCode};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Exact 10 error codes defined by the PFIP MCP/HTTP tool contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppErrorCode {
    /// Entrada inválida. `field` aponta o campo com problema.
    ValidationFailed,
    /// O objeto referido não existe. `suggestions` pode trazer opções parecidas.
    NotFound,
    /// Já existe um registro igual.
    Duplicate,
    /// A operação deixaria uma posição negativa.
    InsufficientPosition,
    /// O dado mudou desde que foi lido ou o estado atual não permite a operação.
    Conflict,
    /// Escrita sensível chamada sem confirmação explícita (`confirm: true`) e motivo (`reason`).
    ConfirmationRequired,
    /// O cálculo pedido depende de dado ausente ou desatualizado e não pode ser concluído.
    StaleData,
    /// O limite de volume configurado foi ultrapassado.
    LimitExceeded,
    /// A projeção pede premissas que a política e a chamada não trazem.
    AssumptionsMissing,
    /// Não há conjunto de regras de imposto para o período pedido.
    RulesUnavailable,
    /// Combinação não suportada pelo domínio ou pelo perfil do token.
    NotSupported,
    /// Falha interna do servidor; inclui identificador para localização nos registros.
    Internal,
}

impl AppErrorCode {
    /// Canonical snake_case code string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ValidationFailed => "validation_failed",
            Self::NotFound => "not_found",
            Self::Duplicate => "duplicate",
            Self::InsufficientPosition => "insufficient_position",
            Self::Conflict => "conflict",
            Self::ConfirmationRequired => "confirmation_required",
            Self::StaleData => "stale_data",
            Self::LimitExceeded => "limit_exceeded",
            Self::AssumptionsMissing => "assumptions_missing",
            Self::RulesUnavailable => "rules_unavailable",
            Self::NotSupported => "not_supported",
            Self::Internal => "internal",
        }
    }
}

/// Structured application error returned by every capability and serialized to MCP/HTTP clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[error("{message}")]
pub struct AppError {
    /// Código estruturado do erro conforme o contrato das ferramentas.
    pub code: AppErrorCode,
    /// Mensagem legível em português descrevendo o problema.
    pub message: String,
    /// Nome do campo de entrada associado ao erro, quando aplicável.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Orientação em português sobre como corrigir ou prosseguir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Sugestões de identificadores ou nomes parecidos (ex.: em `not_found`).
    #[serde(default)]
    pub suggestions: Vec<String>,
}

impl AppError {
    pub fn validation(
        field: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: AppErrorCode::ValidationFailed,
            message: message.into(),
            field: Some(field.into()),
            hint: Some(hint.into()),
            suggestions: Vec::new(),
        }
    }

    pub fn not_found(message: impl Into<String>, suggestions: Vec<String>) -> Self {
        Self {
            code: AppErrorCode::NotFound,
            message: message.into(),
            field: None,
            hint: None,
            suggestions,
        }
    }

    pub fn duplicate(
        field: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: AppErrorCode::Duplicate,
            message: message.into(),
            field: Some(field.into()),
            hint: Some(hint.into()),
            suggestions: Vec::new(),
        }
    }

    pub fn insufficient_position(message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code: AppErrorCode::InsufficientPosition,
            message: message.into(),
            field: Some("quantity".to_string()),
            hint: Some(hint.into()),
            suggestions: Vec::new(),
        }
    }

    pub fn conflict(message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code: AppErrorCode::Conflict,
            message: message.into(),
            field: None,
            hint: Some(hint.into()),
            suggestions: Vec::new(),
        }
    }

    pub fn confirmation_required(
        field: Option<impl Into<String>>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: AppErrorCode::ConfirmationRequired,
            message: message.into(),
            field: field.map(Into::into),
            hint: Some(hint.into()),
            suggestions: Vec::new(),
        }
    }

    pub fn stale_data(message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code: AppErrorCode::StaleData,
            message: message.into(),
            field: None,
            hint: Some(hint.into()),
            suggestions: Vec::new(),
        }
    }

    pub fn limit_exceeded(
        field: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: AppErrorCode::LimitExceeded,
            message: message.into(),
            field: Some(field.into()),
            hint: Some(hint.into()),
            suggestions: Vec::new(),
        }
    }

    /// A projection needs assumptions the policy and the call do not give. `suggestions` lists
    /// what is missing (class codes or field names).
    pub fn assumptions_missing(
        field: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
        missing: Vec<String>,
    ) -> Self {
        Self {
            code: AppErrorCode::AssumptionsMissing,
            message: message.into(),
            field: Some(field.into()),
            hint: Some(hint.into()),
            suggestions: missing,
        }
    }

    /// The period has no tax rule set. The message already says when the assessment starts,
    /// so the hint only says what to do about earlier periods.
    pub fn rules_unavailable(message: impl Into<String>) -> Self {
        Self {
            code: AppErrorCode::RulesUnavailable,
            message: message.into(),
            field: Some("period".to_string()),
            hint: Some(
                "Para períodos anteriores, informe só o saldo de prejuízo com `tax_carryforward_set`."
                    .to_string(),
            ),
            suggestions: Vec::new(),
        }
    }

    pub fn not_supported(
        field: Option<impl Into<String>>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: AppErrorCode::NotSupported,
            message: message.into(),
            field: field.map(Into::into),
            hint: Some(hint.into()),
            suggestions: Vec::new(),
        }
    }

    pub fn internal(error_id: impl AsRef<str>, message: impl Into<String>) -> Self {
        Self {
            code: AppErrorCode::Internal,
            message: format!("{} (ref: {})", message.into(), error_id.as_ref()),
            field: None,
            hint: Some(
                "Consulte o registro de execução do serviço usando o identificador de referência."
                    .to_string(),
            ),
            suggestions: Vec::new(),
        }
    }
}

impl From<pfip_tax::TaxError> for AppError {
    fn from(err: pfip_tax::TaxError) -> Self {
        match err {
            pfip_tax::TaxError::RulesUnavailable { .. } => Self::rules_unavailable(err.to_string()),
            pfip_tax::TaxError::Domain(domain) => domain.into(),
        }
    }
}

impl From<DomainError> for AppError {
    fn from(err: DomainError) -> Self {
        let code = match err.code {
            DomainErrorCode::ValidationFailed => AppErrorCode::ValidationFailed,
            DomainErrorCode::NotFound => AppErrorCode::NotFound,
            DomainErrorCode::Duplicate => AppErrorCode::Duplicate,
            DomainErrorCode::InsufficientPosition => AppErrorCode::InsufficientPosition,
            DomainErrorCode::Conflict => AppErrorCode::Conflict,
            DomainErrorCode::StaleData => AppErrorCode::StaleData,
            DomainErrorCode::NotSupported => AppErrorCode::NotSupported,
        };
        Self {
            code,
            message: err.message,
            field: err.field,
            hint: err.hint,
            suggestions: Vec::new(),
        }
    }
}
