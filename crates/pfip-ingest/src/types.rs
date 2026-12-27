use std::collections::BTreeMap;

use jiff::civil::Date;
use pfip_app::ImportEntryEvent;
use pfip_domain::{AssetKind, Currency, EntryType};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::IngestError;

/// Raw document bytes and metadata fed into importers and text extractors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestInput {
    pub filename: String,
    pub mime: String,
    pub content: Vec<u8>,
}

/// Proposed ledger entry extracted by a deterministic importer before staging/validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedEntry {
    pub line_no: i64,
    pub source_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub institution_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<i64>,
    pub date: Date,
    #[serde(rename = "type")]
    pub entry_type: EntryType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_kind_hint: Option<AssetKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_name_hint: Option<String>,
    /// Asset of the catalog the importer already knows the entry is about. The adapter uses it
    /// when the catalog has that id, and resolves `asset_symbol` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<i64>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub quantity: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub unit_price: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub gross_amount: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub fees: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub tax_withheld: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    pub net_amount: Decimal,
    pub currency: Currency,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub fx_rate: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterpart_account_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_group: Option<String>,
    /// Event the validation settles against the position, or that waits for an answer from
    /// the user (docs/integracoes/importacao.md, "Eventos que dependem da posição").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<ImportEntryEvent>,
}

/// Final position declared by a statement for cross-checking an import batch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedDeclaredPosition {
    pub line_no: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub institution_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<i64>,
    pub asset_symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_kind_hint: Option<AssetKind>,
    /// Asset of the catalog the importer already knows the position is about. The adapter
    /// uses it when the catalog has that id, and resolves `asset_symbol` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<i64>,
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    pub quantity: Decimal,
}

/// Asset referenced in an imported file that may not yet exist in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedNewAsset {
    /// Trading code of the asset, which is also its reference in the batch. With
    /// `ref_only`, only the reference.
    pub symbol: String,
    pub name: String,
    pub kind: AssetKind,
    pub currency: Currency,
    /// True when the kind was deduced from the trading code alone (no product name
    /// settled it); the batch then carries an `uncertain_asset_kind` warning.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kind_uncertain: bool,
    /// External identifiers of the new asset (ISIN, CNPJ), in the form of `asset.identifiers`.
    #[serde(default = "empty_object", skip_serializing_if = "is_empty_object")]
    pub identifiers: Value,
    /// Contract terms of the new asset (fixed income), in the form of `asset.terms`.
    #[serde(default = "empty_object", skip_serializing_if = "is_empty_object")]
    pub terms: Value,
    /// True when `symbol` is only the reference in the batch and the asset has no trading
    /// code, as a bond read from the Open Finance (`PLUGGY:<investment id>`): the proposed
    /// asset gets no symbol.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ref_only: bool,
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

fn is_empty_object(value: &Value) -> bool {
    value.as_object().is_some_and(serde_json::Map::is_empty)
}

/// Row that an importer could not interpret; never silently discarded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnparsedLine {
    pub line_no: i64,
    pub raw: String,
    pub reason: String,
}

/// Row that an importer recognized and deliberately left out of the batch (e.g. B3
/// settlement rows that repeat the trades statement). Never silently discarded: the
/// adapter turns every group of skipped rows into a `skipped_line` warning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedLine {
    pub line_no: i64,
    pub raw: String,
    /// Reason shown to the user (Portuguese); rows with the same reason are grouped.
    pub reason: String,
}

/// Complete deterministic output of an importer run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedImport {
    pub importer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_start: Option<Date>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_end: Option<Date>,
    pub entries: Vec<ParsedEntry>,
    pub declared_positions: Vec<ParsedDeclaredPosition>,
    pub new_assets: Vec<ParsedNewAsset>,
    pub unparsed_lines: Vec<UnparsedLine>,
    pub unmapped_institutions: Vec<String>,
    /// Rows the importer recognized and deliberately left out of the batch.
    #[serde(default)]
    pub skipped_lines: Vec<SkippedLine>,
}

/// Uniform contract implemented by all deterministic file importers.
pub trait Importer: Send + Sync {
    /// Canonical identifier of this importer (e.g. `"b3_trades"`, `"coinbase_csv"`).
    fn name(&self) -> &'static str;

    /// Returns `true` if `input` matches this importer's file format and header schema.
    fn recognize(&self, input: &IngestInput) -> bool;

    /// Parses `input` into proposed entries, declared positions, new assets, and unparsed lines.
    fn parse(
        &self,
        input: &IngestInput,
        institution_to_account: &BTreeMap<String, i64>,
        default_account_id: Option<i64>,
    ) -> Result<ParsedImport, IngestError>;
}
