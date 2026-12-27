use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use pfip_domain::projection::Assumptions;
use pfip_domain::risk::RiskLimits;
use pfip_domain::{
    AllocationClass, AllocationComputation, Asset, BandType, ClassAllocationRow, ClassHoldingValue,
    ContributionLock, ContributionSimParams, FreshnessStatus, Money, PolicyRules,
    PolicyTargetInput, QualityBlock, QualityIssue, RebalanceClassResult, RebalanceMode,
    RebalanceSimResult, apply_rebalance_tax, compute_allocation, compute_cashflow_month_metrics,
    compute_cashflow_summary, compute_monthly_ledger_flows, resolve_allocation_class,
    round_output_2, simulate_contribution, simulate_rebalance, split_class_sale,
    validate_policy_targets,
};
use pfip_tax::{EstimateRegime, SaleRequest};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::audit::AuditEffect;
use crate::capabilities::common::{EvaluatedPortfolio, evaluate_as_of};
use crate::capabilities::tax::{TaxBase, estimate_simulated_sales, fx_sell_rate};
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    AllocationPolicyRecord, AllocationPolicyStatus, NewAllocationPolicy, NewPolicyTarget,
    StoreRead, StoreWrite,
};

const TAX_NOTE_ESTIMATED: &str = "Estimativa: a diferença entre a apuração de imposto com as vendas simuladas e sem elas, com a venda de cada classe distribuída entre as posições vendáveis na proporção do valor. As compras já descontam o imposto. Não é apuração.";
const TAX_NOTE_PARTIAL: &str =
    " O total é parcial: as posições de `tax_not_estimated` ficaram sem estimativa.";
const TAX_NOTE_PAST_DATE: &str =
    "Sem estimativa de imposto: ela só é calculada para uma simulação na data de hoje.";

// ============================================================================
// Shared View Types (exact Phase 3 Section 2 JSON contracts)
// ============================================================================

/// Alvo e banda de uma classe de alocação enriquecidos com código e nome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyTargetItem {
    /// Identificador da classe de alocação.
    pub allocation_class_id: i64,
    /// Código em `snake_case` da classe de alocação.
    pub class_code: String,
    /// Nome legível da classe de alocação.
    pub class_name: String,
    /// Percentual alvo da classe na carteira investível.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub target_pct: Decimal,
    /// Banda de tolerância da classe (absoluta em pp ou relativa em % do alvo).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub band_pct: Decimal,
}

/// Versão completa da política de investimentos com regras, texto e alvos enriquecidos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyView {
    /// Identificador interno da versão da política.
    pub id: i64,
    /// Número sequencial da versão da política.
    pub version: i64,
    /// Situação da versão (`active` ou `archived`).
    pub status: AllocationPolicyStatus,
    /// Data civil de início de vigência (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub effective_from: Date,
    /// Regras estruturadas usadas nos cálculos de alocação, aporte e rebalanceamento.
    pub rules: PolicyRules,
    /// Parte em texto livre lida pela IA (objetivos, horizonte, critérios qualitativos).
    pub text: String,
    /// Motivo registrado na criação desta versão, quando informado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Autor que gravou esta versão.
    pub created_by: String,
    /// Instante UTC de criação (`AAAA-MM-DDTHH:MM:SSZ`).
    pub created_at: String,
    /// Lista de alvos e bandas por classe de alocação.
    pub targets: Vec<PolicyTargetItem>,
}

/// Resumo de uma versão no histórico da política de investimentos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicySummaryView {
    /// Identificador interno da versão da política.
    pub id: i64,
    /// Número sequencial da versão da política.
    pub version: i64,
    /// Situação da versão (`active` ou `archived`).
    pub status: AllocationPolicyStatus,
    /// Data civil de início de vigência (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub effective_from: Date,
    /// Motivo registrado na criação desta versão, quando informado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Autor que gravou esta versão.
    pub created_by: String,
    /// Instante UTC de criação (`AAAA-MM-DDTHH:MM:SSZ`).
    pub created_at: String,
}

/// Linha de comparação atual vs. alvo e banda para uma classe de alocação.
pub type ClassAllocationItem = ClassAllocationRow;

/// Recorte informativo da carteira investível por tipo, moeda ou instituição.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BreakdownItem {
    /// Identificador estável do recorte (tipo de ativo, código da moeda ou id da instituição).
    pub id: String,
    /// Nome legível do recorte.
    pub name: String,
    /// Valor consolidado em BRL neste recorte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    /// Participação percentual sobre a carteira investível.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub pct: Decimal,
}

/// Posição atual dentro de uma classe de alocação (apoia a escolha do ativo num aporte).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClassPositionItem {
    /// Identificador do ativo.
    pub asset_id: i64,
    /// Código de negociação do ativo, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_symbol: Option<String>,
    /// Nome legível do ativo.
    pub asset_name: String,
    /// Identificador da conta onde a posição está custodiada.
    pub account_id: i64,
    /// Nome da conta onde a posição está custodiada.
    pub account_name: String,
    /// Valor atual avaliado em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    /// Peso percentual desta posição dentro da classe de alocação.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub weight_in_class_pct: Decimal,
}

/// Resultado da simulação de aporte para uma classe de alocação, com suas posições atuais.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContributionClassItem {
    /// Identificador da classe de alocação.
    pub allocation_class_id: i64,
    /// Código em `snake_case` da classe.
    pub class_code: String,
    /// Nome legível da classe.
    pub class_name: String,
    /// Valor atual da classe em BRL antes do aporte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub current_value_brl: Decimal,
    /// Valor em BRL direcionado a esta classe na simulação.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub allocated_amount_brl: Decimal,
    /// Participação percentual antes do aporte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub pct_before: Decimal,
    /// Participação percentual após o aporte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub pct_after: Decimal,
    /// Percentual alvo definido pela política.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub target_pct: Decimal,
    /// Desvio em pontos percentuais antes do aporte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub deviation_before_pct: Decimal,
    /// Desvio em pontos percentuais após o aporte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub deviation_after_pct: Decimal,
    /// Verdadeiro quando o valor desta classe foi travado via `lock`.
    pub locked: bool,
    /// Verdadeiro quando a classe foi excluída do aporte pela política ou por `exclude_classes`.
    pub excluded: bool,
    /// Posições atuais que compõem esta classe de alocação.
    pub positions: Vec<ClassPositionItem>,
}

/// Resultado da simulação de rebalanceamento para uma classe de alocação.
pub type RebalanceClassItem = RebalanceClassResult;

// ============================================================================
// Internal Helpers (shared with overview_get)
// ============================================================================

