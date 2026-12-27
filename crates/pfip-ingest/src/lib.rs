#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

//! Deterministic file importers (B3 Área do Investidor, Coinbase CSV, the Coinbase API
//! document of the connection and the Open Finance document of the Meu Pluggy connection),
//! document text extraction, Portuguese accent normalization, and prompt-injection defense
//! wrappers.

pub mod adapter;
pub mod error;
pub mod importers;
pub mod registry;
pub mod text;
pub mod types;
pub mod xlsx;

pub use adapter::IngestImporterAdapter;
pub use error::IngestError;
pub use importers::{
    B3MovementImporter, B3PositionImporter, B3TradesImporter, COINBASE_API_FORMAT,
    CoinbaseApiImporter, CoinbaseCsvImporter, PluggyApiImporter,
};
pub use registry::ImporterRegistry;
pub use text::{extract_document_text, normalize_pt_text, wrap_untrusted_document_text};
pub use types::{
    Importer, IngestInput, ParsedDeclaredPosition, ParsedEntry, ParsedImport, ParsedNewAsset,
    SkippedLine, UnparsedLine,
};
pub use xlsx::{
    XlsxSheet, build_synthetic_xlsx, build_synthetic_xlsx_with_numbers, cell_to_date,
    cell_to_decimal, cell_to_string, excel_serial_to_date, extract_xlsx_text, is_xlsx_bytes,
    parse_br_decimal, parse_br_or_iso_date, parse_us_decimal, read_xlsx_sheets,
};
