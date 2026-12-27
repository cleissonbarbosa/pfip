-- PFIP Phase 0: Foundation schema
-- Strictly conforms to FerrousDB 0.1.0 SQL rules:
-- - Only INTEGER, REAL, TEXT, BOOLEAN, BLOB types
-- - Exact decimals stored as canonical TEXT; helper _approx columns are REAL GENERATED STORED
-- - Dates (YYYY-MM-DD) and UTC timestamps (YYYY-MM-DDTHH:MM:SSZ) stored as TEXT
-- - Case-sensitive lowercase snake_case identifiers
-- - Foreign keys always declared and enforced by the engine

-- ============================================================================
-- Source tables (never recalculated; never deleted, only voided)
-- ============================================================================

CREATE TABLE institution (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN (
        'bank', 'broker', 'crypto_exchange', 'wallet', 'government', 'insurer', 'self'
    )),
    country TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE asset (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN (
        'cash', 'treasury', 'bank_bond', 'exempt_bond', 'corporate_bond',
        'fund', 'stock_br', 'fii', 'fiagro', 'etf_br', 'etf_fixed_income_br',
        'bdr', 'stock_foreign', 'etf_foreign', 'reit', 'crypto', 'stablecoin',
        'pension', 'fgts', 'trading_balance', 'real_estate', 'vehicle'
    )),
    symbol TEXT,
    name TEXT NOT NULL,
    currency TEXT NOT NULL,
    identifiers TEXT NOT NULL DEFAULT '{}',
    terms TEXT NOT NULL DEFAULT '{}',
    reserved BOOLEAN NOT NULL DEFAULT false,
    price_source TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'inactive')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX idx_asset_kind_symbol
    ON asset (kind, symbol)
    WHERE symbol IS NOT NULL;

CREATE TABLE account (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    institution_id INTEGER NOT NULL REFERENCES institution(id),
    name TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL CHECK (kind IN (
        'brokerage', 'bank', 'crypto_exchange', 'crypto_wallet',
        'trading', 'pension', 'fgts', 'personal_assets'
    )),
    tracking_mode TEXT NOT NULL CHECK (tracking_mode IN ('ledger', 'balance')),
    jurisdiction TEXT NOT NULL CHECK (jurisdiction IN ('br', 'foreign')),
    currency TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'closed')),
    history_complete_since TEXT,
    synthetic_asset_id INTEGER REFERENCES asset(id),
    external_refs TEXT NOT NULL DEFAULT '{}',
    notes TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_account_institution ON account (institution_id);

CREATE TABLE ledger_entry (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES account(id),
    date TEXT NOT NULL,
    settlement_date TEXT,
    sequence INTEGER NOT NULL,
    type TEXT NOT NULL CHECK (type IN (
        'opening_position',
        'buy', 'sell', 'subscription', 'redemption',
        'dividend', 'jcp', 'fund_distribution', 'interest', 'amortization', 'reward',
        'split', 'reverse_split', 'bonus_shares', 'symbol_change',
        'transfer_out', 'transfer_in', 'deposit', 'withdrawal', 'fx_conversion',
        'fee', 'tax_withheld', 'come_cotas',
        'adjustment'
    )),
    asset_id INTEGER REFERENCES asset(id),
    quantity TEXT,
    unit_price TEXT,
    gross_amount TEXT,
    fees TEXT,
    tax_withheld TEXT,
    net_amount TEXT NOT NULL,
    fx_rate TEXT,
    net_amount_approx REAL AS (CAST(net_amount AS REAL)) STORED,
    quantity_approx REAL AS (CAST(quantity AS REAL)) STORED,
    currency TEXT NOT NULL,
    counterpart_account_id INTEGER REFERENCES account(id),
    related_entry_id INTEGER REFERENCES ledger_entry(id),
    external_id TEXT,
    fingerprint TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('import', 'ai', 'manual')),
    notes TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    voided_at TEXT,
    voided_by TEXT,
    void_reason TEXT
);

CREATE UNIQUE INDEX idx_ledger_entry_order
    ON ledger_entry (account_id, date, sequence);

CREATE INDEX idx_ledger_entry_asset_date
    ON ledger_entry (asset_id, date);

CREATE INDEX idx_ledger_entry_fingerprint
    ON ledger_entry (fingerprint);

CREATE UNIQUE INDEX idx_ledger_entry_external_id
    ON ledger_entry (account_id, external_id)
    WHERE external_id IS NOT NULL AND voided_at IS NULL;

CREATE TABLE valuation (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES account(id),
    asset_id INTEGER NOT NULL REFERENCES asset(id),
    date TEXT NOT NULL,
    amount TEXT NOT NULL,
    amount_approx REAL AS (CAST(amount AS REAL)) STORED,
    currency TEXT NOT NULL,
    fx_rate TEXT,
    source TEXT NOT NULL CHECK (source IN (
        'statement', 'manual', 'appraisal', 'reference_table'
    )),
    notes TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    voided_at TEXT
);