fn policy_to_view(
    policy: &AllocationPolicyRecord,
    classes: &BTreeMap<i64, AllocationClass>,
) -> PolicyView {
    let mut targets: Vec<(i64, PolicyTargetItem)> = policy
        .targets
        .iter()
        .map(|t| {
            let (sort_order, class_code, class_name) = match classes.get(&t.allocation_class_id) {
                Some(cls) => (cls.sort_order, cls.code.clone(), cls.name.clone()),
                None => (
                    i64::MAX,
                    format!("class_{}", t.allocation_class_id),
                    format!("Classe {}", t.allocation_class_id),
                ),
            };
            (
                sort_order,
                PolicyTargetItem {
                    allocation_class_id: t.allocation_class_id,
                    class_code,
                    class_name,
                    target_pct: t.target_pct,
                    band_pct: t.band_pct,
                },
            )
        })
        .collect();
    targets.sort_by_key(|(order, item)| (*order, item.allocation_class_id));

    PolicyView {
        id: policy.id,
        version: policy.version,
        status: policy.status,
        effective_from: policy.effective_from,
        rules: policy.rules.clone(),
        text: policy.text.clone(),
        reason: policy.reason.clone(),
        created_by: policy.created_by.clone(),
        created_at: policy.created_at.clone(),
        targets: targets.into_iter().map(|(_, item)| item).collect(),
    }
}

fn policy_to_summary(policy: &AllocationPolicyRecord) -> PolicySummaryView {
    PolicySummaryView {
        id: policy.id,
        version: policy.version,
        status: policy.status,
        effective_from: policy.effective_from,
        reason: policy.reason.clone(),
        created_by: policy.created_by.clone(),
        created_at: policy.created_at.clone(),
    }
}

pub(crate) fn policy_to_domain_targets(
    policy: &AllocationPolicyRecord,
    classes: &BTreeMap<i64, AllocationClass>,
) -> Vec<PolicyTargetInput> {
    let mut items: Vec<(i64, PolicyTargetInput)> = policy
        .targets
        .iter()
        .map(|t| {
            let (sort_order, class_code, class_name) = match classes.get(&t.allocation_class_id) {
                Some(cls) => (cls.sort_order, cls.code.clone(), cls.name.clone()),
                None => (
                    i64::MAX,
                    format!("class_{}", t.allocation_class_id),
                    format!("Classe {}", t.allocation_class_id),
                ),
            };
            (
                sort_order,
                PolicyTargetInput {
                    allocation_class_id: t.allocation_class_id,
                    class_code,
                    class_name,
                    target_pct: t.target_pct,
                    band_pct: t.band_pct,
                },
            )
        })
        .collect();
    items.sort_by_key(|(order, item)| (*order, item.allocation_class_id));
    items.into_iter().map(|(_, item)| item).collect()
}

fn resolve_policy_for_request(
    store: &dyn StoreRead,
    requested_as_of: Option<Date>,
) -> Result<Option<AllocationPolicyRecord>, AppError> {
    match requested_as_of {
        Some(d) => store.get_policy_as_of(d),
        None => store.get_active_policy(),
    }
}

/// Evaluates whether an asset belongs to the investable portfolio under the policy overrides.
///
/// Assets marked `reserved == true` are always excluded.
pub(crate) fn is_asset_investable(asset: &Asset, rules: Option<&PolicyRules>) -> bool {
    if asset.reserved {
        return false;
    }
    if let Some(rules) = rules {
        let ov = &rules.investable_overrides;
        if ov.exclude_asset_ids.contains(&asset.id) {
            return false;
        }
        if ov.include_asset_ids.contains(&asset.id) {
            return true;
        }
        let kind_str = asset.kind.as_str();
        if ov
            .exclude_kinds
            .iter()
            .any(|k| k.trim().eq_ignore_ascii_case(kind_str))
        {
            return false;
        }
        if ov
            .include_kinds
            .iter()
            .any(|k| k.trim().eq_ignore_ascii_case(kind_str))
        {
            return true;
        }
    }
    !asset.kind.is_excluded_from_investable()
}

fn terms_is_illiquid(terms: &Value, as_of: Date) -> bool {
    let Some(obj) = terms.as_object() else {
        return false;
    };

    if obj.get("sellable").and_then(Value::as_bool) == Some(false) {
        return true;
    }

    let matured = obj
        .get("maturity_date")
        .or_else(|| obj.get("vencimento"))
        .and_then(Value::as_str)
        .and_then(|s| s.trim().parse::<Date>().ok())
        .is_some_and(|m| m <= as_of);

    if let Some(lock_until) = obj
        .get("lockup_until")
        .or_else(|| obj.get("grace_period_until"))
        .or_else(|| obj.get("carencia_ate"))
        .and_then(Value::as_str)
        .and_then(|s| s.trim().parse::<Date>().ok())
        && lock_until > as_of
    {
        return true;
    }

    if obj.get("maturity_lock").and_then(Value::as_bool) == Some(true) && !matured {
        return true;
    }

    if let Some(liq) = obj.get("liquidity").and_then(Value::as_str) {
        let norm = liq.trim().to_ascii_lowercase();
        if matches!(
            norm.as_str(),
            "at_maturity"
                | "maturity"
                | "maturity_lock"
                | "no_vencimento"
                | "vencimento"
                | "locked"
                | "illiquid"
        ) {
            return !matured;
        }
    }

    false
}

fn is_position_illiquid(
    asset: &Asset,
    account_id: i64,
    evaluated: &EvaluatedPortfolio,
    as_of: Date,
) -> bool {
    if terms_is_illiquid(&asset.terms, as_of) {
        return true;
    }
    if asset.kind.is_fixed_income_lot() {
        let mut active_lots = evaluated
            .state
            .lots
            .iter()
            .filter(|l| {
                l.account_id == account_id
                    && l.asset_id == asset.id
                    && !l.remaining_quantity.is_zero()
            })
            .peekable();
        if active_lots.peek().is_some() && active_lots.all(|l| terms_is_illiquid(&l.terms, as_of)) {
            return true;
        }
    }
    false
}

pub(crate) fn resolve_class_identity(
    asset: &Asset,
    evaluated: &EvaluatedPortfolio,
) -> (i64, String, String) {
    let explicit = evaluated.asset_class_ids.get(&asset.id).copied();
    if let Some(cls) = resolve_allocation_class(
        asset,
        explicit,
        &evaluated.asset_kind_classes,
        &evaluated.allocation_classes,
    ) {
        return (cls.id, cls.code.clone(), cls.name.clone());
    }
    let (default_code, default_name) = asset.kind.default_allocation_class();
    if let Some(cls) = evaluated
        .allocation_classes
        .values()
        .find(|c| c.code == default_code)
    {
        return (cls.id, cls.code.clone(), cls.name.clone());
    }
    // Stable synthetic negative ID if the allocation class table has no matching row.
    let synthetic_id = -((asset.kind as i64) + 1);
    (
        synthetic_id,
        default_code.to_string(),
        default_name.to_string(),
    )
}

struct RawClassPosition {
    asset_id: i64,
    asset_symbol: Option<String>,
    asset_name: String,
    account_id: i64,
    account_name: String,
    value_brl: Decimal,
}

