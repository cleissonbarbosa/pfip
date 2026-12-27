use std::collections::BTreeSet;

use jiff::{ToSpan, civil::Date};
use pfip_domain::{
    AssetKind, Currency, FreshnessStatus, GroupBy, HistoryGap, HistoryGranularity, Money,
    NetWorthChange, NetWorthGroup, NetWorthHistoryPoint, NetWorthTotal, QualityBlock, QualityIssue,
    Quantity, Scope, aggregate_networth_history, compute_networth_with_context, round_output_2,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::capabilities::common::{PageInfo, evaluate_as_of, paginate_vec, parse_page_params};
use crate::capability::{Capability, Level, Toolset};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{SnapshotFilter, StoreRead};

// ============================================================================
// 17. networth_get
// ============================================================================

/// Parâmetros para consultar o patrimônio total, a carteira investível e a quebra por dimensão.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworthGetInput {
    /// Data civil de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
    /// Dimensão da quebra (`class`, `account`, `institution`, `currency`, `kind`; padrão `account`).
    #[serde(default)]
    pub group_by: Option<GroupBy>,
    /// Escopo da quebra e denominador dos percentuais (`total` ou `investable`; padrão `total`).
    #[serde(default)]
    pub scope: Option<Scope>,
}

/// Patrimônio consolidado, carteira investível, variações e grupos com blocos de qualidade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworthGetOutput {
    /// Patrimônio total em BRL acompanhado do seu bloco de qualidade.
    pub net_worth: NetWorthTotal,
    /// Carteira investível em BRL acompanhada do seu bloco de qualidade.
    pub investable: NetWorthTotal,
    /// Variação no dia, mês e ano frente aos retratos diários persistidos (nula se não houver retrato na data de partida).
    pub changes: Vec<NetWorthChange>,
    /// Quebra solicitada em ordem decrescente de valor, cada grupo com `amount`, `pct` e `quality`.
    pub groups: Vec<NetWorthGroup>,
}

pub struct NetworthGet;

impl Capability for NetworthGet {
    const NAME: &'static str = "networth_get";
    const TITLE: &'static str = "Patrimônio atual e distribuição";
    const DESCRIPTION: &'static str = "Calcula patrimônio total e carteira investível em BRL na data de referência (`as_of`), cada um com seu próprio bloco de qualidade, além da quebra por `class`, `account`, `institution`, `currency` ou `kind`. Posições sem valor ficam fora dos totais e aparecem em `quality.missing`.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = NetworthGetInput;
    type Output = NetworthGetOutput;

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
        let group_by = input.group_by.unwrap_or_default();
        let scope = input.scope.unwrap_or_default();

        let evaluated = evaluate_as_of(store, as_of)?;
        let summary = compute_networth_with_context(
            &evaluated.evaluations,
            &evaluated.maps.accounts,
            &evaluated.maps.institutions,
            &evaluated.maps.assets,
            as_of,
            group_by,
            scope,
            &evaluated.snapshots,
            &evaluated.allocation_classes,
            &evaluated.asset_kind_classes,
            &evaluated.asset_class_ids,
        );

        Ok(NetworthGetOutput {
            net_worth: summary.net_worth,
            investable: summary.investable,
            changes: summary.changes,
            groups: summary.groups,
        })
    }
}

// ============================================================================
// 18. position_list
// ============================================================================

/// Filtros e paginação para listar posições avaliadas.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PositionListInput {
    /// Filtra por identificador da conta.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// Filtra por identificador do ativo.
    #[serde(default)]
    pub asset_id: Option<i64>,
    /// Filtra pelo tipo de ativo (`stock_br`, `fii`, `crypto`, etc.).
    #[serde(default)]
    pub kind: Option<AssetKind>,
    /// Data civil de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
    /// Quando verdadeiro, inclui posições zeradas (padrão `false`).
    #[serde(default)]
    pub include_zero: bool,
    /// Restringe à carteira investível quando `investable` (padrão `total`).
    #[serde(default)]
    pub scope: Option<Scope>,
    /// Ordena por valor em BRL antes de paginar, com valores ausentes ao final.
    #[serde(default)]
    pub sort_by_value: bool,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Posição avaliada com quantidade, custo, preço médio, valor declarado, ganho não realizado e frescor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PositionListItem {
    /// Identificador da conta.
    pub account_id: i64,
    /// Nome da conta.
    pub account_name: String,
    /// Identificador do ativo.
    pub asset_id: i64,
    /// Tipo do ativo.
    pub asset_kind: AssetKind,
    /// Código do ativo, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_symbol: Option<String>,
    /// Nome do ativo.
    pub asset_name: String,
    /// Moeda original do ativo.
    pub currency: Currency,
    /// Quantidade atual da posição.
    pub quantity: Quantity,
    /// Custo total proporcional em BRL, quando disponível.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub total_cost_brl: Option<Decimal>,
    /// Preço médio em BRL na jurisdição, quando disponível.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub avg_price_brl: Option<Decimal>,
    /// Valor declarado na moeda original da avaliação, quando disponível.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Money>,
    /// Valor convertido em BRL, quando disponível.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub value_brl: Option<Decimal>,
    /// Participação no patrimônio do escopo, disponível ao ordenar por valor.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub share_pct: Option<Decimal>,
    /// Ganho ou perda não realizada em BRL (`value_brl - total_cost_brl`), quando calculável.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub unrealized_gain_brl: Option<Decimal>,
    /// Data civil do dado de avaliação usado (`AAAA-MM-DD`), quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub data_date: Option<Date>,
    /// Situação de frescor do valor (`fresh`, `stale`, `missing`).
    pub freshness: FreshnessStatus,
    /// Idade em dias do dado de avaliação frente a `as_of`, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_days: Option<i64>,
}

