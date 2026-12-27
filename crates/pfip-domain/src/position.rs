use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::account::{Account, Jurisdiction};
use crate::asset::{Asset, AssetKind};
use crate::error::DomainError;
use crate::ledger::{EntryType, LedgerEntry};
use crate::money::{Currency, Quantity, canonical_decimal};

/// Derived asset quantity held inside a single account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Position {
    pub account_id: i64,
    pub asset_id: i64,
    pub quantity: Quantity,
}

/// Derived average-cost holding for an asset across all accounts of a jurisdiction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Holding {
    pub asset_id: i64,
    pub jurisdiction: Jurisdiction,
    pub quantity: Quantity,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_cost: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub avg_price: Decimal,
    pub currency: Currency,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_cost_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub avg_price_brl: Decimal,
}

/// Individual fixed-income purchase lot (consumed FIFO on redemptions).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Lot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub account_id: i64,
    pub asset_id: i64,
    pub origin_entry_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    pub initial_quantity: Quantity,
    pub remaining_quantity: Quantity,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub unit_cost: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub unit_cost_brl: Decimal,
    pub currency: Currency,
    #[serde(default)]
    pub terms: Value,
}

/// Part of a fixed-income lot consumed by a redemption (oldest lot first).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConsumedLot {
    pub origin_entry_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cost: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cost_brl: Decimal,
}

/// Realized gain or loss computed for a closing entry (`sell` or `redemption`).
///
/// A sale partly matched with a purchase of the same day yields two records with the same
/// `entry_id`: the day-trade part and the common part (`docs/dominio/impostos.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RealizedGain {
    pub entry_id: i64,
    pub asset_id: i64,
    pub account_id: i64,
    pub jurisdiction: Jurisdiction,
    #[schemars(with = "String")]
    pub date: Date,
    /// `true` for the part matched with a purchase of the same asset, day and institution.
    pub day_trade: bool,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub quantity: Decimal,
    /// Gross value of this part of the sale, before costs.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sale_amount: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sale_amount_brl: Decimal,
    /// Costs of this part of the sale.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub fees: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub fees_brl: Decimal,
    /// Acquisition cost that left with this part of the sale.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cost: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub cost_brl: Decimal,
    /// Result: sale value, minus costs, minus acquisition cost.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount_brl: Decimal,
    pub currency: Currency,
    /// Fixed-income lots consumed, oldest first. Empty for average-cost assets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lots: Vec<ConsumedLot>,
}

/// Complete derived state produced by deterministically reprocessing the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct ReprocessedState {
    pub positions: Vec<Position>,
    pub holdings: Vec<Holding>,
    pub lots: Vec<Lot>,
    pub realized_gains: Vec<RealizedGain>,
}

impl ReprocessedState {
    pub fn position(&self, account_id: i64, asset_id: i64) -> Option<&Position> {
        self.positions
            .iter()
            .find(|p| p.account_id == account_id && p.asset_id == asset_id)
    }

    pub fn holding(&self, asset_id: i64, jurisdiction: Jurisdiction) -> Option<&Holding> {
        self.holdings
            .iter()
            .find(|h| h.asset_id == asset_id && h.jurisdiction == jurisdiction)
    }

    pub fn lots_for(&self, account_id: i64, asset_id: i64) -> Vec<&Lot> {
        self.lots
            .iter()
            .filter(|l| l.account_id == account_id && l.asset_id == asset_id)
            .collect()
    }

    /// The first realized-gain record of the entry. A sale split between day trade and
    /// common operation has two; use [`Self::realized_gains`] to see both.
    pub fn realized_gain(&self, entry_id: i64) -> Option<&RealizedGain> {
        self.realized_gains.iter().find(|g| g.entry_id == entry_id)
    }
}

#[derive(Debug, Clone)]
struct HoldingAcc {
    quantity: Decimal,
    total_cost: Decimal,
    total_cost_brl: Decimal,
    currency: Currency,
}

impl HoldingAcc {
    fn new(currency: Currency) -> Self {
        Self {
            quantity: Decimal::ZERO,
            total_cost: Decimal::ZERO,
            total_cost_brl: Decimal::ZERO,
            currency,
        }
    }

    fn avg_price(&self) -> Decimal {
        if self.quantity.is_zero() {
            Decimal::ZERO
        } else {
            self.total_cost / self.quantity
        }
    }