/// A position the rebalance simulation may sell, with what the tax estimate needs.
#[derive(Debug, Clone)]
struct SellablePosition {
    asset_id: i64,
    asset_name: String,
    account_id: i64,
    account_name: String,
    value_brl: Decimal,
    quantity: Decimal,
    /// Value in the currency of the asset.
    value: Option<Money>,
}

struct InvestableAggregation {
    investable_total_brl: Decimal,
    holdings: Vec<ClassHoldingValue>,
    positions_by_class: BTreeMap<i64, Vec<ClassPositionItem>>,
    /// Sellable positions of each class, largest first.
    sellable_by_class: BTreeMap<i64, Vec<SellablePosition>>,
    by_kind: Vec<BreakdownItem>,
    by_currency: Vec<BreakdownItem>,
    by_institution: Vec<BreakdownItem>,
    quality: QualityBlock,
}

fn build_breakdown(
    buckets: BTreeMap<String, (String, Decimal)>,
    total: Decimal,
) -> Vec<BreakdownItem> {
    let hundred = Decimal::from(100);
    let mut items: Vec<BreakdownItem> = buckets
        .into_iter()
        .map(|(id, (name, raw_val))| {
            let pct = if total > Decimal::ZERO {
                round_output_2((raw_val * hundred) / total)
            } else {
                round_output_2(Decimal::ZERO)
            };
            BreakdownItem {
                id,
                name,
                value_brl: round_output_2(raw_val),
                pct,
            }
        })
        .collect();
    items.sort_by(|a, b| {
        b.value_brl
            .cmp(&a.value_brl)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
    items
}

fn aggregate_investable(
    evaluated: &EvaluatedPortfolio,
    rules: Option<&PolicyRules>,
    as_of: Date,
) -> InvestableAggregation {
    let mut quality = QualityBlock::empty(as_of);
    let mut investable_total = Decimal::ZERO;

    let mut class_acc: BTreeMap<i64, (String, String, Decimal, Decimal)> = BTreeMap::new();
    let mut raw_positions: BTreeMap<i64, Vec<RawClassPosition>> = BTreeMap::new();
    let mut sellable_by_class: BTreeMap<i64, Vec<SellablePosition>> = BTreeMap::new();
    let mut by_kind_map: BTreeMap<String, (String, Decimal)> = BTreeMap::new();
    let mut by_currency_map: BTreeMap<String, (String, Decimal)> = BTreeMap::new();
    let mut by_institution_map: BTreeMap<String, (String, Decimal)> = BTreeMap::new();

    for ev in &evaluated.evaluations {
        let (Some(account), Some(asset)) = (
            evaluated.maps.accounts.get(&ev.account_id),
            evaluated.maps.assets.get(&ev.asset_id),
        ) else {
            continue;
        };

        if !is_asset_investable(asset, rules) {
            continue;
        }

        match (ev.freshness, ev.value_brl) {
            (FreshnessStatus::Missing, _) | (_, None) => {
                let reason = ev
                    .missing_reason
                    .as_deref()
                    .unwrap_or("Posição sem valor declarado na data de referência.");
                quality.missing.push(QualityIssue {
                    account_id: account.id,
                    account_name: account.name.clone(),
                    asset_id: Some(asset.id),
                    asset_name: Some(asset.name.clone()),
                    last_date: ev.data_date,
                    age_days: ev.age_days,
                    threshold_days: Some(ev.threshold_days),
                    reason: reason.to_string(),
                });
            }
            (freshness, Some(val_brl)) => {
                investable_total += val_brl;
                if let Some(dt) = ev.data_date {
                    quality.record_data_date(dt);
                }
                if freshness == FreshnessStatus::Stale {
                    quality.stale.push(QualityIssue {
                        account_id: account.id,
                        account_name: account.name.clone(),
                        asset_id: Some(asset.id),
                        asset_name: Some(asset.name.clone()),
                        last_date: ev.data_date,
                        age_days: ev.age_days,
                        threshold_days: Some(ev.threshold_days),
                        reason:
                            "Valor declarado ultrapassou o prazo de atualização do tipo de ativo."
                                .to_string(),
                    });
                }

                let (class_id, class_code, class_name) = resolve_class_identity(asset, evaluated);
                let sellable_brl = if is_position_illiquid(asset, account.id, evaluated, as_of) {
                    Decimal::ZERO
                } else {
                    val_brl.max(Decimal::ZERO)
                };

                let entry = class_acc
                    .entry(class_id)
                    .or_insert_with(|| (class_code, class_name, Decimal::ZERO, Decimal::ZERO));
                entry.2 += val_brl;
                entry.3 += sellable_brl;
                if sellable_brl > Decimal::ZERO {
                    sellable_by_class
                        .entry(class_id)
                        .or_default()
                        .push(SellablePosition {
                            asset_id: asset.id,
                            asset_name: asset.name.clone(),
                            account_id: account.id,
                            account_name: account.name.clone(),
                            value_brl: sellable_brl,
                            quantity: ev.quantity.value(),
                            value: ev.value.clone(),
                        });
                }

                raw_positions
                    .entry(class_id)
                    .or_default()
                    .push(RawClassPosition {
                        asset_id: asset.id,
                        asset_symbol: asset.symbol.clone(),
                        asset_name: asset.name.clone(),
                        account_id: account.id,
                        account_name: account.name.clone(),
                        value_brl: val_brl,
                    });

                let kind_key = asset.kind.as_str().to_string();
                let kind_entry = by_kind_map
                    .entry(kind_key.clone())
                    .or_insert_with(|| (kind_key, Decimal::ZERO));
                kind_entry.1 += val_brl;

                let cur_key = asset.currency.as_str().to_string();
                let cur_entry = by_currency_map
                    .entry(cur_key.clone())
                    .or_insert_with(|| (cur_key, Decimal::ZERO));
                cur_entry.1 += val_brl;

                let inst_id = account.institution_id.to_string();
                let inst_name = evaluated
                    .maps
                    .institutions
                    .get(&account.institution_id)
                    .map(|i| i.name.clone())
                    .unwrap_or_else(|| format!("Instituição {}", account.institution_id));
                let inst_entry = by_institution_map
                    .entry(inst_id)
                    .or_insert_with(|| (inst_name, Decimal::ZERO));
                inst_entry.1 += val_brl;
            }
        }
    }

    let holdings: Vec<ClassHoldingValue> = class_acc
        .iter()
        .map(
            |(&allocation_class_id, (class_code, class_name, value_brl, sellable_value_brl))| {
                ClassHoldingValue {
                    allocation_class_id,
                    class_code: class_code.clone(),
                    class_name: class_name.clone(),
                    value_brl: *value_brl,
                    sellable_value_brl: *sellable_value_brl,
                }
            },
        )
        .collect();

    let hundred = Decimal::from(100);
    let mut positions_by_class: BTreeMap<i64, Vec<ClassPositionItem>> = BTreeMap::new();
    for (class_id, mut list) in raw_positions {
        let class_total: Decimal = list.iter().map(|p| p.value_brl).sum();
        list.sort_by(|a, b| {
            b.value_brl
                .cmp(&a.value_brl)
                .then_with(|| a.asset_name.cmp(&b.asset_name))
                .then_with(|| a.account_name.cmp(&b.account_name))
                .then_with(|| a.asset_id.cmp(&b.asset_id))
                .then_with(|| a.account_id.cmp(&b.account_id))
        });
        let items = list
            .into_iter()
            .map(|p| {
                let weight = if class_total > Decimal::ZERO {
                    round_output_2((p.value_brl * hundred) / class_total)
                } else {
                    round_output_2(Decimal::ZERO)
                };
                ClassPositionItem {
                    asset_id: p.asset_id,
                    asset_symbol: p.asset_symbol,
                    asset_name: p.asset_name,
                    account_id: p.account_id,
                    account_name: p.account_name,
                    value_brl: round_output_2(p.value_brl),
                    weight_in_class_pct: weight,
                }
            })
            .collect();
        positions_by_class.insert(class_id, items);
    }

    let by_kind = build_breakdown(by_kind_map, investable_total);
    let by_currency = build_breakdown(by_currency_map, investable_total);
    let by_institution = build_breakdown(by_institution_map, investable_total);
    for list in sellable_by_class.values_mut() {
        list.sort_by(|a, b| {
            b.value_brl
                .cmp(&a.value_brl)
                .then_with(|| a.asset_id.cmp(&b.asset_id))
                .then_with(|| a.account_id.cmp(&b.account_id))
        });
    }

    InvestableAggregation {
        investable_total_brl: investable_total,
        holdings,
        positions_by_class,
        sellable_by_class,
        by_kind,
        by_currency,
        by_institution,
        quality,
    }
}

/// Helper used by `overview_get` to compute live `classes_out_of_band` against an active policy.
pub(crate) fn compute_allocation_for_evaluated(
    evaluated: &EvaluatedPortfolio,
    policy: &AllocationPolicyRecord,
    as_of: Date,
) -> AllocationComputation {
    let agg = aggregate_investable(evaluated, Some(&policy.rules), as_of);
    let targets = policy_to_domain_targets(policy, &evaluated.allocation_classes);
    compute_allocation(&targets, &agg.holdings, policy.rules.band_type)
}

fn year_month_of(d: Date) -> String {
    format!("{:04}-{:02}", d.year(), d.month())
}

fn shift_year_month_back(year: i16, month: i8, months_back: i32) -> String {
    let total = i32::from(year) * 12 + (i32::from(month) - 1) - months_back;
    let new_year = total.div_euclid(12);
    let new_month = total.rem_euclid(12) + 1;
    format!("{new_year:04}-{new_month:02}")
}

/// Computes trailing 12-month average monthly net contribution up to `as_of`.
/// Uses recorded `cashflow_month` rows when available, falling back to trailing 12-month
/// ledger entry months when no cashflow rows have been recorded yet.
fn compute_recent_avg_monthly_net_contribution(
    store: &dyn StoreRead,
    evaluated: &EvaluatedPortfolio,
    as_of: Date,
) -> Result<Option<Decimal>, AppError> {
    let as_of_ym = year_month_of(as_of);
    let recorded = store.list_cashflow_months(None, Some(&as_of_ym))?;

    if !recorded.is_empty() {
        let metrics: Vec<_> = recorded
            .iter()
            .map(|rec| {
                let (net_contrib, passive) =
                    compute_monthly_ledger_flows(&evaluated.entries, &rec.month);
                let domain_in = pfip_domain::CashflowMonthInput {
                    month: rec.month.clone(),
                    income: rec.income,
                    expenses: rec.expenses,
                    extraordinary_income: rec.extraordinary_income,
                    extraordinary_expenses: rec.extraordinary_expenses,
                    notes: rec.notes.clone(),
                };
                compute_cashflow_month_metrics(&domain_in, net_contrib, passive)
            })
            .collect();
        let summary = compute_cashflow_summary(&metrics);
        return Ok(summary
            .avg_monthly_net_contribution_12m
            .filter(|&v| v > Decimal::ZERO));
    }

    // Fallback: distinct active ledger months within the trailing 12 months ending at as_of_ym.
    let from_ym = shift_year_month_back(as_of.year(), as_of.month(), 11);
    let mut months_set: BTreeSet<String> = BTreeSet::new();
    for entry in &evaluated.entries {
        if entry.is_voided() {
            continue;
        }
        let ym = year_month_of(entry.date);
        if ym >= from_ym && ym <= as_of_ym {
            months_set.insert(ym);
        }
    }

    let mut non_zero_months: Vec<Decimal> = Vec::new();
    for ym in months_set {
        let (net_contrib, _) = compute_monthly_ledger_flows(&evaluated.entries, &ym);
        if !net_contrib.is_zero() {
            non_zero_months.push(net_contrib);
        }
    }

    if non_zero_months.is_empty() {
        return Ok(None);
    }

    let sum: Decimal = non_zero_months.iter().copied().sum();
    let count = Decimal::from(non_zero_months.len() as u64);
    let avg = round_output_2(sum / count);
    Ok((avg > Decimal::ZERO).then_some(avg))
}

fn resolve_target_args(
    store: &dyn StoreRead,
    args: &[PolicyTargetInputArg],
) -> Result<(Vec<PolicyTargetInput>, Vec<NewPolicyTarget>), AppError> {
    let classes: Vec<AllocationClass> = store.list_allocation_classes(true)?;
    let by_id: BTreeMap<i64, &AllocationClass> = classes.iter().map(|c| (c.id, c)).collect();
    let by_code: BTreeMap<&str, &AllocationClass> =
        classes.iter().map(|c| (c.code.as_str(), c)).collect();
    let active_suggestions = || -> Vec<String> {
        classes
            .iter()
            .filter(|c| !c.archived)
            .map(|c| format!("{} (id={})", c.code, c.id))
            .take(8)
            .collect()
    };

    let mut domain_targets = Vec::with_capacity(args.len());
    let mut new_targets = Vec::with_capacity(args.len());

    for arg in args {
        let resolved: &AllocationClass = match (arg.allocation_class_id, arg.class_code.as_deref())
        {
            (Some(id), Some(code_raw)) => {
                let norm_code = code_raw.trim().to_ascii_lowercase();
                let Some(&cls) = by_id.get(&id) else {
                    return Err(AppError::not_found(
                        format!("Classe de alocação {id} não encontrada."),
                        active_suggestions(),
                    ));
                };
                if !norm_code.is_empty() && cls.code != norm_code {
                    return Err(AppError::validation(
                        "targets",
                        format!(
                            "A classe id={id} possui código '{}', diferente de '{norm_code}'.",
                            cls.code
                        ),
                        "Informe apenas `allocation_class_id` ou `class_code` consistentes entre si.",
                    ));
                }
                cls
            }
            (Some(id), None) => {
                let Some(&cls) = by_id.get(&id) else {
                    return Err(AppError::not_found(
                        format!("Classe de alocação {id} não encontrada."),
                        active_suggestions(),
                    ));
                };
                cls
            }
            (None, Some(code_raw)) => {
                let norm_code = code_raw.trim().to_ascii_lowercase();
                if norm_code.is_empty() {
                    return Err(AppError::validation(
                        "targets",
                        "O código da classe de alocação (`class_code`) não pode estar vazio.",
                        "Informe um código válido cadastrado em `allocation_class_list`.",
                    ));
                }
                let Some(&cls) = by_code.get(norm_code.as_str()) else {
                    return Err(AppError::not_found(
                        format!("Classe de alocação '{norm_code}' não encontrada."),
                        active_suggestions(),
                    ));
                };
                cls
            }
            (None, None) => {
                return Err(AppError::validation(
                    "targets",
                    "Cada alvo da política deve informar `allocation_class_id` ou `class_code`.",
                    "Informe o identificador ou código da classe conforme `allocation_class_list`.",
                ));
            }
        };

        if resolved.archived {
            return Err(AppError::validation(
                "targets",
                format!(
                    "A classe de alocação '{}' (id={}) está arquivada e não pode compor a política.",
                    resolved.code, resolved.id
                ),
                "Desarquive a classe com `allocation_class_upsert` ou remova-a da política.",
            ));
        }

        domain_targets.push(PolicyTargetInput {
            allocation_class_id: resolved.id,
            class_code: resolved.code.clone(),
            class_name: resolved.name.clone(),
            target_pct: arg.target_pct,
            band_pct: arg.band_pct,
        });
        new_targets.push(NewPolicyTarget {
            allocation_class_id: resolved.id,
            target_pct: arg.target_pct,
            band_pct: arg.band_pct,
        });
    }

    validate_policy_targets(&domain_targets)?;
    Ok((domain_targets, new_targets))
}

// ============================================================================
// 1. policy_get
// ============================================================================

/// Parâmetros para consultar a política de investimentos ativa ou vigente numa data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyGetInput {
    /// Data civil de referência (`AAAA-MM-DD`). Quando omitida, retorna a política ativa atual.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Política de investimentos consultada e histórico resumido de todas as versões.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyGetOutput {
    /// Política ativa ou vigente na data `as_of`; nula quando ainda não há política cadastrada.
    #[serde(default)]
    pub policy: Option<PolicyView>,
    /// Histórico de todas as versões cadastradas, da mais recente para a mais antiga.
    pub history: Vec<PolicySummaryView>,
}

pub struct PolicyGet;

impl Capability for PolicyGet {
    const NAME: &'static str = "policy_get";
    const TITLE: &'static str = "Consultar política de investimentos";
    const DESCRIPTION: &'static str = "Retorna a política de investimentos ativa (ou a versão vigente na data `as_of`), com alvos, bandas, regras estruturadas e texto livre, além do histórico resumido de versões. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = true;

    type Input = PolicyGetInput;
    type Output = PolicyGetOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let classes: BTreeMap<i64, AllocationClass> = store
            .list_allocation_classes(true)?
            .into_iter()
            .map(|c| (c.id, c))
            .collect();
        let policy =
            resolve_policy_for_request(store, input.as_of)?.map(|p| policy_to_view(&p, &classes));
        let history = store
            .list_policies()?
            .iter()
            .map(policy_to_summary)
            .collect();

        Ok(PolicyGetOutput { policy, history })
    }
}

