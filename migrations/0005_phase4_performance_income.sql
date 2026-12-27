-- PFIP Phase 4: Performance and income
-- Strictly conforms to FerrousDB 0.1.0 SQL rules. No new tables: the logical export keeps 34.

-- ============================================================================
-- Income lookups by entry type and date
-- ============================================================================

CREATE INDEX idx_ledger_entry_type_date
    ON ledger_entry (type, date);

-- ============================================================================
-- Income received: valid dividend, jcp, fund_distribution and interest entries
-- ============================================================================

-- The allocation class is the asset override or, without one, the default class of its kind.
CREATE VIEW v_income AS
SELECT
    e.id AS entry_id,
    e.date,
    e.type,
    e.account_id,
    acc.name AS account_name,
    acc.institution_id,
    inst.name AS institution_name,
    e.asset_id,
    a.symbol AS asset_symbol,
    a.name AS asset_name,
    a.kind AS asset_kind,
    COALESCE(a.allocation_class_id, akc.allocation_class_id) AS allocation_class_id,
    e.gross_amount,
    e.tax_withheld,
    e.net_amount,
    e.net_amount_approx,
    e.currency,
    e.fx_rate
FROM ledger_entry e
JOIN account acc ON acc.id = e.account_id
JOIN institution inst ON inst.id = acc.institution_id
LEFT JOIN asset a ON a.id = e.asset_id
LEFT JOIN asset_kind_class akc ON akc.asset_kind = a.kind
WHERE e.voided_at IS NULL
  AND e.type IN ('dividend', 'jcp', 'fund_distribution', 'interest');
