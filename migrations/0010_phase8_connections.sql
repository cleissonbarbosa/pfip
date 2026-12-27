-- Phase 8: automatic connections (`fase-8-conexoes-automaticas.md`, section 3.1).

-- ============================================================================
-- Balances read from the network and from the Coinbase (section 2.4)
-- ============================================================================

-- wallet_reading: origin data, like price. Rows are never deleted.
CREATE TABLE wallet_reading (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES account(id),
    asset_id INTEGER NOT NULL REFERENCES asset(id),
    network TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('wallet_sync', 'coinbase_sync')),
    provider TEXT NOT NULL,
    quantity TEXT NOT NULL,
    quantity_approx REAL AS (CAST(quantity AS REAL)) STORED,
    block_ref TEXT,
    read_at TEXT NOT NULL
);

CREATE INDEX idx_wallet_reading_account_asset
    ON wallet_reading (account_id, asset_id, read_at);

-- ============================================================================
-- Documents written by a connection (section 2.9)
-- ============================================================================

ALTER TABLE document
    MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
        'position_statement', 'trade_statement', 'movement_statement',
        'income_report', 'tax_report', 'balance_statement', 'other',
        'connection_data'
    ));
-- FERROUSDB(FDB-18): MODIFY COLUMN clears the unique flag. Recreate it.
-- `document` has no unique index to recreate: `sha256` is unique by a column constraint
-- (`sha256 TEXT NOT NULL UNIQUE`, migration 0003), which is not an index and keeps
-- working after the MODIFY COLUMN of another column. The migration test inserts a
-- duplicate hash and expects the constraint to refuse it.

-- ============================================================================
-- Alerts of the connections (sections 2.6 and 2.9)
-- ============================================================================

ALTER TABLE alert
    MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
        'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
        'month_close', 'routine_failed', 'integrity',
        'concentration_limit', 'fgc_limit', 'reserve_shortfall', 'sharp_drop',
        'darf_due', 'wallet_mismatch', 'batch_review'
    )),
    MODIFY COLUMN subject_kind TEXT NOT NULL CHECK (subject_kind IN (
        'account', 'asset', 'position', 'class', 'month', 'routine', 'system',
        'issuer', 'institution', 'portfolio', 'import_batch'
    ));
-- FERROUSDB(FDB-18): recreate idx_alert_live_group.
-- `MODIFY COLUMN` clears the `unique` flag too (comment on issue #9). Recreate the partial
-- unique index that keeps one live alert per condition.
DROP INDEX idx_alert_live_group;
CREATE UNIQUE INDEX idx_alert_live_group
    ON alert (group_key)
    WHERE status <> 'resolved';

-- ============================================================================
-- Routines of Phase 8 (sections 2.7 and 2.9)
-- ============================================================================

INSERT INTO routine (name, schedule, enabled, config) VALUES
    ('coinbase_sync', 'daily 20:05', true, '{"overlap_days":7}'),
    ('wallet_sync',   'daily 20:10', true, '{"tolerance":"0"}');
