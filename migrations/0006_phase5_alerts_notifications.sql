-- PFIP Phase 5: Routines and alerts
-- Strictly conforms to FerrousDB 0.1.0 SQL rules. Two new tables: the logical export grows to 36.

-- ============================================================================
-- Alerts (`docs/ia/rotinas.md`, "Alertas")
-- ============================================================================

-- Titles and bodies never carry currency values; amounts live only in `data` (decimal text).
CREATE TABLE alert (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN (
        'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
        'month_close', 'routine_failed', 'integrity'
    )),
    severity TEXT NOT NULL CHECK (severity IN ('info', 'attention', 'urgent')),
    group_key TEXT NOT NULL,
    subject_kind TEXT NOT NULL CHECK (subject_kind IN (
        'account', 'asset', 'position', 'class', 'month', 'routine', 'system'
    )),
    subject_ref TEXT NOT NULL,
    subject_label TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    data TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL CHECK (status IN ('open', 'seen', 'dismissed', 'resolved')),
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    seen_at TEXT,
    dismissed_at TEXT,
    resolved_at TEXT
);

-- At most one live alert (open, seen or dismissed) per condition.
CREATE UNIQUE INDEX idx_alert_live_group
    ON alert (group_key)
    WHERE status <> 'resolved';

CREATE INDEX idx_alert_status_severity
    ON alert (status, severity);

-- ============================================================================
-- Outbound notification queue (`docs/integracoes/notificacoes.md`)
-- ============================================================================

-- Holds references only, never message text. `report_id` has no foreign key: undoing
-- `report_create` deletes the report, and the dispatcher then skips the row.
CREATE TABLE notification (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    channel TEXT NOT NULL CHECK (channel IN ('telegram')),
    alert_id INTEGER REFERENCES alert(id),
    report_id INTEGER,
    severity TEXT NOT NULL CHECK (severity IN ('info', 'attention', 'urgent')),
    status TEXT NOT NULL CHECK (status IN ('pending', 'sent', 'failed', 'skipped')),
    attempts INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    next_attempt_at TEXT NOT NULL,
    sent_at TEXT,
    error TEXT
);

CREATE INDEX idx_notification_status_next
    ON notification (status, next_attempt_at);

-- ============================================================================
-- Deterministic routines of Phase 5 (limits decided by the user on 2026-12-08)
-- ============================================================================

INSERT INTO routine (name, schedule, enabled, config) VALUES
    ('stale_data_check', 'weekly sun 21:15', true, '{}'),
    ('drift_check', 'daily 20:20', true, '{"depends_on":["daily_snapshot"],"reopen_step_pp":"2"}'),
    ('maturity_check', 'weekly sun 21:30', true, '{"horizon_days":30}'),
    ('month_close_ready', 'monthly 1 08:00', true, '{}');