// ============================================================================
// 2. policy_set
// ============================================================================

/// Definição de alvo e banda para uma classe na criação de nova versão da política.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyTargetInputArg {
    /// Identificador numérico da classe de alocação (opcional se `class_code` for informado).
    #[serde(default)]
    pub allocation_class_id: Option<i64>,
    /// Código em `snake_case` da classe de alocação (ex.: `renda_fixa`, `acoes_br`).
    #[serde(default)]
    pub class_code: Option<String>,
    /// Percentual alvo da classe (a soma de todas as classes deve ser exatamente 100).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub target_pct: Decimal,
    /// Banda de tolerância da classe (pontos percentuais ou % relativo ao alvo).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub band_pct: Decimal,
}

/// Entrada para gravar uma nova versão da política de investimentos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicySetInput {
    /// Data civil de início de vigência desta versão (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub effective_from: Date,
    /// Lista de classes, alvos e bandas (soma exatamente 100%, sem duplicatas).
    pub targets: Vec<PolicyTargetInputArg>,
    /// Regras estruturadas opcionais (tipo de banda, aporte mínimo, exclusões, rebalanceamento, premissas).
    #[serde(default)]
    pub rules: Option<PolicyRules>,
    /// Parte em texto livre da política lida pela IA (objetivos, horizonte, critérios).
    #[serde(default)]
    pub text: Option<String>,
    /// Confirmação explícita obrigatória para esta escrita sensível.
    #[serde(default)]
    pub confirm: bool,
    /// Motivo obrigatório da criação ou revisão da política.
    #[serde(default)]
    pub reason: Option<String>,
    /// Quando verdadeiro, valida e simula sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da criação de uma nova versão da política de investimentos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PolicySetOutput {
    /// Nova versão ativa da política.
    pub policy: PolicyView,
    /// Número da versão anterior arquivada automaticamente, quando havia política ativa.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_version: Option<i64>,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct PolicySet;

