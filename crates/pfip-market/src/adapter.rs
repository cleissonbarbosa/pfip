use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use async_trait::async_trait;
use jiff::civil::Date;
use jiff::{Span, Timestamp};
use pfip_app::{
    AppError, MarketRefreshBatch, MarketRefreshFailure, MarketRefreshPort, MarketRefreshRequest,
    PriceHistoryFile, PriceHistoryQuote, UpsertFxRate, UpsertHoliday, UpsertIndexValue,
    UpsertPrice,
};
use pfip_domain::{Asset, AssetKind, Currency};
use rust_decimal::Decimal;

use crate::cotahist::parse_cotahist;
use crate::parsers::normalize_cnpj;
use crate::provider::{MarketClient, RefreshBatchRequest};
use crate::types::{BudgetStatus, MarketSource, QuotedPrice, is_price_suspect};

/// Index code of the Ibovespa level, collected from brapi as `^BVSP`.
const IBOV_CODE: &str = "IBOV";
const IBOV_BRAPI_SYMBOL: &str = "^BVSP";
/// Index code of the US equity proxy, collected from Twelve Data as the ETF `IVV` (in dollars).
const US_EQUITY_CODE: &str = "US_EQUITY";
const US_EQUITY_TWELVEDATA_SYMBOL: &str = "IVV";
/// Central Bank series loaded back to the first snapshot (`docs/integracoes/dados-de-mercado.md`).
const BACKFILL_SGS_CODES: [&str; 3] = ["CDI", "SELIC", "IPCA"];
/// Longest window of one SGS query (source limit for daily series).
const SGS_MAX_YEARS_PER_QUERY: i16 = 10;

/// All upstream market sources tracked by [`MarketClient::budget`].
const ALL_SOURCES: [MarketSource; 8] = [
    MarketSource::BcbSgs,
    MarketSource::BcbPtax,
    MarketSource::TesouroTransparente,
    MarketSource::Cvm,
    MarketSource::Brapi,
    MarketSource::CoinGecko,
    MarketSource::TwelveData,
    MarketSource::BrasilApi,
];

/// Adapter bridging [`MarketClient`] to the application-layer [`MarketRefreshPort`] boundary.
///
/// Translates domain [`Asset`] metadata (never quantities or balances) into a fault-isolated
/// [`RefreshBatchRequest`], evaluates suspect prices against prior closes, records per-source
/// budget deltas, and maps individual source failures into [`MarketRefreshFailure`].
#[derive(Debug, Clone)]
pub struct MarketRefreshAdapter(pub Arc<MarketClient>);

impl MarketRefreshAdapter {
    /// Creates a new [`MarketRefreshAdapter`] wrapping `client`.
    pub fn new(client: Arc<MarketClient>) -> Self {
        Self(client)
    }

    /// Returns a reference to the underlying [`MarketClient`].
    pub fn client(&self) -> &Arc<MarketClient> {
        &self.0
    }
}

