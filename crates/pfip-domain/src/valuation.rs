use std::collections::BTreeMap;

use jiff::civil::Date;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::account::{Account, AccountStatus, Jurisdiction, TrackingMode};
use crate::asset::{Asset, ValuationMethod};
use crate::calendar::BusinessCalendar;
use crate::curve::{evaluate_lot_on_curve, parse_bond_terms};
use crate::market::{FxRate, IndexValue, Price, resolve_ptax_sell};
use crate::money::{Currency, Money, Quantity};
use crate::position::{Holding, Lot, Position};

/// Source of a declared valuation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValuationSource {
    Statement,
    Manual,
    Appraisal,
    ReferenceTable,
}

/// Declared valuation of a position on a specific civil date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Valuation {
    pub id: i64,
    pub account_id: i64,
    pub asset_id: i64,
    #[schemars(with = "String")]
    pub date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
    pub currency: Currency,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub fx_rate: Option<Decimal>,
    pub source: ValuationSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub created_by: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voided_at: Option<String>,
}

impl Valuation {
    pub fn is_voided(&self) -> bool {
        self.voided_at.is_some()
    }
}

/// Freshness state of a position's valuation relative to `as_of`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FreshnessStatus {
    Fresh,
    Stale,
    Missing,
}

/// Evaluated position with monetary value, BRL conversion, cost basis, and freshness metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PositionValuation {
    pub account_id: i64,
    pub asset_id: i64,
    pub quantity: Quantity,
    pub method: ValuationMethod,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Money>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub value_brl: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub data_date: Option<Date>,
    pub freshness: FreshnessStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_days: Option<i64>,
    pub threshold_days: i32,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub total_cost_brl: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub avg_price_brl: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub unrealized_gain_brl: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub price_used: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_reason: Option<String>,
}

