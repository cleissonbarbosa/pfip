-- PFIP Phase 3: Allocation policy, monthly cashflow, decision journal, and reports
-- Strictly conforms to FerrousDB 0.1.0 SQL rules.

-- ============================================================================
-- Allocation policy and per-class targets
-- ============================================================================

CREATE TABLE allocation_policy (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    version INTEGER NOT NULL UNIQUE,
    status TEXT NOT NULL CHECK (status IN ('active', 'archived')),
    effective_from TEXT NOT NULL,
    rules TEXT NOT NULL DEFAULT '{}',
    text TEXT NOT NULL DEFAULT '',
    reason TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE UNIQUE INDEX idx_allocation_policy_active
    ON allocation_policy (status)
    WHERE status = 'active';

CREATE INDEX idx_allocation_policy_effective
    ON allocation_policy (effective_from);

CREATE TABLE policy_target (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    policy_id INTEGER NOT NULL REFERENCES allocation_policy(id),
    allocation_class_id INTEGER NOT NULL REFERENCES allocation_class(id),
    target_pct TEXT NOT NULL,
    band_pct TEXT NOT NULL,
    UNIQUE (policy_id, allocation_class_id)
);

CREATE INDEX idx_policy_target_policy ON policy_target (policy_id);

-- ============================================================================
-- Monthly cashflow (income + expenses only; no spending categories)
-- ============================================================================

CREATE TABLE cashflow_month (
    month TEXT PRIMARY KEY,
    income TEXT NOT NULL,
    expenses TEXT NOT NULL,
    extraordinary_income TEXT NOT NULL DEFAULT '0',
    extraordinary_expenses TEXT NOT NULL DEFAULT '0',
    notes TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

-- ============================================================================
-- Memory: Reports and Decision Journal
-- ============================================================================

CREATE TABLE report (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN (
        'monthly_close', 'risk_review', 'policy_review', 'tax_year', 'custom'
    )),
    title TEXT NOT NULL,
    period TEXT,
    body TEXT NOT NULL,
    data TEXT NOT NULL DEFAULT '{}',
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_report_kind_period ON report (kind, period);
CREATE INDEX idx_report_created_at ON report (created_at);

CREATE TABLE decision (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    date TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    context TEXT NOT NULL DEFAULT '{}',
    report_id INTEGER REFERENCES report(id),
    review_on TEXT,
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX idx_decision_date ON decision (date);
CREATE INDEX idx_decision_report ON decision (report_id);

-- ============================================================================
-- Full-text search indexes for Phase 3 memory tables
-- ============================================================================

CREATE FULLTEXT INDEX idx_fts_report_title ON report (title);
CREATE FULLTEXT INDEX idx_fts_report_body ON report (body);
CREATE FULLTEXT INDEX idx_fts_decision_title ON decision (title);
CREATE FULLTEXT INDEX idx_fts_decision_body ON decision (body);