#[async_trait]
impl MarketRefreshPort for MarketRefreshAdapter {
    async fn refresh(
        &self,
        request: &MarketRefreshRequest,
    ) -> Result<MarketRefreshBatch, AppError> {
        // 1. Synchronize in-memory budget tracker with persisted DB usage for this month
        //    and capture pre-call counts so we report exact per-source deltas.
        let budget = self.0.budget();
        for rec in &request.current_usage {
            if rec.month == request.month
                && let Some(source) = parse_market_source(&rec.source)
            {
                let persisted = u32::try_from(rec.calls.max(0)).unwrap_or(u32::MAX);
                let current = budget.current_usage(source, &request.month);
                if persisted > current {
                    budget.seed_usage(source, &request.month, persisted);
                }
            }
        }
        let before_usage: BTreeMap<MarketSource, u32> = ALL_SOURCES
            .iter()
            .map(|&src| (src, budget.current_usage(src, &request.month)))
            .collect();

        // 2. Build fault-isolated batch request using ONLY asset identifiers/symbols/dates
        //    (privacy rule: never send quantities, balances, or account info upstream).
        let mut batch_out = MarketRefreshBatch::default();

        let mut brapi_map: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        let mut twelvedata_map: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        let mut twelvedata_ranges: BTreeMap<String, (Date, Date)> = BTreeMap::new();
        let mut coingecko_map: BTreeMap<String, Vec<(i64, Currency)>> = BTreeMap::new();
        let mut cvm_map: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        let mut tesouro_map: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        let mut tesouro_titles_set: BTreeSet<String> = BTreeSet::new();
        let mut tesouro_title_by_asset: BTreeMap<i64, String> = BTreeMap::new();
        let mut assets_by_id: BTreeMap<i64, &Asset> = BTreeMap::new();

        for asset in &request.assets {
            assets_by_id.insert(asset.id, asset);

            // Avoid redundant upstream calls when we already hold a price on or after `as_of`.
            if request
                .latest_prices
                .get(&asset.id)
                .is_some_and(|p| p.date >= request.as_of)
            {
                continue;
            }

            match asset.kind {
                AssetKind::StockBr
                | AssetKind::Fii
                | AssetKind::Fiagro
                | AssetKind::EtfBr
                | AssetKind::EtfFixedIncomeBr
                | AssetKind::Bdr => match normalized_symbol(asset) {
                    Some(sym) => {
                        brapi_map.entry(sym).or_default().push(asset.id);
                    }
                    None => {
                        batch_out.warnings.push(format!(
                            "Ativo '{}' (id {}) sem símbolo cadastrado para consulta na brapi.",
                            asset.name, asset.id
                        ));
                    }
                },
                AssetKind::Treasury => match tesouro_title_for_asset(asset) {
                    Some(title) => {
                        let key = title.to_ascii_lowercase();
                        tesouro_title_by_asset.insert(asset.id, title.clone());
                        tesouro_titles_set.insert(title);
                        tesouro_map.entry(key).or_default().push(asset.id);
                    }
                    None => {
                        batch_out.warnings.push(format!(
                            "Título do Tesouro '{}' (id {}) sem título identificado (`tesouro_title`) para consulta.",
                            asset.name, asset.id
                        ));
                    }
                },
                AssetKind::Fund => match cnpj_for_asset(asset) {
                    Some(cnpj_digits) => {
                        cvm_map.entry(cnpj_digits).or_default().push(asset.id);
                    }
                    None => {
                        batch_out.warnings.push(format!(
                            "Fundo '{}' (id {}) sem CNPJ cadastrado em `identifiers.cnpj` para consulta na CVM.",
                            asset.name, asset.id
                        ));
                    }
                },
                AssetKind::Crypto | AssetKind::Stablecoin => match coingecko_id_for_asset(asset) {
                    Some(cg_id) => {
                        coingecko_map
                            .entry(cg_id)
                            .or_default()
                            .push((asset.id, asset.currency.clone()));
                    }
                    None => {
                        batch_out.warnings.push(format!(
                            "Criptoativo '{}' (id {}) sem `identifiers.coingecko_id` para consulta na CoinGecko.",
                            asset.name, asset.id
                        ));
                    }
                },
                AssetKind::StockForeign | AssetKind::EtfForeign | AssetKind::Reit => {
                    match normalized_symbol(asset) {
                        Some(sym) => {
                            let from = request
                                .latest_prices
                                .get(&asset.id)
                                .map(|p| p.date)
                                .filter(|&d| d <= request.as_of)
                                .unwrap_or_else(|| shift_days(request.as_of, -7));
                            twelvedata_map
                                .entry(sym.clone())
                                .or_default()
                                .push(asset.id);
                            twelvedata_ranges
                                .entry(sym)
                                .and_modify(|(existing_from, _)| {
                                    if from < *existing_from {
                                        *existing_from = from;
                                    }
                                })
                                .or_insert((from, request.as_of));
                        }
                        None => {
                            batch_out.warnings.push(format!(
                                "Ativo estrangeiro '{}' (id {}) sem símbolo cadastrado para consulta na Twelve Data.",
                                asset.name, asset.id
                            ));
                        }
                    }
                }
                AssetKind::BankBond
                | AssetKind::ExemptBond
                | AssetKind::CorporateBond
                | AssetKind::Cash
                | AssetKind::Pension
                | AssetKind::Fgts
                | AssetKind::TradingBalance
                | AssetKind::RealEstate
                | AssetKind::Vehicle => {}
            }
        }

        // FX (BCB PTAX USD/BRL): the 10 days before `as_of`, or from `fx_from` when earlier.
        let ptax_usd_range =
            if request.include_fx && request.currencies.iter().any(|c| c.as_str() == "USD") {
                let default_from = shift_days(request.as_of, -10);
                let from = request
                    .fx_from
                    .map_or(default_from, |fx_from| fx_from.min(default_from));
                Some((from, request.as_of))
            } else {
                None
            };

        // Indices (BCB SGS)
        let mut sgs_seen: BTreeSet<u32> = BTreeSet::new();
        let mut sgs_series: Vec<(u32, Date, Date)> = Vec::new();
        if request.include_indices {
            for code in &request.index_codes {
                if let Some((series_id, lookback_days)) = sgs_series_for_index_code(code)
                    && sgs_seen.insert(series_id)
                {
                    let code_upper = code.trim().to_ascii_uppercase();
                    let coverage = request.index_coverage.get(&code_upper).copied();
                    let mut from = shift_days(request.as_of, -lookback_days);
                    // Catch up from the day after the last stored value.
                    if let Some((_, last)) = coverage {
                        from = from.min(shift_days(last, 1));
                    }
                    // Load back to the first snapshot when the stored series starts later.
                    if BACKFILL_SGS_CODES.contains(&code_upper.as_str())
                        && let Some(first_snapshot) = request.first_snapshot_date
                        && coverage.is_none_or(|(first, _)| first > first_snapshot)
                    {
                        from = from.min(first_snapshot);
                    }
                    for (chunk_from, chunk_to) in sgs_windows(from, request.as_of) {
                        sgs_series.push((series_id, chunk_from, chunk_to));
                    }
                }
            }
        }

        // CVM monthly ZIP for current month (if any funds need updating)
        let cvm_months = if cvm_map.is_empty() {
            Vec::new()
        } else {
            vec![(
                request.as_of.year(),
                request.as_of.month(),
                cvm_map.keys().cloned().collect(),
            )]
        };

        let tesouro_titles = (!tesouro_titles_set.is_empty())
            .then(|| tesouro_titles_set.into_iter().collect::<Vec<_>>());

        let holiday_years = if request.include_indices {
            vec![request.as_of.year()]
        } else {
            Vec::new()
        };

        let batch_req = RefreshBatchRequest {
            sgs_series,
            ptax_usd_range,
            tesouro_titles,
            cvm_months,
            brapi_symbols: brapi_map.keys().cloned().collect(),
            coingecko_ids: coingecko_map.keys().cloned().collect(),
            coingecko_fallback_date: request.as_of,
            twelvedata_requests: twelvedata_ranges
                .into_iter()
                .map(|(sym, (from, to))| (sym, from, to))
                .collect(),
            holiday_years,
        };

        // 3. Execute upstream HTTP batch outside any database transaction.
        let result = self.0.fetch_batch(&request.month, &batch_req).await;
        let collected_at = Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ").to_string();

        // 3b. Level indices used as performance benchmarks (Ibovespa and US equities).
        if request.include_indices {
            self.collect_level_indices(request, &collected_at, &mut batch_out)
                .await;
        }

        // 4. Reverse-map collected quotes back to `asset_id`, sorting by date per asset
        //    so `is_price_suspect` checks each quote sequentially against its prior close.
        let mut quotes_by_asset: BTreeMap<i64, Vec<&QuotedPrice>> = BTreeMap::new();
        for quote in &result.prices {
            match quote.source {
                MarketSource::Brapi => {
                    let sym = quote.symbol.trim().to_ascii_uppercase();
                    if let Some(ids) = brapi_map.get(&sym) {
                        for &asset_id in ids {
                            quotes_by_asset.entry(asset_id).or_default().push(quote);
                        }
                    }
                }
                MarketSource::TwelveData => {
                    let sym = quote.symbol.trim().to_ascii_uppercase();
                    if let Some(ids) = twelvedata_map.get(&sym) {
                        for &asset_id in ids {
                            quotes_by_asset.entry(asset_id).or_default().push(quote);
                        }
                    }
                }
                MarketSource::CoinGecko => {
                    let cg_id = quote.symbol.trim().to_ascii_lowercase();
                    if let Some(entries) = coingecko_map.get(&cg_id) {
                        for (asset_id, asset_currency) in entries {
                            let target_currency = if asset_currency.is_brl() {
                                Currency::brl()
                            } else {
                                Currency::usd()
                            };
                            if quote.currency == target_currency {
                                quotes_by_asset.entry(*asset_id).or_default().push(quote);
                            }
                        }
                    }
                }
                MarketSource::Cvm => {
                    let digits = normalize_cnpj(&quote.symbol);
                    if let Some(ids) = cvm_map.get(&digits) {
                        for &asset_id in ids {
                            quotes_by_asset.entry(asset_id).or_default().push(quote);
                        }
                    }
                }
                MarketSource::TesouroTransparente => {
                    let key = quote.symbol.trim().to_ascii_lowercase();
                    if let Some(ids) = tesouro_map.get(&key) {
                        for &asset_id in ids {
                            quotes_by_asset.entry(asset_id).or_default().push(quote);
                        }
                    } else {
                        // Also allow prefix matching when an asset specified base title type.
                        for (filter_key, ids) in &tesouro_map {
                            if key.starts_with(filter_key) {
                                for &asset_id in ids {
                                    quotes_by_asset.entry(asset_id).or_default().push(quote);
                                }
                            }
                        }
                    }
                }
                MarketSource::BcbSgs | MarketSource::BcbPtax | MarketSource::BrasilApi => {}
            }
        }

        // A Tesouro title the file does not have would stay unpriced without a word
        // (docs/integracoes/dados-de-mercado.md, "Título fora do arquivo").
        let tesouro_failed = result
            .errors
            .iter()
            .any(|err| err.source == MarketSource::TesouroTransparente);
        if !tesouro_failed {
            for (asset_id, title) in &tesouro_title_by_asset {
                if quotes_by_asset.contains_key(asset_id) {
                    continue;
                }
                let name = assets_by_id
                    .get(asset_id)
                    .map_or(title.as_str(), |a| a.name.as_str());
                batch_out.warnings.push(format!(
                    "Título do Tesouro '{name}' (id {asset_id}) não encontrado no arquivo do Tesouro Transparente, procurado como '{title}'. Confira o nome do título, ou informe em `identifiers.tesouro_title` o tipo e o ano de vencimento como estão no arquivo. Enquanto isso, a cotação pode ser informada com `price_record`."
                ));
            }
        }

        for (asset_id, mut quotes) in quotes_by_asset {
            quotes.sort_by_key(|q| q.date);
            let mut running_prev: Option<(Date, Decimal)> = request
                .latest_prices
                .get(&asset_id)
                .map(|p| (p.date, p.close));

            for quote in quotes {
                let prev_close = running_prev
                    .filter(|(prev_date, _)| *prev_date < quote.date)
                    .map(|(_, close)| close);
                let suspect = quote.suspect || is_price_suspect(prev_close, quote.close);

                if suspect {
                    let label = assets_by_id
                        .get(&asset_id)
                        .and_then(|a| a.symbol.as_deref().or(Some(a.name.as_str())))
                        .unwrap_or("ativo");
                    batch_out.warnings.push(format!(
                        "Cotação suspeita detectada para '{label}' em {} (fonte: {}).",
                        quote.date,
                        quote.source.as_str()
                    ));
                }

                batch_out.prices.push(UpsertPrice {
                    asset_id,
                    date: quote.date,
                    close: quote.close,
                    currency: quote.currency.clone(),
                    source: quote.source.as_str().to_string(),
                    collected_at: collected_at.clone(),
                    suspect,
                });

                if !suspect && quote.close > Decimal::ZERO {
                    running_prev = Some((quote.date, quote.close));
                }
            }
        }

        // 5. Map FX rates, index values, holidays, and non-fatal failures.
        for fx in result.fx_rates {
            batch_out.fx_rates.push(UpsertFxRate {
                currency: fx.currency,
                date: fx.date,
                buy: fx.buy,
                sell: fx.sell,
                source: fx.source.as_str().to_string(),
                collected_at: collected_at.clone(),
            });
        }

        for idx in result.index_values {
            batch_out.index_values.push(UpsertIndexValue {
                index_code: idx.index_code,
                date: idx.date,
                value: idx.value,
                source: idx.source.as_str().to_string(),
                collected_at: collected_at.clone(),
            });
        }

        for h in result.holidays {
            batch_out.holidays.push(UpsertHoliday {
                calendar: h.calendar,
                date: h.date,
                name: h.name,
            });
        }

        for err in result.errors {
            batch_out.failures.push(MarketRefreshFailure {
                source: err.source.as_str().to_string(),
                target: Some(err.target),
                message: err.error.to_string(),
            });
        }

        // 6. Compute exact per-source usage deltas and emit budget warning if >= threshold.
        for src in ALL_SOURCES {
            let before = before_usage.get(&src).copied().unwrap_or(0);
            let after = budget.current_usage(src, &request.month);
            let delta = after.saturating_sub(before);
            if delta > 0 {
                batch_out
                    .usage_deltas
                    .insert(src.as_str().to_string(), i64::from(delta));
                if let BudgetStatus::Warning { used, limit } = budget.status(src, &request.month) {
                    batch_out.warnings.push(format!(
                        "Orçamento mensal de {} próximo do limite ({used}/{limit} chamadas em {}).",
                        src.display_name(),
                        request.month
                    ));
                }
            }
        }

        Ok(batch_out)
    }

