-- Phase 10.2. Origin rows are appended, never replaced by later observations.
CREATE UNIQUE INDEX idx_crypto_wallet_active
    ON crypto_wallet (strategy_ref) WHERE replaced_at IS NULL;

CREATE TABLE crypto_policy (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    policy_hash TEXT NOT NULL UNIQUE,
    rules TEXT NOT NULL,
    created_at TEXT NOT NULL,
    audit_log_id INTEGER NOT NULL REFERENCES audit_log(id)
);

CREATE TABLE crypto_observation (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    event_ref TEXT NOT NULL,
    source TEXT NOT NULL,
    network TEXT NOT NULL CHECK (network IN ('solana')),
    mint TEXT NOT NULL,
    pool_ref TEXT,
    observed_at TEXT NOT NULL,
    received_at TEXT NOT NULL,
    payload TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_crypto_observation_source_event ON crypto_observation (source, event_ref);
CREATE INDEX idx_crypto_observation_asset_time ON crypto_observation (mint, received_at);
CREATE INDEX idx_crypto_observation_time ON crypto_observation (received_at);

CREATE TABLE crypto_run (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    mode TEXT NOT NULL CHECK (mode IN ('backtest', 'paper', 'live')),
    crypto_policy_id INTEGER NOT NULL REFERENCES crypto_policy(id),
    crypto_wallet_id INTEGER REFERENCES crypto_wallet(id),
    request_ref TEXT NOT NULL UNIQUE,
    starts_at TEXT NOT NULL,
    expires_at TEXT,
    parameters TEXT NOT NULL,
    created_at TEXT NOT NULL,
    CHECK ((mode = 'live' AND crypto_wallet_id IS NOT NULL AND expires_at IS NOT NULL)
        OR (mode <> 'live' AND crypto_wallet_id IS NULL))
);

CREATE TABLE crypto_decision (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    crypto_run_id INTEGER REFERENCES crypto_run(id),
    decision_ref TEXT NOT NULL UNIQUE,
    crypto_policy_id INTEGER NOT NULL REFERENCES crypto_policy(id),
    mint TEXT NOT NULL,
    decided_at TEXT NOT NULL,
    verdict TEXT NOT NULL CHECK (verdict IN ('pass', 'fail', 'unknown')),
    evidence TEXT NOT NULL,
    reasons TEXT NOT NULL
);
CREATE INDEX idx_crypto_decision_run ON crypto_decision (crypto_run_id, id);

CREATE TABLE crypto_evidence (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    crypto_decision_id INTEGER NOT NULL REFERENCES crypto_decision(id),
    crypto_observation_id INTEGER NOT NULL REFERENCES crypto_observation(id)
);
CREATE UNIQUE INDEX idx_crypto_evidence_pair ON crypto_evidence (crypto_decision_id, crypto_observation_id);

CREATE TABLE crypto_intent (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    crypto_run_id INTEGER NOT NULL REFERENCES crypto_run(id),
    crypto_decision_id INTEGER NOT NULL UNIQUE REFERENCES crypto_decision(id),
    intent_ref TEXT NOT NULL UNIQUE,
    message_hash TEXT NOT NULL,
    reserved TEXT NOT NULL,
    created_at TEXT NOT NULL,
    audit_log_id INTEGER NOT NULL REFERENCES audit_log(id)
);

CREATE TABLE crypto_event (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    crypto_run_id INTEGER NOT NULL REFERENCES crypto_run(id),
    crypto_intent_id INTEGER REFERENCES crypto_intent(id),
    event_ref TEXT NOT NULL UNIQUE,
    at TEXT NOT NULL,
    kind TEXT NOT NULL,
    details TEXT NOT NULL,
    audit_log_id INTEGER NOT NULL REFERENCES audit_log(id)
);
CREATE INDEX idx_crypto_event_run ON crypto_event (crypto_run_id, id);

CREATE TABLE crypto_posting (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    crypto_intent_id INTEGER NOT NULL REFERENCES crypto_intent(id),
    ledger_entry_id INTEGER NOT NULL UNIQUE REFERENCES ledger_entry(id),
    component_ref TEXT NOT NULL UNIQUE
);

ALTER TABLE alert
    MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
        'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
        'month_close', 'routine_failed', 'integrity',
        'concentration_limit', 'fgc_limit', 'reserve_shortfall', 'sharp_drop',
        'darf_due', 'wallet_mismatch', 'batch_review', 'connection_attention',
        'crypto_risk', 'crypto_control'
    ));
-- FERROUSDB(FDB-18): restore uniqueness after MODIFY COLUMN, as in migration 0011.
DROP INDEX idx_alert_live_group;
CREATE UNIQUE INDEX idx_alert_live_group ON alert (group_key) WHERE status <> 'resolved';

INSERT INTO routine (name, schedule, enabled, config) VALUES ('crypto_scan', 'disabled', false, '{}');
