//! Format-independent logical JSONL export and import for FerrousDB upgrades and portability.
//!
//! FERROUSDB(FDB-04): Logical table-by-table export/import is implemented in `pfip-store`
//! so data survives any FerrousDB 0.x on-disk format changes.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use base64::Engine as _;
use ferrous_db::{DataType, Database, Param};
use pfip_app::AppError;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::backup::FERROUSDB_VERSION;
use crate::migrations::{
    REMOVE_CRYPTO_STRATEGY_VERSION, all_migrations, check_integrity, read_user_version,
};

/// Per-table checksum and row count recorded in `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportTableSummary {
    pub table: String,
    pub file: String,
    pub row_count: u64,
    pub sha256: String,
}

/// Manifest written to `<output_dir>/manifest.json` during logical export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportManifest {
    pub pfip_version: String,
    pub ferrousdb_version: String,
    pub schema_version: u32,
    pub exported_at: String,
    pub tables: Vec<ExportTableSummary>,
}

/// Summary returned after importing a logical JSONL export into an empty migrated database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub schema_version: u32,
    pub tables_imported: usize,
    pub rows_imported: u64,
    pub integrity_ok: bool,
}

#[derive(Clone, Copy)]
enum ColType {
    Integer,
    Text,
    Boolean,
    Blob,
}

struct TableSpec {
    name: &'static str,
    min_schema_version: u32,
    columns: &'static [(&'static str, ColType, u32)],
    order_by: &'static str,
}

