-- Phase 6: risk, goals, projections and "what if" scenarios
-- (`docs/roadmap/especificacoes/fase-6-risco-e-projecoes.md`, section 3.1).

-- ============================================================================
-- Goals (`docs/dominio/projecoes-e-fluxo-de-caixa.md`)
-- ============================================================================

-- `target_amount` is decimal text in today's reais, only for `amount` goals.
-- `scope` is `net_worth`, `investable` or `class:<code>`.
CREATE TABLE goal (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('amount', 'financial_independence')),
    scope TEXT NOT NULL,
    target_amount TEXT,
    currency TEXT NOT NULL DEFAULT 'BRL',
    target_date TEXT,
    priority INTEGER NOT NULL DEFAULT 0,
    params TEXT NOT NULL DEFAULT '{}',
    notes TEXT,
    status TEXT NOT NULL CHECK (status IN ('active', 'achieved', 'archived')),
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- ============================================================================
-- Stress scenarios (`docs/dominio/risco.md`, "Cenários")
-- ============================================================================

-- `shocks` is a JSON object of decimal text percentages. A scenario is deactivated,
-- never deleted.
CREATE TABLE stress_scenario (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    shocks TEXT NOT NULL,
    notes TEXT,
    builtin BOOLEAN NOT NULL DEFAULT false,
    active BOOLEAN NOT NULL DEFAULT true,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX idx_stress_scenario_name ON stress_scenario (name);

-- The examples carry no percentages: they are the user's (Q-62, decided on 2026-12-08).
-- The risk review asks for them, and until then `stress_test_run` reports them as empty.
INSERT INTO stress_scenario (name, shocks, notes, builtin, active, created_at, updated_at) VALUES
    ('Queda forte de bolsa', '{}', 'Ações e FIIs brasileiros caem; exterior cai menos.', true, true, '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z'),
    ('Disparada do dólar', '{}', 'Câmbio sobe; ações brasileiras caem.', true, true, '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z'),
    ('Queda do dólar', '{}', 'Câmbio cai.', true, true, '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z'),
    ('Alta de juros', '{}', 'Taxa sobe; FIIs e ações caem.', true, true, '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z'),
    ('Inverno cripto', '{}', 'Criptoativos caem muito.', true, true, '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z');

-- ============================================================================
-- "What if" scenarios (`docs/arquitetura/ferrousdb.md`, "Cenários (fase 6)")
-- ============================================================================

-- FERROUSDB(FDB-19): a FerrousDB branch cannot be opened as its own connection next to
-- `main`, so each scenario is a `save_copy` of the database. `storage` is the copy's file
-- name, relative to `data/scenarios/`, never an absolute path.
CREATE TABLE scenario (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    storage TEXT NOT NULL,
    base_at TEXT NOT NULL,
    notes TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    discarded_at TEXT,
    discard_reason TEXT
);

-- ============================================================================
-- Per-asset risk attribute overrides (`fase-6-risco-e-projecoes.md`, section 2.1)
-- ============================================================================

ALTER TABLE asset ADD COLUMN risk TEXT NOT NULL DEFAULT '{}';

-- FERROUSDB(FDB-18): `ALTER TABLE ... ADD COLUMN` clears the `unique` flag on existing
-- unique indexes of the altered table. Recreate `idx_asset_kind_symbol`.
DROP INDEX idx_asset_kind_symbol;
CREATE UNIQUE INDEX idx_asset_kind_symbol ON asset (kind, symbol) WHERE symbol IS NOT NULL;

-- ============================================================================
-- Risk alerts (`fase-6-risco-e-projecoes.md`, section 2.7)
-- ============================================================================

ALTER TABLE alert
    MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
        'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
        'month_close', 'routine_failed', 'integrity',
        'concentration_limit', 'fgc_limit', 'reserve_shortfall', 'sharp_drop'
    )),
    MODIFY COLUMN subject_kind TEXT NOT NULL CHECK (subject_kind IN (
        'account', 'asset', 'position', 'class', 'month', 'routine', 'system',
        'issuer', 'institution', 'portfolio'
    ));

-- FERROUSDB(FDB-18): `MODIFY COLUMN` clears the `unique` flag too (comment on issue #9).
-- Recreate the partial unique index that keeps one live alert per condition.
DROP INDEX idx_alert_live_group;
CREATE UNIQUE INDEX idx_alert_live_group
    ON alert (group_key)
    WHERE status <> 'resolved';

-- ============================================================================
-- Deterministic routine of Phase 6
-- ============================================================================

INSERT INTO routine (name, schedule, enabled, config) VALUES
    ('risk_check', 'daily 20:25', true, '{"depends_on":["daily_snapshot"]}');