    fn read_price_history(
        &self,
        content: &[u8],
        symbols: &BTreeSet<String>,
    ) -> Result<PriceHistoryFile, AppError> {
        let parsed = parse_cotahist(content, symbols).map_err(|e| {
            AppError::validation(
                "path",
                e.to_string(),
                "Use o arquivo anual `COTAHIST.AAAA.TXT` da B3, ou o `.ZIP` que o contém, sem alterações.",
            )
        })?;
        Ok(PriceHistoryFile {
            year: parsed.year,
            records_read: parsed.records_read,
            quotes: parsed
                .quotes
                .into_iter()
                .map(|q| PriceHistoryQuote {
                    symbol: q.symbol,
                    date: q.date,
                    close: q.close,
                })
                .collect(),
        })
    }
}

impl MarketRefreshAdapter {
    /// Collects the Ibovespa (brapi `^BVSP`) and the US equity proxy (Twelve Data `IVV`) into
    /// `index_value`. A missing key skips the index with a warning; a failing source is
    /// reported and never blocks the rest of the refresh.
    async fn collect_level_indices(
        &self,
        request: &MarketRefreshRequest,
        collected_at: &str,
        out: &mut MarketRefreshBatch,
    ) {
        let wants = |code: &str| {
            request
                .index_codes
                .iter()
                .any(|c| c.trim().eq_ignore_ascii_case(code))
        };
        let needs_backfill = |code: &str| {
            let coverage = request.index_coverage.get(code).copied();
            match (coverage, request.first_snapshot_date) {
                (None, _) => true,
                (Some((first, _)), Some(first_snapshot)) => first > first_snapshot,
                (Some(_), None) => false,
            }
        };
        let mut push = |code: &str, quotes: Vec<QuotedPrice>, source: MarketSource| {
            for quote in quotes {
                if quote.close > Decimal::ZERO {
                    out.index_values.push(UpsertIndexValue {
                        index_code: code.to_string(),
                        date: quote.date,
                        value: quote.close,
                        source: source.as_str().to_string(),
                        collected_at: collected_at.to_string(),
                    });
                }
            }
        };

        let mut warnings = Vec::new();
        let mut failures = Vec::new();

        if wants(IBOV_CODE) {
            if self.0.has_brapi_token() {
                let recent = request
                    .index_coverage
                    .get(IBOV_CODE)
                    .is_some_and(|(_, last)| *last >= shift_days(request.as_of, -20));
                let range = if recent && !needs_backfill(IBOV_CODE) {
                    "1mo"
                } else {
                    "3mo"
                };
                match self
                    .0
                    .fetch_brapi_quote_with_range(&request.month, IBOV_BRAPI_SYMBOL, range)
                    .await
                {
                    Ok(quotes) => push(IBOV_CODE, quotes, MarketSource::Brapi),
                    Err(error) => failures.push(MarketRefreshFailure {
                        source: MarketSource::Brapi.as_str().to_string(),
                        target: Some(IBOV_CODE.to_string()),
                        message: error.to_string(),
                    }),
                }
            } else {
                warnings.push(
                    "Ibovespa (`IBOV`) não atualizado: a brapi exige a chave (`brapi_token`) para o índice `^BVSP`."
                        .to_string(),
                );
            }
        }

        if wants(US_EQUITY_CODE) {
            if self.0.has_twelvedata_api_key() {
                let last = request
                    .index_coverage
                    .get(US_EQUITY_CODE)
                    .map(|(_, last)| *last);
                let from = match (needs_backfill(US_EQUITY_CODE), request.first_snapshot_date) {
                    (true, Some(first_snapshot)) => shift_days(first_snapshot, -7),
                    _ => last
                        .map(|d| d.min(shift_days(request.as_of, -10)))
                        .unwrap_or_else(|| shift_days(request.as_of, -10)),
                };
                match self
                    .0
                    .fetch_twelvedata_timeseries(
                        &request.month,
                        US_EQUITY_TWELVEDATA_SYMBOL,
                        from,
                        request.as_of,
                    )
                    .await
                {
                    Ok(quotes) => push(US_EQUITY_CODE, quotes, MarketSource::TwelveData),
                    Err(error) => failures.push(MarketRefreshFailure {
                        source: MarketSource::TwelveData.as_str().to_string(),
                        target: Some(US_EQUITY_CODE.to_string()),
                        message: error.to_string(),
                    }),
                }
            } else {
                warnings.push(
                    "Índice dos EUA (`US_EQUITY`) não atualizado: falta a chave da Twelve Data (`twelvedata_api_key`)."
                        .to_string(),
                );
            }
        }

        out.warnings.extend(warnings);
        out.failures.extend(failures);
    }
}

