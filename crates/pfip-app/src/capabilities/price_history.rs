//! `price_history_import`: imports the B3 annual quotes file (`COTAHIST.AAAA`) into `price`.
//!
//! The file is read and parsed outside the write transaction (`prepare_write`), through the
//! market port, so `pfip-app` does not depend on the parser. Inside the transaction only the
//! quotes of catalog assets without a price on that date are saved, then the daily snapshots
//! from the first imported date to the last existing snapshot are rebuilt.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use jiff::civil::Date;
use pfip_domain::{AssetKind, Currency};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::audit::{AuditEffect, ImportedPriceDates};
use crate::capabilities::common::validate_non_empty;
use crate::capability::{Capability, Level, PreparedFuture, Toolset, WriteOutcome};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{
    MarketRefreshPort, PriceFilter, PriceHistoryFile, SnapshotFilter, Store, StoreExt, StoreWrite,
    UpsertPrice,
};
use crate::snapshots::{calendar_days, rebuild_snapshots};

/// `price.source` of the quotes saved from the B3 annual file.
pub const PRICE_HISTORY_SOURCE: &str = "b3_cotahist";

/// Largest file accepted (the uncompressed annual file is a few hundred megabytes).
const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;

/// Asset kinds traded on B3 whose `symbol` is matched against the file's trading codes.
pub fn is_b3_traded(kind: AssetKind) -> bool {
    matches!(
        kind,
        AssetKind::StockBr
            | AssetKind::Fii
            | AssetKind::Fiagro
            | AssetKind::EtfBr
            | AssetKind::EtfFixedIncomeBr
            | AssetKind::Bdr
    )
}

fn normalize_symbol(symbol: &str) -> String {
    symbol.trim().to_uppercase()
}

/// Parâmetros de `price_history_import`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceHistoryImportInput {
    /// Caminho local de um `COTAHIST.AAAA.TXT` ou de um `.ZIP` com um único arquivo desse tipo.
    pub path: String,
    /// Quando verdadeiro, lê e conta sem gravar.
    #[serde(default)]
    pub dry_run: bool,
    /// Motivo gravado na trilha de auditoria.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Chave de idempotência válida por 7 dias.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Cotações de um ativo encontradas no arquivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportedAssetPrices {
    pub asset_id: i64,
    pub symbol: String,
    /// Primeiro pregão do ativo no arquivo.
    #[schemars(with = "String")]
    pub first_date: Date,
    /// Último pregão do ativo no arquivo.
    #[schemars(with = "String")]
    pub last_date: Date,
    /// Cotações gravadas (as já existentes não contam).
    pub prices: usize,
}

/// Intervalo de retratos diários refeitos.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotsRebuilt {
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub from: Option<Date>,
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub to: Option<Date>,
    pub days: usize,
}

/// Saída de `price_history_import`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriceHistoryImportOutput {
    pub file_name: String,
    pub sha256: String,
    pub year: i16,
    /// Registros de cotação (`01`) lidos no arquivo.
    pub records_read: usize,
    /// Cotações do mercado à vista com código igual ao de um ativo do catálogo.
    pub quotes_matched: usize,
    pub prices_saved: usize,
    /// Cotações mantidas porque o ativo já tinha cotação na data.
    pub skipped_existing: usize,
    pub assets: Vec<ImportedAssetPrices>,
    pub snapshots_rebuilt: SnapshotsRebuilt,
    pub dry_run: bool,
    #[serde(default)]
    pub audit_id: Option<i64>,
}

struct PreparedHistory {
    file_name: String,
    sha256: String,
    file: PriceHistoryFile,
}

fn read_file(raw_path: &str) -> Result<(String, Vec<u8>), AppError> {
    let path_str = validate_non_empty("path", raw_path)?;
    let path = Path::new(&path_str);
    let meta = std::fs::metadata(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            AppError::not_found(
                format!("Arquivo '{path_str}' não encontrado no disco."),
                Vec::new(),
            )
        } else {
            AppError::validation(
                "path",
                format!("Não foi possível acessar o arquivo '{path_str}': {err}"),
                "Verifique o caminho e as permissões de leitura do arquivo.",
            )
        }
    })?;
    if !meta.is_file() {
        return Err(AppError::validation(
            "path",
            format!("O caminho '{path_str}' não aponta para um arquivo regular."),
            "Informe o caminho do COTAHIST.AAAA.TXT ou do .ZIP baixado da B3.",
        ));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(AppError::limit_exceeded(
            "path",
            format!(
                "O arquivo tem {} bytes, acima do limite de {MAX_FILE_BYTES} bytes.",
                meta.len()
            ),
            "Use o arquivo anual original da B3 (COTAHIST.AAAA), compactado ou não.",
        ));
    }
    let bytes = std::fs::read(path).map_err(|err| {
        AppError::validation(
            "path",
            format!("Falha ao ler o arquivo '{path_str}': {err}"),
            "Verifique se o arquivo está legível.",
        )
    })?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| "COTAHIST".to_string());
    Ok((file_name, bytes))
}