CREATE UNIQUE INDEX idx_valuation_active
    ON valuation (account_id, asset_id, date)
    WHERE voided_at IS NULL;

CREATE TABLE audit_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at TEXT NOT NULL,
    actor TEXT NOT NULL,
    capability TEXT NOT NULL,
    level TEXT NOT NULL CHECK (level IN ('read', 'reversible', 'sensitive')),
    input TEXT NOT NULL,
    effect TEXT NOT NULL,
    reason TEXT,
    undoes_id INTEGER REFERENCES audit_log(id),
    undone_by_id INTEGER REFERENCES audit_log(id),
    restore_point TEXT
);

CREATE INDEX idx_audit_log_at ON audit_log (at);
CREATE INDEX idx_audit_log_actor ON audit_log (actor);
CREATE INDEX idx_audit_log_capability ON audit_log (capability);

CREATE TABLE idempotency_key (
    "key" TEXT NOT NULL,
    actor TEXT NOT NULL,
    capability TEXT NOT NULL,
    result TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY ("key", actor, capability)
);

CREATE TABLE api_token (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    token_hash TEXT NOT NULL UNIQUE,
    profile TEXT NOT NULL CHECK (profile IN ('full', 'unattended', 'read_only')),
    created_at TEXT NOT NULL,
    last_used_at TEXT,
    revoked_at TEXT
);

CREATE TABLE setting (
    "key" TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- ============================================================================
-- Derived tables (reproducible from source tables)
-- ============================================================================

CREATE TABLE position (
    account_id INTEGER NOT NULL REFERENCES account(id),
    asset_id INTEGER NOT NULL REFERENCES asset(id),
    quantity TEXT NOT NULL,
    quantity_approx REAL AS (CAST(quantity AS REAL)) STORED,
    PRIMARY KEY (account_id, asset_id)
);

CREATE TABLE holding (
    asset_id INTEGER NOT NULL REFERENCES asset(id),
    jurisdiction TEXT NOT NULL CHECK (jurisdiction IN ('br', 'foreign')),
    quantity TEXT NOT NULL,
    total_cost TEXT NOT NULL,
    avg_price TEXT NOT NULL,
    currency TEXT NOT NULL,
    total_cost_brl TEXT NOT NULL,
    avg_price_brl TEXT NOT NULL,
    PRIMARY KEY (asset_id, jurisdiction)
);

CREATE TABLE lot (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES account(id),
    asset_id INTEGER NOT NULL REFERENCES asset(id),
    origin_entry_id INTEGER NOT NULL REFERENCES ledger_entry(id),
    date TEXT NOT NULL,
    initial_quantity TEXT NOT NULL,
    remaining_quantity TEXT NOT NULL,
    unit_cost TEXT NOT NULL,
    unit_cost_brl TEXT NOT NULL,
    currency TEXT NOT NULL,
    terms TEXT NOT NULL DEFAULT '{}'
);

CREATE INDEX idx_lot_account_asset ON lot (account_id, asset_id);

-- ============================================================================
-- Stable query views for sql_query
-- ============================================================================

CREATE VIEW v_entry AS
SELECT
    e.id,
    e.date,
    e.settlement_date,
    e.sequence,
    e.type,
    a.id AS account_id,
    a.name AS account_name,
    i.name AS institution_name,
    a.jurisdiction,
    ast.id AS asset_id,
    ast.kind AS asset_kind,
    ast.symbol AS asset_symbol,
    ast.name AS asset_name,
    e.quantity,
    e.quantity_approx,
    e.unit_price,
    e.gross_amount,
    e.fees,
    e.tax_withheld,
    e.net_amount,
    e.net_amount_approx,
    e.currency,
    e.fx_rate,
    e.source,
    e.notes,
    e.created_by,
    e.created_at
FROM ledger_entry e
JOIN account a ON a.id = e.account_id
JOIN institution i ON i.id = a.institution_id
LEFT JOIN asset ast ON ast.id = e.asset_id
WHERE e.voided_at IS NULL;

CREATE VIEW v_position AS
SELECT
    p.account_id,
    a.name AS account_name,
    i.name AS institution_name,
    a.tracking_mode,
    a.jurisdiction,
    p.asset_id,
    ast.kind AS asset_kind,
    ast.symbol AS asset_symbol,
    ast.name AS asset_name,
    ast.currency AS asset_currency,
    ast.reserved,
    p.quantity,
    p.quantity_approx,
    h.total_cost,
    h.avg_price,
    h.total_cost_brl,
    h.avg_price_brl
FROM position p
JOIN account a ON a.id = p.account_id
JOIN institution i ON i.id = a.institution_id
JOIN asset ast ON ast.id = p.asset_id
LEFT JOIN holding h ON h.asset_id = p.asset_id AND h.jurisdiction = a.jurisdiction;
