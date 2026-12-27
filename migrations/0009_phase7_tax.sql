-- Phase 7: taxes (`docs/roadmap/especificacoes/fase-7-impostos.md`, section 3.1).

-- ============================================================================
-- Tax payments (`docs/dominio/impostos.md`, "DARF")
-- ============================================================================

-- A payment the person made, recorded by `tax_payment_record`. Source data: never
-- deleted, only voided with a reason. `period` is `YYYY-MM`. `amount` is the principal,
-- which pays the DARF of the period; `fine` and `interest` are recorded apart.
CREATE TABLE tax_payment (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    period TEXT NOT NULL,
    revenue_code TEXT NOT NULL,
    amount TEXT NOT NULL,
    amount_approx REAL AS (CAST(amount AS REAL)) STORED,
    fine TEXT,
    interest TEXT,
    paid_on TEXT NOT NULL,
    document_id INTEGER REFERENCES document (id),
    notes TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    voided_at TEXT,
    void_reason TEXT
);

CREATE INDEX idx_tax_payment_period ON tax_payment (period, revenue_code);

-- ============================================================================
-- Loss balances informed by the person (`fase-7-impostos.md`, section 2.10)
-- ============================================================================

-- The loss to offset a category starts with, for a ledger that does not go back to the
-- first sale. `period` is the first period the balance applies to: `YYYY-MM`, or `YYYY`
-- in the `foreign` category. Setting a new balance voids the one before.
CREATE TABLE tax_carryforward (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    category TEXT NOT NULL CHECK (category IN (
        'exchange_common', 'day_trade', 'fii_fiagro', 'foreign'
    )),
    period TEXT NOT NULL,
    loss TEXT NOT NULL,
    notes TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    voided_at TEXT
);

CREATE UNIQUE INDEX idx_tax_carryforward_live
    ON tax_carryforward (category)
    WHERE voided_at IS NULL;

-- ============================================================================
-- Assessment (derived)
-- ============================================================================

-- Derived: rebuilt whole with `position`, `holding` and `lot` at every reprocessing. One
-- row per period and category with an operation, tax or loss balance. The tools compute
-- from the entries; this table serves `sql_query` and the export.
CREATE TABLE tax_assessment (
    period TEXT NOT NULL,
    category TEXT NOT NULL CHECK (category IN (
        'exchange_common', 'day_trade', 'fii_fiagro', 'crypto', 'foreign'
    )),
    jurisdiction TEXT NOT NULL CHECK (jurisdiction IN ('br', 'foreign')),
    rule_set TEXT NOT NULL,
    sales_total TEXT NOT NULL,
    result TEXT NOT NULL,
    exempt_gain TEXT NOT NULL,
    loss_used TEXT NOT NULL,
    loss_balance TEXT NOT NULL,
    tax_base TEXT NOT NULL,
    tax TEXT NOT NULL,
    tax_approx REAL AS (CAST(tax AS REAL)) STORED,
    needs_review BOOLEAN NOT NULL,
    review_reasons TEXT NOT NULL DEFAULT '[]'
);

CREATE UNIQUE INDEX idx_tax_assessment_key
    ON tax_assessment (period, category, jurisdiction);

-- ============================================================================
-- DARF alert (`fase-7-impostos.md`, section 2.14)
-- ============================================================================

ALTER TABLE alert
    MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
        'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
        'month_close', 'routine_failed', 'integrity',
        'concentration_limit', 'fgc_limit', 'reserve_shortfall', 'sharp_drop',
        'darf_due'
    ));

-- FERROUSDB(FDB-18): `MODIFY COLUMN` clears the `unique` flag too (comment on issue #9).
-- Recreate the partial unique index that keeps one live alert per condition.
DROP INDEX idx_alert_live_group;
CREATE UNIQUE INDEX idx_alert_live_group
    ON alert (group_key)
    WHERE status <> 'resolved';

-- ============================================================================
-- Deterministic routines of Phase 7
-- ============================================================================

INSERT INTO routine (name, schedule, enabled, config) VALUES
    ('tax_month_assess', 'monthly 5 08:00', true, '{}'),
    ('darf_due_reminder', 'daily 09:00', true, '{"urgent_days":7}');