pub struct PriceHistoryImport;

impl Capability for PriceHistoryImport {
    const NAME: &'static str = "price_history_import";
    const TITLE: &'static str = "Importar cotações históricas da B3";
    const DESCRIPTION: &'static str = "Importa o arquivo anual de cotações históricas da B3 (`COTAHIST.AAAA.TXT`, ou o `.ZIP` com ele) a partir de um caminho local: grava o fechamento (`PREULT ÷ FATCOT`) do mercado à vista dos ativos do catálogo negociados na B3 cujo `symbol` é igual ao código de negociação, com fonte `b3_cotahist`, sem sobrescrever cotação já gravada, e refaz os retratos diários desde a primeira data importada. Serve para calcular a rentabilidade de períodos anteriores ao início da coleta diária. Suporta `dry_run`, `idempotency_key` e desfazer via `audit_undo`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Market;
    const PHASE: u8 = 4;
    const HTTP: bool = false;

    type Input = PriceHistoryImportInput;
    type Output = PriceHistoryImportOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            dry_run: input.dry_run,
            idempotency_key: input.idempotency_key.clone(),
            reason: input.reason.clone(),
            ..CallOptions::default()
        }
    }

    fn set_write_meta(output: &mut Self::Output, dry_run: bool, audit_id: Option<i64>) {
        output.dry_run = dry_run;
        output.audit_id = audit_id;
    }

    fn prepare_write<'a>(
        _ctx: &'a Ctx,
        store: &'a Arc<dyn Store>,
        market: &'a Arc<dyn MarketRefreshPort>,
        input: &'a Self::Input,
    ) -> PreparedFuture<'a> {
        Box::pin(async move {
            let (file_name, bytes) = read_file(&input.path)?;
            let sha256 = hex::encode(Sha256::digest(&bytes));
            let symbols: BTreeSet<String> = store
                .with_read(|reader| {
                    Ok(reader
                        .list_all_assets()?
                        .into_iter()
                        .filter(|a| is_b3_traded(a.kind))
                        .filter_map(|a| a.symbol.as_deref().map(normalize_symbol))
                        .filter(|s| !s.is_empty())
                        .collect())
                })
                .await?;
            let file = market.read_price_history(&bytes, &symbols)?;
            Ok(Box::new(PreparedHistory {
                file_name,
                sha256,
                file,
            }) as Box<dyn Any + Send>)
        })
    }

    fn run_write_with_prepared(
        ctx: &Ctx,
        store: &mut dyn StoreWrite,
        _input: Self::Input,
        prepared: Box<dyn Any + Send>,
    ) -> Result<WriteOutcome<Self::Output>, AppError> {
        let prepared = prepared.downcast::<PreparedHistory>().map_err(|_| {
            AppError::internal(
                "price-history-prepared-cast",
                "Estado interno inesperado durante a gravação de `price_history_import`.",
            )
        })?;
        let PreparedHistory {
            file_name,
            sha256,
            file,
        } = *prepared;
        let dry_run = ctx.options.dry_run;
        let as_of = ctx.effective_as_of();
        if file.year > as_of.year() {
            return Err(AppError::validation(
                "path",
                format!(
                    "O arquivo é do ano {}, posterior à data atual ({as_of}).",
                    file.year
                ),
                "Use um arquivo anual de um ano já iniciado.",
            ));
        }
        let invalid = |e: jiff::Error| AppError::internal("price-history-date", format!("{e}"));
        let year_from = Date::new(file.year, 1, 1).map_err(invalid)?;
        let year_to = Date::new(file.year, 12, 31).map_err(invalid)?;

        let mut assets_by_symbol: BTreeMap<String, Vec<(i64, String)>> = BTreeMap::new();
        for asset in store.list_all_assets()? {
            if !is_b3_traded(asset.kind) {
                continue;
            }
            if let Some(symbol) = asset.symbol.as_deref().map(normalize_symbol)
                && !symbol.is_empty()
            {
                assets_by_symbol
                    .entry(symbol.clone())
                    .or_default()
                    .push((asset.id, symbol));
            }
        }
        let mut existing: BTreeSet<(i64, Date)> = store
            .list_prices(&PriceFilter {
                from: Some(year_from),
                to: Some(year_to),
                ..PriceFilter::default()
            })?
            .into_iter()
            .map(|p| (p.asset_id, p.date))
            .collect();

        let collected_at = ctx.clock.now_utc_iso();
        let mut quotes_matched = 0_usize;
        let mut skipped_existing = 0_usize;
        let mut inserted: BTreeMap<i64, Vec<Date>> = BTreeMap::new();
        let mut per_asset: BTreeMap<i64, (String, Date, Date)> = BTreeMap::new();
        for quote in &file.quotes {
            if quote.date > as_of || quote.close <= Decimal::ZERO {
                continue;
            }
            let Some(targets) = assets_by_symbol.get(&normalize_symbol(&quote.symbol)) else {
                continue;
            };
            for (asset_id, symbol) in targets {
                quotes_matched += 1;
                per_asset
                    .entry(*asset_id)
                    .and_modify(|(_, first, last)| {
                        *first = (*first).min(quote.date);
                        *last = (*last).max(quote.date);
                    })
                    .or_insert_with(|| (symbol.clone(), quote.date, quote.date));
                if !existing.insert((*asset_id, quote.date)) {
                    skipped_existing += 1;
                    continue;
                }
                if !dry_run {
                    store.upsert_price(&UpsertPrice {
                        asset_id: *asset_id,
                        date: quote.date,
                        close: quote.close,
                        currency: Currency::brl(),
                        source: PRICE_HISTORY_SOURCE.to_string(),
                        collected_at: collected_at.clone(),
                        suspect: false,
                    })?;
                }
                inserted.entry(*asset_id).or_default().push(quote.date);
            }
        }
        let prices_saved: usize = inserted.values().map(Vec::len).sum();

        // Snapshots from the first imported date (not before the first entry) to the last one.
        let first_imported = inserted.values().flatten().min().copied();
        let first_entry = store
            .list_all_active_entries()?
            .iter()
            .map(|e| e.date)
            .min();
        let last_snapshot = store
            .list_portfolio_snapshots(&SnapshotFilter::default())?
            .iter()
            .map(|s| s.date)
            .max();
        let mut snapshots_rebuilt = SnapshotsRebuilt::default();
        if let (Some(imported), Some(entry), Some(last)) =
            (first_imported, first_entry, last_snapshot)
        {
            let from = imported.max(entry);
            if from <= last {
                let dates = calendar_days(from, last)?;
                if !dry_run {
                    rebuild_snapshots(store, &dates, &collected_at)?;
                }
                snapshots_rebuilt = SnapshotsRebuilt {
                    from: Some(from),
                    to: Some(last),
                    days: dates.len(),
                };
            }
        }

        let assets = {
            let mut rows: Vec<ImportedAssetPrices> = per_asset
                .into_iter()
                .map(
                    |(asset_id, (symbol, first_date, last_date))| ImportedAssetPrices {
                        asset_id,
                        symbol,
                        first_date,
                        last_date,
                        prices: inserted.get(&asset_id).map_or(0, Vec::len),
                    },
                )
                .collect();
            rows.sort_by(|a, b| a.symbol.cmp(&b.symbol).then(a.asset_id.cmp(&b.asset_id)));
            rows
        };

        let effect = AuditEffect::PriceHistoryImport {
            file_name: file_name.clone(),
            sha256: sha256.clone(),
            year: file.year,
            inserted: inserted
                .into_iter()
                .map(|(asset_id, dates)| ImportedPriceDates { asset_id, dates })
                .collect(),
            snapshots_from: snapshots_rebuilt.from,
            snapshots_to: snapshots_rebuilt.to,
        };

        Ok(WriteOutcome::new(
            PriceHistoryImportOutput {
                file_name,
                sha256,
                year: file.year,
                records_read: file.records_read,
                quotes_matched,
                prices_saved,
                skipped_existing,
                assets,
                snapshots_rebuilt,
                dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}