/// Evaluates active positions (and declared-only positions with valuations) as of `as_of`,
/// resolving the latest non-voided valuation `<= as_of`, converting to BRL, computing
/// unrealized gain against holdings, and classifying freshness (`Fresh`, `Stale`, `Missing`).
pub fn evaluate_positions(
    positions: &[Position],
    holdings: &[Holding],
    valuations: &[Valuation],
    accounts: &BTreeMap<i64, Account>,
    assets: &BTreeMap<i64, Asset>,
    as_of: Date,
) -> Vec<PositionValuation> {
    let mut latest_valuations: BTreeMap<(i64, i64), &Valuation> = BTreeMap::new();
    for val in valuations {
        if val.is_voided() || val.date > as_of {
            continue;
        }
        let key = (val.account_id, val.asset_id);
        match latest_valuations.get(&key) {
            Some(existing) if (existing.date, existing.id) >= (val.date, val.id) => {}
            _ => {
                latest_valuations.insert(key, val);
            }
        }
    }

    let holdings_map: BTreeMap<(i64, Jurisdiction), &Holding> = holdings
        .iter()
        .map(|h| ((h.asset_id, h.jurisdiction), h))
        .collect();

    let mut known_positions: BTreeMap<(i64, i64), Quantity> = BTreeMap::new();
    let mut active_targets: BTreeMap<(i64, i64), Quantity> = BTreeMap::new();

    for pos in positions {
        let key = (pos.account_id, pos.asset_id);
        known_positions.insert(key, pos.quantity);
        if pos.quantity.is_positive() {
            active_targets.insert(key, pos.quantity);
        }
    }

    // Include declared-only assets (e.g. cash or balance-mode synthetic assets) that have
    // a valuation on or before `as_of` even without ledger positions.
    for &(account_id, asset_id) in latest_valuations.keys() {
        let key = (account_id, asset_id);
        if known_positions.contains_key(&key) {
            continue;
        }
        let Some(account) = accounts.get(&account_id) else {
            continue;
        };
        let Some(asset) = assets.get(&asset_id) else {
            continue;
        };
        if account.status == AccountStatus::Active
            && (asset.kind.valuation_method() == ValuationMethod::Declared
                || account.tracking_mode == TrackingMode::Balance)
        {
            active_targets.insert(key, Quantity::new(Decimal::ONE));
        }
    }

    let mut results = Vec::with_capacity(active_targets.len());

    for ((account_id, asset_id), quantity) in active_targets {
        let (Some(account), Some(asset)) = (accounts.get(&account_id), assets.get(&asset_id))
        else {
            continue;
        };

        let threshold_days = asset.kind.default_staleness_days();
        let holding = holdings_map.get(&(asset_id, account.jurisdiction)).copied();
        let avg_price_brl = holding.map(|h| h.avg_price_brl);
        let total_cost_brl = holding.map(|h| quantity.value() * h.avg_price_brl);

        let valuation_opt = latest_valuations.get(&(account_id, asset_id)).copied();
        let resolved = valuation_opt.and_then(|val| {
            let val_brl = if val.currency.is_brl() {
                Some(val.amount)
            } else {
                val.fx_rate.and_then(|rate| val.amount.checked_mul(rate))
            }?;
            Some((val, val_brl))
        });

        match resolved {
            Some((val, val_brl)) => {
                let age_days = i64::from(
                    val.date
                        .until(as_of)
                        .map(|span| span.get_days())
                        .unwrap_or(0),
                );
                let freshness = if age_days > i64::from(threshold_days) {
                    FreshnessStatus::Stale
                } else {
                    FreshnessStatus::Fresh
                };
                let unrealized_gain_brl = total_cost_brl.map(|cost| val_brl - cost);

                results.push(PositionValuation {
                    account_id,
                    asset_id,
                    quantity,
                    method: ValuationMethod::Declared,
                    value: Some(Money::new(val.amount, val.currency.clone())),
                    value_brl: Some(val_brl),
                    data_date: Some(val.date),
                    freshness,
                    age_days: Some(age_days),
                    threshold_days,
                    total_cost_brl,
                    avg_price_brl,
                    unrealized_gain_brl,
                    price_used: None,
                    missing_reason: None,
                });
            }
            None => {
                results.push(PositionValuation {
                    account_id,
                    asset_id,
                    quantity,
                    method: asset.kind.valuation_method(),
                    value: None,
                    value_brl: None,
                    data_date: None,
                    freshness: FreshnessStatus::Missing,
                    age_days: None,
                    threshold_days,
                    total_cost_brl,
                    avg_price_brl,
                    unrealized_gain_brl: None,
                    price_used: None,
                    missing_reason: None,
                });
            }
        }
    }

    results
}

/// Complete market and portfolio inputs for Phase 1 valuation across all 4 methods
/// (`market_price`, `curve`, `fund_quota`, `declared`) with PTAX currency conversion.
pub struct MarketEvaluationInput<'a> {
    pub positions: &'a [Position],
    pub holdings: &'a [Holding],
    pub lots: &'a [Lot],
    pub valuations: &'a [Valuation],
    pub prices: &'a [Price],
    pub fx_rates: &'a [FxRate],
    pub indices: &'a [IndexValue],
    pub accounts: &'a BTreeMap<i64, Account>,
    pub assets: &'a BTreeMap<i64, Asset>,
    pub calendar: &'a BusinessCalendar,
    pub as_of: Date,
}

