-- PFIP: stock lending fee (`lending_fee`) counts as income
-- (`docs/dominio/lancamentos.md`, "Renda"; `docs/arquitetura/banco-de-dados.md`, `v_income`).
-- Strictly conforms to FerrousDB 0.1.0 SQL rules. No new tables.

-- ============================================================================
-- Income received: valid dividend, jcp, fund_distribution, interest and lending_fee entries
-- ============================================================================

DROP VIEW v_income;

-- ============================================================================
-- The ledger accepts the new entry type
-- ============================================================================

ALTER TABLE ledger_entry
    MODIFY COLUMN type TEXT NOT NULL CHECK (type IN (
        'opening_position',
        'buy', 'sell', 'subscription', 'redemption',
        'dividend', 'jcp', 'fund_distribution', 'interest', 'lending_fee', 'amortization',
        'reward',
        'split', 'reverse_split', 'bonus_shares', 'symbol_change',
        'transfer_out', 'transfer_in', 'deposit', 'withdrawal', 'fx_conversion',
        'fee', 'tax_withheld', 'come_cotas',
        'adjustment'
    ));

-- FERROUSDB(FDB-18): `MODIFY COLUMN` clears the `unique` flag of the unique indexes of the
-- table (issue #9). Recreate them right after the change.
DROP INDEX idx_ledger_entry_order;
CREATE UNIQUE INDEX idx_ledger_entry_order
    ON ledger_entry (account_id, date, sequence);

DROP INDEX idx_ledger_entry_external_id;
CREATE UNIQUE INDEX idx_ledger_entry_external_id
    ON ledger_entry (account_id, external_id)
    WHERE external_id IS NOT NULL AND voided_at IS NULL;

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
  AND e.type IN ('dividend', 'jcp', 'fund_distribution', 'interest', 'lending_fee');
