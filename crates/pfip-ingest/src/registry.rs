use std::collections::BTreeMap;

use crate::error::IngestError;
use crate::importers::{
    B3MovementImporter, B3PositionImporter, B3TradesImporter, CoinbaseApiImporter,
    CoinbaseCsvImporter, PluggyApiImporter, first_non_empty_row_headers,
};
use crate::types::{Importer, IngestInput, ParsedImport};
use crate::xlsx::{is_xlsx_bytes, read_xlsx_sheets};

/// Central registry of deterministic importers available in PFIP.
pub struct ImporterRegistry {
    importers: Vec<Box<dyn Importer>>,
}

impl Default for ImporterRegistry {
    fn default() -> Self {
        Self::with_builtin()
    }
}

impl ImporterRegistry {
    /// Creates a registry populated with all 6 built-in importers:
    /// `b3_position`, `b3_trades`, `b3_movement`, `coinbase_csv`, `coinbase_api`, and
    /// `pluggy_api`.
    pub fn with_builtin() -> Self {
        Self {
            importers: vec![
                Box::new(B3PositionImporter),
                Box::new(B3TradesImporter),
                Box::new(B3MovementImporter),
                Box::new(CoinbaseCsvImporter),
                Box::new(CoinbaseApiImporter),
                Box::new(PluggyApiImporter),
            ],
        }
    }

    /// Lists the canonical names of all registered importers.
    pub fn list_names(&self) -> Vec<&'static str> {
        self.importers.iter().map(|imp| imp.name()).collect()
    }

    /// Returns the first importer that recognizes `input`, if any.
    pub fn recognize(&self, input: &IngestInput) -> Option<&dyn Importer> {
        self.importers
            .iter()
            .find(|imp| imp.recognize(input))
            .map(Box::as_ref)
    }

    /// Returns the name of the first importer that recognizes `input`, if any.
    pub fn recognize_name(&self, input: &IngestInput) -> Option<&'static str> {
        self.recognize(input).map(Importer::name)
    }

    /// Automatically recognizes `input` and parses it using the matching importer.
    ///
    /// If `input` is a valid `.xlsx` or `.csv` whose headers do not match any known importer,
    /// fails explicitly with `IngestError::UnrecognizedHeader` rather than misreading columns.
    pub fn parse(
        &self,
        input: &IngestInput,
        institution_to_account: &BTreeMap<String, i64>,
        default_account_id: Option<i64>,
    ) -> Result<ParsedImport, IngestError> {
        if let Some(importer) = self.recognize(input) {
            return importer.parse(input, institution_to_account, default_account_id);
        }

        let lower_name = input.filename.to_ascii_lowercase();
        let lower_mime = input.mime.to_ascii_lowercase();

        if lower_name.ends_with(".xlsx")
            || lower_mime.contains("spreadsheetml")
            || is_xlsx_bytes(&input.content)
        {
            let sheets = read_xlsx_sheets(&input.content)?;
            let found = sheets
                .first()
                .map(|s| first_non_empty_row_headers(&s.rows))
                .unwrap_or_default();
            return Err(IngestError::unrecognized_header(
                "xlsx",
                found,
                "Planilha B3 (Posição, Negociação ou Movimentação)",
            ));
        }

        if lower_name.ends_with(".csv") || lower_mime.contains("csv") {
            let text = std::str::from_utf8(&input.content).map_err(|_| {
                IngestError::CorruptFile("Arquivo CSV não está em UTF-8 válido.".to_string())
            })?;
            let found: Vec<String> = text
                .lines()
                .find(|l| !l.trim().is_empty())
                .map(|line| line.split(',').map(|s| s.trim().to_string()).collect())
                .unwrap_or_default();
            return Err(IngestError::unrecognized_header(
                "csv",
                found,
                "Histórico de transações CSV da Coinbase",
            ));
        }

        Err(IngestError::UnsupportedFormat(format!(
            "Nenhum importador determinístico reconheceu o arquivo '{}' ({}).",
            input.filename, input.mime
        )))
    }

    /// Parses `input` explicitly with the named importer, rejecting mismatched headers.
    pub fn parse_by_name(
        &self,
        importer_name: &str,
        input: &IngestInput,
        institution_to_account: &BTreeMap<String, i64>,
        default_account_id: Option<i64>,
    ) -> Result<ParsedImport, IngestError> {
        let importer = self
            .importers
            .iter()
            .find(|imp| imp.name() == importer_name)
            .ok_or_else(|| {
                IngestError::UnsupportedFormat(format!(
                    "Importador desconhecido: '{importer_name}'."
                ))
            })?;
        importer.parse(input, institution_to_account, default_account_id)
    }
}
