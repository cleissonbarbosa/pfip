use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::account::{Account, AccountKind, AccountStatus};
use crate::allocation_class::{AllocationClass, AssetKindClass, resolve_allocation_class};
use crate::asset::Asset;
use crate::institution::Institution;
use crate::money::{Money, round_output_2};
use crate::quality::{QualityBlock, QualityIssue};
use crate::snapshot::{PortfolioSnapshot, compute_networth_changes};
use crate::valuation::{FreshnessStatus, PositionValuation};

/// Grouping dimension for `networth_get`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    Class,
    #[default]
    Account,
    Institution,
    Currency,
    Kind,
}

/// Denominator and filtering scope for `networth_get` breakdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Total,
    Investable,
}

/// Comparison period for net worth change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    Day,
    Month,
    Year,
}

/// Consolidated total with its own data-quality block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetWorthTotal {
    pub value: Money,
    pub quality: QualityBlock,
}

/// Net worth change over a reference period (null fields when no starting snapshot exists).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetWorthChange {
    pub period: Period,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<Money>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub pct: Option<Decimal>,
}

/// Single group inside a net worth breakdown, with its own quality block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetWorthGroup {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<Money>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub pct: Option<Decimal>,
    pub quality: QualityBlock,
}

/// Full net worth summary including total net worth, investable portfolio,
/// period changes, and grouped breakdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetWorthSummary {
    pub net_worth: NetWorthTotal,
    pub investable: NetWorthTotal,
    pub changes: Vec<NetWorthChange>,
    pub groups: Vec<NetWorthGroup>,
}

struct GroupAcc {
    id: String,
    name: String,
    sum: Option<Decimal>,
    quality: QualityBlock,
}

impl GroupAcc {
    fn new(id: String, name: String, as_of: Date) -> Self {
        Self {
            id,
            name,
            sum: None,
            quality: QualityBlock::empty(as_of),
        }
    }
}

fn group_key_and_name(
    group_by: GroupBy,
    account: &Account,
    institutions: &BTreeMap<i64, Institution>,
    asset: &Asset,
    classes: &BTreeMap<i64, AllocationClass>,
    kind_defaults: &[AssetKindClass],
    asset_class_ids: &BTreeMap<i64, i64>,
) -> (String, String) {
    match group_by {
        GroupBy::Account => (account.id.to_string(), account.name.clone()),
        GroupBy::Institution => {
            let name = institutions
                .get(&account.institution_id)
                .map(|i| i.name.clone())
                .unwrap_or_else(|| format!("Instituição {}", account.institution_id));
            (account.institution_id.to_string(), name)
        }
        GroupBy::Currency => {
            let code = asset.currency.as_str().to_string();
            (code.clone(), code)
        }
        GroupBy::Kind => {
            let kind = asset.kind.as_str().to_string();
            (kind.clone(), kind)
        }
        GroupBy::Class => {
            let explicit = asset_class_ids.get(&asset.id).copied();
            if let Some(class) = resolve_allocation_class(asset, explicit, kind_defaults, classes) {
                return (class.code.clone(), class.name.clone());
            }
            let (code, name) = asset.kind.default_allocation_class();
            (code.to_string(), name.to_string())
        }
    }
}

fn position_issue(
    account: &Account,
    asset: &Asset,
    ev: &PositionValuation,
    reason: &str,
) -> QualityIssue {
    QualityIssue {
        account_id: account.id,
        account_name: account.name.clone(),
        asset_id: Some(asset.id),
        asset_name: Some(asset.name.clone()),
        last_date: ev.data_date,
        age_days: ev.age_days,
        threshold_days: Some(ev.threshold_days),
        reason: reason.to_string(),
    }
}

fn account_is_investable_eligible(account: &Account) -> bool {
    !matches!(
        account.kind,
        AccountKind::Fgts | AccountKind::PersonalAssets
    )
}

/// Computes total net worth, investable portfolio, period changes, and grouped breakdown
/// with per-total and per-group data-quality blocks.
pub fn compute_networth(
    evaluations: &[PositionValuation],
    accounts: &BTreeMap<i64, Account>,
    institutions: &BTreeMap<i64, Institution>,
    assets: &BTreeMap<i64, Asset>,
    as_of: Date,
    group_by: GroupBy,
    scope: Scope,
) -> NetWorthSummary {
    let empty_classes = BTreeMap::new();
    let empty_class_ids = BTreeMap::new();
    compute_networth_with_context(
        evaluations,
        accounts,
        institutions,
        assets,
        as_of,
        group_by,
        scope,
        &[],
        &empty_classes,
        &[],
        &empty_class_ids,
    )
}