impl Capability for PolicySet {
    const NAME: &'static str = "policy_set";
    const TITLE: &'static str = "Gravar nova versão da política";
    const DESCRIPTION: &'static str = "Cria uma nova versão ativa da política de investimentos, arquivando a versão anterior (se existir). Valida que os alvos somam exatamente 100%, sem classes duplicadas ou valores negativos. Escrita sensível: exige `confirm: true` e `reason` não vazio; suporta `dry_run`, `idempotency_key` e desfazer via `audit_undo`.";
    const LEVEL: Level = Level::Sensitive;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = false;

    type Input = PolicySetInput;
    type Output = PolicySetOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            confirm: input.confirm,
            reason: input.reason.clone(),
            as_of: None,
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn preview_confirmation(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: &Self::Input,
    ) -> Result<String, AppError> {
        let _ = resolve_target_args(store, &input.targets)?;
        let prev = store.get_active_policy()?;
        let next_version = store
            .list_policies()?
            .iter()
            .map(|p| p.version)
            .max()
            .unwrap_or(0)
            + 1;
        let archive_note = match prev {
            Some(p) => format!(" arquivando a versão atual v{}", p.version),
            None => String::new(),
        };
        Ok(format!(
            "Confirmação necessária para gravar a versão v{next_version} da política de investimentos com {} classe(s) e vigência a partir de {}{archive_note}.",
            input.targets.len(),
            input.effective_from
        ))
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let (_domain_targets, new_targets) = resolve_target_args(store, &input.targets)?;
        let mut rules = input.rules.unwrap_or_default();
        // Phase 6: `assumptions` and `risk_limits` have a schema; they are stored canonical.
        rules.assumptions = Assumptions::parse(&rules.assumptions)?.to_value();
        rules.risk_limits = RiskLimits::parse(&rules.risk_limits)?.to_value();
        if let Some(min_amt) = rules.contribution_rule.min_amount_per_class
            && min_amt < Decimal::ZERO
        {
            return Err(AppError::validation(
                "rules.contribution_rule.min_amount_per_class",
                "O valor mínimo por classe não pode ser negativo.",
                "Informe um valor mínimo maior ou igual a zero ou omita o campo.",
            ));
        }

        let prev_active = store.get_active_policy()?;
        let next_version = store
            .list_policies()?
            .iter()
            .map(|p| p.version)
            .max()
            .unwrap_or(0)
            + 1;

        if let Some(ref prev) = prev_active {
            store.set_allocation_policy_status(prev.id, AllocationPolicyStatus::Archived)?;
        }

        let clean_reason = input
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let inserted = store.insert_allocation_policy(&NewAllocationPolicy {
            version: next_version,
            status: AllocationPolicyStatus::Active,
            effective_from: input.effective_from,
            rules,
            text: input.text.unwrap_or_default(),
            reason: clean_reason,
            created_by: ctx.actor.as_str().to_string(),
            created_at: ctx.clock.now_utc_iso(),
            targets: new_targets,
        })?;

        let classes: BTreeMap<i64, AllocationClass> = store
            .list_allocation_classes(true)?
            .into_iter()
            .map(|c| (c.id, c))
            .collect();
        let policy_view = policy_to_view(&inserted, &classes);

        let effect = AuditEffect::PolicySet {
            archived_policy_id: prev_active.as_ref().map(|p| p.id),
            after: inserted,
        };

        Ok(WriteOutcome::new(
            PolicySetOutput {
                policy: policy_view,
                archived_version: prev_active.map(|p| p.version),
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 3. allocation_get
// ============================================================================

/// Parâmetros para consultar a alocação atual frente à política vigente.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationGetInput {
    /// Data civil de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Alocação atual da carteira investível comparada aos alvos e bandas da política, com recortes e qualidade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationGetOutput {
    /// Data civil de referência (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub as_of: Date,
    /// Versão da política aplicada, ou nulo se ainda não existe política cadastrada.
    #[serde(default)]
    pub policy_version: Option<i64>,
    /// Data de vigência da política aplicada (`AAAA-MM-DD`), quando houver.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub effective_from: Option<Date>,
    /// Tipo de banda da política (`absolute` ou `relative`), quando houver.
    #[serde(default)]
    pub band_type: Option<BandType>,
    /// Valor total consolidado da carteira investível em BRL.
    pub investable_total: Money,
    /// Quantidade de classes fora da banda (`underweight` ou `overweight`).
    pub classes_out_of_band: usize,
    /// Soma dos valores absolutos dos desvios percentuais de todas as classes.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_pct: Decimal,
    /// Alocação atual, alvo, banda, desvio e situação de cada classe.
    pub classes: Vec<ClassAllocationItem>,
    /// Recorte informativo da carteira investível por tipo de ativo.
    pub by_kind: Vec<BreakdownItem>,
    /// Recorte informativo da carteira investível por moeda.
    pub by_currency: Vec<BreakdownItem>,
    /// Recorte informativo da carteira investível por instituição.
    pub by_institution: Vec<BreakdownItem>,
    /// Bloco de qualidade dos dados da carteira investível.
    pub quality: QualityBlock,
}

pub struct AllocationGet;

impl Capability for AllocationGet {
    const NAME: &'static str = "allocation_get";
    const TITLE: &'static str = "Alocação atual e desvio da política";
    const DESCRIPTION: &'static str = "Compara a carteira investível atual (na data `as_of`) com os alvos e bandas da política vigente, devolvendo desvio em pontos percentuais e reais, situação de cada classe (`within_band`, `underweight`, `overweight`), recortes por tipo, moeda e instituição e bloco de qualidade. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = true;

    type Input = AllocationGetInput;
    type Output = AllocationGetOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let as_of = ctx.effective_as_of();
        let policy = resolve_policy_for_request(store, input.as_of)?;
        let evaluated = evaluate_as_of(store, as_of)?;
        let agg = aggregate_investable(&evaluated, policy.as_ref().map(|p| &p.rules), as_of);

        match policy {
            Some(pol) => {
                let targets = policy_to_domain_targets(&pol, &evaluated.allocation_classes);
                let comp = compute_allocation(&targets, &agg.holdings, pol.rules.band_type);
                Ok(AllocationGetOutput {
                    as_of,
                    policy_version: Some(pol.version),
                    effective_from: Some(pol.effective_from),
                    band_type: Some(pol.rules.band_type),
                    investable_total: Money::brl(comp.investable_total_brl),
                    classes_out_of_band: comp.classes_out_of_band,
                    total_abs_deviation_pct: comp.total_abs_deviation_pct,
                    classes: comp.classes,
                    by_kind: agg.by_kind,
                    by_currency: agg.by_currency,
                    by_institution: agg.by_institution,
                    quality: agg.quality,
                })
            }
            None => Ok(AllocationGetOutput {
                as_of,
                policy_version: None,
                effective_from: None,
                band_type: None,
                investable_total: Money::brl(round_output_2(agg.investable_total_brl)),
                classes_out_of_band: 0,
                total_abs_deviation_pct: round_output_2(Decimal::ZERO),
                classes: Vec::new(),
                by_kind: agg.by_kind,
                by_currency: agg.by_currency,
                by_institution: agg.by_institution,
                quality: agg.quality,
            }),
        }
    }
}

// ============================================================================
// 4. contribution_simulate
// ============================================================================

/// Valor travado para uma classe específica na simulação de aporte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContributionLockInput {
    /// Código da classe de alocação (ex.: `renda_fixa`).
    pub class_code: String,
    /// Valor em BRL já decidido para esta classe.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
}

/// Parâmetros para simular a distribuição de um aporte entre classes sem vender.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContributionSimulateInput {
    /// Valor do aporte em BRL (maior que zero).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
    /// Códigos de classes a ignorar apenas nesta simulação.
    #[serde(default)]
    pub exclude_classes: Vec<String>,
    /// Valores já decididos para determinadas classes; o restante é distribuído entre as outras.
    #[serde(default)]
    pub lock: Vec<ContributionLockInput>,
    /// Data civil de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Resultado determinístico da simulação de aporte por classe de alocação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContributionSimulateOutput {
    /// Data civil de referência da simulação (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub as_of: Date,
    /// Versão da política aplicada.
    pub policy_version: i64,
    /// Valor total do aporte simulado em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
    /// Carteira investível em BRL antes do aporte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable_before_brl: Decimal,
    /// Carteira investível em BRL depois do aporte.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable_after_brl: Decimal,
    /// Soma dos desvios absolutos antes do aporte (em pp).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_before_pct: Decimal,
    /// Soma dos desvios absolutos depois do aporte (em pp).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_after_pct: Decimal,
    /// Distribuição por classe acompanhada das posições atuais de cada classe.
    pub classes: Vec<ContributionClassItem>,
    /// Bloco de qualidade dos dados da carteira investível.
    pub quality: QualityBlock,
}

pub struct ContributionSimulate;

impl Capability for ContributionSimulate {
    const NAME: &'static str = "contribution_simulate";
    const TITLE: &'static str = "Simular distribuição de aporte";
    const DESCRIPTION: &'static str = "Simula deterministicamente como distribuir um valor de aporte (`amount`) entre as classes de alocação para reduzir o desvio frente à política sem vender ativos. Aceita travas (`lock`), exclusões (`exclude_classes`) e data de referência (`as_of`), devolvendo as posições atuais de cada classe. Simulação pura: não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = true;

