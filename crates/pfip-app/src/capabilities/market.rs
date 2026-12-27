use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jiff::civil::Date;
use pfip_domain::{
    AssetKind, AssetStatus, Currency, FxRate, IndexAccumulation, IndexKind, IndexValue, Price,
    ValuationMethod, compute_index_accumulation, resolve_ptax_sell,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::audit::AuditEffect;
use crate::capabilities::common::{
    PageInfo, load_br_calendar, load_domain_maps, paginate_fetched, paginate_vec,
    parse_page_params, validate_non_empty,
};
use crate::capability::{Capability, Level, PreparedFuture, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    FxFilter, IndexFilter, MarketRefreshBatch, MarketRefreshFailure, MarketRefreshPort,
    MarketRefreshRequest, PriceFilter, SnapshotFilter, Store, StoreExt, StoreRead, StoreWrite,
    UpsertPrice,
};

const DEFAULT_INDEX_CODES: [&str; 7] = [
    "CDI",
    "SELIC",
    "SELIC_META",
    "IPCA",
    "IGPM",
    "IBOV",
    "US_EQUITY",
];

// ============================================================================
// 27. price_get
// ============================================================================

/// Parâmetros para consultar a cotação de um ativo numa data ou série num período.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceGetInput {
    /// Identificador único do ativo.
    pub asset_id: i64,
    /// Data pontual (`AAAA-MM-DD`); retorna a última cotação disponível até essa data (exclusivo com `from`/`to`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub date: Option<Date>,
    /// Data inicial inclusiva da série (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Data final inclusiva da série (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Cotação pontual ou série paginada de cotações de um ativo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceGetOutput {
    /// Identificador do ativo consultado.
    pub asset_id: i64,
    /// Código de negociação do ativo, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_symbol: Option<String>,
    /// Nome legível do ativo.
    pub asset_name: String,
    /// Cotações retornadas na página atual (ou o registro pontual mais recente até `date`).
    pub items: Vec<Price>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct PriceGet;

impl Capability for PriceGet {
    const NAME: &'static str = "price_get";
    const TITLE: &'static str = "Consultar cotações de um ativo";
    const DESCRIPTION: &'static str = "Consulta a cotação de fechamento de um ativo em uma data específica (com fallback para a última cotação disponível até aquela data) ou a série histórica em um período (`from`..`to`), com paginação. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Market;
    const PHASE: u8 = 1;
    const HTTP: bool = true;

    type Input = PriceGetInput;
    type Output = PriceGetOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let Some(asset) = store.get_asset(input.asset_id)? else {
            return Err(AppError::not_found(
                format!("Ativo {} não encontrado.", input.asset_id),
                Vec::new(),
            ));
        };

        if input.date.is_some() && (input.from.is_some() || input.to.is_some()) {
            return Err(AppError::validation(
                "date",
                "Não informe `date` junto com `from` ou `to`.",
                "Use `date` para consulta pontual ou `from`/`to` para série histórica.",
            ));
        }

        if let Some(target_date) = input.date {
            let items = store
                .get_latest_price(asset.id, target_date)?
                .into_iter()
                .collect();
            return Ok(PriceGetOutput {
                asset_id: asset.id,
                asset_symbol: asset.symbol,
                asset_name: asset.name,
                items,
                page: PageInfo::default(),
            });
        }

        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        if let (Some(from), Some(to)) = (input.from, input.to)
            && from > to
        {
            return Err(AppError::validation(
                "from",
                format!("A data inicial ({from}) não pode ser posterior à data final ({to})."),
                "Ajuste o intervalo `from` .. `to`.",
            ));
        }

        let fetched = store.list_prices(&PriceFilter {
            asset_id: Some(asset.id),
            from: input.from,
            to: input.to,
            source: None,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);

        Ok(PriceGetOutput {
            asset_id: asset.id,
            asset_symbol: asset.symbol,
            asset_name: asset.name,
            items,
            page,
        })
    }
}

// ============================================================================
// 28. price_record
// ============================================================================

/// Dados para registrar manualmente a cotação de fechamento de um ativo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceRecordInput {
    /// Identificador do ativo.
    pub asset_id: i64,
    /// Data civil da cotação (`AAAA-MM-DD`), igual ou anterior à data atual.
    #[schemars(with = "String")]
    pub date: Date,
    /// Preço de fechamento em texto decimal exato (estritamente positivo).
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub close: Decimal,
    /// Moeda da cotação (padrão: moeda cadastrada do ativo).
    #[serde(default)]
    pub currency: Option<Currency>,
    /// Quando verdadeiro, valida e simula o efeito sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado do registro manual de uma cotação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceRecordOutput {
    /// Cotação registrada com `source = "manual"`.
    pub price: Price,
    /// Verdadeiro quando substituiu uma cotação previamente existente na mesma data.
    pub replaced_existing: bool,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct PriceRecord;

impl Capability for PriceRecord {
    const NAME: &'static str = "price_record";
    const TITLE: &'static str = "Registrar cotação manual";
    const DESCRIPTION: &'static str = "Registra manualmente a cotação de fechamento de um ativo em uma data (`source = manual`). Cotações manuais prevalecem sobre cotações externas para o mesmo ativo e data. Suporta `dry_run`, `idempotency_key` e desfazer via `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Market;
    const PHASE: u8 = 1;
    const HTTP: bool = false;

    type Input = PriceRecordInput;
    type Output = PriceRecordOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn run_write(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        input: Self::Input,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let Some(asset) = store.get_asset(input.asset_id)? else {
            return Err(AppError::not_found(
                format!("Ativo {} não encontrado.", input.asset_id),
                Vec::new(),
            ));
        };
        if input.close <= Decimal::ZERO {
            return Err(AppError::validation(
                "close",
                "A cotação de fechamento deve ser estritamente positiva.",
                "Informe um valor decimal maior que zero em `close`.",
            ));
        }
        let as_of = ctx.effective_as_of();
        if input.date > as_of {
            return Err(AppError::validation(
                "date",
                format!(
                    "A data da cotação ({}) está no futuro em relação à data atual ({as_of}).",
                    input.date
                ),
                "Informe uma data igual ou anterior à data atual.",
            ));
        }
        let currency = match input.currency {
            Some(c) => Currency::new(c.as_str())?,
            None => asset.currency,
        };

        let before = store.get_price(input.asset_id, input.date)?;
        let replaced_existing = before.is_some();
        let price = store.upsert_price(&UpsertPrice {
            asset_id: input.asset_id,
            date: input.date,
            close: input.close,
            currency,
            source: "manual".to_string(),
            collected_at: ctx.clock.now_utc_iso(),
            suspect: false,
        })?;

        let effect = AuditEffect::PriceRecord {
            before,
            after: price.clone(),
        };

        Ok(WriteOutcome::new(
            PriceRecordOutput {
                price,
                replaced_existing,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 29. price_refresh
// ============================================================================

/// Parâmetros para atualizar cotações, taxas PTAX e índices nas fontes externas.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceRefreshInput {
    /// Data civil de referência da coleta (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
    /// Lista opcional de identificadores de ativos; quando omitida, coleta ativos com posição ativa.
    #[serde(default)]
    pub asset_ids: Option<Vec<i64>>,
    /// Quando verdadeiro, restringe a coleta a criptoativos e stablecoins.
    #[serde(default)]
    pub only_crypto: bool,
    /// Indica se deve atualizar taxas de câmbio PTAX (padrão: verdadeiro, exceto quando `only_crypto` é verdadeiro e `fx_from` não vem).
    #[serde(default)]
    pub include_fx: Option<bool>,
    /// Data inicial da PTAX (`AAAA-MM-DD`), não posterior a `as_of`. Sem ela, a PTAX vem dos 10 dias até `as_of`; com ela, desde essa data. Use para um lote com lançamentos em dólar mais antigos, como pede o bloqueio `missing_fx_rate`. Liga a PTAX mesmo com `only_crypto`; com `include_fx` falso, é recusada.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub fx_from: Option<Date>,
    /// Indica se deve atualizar índices de mercado (padrão: verdadeiro, exceto quando `only_crypto` é verdadeiro).
    #[serde(default)]
    pub include_indices: Option<bool>,
    /// Quando verdadeiro, executa a coleta e simula a gravação sem persistir no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resumo da coleta e persistência de dados de mercado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceRefreshOutput {
    /// Data civil de referência usada na coleta (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub as_of: Date,
    /// Quantidade de ativos enviados para atualização.
    pub assets_requested: usize,
    /// Quantidade de cotações gravadas (ou simuladas em `dry_run`).
    pub prices_saved: usize,
    /// Quantidade de taxas PTAX gravadas (ou simuladas em `dry_run`).
    pub fx_rates_saved: usize,
    /// Quantidade de observações de índices gravadas (ou simuladas em `dry_run`).
    pub index_values_saved: usize,
    /// Quantidade de feriados gravados (ou simulados em `dry_run`).
    pub holidays_saved: usize,
    /// Consumo incremental de orçamento mensal por fonte externa.
    pub usage_deltas: BTreeMap<String, i64>,
    /// Avisos não fatais gerados durante a coleta.
    pub warnings: Vec<String>,
    /// Falhas individuais de fontes externas (não impedem a gravação das demais fontes).
    pub failures: Vec<MarketRefreshFailure>,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

struct PreparedPriceRefresh {
    as_of: Date,
    month: String,
    assets_requested: usize,
    batch: MarketRefreshBatch,
}

pub struct PriceRefresh;

impl Capability for PriceRefresh {
    const NAME: &'static str = "price_refresh";
    const TITLE: &'static str = "Atualizar cotações e dados de mercado";
    const DESCRIPTION: &'static str = "Busca cotações de fechamento, taxas PTAX e índices de mercado nas fontes externas configuradas para os ativos com posição ativa, respeitando o orçamento mensal de chamadas. A PTAX vem dos 10 dias até `as_of`; com `fx_from`, desde essa data, para um lote com lançamentos em dólar mais antigos (bloqueio `missing_fx_rate`). As chamadas externas acontecem fora da transação de gravação. Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Market;
    const PHASE: u8 = 1;
    const SCENARIO: bool = false;
    const HTTP: bool = false;
    const OPEN_WORLD_HINT: bool = true;

    type Input = PriceRefreshInput;
    type Output = PriceRefreshOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn prepare_write<'a>(
        ctx: &'a Ctx,
        store: &'a Arc<dyn Store>,
        market: &'a Arc<dyn MarketRefreshPort>,
        input: &'a Self::Input,
    ) -> PreparedFuture<'a> {
        Box::pin(async move {
            let as_of = ctx.effective_as_of();
            let month = format!("{:04}-{:02}", as_of.year(), as_of.month());
            let fx_from = input.fx_from;
            if let Some(from) = fx_from {
                if from > as_of {
                    return Err(AppError::validation(
                        "fx_from",
                        format!(
                            "A data inicial da PTAX ({from}) é posterior à data de referência ({as_of})."
                        ),
                        "Informe em `fx_from` uma data igual ou anterior a `as_of`.",
                    ));
                }
                if input.include_fx == Some(false) {
                    return Err(AppError::validation(
                        "fx_from",
                        "`fx_from` pede a PTAX, e `include_fx` está falso.",
                        "Retire `include_fx` ou envie-o verdadeiro.",
                    ));
                }
            }
            let include_fx = input
                .include_fx
                .unwrap_or(!input.only_crypto || fx_from.is_some());
            let include_indices = input.include_indices.unwrap_or(!input.only_crypto);
            let requested_ids = input.asset_ids.clone();
            let only_crypto = input.only_crypto;
            let month_for_read = month.clone();

            // Step 1: Read snapshot of target assets, latest prices, and monthly budget usage.
            let request = store
                .with_read(move |reader| {
                    let maps = load_domain_maps(reader)?;
                    let target_assets = if let Some(ids) = requested_ids {
                        let mut selected = Vec::with_capacity(ids.len());
                        let mut seen = BTreeSet::new();
                        for id in ids {
                            if !seen.insert(id) {
                                continue;
                            }
                            let Some(asset) = maps.assets.get(&id) else {
                                return Err(AppError::not_found(
                                    format!("Ativo {id} não encontrado."),
                                    Vec::new(),
                                ));
                            };
                            if !only_crypto
                                || matches!(asset.kind, AssetKind::Crypto | AssetKind::Stablecoin)
                            {
                                selected.push(asset.clone());
                            }
                        }
                        selected
                    } else {
                        let active_asset_ids: BTreeSet<i64> = reader
                            .list_positions()?
                            .into_iter()
                            .filter(|p| p.quantity.is_positive())
                            .map(|p| p.asset_id)
                            .collect();
                        active_asset_ids
                            .into_iter()
                            .filter_map(|id| maps.assets.get(&id))
                            .filter(|asset| asset.status == AssetStatus::Active)
                            .filter(|asset| {
                                if only_crypto {
                                    matches!(asset.kind, AssetKind::Crypto | AssetKind::Stablecoin)
                                } else {
                                    matches!(
                                        asset.kind.valuation_method(),
                                        ValuationMethod::MarketPrice | ValuationMethod::FundQuota
                                    )
                                }
                            })
                            .cloned()
                            .collect()
                    };

                    let mut latest_prices = BTreeMap::new();
                    for asset in &target_assets {
                        if let Some(p) = reader.get_latest_price(asset.id, as_of)? {
                            latest_prices.insert(asset.id, p);
                        }
                    }

                    let mut currencies_set: BTreeSet<Currency> = BTreeSet::new();
                    if include_fx {
                        currencies_set.insert(Currency::new("USD")?);
                        for asset in maps.assets.values() {
                            if !asset.currency.is_brl() {
                                currencies_set.insert(asset.currency.clone());
                            }
                        }
                        for acct in maps.accounts.values() {
                            if !acct.currency.is_brl() {
                                currencies_set.insert(acct.currency.clone());
                            }
                        }
                    }

                    let index_codes = if include_indices {
                        DEFAULT_INDEX_CODES.iter().map(|s| s.to_string()).collect()
                    } else {
                        Vec::new()
                    };

                    let mut index_coverage: BTreeMap<String, (Date, Date)> = BTreeMap::new();
                    let mut first_snapshot_date = None;
                    if include_indices {
                        for value in reader.list_all_index_values()? {
                            let code = value.index_code.trim().to_ascii_uppercase();
                            index_coverage
                                .entry(code)
                                .and_modify(|(first, last)| {
                                    *first = (*first).min(value.date);
                                    *last = (*last).max(value.date);
                                })
                                .or_insert((value.date, value.date));
                        }
                        first_snapshot_date = reader
                            .list_portfolio_snapshots(&SnapshotFilter::default())?
                            .first()
                            .map(|s| s.date);
                    }

                    let current_usage = reader.list_market_usage(Some(&month_for_read))?;

                    Ok(MarketRefreshRequest {
                        as_of,
                        month: month_for_read,
                        assets: target_assets,
                        latest_prices,
                        include_fx,
                        fx_from,
                        currencies: currencies_set.into_iter().collect(),
                        include_indices,
                        index_codes,
                        index_coverage,
                        first_snapshot_date,
                        current_usage,
                    })
                })
                .await?;

            let assets_requested = request.assets.len();

            // Step 2: Execute external market data collection OUTSIDE any DB transaction.
            let batch = market.refresh(&request).await?;

            Ok(Box::new(PreparedPriceRefresh {
                as_of,
                month,
                assets_requested,
                batch,
            }) as Box<dyn Any + Send>)
        })
    }

    fn run_write_with_prepared(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        _input: Self::Input,
        prepared: Box<dyn Any + Send>,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let prepared = prepared.downcast::<PreparedPriceRefresh>().map_err(|_| {
            AppError::internal(
                "price-refresh-prepared-cast",
                "Estado interno inesperado durante a gravação de `price_refresh`.",
            )
        })?;

        let PreparedPriceRefresh {
            as_of,
            month,
            assets_requested,
            batch,
        } = *prepared;

        let mut prices_saved = 0_usize;
        for price in &batch.prices {
            if price.close <= Decimal::ZERO {
                continue;
            }
            let saved = store.upsert_price(price)?;
            // Count as saved when this upsert wrote or updated the record
            // (if an existing manual price prevailed over an external source, do not double-count).
            if saved.source == price.source
                && saved.close == price.close
                && saved.date == price.date
            {
                prices_saved += 1;
            }
        }

        let mut fx_rates_saved = 0_usize;
        for fx in &batch.fx_rates {
            if fx.buy <= Decimal::ZERO || fx.sell <= Decimal::ZERO {
                continue;
            }
            store.upsert_fx_rate(fx)?;
            fx_rates_saved += 1;
        }

        let mut index_values_saved = 0_usize;
        for idx in &batch.index_values {
            store.upsert_index_value(idx)?;
            index_values_saved += 1;
        }

        let mut holidays_saved = 0_usize;
        for h in &batch.holidays {
            store.upsert_holiday(h)?;
            holidays_saved += 1;
        }

        for (source, &delta) in &batch.usage_deltas {
            if delta > 0 {
                store.increment_market_usage(source, &month, delta)?;
            }
        }

        let effect = AuditEffect::PriceRefresh {
            as_of,
            prices_saved,
            fx_rates_saved,
            index_values_saved,
            holidays_saved,
        };

        Ok(WriteOutcome::new(
            PriceRefreshOutput {
                as_of,
                assets_requested,
                prices_saved,
                fx_rates_saved,
                index_values_saved,
                holidays_saved,
                usage_deltas: batch.usage_deltas,
                warnings: batch.warnings,
                failures: batch.failures,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}

// ============================================================================
// 30. index_get
// ============================================================================

/// Parâmetros para consultar a série e o acumulado de um índice de mercado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexGetInput {
    /// Código do índice (`CDI`, `SELIC`, `SELIC_META`, `IPCA`, `IGPM`, `IBOV`, `US_EQUITY`).
    pub index_code: String,
    /// Data inicial inclusiva (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Data final inclusiva (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Série histórica paginada e acumulado exato de um índice de mercado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexGetOutput {
    /// Código normalizado em maiúsculas do índice consultado.
    pub index_code: String,
    /// Acumulado exato calculado sobre toda a série no período solicitado, quando aplicável.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accumulation: Option<IndexAccumulation>,
    /// Observações do índice na página atual em ordem cronológica.
    pub items: Vec<IndexValue>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct IndexGet;

impl Capability for IndexGet {
    const NAME: &'static str = "index_get";
    const TITLE: &'static str = "Consultar índice de mercado";
    const DESCRIPTION: &'static str = "Retorna a série histórica e o acumulado exato de um índice de mercado (`CDI`, `SELIC`, `SELIC_META`, `IPCA`, `IGPM`, `IBOV`, `US_EQUITY`) em um período (`from`..`to`), com paginação. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Market;
    const PHASE: u8 = 1;
    const HTTP: bool = true;

    type Input = IndexGetInput;
    type Output = IndexGetOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let code = validate_non_empty("index_code", &input.index_code)?.to_ascii_uppercase();
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        if let (Some(from), Some(to)) = (input.from, input.to)
            && from > to
        {
            return Err(AppError::validation(
                "from",
                format!("A data inicial ({from}) não pode ser posterior à data final ({to})."),
                "Ajuste o intervalo `from` .. `to`.",
            ));
        }

        let full_series = store.list_index_values(&IndexFilter {
            index_code: Some(code.clone()),
            from: input.from,
            to: input.to,
            limit: 0,
            offset: 0,
        })?;

        let accumulation = IndexKind::for_code(&code)
            .and_then(|kind| compute_index_accumulation(&code, kind, &full_series));

        let (items, page) = paginate_vec(full_series, limit, offset);
        Ok(IndexGetOutput {
            index_code: code,
            accumulation,
            items,
            page,
        })
    }
}

// ============================================================================
// 31. fx_get
// ============================================================================

/// Parâmetros para consultar a taxa PTAX de uma moeda numa data ou série num período.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FxGetInput {
    /// Moeda consultada frente ao BRL (código ISO 4217 de 3 letras, ex.: `"USD"`, `"EUR"`).
    pub currency: Currency,
    /// Data pontual (`AAAA-MM-DD`); aplica fallback para o dia útil anterior em fins de semana/feriados (exclusivo com `from`/`to`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub date: Option<Date>,
    /// Data inicial inclusiva da série (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    /// Data final inclusiva da série (`AAAA-MM-DD`).
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Taxa PTAX pontual (com indicação de fallback) ou série histórica paginada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FxGetOutput {
    /// Moeda consultada.
    pub currency: Currency,
    /// Data pontual solicitada, quando a consulta foi por `date`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub requested_date: Option<Date>,
    /// Taxa PTAX efetivamente resolvida para `requested_date`, quando encontrada.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<FxRate>,
    /// Verdadeiro quando a taxa resolvida veio de um dia útil anterior à `requested_date`.
    pub fallback_applied: bool,
    /// Série de taxas PTAX retornadas na página atual (ou o item único resolvido para `date`).
    pub items: Vec<FxRate>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct FxGet;

impl Capability for FxGet {
    const NAME: &'static str = "fx_get";
    const TITLE: &'static str = "Consultar taxa de câmbio PTAX";
    const DESCRIPTION: &'static str = "Consulta a taxa PTAX (compra e venda) de uma moeda estrangeira frente ao BRL em uma data específica (com fallback automático para o dia útil anterior em fins de semana e feriados) ou a série histórica em um período (`from`..`to`), com paginação. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Market;
    const PHASE: u8 = 1;
    const HTTP: bool = true;

    type Input = FxGetInput;
    type Output = FxGetOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let currency = Currency::new(input.currency.as_str())?;
        if input.date.is_some() && (input.from.is_some() || input.to.is_some()) {
            return Err(AppError::validation(
                "date",
                "Não informe `date` junto com `from` ou `to`.",
                "Use `date` para consulta pontual ou `from`/`to` para série histórica.",
            ));
        }

        if let Some(req_date) = input.date {
            if currency.is_brl() {
                let identity = FxRate {
                    currency: currency.clone(),
                    date: req_date,
                    buy: Decimal::ONE,
                    sell: Decimal::ONE,
                    source: "identity".to_string(),
                    collected_at: String::new(),
                };
                return Ok(FxGetOutput {
                    currency,
                    requested_date: Some(req_date),
                    resolved: Some(identity.clone()),
                    fallback_applied: false,
                    items: vec![identity],
                    page: PageInfo::default(),
                });
            }

            let rates = store.list_fx_rates(&FxFilter {
                currency: Some(currency.clone()),
                from: None,
                to: Some(req_date),
                limit: 0,
                offset: 0,
            })?;
            let calendar = load_br_calendar(store, req_date.year() - 1, req_date.year())?;
            let resolved = resolve_ptax_sell(&currency, req_date, &rates, &calendar).and_then(
                |(_, resolved_date)| rates.iter().find(|r| r.date == resolved_date).cloned(),
            );
            let fallback_applied = resolved.as_ref().is_some_and(|r| r.date != req_date);
            let items = resolved.clone().into_iter().collect();

            return Ok(FxGetOutput {
                currency,
                requested_date: Some(req_date),
                resolved,
                fallback_applied,
                items,
                page: PageInfo::default(),
            });
        }

        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        if let (Some(from), Some(to)) = (input.from, input.to)
            && from > to
        {
            return Err(AppError::validation(
                "from",
                format!("A data inicial ({from}) não pode ser posterior à data final ({to})."),
                "Ajuste o intervalo `from` .. `to`.",
            ));
        }

        let fetched = store.list_fx_rates(&FxFilter {
            currency: Some(currency.clone()),
            from: input.from,
            to: input.to,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);

        Ok(FxGetOutput {
            currency,
            requested_date: None,
            resolved: None,
            fallback_applied: false,
            items,
            page,
        })
    }
}
