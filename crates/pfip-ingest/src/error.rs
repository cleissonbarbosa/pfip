use thiserror::Error;

/// Errors returned while recognizing, reading, or parsing import documents.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IngestError {
    #[error("Formato de arquivo não suportado: {0}")]
    UnsupportedFormat(String),

    #[error(
        "Cabeçalho não reconhecido para o importador '{importer}'. Esperado: {expected}. Encontrado: {found_display}."
    )]
    UnrecognizedHeader {
        importer: String,
        found: Vec<String>,
        found_display: String,
        expected: String,
    },

    #[error("Arquivo corrompido ou ilegível: {0}")]
    CorruptFile(String),

    #[error("Falha ao interpretar o documento: {0}")]
    ParseFailed(String),

    #[error("Instituição não mapeada para nenhuma conta: '{0}'.")]
    UnknownInstitution(String),

    #[error("Conta obrigatória não informada: {0}")]
    MissingAccount(String),
}

impl IngestError {
    /// Builds an `UnrecognizedHeader` error with a formatted list of discovered header columns.
    pub fn unrecognized_header(
        importer: impl Into<String>,
        found: Vec<String>,
        expected: impl Into<String>,
    ) -> Self {
        let found_display = if found.is_empty() {
            "(nenhum cabeçalho encontrado)".to_string()
        } else {
            found.join(", ")
        };
        Self::UnrecognizedHeader {
            importer: importer.into(),
            found,
            found_display,
            expected: expected.into(),
        }
    }
}