/// Lista paginada de posições avaliadas acompanhada do bloco de qualidade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PositionListOutput {
    /// Posições avaliadas na página atual.
    pub items: Vec<PositionListItem>,
    /// Bloco de qualidade das posições consultadas.
    pub quality: QualityBlock,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct PositionList;

impl Capability for PositionList {
    const NAME: &'static str = "position_list";
    const TITLE: &'static str = "Listar posições";
    const DESCRIPTION: &'static str = "Lista posições com quantidade, custo, preço médio, valor declarado, ganho não realizado, data do dado e status de frescor (`fresh`, `stale`, `missing`), com bloco de qualidade e paginação. Aceita recorte investível e ordenação por valor com participação no patrimônio do escopo.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = PositionListInput;
    type Output = PositionListOutput;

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
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        let as_of = ctx.effective_as_of();
        let evaluated = evaluate_as_of(store, as_of)?;
        let accounts = evaluated.maps.accounts;
        let assets = evaluated.maps.assets;
        let state = evaluated.state;
        let mut evaluations = evaluated.evaluations;
        if input.scope == Some(Scope::Investable) {
            evaluations.retain(|ev| assets.get(&ev.asset_id).is_some_and(|a| a.is_investable()));
        }
        let scope_total: Option<Decimal> = input.sort_by_value.then(|| {
            evaluations.sort_by(|left, right| {
                right.value_brl.cmp(&left.value_brl).then_with(|| {
                    (left.account_id, left.asset_id).cmp(&(right.account_id, right.asset_id))
                })
            });
            evaluations
                .iter()
                .filter(|ev| {
                    accounts.contains_key(&ev.account_id) && assets.contains_key(&ev.asset_id)
                })
                .filter_map(|ev| ev.value_brl)
                .sum()
        });

        let mut quality = QualityBlock::empty(as_of);
        let mut all_items: Vec<PositionListItem> = Vec::new();
        let mut seen_keys: BTreeSet<(i64, i64)> = BTreeSet::new();

        for ev in evaluations {
            let (Some(account), Some(asset)) =
                (accounts.get(&ev.account_id), assets.get(&ev.asset_id))
            else {
                continue;
            };
            if input.account_id.is_some_and(|id| id != ev.account_id)
                || input.asset_id.is_some_and(|id| id != ev.asset_id)
                || input.kind.is_some_and(|k| k != asset.kind)
            {
                continue;
            }

            seen_keys.insert((ev.account_id, ev.asset_id));

            if let Some(dt) = ev.data_date {
                quality.record_data_date(dt);
            }
            match ev.freshness {
                FreshnessStatus::Fresh => {}
                FreshnessStatus::Stale => {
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
                FreshnessStatus::Missing => {
                    let reason = ev.missing_reason.clone().unwrap_or_else(|| {
                        "Posição sem valor declarado na data de referência.".to_string()
                    });
                    quality.missing.push(QualityIssue {
                        account_id: account.id,
                        account_name: account.name.clone(),
                        asset_id: Some(asset.id),
                        asset_name: Some(asset.name.clone()),
                        last_date: None,
                        age_days: None,
                        threshold_days: Some(ev.threshold_days),
                        reason,
                    });
                }
            }

            all_items.push(PositionListItem {
                account_id: account.id,
                account_name: account.name.clone(),
                asset_id: asset.id,
                asset_kind: asset.kind,
                asset_symbol: asset.symbol.clone(),
                asset_name: asset.name.clone(),
                currency: asset.currency.clone(),
                quantity: ev.quantity,
                total_cost_brl: ev.total_cost_brl.map(round_output_2),
                avg_price_brl: ev.avg_price_brl.map(round_output_2),
                value: ev.value.map(|m| m.rounded_2()),
                value_brl: ev.value_brl.map(round_output_2),
                share_pct: ev.value_brl.zip(scope_total).and_then(|(value, total)| {
                    (!total.is_zero()).then(|| round_output_2(value / total * Decimal::ONE_HUNDRED))
                }),
                unrealized_gain_brl: ev.unrealized_gain_brl.map(round_output_2),
                data_date: ev.data_date,
                freshness: ev.freshness,
                age_days: ev.age_days,
            });
        }

        if input.include_zero {
            for pos in state.positions {
                if !pos.quantity.is_zero() || seen_keys.contains(&(pos.account_id, pos.asset_id)) {
                    continue;
                }
                let (Some(account), Some(asset)) =
                    (accounts.get(&pos.account_id), assets.get(&pos.asset_id))
                else {
                    continue;
                };
                if input.account_id.is_some_and(|id| id != pos.account_id)
                    || input.asset_id.is_some_and(|id| id != pos.asset_id)
                    || input.kind.is_some_and(|k| k != asset.kind)
                    || (input.scope == Some(Scope::Investable) && !asset.is_investable())
                {
                    continue;
                }
                all_items.push(PositionListItem {
                    account_id: account.id,
                    account_name: account.name.clone(),
                    asset_id: asset.id,
                    asset_kind: asset.kind,
                    asset_symbol: asset.symbol.clone(),
                    asset_name: asset.name.clone(),
                    currency: asset.currency.clone(),
                    quantity: Quantity::zero(),
                    total_cost_brl: None,
                    avg_price_brl: None,
                    value: None,
                    value_brl: None,
                    share_pct: None,
                    unrealized_gain_brl: None,
                    data_date: None,
                    freshness: FreshnessStatus::Fresh,
                    age_days: None,
                });
            }
        }

        let (items, page) = paginate_vec(all_items, limit, offset);
        Ok(PositionListOutput {
            items,
            quality,
            page,
        })
    }
}