/// Splits `[from, to]` into consecutive windows of at most [`SGS_MAX_YEARS_PER_QUERY`] years.
fn sgs_windows(from: Date, to: Date) -> Vec<(Date, Date)> {
    let mut windows = Vec::new();
    let mut start = from;
    while start <= to {
        let limit = start
            .checked_add(Span::new().years(SGS_MAX_YEARS_PER_QUERY))
            .ok()
            .and_then(|d| d.yesterday().ok())
            .unwrap_or(to);
        let end = limit.min(to);
        windows.push((start, end));
        match end.tomorrow() {
            Ok(next) => start = next,
            Err(_) => break,
        }
    }
    windows
}

fn shift_days(date: Date, days: i32) -> Date {
    date.checked_add(Span::new().days(days))
        .expect("date within supported civil range")
}

fn normalized_symbol(asset: &Asset) -> Option<String> {
    asset
        .symbol
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase)
}

fn identifier_str(asset: &Asset, keys: &[&str]) -> Option<String> {
    let obj = asset.identifiers.as_object()?;
    for key in keys {
        if let Some(val) = obj.get(*key).and_then(|v| v.as_str()) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn coingecko_id_for_asset(asset: &Asset) -> Option<String> {
    identifier_str(asset, &["coingecko_id"]).map(|s| s.to_ascii_lowercase())
}

fn cnpj_for_asset(asset: &Asset) -> Option<String> {
    let raw = identifier_str(asset, &["cnpj", "fund_cnpj"])?;
    let digits = normalize_cnpj(&raw);
    (!digits.is_empty()).then_some(digits)
}

/// The key of the asset's title in the Tesouro Transparente file, type and maturity year
/// (docs/integracoes/dados-de-mercado.md, "Identificação do título"): `identifiers.tesouro_title`
/// as it is, or else the name, with the year of a Renda+ or Educa+ moved to the maturity.
fn tesouro_title_for_asset(asset: &Asset) -> Option<String> {
    if let Some(title) = identifier_str(asset, &["tesouro_title", "title"]) {
        return Some(collapse_spaces(&title));
    }
    let name = collapse_spaces(&asset.name);
    if !name.is_empty() {
        return Some(tesouro_maturity_key(&name).unwrap_or(name));
    }
    asset
        .symbol
        .as_deref()
        .map(collapse_spaces)
        .filter(|s| !s.is_empty())
}

/// Titles named after the year their monthly payments start (the conversion), which the
/// Tesouro Transparente file keys by the maturity, on December 15 of the conversion year plus
/// the years given (docs/integracoes/dados-de-mercado.md, "Identificação do título"). Each
/// entry: the names, lowercase and without the year; the type in the file; the years to add.
const TESOURO_CONVERSION_TITLES: &[(&[&str], &str, i16)] = &[
    (
        &["tesouro renda+ aposentadoria extra", "tesouro renda+"],
        "Tesouro Renda+ Aposentadoria Extra",
        19,
    ),
    (&["tesouro educa+"], "Tesouro Educa+", 4),
];

/// The maturity key of a Renda+ or Educa+ named by its conversion year:
/// "Tesouro Renda+ Aposentadoria Extra 2065" -> "Tesouro Renda+ Aposentadoria Extra 2084".
fn tesouro_maturity_key(name: &str) -> Option<String> {
    let (title, year) = name.rsplit_once(' ')?;
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: i16 = year.parse().ok()?;
    let title = title.to_ascii_lowercase();
    TESOURO_CONVERSION_TITLES
        .iter()
        .find(|(names, _, _)| names.contains(&title.as_str()))
        .map(|(_, file_type, years)| format!("{file_type} {}", year + years))
}

fn collapse_spaces(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn sgs_series_for_index_code(code: &str) -> Option<(u32, i32)> {
    match code.trim().to_ascii_uppercase().as_str() {
        "SELIC" => Some((11, 30)),
        "CDI" => Some((12, 30)),
        "SELIC_META" => Some((432, 30)),
        "IPCA" => Some((433, 180)),
        "IGPM" => Some((189, 180)),
        _ => None,
    }
}

fn parse_market_source(raw: &str) -> Option<MarketSource> {
    match raw.trim() {
        "bcb_sgs" => Some(MarketSource::BcbSgs),
        "bcb_ptax" => Some(MarketSource::BcbPtax),
        "tesouro_transparente" => Some(MarketSource::TesouroTransparente),
        "cvm" => Some(MarketSource::Cvm),
        "brapi" => Some(MarketSource::Brapi),
        "coingecko" => Some(MarketSource::CoinGecko),
        "twelvedata" => Some(MarketSource::TwelveData),
        "brasilapi" => Some(MarketSource::BrasilApi),
        _ => None,
    }
}