/// All PFIP tables in strict foreign-key dependency order (excluding STORED generated columns).
const EXPORT_TABLES: &[TableSpec] = &[
    TableSpec {
        name: "institution",
        min_schema_version: 1,
        columns: &[
            ("id", ColType::Integer, 1),
            ("name", ColType::Text, 1),
            ("kind", ColType::Text, 1),
            ("country", ColType::Text, 1),
            ("created_at", ColType::Text, 1),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "allocation_class",
        min_schema_version: 2,
        columns: &[
            ("id", ColType::Integer, 2),
            ("code", ColType::Text, 2),
            ("name", ColType::Text, 2),
            ("sort_order", ColType::Integer, 2),
            ("archived", ColType::Boolean, 2),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "asset_kind_class",
        min_schema_version: 2,
        columns: &[
            ("asset_kind", ColType::Text, 2),
            ("allocation_class_id", ColType::Integer, 2),
        ],
        order_by: "asset_kind ASC",
    },
    TableSpec {
        name: "asset",
        min_schema_version: 1,
        columns: &[
            ("id", ColType::Integer, 1),
            ("kind", ColType::Text, 1),
            ("symbol", ColType::Text, 1),
            ("name", ColType::Text, 1),
            ("currency", ColType::Text, 1),
            ("identifiers", ColType::Text, 1),
            ("terms", ColType::Text, 1),
            ("reserved", ColType::Boolean, 1),
            ("price_source", ColType::Text, 1),
            ("status", ColType::Text, 1),
            ("allocation_class_id", ColType::Integer, 2),
            ("created_at", ColType::Text, 1),
            ("updated_at", ColType::Text, 1),
            ("risk", ColType::Text, 7),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "account",
        min_schema_version: 1,
        columns: &[
            ("id", ColType::Integer, 1),
            ("institution_id", ColType::Integer, 1),
            ("name", ColType::Text, 1),
            ("kind", ColType::Text, 1),
            ("tracking_mode", ColType::Text, 1),
            ("jurisdiction", ColType::Text, 1),
            ("currency", ColType::Text, 1),
            ("status", ColType::Text, 1),
            ("history_complete_since", ColType::Text, 1),
            ("synthetic_asset_id", ColType::Integer, 1),
            ("external_refs", ColType::Text, 1),
            ("notes", ColType::Text, 1),
            ("created_at", ColType::Text, 1),
            ("updated_at", ColType::Text, 1),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "document",
        min_schema_version: 3,
        columns: &[
            ("id", ColType::Integer, 3),
            ("sha256", ColType::Text, 3),
            ("filename", ColType::Text, 3),
            ("mime", ColType::Text, 3),
            ("size_bytes", ColType::Integer, 3),
            ("content", ColType::Blob, 3),
            ("text", ColType::Text, 3),
            ("kind", ColType::Text, 3),
            ("account_id", ColType::Integer, 3),
            ("period_start", ColType::Text, 3),
            ("period_end", ColType::Text, 3),
            ("registered_by", ColType::Text, 3),
            ("registered_at", ColType::Text, 3),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "import_batch",
        min_schema_version: 3,
        columns: &[
            ("id", ColType::Integer, 3),
            ("document_id", ColType::Integer, 3),
            ("status", ColType::Text, 3),
            ("importer", ColType::Text, 3),
            ("created_by", ColType::Text, 3),
            ("created_at", ColType::Text, 3),
            ("period_start", ColType::Text, 3),
            ("period_end", ColType::Text, 3),
            ("new_assets", ColType::Text, 3),
            ("validation", ColType::Text, 3),
            ("restore_point", ColType::Text, 3),
            ("committed_at", ColType::Text, 3),
            ("committed_by", ColType::Text, 3),
            ("reverted_at", ColType::Text, 3),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "ledger_entry",
        min_schema_version: 1,
        columns: &[
            ("id", ColType::Integer, 1),
            ("account_id", ColType::Integer, 1),
            ("date", ColType::Text, 1),
            ("settlement_date", ColType::Text, 1),
            ("sequence", ColType::Integer, 1),
            ("type", ColType::Text, 1),
            ("asset_id", ColType::Integer, 1),
            ("quantity", ColType::Text, 1),
            ("unit_price", ColType::Text, 1),
            ("gross_amount", ColType::Text, 1),
            ("fees", ColType::Text, 1),
            ("tax_withheld", ColType::Text, 1),
            ("net_amount", ColType::Text, 1),
            ("fx_rate", ColType::Text, 1),
            ("currency", ColType::Text, 1),
            ("counterpart_account_id", ColType::Integer, 1),
            ("related_entry_id", ColType::Integer, 1),
            ("external_id", ColType::Text, 1),
            ("fingerprint", ColType::Text, 1),
            ("source", ColType::Text, 1),
            ("notes", ColType::Text, 1),
            ("created_by", ColType::Text, 1),
            ("created_at", ColType::Text, 1),
            ("voided_at", ColType::Text, 1),
            ("voided_by", ColType::Text, 1),
            ("void_reason", ColType::Text, 1),
            ("import_batch_id", ColType::Integer, 3),
            ("document_id", ColType::Integer, 3),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "valuation",
        min_schema_version: 1,
        columns: &[
            ("id", ColType::Integer, 1),
            ("account_id", ColType::Integer, 1),
            ("asset_id", ColType::Integer, 1),
            ("date", ColType::Text, 1),
            ("amount", ColType::Text, 1),
            ("currency", ColType::Text, 1),
            ("fx_rate", ColType::Text, 1),
            ("source", ColType::Text, 1),
            ("notes", ColType::Text, 1),
            ("created_by", ColType::Text, 1),
            ("created_at", ColType::Text, 1),
            ("voided_at", ColType::Text, 1),
            ("document_id", ColType::Integer, 3),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "import_entry",
        min_schema_version: 3,
        columns: &[
            ("id", ColType::Integer, 3),
            ("batch_id", ColType::Integer, 3),
            ("line_no", ColType::Integer, 3),
            ("payload", ColType::Text, 3),
            ("source_ref", ColType::Text, 3),
            ("status", ColType::Text, 3),
            ("issues", ColType::Text, 3),
            ("ledger_entry_id", ColType::Integer, 3),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "import_declared_position",
        min_schema_version: 3,
        columns: &[
            ("id", ColType::Integer, 3),
            ("batch_id", ColType::Integer, 3),
            ("account_id", ColType::Integer, 3),
            ("asset_ref", ColType::Text, 3),
            ("date", ColType::Text, 3),
            ("quantity", ColType::Text, 3),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "audit_log",
        min_schema_version: 1,
        columns: &[
            ("id", ColType::Integer, 1),
            ("at", ColType::Text, 1),
            ("actor", ColType::Text, 1),
            ("capability", ColType::Text, 1),
            ("level", ColType::Text, 1),
            ("input", ColType::Text, 1),
            ("effect", ColType::Text, 1),
            ("reason", ColType::Text, 1),
            ("undoes_id", ColType::Integer, 1),
            ("undone_by_id", ColType::Integer, 1),
            ("restore_point", ColType::Text, 1),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "idempotency_key",
        min_schema_version: 1,
        columns: &[
            ("key", ColType::Text, 1),
            ("actor", ColType::Text, 1),
            ("capability", ColType::Text, 1),
            ("result", ColType::Text, 1),
            ("created_at", ColType::Text, 1),
        ],
        order_by: "\"key\" ASC, actor ASC, capability ASC",
    },
    TableSpec {
        name: "api_token",
        min_schema_version: 1,
        columns: &[
            ("id", ColType::Integer, 1),
            ("name", ColType::Text, 1),
            ("token_hash", ColType::Text, 1),
            ("profile", ColType::Text, 1),
            ("created_at", ColType::Text, 1),
            ("last_used_at", ColType::Text, 1),
            ("revoked_at", ColType::Text, 1),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "setting",
        min_schema_version: 1,
        columns: &[
            ("key", ColType::Text, 1),
            ("value", ColType::Text, 1),
            ("updated_at", ColType::Text, 1),
        ],
        order_by: "\"key\" ASC",
    },
    TableSpec {
        name: "position",
        min_schema_version: 1,
        columns: &[
            ("account_id", ColType::Integer, 1),
            ("asset_id", ColType::Integer, 1),
            ("quantity", ColType::Text, 1),
        ],
        order_by: "account_id ASC, asset_id ASC",
    },
    TableSpec {
        name: "holding",
        min_schema_version: 1,
        columns: &[
            ("asset_id", ColType::Integer, 1),
            ("jurisdiction", ColType::Text, 1),
            ("quantity", ColType::Text, 1),
            ("total_cost", ColType::Text, 1),
            ("avg_price", ColType::Text, 1),
            ("currency", ColType::Text, 1),
            ("total_cost_brl", ColType::Text, 1),
            ("avg_price_brl", ColType::Text, 1),
        ],
        order_by: "asset_id ASC, jurisdiction ASC",
    },
    TableSpec {
        name: "lot",
        min_schema_version: 1,
        columns: &[
            ("id", ColType::Integer, 1),
            ("account_id", ColType::Integer, 1),
            ("asset_id", ColType::Integer, 1),
            ("origin_entry_id", ColType::Integer, 1),
            ("date", ColType::Text, 1),
            ("initial_quantity", ColType::Text, 1),
            ("remaining_quantity", ColType::Text, 1),
            ("unit_cost", ColType::Text, 1),
            ("unit_cost_brl", ColType::Text, 1),
            ("currency", ColType::Text, 1),
            ("terms", ColType::Text, 1),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "price",
        min_schema_version: 2,
        columns: &[
            ("id", ColType::Integer, 2),
            ("asset_id", ColType::Integer, 2),
            ("date", ColType::Text, 2),
            ("close", ColType::Text, 2),
            ("currency", ColType::Text, 2),
            ("source", ColType::Text, 2),
            ("collected_at", ColType::Text, 2),
            ("suspect", ColType::Boolean, 2),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "fx_rate",
        min_schema_version: 2,
        columns: &[
            ("currency", ColType::Text, 2),
            ("date", ColType::Text, 2),
            ("buy", ColType::Text, 2),
            ("sell", ColType::Text, 2),
            ("source", ColType::Text, 2),
            ("collected_at", ColType::Text, 2),
        ],
        order_by: "currency ASC, date ASC",
    },
    TableSpec {
        name: "index_value",
        min_schema_version: 2,
        columns: &[
            ("index_code", ColType::Text, 2),
            ("date", ColType::Text, 2),
            ("value", ColType::Text, 2),
            ("source", ColType::Text, 2),
            ("collected_at", ColType::Text, 2),
        ],
        order_by: "index_code ASC, date ASC",
    },
    TableSpec {
        name: "holiday",
        min_schema_version: 2,
        columns: &[
            ("calendar", ColType::Text, 2),
            ("date", ColType::Text, 2),
            ("name", ColType::Text, 2),
        ],
        order_by: "calendar ASC, date ASC",
    },
    TableSpec {
        name: "market_usage",
        min_schema_version: 2,
        columns: &[
            ("source", ColType::Text, 2),
            ("month", ColType::Text, 2),
            ("calls", ColType::Integer, 2),
        ],
        order_by: "source ASC, month ASC",
    },
    TableSpec {
        name: "portfolio_snapshot",
        min_schema_version: 2,
        columns: &[
            ("date", ColType::Text, 2),
            ("net_worth_brl", ColType::Text, 2),
            ("investable_brl", ColType::Text, 2),
            ("daily_flow_brl", ColType::Text, 2),
            ("oldest_data", ColType::Text, 2),
            ("missing_count", ColType::Integer, 2),
            ("stale_count", ColType::Integer, 2),
            ("computed_at", ColType::Text, 2),
        ],
        order_by: "date ASC",
    },
    TableSpec {
        name: "snapshot_position",
        min_schema_version: 2,
        columns: &[
            ("date", ColType::Text, 2),
            ("account_id", ColType::Integer, 2),
            ("asset_id", ColType::Integer, 2),
            ("quantity", ColType::Text, 2),
            ("price_used", ColType::Text, 2),
            ("price_date", ColType::Text, 2),
            ("valuation_method", ColType::Text, 2),
            ("value_original", ColType::Text, 2),
            ("currency", ColType::Text, 2),
            ("value_brl", ColType::Text, 2),
            ("allocation_class_id", ColType::Integer, 2),
            ("freshness", ColType::Text, 2),
        ],
        order_by: "date ASC, account_id ASC, asset_id ASC",
    },
    TableSpec {
        name: "routine",
        min_schema_version: 2,
        columns: &[
            ("name", ColType::Text, 2),
            ("schedule", ColType::Text, 2),
            ("enabled", ColType::Boolean, 2),
            ("config", ColType::Text, 2),
            ("last_run_at", ColType::Text, 2),
            ("next_run_at", ColType::Text, 2),
        ],
        order_by: "name ASC",
    },
    TableSpec {
        name: "routine_run",
        min_schema_version: 2,
        columns: &[
            ("id", ColType::Integer, 2),
            ("routine", ColType::Text, 2),
            ("started_at", ColType::Text, 2),
            ("finished_at", ColType::Text, 2),
            ("status", ColType::Text, 2),
            ("summary", ColType::Text, 2),
            ("error", ColType::Text, 2),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "dashboard_session",
        min_schema_version: 2,
        columns: &[
            ("id", ColType::Integer, 2),
            ("token_hash", ColType::Text, 2),
            ("created_at", ColType::Text, 2),
            ("last_seen_at", ColType::Text, 2),
            ("expires_at", ColType::Text, 2),
            ("revoked_at", ColType::Text, 2),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "dashboard_login_code",
        min_schema_version: 2,
        columns: &[
            ("code_hash", ColType::Text, 2),
            ("created_at", ColType::Text, 2),
            ("expires_at", ColType::Text, 2),
            ("used_at", ColType::Text, 2),
        ],
        order_by: "code_hash ASC",
    },
    TableSpec {
        name: "allocation_policy",
        min_schema_version: 4,
        columns: &[
            ("id", ColType::Integer, 4),
            ("version", ColType::Integer, 4),
            ("status", ColType::Text, 4),
            ("effective_from", ColType::Text, 4),
            ("rules", ColType::Text, 4),
            ("text", ColType::Text, 4),
            ("reason", ColType::Text, 4),
            ("created_by", ColType::Text, 4),
            ("created_at", ColType::Text, 4),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "policy_target",
        min_schema_version: 4,
        columns: &[
            ("id", ColType::Integer, 4),
            ("policy_id", ColType::Integer, 4),
            ("allocation_class_id", ColType::Integer, 4),
            ("target_pct", ColType::Text, 4),
            ("band_pct", ColType::Text, 4),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "cashflow_month",
        min_schema_version: 4,
        columns: &[
            ("month", ColType::Text, 4),
            ("income", ColType::Text, 4),
            ("expenses", ColType::Text, 4),
            ("extraordinary_income", ColType::Text, 4),
            ("extraordinary_expenses", ColType::Text, 4),
            ("notes", ColType::Text, 4),
            ("created_by", ColType::Text, 4),
            ("created_at", ColType::Text, 4),
            ("updated_at", ColType::Text, 4),
        ],
        order_by: "month ASC",
    },
    TableSpec {
        name: "report",
        min_schema_version: 4,
        columns: &[
            ("id", ColType::Integer, 4),
            ("kind", ColType::Text, 4),
            ("title", ColType::Text, 4),
            ("period", ColType::Text, 4),
            ("body", ColType::Text, 4),
            ("data", ColType::Text, 4),
            ("created_by", ColType::Text, 4),
            ("created_at", ColType::Text, 4),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "decision",
        min_schema_version: 4,
        columns: &[
            ("id", ColType::Integer, 4),
            ("date", ColType::Text, 4),
            ("title", ColType::Text, 4),
            ("body", ColType::Text, 4),
            ("context", ColType::Text, 4),
            ("report_id", ColType::Integer, 4),
            ("review_on", ColType::Text, 4),
            ("created_by", ColType::Text, 4),
            ("created_at", ColType::Text, 4),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "alert",
        min_schema_version: 6,
        columns: &[
            ("id", ColType::Integer, 6),
            ("kind", ColType::Text, 6),
            ("severity", ColType::Text, 6),
            ("group_key", ColType::Text, 6),
            ("subject_kind", ColType::Text, 6),
            ("subject_ref", ColType::Text, 6),
            ("subject_label", ColType::Text, 6),
            ("title", ColType::Text, 6),
            ("body", ColType::Text, 6),
            ("data", ColType::Text, 6),
            ("status", ColType::Text, 6),
            ("created_by", ColType::Text, 6),
            ("created_at", ColType::Text, 6),
            ("updated_at", ColType::Text, 6),
            ("seen_at", ColType::Text, 6),
            ("dismissed_at", ColType::Text, 6),
            ("resolved_at", ColType::Text, 6),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "notification",
        min_schema_version: 6,
        columns: &[
            ("id", ColType::Integer, 6),
            ("channel", ColType::Text, 6),
            ("alert_id", ColType::Integer, 6),
            ("report_id", ColType::Integer, 6),
            ("severity", ColType::Text, 6),
            ("status", ColType::Text, 6),
            ("attempts", ColType::Integer, 6),
            ("created_at", ColType::Text, 6),
            ("next_attempt_at", ColType::Text, 6),
            ("sent_at", ColType::Text, 6),
            ("error", ColType::Text, 6),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "goal",
        min_schema_version: 7,
        columns: &[
            ("id", ColType::Integer, 7),
            ("name", ColType::Text, 7),
            ("kind", ColType::Text, 7),
            ("scope", ColType::Text, 7),
            ("target_amount", ColType::Text, 7),
            ("currency", ColType::Text, 7),
            ("target_date", ColType::Text, 7),
            ("priority", ColType::Integer, 7),
            ("params", ColType::Text, 7),
            ("notes", ColType::Text, 7),
            ("status", ColType::Text, 7),
            ("created_by", ColType::Text, 7),
            ("created_at", ColType::Text, 7),
            ("updated_at", ColType::Text, 7),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "stress_scenario",
        min_schema_version: 7,
        columns: &[
            ("id", ColType::Integer, 7),
            ("name", ColType::Text, 7),
            ("shocks", ColType::Text, 7),
            ("notes", ColType::Text, 7),
            ("builtin", ColType::Boolean, 7),
            ("active", ColType::Boolean, 7),
            ("created_at", ColType::Text, 7),
            ("updated_at", ColType::Text, 7),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "scenario",
        min_schema_version: 7,
        columns: &[
            ("id", ColType::Integer, 7),
            ("name", ColType::Text, 7),
            ("storage", ColType::Text, 7),
            ("base_at", ColType::Text, 7),
            ("notes", ColType::Text, 7),
            ("created_by", ColType::Text, 7),
            ("created_at", ColType::Text, 7),
            ("discarded_at", ColType::Text, 7),
            ("discard_reason", ColType::Text, 7),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "tax_payment",
        min_schema_version: 9,
        columns: &[
            ("id", ColType::Integer, 9),
            ("period", ColType::Text, 9),
            ("revenue_code", ColType::Text, 9),
            ("amount", ColType::Text, 9),
            ("fine", ColType::Text, 9),
            ("interest", ColType::Text, 9),
            ("paid_on", ColType::Text, 9),
            ("document_id", ColType::Integer, 9),
            ("notes", ColType::Text, 9),
            ("created_by", ColType::Text, 9),
            ("created_at", ColType::Text, 9),
            ("voided_at", ColType::Text, 9),
            ("void_reason", ColType::Text, 9),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "tax_carryforward",
        min_schema_version: 9,
        columns: &[
            ("id", ColType::Integer, 9),
            ("category", ColType::Text, 9),
            ("period", ColType::Text, 9),
            ("loss", ColType::Text, 9),
            ("notes", ColType::Text, 9),
            ("created_by", ColType::Text, 9),
            ("created_at", ColType::Text, 9),
            ("voided_at", ColType::Text, 9),
        ],
        order_by: "id ASC",
    },
    TableSpec {
        name: "tax_assessment",
        min_schema_version: 9,
        columns: &[
            ("period", ColType::Text, 9),
            ("category", ColType::Text, 9),
            ("jurisdiction", ColType::Text, 9),
            ("rule_set", ColType::Text, 9),
            ("sales_total", ColType::Text, 9),
            ("result", ColType::Text, 9),
            ("exempt_gain", ColType::Text, 9),
            ("loss_used", ColType::Text, 9),
            ("loss_balance", ColType::Text, 9),
            ("tax_base", ColType::Text, 9),
            ("tax", ColType::Text, 9),
            ("needs_review", ColType::Boolean, 9),
            ("review_reasons", ColType::Text, 9),
        ],
        order_by: "period ASC, category ASC, jurisdiction ASC",
    },
    // Origin data, like `price`. `quantity_approx` is a STORED generated column: skipped.
    TableSpec {
        name: "wallet_reading",
        min_schema_version: 10,
        columns: &[
            ("id", ColType::Integer, 10),
            ("account_id", ColType::Integer, 10),
            ("asset_id", ColType::Integer, 10),
            ("network", ColType::Text, 10),
            ("source", ColType::Text, 10),
            ("provider", ColType::Text, 10),
            ("quantity", ColType::Text, 10),
            ("block_ref", ColType::Text, 10),
            ("read_at", ColType::Text, 10),
        ],
        order_by: "id ASC",
    },
];

/// Whether a row of an export older than migration 0014 belongs to the removed crypto
/// strategy, and is left out of the import. Mirrors
/// `migrations/0014_remove_crypto_strategy.sql`: the tables it drops are not in
/// `EXPORT_TABLES` at all, and these are the rows it deletes from the tables that stay.
/// A token made for the removed agent is imported revoked, as the migration revokes it.
fn removed_crypto_strategy_row(
    table: &str,
    row: &mut Map<String, Value>,
    removed_alerts: &mut BTreeSet<i64>,
    now: &str,
) -> bool {
    let text = |row: &Map<String, Value>, column: &str| {
        row.get(column).and_then(Value::as_str).map(str::to_owned)
    };
    match table {
        "alert" => {
            let removed = matches!(
                text(row, "kind").as_deref(),
                Some("crypto_risk" | "crypto_control")
            ) || text(row, "group_key").as_deref()
                == Some("routine_failed:crypto_scan");
            if removed && let Some(id) = row.get("id").and_then(Value::as_i64) {
                removed_alerts.insert(id);
            }
            removed
        }
        "notification" => row
            .get("alert_id")
            .and_then(Value::as_i64)
            .is_some_and(|id| removed_alerts.contains(&id)),
        "routine" => text(row, "name").as_deref() == Some("crypto_scan"),
        "routine_run" => text(row, "routine").as_deref() == Some("crypto_scan"),
        "setting" => text(row, "key").is_some_and(|key| key.starts_with("crypto.")),
        "market_usage" => matches!(
            text(row, "source").as_deref(),
            Some("crypto_jupiter" | "crypto_dex" | "crypto_rpc" | "crypto_x" | "crypto_rugcheck")
        ),
        "idempotency_key" => {
            text(row, "capability").is_some_and(|capability| capability.starts_with("crypto"))
        }
        "api_token" => {
            let agent_token =
                text(row, "name").is_some_and(|name| name.starts_with("agente-simulacao-auto"));
            if agent_token && row.get("revoked_at").is_none_or(Value::is_null) {
                row.insert("revoked_at".into(), Value::String(now.to_owned()));
            }
            false
        }
        _ => false,
    }
}

fn quote_col(name: &str) -> String {
    // FERROUSDB(FDB-14): Column `"key"` must always be double-quoted.
    if name == "key" {
        "\"key\"".to_string()
    } else {
        name.to_string()
    }
}

fn data_type_to_json(cell: &Option<DataType>) -> Value {
    match cell {
        None => Value::Null,
        Some(DataType::Integer(i)) => Value::from(*i),
        Some(DataType::Text(s)) => Value::String(s.clone()),
        Some(DataType::Boolean(b)) => Value::Bool(*b),
        Some(DataType::Real(r)) => serde_json::Number::from_f64(r.get())
            .map(Value::Number)
            .unwrap_or(Value::Null),
        Some(DataType::Blob(b)) => {
            let mut obj = Map::with_capacity(1);
            obj.insert(
                "$blob_base64".to_string(),
                Value::String(base64::engine::general_purpose::STANDARD.encode(b)),
            );
            Value::Object(obj)
        }
    }
}

fn json_to_param(
    val: Option<&Value>,
    col_type: ColType,
    col_name: &str,
) -> Result<Param, AppError> {
    match val {
        None | Some(Value::Null) => Ok(Param::NULL),
        Some(v) => match col_type {
            ColType::Integer => v.as_i64().map(Param::from).ok_or_else(|| {
                AppError::validation(
                    col_name,
                    format!("Valor inteiro inválido na coluna '{col_name}' durante importação."),
                    "Verifique o arquivo JSONL exportado.",
                )
            }),
            ColType::Text => v.as_str().map(Param::from).ok_or_else(|| {
                AppError::validation(
                    col_name,
                    format!("Valor textual inválido na coluna '{col_name}' durante importação."),
                    "Verifique o arquivo JSONL exportado.",
                )
            }),
            ColType::Boolean => v.as_bool().map(Param::from).ok_or_else(|| {
                AppError::validation(
                    col_name,
                    format!("Valor booleano inválido na coluna '{col_name}' durante importação."),
                    "Verifique o arquivo JSONL exportado.",
                )
            }),
            ColType::Blob => {
                if let Some(b64) = v
                    .as_object()
                    .and_then(|obj| obj.get("$blob_base64"))
                    .and_then(Value::as_str)
                {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(b64)
                        .map_err(|_| {
                            AppError::validation(
                                col_name,
                                format!(
                                    "Valor binário Base64 inválido na coluna '{col_name}' durante importação."
                                ),
                                "Verifique o arquivo JSONL exportado.",
                            )
                        })?;
                    Ok(Param::from(bytes))
                } else if let Some(hex_str) = v.as_str() {
                    let bytes = hex::decode(hex_str).map_err(|_| {
                        AppError::validation(
                            col_name,
                            format!(
                                "Valor binário hexadecimal inválido na coluna '{col_name}' durante importação."
                            ),
                            "Verifique o arquivo JSONL exportado.",
                        )
                    })?;
                    Ok(Param::from(bytes))
                } else {
                    Err(AppError::validation(
                        col_name,
                        format!(
                            "Valor binário inválido na coluna '{col_name}' durante importação."
                        ),
                        "Esperado objeto {\"$blob_base64\": \"...\"} ou texto hexadecimal.",
                    ))
                }
            }
        },
    }
}

/// Exports all tables for the active schema version in dependency order as newline-delimited
/// JSON (`<table>.jsonl`), along with `schema.sql` and `manifest.json`.
pub fn export_logical(
    db: &Database,
    output_dir: &Path,
    now_utc: &str,
) -> Result<ExportManifest, AppError> {
    fs::create_dir_all(output_dir).map_err(|err| {
        tracing::error!(error = %err, "failed to create logical export directory");
        AppError::internal(
            "export-mkdir",
            "Falha ao criar diretório de exportação lógica.",
        )
    })?;

    let mut conn = db.connect();
    let schema_version = read_user_version(&mut conn)?;

    let schema_sql = all_migrations()
        .iter()
        .filter(|m| m.version <= schema_version)
        .map(|m| m.sql)
        .collect::<Vec<_>>()
        .join("\n\n");
    fs::write(output_dir.join("schema.sql"), schema_sql).map_err(|err| {
        tracing::error!(error = %err, "failed to write schema.sql");
        AppError::internal("export-schema", "Falha ao gravar schema.sql na exportação.")
    })?;

    let active_specs: Vec<&TableSpec> = EXPORT_TABLES
        .iter()
        .filter(|s| s.min_schema_version <= schema_version)
        .collect();
    let mut tables = Vec::with_capacity(active_specs.len());

    for spec in active_specs {
        let active_cols: Vec<(&str, ColType)> = spec
            .columns
            .iter()
            .filter(|(_, _, min_ver)| *min_ver <= schema_version)
            .map(|&(name, ty, _)| (name, ty))
            .collect();
        let cols_sql = active_cols
            .iter()
            .map(|(c, _)| quote_col(c))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {cols_sql} FROM {} ORDER BY {}",
            spec.name, spec.order_by
        );
        let rs = conn.query(&sql).map_err(|err| {
            let diag = conn.diagnose(&err, Some(&sql));
            tracing::error!(
                table = spec.name,
                code = diag.code,
                message = %diag.message,
                "failed to query table for logical export"
            );
            AppError::internal(
                "export-query",
                "Falha ao ler tabela durante exportação lógica.",
            )
        })?;

        let mut content = String::new();
        for row in &rs.rows {
            let mut obj = Map::with_capacity(active_cols.len());
            for (idx, (col_name, _)) in active_cols.iter().enumerate() {
                let cell = row.get(idx).unwrap_or(&None);
                obj.insert((*col_name).to_string(), data_type_to_json(cell));
            }
            let line = serde_json::to_string(&Value::Object(obj)).map_err(|_| {
                AppError::internal(
                    "export-json",
                    "Falha ao serializar linha JSONL durante exportação.",
                )
            })?;
            content.push_str(&line);
            content.push('\n');
        }

        let filename = format!("{}.jsonl", spec.name);
        let file_path = output_dir.join(&filename);
        fs::write(&file_path, content.as_bytes()).map_err(|err| {
            tracing::error!(table = spec.name, error = %err, "failed to write JSONL export file");
            AppError::internal(
                "export-write",
                "Falha ao gravar arquivo JSONL de exportação lógica.",
            )
        })?;

        let sha256 = hex::encode(Sha256::digest(content.as_bytes()));
        tables.push(ExportTableSummary {
            table: spec.name.to_string(),
            file: filename,
            row_count: rs.rows.len() as u64,
            sha256,
        });
    }

    let manifest = ExportManifest {
        pfip_version: env!("CARGO_PKG_VERSION").to_string(),
        ferrousdb_version: FERROUSDB_VERSION.to_string(),
        schema_version,
        exported_at: now_utc.to_string(),
        tables,
    };

    let manifest_json = serde_json::to_string_pretty(&manifest).map_err(|_| {
        AppError::internal(
            "export-manifest-encode",
            "Falha ao serializar manifesto da exportação lógica.",
        )
    })?;
    fs::write(output_dir.join("manifest.json"), manifest_json).map_err(|err| {
        tracing::error!(error = %err, "failed to write export manifest.json");
        AppError::internal(
            "export-manifest-write",
            "Falha ao gravar manifest.json da exportação lógica.",
        )
    })?;

    Ok(manifest)
}

/// Imports a logical export directory into a migrated database in foreign-key dependency order,
/// verifying per-table SHA-256 checksums and running integrity checks afterward.
pub fn import_logical(db: &Database, input_dir: &Path) -> Result<ImportReport, AppError> {
    let manifest_path = input_dir.join("manifest.json");
    if !manifest_path.exists() {
        return Err(AppError::not_found(
            "Manifesto `manifest.json` não encontrado no diretório de exportação.",
            Vec::new(),
        ));
    }

    let raw_manifest = fs::read_to_string(&manifest_path).map_err(|err| {
        tracing::error!(error = %err, "failed to read export manifest.json");
        AppError::internal(
            "import-manifest-read",
            "Falha ao ler manifesto de exportação.",
        )
    })?;
    let manifest: ExportManifest = serde_json::from_str(&raw_manifest).map_err(|err| {
        tracing::error!(error = %err, "failed to parse export manifest.json");
        AppError::validation(
            "manifest",
            "O arquivo manifest.json da exportação é inválido.",
            "Verifique se o diretório contém uma exportação lógica íntegra.",
        )
    })?;

    let mut conn = db.connect();
    let target_schema = read_user_version(&mut conn)?;
    if target_schema < manifest.schema_version {
        return Err(AppError::conflict(
            format!(
                "A exportação é do esquema v{}, superior ao esquema atual v{target_schema}.",
                manifest.schema_version
            ),
            "Atualize e migre o banco de destino antes de importar.",
        ));
    }

    // Verify all file checksums before mutating the database.
    let mut table_contents: Vec<(&TableSpec, String)> = Vec::new();
    for spec in EXPORT_TABLES {
        if spec.min_schema_version > target_schema {
            continue;
        }
        let Some(summary) = manifest.tables.iter().find(|t| t.table == spec.name) else {
            continue;
        };
        let file_path = input_dir.join(&summary.file);
        let bytes = fs::read(&file_path).map_err(|err| {
            tracing::error!(table = spec.name, error = %err, "failed to read JSONL file");
            AppError::not_found(
                format!("Arquivo '{}' da exportação não encontrado.", summary.file),
                Vec::new(),
            )
        })?;
        let actual_hash = hex::encode(Sha256::digest(&bytes));
        if actual_hash != summary.sha256 {
            return Err(AppError::conflict(
                format!(
                    "Resumo SHA-256 divergente para '{}' na exportação lógica.",
                    summary.file
                ),
                "A exportação pode estar corrompida; gere uma nova exportação.",
            ));
        }
        let text = String::from_utf8(bytes).map_err(|_| {
            AppError::validation(
                spec.name,
                format!("Arquivo '{}' não contém UTF-8 válido.", summary.file),
                "Verifique a integridade da exportação.",
            )
        })?;
        table_contents.push((spec, text));
    }

    conn.begin().map_err(|err| {
        tracing::error!(error = %err, "failed to begin import transaction");
        AppError::internal("import-begin", "Falha ao iniciar transação de importação.")
    })?;

    let mut rows_imported = 0u64;
    let mut tables_imported = 0usize;
    // An export taken before migration 0014 still has rows of the removed crypto strategy.
    let drop_crypto_strategy = manifest.schema_version < REMOVE_CRYPTO_STRATEGY_VERSION
        && target_schema >= REMOVE_CRYPTO_STRATEGY_VERSION;
    let mut removed_alerts = BTreeSet::new();
    let import_time = jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%SZ")
        .to_string();

    let import_res = (|| -> Result<(), AppError> {
        let mut deferred_related_entries: Vec<(i64, i64)> = Vec::new();
        let mut deferred_undone_by: Vec<(i64, i64)> = Vec::new();

        // Clear migration-seeded tables when they are explicitly supplied by the export
        // (FK constraints still protect against overwriting a populated database).
        let has_table = |name: &str| table_contents.iter().any(|(s, _)| s.name == name);
        if target_schema >= 2 && (has_table("asset_kind_class") || has_table("allocation_class")) {
            conn.execute("DELETE FROM asset_kind_class WHERE asset_kind != ''")
                .map_err(|err| {
                    let diag = conn.diagnose(&err, None);
                    tracing::error!(code = diag.code, message = %diag.message, "failed to clear seeded asset_kind_class");
                    AppError::internal(
                        "import-clear-seed",
                        "Falha ao preparar tabela de classes padrão durante importação lógica.",
                    )
                })?;
        }
        if target_schema >= 2 && has_table("allocation_class") {
            conn.execute("DELETE FROM allocation_class WHERE id >= 0")
                .map_err(|err| {
                    let diag = conn.diagnose(&err, None);
                    tracing::error!(code = diag.code, message = %diag.message, "failed to clear seeded allocation_class");
                    AppError::internal(
                        "import-clear-seed",
                        "Falha ao preparar tabela de classes de alocação durante importação lógica.",
                    )
                })?;
        }
        if target_schema >= 2 && has_table("routine") {
            conn.execute("DELETE FROM routine WHERE name != ''")
                .map_err(|err| {
                    let diag = conn.diagnose(&err, None);
                    tracing::error!(code = diag.code, message = %diag.message, "failed to clear seeded routine");
                    AppError::internal(
                        "import-clear-seed",
                        "Falha ao preparar tabela de rotinas durante importação lógica.",
                    )
                })?;
        }
        if target_schema >= 7 && has_table("stress_scenario") {
            conn.execute("DELETE FROM stress_scenario WHERE id >= 0")
                .map_err(|err| {
                    let diag = conn.diagnose(&err, None);
                    tracing::error!(code = diag.code, message = %diag.message, "failed to clear seeded stress_scenario");
                    AppError::internal(
                        "import-clear-seed",
                        "Falha ao preparar tabela de cenários de estresse durante importação lógica.",
                    )
                })?;
        }

        for (spec, text) in &table_contents {
            let active_cols: Vec<(&str, ColType)> = spec
                .columns
                .iter()
                .filter(|(_, _, min_ver)| *min_ver <= target_schema)
                .map(|&(name, ty, _)| (name, ty))
                .collect();
            let cols_sql = active_cols
                .iter()
                .map(|(c, _)| quote_col(c))
                .collect::<Vec<_>>()
                .join(", ");
            let placeholders = (1..=active_cols.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            let insert_sql = format!(
                "INSERT INTO {} ({cols_sql}) VALUES ({placeholders})",
                spec.name
            );

            for line in text.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let mut obj: Map<String, Value> = serde_json::from_str(trimmed).map_err(|_| {
                    AppError::validation(
                        spec.name,
                        "Linha JSONL inválida durante importação lógica.",
                        "Verifique o arquivo exportado.",
                    )
                })?;
                if drop_crypto_strategy
                    && removed_crypto_strategy_row(
                        spec.name,
                        &mut obj,
                        &mut removed_alerts,
                        &import_time,
                    )
                {
                    continue;
                }

                let mut params = Vec::with_capacity(active_cols.len());
                for &(col_name, col_type) in &active_cols {
                    // Defer forward/self-referencing FK pointers until all rows of the table exist.
                    if spec.name == "ledger_entry"
                        && col_name == "related_entry_id"
                        && let Some(rel_id) = obj.get("related_entry_id").and_then(Value::as_i64)
                        && let Some(row_id) = obj.get("id").and_then(Value::as_i64)
                    {
                        deferred_related_entries.push((row_id, rel_id));
                        params.push(Param::NULL);
                        continue;
                    }
                    if spec.name == "audit_log"
                        && col_name == "undone_by_id"
                        && let Some(undone_by) = obj.get("undone_by_id").and_then(Value::as_i64)
                        && let Some(row_id) = obj.get("id").and_then(Value::as_i64)
                    {
                        deferred_undone_by.push((row_id, undone_by));
                        params.push(Param::NULL);
                        continue;
                    }

                    params.push(json_to_param(obj.get(col_name), col_type, col_name)?);
                }

                conn.execute_with(&insert_sql, params).map_err(|err| {
                    let diag = conn.diagnose(&err, Some(&insert_sql));
                    tracing::error!(
                        table = spec.name,
                        code = diag.code,
                        message = %diag.message,
                        "failed to insert row during logical import"
                    );
                    AppError::internal(
                        "import-insert",
                        "Falha ao inserir registro durante importação lógica.",
                    )
                })?;
                rows_imported += 1;
            }
            tables_imported += 1;
        }

        for (id, related_id) in deferred_related_entries {
            conn.execute_with(
                "UPDATE ledger_entry SET related_entry_id = ?1 WHERE id = ?2",
                [Param::from(related_id), Param::from(id)],
            )
            .map_err(|err| {
                let diag = conn.diagnose(&err, None);
                tracing::error!(code = diag.code, message = %diag.message, "failed to restore related_entry_id");
                AppError::internal(
                    "import-related-entry",
                    "Falha ao restaurar vínculo entre lançamentos na importação.",
                )
            })?;
        }

        for (id, undone_by) in deferred_undone_by {
            conn.execute_with(
                "UPDATE audit_log SET undone_by_id = ?1 WHERE id = ?2",
                [Param::from(undone_by), Param::from(id)],
            )
            .map_err(|err| {
                let diag = conn.diagnose(&err, None);
                tracing::error!(code = diag.code, message = %diag.message, "failed to restore undone_by_id");
                AppError::internal(
                    "import-audit-undo",
                    "Falha ao restaurar vínculo de auditoria na importação.",
                )
            })?;
        }

        Ok(())
    })();

    if let Err(err) = import_res {
        let _ = conn.rollback();
        return Err(err);
    }

    conn.commit().map_err(|err| {
        let _ = conn.rollback();
        let diag = conn.diagnose(&err, None);
        tracing::error!(code = diag.code, message = %diag.message, "failed to commit logical import");
        AppError::internal("import-commit", "Falha ao confirmar importação lógica.")
    })?;

    let integrity = check_integrity(&mut conn)?;
    if !integrity.integrity_ok || integrity.foreign_key_violations > 0 {
        return Err(AppError::internal(
            "import-integrity",
            "Verificação de integridade falhou após importação lógica.",
        ));
    }

    Ok(ImportReport {
        schema_version: target_schema,
        tables_imported,
        rows_imported,
        integrity_ok: integrity.integrity_ok,
    })
}
