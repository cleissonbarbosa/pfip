-- PFIP Phase 1: Consolidated net worth, market data, daily snapshots, routines, and dashboard
-- Strictly conforms to FerrousDB 0.1.0 SQL rules.

-- ============================================================================
-- Allocation classes & default asset_kind mapping
-- ============================================================================

CREATE TABLE allocation_class (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    archived BOOLEAN NOT NULL DEFAULT false
);

INSERT INTO allocation_class (code, name, sort_order, archived) VALUES
    ('caixa', 'Caixa', 10, false),
    ('caixa_dolar', 'Caixa em dólar', 20, false),
    ('renda_fixa', 'Renda fixa', 30, false),
    ('acoes_br', 'Ações Brasil', 40, false),
    ('fiis', 'FIIs', 50, false),
    ('exterior', 'Exterior', 60, false),
    ('cripto', 'Cripto', 70, false),
    ('previdencia', 'Previdência', 80, false),
    ('outros', 'Outros', 90, false);

CREATE TABLE asset_kind_class (
    asset_kind TEXT PRIMARY KEY CHECK (asset_kind IN (
        'cash', 'treasury', 'bank_bond', 'exempt_bond', 'corporate_bond',
        'fund', 'stock_br', 'fii', 'fiagro', 'etf_br', 'etf_fixed_income_br',
        'bdr', 'stock_foreign', 'etf_foreign', 'reit', 'crypto', 'stablecoin',
        'pension', 'fgts', 'trading_balance', 'real_estate', 'vehicle'
    )),
    allocation_class_id INTEGER NOT NULL REFERENCES allocation_class(id)
);

INSERT INTO asset_kind_class (asset_kind, allocation_class_id)
SELECT 'cash', id FROM allocation_class WHERE code = 'caixa'
UNION ALL SELECT 'stablecoin', id FROM allocation_class WHERE code = 'caixa_dolar'
UNION ALL SELECT 'treasury', id FROM allocation_class WHERE code = 'renda_fixa'
UNION ALL SELECT 'bank_bond', id FROM allocation_class WHERE code = 'renda_fixa'
UNION ALL SELECT 'exempt_bond', id FROM allocation_class WHERE code = 'renda_fixa'
UNION ALL SELECT 'corporate_bond', id FROM allocation_class WHERE code = 'renda_fixa'
UNION ALL SELECT 'etf_fixed_income_br', id FROM allocation_class WHERE code = 'renda_fixa'
UNION ALL SELECT 'fund', id FROM allocation_class WHERE code = 'renda_fixa'
UNION ALL SELECT 'stock_br', id FROM allocation_class WHERE code = 'acoes_br'
UNION ALL SELECT 'etf_br', id FROM allocation_class WHERE code = 'acoes_br'
UNION ALL SELECT 'fii', id FROM allocation_class WHERE code = 'fiis'
UNION ALL SELECT 'fiagro', id FROM allocation_class WHERE code = 'fiis'
UNION ALL SELECT 'bdr', id FROM allocation_class WHERE code = 'exterior'
UNION ALL SELECT 'stock_foreign', id FROM allocation_class WHERE code = 'exterior'
UNION ALL SELECT 'etf_foreign', id FROM allocation_class WHERE code = 'exterior'
UNION ALL SELECT 'reit', id FROM allocation_class WHERE code = 'exterior'
UNION ALL SELECT 'crypto', id FROM allocation_class WHERE code = 'cripto'
UNION ALL SELECT 'pension', id FROM allocation_class WHERE code = 'previdencia'
UNION ALL SELECT 'trading_balance', id FROM allocation_class WHERE code = 'outros';

ALTER TABLE asset ADD COLUMN allocation_class_id INTEGER REFERENCES allocation_class(id);

-- FERROUSDB(FDB-18): `ALTER TABLE ... ADD COLUMN` in FerrousDB 0.1.0 clears the `unique` flag
-- on existing unique indexes of the altered table. Recreate `idx_asset_kind_symbol`.
DROP INDEX idx_asset_kind_symbol;
CREATE UNIQUE INDEX idx_asset_kind_symbol ON asset (kind, symbol) WHERE symbol IS NOT NULL;

-- ============================================================================
-- Market data (source tables)
-- ============================================================================

CREATE TABLE price (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    asset_id INTEGER NOT NULL REFERENCES asset(id),
    date TEXT NOT NULL,
    close TEXT NOT NULL,
    close_approx REAL AS (CAST(close AS REAL)) STORED,
    currency TEXT NOT NULL,
    source TEXT NOT NULL,
    collected_at TEXT NOT NULL,
    suspect BOOLEAN NOT NULL DEFAULT false
);

CREATE UNIQUE INDEX idx_price_asset_date ON price (asset_id, date);
CREATE INDEX idx_price_date ON price (date);

CREATE TABLE fx_rate (
    currency TEXT NOT NULL,
    date TEXT NOT NULL,
    buy TEXT NOT NULL,
    sell TEXT NOT NULL,
    buy_approx REAL AS (CAST(buy AS REAL)) STORED,
    sell_approx REAL AS (CAST(sell AS REAL)) STORED,
    source TEXT NOT NULL,
    collected_at TEXT NOT NULL,
    PRIMARY KEY (currency, date)
);