    fn avg_price_brl(&self) -> Decimal {
        if self.quantity.is_zero() {
            Decimal::ZERO
        } else {
            self.total_cost_brl / self.quantity
        }
    }

    fn add_cost(&mut self, qty: Decimal, cost: Decimal, cost_brl: Decimal) {
        self.quantity += qty;
        self.total_cost += cost;
        self.total_cost_brl += cost_brl;
    }

    fn remove_proportional_cost(&mut self, qty: Decimal) -> (Decimal, Decimal) {
        if self.quantity.is_zero() {
            return (Decimal::ZERO, Decimal::ZERO);
        }
        let (removed, removed_brl) = if qty >= self.quantity {
            (self.total_cost, self.total_cost_brl)
        } else {
            (qty * self.avg_price(), qty * self.avg_price_brl())
        };
        self.quantity -= qty;
        if self.quantity.is_zero() {
            self.total_cost = Decimal::ZERO;
            self.total_cost_brl = Decimal::ZERO;
        } else {
            self.total_cost = (self.total_cost - removed).max(Decimal::ZERO);
            self.total_cost_brl = (self.total_cost_brl - removed_brl).max(Decimal::ZERO);
        }
        (removed, removed_brl)
    }
}

fn to_brl(
    amount: Decimal,
    currency: &Currency,
    fx_rate: Option<Decimal>,
) -> Result<Decimal, DomainError> {
    if currency.is_brl() {
        return Ok(amount);
    }
    let rate = fx_rate.ok_or_else(|| {
        DomainError::validation(
            "fx_rate",
            format!("Lançamento em moeda estrangeira ({currency}) exige taxa de câmbio PTAX."),
            "Informe a taxa PTAX da data do lançamento.",
        )
    })?;
    amount.checked_mul(rate).ok_or_else(|| {
        DomainError::validation(
            "fx_rate",
            "Estouro aritmético na conversão cambial.",
            "Verifique os valores e a taxa de câmbio informados.",
        )
    })
}

fn insufficient_position_error(
    asset_id: i64,
    entry_date: Date,
    requested: Decimal,
    available: Decimal,
) -> DomainError {
    DomainError::insufficient_position(
        format!(
            "A operação de {} unidades do ativo {} em {} deixaria a posição negativa: havia {}.",
            canonical_decimal(requested),
            asset_id,
            entry_date,
            canonical_decimal(available)
        ),
        "Verifique se falta uma compra anterior ou se a quantidade está correta.",
    )
}

fn get_asset(assets: &BTreeMap<i64, Asset>, asset_id: i64) -> Result<&Asset, DomainError> {
    assets
        .get(&asset_id)
        .ok_or_else(|| DomainError::not_found(format!("Ativo {asset_id} não encontrado.")))
}

fn debit_position(
    positions: &mut BTreeMap<(i64, i64), Decimal>,
    account_id: i64,
    asset_id: i64,
    qty: Decimal,
    entry_date: Date,
) -> Result<(), DomainError> {
    let pos_entry = positions.entry((account_id, asset_id)).or_default();
    if qty > *pos_entry {
        return Err(insufficient_position_error(
            asset_id, entry_date, qty, *pos_entry,
        ));
    }
    *pos_entry -= qty;
    Ok(())
}

fn consume_lots_fifo(
    lots: &mut [Lot],
    account_id: i64,
    asset_id: i64,
    qty: Decimal,
) -> Vec<ConsumedLot> {
    let mut remaining_to_consume = qty;
    let mut consumed = Vec::new();

    for lot in lots.iter_mut() {
        if remaining_to_consume.is_zero() {
            break;
        }
        if lot.account_id != account_id
            || lot.asset_id != asset_id
            || lot.remaining_quantity.is_zero()
        {
            continue;
        }
        let take = remaining_to_consume.min(lot.remaining_quantity.value());
        lot.remaining_quantity = Quantity::new(lot.remaining_quantity.value() - take);
        consumed.push(ConsumedLot {
            origin_entry_id: lot.origin_entry_id,
            date: lot.date,
            quantity: take,
            cost: take * lot.unit_cost,
            cost_brl: take * lot.unit_cost_brl,
        });
        remaining_to_consume -= take;
    }

    consumed
}