    type Input = ContributionSimulateInput;
    type Output = ContributionSimulateOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let as_of = ctx.effective_as_of();
        let Some(policy) = resolve_policy_for_request(store, input.as_of)? else {
            return Err(AppError::conflict(
                "Não há política de investimentos cadastrada para simular o aporte.",
                "Cadastre primeiro uma política de alocação usando `policy_set`.",
            ));
        };

        let evaluated = evaluate_as_of(store, as_of)?;
        let mut agg = aggregate_investable(&evaluated, Some(&policy.rules), as_of);
        let targets = policy_to_domain_targets(&policy, &evaluated.allocation_classes);

        let exclude_class_codes: Vec<String> = input
            .exclude_classes
            .into_iter()
            .map(|c| c.trim().to_ascii_lowercase())
            .filter(|c| !c.is_empty())
            .collect();
        let locks: Vec<ContributionLock> = input
            .lock
            .into_iter()
            .map(|l| ContributionLock {
                class_code: l.class_code.trim().to_ascii_lowercase(),
                amount_brl: l.amount,
            })
            .collect();

        let sim = simulate_contribution(
            &targets,
            &agg.holdings,
            &policy.rules,
            &ContributionSimParams {
                amount_brl: input.amount,
                exclude_class_codes,
                locks,
            },
        )?;