/// Computes total net worth, investable portfolio, exact `Day`/`Month`/`Year` changes from
/// persisted snapshots, and grouped breakdown resolving custom allocation classes.
#[allow(clippy::too_many_arguments)]
pub fn compute_networth_with_context(
    evaluations: &[PositionValuation],
    accounts: &BTreeMap<i64, Account>,
    institutions: &BTreeMap<i64, Institution>,
    assets: &BTreeMap<i64, Asset>,
    as_of: Date,
    group_by: GroupBy,
    scope: Scope,
    snapshots: &[PortfolioSnapshot],
    classes: &BTreeMap<i64, AllocationClass>,
    kind_defaults: &[AssetKindClass],
    asset_class_ids: &BTreeMap<i64, i64>,
) -> NetWorthSummary {
    let mut net_worth_sum = Decimal::ZERO;
    let mut net_worth_quality = QualityBlock::empty(as_of);

    let mut investable_sum = Decimal::ZERO;
    let mut investable_quality = QualityBlock::empty(as_of);

    let mut groups_map: BTreeMap<String, GroupAcc> = BTreeMap::new();
    let mut accounts_with_evals: BTreeSet<i64> = BTreeSet::new();

    for ev in evaluations {
        let (Some(account), Some(asset)) = (accounts.get(&ev.account_id), assets.get(&ev.asset_id))
        else {
            continue;
        };

        accounts_with_evals.insert(account.id);
        let is_inv = asset.is_investable();
        let in_scope = match scope {
            Scope::Total => true,
            Scope::Investable => is_inv,
        };

        let group_acc = if in_scope {
            let (gid, gname) = group_key_and_name(
                group_by,
                account,
                institutions,
                asset,
                classes,
                kind_defaults,
                asset_class_ids,
            );
            Some(
                groups_map
                    .entry(gid.clone())
                    .or_insert_with(|| GroupAcc::new(gid, gname, as_of)),
            )
        } else {
            None
        };

        match (ev.freshness, ev.value_brl) {
            (FreshnessStatus::Missing, _) | (_, None) => {
                let reason = ev
                    .missing_reason
                    .as_deref()
                    .unwrap_or("Posição sem valor declarado na data de referência.");
                let issue = position_issue(account, asset, ev, reason);
                net_worth_quality.missing.push(issue.clone());
                if is_inv {
                    investable_quality.missing.push(issue.clone());
                }
                if let Some(acc) = group_acc {
                    acc.quality.missing.push(issue);
                }
            }
            (freshness, Some(val_brl)) => {
                net_worth_sum += val_brl;
                if let Some(dt) = ev.data_date {
                    net_worth_quality.record_data_date(dt);
                }
                if is_inv {
                    investable_sum += val_brl;
                    if let Some(dt) = ev.data_date {
                        investable_quality.record_data_date(dt);
                    }
                }
                let stale_issue = (freshness == FreshnessStatus::Stale).then(|| {
                    position_issue(
                        account,
                        asset,
                        ev,
                        "Valor declarado ultrapassou o prazo de atualização do tipo de ativo.",
                    )
                });
                if let Some(acc) = group_acc {
                    *acc.sum.get_or_insert(Decimal::ZERO) += val_brl;
                    if let Some(dt) = ev.data_date {
                        acc.quality.record_data_date(dt);
                    }
                    if let Some(ref issue) = stale_issue {
                        acc.quality.stale.push(issue.clone());
                    }
                }
                if let Some(issue) = stale_issue {
                    net_worth_quality.stale.push(issue.clone());
                    if is_inv {
                        investable_quality.stale.push(issue);
                    }
                }
            }
        }
    }

    // Active accounts with no evaluated positions still appear in GroupBy::Account
    // with null amount/pct and a missing quality entry.
    for account in accounts.values() {
        if account.status != AccountStatus::Active || accounts_with_evals.contains(&account.id) {
            continue;
        }
        let issue = QualityIssue {
            account_id: account.id,
            account_name: account.name.clone(),
            asset_id: None,
            asset_name: None,
            last_date: None,
            age_days: None,
            threshold_days: None,
            reason: "Conta ativa sem posições avaliadas na data de referência.".to_string(),
        };
        net_worth_quality.missing.push(issue.clone());
        let inv_eligible = account_is_investable_eligible(account);
        if inv_eligible {
            investable_quality.missing.push(issue.clone());
        }
        let in_scope = match scope {
            Scope::Total => true,
            Scope::Investable => inv_eligible,
        };
        if group_by == GroupBy::Account && in_scope {
            let gid = account.id.to_string();
            let acc = groups_map
                .entry(gid.clone())
                .or_insert_with(|| GroupAcc::new(gid, account.name.clone(), as_of));
            acc.quality.missing.push(issue);
        }
    }

    let scope_total = match scope {
        Scope::Total => net_worth_sum,
        Scope::Investable => investable_sum,
    };

    let mut groups: Vec<NetWorthGroup> = groups_map
        .into_values()
        .map(|acc| {
            let amount = acc.sum.map(|s| Money::brl(round_output_2(s)));
            let pct = match acc.sum {
                Some(s) if !scope_total.is_zero() => {
                    Some(round_output_2((s * Decimal::from(100)) / scope_total))
                }
                _ => None,
            };
            NetWorthGroup {
                id: acc.id,
                name: acc.name,
                amount,
                pct,
                quality: acc.quality,
            }
        })
        .collect();

    groups.sort_by(|a, b| {
        let amt_ord = match (&a.amount, &b.amount) {
            (Some(ma), Some(mb)) => mb.amount.cmp(&ma.amount),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        amt_ord
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });

    let changes = compute_networth_changes(as_of, net_worth_sum, snapshots);

    NetWorthSummary {
        net_worth: NetWorthTotal {
            value: Money::brl(round_output_2(net_worth_sum)),
            quality: net_worth_quality,
        },
        investable: NetWorthTotal {
            value: Money::brl(round_output_2(investable_sum)),
            quality: investable_quality,
        },
        changes,
        groups,
    }
}