// ============================================================================
// 26. networth_history
// ============================================================================

/// Recortes predefinidos do histórico, relativos à data de referência da plataforma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum NetworthHistoryPeriod {
    #[serde(rename = "3m")]
    Last3Months,
    #[serde(rename = "6m")]
    Last6Months,
    #[serde(rename = "12m")]
    Last12Months,
    #[serde(rename = "ytd")]
    YearToDate,
    #[serde(rename = "all")]
    All,
}

/// Parâmetros para consultar a série histórica do patrimônio a partir dos retratos diários.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworthHistoryInput {
    /// Data inicial inclusiva da série (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Data final inclusiva da série (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Granularidade da agregação (`day`, `month` ou `year`; padrão `day`).
    #[serde(default)]
    pub granularity: Option<HistoryGranularity>,
    /// Recorte predefinido relativo à data de referência, sem `from` ou `to`.
    #[serde(default)]
    pub period: Option<NetworthHistoryPeriod>,
}

/// Série histórica agregada do patrimônio com aviso explícito de lacunas de dias sem retrato.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NetworthHistoryOutput {
    /// Granularidade aplicada (`day`, `month` ou `year`).
    pub granularity: HistoryGranularity,
    /// Pontos históricos em ordem cronológica com patrimônio total, investível e fluxo diário em BRL.
    pub points: Vec<NetWorthHistoryPoint>,
    /// Intervalos de dias corridos sem retrato detectados dentro da série consultada.
    pub gaps: Vec<HistoryGap>,
}

pub struct NetworthHistory;

impl Capability for NetworthHistory {
    const NAME: &'static str = "networth_history";
    const TITLE: &'static str = "Histórico do patrimônio";
    const DESCRIPTION: &'static str = "Retorna a série histórica do patrimônio total, carteira investível e fluxo diário a partir dos retratos diários (`portfolio_snapshot`), com datas explícitas ou período predefinido, agregação por `day`, `month` ou `year` e aviso explícito de lacunas. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 1;
    const HTTP: bool = true;

    type Input = NetworthHistoryInput;
    type Output = NetworthHistoryOutput;

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let (from, to) = if let Some(period) = input.period {
            if input.from.is_some() || input.to.is_some() {
                return Err(AppError::validation(
                    "period",
                    "O período predefinido não aceita datas explícitas.",
                    "Use `period` ou informe `from` e `to`.",
                ));
            }
            let as_of = ctx.effective_as_of();
            let from = match period {
                NetworthHistoryPeriod::Last3Months => Some(as_of.saturating_sub(3.months())),
                NetworthHistoryPeriod::Last6Months => Some(as_of.saturating_sub(6.months())),
                NetworthHistoryPeriod::Last12Months => Some(as_of.saturating_sub(12.months())),
                NetworthHistoryPeriod::YearToDate => Some(as_of.first_of_year()),
                NetworthHistoryPeriod::All => None,
            };
            (from, Some(as_of))
        } else {
            (input.from, input.to)
        };
        if let (Some(from), Some(to)) = (from, to)
            && from > to
        {
            return Err(AppError::validation(
                "from",
                format!("A data inicial ({from}) não pode ser posterior à data final ({to})."),
                "Ajuste o intervalo `from` .. `to`.",
            ));
        }
        let granularity = input.granularity.unwrap_or_default();
        let snapshots = store.list_portfolio_snapshots(&SnapshotFilter { from, to })?;
        let history = aggregate_networth_history(&snapshots, granularity);
        Ok(NetworthHistoryOutput {
            granularity: history.granularity,
            points: history.points,
            gaps: history.gaps,
        })
    }
}
