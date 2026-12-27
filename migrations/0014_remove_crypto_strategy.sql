-- Removes the crypto strategy of phases 10 and 11: radar, lab, budget, sessions and the
-- simulation agent (ADR 0032). Migrations 0012 and 0013 stay, so that older databases can
-- still reach this version. The audit log keeps every record it already has.
--
-- Rows that point to the removed tables or alert kinds go first, then the tables, from the
-- dependents to the ones they reference.

-- Alerts of the removed kinds, and the failures of the removed scanner. Their
-- notifications were deleted by id just before this script (FERROUSDB(FDB-21)).
DELETE FROM alert
    WHERE kind = 'crypto_risk' OR kind = 'crypto_control'
       OR group_key = 'routine_failed:crypto_scan';

ALTER TABLE alert
    MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
        'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
        'month_close', 'routine_failed', 'integrity',
        'concentration_limit', 'fgc_limit', 'reserve_shortfall', 'sharp_drop',
        'darf_due', 'wallet_mismatch', 'batch_review', 'connection_attention'
    ));
-- FERROUSDB(FDB-18): restore uniqueness after MODIFY COLUMN, as in migration 0011.
DROP INDEX idx_alert_live_group;
CREATE UNIQUE INDEX idx_alert_live_group ON alert (group_key) WHERE status <> 'resolved';

-- The scanner routine and its runs, the strategy preferences, the radar's provider
-- quotas and the replay keys of the removed tools (no remaining tool starts with crypto).
DELETE FROM routine_run WHERE routine = 'crypto_scan';
DELETE FROM routine WHERE name = 'crypto_scan';
DELETE FROM setting WHERE "key" LIKE 'crypto.%';
DELETE FROM market_usage
    WHERE source IN ('crypto_jupiter', 'crypto_dex', 'crypto_rpc', 'crypto_x', 'crypto_rugcheck');
DELETE FROM idempotency_key WHERE capability LIKE 'crypto%';

-- Tokens the dashboard created for the removed agent. Revoked, not deleted.
UPDATE api_token SET revoked_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
    WHERE name LIKE 'agente-simulacao-auto%' AND revoked_at IS NULL;

DROP TABLE crypto_posting;
DROP TABLE crypto_event;
DROP TABLE crypto_intent;
DROP TABLE crypto_evidence;
DROP TABLE crypto_decision;
DROP TABLE crypto_run;
DROP TABLE crypto_observation;
DROP TABLE crypto_policy;
DROP TABLE crypto_funding;
DROP TABLE crypto_wallet;
