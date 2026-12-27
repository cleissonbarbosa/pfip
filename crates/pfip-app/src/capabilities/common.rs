use std::collections::{BTreeMap, BTreeSet};

use jiff::civil::Date;
use pfip_domain::{
    Account, AllocationClass, Asset, AssetKindClass, BR_CALENDAR, BusinessCalendar, Institution,
    LedgerEntry, MarketEvaluationInput, PortfolioSnapshot, PositionValuation, Price, Quantity,
    ReprocessedState, evaluate_positions_with_market, reprocess_ledger, round_output_2,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::ports::{SnapshotFilter, StoreRead, StoreWrite};

/// Default page size for paginated list tools.
pub const DEFAULT_PAGE_LIMIT: usize = 50;
/// Maximum page size for paginated list tools.
pub const MAX_PAGE_LIMIT: usize = 200;

/// Pagination metadata returned by all `*_list` and `*_search` tools.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PageInfo {
    /// Cursor opaco para buscar a próxima página; nulo quando não há mais itens.
    #[serde(default)]
    pub next_cursor: Option<String>,
}

/// Before/after position and average-price effect produced by ledger mutations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PositionEffect {
    /// Identificador da conta afetada.
    pub account_id: i64,
    /// Identificador do ativo afetado.
    pub asset_id: i64,
    /// Quantidade na conta antes da operação.
    pub quantity_before: Quantity,
    /// Quantidade na conta depois da operação.
    pub quantity_after: Quantity,
    /// Preço médio em BRL na jurisdição antes da operação, se havia posição.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub avg_price_before: Option<Decimal>,
    /// Preço médio em BRL na jurisdição depois da operação, se restou posição.
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub avg_price_after: Option<Decimal>,
}

/// Validates and resolves `limit` (default 50, max 200) and opaque integer `cursor` (offset).
pub fn parse_page_params(
    limit: Option<usize>,
    cursor: Option<&str>,
) -> Result<(usize, usize), AppError> {
    let resolved_limit = limit.unwrap_or(DEFAULT_PAGE_LIMIT);
    if resolved_limit == 0 {
        return Err(AppError::validation(
            "limit",
            "O limite da página deve ser maior que zero.",
            "Informe um valor entre 1 e 200.",
        ));
    }
    if resolved_limit > MAX_PAGE_LIMIT {
        return Err(AppError::limit_exceeded(
            "limit",
            format!("O limite máximo por página é {MAX_PAGE_LIMIT}; recebido {resolved_limit}."),
            "Reduza `limit` para no máximo 200 e use `cursor` para avançar nas páginas.",
        ));
    }
    let offset = match cursor {
        None => 0,
        Some(raw) => raw.parse::<usize>().map_err(|_| {
            AppError::validation(
                "cursor",
                format!("Cursor de paginação inválido: '{raw}'."),
                "Use exatamente o valor retornado em `page.next_cursor` na chamada anterior.",
            )
        })?,
    };
    Ok((resolved_limit, offset))
}

/// Converts a `limit + 1` over-fetched slice into `(items, PageInfo)`.
pub fn paginate_fetched<T>(mut fetched: Vec<T>, limit: usize, offset: usize) -> (Vec<T>, PageInfo) {
    let has_more = fetched.len() > limit;
    if has_more {
        fetched.truncate(limit);
    }
    let next_cursor = has_more.then(|| (offset + limit).to_string());
    (fetched, PageInfo { next_cursor })
}

/// Paginates an in-memory vector using `limit` and `offset`.
pub fn paginate_vec<T>(items: Vec<T>, limit: usize, offset: usize) -> (Vec<T>, PageInfo) {
    if offset >= items.len() {
        return (Vec::new(), PageInfo { next_cursor: None });
    }
    let end = offset.saturating_add(limit).min(items.len());
    let has_more = end < items.len();
    let page_items = items.into_iter().skip(offset).take(limit).collect();
    let next_cursor = has_more.then(|| (offset + limit).to_string());
    (page_items, PageInfo { next_cursor })
}

