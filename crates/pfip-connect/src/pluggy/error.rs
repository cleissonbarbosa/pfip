//! Meu Pluggy errors. Messages are in Portuguese and never contain the client id, the
//! client secret, the API key, an item or investment id, a URL, a response body or the
//! provider's `message`/`providerMessage` (`fase-9-open-finance.md`, section 2.10).

/// Why a Pluggy operation failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PluggyError {
    #[error("O identificador ou o segredo do cliente da Pluggy está vazio.")]
    EmptyCredentials,

    /// `POST /auth` refused the pair (`CLIENT_KEYS_UNAUTHORIZED`, `CLIENT_DISABLED` or
    /// another 401/403 of the authentication).
    #[error(
        "A Pluggy recusou o identificador e o segredo do cliente (HTTP {status}). A credencial pode estar errada, ter sido trocada ou a aplicação pode estar desativada."
    )]
    CredentialsRefused { status: u16 },

    /// `POST /auth` answered `CLIENT_SECRET_EXPIRED`: the client secret is past its 180 days.
    #[error("O segredo do cliente da Pluggy venceu.")]
    SecretExpired,

    /// `CLIENT_IP_NOT_ALLOWED`: the application restricts its credential to a list of IPs.
    #[error(
        "A Pluggy recusou o endereço IP desta máquina: ele não está na lista de IPs permitidos da aplicação."
    )]
    IpNotAllowed,

    /// `GET /items/{id}` answered 404.
    #[error("A Pluggy não achou o item (HTTP 404).")]
    ItemNotFound,

    #[error("A Pluggy respondeu HTTP {status} ao consultar {resource}.")]
    Http { status: u16, resource: &'static str },

    /// 429 after the bounded retries.
    #[error("A Pluggy limitou as chamadas (HTTP 429){}.", retry_hint(.retry_after_secs))]
    RateLimited { retry_after_secs: Option<u64> },

    #[error("Resposta inesperada da Pluggy ao consultar {resource}: {detail}.")]
    Malformed {
        resource: &'static str,
        detail: &'static str,
    },

    #[error("Um número da resposta da Pluggy ao consultar {resource} não cabe em decimal exato.")]
    OutOfRange { resource: &'static str },

    #[error("Falha de comunicação com a Pluggy ao consultar {resource}: {kind}.")]
    Transport {
        resource: &'static str,
        kind: &'static str,
    },

    /// An item or investment id with characters other than letters, digits and hyphen. No
    /// request is sent.
    #[error("Identificador inválido para a Pluggy: use só letras, dígitos e hífen.")]
    InvalidId,

    #[error("Endereço base da API da Pluggy inválido: use http(s)://host, sem caminho.")]
    InvalidBaseUrl,

    #[error("Falha ao preparar o cliente HTTP da Pluggy.")]
    HttpClient,
}

impl PluggyError {
    /// Transient failures that a later attempt may not hit: 429, 5xx, transport.
    pub fn is_retryable(&self) -> bool {
        match self {
            PluggyError::RateLimited { .. } | PluggyError::Transport { .. } => true,
            PluggyError::Http { status, .. } => *status >= 500,
            _ => false,
        }
    }
}

fn retry_hint(retry_after_secs: &Option<u64>) -> String {
    match retry_after_secs {
        Some(secs) => format!("; tente de novo em {secs} s"),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        assert_eq!(
            PluggyError::RateLimited {
                retry_after_secs: Some(30)
            }
            .to_string(),
            "A Pluggy limitou as chamadas (HTTP 429); tente de novo em 30 s."
        );
        assert_eq!(
            PluggyError::RateLimited {
                retry_after_secs: None
            }
            .to_string(),
            "A Pluggy limitou as chamadas (HTTP 429)."
        );
        assert_eq!(
            PluggyError::Http {
                status: 400,
                resource: "os investimentos"
            }
            .to_string(),
            "A Pluggy respondeu HTTP 400 ao consultar os investimentos."
        );
        assert!(
            PluggyError::CredentialsRefused { status: 401 }
                .to_string()
                .contains("HTTP 401")
        );
    }

    #[test]
    fn retryable() {
        assert!(
            PluggyError::RateLimited {
                retry_after_secs: None
            }
            .is_retryable()
        );
        assert!(
            PluggyError::Transport {
                resource: "as contas",
                kind: "tempo esgotado"
            }
            .is_retryable()
        );
        assert!(
            PluggyError::Http {
                status: 503,
                resource: "as contas"
            }
            .is_retryable()
        );
        assert!(
            !PluggyError::Http {
                status: 499,
                resource: "as contas"
            }
            .is_retryable()
        );
        for error in [
            PluggyError::EmptyCredentials,
            PluggyError::CredentialsRefused { status: 401 },
            PluggyError::SecretExpired,
            PluggyError::IpNotAllowed,
            PluggyError::ItemNotFound,
            PluggyError::Malformed {
                resource: "as contas",
                detail: "JSON inválido",
            },
            PluggyError::OutOfRange {
                resource: "as contas",
            },
            PluggyError::InvalidId,
            PluggyError::InvalidBaseUrl,
            PluggyError::HttpClient,
        ] {
            assert!(!error.is_retryable(), "{error:?}");
        }
    }
}