        let classes = sim
            .classes
            .into_iter()
            .map(|c| {
                let positions = agg
                    .positions_by_class
                    .remove(&c.allocation_class_id)
                    .unwrap_or_default();
                ContributionClassItem {
                    allocation_class_id: c.allocation_class_id,
                    class_code: c.class_code,
                    class_name: c.class_name,
                    current_value_brl: c.current_value_brl,
                    allocated_amount_brl: c.allocated_amount_brl,
                    pct_before: c.pct_before,
                    pct_after: c.pct_after,
                    target_pct: c.target_pct,
                    deviation_before_pct: c.deviation_before_pct,
                    deviation_after_pct: c.deviation_after_pct,
                    locked: c.locked,
                    excluded: c.excluded,
                    positions,
                }
            })
            .collect();

        Ok(ContributionSimulateOutput {
            as_of,
            policy_version: policy.version,
            amount: sim.amount_brl,
            investable_before_brl: sim.investable_before_brl,
            investable_after_brl: sim.investable_after_brl,
            total_abs_deviation_before_pct: sim.total_abs_deviation_before_pct,
            total_abs_deviation_after_pct: sim.total_abs_deviation_after_pct,
            classes,
            quality: agg.quality,
        })
    }
}

// ============================================================================
// 5. rebalance_simulate
// ============================================================================

/// Parâmetros para simular vendas e compras por classe para rebalancear a carteira.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RebalanceSimulateInput {
    /// Modo de destino: `"to_target"` (alvo exato, padrão) ou `"to_band"` (borda mais próxima da banda).
    #[serde(default)]
    pub mode: Option<String>,
    /// Data civil de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Venda simulada de uma posição que ficou sem estimativa de imposto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxNotEstimatedItem {
    /// Classe de alocação da posição.
    pub allocation_class_id: i64,
    pub asset_id: i64,
    pub asset_name: String,
    pub account_id: i64,
    pub account_name: String,
    /// Parte da venda da classe atribuída à posição, em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub sale_brl: Decimal,
    /// Por que a plataforma não estima o imposto desta venda.
    pub reason: String,
}

/// What the tax estimate adds to a rebalance simulation.
struct RebalanceTax {
    by_class: BTreeMap<i64, Decimal>,
    partial: bool,
    not_estimated: Vec<TaxNotEstimatedItem>,
}

/// Estimates the tax of the simulated sales: the sale of each class is split among its
/// sellable positions in proportion to their value, and the whole set is estimated together
/// (`fase-7-impostos.md`, section 2.12).
fn estimate_rebalance_tax(
    store: &dyn StoreRead,
    sim: &RebalanceSimResult,
    sellable_by_class: &BTreeMap<i64, Vec<SellablePosition>>,
    date: Date,
) -> Result<RebalanceTax, AppError> {
    let mut out = RebalanceTax {
        by_class: BTreeMap::new(),
        partial: false,
        not_estimated: Vec::new(),
    };
    let base = TaxBase::load(store)?;
    let mut requests: Vec<SaleRequest> = Vec::new();
    let mut origin: Vec<(i64, &SellablePosition, Decimal)> = Vec::new();
    let skip = |out: &mut RebalanceTax,
                class_id: i64,
                position: &SellablePosition,
                sale_brl: Decimal,
                reason: &str| {
        out.partial = true;
        out.not_estimated.push(TaxNotEstimatedItem {
            allocation_class_id: class_id,
            asset_id: position.asset_id,
            asset_name: position.asset_name.clone(),
            account_id: position.account_id,
            account_name: position.account_name.clone(),
            sale_brl,
            reason: reason.to_string(),
        });
    };

    for class in &sim.classes {
        if class.sell_amount_brl <= Decimal::ZERO {
            continue;
        }
        let Some(positions) = sellable_by_class.get(&class.allocation_class_id) else {
            continue;
        };
        let values: Vec<Decimal> = positions.iter().map(|p| p.value_brl).collect();
        let amounts = split_class_sale(class.sell_amount_brl, &values);
        for (position, sale_brl) in positions.iter().zip(amounts) {
            if sale_brl <= Decimal::ZERO {
                continue;
            }
            let class_id = class.allocation_class_id;
            let Some(value) = position.value.as_ref().filter(|v| v.amount > Decimal::ZERO) else {
                skip(
                    &mut out,
                    class_id,
                    position,
                    sale_brl,
                    "Posição sem valor na moeda do ativo.",
                );
                continue;
            };
            if position.quantity <= Decimal::ZERO {
                skip(
                    &mut out,
                    class_id,
                    position,
                    sale_brl,
                    "Posição sem quantidade registrada.",
                );
                continue;
            }
            let fx_rate = if value.currency.is_brl() {
                None
            } else {
                match fx_sell_rate(&base.inputs.fx_rates, &value.currency, date) {
                    Some(rate) => Some(rate),
                    None => {
                        skip(
                            &mut out,
                            class_id,
                            position,
                            sale_brl,
                            "Sem taxa PTAX de venda para converter a venda.",
                        );
                        continue;
                    }
                }
            };
            let unit_price = value.amount / position.quantity;
            let unit_price_brl = unit_price * fx_rate.unwrap_or(Decimal::ONE);
            let quantity = (sale_brl / unit_price_brl)
                .round_dp(8)
                .min(position.quantity);
            requests.push(SaleRequest {
                asset_id: position.asset_id,
                account_id: position.account_id,
                quantity,
                unit_price,
                fx_rate,
                date,
            });
            origin.push((class_id, position, sale_brl));
        }
    }
    if requests.is_empty() {
        return Ok(out);
    }

    let estimate = estimate_simulated_sales(&base, &requests)?;
    for (item, (class_id, position, sale_brl)) in estimate.items.iter().zip(origin) {
        if item.estimate.regime == EstimateRegime::NotEstimated {
            let reason = item
                .estimate
                .notes
                .first()
                .map(String::as_str)
                .unwrap_or("A plataforma não estima o imposto deste ativo.");
            skip(&mut out, class_id, position, sale_brl, reason);
            continue;
        }
        *out.by_class.entry(class_id).or_insert(Decimal::ZERO) += item.apportioned_tax_brl;
    }
    Ok(out)
}

