-- PFIP Phase 2: Documents, staging import batches, declared positions, and full-text search
-- Strictly conforms to FerrousDB 0.1.0 SQL rules.

-- ============================================================================
-- Documents and staging import tables
-- ============================================================================

CREATE TABLE document (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    sha256 TEXT NOT NULL UNIQUE,
    filename TEXT NOT NULL,
    mime TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    content BLOB NOT NULL,
    text TEXT,
    kind TEXT NOT NULL CHECK (kind IN (
        'position_statement', 'trade_statement', 'movement_statement',
        'income_report', 'tax_report', 'balance_statement', 'other'
    )),
    account_id INTEGER REFERENCES account(id),
    period_start TEXT,
    period_end TEXT,
    registered_by TEXT NOT NULL,
    registered_at TEXT NOT NULL
);

CREATE INDEX idx_document_account ON document (account_id);
CREATE INDEX idx_document_kind ON document (kind);

CREATE TABLE import_batch (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    document_id INTEGER NOT NULL REFERENCES document(id),
    status TEXT NOT NULL CHECK (status IN (
        'draft', 'validated', 'committed', 'discarded', 'reverted'
    )),
    importer TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    period_start TEXT,
    period_end TEXT,
    new_assets TEXT NOT NULL DEFAULT '[]',
    validation TEXT NOT NULL DEFAULT '{}',
    restore_point TEXT,
    committed_at TEXT,
    committed_by TEXT,
    reverted_at TEXT
);

CREATE INDEX idx_import_batch_document ON import_batch (document_id);
CREATE INDEX idx_import_batch_status ON import_batch (status);

CREATE TABLE import_entry (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id INTEGER NOT NULL REFERENCES import_batch(id),
    line_no INTEGER NOT NULL,
    payload TEXT NOT NULL,
    source_ref TEXT,
    status TEXT NOT NULL CHECK (status IN (
        'pending', 'duplicate', 'excluded', 'committed'
    )),
    issues TEXT NOT NULL DEFAULT '[]',
    ledger_entry_id INTEGER REFERENCES ledger_entry(id)
);

CREATE INDEX idx_import_entry_batch ON import_entry (batch_id);

CREATE TABLE import_declared_position (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    batch_id INTEGER NOT NULL REFERENCES import_batch(id),
    account_id INTEGER NOT NULL REFERENCES account(id),
    asset_ref TEXT NOT NULL,
    date TEXT NOT NULL,
    quantity TEXT NOT NULL,
    quantity_approx REAL AS (CAST(quantity AS REAL)) STORED
);

CREATE INDEX idx_import_declared_position_batch ON import_declared_position (batch_id);

-- ============================================================================
-- Link ledger_entry and valuation back to import_batch & document
-- ============================================================================

ALTER TABLE ledger_entry ADD COLUMN import_batch_id INTEGER REFERENCES import_batch(id);
ALTER TABLE ledger_entry ADD COLUMN document_id INTEGER REFERENCES document(id);

-- FERROUSDB(FDB-18): ALTER TABLE ADD COLUMN resets unique=1 on existing unique indexes.
-- Recreate unique indexes on ledger_entry immediately after ALTER TABLE.
DROP INDEX idx_ledger_entry_order;
CREATE UNIQUE INDEX idx_ledger_entry_order
    ON ledger_entry (account_id, date, sequence);

DROP INDEX idx_ledger_entry_external_id;
CREATE UNIQUE INDEX idx_ledger_entry_external_id
    ON ledger_entry (account_id, external_id)
    WHERE external_id IS NOT NULL AND voided_at IS NULL;

CREATE INDEX idx_ledger_entry_import_batch ON ledger_entry (import_batch_id);

ALTER TABLE valuation ADD COLUMN document_id INTEGER REFERENCES document(id);

-- FERROUSDB(FDB-18): Recreate partial unique index on valuation after ALTER TABLE.
DROP INDEX idx_valuation_active;
CREATE UNIQUE INDEX idx_valuation_active
    ON valuation (account_id, asset_id, date)
    WHERE voided_at IS NULL;

-- ============================================================================
-- Full-text search indexes (Phase 2 search_text)
-- ============================================================================

CREATE FULLTEXT INDEX idx_fts_document_filename ON document (filename);
CREATE FULLTEXT INDEX idx_fts_document_text ON document (text);
CREATE FULLTEXT INDEX idx_fts_ledger_entry_notes ON ledger_entry (notes);
CREATE FULLTEXT INDEX idx_fts_asset_symbol ON asset (symbol);
CREATE FULLTEXT INDEX idx_fts_asset_name ON asset (name);