fn convert_to_brl(
    amount: Decimal,
    currency: &Currency,
    explicit_fx: Option<Decimal>,
    data_date: Date,
    as_of: Date,
    fx_rates: &[FxRate],
    calendar: &BusinessCalendar,
) -> Result<(Decimal, Date), String> {
    if currency.is_brl() {
        return Ok((amount, data_date));
    }
    if let Some(rate) = explicit_fx
        && rate > Decimal::ZERO
        && let Some(brl) = amount.checked_mul(rate)
    {
        return Ok((brl, data_date));
    }
    match resolve_ptax_sell(currency, as_of, fx_rates, calendar) {
        Some((ptax, fx_date)) => amount
            .checked_mul(ptax)
            .map(|brl| (brl, data_date.min(fx_date)))
            .ok_or_else(|| {
                format!("Estouro aritmético ao converter {currency} para BRL em {as_of}.")
            }),
        None => Err(format!(
            "Taxa PTAX de venda ausente para converter {currency} para BRL em {as_of}."
        )),
    }
}

fn default_missing_reason(method: ValuationMethod) -> String {
    match method {
        ValuationMethod::MarketPrice => {
            "Posição sem cotação de mercado nem valor declarado até a data de referência."
                .to_string()
        }
        ValuationMethod::Curve => {
            "Posição de renda fixa sem dados de curva (termos ou índices) nem valor declarado."
                .to_string()
        }
        ValuationMethod::FundQuota => {
            "Fundo sem cota CVM nem valor declarado até a data de referência.".to_string()
        }
        ValuationMethod::Declared => {
            "Posição sem valor declarado na data de referência.".to_string()
        }
    }
}

enum CurveOutcome {
    Valued {
        orig_money: Money,
        value_brl: Decimal,
        data_date: Date,
        price_used: Option<Decimal>,
    },
    MissingFx(String),
    Unavailable,
}

fn evaluate_curve_position(
    lots: &[&Lot],
    asset: &Asset,
    quantity: Quantity,
    input: &MarketEvaluationInput<'_>,
) -> CurveOutcome {
    if lots.is_empty() {
        return CurveOutcome::Unavailable;
    }

    let mut total_orig = Decimal::ZERO;
    let mut total_brl = Decimal::ZERO;
    let mut oldest_date: Option<Date> = None;

    for lot in lots {
        let indexation = parse_bond_terms(&lot.terms).or_else(|| parse_bond_terms(&asset.terms));
        let Some(indexation) = indexation else {
            return CurveOutcome::Unavailable;
        };
        let Some((lot_val, lot_date)) = evaluate_lot_on_curve(
            lot,
            &indexation,
            input.as_of,
            input.indices,
            input.indices,
            input.calendar,
        ) else {
            return CurveOutcome::Unavailable;
        };

        let (lot_brl, effective_date) = match convert_to_brl(
            lot_val,
            &lot.currency,
            None,
            lot_date,
            input.as_of,
            input.fx_rates,
            input.calendar,
        ) {
            Ok(pair) => pair,
            Err(msg) => return CurveOutcome::MissingFx(msg),
        };

        total_orig += lot_val;
        total_brl += lot_brl;
        oldest_date = Some(match oldest_date {
            Some(cur) => cur.min(effective_date),
            None => effective_date,
        });
    }

    let Some(data_date) = oldest_date else {
        return CurveOutcome::Unavailable;
    };
    let price_used = (!quantity.is_zero()).then(|| total_orig / quantity.value());

    CurveOutcome::Valued {
        orig_money: Money::new(total_orig, asset.currency.clone()),
        value_brl: total_brl,
        data_date,
        price_used,
    }
}