/// Resultado determinístico da simulação de rebalanceamento por classe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RebalanceSimulateOutput {
    /// Data civil de referência da simulação (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub as_of: Date,
    /// Versão da política aplicada.
    pub policy_version: i64,
    /// Modo aplicado (`to_target` ou `to_band`).
    pub mode: RebalanceMode,
    /// Valor total da carteira investível em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub investable_total_brl: Decimal,
    /// Total simulado de vendas em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_sell_brl: Decimal,
    /// Total simulado de compras em BRL.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_buy_brl: Decimal,
    /// Imposto estimado de todas as vendas simuladas, em BRL. Nulo quando não há estimativa.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub estimated_tax_brl: Option<Decimal>,
    /// Indica se a estimativa de imposto foi calculada.
    pub tax_estimate_available: bool,
    /// Verdadeiro quando alguma posição ficou sem estimativa: o total é parcial.
    #[serde(default)]
    pub tax_estimate_partial: bool,
    /// Como a estimativa de imposto foi feita, ou por que não há estimativa.
    pub tax_note: String,
    /// Vendas simuladas que ficaram sem estimativa de imposto, com o motivo.
    #[serde(default)]
    pub tax_not_estimated: Vec<TaxNotEstimatedItem>,
    /// Meses de aporte mensal médio recente necessários para atingir o mesmo enquadramento sem vender.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub months_of_contribution_equivalent: Option<Decimal>,
    /// Soma dos desvios absolutos antes do rebalanceamento (em pp).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_before_pct: Decimal,
    /// Soma dos desvios absolutos após o rebalanceamento (em pp).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub total_abs_deviation_after_pct: Decimal,
    /// Movimentos simulados de venda e compra por classe de alocação.
    pub classes: Vec<RebalanceClassItem>,
    /// Bloco de qualidade dos dados da carteira investível.
    pub quality: QualityBlock,
}

pub struct RebalanceSimulate;

impl Capability for RebalanceSimulate {
    const NAME: &'static str = "rebalance_simulate";
    const TITLE: &'static str = "Simular rebalanceamento da carteira";
    const DESCRIPTION: &'static str = "Calcula vendas e compras por classe de alocação para levar a carteira ao alvo (`to_target`) ou à borda da banda (`to_band`), respeitando liquidez (títulos sem liquidez antes do vencimento não entram como vendáveis) e informando quantos meses de aporte recente equivaleriam ao ajuste. Estima o imposto das vendas simuladas, no total e por classe, e desconta-o das compras; as posições sem estimativa saem em `tax_not_estimated`. Simulação pura: não gera ordens nem altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Allocation;
    const PHASE: u8 = 3;
    const HTTP: bool = true;

    type Input = RebalanceSimulateInput;
    type Output = RebalanceSimulateOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let as_of = ctx.effective_as_of();
        let mode = match input.mode.as_deref() {
            Some(raw) => RebalanceMode::parse_str(raw)?,
            None => RebalanceMode::ToTarget,
        };

        let Some(policy) = resolve_policy_for_request(store, input.as_of)? else {
            return Err(AppError::conflict(
                "Não há política de investimentos cadastrada para simular o rebalanceamento.",
                "Cadastre primeiro uma política de alocação usando `policy_set`.",
            ));
        };

        let evaluated = evaluate_as_of(store, as_of)?;
        let agg = aggregate_investable(&evaluated, Some(&policy.rules), as_of);
        let targets = policy_to_domain_targets(&policy, &evaluated.allocation_classes);
        let avg_monthly = compute_recent_avg_monthly_net_contribution(store, &evaluated, as_of)?;

        let mut sim = simulate_rebalance(
            &targets,
            &agg.holdings,
            policy.rules.band_type,
            mode,
            avg_monthly,
        )?;

        // The estimate simulates the sales in the ledger as it is today: a simulation in
        // the past has no estimate.
        let (estimated_tax_brl, tax_estimate_partial, tax_note, tax_not_estimated) =
            if as_of < ctx.clock.today_sao_paulo() {
                (None, false, TAX_NOTE_PAST_DATE.to_string(), Vec::new())
            } else {
                let tax = estimate_rebalance_tax(store, &sim, &agg.sellable_by_class, as_of)?;
                apply_rebalance_tax(&mut sim, &tax.by_class);
                let mut note = TAX_NOTE_ESTIMATED.to_string();
                if tax.partial {
                    note.push_str(TAX_NOTE_PARTIAL);
                }
                (
                    Some(sim.estimated_tax_brl),
                    tax.partial,
                    note,
                    tax.not_estimated,
                )
            };

        Ok(RebalanceSimulateOutput {
            as_of,
            policy_version: policy.version,
            mode: sim.mode,
            investable_total_brl: sim.investable_total_brl,
            total_sell_brl: sim.total_sell_brl,
            total_buy_brl: sim.total_buy_brl,
            estimated_tax_brl,
            tax_estimate_available: estimated_tax_brl.is_some(),
            tax_estimate_partial,
            tax_note,
            tax_not_estimated,
            months_of_contribution_equivalent: sim.months_of_contribution_equivalent,
            total_abs_deviation_before_pct: sim.total_abs_deviation_before_pct,
            total_abs_deviation_after_pct: sim.total_abs_deviation_after_pct,
            classes: sim.classes,
            quality: agg.quality,
        })
    }
}
