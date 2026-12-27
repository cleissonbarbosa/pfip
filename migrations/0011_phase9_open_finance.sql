-- Phase 9: Open Finance through the Meu Pluggy (`fase-9-open-finance.md`, section 3.1).
--
-- No new table. The declared values use the `valuation` table of `valuation_record`. The
-- settings `pluggy_secret_registered_on` and `import.pluggy_investment_map` are written on
-- first use, like `coinbase_key_permissions` and `import.institution_map`.

-- ============================================================================
-- Positions read from an institution (section 2.6)
-- ============================================================================

ALTER TABLE wallet_reading
    MODIFY COLUMN source TEXT NOT NULL CHECK (source IN (
        'wallet_sync', 'coinbase_sync', 'pluggy_sync'
    ));
-- FERROUSDB(FDB-18): MODIFY COLUMN clears the unique flag. `wallet_reading` has no unique
-- index: `idx_wallet_reading_account_asset` is a plain index and needs no recreation.

-- ============================================================================
-- Alert of what only the person solves outside the platform (section 2.8)
-- ============================================================================

ALTER TABLE alert
    MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
        'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
        'month_close', 'routine_failed', 'integrity',
        'concentration_limit', 'fgc_limit', 'reserve_shortfall', 'sharp_drop',
        'darf_due', 'wallet_mismatch', 'batch_review', 'connection_attention'
    ));
-- FERROUSDB(FDB-18): recreate idx_alert_live_group, as in migration 0010.
DROP INDEX idx_alert_live_group;
CREATE UNIQUE INDEX idx_alert_live_group
    ON alert (group_key)
    WHERE status <> 'resolved';

-- ============================================================================
-- Routine of Phase 9 (section 2.4)
-- ============================================================================

INSERT INTO routine (name, schedule, enabled, config) VALUES
    ('pluggy_sync', 'daily 20:12', true,
     '{"overlap_days":7,"stale_days":3,"consent_warning_days":30}');