/// Evaluates all active positions using the full 4-method engine (`market_price`, `curve`,
/// `fund_quota`, `declared`) and the strict 3-step preference order from
/// `docs/dominio/classes-de-ativos.md`:
/// 1. Declared valuation on exact `as_of`.
/// 2. Primary method for `asset.kind` (`market_price`, `curve`, or `fund_quota`).
/// 3. Latest prior declared valuation (`< as_of`, flagged `Stale` past `default_staleness_days`).
/// 4. Otherwise `Missing` (excluded from totals).
pub fn evaluate_positions_with_market(input: &MarketEvaluationInput<'_>) -> Vec<PositionValuation> {
    let as_of = input.as_of;

    let mut exact_valuations: BTreeMap<(i64, i64), &Valuation> = BTreeMap::new();
    let mut prior_valuations: BTreeMap<(i64, i64), &Valuation> = BTreeMap::new();
    for val in input.valuations {
        if val.is_voided() || val.date > as_of {
            continue;
        }
        let key = (val.account_id, val.asset_id);
        if val.date == as_of {
            match exact_valuations.get(&key) {
                Some(existing) if existing.id >= val.id => {}
                _ => {
                    exact_valuations.insert(key, val);
                }
            }
        } else {
            match prior_valuations.get(&key) {
                Some(existing) if (existing.date, existing.id) >= (val.date, val.id) => {}
                _ => {
                    prior_valuations.insert(key, val);
                }
            }
        }
    }

    let mut latest_prices: BTreeMap<i64, &Price> = BTreeMap::new();
    for price in input.prices {
        if price.date > as_of {
            continue;
        }
        let key = (price.date, price.source == "manual", price.id);
        match latest_prices.get(&price.asset_id) {
            Some(existing) if (existing.date, existing.source == "manual", existing.id) >= key => {}
            _ => {
                latest_prices.insert(price.asset_id, price);
            }
        }
    }

    let holdings_map: BTreeMap<(i64, Jurisdiction), &Holding> = input
        .holdings
        .iter()
        .map(|h| ((h.asset_id, h.jurisdiction), h))
        .collect();

    let mut lots_by_pos: BTreeMap<(i64, i64), Vec<&Lot>> = BTreeMap::new();
    for lot in input.lots {
        if lot.remaining_quantity.is_positive() && lot.date <= as_of {
            lots_by_pos
                .entry((lot.account_id, lot.asset_id))
                .or_default()
                .push(lot);
        }
    }

    let mut known_positions: BTreeMap<(i64, i64), Quantity> = BTreeMap::new();
    let mut active_targets: BTreeMap<(i64, i64), Quantity> = BTreeMap::new();

    for pos in input.positions {
        let key = (pos.account_id, pos.asset_id);
        known_positions.insert(key, pos.quantity);
        if pos.quantity.is_positive() {
            active_targets.insert(key, pos.quantity);
        }
    }

    // Include declared-only positions with valuations <= as_of even without ledger entries.
    for key in exact_valuations.keys().chain(prior_valuations.keys()) {
        if known_positions.contains_key(key) {
            continue;
        }
        let (Some(account), Some(asset)) = (input.accounts.get(&key.0), input.assets.get(&key.1))
        else {
            continue;
        };
        if account.status == AccountStatus::Active
            && (asset.kind.valuation_method() == ValuationMethod::Declared
                || account.tracking_mode == TrackingMode::Balance)
        {
            active_targets.insert(*key, Quantity::new(Decimal::ONE));
        }
    }

    let mut results = Vec::with_capacity(active_targets.len());

    for ((account_id, asset_id), quantity) in active_targets {
        let (Some(account), Some(asset)) =
            (input.accounts.get(&account_id), input.assets.get(&asset_id))
        else {
            continue;
        };

        let threshold_days = asset.kind.default_staleness_days();
        let holding = holdings_map.get(&(asset_id, account.jurisdiction)).copied();
        let avg_price_brl = holding.map(|h| h.avg_price_brl);
        let total_cost_brl = holding.map(|h| quantity.value() * h.avg_price_brl);

        let build_valued = |method: ValuationMethod,
                            value: Money,
                            value_brl: Decimal,
                            data_date: Date,
                            price_used: Option<Decimal>| {
            let age_days = i64::from(
                data_date
                    .until(as_of)
                    .map(|span| span.get_days())
                    .unwrap_or(0),
            );
            let freshness = if age_days > i64::from(threshold_days) {
                FreshnessStatus::Stale
            } else {
                FreshnessStatus::Fresh
            };
            let unrealized_gain_brl = total_cost_brl.map(|cost| value_brl - cost);
            PositionValuation {
                account_id,
                asset_id,
                quantity,
                method,
                value: Some(value),
                value_brl: Some(value_brl),
                data_date: Some(data_date),
                freshness,
                age_days: Some(age_days),
                threshold_days,
                total_cost_brl,
                avg_price_brl,
                unrealized_gain_brl,
                price_used,
                missing_reason: None,
            }
        };

        let build_missing = |method: ValuationMethod, reason: String| PositionValuation {
            account_id,
            asset_id,
            quantity,
            method,
            value: None,
            value_brl: None,
            data_date: None,
            freshness: FreshnessStatus::Missing,
            age_days: None,
            threshold_days,
            total_cost_brl,
            avg_price_brl,
            unrealized_gain_brl: None,
            price_used: None,
            missing_reason: Some(reason),
        };

        // Step 1: Declared valuation on exact `as_of`
        if let Some(val) = exact_valuations.get(&(account_id, asset_id)).copied() {
            let entry = match convert_to_brl(
                val.amount,
                &val.currency,
                val.fx_rate,
                val.date,
                as_of,
                input.fx_rates,
                input.calendar,
            ) {
                Ok((val_brl, dt)) => build_valued(
                    ValuationMethod::Declared,
                    Money::new(val.amount, val.currency.clone()),
                    val_brl,
                    dt,
                    None,
                ),
                Err(msg) => build_missing(ValuationMethod::Declared, msg),
            };
            results.push(entry);
            continue;
        }

        // Step 2: Asset kind's primary method (`market_price`, `curve`, `fund_quota`)
        let primary = asset.kind.valuation_method();
        match primary {
            ValuationMethod::MarketPrice | ValuationMethod::FundQuota => {
                if let Some(price) = latest_prices.get(&asset_id).copied() {
                    let orig = quantity.value() * price.close;
                    let entry = match convert_to_brl(
                        orig,
                        &price.currency,
                        None,
                        price.date,
                        as_of,
                        input.fx_rates,
                        input.calendar,
                    ) {
                        Ok((val_brl, dt)) => build_valued(
                            primary,
                            Money::new(orig, price.currency.clone()),
                            val_brl,
                            dt,
                            Some(price.close),
                        ),
                        Err(msg) => build_missing(primary, msg),
                    };
                    results.push(entry);
                    continue;
                }
            }
            ValuationMethod::Curve => {
                let pos_lots = lots_by_pos
                    .get(&(account_id, asset_id))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                match evaluate_curve_position(pos_lots, asset, quantity, input) {
                    CurveOutcome::Valued {
                        orig_money,
                        value_brl,
                        data_date,
                        price_used,
                    } => {
                        results.push(build_valued(
                            ValuationMethod::Curve,
                            orig_money,
                            value_brl,
                            data_date,
                            price_used,
                        ));
                        continue;
                    }
                    CurveOutcome::MissingFx(msg) => {
                        results.push(build_missing(ValuationMethod::Curve, msg));
                        continue;
                    }
                    CurveOutcome::Unavailable => {}
                }
            }
            ValuationMethod::Declared => {}
        }

        // Step 3: Latest prior declared valuation (< as_of)
        if let Some(val) = prior_valuations.get(&(account_id, asset_id)).copied() {
            let entry = match convert_to_brl(
                val.amount,
                &val.currency,
                val.fx_rate,
                val.date,
                as_of,
                input.fx_rates,
                input.calendar,
            ) {
                Ok((val_brl, dt)) => build_valued(
                    ValuationMethod::Declared,
                    Money::new(val.amount, val.currency.clone()),
                    val_brl,
                    dt,
                    None,
                ),
                Err(msg) => build_missing(ValuationMethod::Declared, msg),
            };
            results.push(entry);
            continue;
        }

        // Step 4: Missing
        results.push(build_missing(primary, default_missing_reason(primary)));
    }

    results
}