/// Trims a required string field and rejects empty/whitespace-only input.
pub fn validate_non_empty(field: &str, raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::validation(
            field,
            format!("O campo '{field}' é obrigatório e não pode estar vazio."),
            format!("Informe um texto não vazio em '{field}'."),
        ));
    }
    Ok(trimmed.to_string())
}

/// Validates and normalizes an ISO 3166-1 alpha-2 country code (e.g. `"BR"`, `"US"`).
pub fn validate_country_code(raw: &str) -> Result<String, AppError> {
    let normalized = raw.trim().to_ascii_uppercase();
    if normalized.len() != 2 || !normalized.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(AppError::validation(
            "country",
            format!("Código de país inválido: '{raw}'."),
            "Use exatamente 2 letras no padrão ISO 3166-1 alfa-2 (ex.: \"BR\", \"US\").",
        ));
    }
    Ok(normalized)
}

/// Validates a restore point name (non-empty ASCII alphanumeric, `-` or `_`, max 100 chars).
pub fn validate_restore_point_name(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::validation(
            "name",
            "O nome do ponto de restauração não pode estar vazio.",
            "Informe um nome descritivo usando letras, dígitos, '-' ou '_' (ex.: \"pre-importacao\").",
        ));
    }
    if trimmed.len() > 100
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(AppError::validation(
            "name",
            format!("Nome inválido para ponto de restauração: '{trimmed}'."),
            "Use até 100 caracteres contendo apenas letras ASCII, dígitos, '-' ou '_'.",
        ));
    }
    Ok(trimmed.to_string())
}

/// All institutions, accounts, and assets indexed by id for deterministic domain calculations.
pub struct DomainMaps {
    pub institutions: BTreeMap<i64, Institution>,
    pub accounts: BTreeMap<i64, Account>,
    pub assets: BTreeMap<i64, Asset>,
}

/// Complete domain maps, reprocessed state, market inputs, allocation classes,
/// persisted snapshots, and evaluated positions as of a reference date.
pub struct EvaluatedPortfolio {
    pub maps: DomainMaps,
    pub state: ReprocessedState,
    pub evaluations: Vec<PositionValuation>,
    pub entries: Vec<LedgerEntry>,
    pub prices: Vec<Price>,
    pub snapshots: Vec<PortfolioSnapshot>,
    pub allocation_classes: BTreeMap<i64, AllocationClass>,
    pub asset_kind_classes: Vec<AssetKindClass>,
    pub asset_class_ids: BTreeMap<i64, i64>,
}

/// Loads the Brazilian business calendar covering `[start_year..=end_year]` merged with
/// any additional holidays persisted in `holiday` for `BR`.
pub fn load_br_calendar(
    store: &dyn StoreRead,
    start_year: i16,
    end_year: i16,
) -> Result<BusinessCalendar, AppError> {
    let lo = start_year.min(end_year);
    let hi = start_year.max(end_year);
    let mut calendar = BusinessCalendar::br_national(lo, hi);
    for h in store.list_holidays(Some(BR_CALENDAR))? {
        calendar.add_holiday(h.date);
    }
    Ok(calendar)
}

/// Loads all institutions, accounts, and assets indexed by id for deterministic domain calculations.
pub fn load_domain_maps(store: &dyn StoreRead) -> Result<DomainMaps, AppError> {
    let institutions = store
        .list_all_institutions()?
        .into_iter()
        .map(|i| (i.id, i))
        .collect();
    let accounts = store
        .list_all_accounts()?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
    let assets = store
        .list_all_assets()?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
    Ok(DomainMaps {
        institutions,
        accounts,
        assets,
    })
}

/// Reprocesses all active ledger entries and replaces the derived tables (`position`,
/// `holding`, `lot` and `tax_assessment`).
pub fn reprocess_and_persist(
    store: &mut dyn StoreWrite,
    accounts: &BTreeMap<i64, Account>,
    assets: &BTreeMap<i64, Asset>,
) -> Result<ReprocessedState, AppError> {
    let active_entries = store.list_all_active_entries()?;
    let state = reprocess_ledger(&active_entries, accounts, assets, None)?;
    store.replace_derived_state(&state)?;
    crate::capabilities::tax::rebuild_tax_assessments(
        store,
        &active_entries,
        accounts,
        assets,
        &state,
    )?;
    Ok(state)
}