CREATE TABLE index_value (
    index_code TEXT NOT NULL,
    date TEXT NOT NULL,
    value TEXT NOT NULL,
    value_approx REAL AS (CAST(value AS REAL)) STORED,
    source TEXT NOT NULL,
    collected_at TEXT NOT NULL,
    PRIMARY KEY (index_code, date)
);

CREATE TABLE holiday (
    calendar TEXT NOT NULL,
    date TEXT NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (calendar, date)
);

CREATE TABLE market_usage (
    source TEXT NOT NULL,
    month TEXT NOT NULL,
    calls INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (source, month)
);

-- ============================================================================
-- Daily snapshots (derived tables, reproducible from source tables)
-- ============================================================================

CREATE TABLE portfolio_snapshot (
    date TEXT PRIMARY KEY,
    net_worth_brl TEXT NOT NULL,
    net_worth_brl_approx REAL AS (CAST(net_worth_brl AS REAL)) STORED,
    investable_brl TEXT NOT NULL,
    investable_brl_approx REAL AS (CAST(investable_brl AS REAL)) STORED,
    daily_flow_brl TEXT NOT NULL DEFAULT '0',
    oldest_data TEXT,
    missing_count INTEGER NOT NULL DEFAULT 0,
    stale_count INTEGER NOT NULL DEFAULT 0,
    computed_at TEXT NOT NULL
);

CREATE TABLE snapshot_position (
    date TEXT NOT NULL REFERENCES portfolio_snapshot(date),
    account_id INTEGER NOT NULL REFERENCES account(id),
    asset_id INTEGER NOT NULL REFERENCES asset(id),
    quantity TEXT NOT NULL,
    price_used TEXT,
    price_date TEXT,
    valuation_method TEXT NOT NULL CHECK (valuation_method IN (
        'market_price', 'curve', 'fund_quota', 'declared'
    )),
    value_original TEXT,
    currency TEXT NOT NULL,
    value_brl TEXT,
    value_brl_approx REAL AS (CAST(value_brl AS REAL)) STORED,
    allocation_class_id INTEGER REFERENCES allocation_class(id),
    freshness TEXT NOT NULL CHECK (freshness IN ('fresh', 'stale', 'missing')),
    PRIMARY KEY (date, account_id, asset_id)
);

CREATE INDEX idx_snapshot_position_date ON snapshot_position (date);

-- ============================================================================
-- Deterministic routines & dashboard sessions
-- ============================================================================

CREATE TABLE routine (
    name TEXT PRIMARY KEY,
    schedule TEXT NOT NULL,
    enabled BOOLEAN NOT NULL DEFAULT true,
    config TEXT NOT NULL DEFAULT '{}',
    last_run_at TEXT,
    next_run_at TEXT
);

INSERT INTO routine (name, schedule, enabled, config) VALUES
    ('price_refresh', 'weekdays 19:30', true, '{}'),
    ('crypto_price_refresh', 'daily 20:00', true, '{}'),
    ('daily_snapshot', 'daily 20:15', true, '{"depends_on":["price_refresh","crypto_price_refresh"]}'),
    ('integrity_check', 'weekly sun 21:00', true, '{}'),
    ('backup', 'daily 20:30', true, '{}');

CREATE TABLE routine_run (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    routine TEXT NOT NULL REFERENCES routine(name),
    started_at TEXT NOT NULL,
    finished_at TEXT,
    status TEXT NOT NULL CHECK (status IN ('running', 'ok', 'error')),
    summary TEXT NOT NULL DEFAULT '{}',
    error TEXT
);

CREATE INDEX idx_routine_run_routine_started ON routine_run (routine, started_at);

CREATE TABLE dashboard_session (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    token_hash TEXT NOT NULL UNIQUE,
    created_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    revoked_at TEXT
);

CREATE TABLE dashboard_login_code (
    code_hash TEXT PRIMARY KEY,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    used_at TEXT
);

-- ============================================================================
-- Stable query views added in Phase 1
-- ============================================================================

-- FERROUSDB(FDB-17): `CREATE VIEW` in FerrousDB 0.1.0 rejects subqueries in WHERE/FROM
-- and `WITH` CTEs, so `v_price_latest` uses a `LEFT JOIN` anti-join (unique on `(asset_id, date)`).
CREATE VIEW v_price_latest AS
SELECT
    p.asset_id,
    a.symbol AS asset_symbol,
    a.name AS asset_name,
    a.kind AS asset_kind,
    p.date,
    p.close,
    p.close_approx,
    p.currency,
    p.source,
    p.collected_at,
    p.suspect
FROM price p
JOIN asset a ON a.id = p.asset_id
LEFT JOIN price p_newer
    ON p_newer.asset_id = p.asset_id AND p_newer.date > p.date
WHERE p_newer.id IS NULL;

CREATE VIEW v_networth_daily AS
SELECT
    date,
    net_worth_brl,
    net_worth_brl_approx,
    investable_brl,
    investable_brl_approx,
    daily_flow_brl,
    oldest_data,
    missing_count,
    stale_count,
    computed_at
FROM portfolio_snapshot;

CREATE VIEW v_allocation_daily AS
SELECT
    sp.date,
    sp.allocation_class_id,
    ac.code AS allocation_class_code,
    ac.name AS allocation_class_name,
    sp.account_id,
    sp.asset_id,
    sp.value_brl,
    sp.value_brl_approx,
    sp.freshness
FROM snapshot_position sp
LEFT JOIN allocation_class ac ON ac.id = sp.allocation_class_id;