/// Asset kinds whose same-day purchases and sales are matched as day trade.
fn is_day_trade_kind(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::StockBr | AssetKind::EtfBr | AssetKind::Bdr | AssetKind::Fii | AssetKind::Fiagro
    )
}

/// Gross value and costs of a trade entry, in the entry currency.
fn trade_amounts(entry: &LedgerEntry) -> (Decimal, Decimal, Decimal) {
    let qty = entry.quantity.unwrap_or(Decimal::ZERO);
    let gross = entry
        .gross_amount
        .unwrap_or_else(|| qty * entry.unit_price.unwrap_or(Decimal::ZERO));
    let fees = entry.fees.unwrap_or(Decimal::ZERO);
    (qty, gross, fees)
}

/// The share of `amount` that belongs to `part` out of `whole` units.
fn pro_rata(amount: Decimal, part: Decimal, whole: Decimal) -> Decimal {
    if part == whole || whole.is_zero() {
        amount
    } else {
        amount * part / whole
    }
}

/// Day-trade part of one sale: the matched quantity and the cost of the matched purchases.
#[derive(Debug, Clone, Default)]
struct MatchedSale {
    quantity: Decimal,
    cost: Decimal,
    cost_brl: Decimal,
}

/// Result of matching the purchases and sales of each asset, day and institution.
#[derive(Debug, Default)]
struct DayTradePlan {
    /// Matched quantity of each purchase entry.
    buys: BTreeMap<i64, Decimal>,
    /// Matched part of each sale entry.
    sells: BTreeMap<i64, MatchedSale>,
}

struct DayBuy {
    entry_id: i64,
    remaining: Decimal,
    unit_cost: Decimal,
    unit_cost_brl: Decimal,
}

/// Matches the first purchase of the day with the first sale of the day, and so on, up to
/// the smaller of the two quantities (IN RFB 1.585/2015, art. 65, paragraph 3). `ordered`
/// is already in `(date, sequence)` order.
fn plan_day_trades(
    ordered: &[&LedgerEntry],
    accounts: &BTreeMap<i64, Account>,
    assets: &BTreeMap<i64, Asset>,
) -> Result<DayTradePlan, DomainError> {
    type DayKey = (i64, i64, Date);
    let mut buys: BTreeMap<DayKey, Vec<DayBuy>> = BTreeMap::new();
    let mut sells: BTreeMap<DayKey, Vec<(i64, Decimal)>> = BTreeMap::new();

    for entry in ordered {
        if !matches!(entry.entry_type, EntryType::Buy | EntryType::Sell) {
            continue;
        }
        let (Some(asset_id), Some(account)) = (entry.asset_id, accounts.get(&entry.account_id))
        else {
            continue;
        };
        let Some(asset) = assets.get(&asset_id) else {
            continue;
        };
        if account.jurisdiction != Jurisdiction::Br || !is_day_trade_kind(asset.kind) {
            continue;
        }
        let (qty, gross, fees) = trade_amounts(entry);
        if qty <= Decimal::ZERO {
            continue;
        }
        let key = (account.institution_id, asset_id, entry.date);
        if entry.entry_type == EntryType::Buy {
            let cost = gross + fees;
            let cost_brl = to_brl(cost, &entry.currency, entry.fx_rate)?;
            buys.entry(key).or_default().push(DayBuy {
                entry_id: entry.id,
                remaining: qty,
                unit_cost: cost / qty,
                unit_cost_brl: cost_brl / qty,
            });
        } else {
            sells.entry(key).or_default().push((entry.id, qty));
        }
    }

    let mut plan = DayTradePlan::default();
    for (key, day_sells) in sells {
        let Some(day_buys) = buys.get_mut(&key) else {
            continue;
        };
        let mut next_buy = 0;
        for (sell_id, sell_qty) in day_sells {
            let mut to_match = sell_qty;
            let mut matched = MatchedSale::default();
            while to_match > Decimal::ZERO && next_buy < day_buys.len() {
                let buy = &mut day_buys[next_buy];
                let take = to_match.min(buy.remaining);
                buy.remaining -= take;
                to_match -= take;
                matched.quantity += take;
                matched.cost += take * buy.unit_cost;
                matched.cost_brl += take * buy.unit_cost_brl;
                *plan.buys.entry(buy.entry_id).or_default() += take;
                if buy.remaining.is_zero() {
                    next_buy += 1;
                }
            }
            if matched.quantity > Decimal::ZERO {
                plan.sells.insert(sell_id, matched);
            }
        }
    }
    Ok(plan)
}