/// Computes before/after [`PositionEffect`] entries for all touched or changed `(account_id, asset_id)` pairs.
pub fn compute_position_effects(
    before: &ReprocessedState,
    after: &ReprocessedState,
    accounts: &BTreeMap<i64, Account>,
    explicit_keys: &BTreeSet<(i64, i64)>,
) -> Vec<PositionEffect> {
    let mut keys: BTreeSet<(i64, i64)> = explicit_keys.clone();
    for p in &before.positions {
        keys.insert((p.account_id, p.asset_id));
    }
    for p in &after.positions {
        keys.insert((p.account_id, p.asset_id));
    }

    let mut effects = Vec::new();
    for (account_id, asset_id) in keys {
        let qty_before = before
            .position(account_id, asset_id)
            .map(|p| p.quantity)
            .unwrap_or_else(Quantity::zero);
        let qty_after = after
            .position(account_id, asset_id)
            .map(|p| p.quantity)
            .unwrap_or_else(Quantity::zero);

        let jurisdiction = accounts.get(&account_id).map(|a| a.jurisdiction);
        let avg_before = jurisdiction
            .and_then(|j| before.holding(asset_id, j))
            .filter(|h| !h.quantity.is_zero())
            .map(|h| round_output_2(h.avg_price_brl));
        let avg_after = jurisdiction
            .and_then(|j| after.holding(asset_id, j))
            .filter(|h| !h.quantity.is_zero())
            .map(|h| round_output_2(h.avg_price_brl));

        let changed = qty_before != qty_after || avg_before != avg_after;
        if changed || explicit_keys.contains(&(account_id, asset_id)) {
            effects.push(PositionEffect {
                account_id,
                asset_id,
                quantity_before: qty_before,
                quantity_after: qty_after,
                avg_price_before: avg_before,
                avg_price_after: avg_after,
            });
        }
    }

    effects
}

/// Evaluates all positions deterministically as of `as_of` across all 4 valuation methods
/// (`market_price`, `curve`, `fund_quota`, `declared`) with PTAX conversion, allocation classes,
/// and persisted daily snapshots.
pub fn evaluate_as_of(store: &dyn StoreRead, as_of: Date) -> Result<EvaluatedPortfolio, AppError> {
    let maps = load_domain_maps(store)?;
    let entries = store.list_all_active_entries()?;
    let state = reprocess_ledger(&entries, &maps.accounts, &maps.assets, Some(as_of))?;
    let valuations = store.list_all_active_valuations()?;
    let prices = store.list_all_prices()?;
    let fx_rates = store.list_all_fx_rates()?;
    let indices = store.list_all_index_values()?;

    let min_year = state
        .lots
        .iter()
        .map(|l| l.date.year())
        .chain(entries.iter().map(|e| e.date.year()))
        .chain(std::iter::once(as_of.year() - 1))
        .min()
        .unwrap_or(as_of.year() - 1);
    let max_year = as_of.year() + 1;
    let calendar = load_br_calendar(store, min_year, max_year)?;

    let evaluations = evaluate_positions_with_market(&MarketEvaluationInput {
        positions: &state.positions,
        holdings: &state.holdings,
        lots: &state.lots,
        valuations: &valuations,
        prices: &prices,
        fx_rates: &fx_rates,
        indices: &indices,
        accounts: &maps.accounts,
        assets: &maps.assets,
        calendar: &calendar,
        as_of,
    });

    let snapshots = store.list_portfolio_snapshots(&SnapshotFilter {
        from: None,
        to: Some(as_of),
    })?;
    let allocation_classes = store
        .list_allocation_classes(true)?
        .into_iter()
        .map(|c| (c.id, c))
        .collect();
    let asset_kind_classes = store.list_asset_kind_classes()?;
    let asset_class_ids = store.get_asset_allocation_class_map()?;

    Ok(EvaluatedPortfolio {
        maps,
        state,
        evaluations,
        entries,
        prices,
        snapshots,
        allocation_classes,
        asset_kind_classes,
        asset_class_ids,
    })
}
