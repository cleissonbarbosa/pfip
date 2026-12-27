use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Structured domain error codes matching the PFIP contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DomainErrorCode {
    ValidationFailed,
    NotFound,
    Duplicate,
    InsufficientPosition,
    Conflict,
    StaleData,
    NotSupported,
}

/// Domain error with a structured code, user-facing Portuguese message,
/// optional offending field name, and optional corrective hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[error("{message}")]
pub struct DomainError {
    pub code: DomainErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl DomainError {
    pub fn new(code: DomainErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            field: None,
            hint: None,
        }
    }

    pub fn validation(
        field: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: DomainErrorCode::ValidationFailed,
            message: message.into(),
            field: Some(field.into()),
            hint: Some(hint.into()),
        }
    }

    pub fn insufficient_position(message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code: DomainErrorCode::InsufficientPosition,
            message: message.into(),
            field: Some("quantity".to_string()),
            hint: Some(hint.into()),
        }
    }

    pub fn not_supported(
        field: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: DomainErrorCode::NotSupported,
            message: message.into(),
            field: Some(field.into()),
            hint: Some(hint.into()),
        }
    }

    pub fn duplicate(
        field: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: DomainErrorCode::Duplicate,
            message: message.into(),
            field: Some(field.into()),
            hint: Some(hint.into()),
        }
    }

    pub fn conflict(message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code: DomainErrorCode::Conflict,
            message: message.into(),
            field: None,
            hint: Some(hint.into()),
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            code: DomainErrorCode::NotFound,
            message: message.into(),
            field: None,
            hint: None,
        }
    }

    pub fn stale_data(message: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            code: DomainErrorCode::StaleData,
            message: message.into(),
            field: None,
            hint: Some(hint.into()),
        }
    }

    pub fn currency_mismatch(left: &str, right: &str) -> Self {
        Self::validation(
            "currency",
            format!("Não é possível operar valores em moedas diferentes: {left} e {right}."),
            "Converta os valores para a mesma moeda antes de somar ou subtrair.",
        )
    }
}
