-- Phase 10.1: external funding is cumulative across all generations of the wallet.
CREATE TABLE crypto_wallet (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL UNIQUE REFERENCES account(id),
    wallet_ref TEXT NOT NULL UNIQUE,
    strategy_ref TEXT NOT NULL,
    bound_at TEXT NOT NULL,
    replaced_at TEXT
);

CREATE TABLE crypto_funding (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    crypto_wallet_id INTEGER NOT NULL REFERENCES crypto_wallet(id),
    event_ref TEXT NOT NULL UNIQUE,
    occurred_at TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('inflow', 'external_cost', 'reservation', 'release', 'quarantine')),
    amount_usd TEXT,
    basis TEXT NOT NULL,
    audit_log_id INTEGER NOT NULL REFERENCES audit_log(id),
    CHECK (kind = 'quarantine' OR amount_usd IS NOT NULL)
);