/// Reprocesses all non-voided ledger entries (optionally filtered to `date <= as_of`)
/// in deterministic `(date, sequence, id)` order to derive positions, holdings,
/// fixed-income lots, and realized gains.
pub fn reprocess_ledger(
    entries: &[LedgerEntry],
    accounts: &BTreeMap<i64, Account>,
    assets: &BTreeMap<i64, Asset>,
    as_of: Option<Date>,
) -> Result<ReprocessedState, DomainError> {
    let mut ordered: Vec<&LedgerEntry> = entries
        .iter()
        .filter(|e| !e.is_voided())
        .filter(|e| as_of.is_none_or(|cutoff| e.date <= cutoff))
        .collect();

    ordered.sort_by_key(|e| (e.date, e.sequence, e.related_entry_id.is_some(), e.id));

    let day_trades = plan_day_trades(&ordered, accounts, assets)?;

    let mut positions: BTreeMap<(i64, i64), Decimal> = BTreeMap::new();
    let mut holdings: BTreeMap<(i64, Jurisdiction), HoldingAcc> = BTreeMap::new();
    let mut lots: Vec<Lot> = Vec::new();
    let mut realized_gains: Vec<RealizedGain> = Vec::new();
    let mut pending_cost_transfers: BTreeMap<i64, (Decimal, Decimal, Currency)> = BTreeMap::new();

    for entry in ordered {
        let account = accounts.get(&entry.account_id).ok_or_else(|| {
            DomainError::not_found(format!(
                "Conta {} referenciada pelo lançamento {} não encontrada.",
                entry.account_id, entry.id
            ))
        })?;
        let jurisdiction = account.jurisdiction;

        match entry.entry_type {
            EntryType::OpeningPosition | EntryType::Buy | EntryType::Subscription => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let asset = get_asset(assets, asset_id)?;
                let qty = entry.quantity.unwrap_or(Decimal::ZERO);
                let gross = entry
                    .gross_amount
                    .unwrap_or_else(|| qty * entry.unit_price.unwrap_or(Decimal::ZERO));
                let fees = entry.fees.unwrap_or(Decimal::ZERO);
                let cost = gross + fees;
                let cost_brl = to_brl(cost, &entry.currency, entry.fx_rate)?;

                *positions.entry((entry.account_id, asset_id)).or_default() += qty;
                // The part matched with a sale of the same day is day trade and stays out
                // of the average price.
                let matched = day_trades
                    .buys
                    .get(&entry.id)
                    .copied()
                    .unwrap_or(Decimal::ZERO);
                let kept = qty - matched;
                holdings
                    .entry((asset_id, jurisdiction))
                    .or_insert_with(|| HoldingAcc::new(asset.currency.clone()))
                    .add_cost(
                        kept,
                        pro_rata(cost, kept, qty),
                        pro_rata(cost_brl, kept, qty),
                    );

                if asset.kind.is_fixed_income_lot() && qty > Decimal::ZERO {
                    lots.push(Lot {
                        id: None,
                        account_id: entry.account_id,
                        asset_id,
                        origin_entry_id: entry.id,
                        date: entry.date,
                        initial_quantity: Quantity::new(qty),
                        remaining_quantity: Quantity::new(qty),
                        unit_cost: cost / qty,
                        unit_cost_brl: cost_brl / qty,
                        currency: entry.currency.clone(),
                        terms: asset.terms.clone(),
                    });
                }
            }
            EntryType::Sell | EntryType::Redemption => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let asset = get_asset(assets, asset_id)?;
                let (qty, gross, fees) = trade_amounts(entry);
                debit_position(&mut positions, entry.account_id, asset_id, qty, entry.date)?;

                let gross_brl = to_brl(gross, &entry.currency, entry.fx_rate)?;
                let fees_brl = to_brl(fees, &entry.currency, entry.fx_rate)?;

                let holding = holdings
                    .entry((asset_id, jurisdiction))
                    .or_insert_with(|| HoldingAcc::new(asset.currency.clone()));

                // Day-trade part: matched with purchases of the same day, at their cost.
                let matched = day_trades.sells.get(&entry.id);
                let matched_qty = matched.map(|m| m.quantity).unwrap_or(Decimal::ZERO);
                let common_qty = qty - matched_qty;
                let (dt_sale, dt_sale_brl, dt_fees, dt_fees_brl) = (
                    pro_rata(gross, matched_qty, qty),
                    pro_rata(gross_brl, matched_qty, qty),
                    pro_rata(fees, matched_qty, qty),
                    pro_rata(fees_brl, matched_qty, qty),
                );
                if let Some(matched) = matched {
                    realized_gains.push(RealizedGain {
                        entry_id: entry.id,
                        asset_id,
                        account_id: entry.account_id,
                        jurisdiction,
                        date: entry.date,
                        day_trade: true,
                        quantity: matched_qty,
                        sale_amount: dt_sale,
                        sale_amount_brl: dt_sale_brl,
                        fees: dt_fees,
                        fees_brl: dt_fees_brl,
                        cost: matched.cost,
                        cost_brl: matched.cost_brl,
                        amount: dt_sale - dt_fees - matched.cost,
                        amount_brl: dt_sale_brl - dt_fees_brl - matched.cost_brl,
                        currency: entry.currency.clone(),
                        lots: Vec::new(),
                    });
                    if common_qty.is_zero() {
                        continue;
                    }
                }

                // Common part: leaves by the fixed-income lots or by the average price.
                let (cost_removed, cost_removed_brl, consumed_lots) =
                    if asset.kind.is_fixed_income_lot() {
                        let consumed =
                            consume_lots_fifo(&mut lots, entry.account_id, asset_id, common_qty);
                        let lot_cost: Decimal = consumed.iter().map(|l| l.cost).sum();
                        let lot_cost_brl: Decimal = consumed.iter().map(|l| l.cost_brl).sum();
                        holding.quantity -= common_qty;
                        if holding.quantity.is_zero() {
                            holding.total_cost = Decimal::ZERO;
                            holding.total_cost_brl = Decimal::ZERO;
                        } else {
                            holding.total_cost = (holding.total_cost - lot_cost).max(Decimal::ZERO);
                            holding.total_cost_brl =
                                (holding.total_cost_brl - lot_cost_brl).max(Decimal::ZERO);
                        }
                        (lot_cost, lot_cost_brl, consumed)
                    } else {
                        if common_qty > holding.quantity {
                            return Err(insufficient_position_error(
                                asset_id,
                                entry.date,
                                common_qty,
                                holding.quantity,
                            ));
                        }
                        let (cost, cost_brl) = holding.remove_proportional_cost(common_qty);
                        (cost, cost_brl, Vec::new())
                    };

                let (sale, sale_brl, sale_fees, sale_fees_brl) = (
                    gross - dt_sale,
                    gross_brl - dt_sale_brl,
                    fees - dt_fees,
                    fees_brl - dt_fees_brl,
                );
                realized_gains.push(RealizedGain {
                    entry_id: entry.id,
                    asset_id,
                    account_id: entry.account_id,
                    jurisdiction,
                    date: entry.date,
                    day_trade: false,
                    quantity: common_qty,
                    sale_amount: sale,
                    sale_amount_brl: sale_brl,
                    fees: sale_fees,
                    fees_brl: sale_fees_brl,
                    cost: cost_removed,
                    cost_brl: cost_removed_brl,
                    amount: sale - sale_fees - cost_removed,
                    amount_brl: sale_brl - sale_fees_brl - cost_removed_brl,
                    currency: entry.currency.clone(),
                    lots: consumed_lots,
                });
            }
            EntryType::Amortization => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let asset = get_asset(assets, asset_id)?;
                let amort = entry.gross_amount.unwrap_or(entry.net_amount);
                let amort_brl = to_brl(amort, &entry.currency, entry.fx_rate)?;
                let holding = holdings
                    .entry((asset_id, jurisdiction))
                    .or_insert_with(|| HoldingAcc::new(asset.currency.clone()));
                holding.total_cost = (holding.total_cost - amort).max(Decimal::ZERO);
                holding.total_cost_brl = (holding.total_cost_brl - amort_brl).max(Decimal::ZERO);
            }
            EntryType::Reward | EntryType::BonusShares => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let asset = get_asset(assets, asset_id)?;
                let qty = entry.quantity.unwrap_or(Decimal::ZERO);
                let cost = entry
                    .gross_amount
                    .unwrap_or_else(|| qty * entry.unit_price.unwrap_or(Decimal::ZERO));
                let cost_brl = to_brl(cost, &entry.currency, entry.fx_rate)?;

                *positions.entry((entry.account_id, asset_id)).or_default() += qty;
                holdings
                    .entry((asset_id, jurisdiction))
                    .or_insert_with(|| HoldingAcc::new(asset.currency.clone()))
                    .add_cost(qty, cost, cost_brl);
            }
            EntryType::Split => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let factor = entry.quantity.unwrap_or(Decimal::ONE);
                if factor <= Decimal::ZERO {
                    return Err(DomainError::validation(
                        "quantity",
                        "O fator de desdobramento deve ser maior que zero.",
                        "Informe um fator positivo em quantity.",
                    ));
                }
                let pos_entry = positions.entry((entry.account_id, asset_id)).or_default();
                let new_qty = *pos_entry * factor;
                let delta = new_qty - *pos_entry;
                *pos_entry = new_qty;

                if let Some(holding) = holdings.get_mut(&(asset_id, jurisdiction)) {
                    holding.quantity += delta;
                }
            }
            EntryType::ReverseSplit => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let factor = entry.quantity.unwrap_or(Decimal::ONE);
                if factor <= Decimal::ZERO {
                    return Err(DomainError::validation(
                        "quantity",
                        "O fator de grupamento deve ser maior que zero.",
                        "Informe um fator positivo em quantity.",
                    ));
                }
                let pos_entry = positions.entry((entry.account_id, asset_id)).or_default();
                let new_qty = *pos_entry / factor;
                let delta = *pos_entry - new_qty;
                *pos_entry = new_qty;

                if let Some(holding) = holdings.get_mut(&(asset_id, jurisdiction)) {
                    holding.quantity -= delta;
                }
            }
            EntryType::ComeCotas => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let qty = entry.quantity.unwrap_or(Decimal::ZERO);
                debit_position(&mut positions, entry.account_id, asset_id, qty, entry.date)?;
                if let Some(holding) = holdings.get_mut(&(asset_id, jurisdiction)) {
                    holding.quantity -= qty;
                }
            }
            EntryType::TransferOut => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let qty = entry.quantity.unwrap_or(Decimal::ZERO);
                debit_position(&mut positions, entry.account_id, asset_id, qty, entry.date)?;

                let counterpart_jurisdiction = entry
                    .counterpart_account_id
                    .and_then(|cid| accounts.get(&cid))
                    .map(|a| a.jurisdiction)
                    .unwrap_or(jurisdiction);

                if counterpart_jurisdiction != jurisdiction
                    && let Some(holding) = holdings.get_mut(&(asset_id, jurisdiction))
                {
                    let (cost, cost_brl) = holding.remove_proportional_cost(qty);
                    pending_cost_transfers
                        .insert(entry.id, (cost, cost_brl, holding.currency.clone()));
                }
            }
            EntryType::TransferIn => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let qty = entry.quantity.unwrap_or(Decimal::ZERO);
                *positions.entry((entry.account_id, asset_id)).or_default() += qty;

                let counterpart_jurisdiction = entry
                    .counterpart_account_id
                    .and_then(|cid| accounts.get(&cid))
                    .map(|a| a.jurisdiction)
                    .unwrap_or(jurisdiction);

                if counterpart_jurisdiction != jurisdiction
                    && let Some(origin_id) = entry.related_entry_id
                    && let Some((cost, cost_brl, currency)) =
                        pending_cost_transfers.remove(&origin_id)
                {
                    holdings
                        .entry((asset_id, jurisdiction))
                        .or_insert_with(|| HoldingAcc::new(currency))
                        .add_cost(qty, cost, cost_brl);
                }
            }
            EntryType::SymbolChange => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let asset = get_asset(assets, asset_id)?;
                let qty = entry.quantity.unwrap_or(Decimal::ZERO);

                if let Some(origin_id) = entry.related_entry_id {
                    // Incoming leg: credit new asset with transferred cost basis.
                    *positions.entry((entry.account_id, asset_id)).or_default() += qty;
                    let (cost, cost_brl, currency) = pending_cost_transfers
                        .remove(&origin_id)
                        .unwrap_or((Decimal::ZERO, Decimal::ZERO, asset.currency.clone()));
                    holdings
                        .entry((asset_id, jurisdiction))
                        .or_insert_with(|| HoldingAcc::new(currency))
                        .add_cost(qty, cost, cost_brl);
                } else {
                    // Outgoing leg: debit old asset and stash proportional cost basis.
                    debit_position(&mut positions, entry.account_id, asset_id, qty, entry.date)?;
                    let holding = holdings
                        .entry((asset_id, jurisdiction))
                        .or_insert_with(|| HoldingAcc::new(asset.currency.clone()));
                    let (cost, cost_brl) = holding.remove_proportional_cost(qty);
                    pending_cost_transfers
                        .insert(entry.id, (cost, cost_brl, holding.currency.clone()));
                }
            }
            EntryType::Adjustment => {
                let Some(asset_id) = entry.asset_id else {
                    continue;
                };
                let asset = get_asset(assets, asset_id)?;
                let qty_delta = entry.quantity.unwrap_or(Decimal::ZERO);
                let pos_entry = positions.entry((entry.account_id, asset_id)).or_default();
                let new_pos = *pos_entry + qty_delta;
                if new_pos < Decimal::ZERO {
                    return Err(insufficient_position_error(
                        asset_id,
                        entry.date,
                        qty_delta.abs(),
                        *pos_entry,
                    ));
                }
                *pos_entry = new_pos;

                let holding = holdings
                    .entry((asset_id, jurisdiction))
                    .or_insert_with(|| HoldingAcc::new(asset.currency.clone()));
                holding.quantity += qty_delta;
                let cost_delta = entry.gross_amount.unwrap_or(entry.net_amount);
                if !cost_delta.is_zero() {
                    let cost_delta_brl = to_brl(cost_delta, &entry.currency, entry.fx_rate)?;
                    holding.total_cost = (holding.total_cost + cost_delta).max(Decimal::ZERO);
                    holding.total_cost_brl =
                        (holding.total_cost_brl + cost_delta_brl).max(Decimal::ZERO);
                }
                if holding.quantity.is_zero() {
                    holding.total_cost = Decimal::ZERO;
                    holding.total_cost_brl = Decimal::ZERO;
                }
            }
            EntryType::Fee => {
                // A network fee paid in the asset itself (`fase-8-conexoes-automaticas.md`,
                // section 2.5): fewer units, the same average price, and no sale. A fee in
                // money, or with a quantity on another kind of asset (never accepted by the
                // validation), changes no position.
                let (Some(asset_id), Some(qty)) = (entry.asset_id, entry.quantity) else {
                    continue;
                };
                let asset = get_asset(assets, asset_id)?;
                if !asset.kind.accepts_fee_in_kind() || qty <= Decimal::ZERO {
                    continue;
                }
                debit_position(&mut positions, entry.account_id, asset_id, qty, entry.date)?;
                if let Some(holding) = holdings.get_mut(&(asset_id, jurisdiction)) {
                    holding.remove_proportional_cost(qty);
                }
            }
            EntryType::Dividend
            | EntryType::Jcp
            | EntryType::FundDistribution
            | EntryType::Interest
            | EntryType::LendingFee
            | EntryType::Deposit
            | EntryType::Withdrawal
            | EntryType::FxConversion
            | EntryType::TaxWithheld => {}
        }
    }

    let out_positions = positions
        .into_iter()
        .map(|((account_id, asset_id), qty)| Position {
            account_id,
            asset_id,
            quantity: Quantity::new(qty),
        })
        .collect();

    let out_holdings = holdings
        .into_iter()
        .map(|((asset_id, jurisdiction), acc)| {
            let avg_price = acc.avg_price();
            let avg_price_brl = acc.avg_price_brl();
            Holding {
                asset_id,
                jurisdiction,
                quantity: Quantity::new(acc.quantity),
                total_cost: acc.total_cost,
                avg_price,
                currency: acc.currency,
                total_cost_brl: acc.total_cost_brl,
                avg_price_brl,
            }
        })
        .collect();

    realized_gains.sort_by_key(|g| (g.entry_id, !g.day_trade));

    Ok(ReprocessedState {
        positions: out_positions,
        holdings: out_holdings,
        lots,
        realized_gains,
    })
}
