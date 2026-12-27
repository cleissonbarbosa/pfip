//! Coinbase errors. Messages are in Portuguese and never contain the private
//! key, the key name, an account id or a response body.

/// Why a Coinbase operation failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoinbaseError {
    #[error("O nome da chave da Coinbase está vazio.")]
    EmptyKeyName,

    #[error(
        "Chave não aceita: só chaves ECDSA (ES256, curva P-256) em PEM são aceitas. Na Coinbase Developer Platform, crie uma chave de API com o algoritmo ECDSA e só a permissão View."
    )]
    UnsupportedKey,

    #[error(
        "A chave da Coinbase não é só de leitura (ver: {}, negociar: {}, transferir: {}). A plataforma só aceita chave com a permissão View, sem Trade e sem Transfer. Crie uma chave nova na Coinbase Developer Platform marcando só View e cadastre-a com `pfip connect coinbase`.",
        yes_no(*.can_view),
        yes_no(*.can_trade),
        yes_no(*.can_transfer)
    )]
    KeyNotReadOnly {
        can_view: bool,
        can_trade: bool,
        can_transfer: bool,
    },

    #[error(
        "A Coinbase recusou a chave (HTTP {status}). Confira o nome e a chave privada, e se a chave ainda existe."
    )]
    Unauthorized { status: u16 },

    #[error("A Coinbase limitou as chamadas (HTTP 429){}.", retry_hint(.retry_after_secs))]
    RateLimited { retry_after_secs: Option<u64> },

    #[error("A Coinbase respondeu HTTP {status} ao consultar {resource}.")]
    Http { status: u16, resource: &'static str },

    #[error("Falha de comunicação com a Coinbase ao consultar {resource}: {kind}.")]
    Transport {
        resource: &'static str,
        kind: &'static str,
    },

    #[error("Resposta inesperada da Coinbase ao consultar {resource}: {detail}.")]
    Malformed {
        resource: &'static str,
        detail: &'static str,
    },

    #[error("Identificador de conta da Coinbase inválido.")]
    InvalidAccountId,

    #[error("Endereço base da API da Coinbase inválido: use http(s)://host, sem caminho.")]
    InvalidBaseUrl,

    #[error("Falha ao preparar o cliente HTTP da Coinbase.")]
    HttpClient,
}

impl CoinbaseError {
    /// Transient failures that a later attempt may not hit: 429, 5xx, transport.
    pub fn is_retryable(&self) -> bool {
        match self {
            CoinbaseError::RateLimited { .. } | CoinbaseError::Transport { .. } => true,
            CoinbaseError::Http { status, .. } => *status >= 500,
            _ => false,
        }
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "sim" } else { "não" }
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
        let error = CoinbaseError::KeyNotReadOnly {
            can_view: true,
            can_trade: true,
            can_transfer: false,
        };
        let text = error.to_string();
        assert!(text.contains("negociar: sim"));
        assert!(text.contains("transferir: não"));
        assert!(text.contains("View"));

        assert_eq!(
            CoinbaseError::RateLimited {
                retry_after_secs: Some(30)
            }
            .to_string(),
            "A Coinbase limitou as chamadas (HTTP 429); tente de novo em 30 s."
        );
        assert_eq!(
            CoinbaseError::RateLimited {
                retry_after_secs: None
            }
            .to_string(),
            "A Coinbase limitou as chamadas (HTTP 429)."
        );
        assert!(CoinbaseError::UnsupportedKey.to_string().contains("ECDSA"));
    }

    #[test]
    fn retryable() {
        assert!(
            CoinbaseError::RateLimited {
                retry_after_secs: None
            }
            .is_retryable()
        );
        assert!(
            CoinbaseError::Http {
                status: 503,
                resource: "contas"
            }
            .is_retryable()
        );
        assert!(
            !CoinbaseError::Http {
                status: 400,
                resource: "contas"
            }
            .is_retryable()
        );
        assert!(!CoinbaseError::Unauthorized { status: 401 }.is_retryable());
        assert!(!CoinbaseError::UnsupportedKey.is_retryable());
    }
}
