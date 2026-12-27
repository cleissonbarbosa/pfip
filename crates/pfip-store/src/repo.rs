//! FerrousDB implementations of `pfip_app::ports::StoreRead` and `StoreWrite`.
//!
//! All SQL queries live strictly inside this module (within `pfip-store`), using positional
//! parameters (`?1`, `?2`, ...) and strict FerrousDB types without implicit coercion.
//!
//! FERROUSDB(FDB-14): Column `"key"` in `idempotency_key` and `setting` must always be
//! double-quoted in SQL statements.

use pfip_app::ports::DatabaseFile;
use std::collections::BTreeMap;

use ferrous_db::{Connection, DataType, ErrorCode, FerrousDBError, Output, Param, ResultSet};
use jiff::Timestamp;
use jiff::civil::Date;
use pfip_app::{
    AccountFilter, AlertFilter, AlertRecord, AllocationPolicyRecord, AllocationPolicyStatus,
    ApiToken, AppError, AssetFilter, AuditEntry, AuditFilter, BatchIssue, BatchValidationResult,
    CashflowMonthRecord, DashboardLoginCodeRecord, DashboardSessionRecord, DecisionFilter,
    DecisionRecord, DocumentFilter, DocumentKind, DocumentRecord, DocumentWithContent, EntryFilter,
    FxFilter, IdempotencyRecord, ImportBatchFilter, ImportBatchRecord, ImportBatchStatus,
    ImportDeclaredPositionRecord, ImportEntryRecord, ImportEntryStatus, IndexFilter,
    InsertLedgerEntry, InstitutionFilter, Level, MarketUsageRecord, NewAccount, NewAlert,
    NewAllocationPolicy, NewApiToken, NewAsset, NewAuditEntry, NewDecision, NewDocument, NewGoal,
    NewImportBatch, NewImportDeclaredPosition, NewImportEntry, NewInstitution, NewNotification,
    NewReport, NewScenario, NewStressScenario, NewTaxCarryforward, NewTaxPayment, NewValuation,
    NotificationRecord, NotificationStatus, PolicyTargetRecord, PriceFilter, ProposedNewAsset,
    ReportFilter, ReportKind, ReportRecord, RestorePointInfo, RoutineRecord, RoutineRunRecord,
    ScenarioRecord, SchemaColumn, SchemaObject, SchemaObjectKind, SearchHit, SearchQuery,
    SettingRecord, SnapshotFilter, SqlQueryResult, StoreRead, StoreWrite, StressScenarioRecord,
    TaxCarryforwardRecord, TaxPaymentRecord, TokenProfile, UpdateAccount, UpdateAsset,
    UpdateInstitution, UpdateLedgerEntryFields, UpsertAllocationClass, UpsertCashflowMonth,
    UpsertFxRate, UpsertHoliday, UpsertIndexValue, UpsertPrice, ValuationFilter,
    build_search_snippet, normalize_pt_text,
};
use pfip_domain::{
    Account, AccountKind, AccountStatus, AlertKind, AlertSeverity, AlertStatus, AlertSubjectKind,
    AllocationClass, Asset, AssetKind, AssetKindClass, AssetStatus, Currency, EntrySource,
    EntryType, FreshnessStatus, FxRate, Goal, GoalKind, GoalStatus, Holding, Holiday, IndexValue,
    Institution, InstitutionKind, Jurisdiction, LedgerEntry, Lot, NewWalletReading, PolicyRules,
    PortfolioSnapshot, Position, Price, Quantity, ReadingSource, ReprocessedState,
    SnapshotPosition, TrackingMode, Valuation, ValuationMethod, ValuationSource, WalletReading,
    canonical_decimal, parse_canonical_decimal,
};
use pfip_tax::{AssessmentRow, ReviewReason, TaxCategory};
use rust_decimal::Decimal;
use serde_json::Value;

use crate::runtime::{SqlQueryHandle, execute_sql_query_on_conn, sql_query_limits};

/// Read-only repository view backed by a FerrousDB connection.
pub struct FerrousReadTx<'a> {
    conn: &'a Connection,
    sql_query: Option<SqlQueryHandle>,
}

impl<'a> FerrousReadTx<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self {
            conn,
            sql_query: None,
        }
    }

    pub(crate) fn with_sql_query(conn: &'a Connection, sql_query: SqlQueryHandle) -> Self {
        Self {
            conn,
            sql_query: Some(sql_query),
        }
    }

    pub fn connection(&self) -> &Connection {
        self.conn
    }

    fn load_policy_targets(&self, policy_id: i64) -> Result<Vec<PolicyTargetRecord>, AppError> {
        let sql = format!(
            "SELECT {POLICY_TARGET_COLS} FROM policy_target \
             WHERE policy_id = ?1 \
             ORDER BY allocation_class_id ASC, id ASC"
        );
        let rs = self
            .conn
            .query_with(&sql, [Param::from(policy_id)])
            .map_err(|e| map_db_err(self.conn, e, "load_policy_targets", None))?;
        decode_rows(rs, decode_policy_target)
    }
}

/// Read-write repository view running inside an active FerrousDB transaction.
pub struct FerrousWriteTx<'a> {
    conn: &'a mut Connection,
    sql_query: Option<SqlQueryHandle>,
    pending_restore_points: Vec<String>,
}

impl<'a> FerrousWriteTx<'a> {
    pub fn new(conn: &'a mut Connection) -> Self {
        Self {
            conn,
            sql_query: None,
            pending_restore_points: Vec::new(),
        }
    }

    pub(crate) fn with_sql_query(conn: &'a mut Connection, sql_query: SqlQueryHandle) -> Self {
        Self {
            conn,
            sql_query: Some(sql_query),
            pending_restore_points: Vec::new(),
        }
    }

    pub fn connection(&self) -> &Connection {
        self.conn
    }

    pub fn connection_mut(&mut self) -> &mut Connection {
        self.conn
    }

    pub(crate) fn take_pending_restore_points(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_restore_points)
    }

    fn read_view(&self) -> FerrousReadTx<'_> {
        FerrousReadTx {
            conn: self.conn,
            sql_query: self.sql_query.clone(),
        }
    }
}

// ============================================================================
// Balance readings (`wallet_reading`, phase 8)
// ============================================================================
//
// Origin data, like `price`: rows are only inserted, never updated nor deleted. The inherent
// methods back `StoreRead::latest_wallet_readings` and `StoreWrite::insert_wallet_readings`.

impl FerrousReadTx<'_> {
    /// The latest reading of each (account, asset, network), of one account or of all,
    /// ordered by account, asset and network. The latest is the greatest `read_at`, and the
    /// greatest `id` between readings of the same instant.
    pub fn latest_wallet_readings(
        &self,
        account_id: Option<i64>,
    ) -> Result<Vec<WalletReading>, AppError> {
        let filter = if account_id.is_some() {
            "WHERE account_id = ?1"
        } else {
            ""
        };
        let sql = format!(
            "SELECT {WALLET_READING_COLS} FROM ( \
                 SELECT {WALLET_READING_COLS}, ROW_NUMBER() OVER ( \
                     PARTITION BY account_id, asset_id, network \
                     ORDER BY read_at DESC, id DESC) AS rn \
                 FROM wallet_reading {filter}) \
             WHERE rn = 1 \
             ORDER BY account_id ASC, asset_id ASC, network ASC"
        );
        let params: Vec<Param> = account_id.map(Param::from).into_iter().collect();
        let rs = self
            .conn
            .query_with(&sql, params)
            .map_err(|e| map_db_err(self.conn, e, "latest_wallet_readings", None))?;
        decode_rows(rs, decode_wallet_reading)
    }
}

impl FerrousWriteTx<'_> {
    /// Inserts the readings of one synchronization, in the caller's transaction, and returns
    /// them with their ids, in the given order.
    pub fn insert_wallet_readings(
        &mut self,
        readings: &[NewWalletReading],
    ) -> Result<Vec<WalletReading>, AppError> {
        let mut out = Vec::with_capacity(readings.len());
        for reading in readings {
            if reading.quantity < Decimal::ZERO {
                return Err(AppError::validation(
                    "quantity",
                    "A quantidade lida não pode ser negativa.",
                    "Grave a quantidade informada pela rede ou pela Coinbase, que é zero ou positiva.",
                ));
            }
            let result = self
                .conn
                .execute_with(
                    "INSERT INTO wallet_reading \
                     (account_id, asset_id, network, source, provider, quantity, block_ref, read_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) RETURNING id",
                    [
                        Param::from(reading.account_id),
                        Param::from(reading.asset_id),
                        Param::from(reading.network.as_str()),
                        Param::from(reading.source.as_str()),
                        Param::from(reading.provider.as_str()),
                        Param::from(canonical_decimal(reading.quantity)),
                        opt_str_param(reading.block_ref.as_deref()),
                        Param::from(reading.read_at.as_str()),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "insert_wallet_reading", None))?;
            let id = extract_returning_id(result, "insert_wallet_reading")?;
            out.push(WalletReading {
                id,
                account_id: reading.account_id,
                asset_id: reading.asset_id,
                network: reading.network.clone(),
                source: reading.source,
                provider: reading.provider.clone(),
                quantity: reading.quantity,
                block_ref: reading.block_ref.clone(),
                read_at: reading.read_at.clone(),
            });
        }
        Ok(out)
    }

    /// [`FerrousReadTx::latest_wallet_readings`] inside the write transaction.
    pub fn latest_wallet_readings(
        &self,
        account_id: Option<i64>,
    ) -> Result<Vec<WalletReading>, AppError> {
        self.read_view().latest_wallet_readings(account_id)
    }
}

// ============================================================================
// Error mapping & cell decoding helpers
// ============================================================================

fn map_db_err(
    conn: &Connection,
    err: FerrousDBError,
    op: &str,
    dup_field: Option<&str>,
) -> AppError {
    let diag = conn.diagnose(&err, None);
    tracing::error!(
        op,
        code = diag.code,
        variant = diag.variant,
        message = %diag.message,
        hint = ?diag.hint,
        "ferrousdb operation failed"
    );

    if diag.code == ErrorCode::Constraint.as_str() {
        let lower = diag.message.to_ascii_lowercase();
        if lower.contains("unique") || lower.contains("duplicate") || lower.contains("primary key")
        {
            return AppError::duplicate(
                dup_field.unwrap_or("id"),
                "Já existe um registro com essa chave única.",
                "Verifique os dados informados ou atualize o registro existente.",
            );
        }
        if lower.contains("foreign key") {
            if op.starts_with("delete_") {
                return AppError::conflict(
                    "Não é possível remover este registro porque existem outros registros vinculados.",
                    "Desfaça primeiro os registros dependentes antes de remover este item.",
                );
            }
            return AppError::not_found(
                "Registro relacionado não encontrado para a operação solicitada.",
                Vec::new(),
            );
        }
    }

    AppError::internal(format!("db-{op}"), "Erro interno de armazenamento.")
}

fn map_policy_db_err(conn: &Connection, err: FerrousDBError, op: &str) -> AppError {
    let diag = conn.diagnose(&err, None);
    let lower = diag.message.to_ascii_lowercase();
    if diag.code == ErrorCode::Constraint.as_str()
        && (lower.contains("idx_allocation_policy_active")
            || (lower.contains("unique") && lower.contains("status")))
    {
        tracing::error!(
            op,
            code = diag.code,
            variant = diag.variant,
            message = %diag.message,
            hint = ?diag.hint,
            "ferrousdb active policy unique constraint violated"
        );
        return AppError::conflict(
            "Já existe uma política ativa cadastrada.",
            "Arquive a política ativa anterior antes de ativar outra versão.",
        );
    }
    map_db_err(conn, err, op, Some("version"))
}

fn opt_str_param(value: Option<&str>) -> Param {
    match value {
        Some(s) => Param::from(s),
        None => Param::NULL,
    }
}

fn opt_i64_param(value: Option<i64>) -> Param {
    match value {
        Some(v) => Param::from(v),
        None => Param::NULL,
    }
}

fn opt_date_param(value: Option<Date>) -> Param {
    match value {
        Some(d) => Param::from(d.to_string()),
        None => Param::NULL,
    }
}

fn opt_dec_param(value: Option<Decimal>) -> Param {
    match value {
        Some(d) => Param::from(canonical_decimal(d)),
        None => Param::NULL,
    }
}

fn req_i64(row: &[Option<DataType>], idx: usize, col: &str) -> Result<i64, AppError> {
    match row.get(idx) {
        Some(Some(DataType::Integer(v))) => Ok(*v),
        _ => Err(AppError::internal(
            format!("decode-{col}"),
            "Erro interno ao ler identificador inteiro do armazenamento.",
        )),
    }
}

fn opt_i64(row: &[Option<DataType>], idx: usize, col: &str) -> Result<Option<i64>, AppError> {
    match row.get(idx) {
        Some(None) => Ok(None),
        Some(Some(DataType::Integer(v))) => Ok(Some(*v)),
        _ => Err(AppError::internal(
            format!("decode-{col}"),
            "Erro interno ao ler campo inteiro opcional do armazenamento.",
        )),
    }
}

fn req_str(row: &[Option<DataType>], idx: usize, col: &str) -> Result<String, AppError> {
    match row.get(idx) {
        Some(Some(DataType::Text(s))) => Ok(s.clone()),
        _ => Err(AppError::internal(
            format!("decode-{col}"),
            "Erro interno ao ler campo de texto do armazenamento.",
        )),
    }
}

fn opt_str(row: &[Option<DataType>], idx: usize, col: &str) -> Result<Option<String>, AppError> {
    match row.get(idx) {
        Some(None) => Ok(None),
        Some(Some(DataType::Text(s))) => Ok(Some(s.clone())),
        _ => Err(AppError::internal(
            format!("decode-{col}"),
            "Erro interno ao ler campo de texto opcional do armazenamento.",
        )),
    }
}

fn req_bool(row: &[Option<DataType>], idx: usize, col: &str) -> Result<bool, AppError> {
    match row.get(idx) {
        Some(Some(DataType::Boolean(b))) => Ok(*b),
        _ => Err(AppError::internal(
            format!("decode-{col}"),
            "Erro interno ao ler campo booleano do armazenamento.",
        )),
    }
}

fn req_blob(row: &[Option<DataType>], idx: usize, col: &str) -> Result<Vec<u8>, AppError> {
    match row.get(idx) {
        Some(Some(DataType::Blob(b))) => Ok(b.to_vec()),
        _ => Err(AppError::internal(
            format!("decode-{col}"),
            "Erro interno ao ler campo binário do armazenamento.",
        )),
    }
}

fn req_date(row: &[Option<DataType>], idx: usize, col: &str) -> Result<Date, AppError> {
    let raw = req_str(row, idx, col)?;
    raw.parse::<Date>().map_err(|_| {
        AppError::internal(
            format!("decode-date-{col}"),
            "Erro interno ao interpretar data armazenada.",
        )
    })
}

fn opt_date(row: &[Option<DataType>], idx: usize, col: &str) -> Result<Option<Date>, AppError> {
    match opt_str(row, idx, col)? {
        None => Ok(None),
        Some(raw) => raw.parse::<Date>().map(Some).map_err(|_| {
            AppError::internal(
                format!("decode-date-{col}"),
                "Erro interno ao interpretar data opcional armazenada.",
            )
        }),
    }
}

fn req_dec(row: &[Option<DataType>], idx: usize, col: &str) -> Result<Decimal, AppError> {
    let raw = req_str(row, idx, col)?;
    parse_canonical_decimal(&raw).map_err(|_| {
        AppError::internal(
            format!("decode-dec-{col}"),
            "Erro interno ao interpretar valor decimal armazenado.",
        )
    })
}

fn opt_dec(row: &[Option<DataType>], idx: usize, col: &str) -> Result<Option<Decimal>, AppError> {
    match opt_str(row, idx, col)? {
        None => Ok(None),
        Some(raw) => parse_canonical_decimal(&raw).map(Some).map_err(|_| {
            AppError::internal(
                format!("decode-dec-{col}"),
                "Erro interno ao interpretar valor decimal opcional armazenado.",
            )
        }),
    }
}

fn req_json(row: &[Option<DataType>], idx: usize, col: &str) -> Result<Value, AppError> {
    let raw = req_str(row, idx, col)?;
    serde_json::from_str(&raw).map_err(|_| {
        AppError::internal(
            format!("decode-json-{col}"),
            "Erro interno ao interpretar JSON armazenado.",
        )
    })
}

fn req_currency(row: &[Option<DataType>], idx: usize, col: &str) -> Result<Currency, AppError> {
    let raw = req_str(row, idx, col)?;
    Currency::new(raw).map_err(|_| {
        AppError::internal(
            format!("decode-currency-{col}"),
            "Erro interno ao interpretar código de moeda armazenado.",
        )
    })
}

fn extract_returning_id(output: Output, op: &str) -> Result<i64, AppError> {
    match output {
        Output::Rows(rs) => {
            let row = rs.rows.first().ok_or_else(|| {
                AppError::internal(
                    format!("returning-empty-{op}"),
                    "Operação de inserção não retornou identificador.",
                )
            })?;
            req_i64(row, 0, "id")
        }
        _ => Err(AppError::internal(
            format!("returning-kind-{op}"),
            "Formato inesperado ao recuperar identificador inserido.",
        )),
    }
}

fn slice_page<T>(mut items: Vec<T>, limit: usize, offset: usize) -> Vec<T> {
    if offset >= items.len() {
        return Vec::new();
    }
    let end = if limit == 0 {
        items.len()
    } else {
        offset.saturating_add(limit).min(items.len())
    };
    items.drain(offset..end).collect()
}

// ============================================================================
// Enum <-> canonical snake_case string mappers
// ============================================================================

fn institution_kind_str(kind: InstitutionKind) -> &'static str {
    match kind {
        InstitutionKind::Bank => "bank",
        InstitutionKind::Broker => "broker",
        InstitutionKind::CryptoExchange => "crypto_exchange",
        InstitutionKind::Wallet => "wallet",
        InstitutionKind::Government => "government",
        InstitutionKind::Insurer => "insurer",
        InstitutionKind::SelfOwned => "self",
    }
}

fn parse_institution_kind(s: &str) -> Result<InstitutionKind, AppError> {
    match s {
        "bank" => Ok(InstitutionKind::Bank),
        "broker" => Ok(InstitutionKind::Broker),
        "crypto_exchange" => Ok(InstitutionKind::CryptoExchange),
        "wallet" => Ok(InstitutionKind::Wallet),
        "government" => Ok(InstitutionKind::Government),
        "insurer" => Ok(InstitutionKind::Insurer),
        "self" => Ok(InstitutionKind::SelfOwned),
        _ => Err(AppError::internal(
            "decode-institution-kind",
            "Tipo de instituição desconhecido no armazenamento.",
        )),
    }
}

fn account_kind_str(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Brokerage => "brokerage",
        AccountKind::Bank => "bank",
        AccountKind::CryptoExchange => "crypto_exchange",
        AccountKind::CryptoWallet => "crypto_wallet",
        AccountKind::Trading => "trading",
        AccountKind::Pension => "pension",
        AccountKind::Fgts => "fgts",
        AccountKind::PersonalAssets => "personal_assets",
    }
}

fn parse_account_kind(s: &str) -> Result<AccountKind, AppError> {
    match s {
        "brokerage" => Ok(AccountKind::Brokerage),
        "bank" => Ok(AccountKind::Bank),
        "crypto_exchange" => Ok(AccountKind::CryptoExchange),
        "crypto_wallet" => Ok(AccountKind::CryptoWallet),
        "trading" => Ok(AccountKind::Trading),
        "pension" => Ok(AccountKind::Pension),
        "fgts" => Ok(AccountKind::Fgts),
        "personal_assets" => Ok(AccountKind::PersonalAssets),
        _ => Err(AppError::internal(
            "decode-account-kind",
            "Tipo de conta desconhecido no armazenamento.",
        )),
    }
}

fn tracking_mode_str(mode: TrackingMode) -> &'static str {
    match mode {
        TrackingMode::Ledger => "ledger",
        TrackingMode::Balance => "balance",
    }
}

fn parse_tracking_mode(s: &str) -> Result<TrackingMode, AppError> {
    match s {
        "ledger" => Ok(TrackingMode::Ledger),
        "balance" => Ok(TrackingMode::Balance),
        _ => Err(AppError::internal(
            "decode-tracking-mode",
            "Modo de acompanhamento desconhecido no armazenamento.",
        )),
    }
}

fn jurisdiction_str(j: Jurisdiction) -> &'static str {
    match j {
        Jurisdiction::Br => "br",
        Jurisdiction::Foreign => "foreign",
    }
}

fn parse_jurisdiction(s: &str) -> Result<Jurisdiction, AppError> {
    match s {
        "br" => Ok(Jurisdiction::Br),
        "foreign" => Ok(Jurisdiction::Foreign),
        _ => Err(AppError::internal(
            "decode-jurisdiction",
            "Jurisdição desconhecida no armazenamento.",
        )),
    }
}

fn account_status_str(s: AccountStatus) -> &'static str {
    match s {
        AccountStatus::Active => "active",
        AccountStatus::Closed => "closed",
    }
}

fn parse_account_status(s: &str) -> Result<AccountStatus, AppError> {
    match s {
        "active" => Ok(AccountStatus::Active),
        "closed" => Ok(AccountStatus::Closed),
        _ => Err(AppError::internal(
            "decode-account-status",
            "Situação de conta desconhecida no armazenamento.",
        )),
    }
}

fn parse_asset_kind(s: &str) -> Result<AssetKind, AppError> {
    match s {
        "cash" => Ok(AssetKind::Cash),
        "treasury" => Ok(AssetKind::Treasury),
        "bank_bond" => Ok(AssetKind::BankBond),
        "exempt_bond" => Ok(AssetKind::ExemptBond),
        "corporate_bond" => Ok(AssetKind::CorporateBond),
        "fund" => Ok(AssetKind::Fund),
        "stock_br" => Ok(AssetKind::StockBr),
        "fii" => Ok(AssetKind::Fii),
        "fiagro" => Ok(AssetKind::Fiagro),
        "etf_br" => Ok(AssetKind::EtfBr),
        "etf_fixed_income_br" => Ok(AssetKind::EtfFixedIncomeBr),
        "bdr" => Ok(AssetKind::Bdr),
        "stock_foreign" => Ok(AssetKind::StockForeign),
        "etf_foreign" => Ok(AssetKind::EtfForeign),
        "reit" => Ok(AssetKind::Reit),
        "crypto" => Ok(AssetKind::Crypto),
        "stablecoin" => Ok(AssetKind::Stablecoin),
        "pension" => Ok(AssetKind::Pension),
        "fgts" => Ok(AssetKind::Fgts),
        "trading_balance" => Ok(AssetKind::TradingBalance),
        "real_estate" => Ok(AssetKind::RealEstate),
        "vehicle" => Ok(AssetKind::Vehicle),
        _ => Err(AppError::internal(
            "decode-asset-kind",
            "Tipo de ativo desconhecido no armazenamento.",
        )),
    }
}

fn asset_status_str(s: AssetStatus) -> &'static str {
    match s {
        AssetStatus::Active => "active",
        AssetStatus::Inactive => "inactive",
    }
}

fn parse_asset_status(s: &str) -> Result<AssetStatus, AppError> {
    match s {
        "active" => Ok(AssetStatus::Active),
        "inactive" => Ok(AssetStatus::Inactive),
        _ => Err(AppError::internal(
            "decode-asset-status",
            "Situação de ativo desconhecida no armazenamento.",
        )),
    }
}

fn parse_entry_type(s: &str) -> Result<EntryType, AppError> {
    match s {
        "opening_position" => Ok(EntryType::OpeningPosition),
        "buy" => Ok(EntryType::Buy),
        "sell" => Ok(EntryType::Sell),
        "subscription" => Ok(EntryType::Subscription),
        "redemption" => Ok(EntryType::Redemption),
        "dividend" => Ok(EntryType::Dividend),
        "jcp" => Ok(EntryType::Jcp),
        "fund_distribution" => Ok(EntryType::FundDistribution),
        "lending_fee" => Ok(EntryType::LendingFee),
        "interest" => Ok(EntryType::Interest),
        "amortization" => Ok(EntryType::Amortization),
        "reward" => Ok(EntryType::Reward),
        "split" => Ok(EntryType::Split),
        "reverse_split" => Ok(EntryType::ReverseSplit),
        "bonus_shares" => Ok(EntryType::BonusShares),
        "symbol_change" => Ok(EntryType::SymbolChange),
        "transfer_out" => Ok(EntryType::TransferOut),
        "transfer_in" => Ok(EntryType::TransferIn),
        "deposit" => Ok(EntryType::Deposit),
        "withdrawal" => Ok(EntryType::Withdrawal),
        "fx_conversion" => Ok(EntryType::FxConversion),
        "fee" => Ok(EntryType::Fee),
        "tax_withheld" => Ok(EntryType::TaxWithheld),
        "come_cotas" => Ok(EntryType::ComeCotas),
        "adjustment" => Ok(EntryType::Adjustment),
        _ => Err(AppError::internal(
            "decode-entry-type",
            "Tipo de lançamento desconhecido no armazenamento.",
        )),
    }
}

fn entry_source_str(s: EntrySource) -> &'static str {
    match s {
        EntrySource::Import => "import",
        EntrySource::Ai => "ai",
        EntrySource::Manual => "manual",
    }
}

fn parse_entry_source(s: &str) -> Result<EntrySource, AppError> {
    match s {
        "import" => Ok(EntrySource::Import),
        "ai" => Ok(EntrySource::Ai),
        "manual" => Ok(EntrySource::Manual),
        _ => Err(AppError::internal(
            "decode-entry-source",
            "Origem de lançamento desconhecida no armazenamento.",
        )),
    }
}

fn valuation_source_str(s: ValuationSource) -> &'static str {
    match s {
        ValuationSource::Statement => "statement",
        ValuationSource::Manual => "manual",
        ValuationSource::Appraisal => "appraisal",
        ValuationSource::ReferenceTable => "reference_table",
    }
}

fn parse_valuation_source(s: &str) -> Result<ValuationSource, AppError> {
    match s {
        "statement" => Ok(ValuationSource::Statement),
        "manual" => Ok(ValuationSource::Manual),
        "appraisal" => Ok(ValuationSource::Appraisal),
        "reference_table" => Ok(ValuationSource::ReferenceTable),
        _ => Err(AppError::internal(
            "decode-valuation-source",
            "Origem de valor declarado desconhecida no armazenamento.",
        )),
    }
}

fn parse_level(s: &str) -> Result<Level, AppError> {
    match s {
        "read" => Ok(Level::Read),
        "reversible" => Ok(Level::Reversible),
        "sensitive" => Ok(Level::Sensitive),
        _ => Err(AppError::internal(
            "decode-level",
            "Nível de capacidade desconhecido no armazenamento.",
        )),
    }
}

fn parse_token_profile(s: &str) -> Result<TokenProfile, AppError> {
    match s {
        "full" => Ok(TokenProfile::Full),
        "unattended" => Ok(TokenProfile::Unattended),
        "read_only" => Ok(TokenProfile::ReadOnly),
        _ => Err(AppError::internal(
            "decode-token-profile",
            "Perfil de token desconhecido no armazenamento.",
        )),
    }
}

fn valuation_method_str(m: ValuationMethod) -> &'static str {
    match m {
        ValuationMethod::MarketPrice => "market_price",
        ValuationMethod::Curve => "curve",
        ValuationMethod::FundQuota => "fund_quota",
        ValuationMethod::Declared => "declared",
    }
}

fn parse_valuation_method(s: &str) -> Result<ValuationMethod, AppError> {
    match s {
        "market_price" => Ok(ValuationMethod::MarketPrice),
        "curve" => Ok(ValuationMethod::Curve),
        "fund_quota" => Ok(ValuationMethod::FundQuota),
        "declared" => Ok(ValuationMethod::Declared),
        _ => Err(AppError::internal(
            "decode-valuation-method",
            "Método de avaliação desconhecido no armazenamento.",
        )),
    }
}

fn freshness_status_str(f: FreshnessStatus) -> &'static str {
    match f {
        FreshnessStatus::Fresh => "fresh",
        FreshnessStatus::Stale => "stale",
        FreshnessStatus::Missing => "missing",
    }
}

fn parse_freshness_status(s: &str) -> Result<FreshnessStatus, AppError> {
    match s {
        "fresh" => Ok(FreshnessStatus::Fresh),
        "stale" => Ok(FreshnessStatus::Stale),
        "missing" => Ok(FreshnessStatus::Missing),
        _ => Err(AppError::internal(
            "decode-freshness",
            "Situação de frescor desconhecida no armazenamento.",
        )),
    }
}

// ============================================================================
// Row decoders
// ============================================================================

fn decode_institution(row: &[Option<DataType>]) -> Result<Institution, AppError> {
    Ok(Institution {
        id: req_i64(row, 0, "id")?,
        name: req_str(row, 1, "name")?,
        kind: parse_institution_kind(&req_str(row, 2, "kind")?)?,
        country: req_str(row, 3, "country")?,
        created_at: req_str(row, 4, "created_at")?,
    })
}

fn decode_account(row: &[Option<DataType>]) -> Result<Account, AppError> {
    Ok(Account {
        id: req_i64(row, 0, "id")?,
        institution_id: req_i64(row, 1, "institution_id")?,
        name: req_str(row, 2, "name")?,
        kind: parse_account_kind(&req_str(row, 3, "kind")?)?,
        tracking_mode: parse_tracking_mode(&req_str(row, 4, "tracking_mode")?)?,
        jurisdiction: parse_jurisdiction(&req_str(row, 5, "jurisdiction")?)?,
        currency: req_currency(row, 6, "currency")?,
        status: parse_account_status(&req_str(row, 7, "status")?)?,
        history_complete_since: opt_date(row, 8, "history_complete_since")?,
        synthetic_asset_id: opt_i64(row, 9, "synthetic_asset_id")?,
        external_refs: req_json(row, 10, "external_refs")?,
        notes: opt_str(row, 11, "notes")?,
        created_at: req_str(row, 12, "created_at")?,
        updated_at: req_str(row, 13, "updated_at")?,
    })
}

fn decode_asset(row: &[Option<DataType>]) -> Result<Asset, AppError> {
    Ok(Asset {
        id: req_i64(row, 0, "id")?,
        kind: parse_asset_kind(&req_str(row, 1, "kind")?)?,
        symbol: opt_str(row, 2, "symbol")?,
        name: req_str(row, 3, "name")?,
        currency: req_currency(row, 4, "currency")?,
        identifiers: req_json(row, 5, "identifiers")?,
        terms: req_json(row, 6, "terms")?,
        reserved: req_bool(row, 7, "reserved")?,
        price_source: opt_str(row, 8, "price_source")?,
        status: parse_asset_status(&req_str(row, 9, "status")?)?,
        created_at: req_str(row, 10, "created_at")?,
        updated_at: req_str(row, 11, "updated_at")?,
    })
}

fn decode_entry(row: &[Option<DataType>]) -> Result<LedgerEntry, AppError> {
    Ok(LedgerEntry {
        id: req_i64(row, 0, "id")?,
        account_id: req_i64(row, 1, "account_id")?,
        date: req_date(row, 2, "date")?,
        settlement_date: opt_date(row, 3, "settlement_date")?,
        sequence: req_i64(row, 4, "sequence")?,
        entry_type: parse_entry_type(&req_str(row, 5, "type")?)?,
        asset_id: opt_i64(row, 6, "asset_id")?,
        quantity: opt_dec(row, 7, "quantity")?,
        unit_price: opt_dec(row, 8, "unit_price")?,
        gross_amount: opt_dec(row, 9, "gross_amount")?,
        fees: opt_dec(row, 10, "fees")?,
        tax_withheld: opt_dec(row, 11, "tax_withheld")?,
        net_amount: req_dec(row, 12, "net_amount")?,
        fx_rate: opt_dec(row, 13, "fx_rate")?,
        currency: req_currency(row, 14, "currency")?,
        counterpart_account_id: opt_i64(row, 15, "counterpart_account_id")?,
        related_entry_id: opt_i64(row, 16, "related_entry_id")?,
        external_id: opt_str(row, 17, "external_id")?,
        fingerprint: req_str(row, 18, "fingerprint")?,
        source: parse_entry_source(&req_str(row, 19, "source")?)?,
        notes: opt_str(row, 20, "notes")?,
        created_by: req_str(row, 21, "created_by")?,
        created_at: req_str(row, 22, "created_at")?,
        voided_at: opt_str(row, 23, "voided_at")?,
        voided_by: opt_str(row, 24, "voided_by")?,
        void_reason: opt_str(row, 25, "void_reason")?,
    })
}

fn decode_valuation(row: &[Option<DataType>]) -> Result<Valuation, AppError> {
    Ok(Valuation {
        id: req_i64(row, 0, "id")?,
        account_id: req_i64(row, 1, "account_id")?,
        asset_id: req_i64(row, 2, "asset_id")?,
        date: req_date(row, 3, "date")?,
        amount: req_dec(row, 4, "amount")?,
        currency: req_currency(row, 5, "currency")?,
        fx_rate: opt_dec(row, 6, "fx_rate")?,
        source: parse_valuation_source(&req_str(row, 7, "source")?)?,
        notes: opt_str(row, 8, "notes")?,
        created_by: req_str(row, 9, "created_by")?,
        created_at: req_str(row, 10, "created_at")?,
        voided_at: opt_str(row, 11, "voided_at")?,
    })
}

fn decode_position(row: &[Option<DataType>]) -> Result<Position, AppError> {
    Ok(Position {
        account_id: req_i64(row, 0, "account_id")?,
        asset_id: req_i64(row, 1, "asset_id")?,
        quantity: Quantity::new(req_dec(row, 2, "quantity")?),
    })
}

fn decode_holding(row: &[Option<DataType>]) -> Result<Holding, AppError> {
    Ok(Holding {
        asset_id: req_i64(row, 0, "asset_id")?,
        jurisdiction: parse_jurisdiction(&req_str(row, 1, "jurisdiction")?)?,
        quantity: Quantity::new(req_dec(row, 2, "quantity")?),
        total_cost: req_dec(row, 3, "total_cost")?,
        avg_price: req_dec(row, 4, "avg_price")?,
        currency: req_currency(row, 5, "currency")?,
        total_cost_brl: req_dec(row, 6, "total_cost_brl")?,
        avg_price_brl: req_dec(row, 7, "avg_price_brl")?,
    })
}

fn decode_lot(row: &[Option<DataType>]) -> Result<Lot, AppError> {
    Ok(Lot {
        id: Some(req_i64(row, 0, "id")?),
        account_id: req_i64(row, 1, "account_id")?,
        asset_id: req_i64(row, 2, "asset_id")?,
        origin_entry_id: req_i64(row, 3, "origin_entry_id")?,
        date: req_date(row, 4, "date")?,
        initial_quantity: Quantity::new(req_dec(row, 5, "initial_quantity")?),
        remaining_quantity: Quantity::new(req_dec(row, 6, "remaining_quantity")?),
        unit_cost: req_dec(row, 7, "unit_cost")?,
        unit_cost_brl: req_dec(row, 8, "unit_cost_brl")?,
        currency: req_currency(row, 9, "currency")?,
        terms: req_json(row, 10, "terms")?,
    })
}

fn decode_audit(row: &[Option<DataType>]) -> Result<AuditEntry, AppError> {
    Ok(AuditEntry {
        id: req_i64(row, 0, "id")?,
        at: req_str(row, 1, "at")?,
        actor: req_str(row, 2, "actor")?,
        capability: req_str(row, 3, "capability")?,
        level: parse_level(&req_str(row, 4, "level")?)?,
        input: req_json(row, 5, "input")?,
        effect: req_json(row, 6, "effect")?,
        reason: opt_str(row, 7, "reason")?,
        undoes_id: opt_i64(row, 8, "undoes_id")?,
        undone_by_id: opt_i64(row, 9, "undone_by_id")?,
        restore_point: opt_str(row, 10, "restore_point")?,
    })
}

fn decode_api_token(row: &[Option<DataType>]) -> Result<ApiToken, AppError> {
    Ok(ApiToken {
        id: req_i64(row, 0, "id")?,
        name: req_str(row, 1, "name")?,
        token_hash: req_str(row, 2, "token_hash")?,
        profile: parse_token_profile(&req_str(row, 3, "profile")?)?,
        created_at: req_str(row, 4, "created_at")?,
        last_used_at: opt_str(row, 5, "last_used_at")?,
        revoked_at: opt_str(row, 6, "revoked_at")?,
    })
}

fn decode_allocation_class(row: &[Option<DataType>]) -> Result<AllocationClass, AppError> {
    Ok(AllocationClass {
        id: req_i64(row, 0, "id")?,
        code: req_str(row, 1, "code")?,
        name: req_str(row, 2, "name")?,
        sort_order: req_i64(row, 3, "sort_order")?,
        archived: req_bool(row, 4, "archived")?,
    })
}

fn decode_asset_kind_class(row: &[Option<DataType>]) -> Result<AssetKindClass, AppError> {
    Ok(AssetKindClass {
        asset_kind: parse_asset_kind(&req_str(row, 0, "asset_kind")?)?,
        allocation_class_id: req_i64(row, 1, "allocation_class_id")?,
    })
}

fn decode_price(row: &[Option<DataType>]) -> Result<Price, AppError> {
    Ok(Price {
        id: req_i64(row, 0, "id")?,
        asset_id: req_i64(row, 1, "asset_id")?,
        date: req_date(row, 2, "date")?,
        close: req_dec(row, 3, "close")?,
        currency: req_currency(row, 4, "currency")?,
        source: req_str(row, 5, "source")?,
        collected_at: req_str(row, 6, "collected_at")?,
        suspect: req_bool(row, 7, "suspect")?,
    })
}

fn decode_wallet_reading(row: &[Option<DataType>]) -> Result<WalletReading, AppError> {
    let source = req_str(row, 4, "source")?;
    Ok(WalletReading {
        id: req_i64(row, 0, "id")?,
        account_id: req_i64(row, 1, "account_id")?,
        asset_id: req_i64(row, 2, "asset_id")?,
        network: req_str(row, 3, "network")?,
        source: ReadingSource::parse_str(&source).map_err(|_| {
            AppError::internal(
                "decode-wallet-reading",
                "Origem de leitura de saldo desconhecida no armazenamento.",
            )
        })?,
        provider: req_str(row, 5, "provider")?,
        quantity: req_dec(row, 6, "quantity")?,
        block_ref: opt_str(row, 7, "block_ref")?,
        read_at: req_str(row, 8, "read_at")?,
    })
}

fn decode_fx_rate(row: &[Option<DataType>]) -> Result<FxRate, AppError> {
    Ok(FxRate {
        currency: req_currency(row, 0, "currency")?,
        date: req_date(row, 1, "date")?,
        buy: req_dec(row, 2, "buy")?,
        sell: req_dec(row, 3, "sell")?,
        source: req_str(row, 4, "source")?,
        collected_at: req_str(row, 5, "collected_at")?,
    })
}

fn decode_index_value(row: &[Option<DataType>]) -> Result<IndexValue, AppError> {
    Ok(IndexValue {
        index_code: req_str(row, 0, "index_code")?,
        date: req_date(row, 1, "date")?,
        value: req_dec(row, 2, "value")?,
        source: req_str(row, 3, "source")?,
        collected_at: req_str(row, 4, "collected_at")?,
    })
}

fn decode_holiday(row: &[Option<DataType>]) -> Result<Holiday, AppError> {
    Ok(Holiday {
        calendar: req_str(row, 0, "calendar")?,
        date: req_date(row, 1, "date")?,
        name: req_str(row, 2, "name")?,
    })
}

fn decode_market_usage(row: &[Option<DataType>]) -> Result<MarketUsageRecord, AppError> {
    Ok(MarketUsageRecord {
        source: req_str(row, 0, "source")?,
        month: req_str(row, 1, "month")?,
        calls: req_i64(row, 2, "calls")?,
    })
}

fn decode_portfolio_snapshot(row: &[Option<DataType>]) -> Result<PortfolioSnapshot, AppError> {
    Ok(PortfolioSnapshot {
        date: req_date(row, 0, "date")?,
        net_worth_brl: req_dec(row, 1, "net_worth_brl")?,
        investable_brl: req_dec(row, 2, "investable_brl")?,
        daily_flow_brl: req_dec(row, 3, "daily_flow_brl")?,
        oldest_data: opt_date(row, 4, "oldest_data")?,
        missing_count: req_i64(row, 5, "missing_count")?,
        stale_count: req_i64(row, 6, "stale_count")?,
        computed_at: req_str(row, 7, "computed_at")?,
    })
}

fn decode_snapshot_position(row: &[Option<DataType>]) -> Result<SnapshotPosition, AppError> {
    Ok(SnapshotPosition {
        date: req_date(row, 0, "date")?,
        account_id: req_i64(row, 1, "account_id")?,
        asset_id: req_i64(row, 2, "asset_id")?,
        quantity: Quantity::new(req_dec(row, 3, "quantity")?),
        price_used: opt_dec(row, 4, "price_used")?,
        price_date: opt_date(row, 5, "price_date")?,
        valuation_method: parse_valuation_method(&req_str(row, 6, "valuation_method")?)?,
        value_original: opt_dec(row, 7, "value_original")?,
        currency: req_currency(row, 8, "currency")?,
        value_brl: opt_dec(row, 9, "value_brl")?,
        allocation_class_id: opt_i64(row, 10, "allocation_class_id")?,
        freshness: parse_freshness_status(&req_str(row, 11, "freshness")?)?,
    })
}

fn decode_routine(row: &[Option<DataType>]) -> Result<RoutineRecord, AppError> {
    Ok(RoutineRecord {
        name: req_str(row, 0, "name")?,
        schedule: req_str(row, 1, "schedule")?,
        enabled: req_bool(row, 2, "enabled")?,
        config: req_json(row, 3, "config")?,
        last_run_at: opt_str(row, 4, "last_run_at")?,
        next_run_at: opt_str(row, 5, "next_run_at")?,
    })
}

fn decode_routine_run(row: &[Option<DataType>]) -> Result<RoutineRunRecord, AppError> {
    Ok(RoutineRunRecord {
        id: req_i64(row, 0, "id")?,
        routine: req_str(row, 1, "routine")?,
        started_at: req_str(row, 2, "started_at")?,
        finished_at: opt_str(row, 3, "finished_at")?,
        status: req_str(row, 4, "status")?,
        summary: req_json(row, 5, "summary")?,
        error: opt_str(row, 6, "error")?,
    })
}

fn decode_dashboard_session(row: &[Option<DataType>]) -> Result<DashboardSessionRecord, AppError> {
    Ok(DashboardSessionRecord {
        id: req_i64(row, 0, "id")?,
        token_hash: req_str(row, 1, "token_hash")?,
        created_at: req_str(row, 2, "created_at")?,
        last_seen_at: req_str(row, 3, "last_seen_at")?,
        expires_at: req_str(row, 4, "expires_at")?,
        revoked_at: opt_str(row, 5, "revoked_at")?,
    })
}

fn decode_dashboard_login_code(
    row: &[Option<DataType>],
) -> Result<DashboardLoginCodeRecord, AppError> {
    Ok(DashboardLoginCodeRecord {
        code_hash: req_str(row, 0, "code_hash")?,
        created_at: req_str(row, 1, "created_at")?,
        expires_at: req_str(row, 2, "expires_at")?,
        used_at: opt_str(row, 3, "used_at")?,
    })
}

fn decode_document(row: &[Option<DataType>]) -> Result<DocumentRecord, AppError> {
    let kind_raw = req_str(row, 6, "kind")?;
    let kind = DocumentKind::parse_str(&kind_raw).ok_or_else(|| {
        AppError::internal(
            "decode-document-kind",
            "Classificação de documento desconhecida no armazenamento.",
        )
    })?;
    Ok(DocumentRecord {
        id: req_i64(row, 0, "id")?,
        sha256: req_str(row, 1, "sha256")?,
        filename: req_str(row, 2, "filename")?,
        mime: req_str(row, 3, "mime")?,
        size_bytes: req_i64(row, 4, "size_bytes")?,
        text: opt_str(row, 5, "text")?,
        kind,
        account_id: opt_i64(row, 7, "account_id")?,
        period_start: opt_date(row, 8, "period_start")?,
        period_end: opt_date(row, 9, "period_end")?,
        registered_by: req_str(row, 10, "registered_by")?,
        registered_at: req_str(row, 11, "registered_at")?,
    })
}

fn decode_document_with_content(row: &[Option<DataType>]) -> Result<DocumentWithContent, AppError> {
    let record = decode_document(row)?;
    let content = req_blob(row, 12, "content")?;
    Ok(DocumentWithContent { record, content })
}

fn decode_import_batch(row: &[Option<DataType>]) -> Result<ImportBatchRecord, AppError> {
    let status_raw = req_str(row, 2, "status")?;
    let status = ImportBatchStatus::parse_str(&status_raw).ok_or_else(|| {
        AppError::internal(
            "decode-import-batch-status",
            "Situação de lote de importação desconhecida no armazenamento.",
        )
    })?;
    let importer = opt_str(row, 3, "importer")?.filter(|s| !s.is_empty());
    let new_assets_raw = req_str(row, 8, "new_assets")?;
    let new_assets: Vec<ProposedNewAsset> =
        serde_json::from_str(&new_assets_raw).map_err(|_| {
            AppError::internal(
                "decode-import-batch-new-assets",
                "Erro interno ao interpretar ativos novos do lote de importação.",
            )
        })?;
    let validation_raw = req_str(row, 9, "validation")?;
    let validation: BatchValidationResult = if validation_raw.trim() == "{}" {
        BatchValidationResult::default()
    } else {
        serde_json::from_str(&validation_raw).map_err(|_| {
            AppError::internal(
                "decode-import-batch-validation",
                "Erro interno ao interpretar resultado de validação do lote.",
            )
        })?
    };

    Ok(ImportBatchRecord {
        id: req_i64(row, 0, "id")?,
        document_id: req_i64(row, 1, "document_id")?,
        status,
        importer,
        created_by: req_str(row, 4, "created_by")?,
        created_at: req_str(row, 5, "created_at")?,
        period_start: opt_date(row, 6, "period_start")?,
        period_end: opt_date(row, 7, "period_end")?,
        new_assets,
        validation,
        restore_point: opt_str(row, 10, "restore_point")?,
        committed_at: opt_str(row, 11, "committed_at")?,
        committed_by: opt_str(row, 12, "committed_by")?,
        reverted_at: opt_str(row, 13, "reverted_at")?,
    })
}

fn decode_import_entry(row: &[Option<DataType>]) -> Result<ImportEntryRecord, AppError> {
    let status_raw = req_str(row, 5, "status")?;
    let status = ImportEntryStatus::parse_str(&status_raw).ok_or_else(|| {
        AppError::internal(
            "decode-import-entry-status",
            "Situação de lançamento proposto desconhecida no armazenamento.",
        )
    })?;
    let issues_raw = req_str(row, 6, "issues")?;
    let issues: Vec<BatchIssue> = serde_json::from_str(&issues_raw).map_err(|_| {
        AppError::internal(
            "decode-import-entry-issues",
            "Erro interno ao interpretar avisos e bloqueios do lançamento proposto.",
        )
    })?;
    Ok(ImportEntryRecord {
        id: req_i64(row, 0, "id")?,
        batch_id: req_i64(row, 1, "batch_id")?,
        line_no: req_i64(row, 2, "line_no")?,
        payload: req_json(row, 3, "payload")?,
        source_ref: opt_str(row, 4, "source_ref")?,
        status,
        issues,
        ledger_entry_id: opt_i64(row, 7, "ledger_entry_id")?,
    })
}

fn decode_import_declared_position(
    row: &[Option<DataType>],
) -> Result<ImportDeclaredPositionRecord, AppError> {
    Ok(ImportDeclaredPositionRecord {
        id: req_i64(row, 0, "id")?,
        batch_id: req_i64(row, 1, "batch_id")?,
        account_id: req_i64(row, 2, "account_id")?,
        asset_ref: req_str(row, 3, "asset_ref")?,
        date: req_date(row, 4, "date")?,
        quantity: req_dec(row, 5, "quantity")?,
    })
}

fn decode_allocation_policy_header(
    row: &[Option<DataType>],
) -> Result<AllocationPolicyRecord, AppError> {
    let status_raw = req_str(row, 2, "status")?;
    let status = AllocationPolicyStatus::parse_str(&status_raw).ok_or_else(|| {
        AppError::internal(
            "decode-allocation-policy-status",
            "Situação de política de alocação desconhecida no armazenamento.",
        )
    })?;
    let rules_raw = req_str(row, 4, "rules")?;
    let rules: PolicyRules = serde_json::from_str(&rules_raw).map_err(|_| {
        AppError::internal(
            "decode-allocation-policy-rules",
            "Erro interno ao interpretar regras da política de alocação.",
        )
    })?;
    Ok(AllocationPolicyRecord {
        id: req_i64(row, 0, "id")?,
        version: req_i64(row, 1, "version")?,
        status,
        effective_from: req_date(row, 3, "effective_from")?,
        rules,
        text: req_str(row, 5, "text")?,
        reason: opt_str(row, 6, "reason")?,
        created_by: req_str(row, 7, "created_by")?,
        created_at: req_str(row, 8, "created_at")?,
        targets: Vec::new(),
    })
}

fn decode_policy_target(row: &[Option<DataType>]) -> Result<PolicyTargetRecord, AppError> {
    Ok(PolicyTargetRecord {
        id: req_i64(row, 0, "id")?,
        policy_id: req_i64(row, 1, "policy_id")?,
        allocation_class_id: req_i64(row, 2, "allocation_class_id")?,
        target_pct: req_dec(row, 3, "target_pct")?,
        band_pct: req_dec(row, 4, "band_pct")?,
    })
}

fn decode_cashflow_month(row: &[Option<DataType>]) -> Result<CashflowMonthRecord, AppError> {
    Ok(CashflowMonthRecord {
        month: req_str(row, 0, "month")?,
        income: req_dec(row, 1, "income")?,
        expenses: req_dec(row, 2, "expenses")?,
        extraordinary_income: req_dec(row, 3, "extraordinary_income")?,
        extraordinary_expenses: req_dec(row, 4, "extraordinary_expenses")?,
        notes: opt_str(row, 5, "notes")?,
        created_by: req_str(row, 6, "created_by")?,
        created_at: req_str(row, 7, "created_at")?,
        updated_at: req_str(row, 8, "updated_at")?,
    })
}

fn decode_report(row: &[Option<DataType>]) -> Result<ReportRecord, AppError> {
    let kind_raw = req_str(row, 1, "kind")?;
    let kind = ReportKind::parse_str(&kind_raw).ok_or_else(|| {
        AppError::internal(
            "decode-report-kind",
            "Tipo de relatório desconhecido no armazenamento.",
        )
    })?;
    Ok(ReportRecord {
        id: req_i64(row, 0, "id")?,
        kind,
        title: req_str(row, 2, "title")?,
        period: opt_str(row, 3, "period")?,
        body: req_str(row, 4, "body")?,
        data: req_json(row, 5, "data")?,
        created_by: req_str(row, 6, "created_by")?,
        created_at: req_str(row, 7, "created_at")?,
    })
}

fn decode_alert(row: &[Option<DataType>]) -> Result<AlertRecord, AppError> {
    let bad = |what: &str| {
        AppError::internal(
            "decode-alert",
            format!("Valor desconhecido de {what} de alerta no armazenamento."),
        )
    };
    Ok(AlertRecord {
        id: req_i64(row, 0, "id")?,
        kind: AlertKind::parse_str(&req_str(row, 1, "kind")?).map_err(|_| bad("tipo"))?,
        severity: AlertSeverity::parse_str(&req_str(row, 2, "severity")?)
            .map_err(|_| bad("severidade"))?,
        group_key: req_str(row, 3, "group_key")?,
        subject_kind: AlertSubjectKind::parse_str(&req_str(row, 4, "subject_kind")?)
            .map_err(|_| bad("assunto"))?,
        subject_ref: req_str(row, 5, "subject_ref")?,
        subject_label: req_str(row, 6, "subject_label")?,
        title: req_str(row, 7, "title")?,
        body: req_str(row, 8, "body")?,
        data: req_json(row, 9, "data")?,
        status: AlertStatus::parse_str(&req_str(row, 10, "status")?)
            .map_err(|_| bad("situação"))?,
        created_by: req_str(row, 11, "created_by")?,
        created_at: req_str(row, 12, "created_at")?,
        updated_at: req_str(row, 13, "updated_at")?,
        seen_at: opt_str(row, 14, "seen_at")?,
        dismissed_at: opt_str(row, 15, "dismissed_at")?,
        resolved_at: opt_str(row, 16, "resolved_at")?,
    })
}

fn decode_notification(row: &[Option<DataType>]) -> Result<NotificationRecord, AppError> {
    let bad = |what: &str| {
        AppError::internal(
            "decode-notification",
            format!("Valor desconhecido de {what} de notificação no armazenamento."),
        )
    };
    Ok(NotificationRecord {
        id: req_i64(row, 0, "id")?,
        channel: req_str(row, 1, "channel")?,
        alert_id: opt_i64(row, 2, "alert_id")?,
        report_id: opt_i64(row, 3, "report_id")?,
        severity: AlertSeverity::parse_str(&req_str(row, 4, "severity")?)
            .map_err(|_| bad("severidade"))?,
        status: NotificationStatus::parse_str(&req_str(row, 5, "status")?)
            .ok_or_else(|| bad("situação"))?,
        attempts: req_i64(row, 6, "attempts")?,
        created_at: req_str(row, 7, "created_at")?,
        next_attempt_at: req_str(row, 8, "next_attempt_at")?,
        sent_at: opt_str(row, 9, "sent_at")?,
        error: opt_str(row, 10, "error")?,
    })
}

fn encode_json(value: &Value, op: &str) -> Result<String, AppError> {
    serde_json::to_string(value)
        .map_err(|_| AppError::internal(op, "Falha ao serializar dados estruturados em JSON."))
}

fn decode_decision(row: &[Option<DataType>]) -> Result<DecisionRecord, AppError> {
    Ok(DecisionRecord {
        id: req_i64(row, 0, "id")?,
        date: req_date(row, 1, "date")?,
        title: req_str(row, 2, "title")?,
        body: req_str(row, 3, "body")?,
        context: req_json(row, 4, "context")?,
        report_id: opt_i64(row, 5, "report_id")?,
        review_on: opt_date(row, 6, "review_on")?,
        created_by: req_str(row, 7, "created_by")?,
        created_at: req_str(row, 8, "created_at")?,
    })
}

fn decode_rows<T>(
    rs: ResultSet,
    decoder: fn(&[Option<DataType>]) -> Result<T, AppError>,
) -> Result<Vec<T>, AppError> {
    rs.rows.iter().map(|row| decoder(row)).collect()
}

fn decode_opt_row<T>(
    rs: ResultSet,
    decoder: fn(&[Option<DataType>]) -> Result<T, AppError>,
) -> Result<Option<T>, AppError> {
    rs.rows.first().map(|row| decoder(row)).transpose()
}

const INSTITUTION_COLS: &str = "id, name, kind, country, created_at";
const ACCOUNT_COLS: &str = "id, institution_id, name, kind, tracking_mode, jurisdiction, currency, status, history_complete_since, synthetic_asset_id, external_refs, notes, created_at, updated_at";
const ASSET_COLS: &str = "id, kind, symbol, name, currency, identifiers, terms, reserved, price_source, status, created_at, updated_at";
const ENTRY_COLS: &str = "id, account_id, date, settlement_date, sequence, type, asset_id, quantity, unit_price, gross_amount, fees, tax_withheld, net_amount, fx_rate, currency, counterpart_account_id, related_entry_id, external_id, fingerprint, source, notes, created_by, created_at, voided_at, voided_by, void_reason";
const VALUATION_COLS: &str = "id, account_id, asset_id, date, amount, currency, fx_rate, source, notes, created_by, created_at, voided_at";
const AUDIT_COLS: &str = "id, at, actor, capability, level, input, effect, reason, undoes_id, undone_by_id, restore_point";
const API_TOKEN_COLS: &str = "id, name, token_hash, profile, created_at, last_used_at, revoked_at";
const ALLOCATION_CLASS_COLS: &str = "id, code, name, sort_order, archived";
const PRICE_COLS: &str = "id, asset_id, date, close, currency, source, collected_at, suspect";
const WALLET_READING_COLS: &str =
    "id, account_id, asset_id, network, source, provider, quantity, block_ref, read_at";
const FX_RATE_COLS: &str = "currency, date, buy, sell, source, collected_at";
const INDEX_VALUE_COLS: &str = "index_code, date, value, source, collected_at";
const HOLIDAY_COLS: &str = "calendar, date, name";
const MARKET_USAGE_COLS: &str = "source, month, calls";
const PORTFOLIO_SNAPSHOT_COLS: &str = "date, net_worth_brl, investable_brl, daily_flow_brl, oldest_data, missing_count, stale_count, computed_at";
const SNAPSHOT_POSITION_COLS: &str = "date, account_id, asset_id, quantity, price_used, price_date, valuation_method, value_original, currency, value_brl, allocation_class_id, freshness";
const ROUTINE_COLS: &str = "name, schedule, enabled, config, last_run_at, next_run_at";
const ROUTINE_RUN_COLS: &str = "id, routine, started_at, finished_at, status, summary, error";
const DASHBOARD_SESSION_COLS: &str =
    "id, token_hash, created_at, last_seen_at, expires_at, revoked_at";
const DASHBOARD_LOGIN_CODE_COLS: &str = "code_hash, created_at, expires_at, used_at";
const DOCUMENT_COLS: &str = "id, sha256, filename, mime, size_bytes, text, kind, account_id, period_start, period_end, registered_by, registered_at";
const IMPORT_BATCH_COLS: &str = "id, document_id, status, importer, created_by, created_at, period_start, period_end, new_assets, validation, restore_point, committed_at, committed_by, reverted_at";
const IMPORT_ENTRY_COLS: &str =
    "id, batch_id, line_no, payload, source_ref, status, issues, ledger_entry_id";
const IMPORT_DECLARED_POSITION_COLS: &str = "id, batch_id, account_id, asset_ref, date, quantity";
const ALLOCATION_POLICY_COLS: &str =
    "id, version, status, effective_from, rules, text, reason, created_by, created_at";
const POLICY_TARGET_COLS: &str = "id, policy_id, allocation_class_id, target_pct, band_pct";
const CASHFLOW_MONTH_COLS: &str = "month, income, expenses, extraordinary_income, extraordinary_expenses, notes, created_by, created_at, updated_at";
const REPORT_COLS: &str = "id, kind, title, period, body, data, created_by, created_at";
const ALERT_COLS: &str = "id, kind, severity, group_key, subject_kind, subject_ref, subject_label, \
     title, body, data, status, created_by, created_at, updated_at, seen_at, dismissed_at, resolved_at";
const NOTIFICATION_COLS: &str = "id, channel, alert_id, report_id, severity, status, attempts, \
     created_at, next_attempt_at, sent_at, error";
const DECISION_COLS: &str =
    "id, date, title, body, context, report_id, review_on, created_by, created_at";

const GOAL_COLS: &str = "id, name, kind, scope, target_amount, currency, target_date, priority, \
     params, notes, status, created_by, created_at, updated_at";

const STRESS_SCENARIO_COLS: &str =
    "id, name, shocks, notes, builtin, active, created_at, updated_at";

const SCENARIO_COLS: &str = "id, name, storage, base_at, notes, created_by, created_at, \
     discarded_at, discard_reason";

fn decode_goal(row: &[Option<DataType>]) -> Result<Goal, AppError> {
    let bad = |what: &str| {
        AppError::internal(
            "decode-goal",
            format!("Valor desconhecido de {what} de meta no armazenamento."),
        )
    };
    Ok(Goal {
        id: req_i64(row, 0, "id")?,
        name: req_str(row, 1, "name")?,
        kind: GoalKind::parse_str(&req_str(row, 2, "kind")?).map_err(|_| bad("tipo"))?,
        scope: req_str(row, 3, "scope")?,
        target_amount: opt_dec(row, 4, "target_amount")?,
        currency: req_currency(row, 5, "currency")?,
        target_date: opt_date(row, 6, "target_date")?,
        priority: req_i64(row, 7, "priority")?,
        params: req_json(row, 8, "params")?,
        notes: opt_str(row, 9, "notes")?,
        status: GoalStatus::parse_str(&req_str(row, 10, "status")?).map_err(|_| bad("situação"))?,
        created_by: req_str(row, 11, "created_by")?,
        created_at: req_str(row, 12, "created_at")?,
        updated_at: req_str(row, 13, "updated_at")?,
    })
}

const TAX_PAYMENT_COLS: &str = "id, period, revenue_code, amount, fine, interest, paid_on, \
     document_id, notes, created_by, created_at, voided_at, void_reason";
const TAX_CARRYFORWARD_COLS: &str =
    "id, category, period, loss, notes, created_by, created_at, voided_at";
const TAX_ASSESSMENT_COLS: &str = "period, category, jurisdiction, rule_set, sales_total, result, \
     exempt_gain, loss_used, loss_balance, tax_base, tax, needs_review, review_reasons";

fn decode_tax_payment(row: &[Option<DataType>]) -> Result<TaxPaymentRecord, AppError> {
    Ok(TaxPaymentRecord {
        id: req_i64(row, 0, "id")?,
        period: req_str(row, 1, "period")?,
        revenue_code: req_str(row, 2, "revenue_code")?,
        amount: req_dec(row, 3, "amount")?,
        fine: opt_dec(row, 4, "fine")?,
        interest: opt_dec(row, 5, "interest")?,
        paid_on: req_date(row, 6, "paid_on")?,
        document_id: opt_i64(row, 7, "document_id")?,
        notes: opt_str(row, 8, "notes")?,
        created_by: req_str(row, 9, "created_by")?,
        created_at: req_str(row, 10, "created_at")?,
        voided_at: opt_str(row, 11, "voided_at")?,
        void_reason: opt_str(row, 12, "void_reason")?,
    })
}

fn req_tax_category(
    row: &[Option<DataType>],
    idx: usize,
    col: &str,
) -> Result<TaxCategory, AppError> {
    TaxCategory::parse(&req_str(row, idx, col)?).ok_or_else(|| {
        AppError::internal(
            "decode-tax-category",
            "Categoria de imposto desconhecida no armazenamento.",
        )
    })
}

fn decode_tax_carryforward(row: &[Option<DataType>]) -> Result<TaxCarryforwardRecord, AppError> {
    Ok(TaxCarryforwardRecord {
        id: req_i64(row, 0, "id")?,
        category: req_tax_category(row, 1, "category")?,
        period: req_str(row, 2, "period")?,
        loss: req_dec(row, 3, "loss")?,
        notes: opt_str(row, 4, "notes")?,
        created_by: req_str(row, 5, "created_by")?,
        created_at: req_str(row, 6, "created_at")?,
        voided_at: opt_str(row, 7, "voided_at")?,
    })
}

fn decode_tax_assessment(row: &[Option<DataType>]) -> Result<AssessmentRow, AppError> {
    let review_reasons: Vec<ReviewReason> =
        serde_json::from_value(req_json(row, 12, "review_reasons")?).map_err(|_| {
            AppError::internal(
                "decode-tax-review-reasons",
                "Motivos de conferência inválidos no armazenamento.",
            )
        })?;
    Ok(AssessmentRow {
        period: req_str(row, 0, "period")?,
        category: req_tax_category(row, 1, "category")?,
        jurisdiction: parse_jurisdiction(&req_str(row, 2, "jurisdiction")?)?,
        rule_set: req_str(row, 3, "rule_set")?,
        sales_total: req_dec(row, 4, "sales_total")?,
        result: req_dec(row, 5, "result")?,
        exempt_gain: req_dec(row, 6, "exempt_gain")?,
        loss_used: req_dec(row, 7, "loss_used")?,
        loss_balance: req_dec(row, 8, "loss_balance")?,
        tax_base: req_dec(row, 9, "tax_base")?,
        tax: req_dec(row, 10, "tax")?,
        needs_review: req_bool(row, 11, "needs_review")?,
        review_reasons,
    })
}

fn decode_stress_scenario(row: &[Option<DataType>]) -> Result<StressScenarioRecord, AppError> {
    Ok(StressScenarioRecord {
        id: req_i64(row, 0, "id")?,
        name: req_str(row, 1, "name")?,
        shocks: req_json(row, 2, "shocks")?,
        notes: opt_str(row, 3, "notes")?,
        builtin: req_bool(row, 4, "builtin")?,
        active: req_bool(row, 5, "active")?,
        created_at: req_str(row, 6, "created_at")?,
        updated_at: req_str(row, 7, "updated_at")?,
    })
}

fn decode_scenario(row: &[Option<DataType>]) -> Result<ScenarioRecord, AppError> {
    Ok(ScenarioRecord {
        id: req_i64(row, 0, "id")?,
        name: req_str(row, 1, "name")?,
        storage: req_str(row, 2, "storage")?,
        base_at: req_str(row, 3, "base_at")?,
        notes: opt_str(row, 4, "notes")?,
        created_by: req_str(row, 5, "created_by")?,
        created_at: req_str(row, 6, "created_at")?,
        discarded_at: opt_str(row, 7, "discarded_at")?,
        discard_reason: opt_str(row, 8, "discard_reason")?,
    })
}

fn json_text(value: &Value, op: &str) -> Result<String, AppError> {
    serde_json::to_string(value).map_err(|_| {
        AppError::internal(
            format!("encode-{op}"),
            "Falha ao serializar JSON para o armazenamento.",
        )
    })
}

fn phase0_schema_metadata() -> Vec<SchemaObject> {
    let col = |name: &str, data_type: &str, nullable: bool, description: &str| SchemaColumn {
        name: name.to_string(),
        data_type: data_type.to_string(),
        nullable,
        description: description.to_string(),
        is_approx: name.ends_with("_approx"),
    };
    vec![
        SchemaObject {
            name: "institution".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Instituições financeiras, corretoras, exchanges e custódia própria."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da instituição."),
                col("name", "TEXT", false, "Nome único da instituição."),
                col("kind", "TEXT", false, "Tipo da instituição."),
                col("country", "TEXT", false, "País (ISO 3166-1 alfa-2)."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
            ],
        },
        SchemaObject {
            name: "account".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Contas dentro de cada instituição.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da conta."),
                col("institution_id", "INTEGER", false, "Instituição à qual pertence."),
                col("name", "TEXT", false, "Nome único da conta."),
                col("kind", "TEXT", false, "Tipo de conta."),
                col("tracking_mode", "TEXT", false, "Modo de acompanhamento: ledger ou balance."),
                col("jurisdiction", "TEXT", false, "Jurisdição fiscal: br ou foreign."),
                col("currency", "TEXT", false, "Moeda principal da conta."),
                col("status", "TEXT", false, "Situação da conta: active ou closed."),
                col("history_complete_since", "TEXT", true, "Data a partir da qual o histórico está completo."),
                col("synthetic_asset_id", "INTEGER", true, "Ativo sintético para contas de saldo."),
                col("external_refs", "TEXT", false, "Referências externas em JSON."),
                col("notes", "TEXT", true, "Observações da conta."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("updated_at", "TEXT", false, "Instante UTC da última atualização."),
            ],
        },
        SchemaObject {
            name: "asset".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Catálogo de ativos financeiros e bens patrimoniais.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do ativo."),
                col("kind", "TEXT", false, "Tipo de ativo do sistema."),
                col("symbol", "TEXT", true, "Código de negociação, quando houver."),
                col("name", "TEXT", false, "Nome do ativo."),
                col("currency", "TEXT", false, "Moeda do ativo."),
                col("identifiers", "TEXT", false, "Identificadores externos em JSON (ISIN, CNPJ etc.)."),
                col("terms", "TEXT", false, "Condições contratuais em JSON (indexador, taxa, vencimento)."),
                col("reserved", "BOOLEAN", false, "Marca de reserva fora da carteira investível."),
                col("price_source", "TEXT", true, "Fonte preferida de cotação."),
                col("status", "TEXT", false, "Situação: active ou inactive."),
                col("allocation_class_id", "INTEGER", true, "Classe de alocação específica do ativo (sobrescreve o padrão do tipo)."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("updated_at", "TEXT", false, "Instante UTC da última atualização."),
                col("risk", "TEXT", false, "Ajustes dos atributos de risco em JSON (moeda de exposição, país, emissor, grupo, indexador, liquidez, FGC, fator de estresse); `{}` sem ajuste."),
            ],
        },
        SchemaObject {
            name: "ledger_entry".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Lançamentos (fonte da verdade imutável; nunca apagados, apenas anulados)."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do lançamento."),
                col("account_id", "INTEGER", false, "Conta do lançamento."),
                col("date", "TEXT", false, "Data civil (AAAA-MM-DD)."),
                col("settlement_date", "TEXT", true, "Data de liquidação (AAAA-MM-DD)."),
                col("sequence", "INTEGER", false, "Ordem determinística na conta e data."),
                col("type", "TEXT", false, "Tipo do lançamento."),
                col("asset_id", "INTEGER", true, "Ativo movimentado."),
                col("quantity", "TEXT", true, "Quantidade em texto decimal exato."),
                col("quantity_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("unit_price", "TEXT", true, "Preço unitário em texto decimal exato."),
                col("gross_amount", "TEXT", true, "Valor bruto em texto decimal exato."),
                col("fees", "TEXT", true, "Custos e taxas em texto decimal exato."),
                col("tax_withheld", "TEXT", true, "Imposto retido na fonte em texto decimal exato."),
                col("net_amount", "TEXT", false, "Valor líquido em texto decimal exato."),
                col("net_amount_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("fx_rate", "TEXT", true, "Taxa de câmbio PTAX em texto decimal exato."),
                col("currency", "TEXT", false, "Moeda do valor."),
                col("import_batch_id", "INTEGER", true, "Lote de importação que originou o lançamento, quando importado."),
                col("document_id", "INTEGER", true, "Documento de origem vinculado ao lançamento, quando houver."),
                col("voided_at", "TEXT", true, "Instante UTC da anulação, se anulado."),
            ],
        },
        SchemaObject {
            name: "valuation".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Valores declarados de posições numa data.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único."),
                col("account_id", "INTEGER", false, "Conta."),
                col("asset_id", "INTEGER", false, "Ativo."),
                col("date", "TEXT", false, "Data civil do valor declarado."),
                col("amount", "TEXT", false, "Valor em texto decimal exato."),
                col("amount_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("currency", "TEXT", false, "Moeda do valor."),
                col("fx_rate", "TEXT", true, "Taxa de câmbio PTAX para moedas estrangeiras."),
                col("source", "TEXT", false, "Origem do valor declarado."),
                col("document_id", "INTEGER", true, "Documento de origem vinculado ao valor declarado, quando houver."),
                col("voided_at", "TEXT", true, "Instante UTC de anulação, se substituído."),
            ],
        },
        SchemaObject {
            name: "position".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Tabela derivada: quantidade atual por conta e ativo.".to_string(),
            columns: vec![
                col("account_id", "INTEGER", false, "Conta."),
                col("asset_id", "INTEGER", false, "Ativo."),
                col("quantity", "TEXT", false, "Quantidade exata em texto decimal."),
                col("quantity_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
            ],
        },
        SchemaObject {
            name: "holding".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Tabela derivada: custo total e preço médio por ativo e jurisdição."
                .to_string(),
            columns: vec![
                col("asset_id", "INTEGER", false, "Ativo."),
                col("jurisdiction", "TEXT", false, "Jurisdição fiscal."),
                col("quantity", "TEXT", false, "Quantidade consolidada."),
                col("total_cost", "TEXT", false, "Custo total na moeda do ativo."),
                col("avg_price", "TEXT", false, "Preço médio na moeda do ativo."),
                col("currency", "TEXT", false, "Moeda do ativo."),
                col("total_cost_brl", "TEXT", false, "Custo total em reais."),
                col("avg_price_brl", "TEXT", false, "Preço médio em reais."),
            ],
        },
        SchemaObject {
            name: "lot".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Tabela derivada: lotes individuais de renda fixa.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador do lote."),
                col("account_id", "INTEGER", false, "Conta."),
                col("asset_id", "INTEGER", false, "Ativo."),
                col("origin_entry_id", "INTEGER", false, "Lançamento de origem."),
                col("date", "TEXT", false, "Data de aquisição."),
                col("initial_quantity", "TEXT", false, "Quantidade inicial."),
                col("remaining_quantity", "TEXT", false, "Quantidade remanescente."),
                col("unit_cost", "TEXT", false, "Custo unitário na moeda do ativo."),
                col("unit_cost_brl", "TEXT", false, "Custo unitário em reais."),
                col("currency", "TEXT", false, "Moeda do lote."),
            ],
        },
        SchemaObject {
            name: "audit_log".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Trilha de auditoria imutável de todas as escritas.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador do registro de auditoria."),
                col("at", "TEXT", false, "Instante UTC da execução."),
                col("actor", "TEXT", false, "Autor da chamada."),
                col("capability", "TEXT", false, "Capacidade executada."),
                col("level", "TEXT", false, "Nível de escrita."),
                col("undoes_id", "INTEGER", true, "Registro desfeito por esta operação."),
                col("undone_by_id", "INTEGER", true, "Registro que desfez esta operação."),
            ],
        },
        SchemaObject {
            name: "idempotency_key".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Registro de chaves de idempotência de chamadas de escrita.".to_string(),
            columns: vec![
                col("key", "TEXT", false, "Chave de idempotência informada pelo cliente."),
                col("actor", "TEXT", false, "Autor da chamada."),
                col("capability", "TEXT", false, "Capacidade executada."),
                col("created_at", "TEXT", false, "Instante UTC da primeira execução."),
            ],
        },
        SchemaObject {
            name: "api_token".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Tokens de clientes autenticados (armazenados apenas como resumo SHA-256)."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador do token."),
                col("name", "TEXT", false, "Nome único do cliente."),
                col("profile", "TEXT", false, "Perfil de permissão."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("last_used_at", "TEXT", true, "Instante UTC do último uso."),
                col("revoked_at", "TEXT", true, "Instante UTC de revogação."),
            ],
        },
        SchemaObject {
            name: "setting".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Preferências persistidas em JSON alteráveis por ferramenta.".to_string(),
            columns: vec![
                col("key", "TEXT", false, "Chave da preferência."),
                col("value", "TEXT", false, "Valor JSON."),
                col("updated_at", "TEXT", false, "Instante UTC da última alteração."),
            ],
        },
        SchemaObject {
            name: "allocation_class".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Classes de alocação definidas pelo usuário para consolidar a carteira."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da classe."),
                col("code", "TEXT", false, "Código único em snake_case."),
                col("name", "TEXT", false, "Nome legível da classe."),
                col("sort_order", "INTEGER", false, "Ordem de exibição crescente."),
                col("archived", "BOOLEAN", false, "Indica se a classe está arquivada."),
            ],
        },
        SchemaObject {
            name: "asset_kind_class".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Mapeamento padrão de cada tipo de ativo do sistema para uma classe de alocação."
                .to_string(),
            columns: vec![
                col("asset_kind", "TEXT", false, "Tipo de ativo do sistema."),
                col("allocation_class_id", "INTEGER", false, "Classe de alocação padrão."),
            ],
        },
        SchemaObject {
            name: "price".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Cotações de fechamento diárias de mercado e cotas de fundos.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da cotação."),
                col("asset_id", "INTEGER", false, "Ativo cotado."),
                col("date", "TEXT", false, "Data civil da cotação (AAAA-MM-DD)."),
                col("close", "TEXT", false, "Preço de fechamento exato em texto decimal."),
                col("close_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("currency", "TEXT", false, "Moeda da cotação."),
                col("source", "TEXT", false, "Origem da cotação (ex.: brapi, cvm, manual)."),
                col("collected_at", "TEXT", false, "Instante UTC da coleta."),
                col("suspect", "BOOLEAN", false, "Indica variação anormal sinalizada como suspeita."),
            ],
        },
        SchemaObject {
            name: "fx_rate".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Taxas de câmbio PTAX diárias (reais por unidade da moeda estrangeira)."
                .to_string(),
            columns: vec![
                col("currency", "TEXT", false, "Código ISO 4217 da moeda estrangeira."),
                col("date", "TEXT", false, "Data civil da taxa (AAAA-MM-DD)."),
                col("buy", "TEXT", false, "Taxa PTAX de compra exata em texto decimal."),
                col("sell", "TEXT", false, "Taxa PTAX de venda exata em texto decimal."),
                col("buy_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("sell_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("source", "TEXT", false, "Origem da taxa (ex.: bcb_ptax)."),
                col("collected_at", "TEXT", false, "Instante UTC da coleta."),
            ],
        },
        SchemaObject {
            name: "index_value".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Séries de índices de mercado (CDI, SELIC, IPCA, IGPM, IBOV)."
                .to_string(),
            columns: vec![
                col("index_code", "TEXT", false, "Código do índice (ex.: CDI, IPCA, IBOV)."),
                col("date", "TEXT", false, "Data de referência (AAAA-MM-DD)."),
                col("value", "TEXT", false, "Valor exato do índice em texto decimal."),
                col("value_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("source", "TEXT", false, "Origem da série."),
                col("collected_at", "TEXT", false, "Instante UTC da coleta."),
            ],
        },
        SchemaObject {
            name: "holiday".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Calendário de feriados financeiros usados no cálculo de dias úteis."
                .to_string(),
            columns: vec![
                col("calendar", "TEXT", false, "Identificador do calendário (ex.: BR)."),
                col("date", "TEXT", false, "Data civil do feriado (AAAA-MM-DD)."),
                col("name", "TEXT", false, "Nome do feriado."),
            ],
        },
        SchemaObject {
            name: "market_usage".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Contador mensal de chamadas por fonte externa de dados de mercado."
                .to_string(),
            columns: vec![
                col("source", "TEXT", false, "Nome da fonte externa."),
                col("month", "TEXT", false, "Mês de referência (AAAA-MM)."),
                col("calls", "INTEGER", false, "Total de chamadas acumuladas no mês."),
            ],
        },
        SchemaObject {
            name: "portfolio_snapshot".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Tabela derivada: retrato diário consolidado do patrimônio.".to_string(),
            columns: vec![
                col("date", "TEXT", false, "Data civil do retrato (AAAA-MM-DD)."),
                col("net_worth_brl", "TEXT", false, "Patrimônio total exato em BRL."),
                col("net_worth_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("investable_brl", "TEXT", false, "Carteira investível exata em BRL."),
                col("investable_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("daily_flow_brl", "TEXT", false, "Fluxo líquido de aportes/resgates do dia em BRL."),
                col("oldest_data", "TEXT", true, "Data do dado mais antigo usado no retrato."),
                col("missing_count", "INTEGER", false, "Quantidade de posições sem avaliação."),
                col("stale_count", "INTEGER", false, "Quantidade de posições com dado vencido."),
                col("computed_at", "TEXT", false, "Instante UTC do cálculo."),
            ],
        },
        SchemaObject {
            name: "snapshot_position".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Tabela derivada: posições avaliadas dentro de cada retrato diário."
                .to_string(),
            columns: vec![
                col("date", "TEXT", false, "Data civil do retrato."),
                col("account_id", "INTEGER", false, "Conta."),
                col("asset_id", "INTEGER", false, "Ativo."),
                col("quantity", "TEXT", false, "Quantidade exata na data."),
                col("price_used", "TEXT", true, "Preço unitário utilizado, quando aplicável."),
                col("price_date", "TEXT", true, "Data do dado de preço/valor utilizado."),
                col("valuation_method", "TEXT", false, "Método de avaliação aplicado."),
                col("value_original", "TEXT", true, "Valor exato na moeda original."),
                col("currency", "TEXT", false, "Moeda original da posição."),
                col("value_brl", "TEXT", true, "Valor exato em BRL."),
                col("value_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("allocation_class_id", "INTEGER", true, "Classe de alocação efetiva."),
                col("freshness", "TEXT", false, "Situação de frescor: fresh, stale ou missing."),
            ],
        },
        SchemaObject {
            name: "routine".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Configuração e agendamento das rotinas determinísticas do sistema."
                .to_string(),
            columns: vec![
                col("name", "TEXT", false, "Nome único da rotina."),
                col("schedule", "TEXT", false, "Regra de agendamento."),
                col("enabled", "BOOLEAN", false, "Indica se a rotina está habilitada."),
                col("config", "TEXT", false, "Configuração JSON da rotina."),
                col("last_run_at", "TEXT", true, "Instante UTC da última execução."),
                col("next_run_at", "TEXT", true, "Instante UTC previsto da próxima execução."),
            ],
        },
        SchemaObject {
            name: "routine_run".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Histórico de execuções das rotinas determinísticas.".to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador da execução."),
                col("routine", "TEXT", false, "Nome da rotina executada."),
                col("started_at", "TEXT", false, "Instante UTC de início."),
                col("finished_at", "TEXT", true, "Instante UTC de término."),
                col("status", "TEXT", false, "Situação: running, ok ou error."),
                col("summary", "TEXT", false, "Resumo estruturado em JSON."),
                col("error", "TEXT", true, "Mensagem de erro, quando houver."),
            ],
        },
        SchemaObject {
            name: "dashboard_session".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Sessões autenticadas do dashboard (cookie armazenado como hash SHA-256)."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador da sessão."),
                col("token_hash", "TEXT", false, "Hash SHA-256 do cookie de sessão."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("last_seen_at", "TEXT", false, "Instante UTC da última atividade."),
                col("expires_at", "TEXT", false, "Instante UTC de expiração."),
                col("revoked_at", "TEXT", true, "Instante UTC de revogação, se encerrada."),
            ],
        },
        SchemaObject {
            name: "dashboard_login_code".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Códigos temporários de uso único para abrir sessão no dashboard."
                .to_string(),
            columns: vec![
                col("code_hash", "TEXT", false, "Hash SHA-256 do código de uso único."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("expires_at", "TEXT", false, "Instante UTC de expiração."),
                col("used_at", "TEXT", true, "Instante UTC em que foi consumido."),
            ],
        },
        SchemaObject {
            name: "document".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Documentos originais guardados como prova de origem (conteúdo binário BLOB criptografado)."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do documento."),
                col("sha256", "TEXT", false, "Resumo criptográfico SHA-256 em hexadecimal (único)."),
                col("filename", "TEXT", false, "Nome original do arquivo."),
                col("mime", "TEXT", false, "Tipo MIME do arquivo."),
                col("size_bytes", "INTEGER", false, "Tamanho original em bytes."),
                col("content", "BLOB", false, "Conteúdo binário original (ocultado em sql_query)."),
                col("text", "TEXT", true, "Texto extraído para busca e leitura."),
                col("kind", "TEXT", false, "Classificação do documento: position_statement, trade_statement, movement_statement, income_report, tax_report, balance_statement, other ou connection_data."),
                col("account_id", "INTEGER", true, "Conta associada, quando houver."),
                col("period_start", "TEXT", true, "Data inicial do período coberto (AAAA-MM-DD)."),
                col("period_end", "TEXT", true, "Data final do período coberto (AAAA-MM-DD)."),
                col("registered_by", "TEXT", false, "Autor que registrou o documento."),
                col("registered_at", "TEXT", false, "Instante UTC de registro."),
            ],
        },
        SchemaObject {
            name: "import_batch".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Lotes de importação em conferência ou finalizados vinculados a um documento."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do lote."),
                col("document_id", "INTEGER", false, "Documento de origem associado."),
                col("status", "TEXT", false, "Situação: draft, validated, committed, discarded ou reverted."),
                col("importer", "TEXT", false, "Nome do importador determinístico (vazio quando lido pela IA)."),
                col("created_by", "TEXT", false, "Autor que criou o lote."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("period_start", "TEXT", true, "Data inicial do período coberto."),
                col("period_end", "TEXT", true, "Data final do período coberto."),
                col("new_assets", "TEXT", false, "Novos ativos propostos em JSON."),
                col("validation", "TEXT", false, "Resultado determinístico da validação em JSON."),
                col("restore_point", "TEXT", true, "Ponto de restauração criado na confirmação, quando houver."),
                col("committed_at", "TEXT", true, "Instante UTC da confirmação."),
                col("committed_by", "TEXT", true, "Autor que confirmou o lote."),
                col("reverted_at", "TEXT", true, "Instante UTC da reversão via audit_undo."),
            ],
        },
        SchemaObject {
            name: "import_entry".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Lançamentos propostos dentro de um lote de importação em conferência."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do lançamento proposto."),
                col("batch_id", "INTEGER", false, "Lote de importação ao qual pertence."),
                col("line_no", "INTEGER", false, "Número sequencial da linha no documento."),
                col("payload", "TEXT", false, "Carga JSON no formato de entrada de entry_record."),
                col("source_ref", "TEXT", true, "Referência ao trecho ou linha original do documento."),
                col("status", "TEXT", false, "Situação: pending, duplicate, excluded ou committed."),
                col("issues", "TEXT", false, "Lista JSON de bloqueios e avisos específicos desta linha."),
                col("ledger_entry_id", "INTEGER", true, "Lançamento criado em ledger_entry após confirmação."),
            ],
        },
        SchemaObject {
            name: "import_declared_position".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Posições finais declaradas pelo documento para conferência de posição do lote."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da posição declarada."),
                col("batch_id", "INTEGER", false, "Lote de importação ao qual pertence."),
                col("account_id", "INTEGER", false, "Conta da posição declarada."),
                col("asset_ref", "TEXT", false, "Referência do ativo informada pelo documento."),
                col("date", "TEXT", false, "Data civil da posição declarada (AAAA-MM-DD)."),
                col("quantity", "TEXT", false, "Quantidade final declarada em texto decimal exato."),
                col("quantity_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
            ],
        },
        SchemaObject {
            name: "allocation_policy".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Versões da política de investimentos do usuário (no máximo uma ativa)."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da política."),
                col("version", "INTEGER", false, "Número sequencial único da versão."),
                col("status", "TEXT", false, "Situação da versão: active ou archived."),
                col("effective_from", "TEXT", false, "Data civil de início de vigência (AAAA-MM-DD)."),
                col("rules", "TEXT", false, "Regras estruturadas da política em JSON."),
                col("text", "TEXT", false, "Parte qualitativa da política em linguagem natural."),
                col("reason", "TEXT", true, "Motivo registrado na criação da versão."),
                col("created_by", "TEXT", false, "Autor que gravou esta versão."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
            ],
        },
        SchemaObject {
            name: "policy_target".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Percentuais alvo e bandas de tolerância por classe de alocação de cada política."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do alvo."),
                col("policy_id", "INTEGER", false, "Política de alocação à qual pertence."),
                col("allocation_class_id", "INTEGER", false, "Classe de alocação alvo."),
                col("target_pct", "TEXT", false, "Percentual alvo em texto decimal exato (soma 100 na política)."),
                col("band_pct", "TEXT", false, "Banda de tolerância em texto decimal exato."),
            ],
        },
        SchemaObject {
            name: "cashflow_month".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Registro mensal consolidado de receita e despesa (sem categorias de gasto)."
                .to_string(),
            columns: vec![
                col("month", "TEXT", false, "Mês de referência no formato AAAA-MM (chave primária)."),
                col("income", "TEXT", false, "Receita total líquida do mês em texto decimal exato."),
                col("expenses", "TEXT", false, "Despesa total do mês em texto decimal exato."),
                col("extraordinary_income", "TEXT", false, "Parcela extraordinária da receita em texto decimal exato."),
                col("extraordinary_expenses", "TEXT", false, "Parcela extraordinária da despesa em texto decimal exato."),
                col("notes", "TEXT", true, "Observações opcionais do mês."),
                col("created_by", "TEXT", false, "Autor que criou o registro."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("updated_at", "TEXT", false, "Instante UTC da última atualização."),
            ],
        },
        SchemaObject {
            name: "report".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Relatórios gravados em Markdown com dados estruturados em JSON."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do relatório."),
                col("kind", "TEXT", false, "Classificação: monthly_close, risk_review, policy_review, tax_year ou custom."),
                col("title", "TEXT", false, "Título do relatório."),
                col("period", "TEXT", true, "Período de referência opcional (ex.: AAAA-MM ou AAAA)."),
                col("body", "TEXT", false, "Conteúdo do relatório em Markdown."),
                col("data", "TEXT", false, "Dados numéricos estruturados em JSON."),
                col("created_by", "TEXT", false, "Autor que gravou o relatório."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
            ],
        },
        SchemaObject {
            name: "decision".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Diário de decisões financeiras com contexto, motivo e data opcional de revisão."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da decisão."),
                col("date", "TEXT", false, "Data civil da decisão (AAAA-MM-DD)."),
                col("title", "TEXT", false, "Título resumido da decisão."),
                col("body", "TEXT", false, "Descrição e justificativa da decisão."),
                col("context", "TEXT", false, "Contexto numérico do momento em JSON."),
                col("report_id", "INTEGER", true, "Relatório associado, quando houver."),
                col("review_on", "TEXT", true, "Data civil futura opcional para revisão (AAAA-MM-DD)."),
                col("created_by", "TEXT", false, "Autor que registrou a decisão."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
            ],
        },
        SchemaObject {
            name: "alert".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Alertas das rotinas: tipo, severidade, assunto, texto sem valores em moeda, dados e ciclo de vida."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do alerta."),
                col("kind", "TEXT", false, "Tipo: allocation_drift, stale_valuation, missing_price, maturity, month_close, routine_failed, integrity, concentration_limit, fgc_limit, reserve_shortfall, sharp_drop, darf_due, wallet_mismatch, batch_review ou connection_attention."),
                col("severity", "TEXT", false, "Severidade: info, attention ou urgent."),
                col("group_key", "TEXT", false, "Chave da condição; no máximo um alerta vivo por chave."),
                col("subject_kind", "TEXT", false, "Assunto: account, asset, position, class, month, routine, system, issuer, institution, portfolio ou import_batch."),
                col("subject_ref", "TEXT", false, "Identificador do assunto (ex.: id da classe, conta:ativo, AAAA-MM)."),
                col("subject_label", "TEXT", false, "Nome legível do assunto."),
                col("title", "TEXT", false, "Título, sem valores em moeda."),
                col("body", "TEXT", false, "Texto, sem valores em moeda."),
                col("data", "TEXT", false, "Dados estruturados em JSON (decimais em texto)."),
                col("status", "TEXT", false, "Situação: open, seen, dismissed ou resolved."),
                col("created_by", "TEXT", false, "Autor que criou o alerta (rotina)."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("updated_at", "TEXT", false, "Instante UTC da última mudança."),
                col("seen_at", "TEXT", true, "Instante UTC em que foi marcado como visto."),
                col("dismissed_at", "TEXT", true, "Instante UTC em que foi dispensado."),
                col("resolved_at", "TEXT", true, "Instante UTC em que a condição deixou de valer."),
            ],
        },
        SchemaObject {
            name: "notification".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Fila de saída do Telegram, só com referências (nunca o texto enviado)."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da notificação."),
                col("channel", "TEXT", false, "Canal: telegram."),
                col("alert_id", "INTEGER", true, "Alerta notificado, quando houver."),
                col("report_id", "INTEGER", true, "Relatório gravado por agente agendado, quando houver."),
                col("severity", "TEXT", false, "Severidade usada no despacho."),
                col("status", "TEXT", false, "Situação: pending, sent, failed ou skipped."),
                col("attempts", "INTEGER", false, "Tentativas de envio feitas."),
                col("created_at", "TEXT", false, "Instante UTC de entrada na fila."),
                col("next_attempt_at", "TEXT", false, "Instante UTC da próxima tentativa."),
                col("sent_at", "TEXT", true, "Instante UTC do envio."),
                col("error", "TEXT", true, "Último erro de envio, sem segredos."),
            ],
        },
        SchemaObject {
            name: "goal".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Metas financeiras: valor em reais de hoje ou independência financeira, com escopo, data desejada e prioridade."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da meta."),
                col("name", "TEXT", false, "Nome da meta."),
                col("kind", "TEXT", false, "Tipo: amount ou financial_independence."),
                col("scope", "TEXT", false, "Escopo: net_worth, investable ou class:<código>."),
                col("target_amount", "TEXT", true, "Valor da meta em reais de hoje (texto decimal), só em amount."),
                col("currency", "TEXT", false, "Moeda do valor (BRL)."),
                col("target_date", "TEXT", true, "Data desejada (AAAA-MM-DD)."),
                col("priority", "INTEGER", false, "Prioridade; menor vem primeiro."),
                col("params", "TEXT", false, "Parâmetros adicionais em JSON."),
                col("notes", "TEXT", true, "Notas livres."),
                col("status", "TEXT", false, "Situação: active, achieved ou archived."),
                col("created_by", "TEXT", false, "Autor que criou a meta."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("updated_at", "TEXT", false, "Instante UTC da última mudança."),
            ],
        },
        SchemaObject {
            name: "stress_scenario".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Cenários de estresse: choques em percentual por fator, com exemplos que trazem os choques vazios até o usuário defini-los."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do cenário de estresse."),
                col("name", "TEXT", false, "Nome único do cenário."),
                col("shocks", "TEXT", false, "Choques em JSON, texto decimal: equity_br, real_estate_funds, equity_foreign, usd_brl, crypto, property (%) e interest_rate_pp (pontos)."),
                col("notes", "TEXT", true, "Notas livres."),
                col("builtin", "BOOLEAN", false, "Exemplo trazido pela plataforma."),
                col("active", "BOOLEAN", false, "Ativo na lista; um cenário é desativado, nunca apagado."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("updated_at", "TEXT", false, "Instante UTC da última mudança."),
            ],
        },
        SchemaObject {
            name: "scenario".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Cenários \"e se\": cópias isoladas do banco em data/scenarios/, para testar decisões sem tocar no principal."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do cenário."),
                col("name", "TEXT", false, "Nome do cenário."),
                col("storage", "TEXT", false, "Arquivo da cópia, relativo a data/scenarios/."),
                col("base_at", "TEXT", false, "Instante UTC em que a cópia foi feita."),
                col("notes", "TEXT", true, "Notas livres."),
                col("created_by", "TEXT", false, "Autor que criou o cenário."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("discarded_at", "TEXT", true, "Instante UTC do descarte."),
                col("discard_reason", "TEXT", true, "Motivo do descarte."),
            ],
        },
        SchemaObject {
            name: "tax_payment".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Pagamentos de DARF registrados pela pessoa. Dado de origem: é anulado, nunca apagado."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do pagamento."),
                col("period", "TEXT", false, "Período de apuração (AAAA-MM)."),
                col("revenue_code", "TEXT", false, "Código de receita do DARF."),
                col("amount", "TEXT", false, "Principal pago (texto decimal); é o que quita o imposto do período."),
                col("amount_approx", "REAL", true, "Principal aproximado, para ordenar e somar."),
                col("fine", "TEXT", true, "Multa paga junto (texto decimal)."),
                col("interest", "TEXT", true, "Juros pagos junto (texto decimal)."),
                col("paid_on", "TEXT", false, "Data do pagamento (AAAA-MM-DD)."),
                col("document_id", "INTEGER", true, "Comprovante em document, quando houver."),
                col("notes", "TEXT", true, "Notas livres."),
                col("created_by", "TEXT", false, "Autor do registro."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("voided_at", "TEXT", true, "Instante UTC da anulação."),
                col("void_reason", "TEXT", true, "Motivo da anulação."),
            ],
        },
        SchemaObject {
            name: "tax_carryforward".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Saldos de prejuízo a compensar informados pela pessoa, um vigente por categoria."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único do saldo."),
                col("category", "TEXT", false, "Categoria: exchange_common, day_trade, fii_fiagro ou foreign."),
                col("period", "TEXT", false, "Primeiro período em que o saldo vale: AAAA-MM, ou AAAA em foreign."),
                col("loss", "TEXT", false, "Prejuízo a compensar no início do período (texto decimal)."),
                col("notes", "TEXT", true, "Notas livres."),
                col("created_by", "TEXT", false, "Autor do registro."),
                col("created_at", "TEXT", false, "Instante UTC de criação."),
                col("voided_at", "TEXT", true, "Instante UTC da anulação; nulo no saldo vigente."),
            ],
        },
        SchemaObject {
            name: "tax_assessment".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Apuração de imposto por período e categoria. Derivada: refeita a cada reprocessamento. Apuração de apoio, a conferir com os informes."
                .to_string(),
            columns: vec![
                col("period", "TEXT", false, "Período: AAAA-MM, ou AAAA na categoria foreign."),
                col("category", "TEXT", false, "Categoria: exchange_common, day_trade, fii_fiagro, crypto ou foreign."),
                col("jurisdiction", "TEXT", false, "Jurisdição: br ou foreign."),
                col("rule_set", "TEXT", false, "Conjunto de regras usado na apuração."),
                col("sales_total", "TEXT", false, "Total vendido no período, em reais (texto decimal)."),
                col("result", "TEXT", false, "Resultado do período, em reais; negativo é prejuízo."),
                col("exempt_gain", "TEXT", false, "Ganho isento do período."),
                col("loss_used", "TEXT", false, "Prejuízo anterior compensado no período."),
                col("loss_balance", "TEXT", false, "Prejuízo a compensar ao fim do período."),
                col("tax_base", "TEXT", false, "Base de cálculo."),
                col("tax", "TEXT", false, "Imposto da categoria, antes do IRRF."),
                col("tax_approx", "REAL", true, "Imposto aproximado, para ordenar e somar."),
                col("needs_review", "BOOLEAN", false, "Verdadeiro quando a apuração está a conferir."),
                col("review_reasons", "TEXT", false, "Motivos de conferência, em JSON."),
            ],
        },
        SchemaObject {
            name: "wallet_reading".to_string(),
            kind: SchemaObjectKind::Table,
            description: "Saldos lidos da rede, da Coinbase ou de uma instituição pelo Open Finance, por conta, ativo e rede. Dado de origem, como as cotações: linhas não são apagadas. Não guarda o endereço nem o identificador do item."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador único da leitura."),
                col("account_id", "INTEGER", false, "Conta lida."),
                col("asset_id", "INTEGER", false, "Ativo lido."),
                col("network", "TEXT", false, "Rede lida (ex.: ethereum, bitcoin, solana), coinbase ou pluggy."),
                col("source", "TEXT", false, "Rotina que leu: wallet_sync, coinbase_sync ou pluggy_sync."),
                col("provider", "TEXT", false, "Serviço consultado (ex.: alchemy, mempool, coinbase, pluggy)."),
                col("quantity", "TEXT", false, "Quantidade lida, exata, em texto decimal."),
                col("quantity_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("block_ref", "TEXT", true, "Bloco ou marcador da leitura, quando a fonte informa."),
                col("read_at", "TEXT", false, "Instante UTC da leitura."),
            ],
        },
        SchemaObject {
            name: "v_entry".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável de lançamentos válidos (não anulados) com conta, instituição e ativo."
                .to_string(),
            columns: vec![
                col("id", "INTEGER", false, "Identificador do lançamento."),
                col("date", "TEXT", false, "Data civil."),
                col("settlement_date", "TEXT", true, "Data de liquidação."),
                col("sequence", "INTEGER", false, "Ordem na conta e data."),
                col("type", "TEXT", false, "Tipo de lançamento."),
                col("account_id", "INTEGER", false, "Identificador da conta."),
                col("account_name", "TEXT", false, "Nome da conta."),
                col("institution_name", "TEXT", false, "Nome da instituição."),
                col("jurisdiction", "TEXT", false, "Jurisdição fiscal."),
                col("asset_id", "INTEGER", true, "Identificador do ativo."),
                col("asset_kind", "TEXT", true, "Tipo do ativo."),
                col("asset_symbol", "TEXT", true, "Código do ativo."),
                col("asset_name", "TEXT", true, "Nome do ativo."),
                col("quantity", "TEXT", true, "Quantidade exata."),
                col("quantity_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("net_amount", "TEXT", false, "Valor líquido exato."),
                col("net_amount_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("currency", "TEXT", false, "Moeda."),
            ],
        },
        SchemaObject {
            name: "v_position".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável de posições atuais com ativo, conta, instituição e preço médio."
                .to_string(),
            columns: vec![
                col("account_id", "INTEGER", false, "Identificador da conta."),
                col("account_name", "TEXT", false, "Nome da conta."),
                col("institution_name", "TEXT", false, "Nome da instituição."),
                col("tracking_mode", "TEXT", false, "Modo de acompanhamento da conta."),
                col("jurisdiction", "TEXT", false, "Jurisdição fiscal."),
                col("asset_id", "INTEGER", false, "Identificador do ativo."),
                col("asset_kind", "TEXT", false, "Tipo do ativo."),
                col("asset_symbol", "TEXT", true, "Código do ativo."),
                col("asset_name", "TEXT", false, "Nome do ativo."),
                col("asset_currency", "TEXT", false, "Moeda do ativo."),
                col("reserved", "BOOLEAN", false, "Marca de reserva."),
                col("quantity", "TEXT", false, "Quantidade exata."),
                col("quantity_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("total_cost", "TEXT", true, "Custo total na moeda do ativo."),
                col("avg_price", "TEXT", true, "Preço médio na moeda do ativo."),
                col("total_cost_brl", "TEXT", true, "Custo total em BRL."),
                col("avg_price_brl", "TEXT", true, "Preço médio em BRL."),
            ],
        },
        SchemaObject {
            name: "v_price_latest".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável com a cotação mais recente disponível para cada ativo."
                .to_string(),
            columns: vec![
                col("asset_id", "INTEGER", false, "Identificador do ativo."),
                col("asset_symbol", "TEXT", true, "Código do ativo."),
                col("asset_name", "TEXT", false, "Nome do ativo."),
                col("asset_kind", "TEXT", false, "Tipo do ativo."),
                col("date", "TEXT", false, "Data da cotação mais recente."),
                col("close", "TEXT", false, "Preço de fechamento exato."),
                col("close_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("currency", "TEXT", false, "Moeda da cotação."),
                col("source", "TEXT", false, "Origem da cotação."),
                col("collected_at", "TEXT", false, "Instante UTC da coleta."),
                col("suspect", "BOOLEAN", false, "Sinalização de cotação suspeita."),
            ],
        },
        SchemaObject {
            name: "v_networth_daily".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável da série diária de patrimônio consolidado e investível."
                .to_string(),
            columns: vec![
                col("date", "TEXT", false, "Data civil do retrato."),
                col("net_worth_brl", "TEXT", false, "Patrimônio total exato em BRL."),
                col("net_worth_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("investable_brl", "TEXT", false, "Carteira investível exata em BRL."),
                col("investable_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("daily_flow_brl", "TEXT", false, "Fluxo diário líquido em BRL."),
                col("oldest_data", "TEXT", true, "Data do dado mais antigo usado no retrato."),
                col("missing_count", "INTEGER", false, "Posições sem avaliação."),
                col("stale_count", "INTEGER", false, "Posições com dado vencido."),
                col("computed_at", "TEXT", false, "Instante UTC do cálculo."),
            ],
        },
        SchemaObject {
            name: "v_allocation_daily".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável das posições diárias com classe de alocação para análise histórica."
                .to_string(),
            columns: vec![
                col("date", "TEXT", false, "Data civil do retrato."),
                col("allocation_class_id", "INTEGER", true, "Identificador da classe de alocação."),
                col("allocation_class_code", "TEXT", true, "Código da classe de alocação."),
                col("allocation_class_name", "TEXT", true, "Nome da classe de alocação."),
                col("account_id", "INTEGER", false, "Identificador da conta."),
                col("asset_id", "INTEGER", false, "Identificador do ativo."),
                col("value_brl", "TEXT", true, "Valor exato em BRL."),
                col("value_brl_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("freshness", "TEXT", false, "Situação de frescor da avaliação."),
            ],
        },
        SchemaObject {
            name: "v_income".to_string(),
            kind: SchemaObjectKind::View,
            description: "Visão estável dos proventos e juros recebidos: lançamentos válidos de dividend, jcp, fund_distribution, interest e lending_fee, com conta, instituição, ativo e classe."
                .to_string(),
            columns: vec![
                col("entry_id", "INTEGER", false, "Identificador do lançamento."),
                col("date", "TEXT", false, "Data civil do recebimento."),
                col("type", "TEXT", false, "Tipo do provento (dividend, jcp, fund_distribution, interest, lending_fee)."),
                col("account_id", "INTEGER", false, "Identificador da conta."),
                col("account_name", "TEXT", false, "Nome da conta."),
                col("institution_id", "INTEGER", false, "Identificador da instituição."),
                col("institution_name", "TEXT", false, "Nome da instituição."),
                col("asset_id", "INTEGER", true, "Identificador do ativo pagador."),
                col("asset_symbol", "TEXT", true, "Código do ativo."),
                col("asset_name", "TEXT", true, "Nome do ativo."),
                col("asset_kind", "TEXT", true, "Tipo do ativo."),
                col("allocation_class_id", "INTEGER", true, "Classe de alocação do ativo (própria ou do tipo)."),
                col("gross_amount", "TEXT", true, "Valor bruto exato."),
                col("tax_withheld", "TEXT", true, "Imposto retido exato."),
                col("net_amount", "TEXT", false, "Valor líquido exato."),
                col("net_amount_approx", "REAL", true, "Aproximação REAL para ordenação/filtro; não somar."),
                col("currency", "TEXT", false, "Moeda do lançamento."),
                col("fx_rate", "TEXT", true, "Câmbio registrado no lançamento, quando em moeda estrangeira."),
            ],
        },
    ]
}

fn format_epoch_ms_utc(ms: u64) -> String {
    let millis = i64::try_from(ms).unwrap_or(0);
    Timestamp::from_millisecond(millis)
        .map(|ts| ts.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

fn validate_restore_point_name(name: &str) -> Result<(), AppError> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(AppError::validation(
            "name",
            "Nome de ponto de restauração inválido.",
            "Use de 1 a 64 caracteres contendo apenas letras ASCII, dígitos, hífen ou sublinhado.",
        ));
    }
    Ok(())
}

// ============================================================================
// StoreRead implementation for FerrousReadTx
// ============================================================================

impl StoreRead for FerrousReadTx<'_> {
    fn get_institution(&self, id: i64) -> Result<Option<Institution>, AppError> {
        let sql = format!("SELECT {INSTITUTION_COLS} FROM institution WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_institution", None))?;
        decode_opt_row(rs, decode_institution)
    }

    fn get_institution_by_name(&self, name: &str) -> Result<Option<Institution>, AppError> {
        let sql = format!("SELECT {INSTITUTION_COLS} FROM institution WHERE name = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(name)])
            .map_err(|e| map_db_err(self.conn, e, "get_institution_by_name", None))?;
        decode_opt_row(rs, decode_institution)
    }

    fn list_institutions(&self, filter: &InstitutionFilter) -> Result<Vec<Institution>, AppError> {
        let all = self.list_all_institutions()?;
        let filtered: Vec<Institution> = all
            .into_iter()
            .filter(|i| filter.kind.is_none_or(|k| i.kind == k))
            .filter(|i| {
                filter
                    .country
                    .as_deref()
                    .is_none_or(|c| i.country.eq_ignore_ascii_case(c))
            })
            .collect();
        Ok(slice_page(filtered, filter.limit, filter.offset))
    }

    fn list_all_institutions(&self) -> Result<Vec<Institution>, AppError> {
        let sql = format!("SELECT {INSTITUTION_COLS} FROM institution ORDER BY id ASC");
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_all_institutions", None))?;
        decode_rows(rs, decode_institution)
    }

    fn get_account(&self, id: i64) -> Result<Option<Account>, AppError> {
        let sql = format!("SELECT {ACCOUNT_COLS} FROM account WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_account", None))?;
        decode_opt_row(rs, decode_account)
    }

    fn get_account_by_name(&self, name: &str) -> Result<Option<Account>, AppError> {
        let sql = format!("SELECT {ACCOUNT_COLS} FROM account WHERE name = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(name)])
            .map_err(|e| map_db_err(self.conn, e, "get_account_by_name", None))?;
        decode_opt_row(rs, decode_account)
    }

    fn list_accounts(&self, filter: &AccountFilter) -> Result<Vec<Account>, AppError> {
        let all = self.list_all_accounts()?;
        let filtered: Vec<Account> = all
            .into_iter()
            .filter(|a| {
                filter
                    .institution_id
                    .is_none_or(|id| a.institution_id == id)
            })
            .filter(|a| filter.status.is_none_or(|s| a.status == s))
            .filter(|a| filter.tracking_mode.is_none_or(|m| a.tracking_mode == m))
            .filter(|a| filter.jurisdiction.is_none_or(|j| a.jurisdiction == j))
            .collect();
        Ok(slice_page(filtered, filter.limit, filter.offset))
    }

    fn list_all_accounts(&self) -> Result<Vec<Account>, AppError> {
        let sql = format!("SELECT {ACCOUNT_COLS} FROM account ORDER BY id ASC");
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_all_accounts", None))?;
        decode_rows(rs, decode_account)
    }

    fn account_last_updated_at(&self, account_id: i64) -> Result<Option<String>, AppError> {
        let entry_rs = self
            .conn
            .query_with(
                "SELECT MAX(date) FROM ledger_entry WHERE account_id = ?1 AND voided_at IS NULL",
                [Param::from(account_id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "account_last_updated_entry", None))?;
        let val_rs = self
            .conn
            .query_with(
                "SELECT MAX(date) FROM valuation WHERE account_id = ?1 AND voided_at IS NULL",
                [Param::from(account_id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "account_last_updated_valuation", None))?;

        let max_entry = entry_rs
            .rows
            .first()
            .and_then(|r| opt_str(r, 0, "max_entry_date").ok().flatten());
        let max_val = val_rs
            .rows
            .first()
            .and_then(|r| opt_str(r, 0, "max_val_date").ok().flatten());

        Ok(match (max_entry, max_val) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        })
    }

    fn get_asset(&self, id: i64) -> Result<Option<Asset>, AppError> {
        let sql = format!("SELECT {ASSET_COLS} FROM asset WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_asset", None))?;
        decode_opt_row(rs, decode_asset)
    }

    fn get_asset_by_kind_symbol(
        &self,
        kind: AssetKind,
        symbol: &str,
    ) -> Result<Option<Asset>, AppError> {
        let sql = format!("SELECT {ASSET_COLS} FROM asset WHERE kind = ?1 AND symbol = ?2");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(kind.as_str()), Param::from(symbol)])
            .map_err(|e| map_db_err(self.conn, e, "get_asset_by_kind_symbol", None))?;
        decode_opt_row(rs, decode_asset)
    }

    fn list_assets(&self, filter: &AssetFilter) -> Result<Vec<Asset>, AppError> {
        let all = self.list_all_assets()?;
        let query_lower = filter.query.as_deref().map(str::to_lowercase);
        let filtered: Vec<Asset> = all
            .into_iter()
            .filter(|a| filter.kind.is_none_or(|k| a.kind == k))
            .filter(|a| filter.status.is_none_or(|s| a.status == s))
            .filter(|a| {
                query_lower.as_deref().is_none_or(|q| {
                    a.name.to_lowercase().contains(q)
                        || a.symbol
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase().contains(q))
                        || a.identifiers.to_string().to_lowercase().contains(q)
                })
            })
            .collect();
        Ok(slice_page(filtered, filter.limit, filter.offset))
    }

    fn list_all_assets(&self) -> Result<Vec<Asset>, AppError> {
        let sql = format!("SELECT {ASSET_COLS} FROM asset ORDER BY id ASC");
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_all_assets", None))?;
        decode_rows(rs, decode_asset)
    }

    fn get_entry(&self, id: i64) -> Result<Option<LedgerEntry>, AppError> {
        let sql = format!("SELECT {ENTRY_COLS} FROM ledger_entry WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_entry", None))?;
        decode_opt_row(rs, decode_entry)
    }

    fn list_entries(&self, filter: &EntryFilter) -> Result<Vec<LedgerEntry>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if !filter.include_voided {
            clauses.push("voided_at IS NULL".to_string());
        }
        if let Some(account_id) = filter.account_id {
            params.push(Param::from(account_id));
            clauses.push(format!("account_id = ?{}", params.len()));
        }
        if let Some(asset_id) = filter.asset_id {
            params.push(Param::from(asset_id));
            clauses.push(format!("asset_id = ?{}", params.len()));
        }
        if let Some(entry_type) = filter.entry_type {
            params.push(Param::from(entry_type.as_str()));
            clauses.push(format!("type = ?{}", params.len()));
        }
        if let Some(from) = filter.from {
            params.push(Param::from(from.to_string()));
            clauses.push(format!("date >= ?{}", params.len()));
        }
        if let Some(to) = filter.to {
            params.push(Param::from(to.to_string()));
            clauses.push(format!("date <= ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT {ENTRY_COLS} FROM ledger_entry{where_sql} ORDER BY date ASC, sequence ASC, id ASC"
        );
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_entries", None))?;

        let items = decode_rows(rs, decode_entry)?;
        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn list_all_active_entries(&self) -> Result<Vec<LedgerEntry>, AppError> {
        let sql = format!(
            "SELECT {ENTRY_COLS} FROM ledger_entry WHERE voided_at IS NULL ORDER BY date ASC, sequence ASC, id ASC"
        );
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_all_active_entries", None))?;
        decode_rows(rs, decode_entry)
    }

    fn next_entry_sequence(&self, account_id: i64, date: Date) -> Result<i64, AppError> {
        let rs = self
            .conn
            .query_with(
                "SELECT MAX(sequence) FROM ledger_entry WHERE account_id = ?1 AND date = ?2",
                [Param::from(account_id), Param::from(date.to_string())],
            )
            .map_err(|e| map_db_err(self.conn, e, "next_entry_sequence", None))?;
        let max_seq = rs
            .rows
            .first()
            .map(|r| opt_i64(r, 0, "max_sequence"))
            .transpose()?
            .flatten()
            .unwrap_or(0);
        Ok(max_seq + 1)
    }

    fn exists_active_external_id(
        &self,
        account_id: i64,
        external_id: &str,
    ) -> Result<bool, AppError> {
        let rs = self
            .conn
            .query_with(
                "SELECT id FROM ledger_entry WHERE account_id = ?1 AND external_id = ?2 AND voided_at IS NULL LIMIT 1",
                [Param::from(account_id), Param::from(external_id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "exists_active_external_id", None))?;
        Ok(!rs.rows.is_empty())
    }

    fn get_valuation(&self, id: i64) -> Result<Option<Valuation>, AppError> {
        let sql = format!("SELECT {VALUATION_COLS} FROM valuation WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_valuation", None))?;
        decode_opt_row(rs, decode_valuation)
    }

    fn find_active_valuation(
        &self,
        account_id: i64,
        asset_id: i64,
        date: Date,
    ) -> Result<Option<Valuation>, AppError> {
        let sql = format!(
            "SELECT {VALUATION_COLS} FROM valuation WHERE account_id = ?1 AND asset_id = ?2 AND date = ?3 AND voided_at IS NULL"
        );
        let rs = self
            .conn
            .query_with(
                &sql,
                [
                    Param::from(account_id),
                    Param::from(asset_id),
                    Param::from(date.to_string()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "find_active_valuation", None))?;
        decode_opt_row(rs, decode_valuation)
    }

    fn list_valuations(&self, filter: &ValuationFilter) -> Result<Vec<Valuation>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if !filter.include_voided {
            clauses.push("voided_at IS NULL".to_string());
        }
        if let Some(account_id) = filter.account_id {
            params.push(Param::from(account_id));
            clauses.push(format!("account_id = ?{}", params.len()));
        }
        if let Some(asset_id) = filter.asset_id {
            params.push(Param::from(asset_id));
            clauses.push(format!("asset_id = ?{}", params.len()));
        }
        if let Some(from) = filter.from {
            params.push(Param::from(from.to_string()));
            clauses.push(format!("date >= ?{}", params.len()));
        }
        if let Some(to) = filter.to {
            params.push(Param::from(to.to_string()));
            clauses.push(format!("date <= ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql =
            format!("SELECT {VALUATION_COLS} FROM valuation{where_sql} ORDER BY date ASC, id ASC");
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_valuations", None))?;

        let items = decode_rows(rs, decode_valuation)?;
        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn list_all_active_valuations(&self) -> Result<Vec<Valuation>, AppError> {
        let sql = format!(
            "SELECT {VALUATION_COLS} FROM valuation WHERE voided_at IS NULL ORDER BY date ASC, id ASC"
        );
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_all_active_valuations", None))?;
        decode_rows(rs, decode_valuation)
    }

    fn list_positions(&self) -> Result<Vec<Position>, AppError> {
        let rs = self
            .conn
            .query("SELECT account_id, asset_id, quantity FROM position ORDER BY account_id ASC, asset_id ASC")
            .map_err(|e| map_db_err(self.conn, e, "list_positions", None))?;
        decode_rows(rs, decode_position)
    }

    fn list_holdings(&self) -> Result<Vec<Holding>, AppError> {
        let rs = self
            .conn
            .query(
                "SELECT asset_id, jurisdiction, quantity, total_cost, avg_price, currency, total_cost_brl, avg_price_brl \
                 FROM holding ORDER BY asset_id ASC, jurisdiction ASC",
            )
            .map_err(|e| map_db_err(self.conn, e, "list_holdings", None))?;
        decode_rows(rs, decode_holding)
    }

    fn list_lots(&self) -> Result<Vec<Lot>, AppError> {
        let rs = self
            .conn
            .query(
                "SELECT id, account_id, asset_id, origin_entry_id, date, initial_quantity, remaining_quantity, unit_cost, unit_cost_brl, currency, terms \
                 FROM lot ORDER BY id ASC",
            )
            .map_err(|e| map_db_err(self.conn, e, "list_lots", None))?;
        decode_rows(rs, decode_lot)
    }

    fn get_audit_entry(&self, id: i64) -> Result<Option<AuditEntry>, AppError> {
        let sql = format!("SELECT {AUDIT_COLS} FROM audit_log WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_audit_entry", None))?;
        decode_opt_row(rs, decode_audit)
    }

    fn list_audit_entries(&self, filter: &AuditFilter) -> Result<Vec<AuditEntry>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(actor) = filter.actor.as_deref() {
            params.push(Param::from(actor));
            clauses.push(format!("actor = ?{}", params.len()));
        }
        if let Some(capability) = filter.capability.as_deref() {
            params.push(Param::from(capability));
            clauses.push(format!("capability = ?{}", params.len()));
        }
        if let Some(from) = filter.from.as_deref() {
            params.push(Param::from(from));
            clauses.push(format!("at >= ?{}", params.len()));
        }
        if let Some(to) = filter.to.as_deref() {
            params.push(Param::from(to));
            clauses.push(format!("at <= ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!("SELECT {AUDIT_COLS} FROM audit_log{where_sql} ORDER BY id DESC");
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_audit_entries", None))?;

        let items = decode_rows(rs, decode_audit)?;
        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn get_idempotency_key(
        &self,
        key: &str,
        actor: &str,
        capability: &str,
    ) -> Result<Option<IdempotencyRecord>, AppError> {
        // FERROUSDB(FDB-14): Column `"key"` must be double-quoted.
        let rs = self
            .conn
            .query_with(
                "SELECT \"key\", actor, capability, result, created_at \
                 FROM idempotency_key \
                 WHERE \"key\" = ?1 AND actor = ?2 AND capability = ?3",
                [
                    Param::from(key),
                    Param::from(actor),
                    Param::from(capability),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "get_idempotency_key", None))?;

        rs.rows
            .first()
            .map(|row| {
                Ok(IdempotencyRecord {
                    key: req_str(row, 0, "key")?,
                    actor: req_str(row, 1, "actor")?,
                    capability: req_str(row, 2, "capability")?,
                    result: req_json(row, 3, "result")?,
                    created_at: req_str(row, 4, "created_at")?,
                })
            })
            .transpose()
    }

    fn get_api_token_by_hash(&self, token_hash: &str) -> Result<Option<ApiToken>, AppError> {
        let sql = format!("SELECT {API_TOKEN_COLS} FROM api_token WHERE token_hash = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(token_hash)])
            .map_err(|e| map_db_err(self.conn, e, "get_api_token_by_hash", None))?;
        decode_opt_row(rs, decode_api_token)
    }

    fn get_api_token_by_name(&self, name: &str) -> Result<Option<ApiToken>, AppError> {
        let sql = format!("SELECT {API_TOKEN_COLS} FROM api_token WHERE name = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(name)])
            .map_err(|e| map_db_err(self.conn, e, "get_api_token_by_name", None))?;
        decode_opt_row(rs, decode_api_token)
    }

    fn list_api_tokens(&self) -> Result<Vec<ApiToken>, AppError> {
        let sql = format!("SELECT {API_TOKEN_COLS} FROM api_token ORDER BY id ASC");
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_api_tokens", None))?;
        decode_rows(rs, decode_api_token)
    }

    fn get_setting(&self, key: &str) -> Result<Option<SettingRecord>, AppError> {
        // FERROUSDB(FDB-14): Column `"key"` must be double-quoted.
        let rs = self
            .conn
            .query_with(
                "SELECT \"key\", value, updated_at FROM setting WHERE \"key\" = ?1",
                [Param::from(key)],
            )
            .map_err(|e| map_db_err(self.conn, e, "get_setting", None))?;

        rs.rows
            .first()
            .map(|row| {
                Ok(SettingRecord {
                    key: req_str(row, 0, "key")?,
                    value: req_json(row, 1, "value")?,
                    updated_at: req_str(row, 2, "updated_at")?,
                })
            })
            .transpose()
    }

    fn database_file(&self) -> DatabaseFile {
        let file = self.conn.path();
        DatabaseFile {
            path: file
                .and_then(|path| std::path::absolute(path).ok())
                .and_then(|path| path.into_os_string().into_string().ok()),
            size_mb: file
                .and_then(|path| path.metadata().ok())
                .filter(|metadata| metadata.is_file())
                .map(|metadata| pfip_domain::storage::megabytes(metadata.len())),
        }
    }

    fn schema_metadata(&self) -> Result<Vec<SchemaObject>, AppError> {
        Ok(phase0_schema_metadata())
    }

    fn sql_query(&self, sql: &str, max_rows: usize) -> Result<SqlQueryResult, AppError> {
        if let Some(handle) = &self.sql_query {
            return handle.execute(sql, max_rows);
        }
        let mut restricted = self.conn.database().connect_with_limits(sql_query_limits());
        execute_sql_query_on_conn(&mut restricted, sql, max_rows)
    }

    fn list_restore_points(&self) -> Result<Vec<RestorePointInfo>, AppError> {
        let points = self
            .conn
            .list_restore_points()
            .map_err(|e| map_db_err(self.conn, e, "list_restore_points", None))?;
        Ok(points
            .into_iter()
            .map(|rp| RestorePointInfo {
                name: rp.name,
                created_at: format_epoch_ms_utc(rp.created_at_ms),
                size_bytes: Some(rp.bytes),
            })
            .collect())
    }

    // --- Phase 1: Allocation classes ---
    fn list_allocation_classes(
        &self,
        include_archived: bool,
    ) -> Result<Vec<AllocationClass>, AppError> {
        let rs = if include_archived {
            let sql = format!(
                "SELECT {ALLOCATION_CLASS_COLS} FROM allocation_class ORDER BY sort_order ASC, id ASC"
            );
            self.conn.query(&sql)
        } else {
            let sql = format!(
                "SELECT {ALLOCATION_CLASS_COLS} FROM allocation_class WHERE archived = ?1 ORDER BY sort_order ASC, id ASC"
            );
            self.conn.query_with(&sql, [Param::from(false)])
        }
        .map_err(|e| map_db_err(self.conn, e, "list_allocation_classes", None))?;
        decode_rows(rs, decode_allocation_class)
    }

    fn get_allocation_class(&self, id: i64) -> Result<Option<AllocationClass>, AppError> {
        let sql = format!("SELECT {ALLOCATION_CLASS_COLS} FROM allocation_class WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_allocation_class", None))?;
        decode_opt_row(rs, decode_allocation_class)
    }

    fn get_allocation_class_by_code(
        &self,
        code: &str,
    ) -> Result<Option<AllocationClass>, AppError> {
        let sql = format!("SELECT {ALLOCATION_CLASS_COLS} FROM allocation_class WHERE code = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(code)])
            .map_err(|e| map_db_err(self.conn, e, "get_allocation_class_by_code", None))?;
        decode_opt_row(rs, decode_allocation_class)
    }

    fn list_asset_kind_classes(&self) -> Result<Vec<AssetKindClass>, AppError> {
        let rs = self
            .conn
            .query("SELECT asset_kind, allocation_class_id FROM asset_kind_class ORDER BY asset_kind ASC")
            .map_err(|e| map_db_err(self.conn, e, "list_asset_kind_classes", None))?;
        decode_rows(rs, decode_asset_kind_class)
    }

    fn get_asset_allocation_class_map(&self) -> Result<BTreeMap<i64, i64>, AppError> {
        let rs = self
            .conn
            .query("SELECT id, allocation_class_id FROM asset WHERE allocation_class_id IS NOT NULL ORDER BY id ASC")
            .map_err(|e| map_db_err(self.conn, e, "get_asset_allocation_class_map", None))?;
        let mut map = BTreeMap::new();
        for row in &rs.rows {
            let asset_id = req_i64(row, 0, "id")?;
            let class_id = req_i64(row, 1, "allocation_class_id")?;
            map.insert(asset_id, class_id);
        }
        Ok(map)
    }

    // --- Phase 1: Prices ---
    fn get_price(&self, asset_id: i64, date: Date) -> Result<Option<Price>, AppError> {
        let sql = format!("SELECT {PRICE_COLS} FROM price WHERE asset_id = ?1 AND date = ?2");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(asset_id), Param::from(date.to_string())])
            .map_err(|e| map_db_err(self.conn, e, "get_price", None))?;
        decode_opt_row(rs, decode_price)
    }

    fn list_prices(&self, filter: &PriceFilter) -> Result<Vec<Price>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(asset_id) = filter.asset_id {
            params.push(Param::from(asset_id));
            clauses.push(format!("asset_id = ?{}", params.len()));
        }
        if let Some(from) = filter.from {
            params.push(Param::from(from.to_string()));
            clauses.push(format!("date >= ?{}", params.len()));
        }
        if let Some(to) = filter.to {
            params.push(Param::from(to.to_string()));
            clauses.push(format!("date <= ?{}", params.len()));
        }
        if let Some(source) = filter.source.as_deref() {
            params.push(Param::from(source));
            clauses.push(format!("source = ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql =
            format!("SELECT {PRICE_COLS} FROM price{where_sql} ORDER BY date ASC, asset_id ASC");
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_prices", None))?;

        let items = decode_rows(rs, decode_price)?;
        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn list_all_prices(&self) -> Result<Vec<Price>, AppError> {
        let sql = format!("SELECT {PRICE_COLS} FROM price ORDER BY asset_id ASC, date ASC");
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_all_prices", None))?;
        decode_rows(rs, decode_price)
    }

    fn get_latest_price(
        &self,
        asset_id: i64,
        on_or_before: Date,
    ) -> Result<Option<Price>, AppError> {
        let sql = format!(
            "SELECT {PRICE_COLS} FROM price WHERE asset_id = ?1 AND date <= ?2 ORDER BY date DESC LIMIT 1"
        );
        let rs = self
            .conn
            .query_with(
                &sql,
                [Param::from(asset_id), Param::from(on_or_before.to_string())],
            )
            .map_err(|e| map_db_err(self.conn, e, "get_latest_price", None))?;
        decode_opt_row(rs, decode_price)
    }

    // --- Phase 1: FX rates ---
    fn list_fx_rates(&self, filter: &FxFilter) -> Result<Vec<FxRate>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(currency) = filter.currency.as_ref() {
            params.push(Param::from(currency.as_str()));
            clauses.push(format!("currency = ?{}", params.len()));
        }
        if let Some(from) = filter.from {
            params.push(Param::from(from.to_string()));
            clauses.push(format!("date >= ?{}", params.len()));
        }
        if let Some(to) = filter.to {
            params.push(Param::from(to.to_string()));
            clauses.push(format!("date <= ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT {FX_RATE_COLS} FROM fx_rate{where_sql} ORDER BY date ASC, currency ASC"
        );
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_fx_rates", None))?;

        let items = decode_rows(rs, decode_fx_rate)?;
        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn list_all_fx_rates(&self) -> Result<Vec<FxRate>, AppError> {
        let sql = format!("SELECT {FX_RATE_COLS} FROM fx_rate ORDER BY currency ASC, date ASC");
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_all_fx_rates", None))?;
        decode_rows(rs, decode_fx_rate)
    }

    // --- Phase 1: Index values ---
    fn list_index_values(&self, filter: &IndexFilter) -> Result<Vec<IndexValue>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(code) = filter.index_code.as_deref() {
            params.push(Param::from(code.trim().to_ascii_uppercase()));
            clauses.push(format!("UPPER(index_code) = ?{}", params.len()));
        }
        if let Some(from) = filter.from {
            params.push(Param::from(from.to_string()));
            clauses.push(format!("date >= ?{}", params.len()));
        }
        if let Some(to) = filter.to {
            params.push(Param::from(to.to_string()));
            clauses.push(format!("date <= ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT {INDEX_VALUE_COLS} FROM index_value{where_sql} ORDER BY date ASC, index_code ASC"
        );
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_index_values", None))?;

        let items = decode_rows(rs, decode_index_value)?;
        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn list_all_index_values(&self) -> Result<Vec<IndexValue>, AppError> {
        let sql =
            format!("SELECT {INDEX_VALUE_COLS} FROM index_value ORDER BY index_code ASC, date ASC");
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_all_index_values", None))?;
        decode_rows(rs, decode_index_value)
    }

    // --- Phase 1: Holidays ---
    fn list_holidays(&self, calendar: Option<&str>) -> Result<Vec<Holiday>, AppError> {
        let rs = match calendar {
            Some(cal) => {
                let sql = format!(
                    "SELECT {HOLIDAY_COLS} FROM holiday WHERE calendar = ?1 ORDER BY date ASC, calendar ASC"
                );
                self.conn.query_with(&sql, [Param::from(cal)])
            }
            None => {
                let sql =
                    format!("SELECT {HOLIDAY_COLS} FROM holiday ORDER BY date ASC, calendar ASC");
                self.conn.query(&sql)
            }
        }
        .map_err(|e| map_db_err(self.conn, e, "list_holidays", None))?;
        decode_rows(rs, decode_holiday)
    }

    // --- Phase 1: Market usage ---
    fn get_market_usage(
        &self,
        source: &str,
        month: &str,
    ) -> Result<Option<MarketUsageRecord>, AppError> {
        let sql = format!(
            "SELECT {MARKET_USAGE_COLS} FROM market_usage WHERE source = ?1 AND month = ?2"
        );
        let rs = self
            .conn
            .query_with(&sql, [Param::from(source), Param::from(month)])
            .map_err(|e| map_db_err(self.conn, e, "get_market_usage", None))?;
        decode_opt_row(rs, decode_market_usage)
    }

    fn list_market_usage(&self, month: Option<&str>) -> Result<Vec<MarketUsageRecord>, AppError> {
        let rs = match month {
            Some(m) => {
                let sql = format!(
                    "SELECT {MARKET_USAGE_COLS} FROM market_usage WHERE month = ?1 ORDER BY source ASC, month ASC"
                );
                self.conn.query_with(&sql, [Param::from(m)])
            }
            None => {
                let sql = format!(
                    "SELECT {MARKET_USAGE_COLS} FROM market_usage ORDER BY source ASC, month ASC"
                );
                self.conn.query(&sql)
            }
        }
        .map_err(|e| map_db_err(self.conn, e, "list_market_usage", None))?;
        decode_rows(rs, decode_market_usage)
    }

    // --- Phase 1: Snapshots ---
    fn list_portfolio_snapshots(
        &self,
        filter: &SnapshotFilter,
    ) -> Result<Vec<PortfolioSnapshot>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(from) = filter.from {
            params.push(Param::from(from.to_string()));
            clauses.push(format!("date >= ?{}", params.len()));
        }
        if let Some(to) = filter.to {
            params.push(Param::from(to.to_string()));
            clauses.push(format!("date <= ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT {PORTFOLIO_SNAPSHOT_COLS} FROM portfolio_snapshot{where_sql} ORDER BY date ASC"
        );
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_portfolio_snapshots", None))?;
        decode_rows(rs, decode_portfolio_snapshot)
    }

    fn list_snapshot_positions(&self, date: Date) -> Result<Vec<SnapshotPosition>, AppError> {
        let sql = format!(
            "SELECT {SNAPSHOT_POSITION_COLS} FROM snapshot_position WHERE date = ?1 ORDER BY account_id ASC, asset_id ASC"
        );
        let rs = self
            .conn
            .query_with(&sql, [Param::from(date.to_string())])
            .map_err(|e| map_db_err(self.conn, e, "list_snapshot_positions", None))?;
        decode_rows(rs, decode_snapshot_position)
    }

    // --- Phase 4: Performance and income ---
    fn list_snapshot_positions_range(
        &self,
        from: Date,
        to: Date,
    ) -> Result<Vec<SnapshotPosition>, AppError> {
        let sql = format!(
            "SELECT {SNAPSHOT_POSITION_COLS} FROM snapshot_position WHERE date >= ?1 AND date <= ?2 ORDER BY date ASC, account_id ASC, asset_id ASC"
        );
        let rs = self
            .conn
            .query_with(
                &sql,
                [Param::from(from.to_string()), Param::from(to.to_string())],
            )
            .map_err(|e| map_db_err(self.conn, e, "list_snapshot_positions_range", None))?;
        decode_rows(rs, decode_snapshot_position)
    }

    fn list_income_entries(
        &self,
        from: Option<Date>,
        to: Option<Date>,
    ) -> Result<Vec<LedgerEntry>, AppError> {
        let mut params: Vec<Param> = Vec::new();
        let mut clauses = vec![
            "voided_at IS NULL".to_string(),
            "type IN ('dividend', 'jcp', 'fund_distribution', 'interest', 'lending_fee')"
                .to_string(),
        ];
        if let Some(from) = from {
            params.push(Param::from(from.to_string()));
            clauses.push(format!("date >= ?{}", params.len()));
        }
        if let Some(to) = to {
            params.push(Param::from(to.to_string()));
            clauses.push(format!("date <= ?{}", params.len()));
        }
        let sql = format!(
            "SELECT {ENTRY_COLS} FROM ledger_entry WHERE {} ORDER BY date ASC, sequence ASC, id ASC",
            clauses.join(" AND ")
        );
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_income_entries", None))?;
        decode_rows(rs, decode_entry)
    }

    // --- Phase 1: Routines ---
    fn list_routines(&self) -> Result<Vec<RoutineRecord>, AppError> {
        let sql = format!("SELECT {ROUTINE_COLS} FROM routine ORDER BY name ASC");
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_routines", None))?;
        decode_rows(rs, decode_routine)
    }

    fn list_routine_runs(
        &self,
        routine: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RoutineRunRecord>, AppError> {
        let rs = match routine {
            Some(name) => {
                let sql = format!(
                    "SELECT {ROUTINE_RUN_COLS} FROM routine_run WHERE routine = ?1 ORDER BY id DESC"
                );
                self.conn.query_with(&sql, [Param::from(name)])
            }
            None => {
                let sql = format!("SELECT {ROUTINE_RUN_COLS} FROM routine_run ORDER BY id DESC");
                self.conn.query(&sql)
            }
        }
        .map_err(|e| map_db_err(self.conn, e, "list_routine_runs", None))?;
        let mut items = decode_rows(rs, decode_routine_run)?;
        if limit > 0 {
            items.truncate(limit);
        }
        Ok(items)
    }

    // --- Phase 1: Dashboard sessions ---
    fn get_dashboard_session_by_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<DashboardSessionRecord>, AppError> {
        let sql =
            format!("SELECT {DASHBOARD_SESSION_COLS} FROM dashboard_session WHERE token_hash = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(token_hash)])
            .map_err(|e| map_db_err(self.conn, e, "get_dashboard_session_by_hash", None))?;
        decode_opt_row(rs, decode_dashboard_session)
    }

    fn list_active_dashboard_sessions(
        &self,
        now_iso: &str,
    ) -> Result<Vec<DashboardSessionRecord>, AppError> {
        let sql = format!(
            "SELECT {DASHBOARD_SESSION_COLS} FROM dashboard_session WHERE revoked_at IS NULL AND expires_at > ?1 ORDER BY id ASC"
        );
        let rs = self
            .conn
            .query_with(&sql, [Param::from(now_iso)])
            .map_err(|e| map_db_err(self.conn, e, "list_active_dashboard_sessions", None))?;
        decode_rows(rs, decode_dashboard_session)
    }

    // --- Phase 2: Documents, import batches, and full-text search ---
    fn get_document(&self, id: i64) -> Result<Option<DocumentRecord>, AppError> {
        let sql = format!("SELECT {DOCUMENT_COLS} FROM document WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_document", None))?;
        decode_opt_row(rs, decode_document)
    }

    fn get_document_by_sha256(&self, sha256: &str) -> Result<Option<DocumentRecord>, AppError> {
        let sql = format!("SELECT {DOCUMENT_COLS} FROM document WHERE sha256 = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(sha256)])
            .map_err(|e| map_db_err(self.conn, e, "get_document_by_sha256", None))?;
        decode_opt_row(rs, decode_document)
    }

    fn get_document_with_content(&self, id: i64) -> Result<Option<DocumentWithContent>, AppError> {
        let sql = format!("SELECT {DOCUMENT_COLS}, content FROM document WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_document_with_content", None))?;
        decode_opt_row(rs, decode_document_with_content)
    }

    fn list_documents(&self, filter: &DocumentFilter) -> Result<Vec<DocumentRecord>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(account_id) = filter.account_id {
            params.push(Param::from(account_id));
            clauses.push(format!("account_id = ?{}", params.len()));
        }
        if let Some(kind) = filter.kind {
            params.push(Param::from(kind.as_str()));
            clauses.push(format!("kind = ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!("SELECT {DOCUMENT_COLS} FROM document{where_sql} ORDER BY id DESC");
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_documents", None))?;

        let items: Vec<DocumentRecord> = decode_rows(rs, decode_document)?
            .into_iter()
            .filter(|d| {
                filter.from.is_none_or(|from| {
                    d.period_end
                        .or(d.period_start)
                        .map_or(d.registered_at.as_str() >= from.to_string().as_str(), |p| {
                            p >= from
                        })
                })
            })
            .filter(|d| {
                filter.to.is_none_or(|to| {
                    d.period_start.or(d.period_end).map_or(
                        d.registered_at.as_str() <= format!("{to}T23:59:59Z").as_str(),
                        |p| p <= to,
                    )
                })
            })
            .collect();

        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn get_import_batch(&self, id: i64) -> Result<Option<ImportBatchRecord>, AppError> {
        let sql = format!("SELECT {IMPORT_BATCH_COLS} FROM import_batch WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_import_batch", None))?;
        decode_opt_row(rs, decode_import_batch)
    }

    fn list_import_batches(
        &self,
        filter: &ImportBatchFilter,
    ) -> Result<Vec<ImportBatchRecord>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(status) = filter.status {
            params.push(Param::from(status.as_str()));
            clauses.push(format!("status = ?{}", params.len()));
        }
        if let Some(document_id) = filter.document_id {
            params.push(Param::from(document_id));
            clauses.push(format!("document_id = ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql =
            format!("SELECT {IMPORT_BATCH_COLS} FROM import_batch{where_sql} ORDER BY id DESC");
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_import_batches", None))?;

        let mut items = decode_rows(rs, decode_import_batch)?;

        if let Some(aid) = filter.account_id {
            let mut filtered = Vec::with_capacity(items.len());
            for batch in items {
                let doc_matches = self
                    .get_document(batch.document_id)?
                    .is_some_and(|d| d.account_id == Some(aid));
                let entry_matches = if doc_matches {
                    true
                } else {
                    self.list_import_entries(batch.id)?
                        .iter()
                        .any(|e| e.payload.get("account_id").and_then(Value::as_i64) == Some(aid))
                };
                if entry_matches {
                    filtered.push(batch);
                }
            }
            items = filtered;
        }

        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn list_import_entries(&self, batch_id: i64) -> Result<Vec<ImportEntryRecord>, AppError> {
        let sql = format!(
            "SELECT {IMPORT_ENTRY_COLS} FROM import_entry WHERE batch_id = ?1 ORDER BY line_no ASC, id ASC"
        );
        let rs = self
            .conn
            .query_with(&sql, [Param::from(batch_id)])
            .map_err(|e| map_db_err(self.conn, e, "list_import_entries", None))?;
        decode_rows(rs, decode_import_entry)
    }

    fn list_import_declared_positions(
        &self,
        batch_id: i64,
    ) -> Result<Vec<ImportDeclaredPositionRecord>, AppError> {
        let sql = format!(
            "SELECT {IMPORT_DECLARED_POSITION_COLS} FROM import_declared_position WHERE batch_id = ?1 ORDER BY account_id ASC, date ASC, asset_ref ASC, id ASC"
        );
        let rs = self
            .conn
            .query_with(&sql, [Param::from(batch_id)])
            .map_err(|e| map_db_err(self.conn, e, "list_import_declared_positions", None))?;
        decode_rows(rs, decode_import_declared_position)
    }

    fn search_text(&self, query: &SearchQuery) -> Result<Vec<SearchHit>, AppError> {
        let norm_query = normalize_pt_text(&query.query);
        if norm_query.is_empty() {
            return Ok(Vec::new());
        }
        let terms: Vec<String> = norm_query
            .split_whitespace()
            .map(ToString::to_string)
            .collect();
        let allow_type =
            |t: &str| query.entity_types.is_empty() || query.entity_types.iter().any(|et| et == t);

        // FERROUSDB(FDB-11): FerrousDB 0.1.0 FULLTEXT / FTS_MATCH is accent-sensitive for
        // Portuguese diacritics ("acao" does not match "ação"; "relatorio" does not match
        // "relatório"). We fetch candidate text columns and score in Rust using
        // `pfip_app::normalize_pt_text` and `pfip_app::build_search_snippet` so Portuguese
        // searches are accent-insensitive and ranked deterministically.
        let mut hits: Vec<SearchHit> = Vec::new();

        if allow_type("document") {
            let rs = self
                .conn
                .query("SELECT id, filename, text FROM document ORDER BY id ASC")
                .map_err(|e| map_db_err(self.conn, e, "search_text_document", None))?;
            for row in &rs.rows {
                let id = req_i64(row, 0, "id")?;
                let filename = req_str(row, 1, "filename")?;
                let text = opt_str(row, 2, "text")?;
                let norm_name = normalize_pt_text(&filename);
                let norm_text = text.as_deref().map(normalize_pt_text).unwrap_or_default();
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    let in_name = norm_name.contains(term.as_str());
                    let in_text = norm_text.contains(term.as_str());
                    if !in_name && !in_text {
                        matched_all = false;
                        break;
                    }
                    if in_name {
                        score += 20;
                    }
                    if in_text {
                        score += 10;
                    }
                }
                if matched_all && score > 0 {
                    if norm_name.contains(&norm_query) {
                        score += 15;
                    }
                    let source = text.as_deref().unwrap_or(&filename);
                    hits.push(SearchHit {
                        entity_type: "document".to_string(),
                        entity_id: id,
                        title: filename.clone(),
                        snippet: build_search_snippet(source, &terms, 160),
                        score_rank: score,
                    });
                }
            }
        }

        if allow_type("ledger_entry") {
            let rs = self
                .conn
                .query(
                    "SELECT id, type, date, notes FROM ledger_entry \
                     WHERE voided_at IS NULL AND notes IS NOT NULL \
                     ORDER BY id ASC",
                )
                .map_err(|e| map_db_err(self.conn, e, "search_text_ledger_entry", None))?;
            for row in &rs.rows {
                let id = req_i64(row, 0, "id")?;
                let entry_type = req_str(row, 1, "type")?;
                let date_str = req_str(row, 2, "date")?;
                let Some(notes) = opt_str(row, 3, "notes")? else {
                    continue;
                };
                let norm_notes = normalize_pt_text(&notes);
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    if !norm_notes.contains(term.as_str()) {
                        matched_all = false;
                        break;
                    }
                    score += 10;
                }
                if matched_all && score > 0 {
                    if norm_notes.contains(&norm_query) {
                        score += 10;
                    }
                    hits.push(SearchHit {
                        entity_type: "ledger_entry".to_string(),
                        entity_id: id,
                        title: format!("{entry_type} em {date_str}"),
                        snippet: build_search_snippet(&notes, &terms, 160),
                        score_rank: score,
                    });
                }
            }
        }

        if allow_type("asset") {
            let rs = self
                .conn
                .query("SELECT id, symbol, name FROM asset ORDER BY id ASC")
                .map_err(|e| map_db_err(self.conn, e, "search_text_asset", None))?;
            for row in &rs.rows {
                let id = req_i64(row, 0, "id")?;
                let symbol = opt_str(row, 1, "symbol")?;
                let name = req_str(row, 2, "name")?;
                let norm_sym = symbol.as_deref().map(normalize_pt_text).unwrap_or_default();
                let norm_name = normalize_pt_text(&name);
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    let in_sym = norm_sym.contains(term.as_str());
                    let in_name = norm_name.contains(term.as_str());
                    if !in_sym && !in_name {
                        matched_all = false;
                        break;
                    }
                    if in_sym {
                        score += 30;
                    }
                    if in_name {
                        score += 15;
                    }
                }
                if matched_all && score > 0 {
                    if norm_sym == norm_query {
                        score += 25;
                    }
                    let title = match symbol.as_deref() {
                        Some(sym) => format!("{sym} — {name}"),
                        None => name,
                    };
                    hits.push(SearchHit {
                        entity_type: "asset".to_string(),
                        entity_id: id,
                        title: title.clone(),
                        snippet: title,
                        score_rank: score,
                    });
                }
            }
        }

        if allow_type("report") {
            let rs = self
                .conn
                .query("SELECT id, title, body FROM report ORDER BY id ASC")
                .map_err(|e| map_db_err(self.conn, e, "search_text_report", None))?;
            for row in &rs.rows {
                let id = req_i64(row, 0, "id")?;
                let title = req_str(row, 1, "title")?;
                let body = req_str(row, 2, "body")?;
                let norm_title = normalize_pt_text(&title);
                let norm_body = normalize_pt_text(&body);
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    let in_title = norm_title.contains(term.as_str());
                    let in_body = norm_body.contains(term.as_str());
                    if !in_title && !in_body {
                        matched_all = false;
                        break;
                    }
                    if in_title {
                        score += 20;
                    }
                    if in_body {
                        score += 10;
                    }
                }
                if matched_all && score > 0 {
                    if norm_title.contains(&norm_query) {
                        score += 15;
                    }
                    hits.push(SearchHit {
                        entity_type: "report".to_string(),
                        entity_id: id,
                        title,
                        snippet: build_search_snippet(&body, &terms, 160),
                        score_rank: score,
                    });
                }
            }
        }

        if allow_type("decision") {
            let rs = self
                .conn
                .query("SELECT id, title, body FROM decision ORDER BY id ASC")
                .map_err(|e| map_db_err(self.conn, e, "search_text_decision", None))?;
            for row in &rs.rows {
                let id = req_i64(row, 0, "id")?;
                let title = req_str(row, 1, "title")?;
                let body = req_str(row, 2, "body")?;
                let norm_title = normalize_pt_text(&title);
                let norm_body = normalize_pt_text(&body);
                let mut score: i64 = 0;
                let mut matched_all = true;
                for term in &terms {
                    let in_title = norm_title.contains(term.as_str());
                    let in_body = norm_body.contains(term.as_str());
                    if !in_title && !in_body {
                        matched_all = false;
                        break;
                    }
                    if in_title {
                        score += 20;
                    }
                    if in_body {
                        score += 10;
                    }
                }
                if matched_all && score > 0 {
                    if norm_title.contains(&norm_query) {
                        score += 15;
                    }
                    hits.push(SearchHit {
                        entity_type: "decision".to_string(),
                        entity_id: id,
                        title,
                        snippet: build_search_snippet(&body, &terms, 160),
                        score_rank: score,
                    });
                }
            }
        }

        hits.sort_by(|a, b| {
            b.score_rank
                .cmp(&a.score_rank)
                .then(a.entity_type.cmp(&b.entity_type))
                .then(a.entity_id.cmp(&b.entity_id))
        });
        if query.limit > 0 && hits.len() > query.limit {
            hits.truncate(query.limit);
        }
        Ok(hits)
    }

    // --- Phase 3: Allocation Policy, Cashflow, Reports, and Decisions ---
    fn get_active_policy(&self) -> Result<Option<AllocationPolicyRecord>, AppError> {
        let sql = format!(
            "SELECT {ALLOCATION_POLICY_COLS} FROM allocation_policy \
             WHERE status = ?1 ORDER BY version DESC, id DESC LIMIT 1"
        );
        let rs = self
            .conn
            .query_with(&sql, [Param::from(AllocationPolicyStatus::Active.as_str())])
            .map_err(|e| map_db_err(self.conn, e, "get_active_policy", None))?;
        let Some(mut policy) = decode_opt_row(rs, decode_allocation_policy_header)? else {
            return Ok(None);
        };
        policy.targets = self.load_policy_targets(policy.id)?;
        Ok(Some(policy))
    }

    fn get_policy_as_of(&self, as_of: Date) -> Result<Option<AllocationPolicyRecord>, AppError> {
        let sql = format!(
            "SELECT {ALLOCATION_POLICY_COLS} FROM allocation_policy \
             WHERE effective_from <= ?1 \
             ORDER BY effective_from DESC, version DESC, id DESC \
             LIMIT 1"
        );
        let rs = self
            .conn
            .query_with(&sql, [Param::from(as_of.to_string())])
            .map_err(|e| map_db_err(self.conn, e, "get_policy_as_of", None))?;
        let Some(mut policy) = decode_opt_row(rs, decode_allocation_policy_header)? else {
            return Ok(None);
        };
        policy.targets = self.load_policy_targets(policy.id)?;
        Ok(Some(policy))
    }

    fn get_policy_by_id(&self, id: i64) -> Result<Option<AllocationPolicyRecord>, AppError> {
        let sql = format!("SELECT {ALLOCATION_POLICY_COLS} FROM allocation_policy WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_policy_by_id", None))?;
        let Some(mut policy) = decode_opt_row(rs, decode_allocation_policy_header)? else {
            return Ok(None);
        };
        policy.targets = self.load_policy_targets(policy.id)?;
        Ok(Some(policy))
    }

    fn list_policies(&self) -> Result<Vec<AllocationPolicyRecord>, AppError> {
        let sql = format!(
            "SELECT {ALLOCATION_POLICY_COLS} FROM allocation_policy ORDER BY version DESC, id DESC"
        );
        let rs = self
            .conn
            .query(&sql)
            .map_err(|e| map_db_err(self.conn, e, "list_policies", None))?;
        let mut policies = decode_rows(rs, decode_allocation_policy_header)?;
        for policy in &mut policies {
            policy.targets = self.load_policy_targets(policy.id)?;
        }
        Ok(policies)
    }

    fn get_cashflow_month(&self, month: &str) -> Result<Option<CashflowMonthRecord>, AppError> {
        let sql = format!("SELECT {CASHFLOW_MONTH_COLS} FROM cashflow_month WHERE month = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(month)])
            .map_err(|e| map_db_err(self.conn, e, "get_cashflow_month", None))?;
        decode_opt_row(rs, decode_cashflow_month)
    }

    fn list_cashflow_months(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<CashflowMonthRecord>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(f) = from {
            params.push(Param::from(f));
            clauses.push(format!("month >= ?{}", params.len()));
        }
        if let Some(t) = to {
            params.push(Param::from(t));
            clauses.push(format!("month <= ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT {CASHFLOW_MONTH_COLS} FROM cashflow_month{where_sql} ORDER BY month DESC"
        );
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_cashflow_months", None))?;
        decode_rows(rs, decode_cashflow_month)
    }

    fn get_report(&self, id: i64) -> Result<Option<ReportRecord>, AppError> {
        let sql = format!("SELECT {REPORT_COLS} FROM report WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_report", None))?;
        decode_opt_row(rs, decode_report)
    }

    fn list_reports(&self, filter: &ReportFilter) -> Result<Vec<ReportRecord>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(kind) = filter.kind {
            params.push(Param::from(kind.as_str()));
            clauses.push(format!("kind = ?{}", params.len()));
        }
        if let Some(period) = filter.period.as_deref() {
            params.push(Param::from(period));
            clauses.push(format!("period = ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT {REPORT_COLS} FROM report{where_sql} ORDER BY created_at DESC, id DESC"
        );
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_reports", None))?;

        let items = decode_rows(rs, decode_report)?;
        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn list_alerts(&self, filter: &AlertFilter) -> Result<Vec<AlertRecord>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();
        if !filter.statuses.is_empty() {
            let mut slots = Vec::new();
            for status in &filter.statuses {
                params.push(Param::from(status.as_str()));
                slots.push(format!("?{}", params.len()));
            }
            clauses.push(format!("status IN ({})", slots.join(", ")));
        }
        if let Some(severity) = filter.severity {
            params.push(Param::from(severity.as_str()));
            clauses.push(format!("severity = ?{}", params.len()));
        }
        if let Some(kind) = filter.kind {
            params.push(Param::from(kind.as_str()));
            clauses.push(format!("kind = ?{}", params.len()));
        }
        if let Some(key) = filter.group_key.as_deref() {
            params.push(Param::from(key));
            clauses.push(format!("group_key = ?{}", params.len()));
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql =
            format!("SELECT {ALERT_COLS} FROM alert{where_sql} ORDER BY updated_at DESC, id DESC");
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_alerts", None))?;
        let items = decode_rows(rs, decode_alert)?;
        Ok(slice_page(items, filter.limit, filter.offset))
    }

    fn get_alert(&self, id: i64) -> Result<Option<AlertRecord>, AppError> {
        let sql = format!("SELECT {ALERT_COLS} FROM alert WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_alert", None))?;
        decode_opt_row(rs, decode_alert)
    }

    fn list_notifications(
        &self,
        status: Option<NotificationStatus>,
    ) -> Result<Vec<NotificationRecord>, AppError> {
        let rs = match status {
            Some(status) => self.conn.query_with(
                &format!(
                    "SELECT {NOTIFICATION_COLS} FROM notification WHERE status = ?1 ORDER BY id ASC"
                ),
                [Param::from(status.as_str())],
            ),
            None => self.conn.query(&format!(
                "SELECT {NOTIFICATION_COLS} FROM notification ORDER BY id ASC"
            )),
        }
        .map_err(|e| map_db_err(self.conn, e, "list_notifications", None))?;
        decode_rows(rs, decode_notification)
    }

    fn get_decision(&self, id: i64) -> Result<Option<DecisionRecord>, AppError> {
        let sql = format!("SELECT {DECISION_COLS} FROM decision WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_decision", None))?;
        decode_opt_row(rs, decode_decision)
    }

    fn list_decisions(&self, filter: &DecisionFilter) -> Result<Vec<DecisionRecord>, AppError> {
        let mut clauses = Vec::new();
        let mut params: Vec<Param> = Vec::new();

        if let Some(from) = filter.from {
            params.push(Param::from(from.to_string()));
            clauses.push(format!("date >= ?{}", params.len()));
        }
        if let Some(to) = filter.to {
            params.push(Param::from(to.to_string()));
            clauses.push(format!("date <= ?{}", params.len()));
        }
        if let Some(report_id) = filter.report_id {
            params.push(Param::from(report_id));
            clauses.push(format!("report_id = ?{}", params.len()));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql =
            format!("SELECT {DECISION_COLS} FROM decision{where_sql} ORDER BY date DESC, id DESC");
        let rs = if params.is_empty() {
            self.conn.query(&sql)
        } else {
            self.conn.query_with(&sql, params)
        }
        .map_err(|e| map_db_err(self.conn, e, "list_decisions", None))?;

        let items = decode_rows(rs, decode_decision)?;
        Ok(slice_page(items, filter.limit, filter.offset))
    }

    // --- Phase 6: Goals, stress scenarios, scenarios and asset risk overrides ---
    fn list_goals(&self, status: Option<GoalStatus>) -> Result<Vec<Goal>, AppError> {
        let rs = match status {
            Some(status) => self.conn.query_with(
                &format!(
                    "SELECT {GOAL_COLS} FROM goal WHERE status = ?1 ORDER BY priority ASC, id ASC"
                ),
                [Param::from(status.as_str())],
            ),
            None => self.conn.query(&format!(
                "SELECT {GOAL_COLS} FROM goal ORDER BY priority ASC, id ASC"
            )),
        }
        .map_err(|e| map_db_err(self.conn, e, "list_goals", None))?;
        decode_rows(rs, decode_goal)
    }

    fn get_goal(&self, id: i64) -> Result<Option<Goal>, AppError> {
        let rs = self
            .conn
            .query_with(
                &format!("SELECT {GOAL_COLS} FROM goal WHERE id = ?1"),
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "get_goal", None))?;
        decode_opt_row(rs, decode_goal)
    }

    fn list_tax_payments(&self, include_voided: bool) -> Result<Vec<TaxPaymentRecord>, AppError> {
        let filter = if include_voided {
            ""
        } else {
            " WHERE voided_at IS NULL"
        };
        let rs = self
            .conn
            .query(&format!(
                "SELECT {TAX_PAYMENT_COLS} FROM tax_payment{filter} \
                 ORDER BY period ASC, paid_on ASC, id ASC"
            ))
            .map_err(|e| map_db_err(self.conn, e, "list_tax_payments", None))?;
        decode_rows(rs, decode_tax_payment)
    }

    fn get_tax_payment(&self, id: i64) -> Result<Option<TaxPaymentRecord>, AppError> {
        let rs = self
            .conn
            .query_with(
                &format!("SELECT {TAX_PAYMENT_COLS} FROM tax_payment WHERE id = ?1"),
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "get_tax_payment", None))?;
        decode_opt_row(rs, decode_tax_payment)
    }

    fn list_tax_carryforwards(
        &self,
        include_voided: bool,
    ) -> Result<Vec<TaxCarryforwardRecord>, AppError> {
        let filter = if include_voided {
            ""
        } else {
            " WHERE voided_at IS NULL"
        };
        let rs = self
            .conn
            .query(&format!(
                "SELECT {TAX_CARRYFORWARD_COLS} FROM tax_carryforward{filter} ORDER BY id ASC"
            ))
            .map_err(|e| map_db_err(self.conn, e, "list_tax_carryforwards", None))?;
        decode_rows(rs, decode_tax_carryforward)
    }

    fn get_tax_carryforward(&self, id: i64) -> Result<Option<TaxCarryforwardRecord>, AppError> {
        let rs = self
            .conn
            .query_with(
                &format!("SELECT {TAX_CARRYFORWARD_COLS} FROM tax_carryforward WHERE id = ?1"),
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "get_tax_carryforward", None))?;
        decode_opt_row(rs, decode_tax_carryforward)
    }

    fn list_tax_assessments(&self) -> Result<Vec<AssessmentRow>, AppError> {
        let rs = self
            .conn
            .query(&format!(
                "SELECT {TAX_ASSESSMENT_COLS} FROM tax_assessment \
                 ORDER BY period ASC, category ASC, jurisdiction ASC"
            ))
            .map_err(|e| map_db_err(self.conn, e, "list_tax_assessments", None))?;
        decode_rows(rs, decode_tax_assessment)
    }

    fn latest_wallet_readings(
        &self,
        account_id: Option<i64>,
    ) -> Result<Vec<WalletReading>, AppError> {
        FerrousReadTx::latest_wallet_readings(self, account_id)
    }

    fn list_stress_scenarios(
        &self,
        include_inactive: bool,
    ) -> Result<Vec<StressScenarioRecord>, AppError> {
        let filter = if include_inactive {
            ""
        } else {
            " WHERE active = true"
        };
        let rs = self
            .conn
            .query(&format!(
                "SELECT {STRESS_SCENARIO_COLS} FROM stress_scenario{filter} ORDER BY id ASC"
            ))
            .map_err(|e| map_db_err(self.conn, e, "list_stress_scenarios", None))?;
        decode_rows(rs, decode_stress_scenario)
    }

    fn get_stress_scenario(&self, id: i64) -> Result<Option<StressScenarioRecord>, AppError> {
        let rs = self
            .conn
            .query_with(
                &format!("SELECT {STRESS_SCENARIO_COLS} FROM stress_scenario WHERE id = ?1"),
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "get_stress_scenario", None))?;
        decode_opt_row(rs, decode_stress_scenario)
    }

    fn list_scenarios(&self, include_discarded: bool) -> Result<Vec<ScenarioRecord>, AppError> {
        let filter = if include_discarded {
            ""
        } else {
            " WHERE discarded_at IS NULL"
        };
        let rs = self
            .conn
            .query(&format!(
                "SELECT {SCENARIO_COLS} FROM scenario{filter} ORDER BY id ASC"
            ))
            .map_err(|e| map_db_err(self.conn, e, "list_scenarios", None))?;
        decode_rows(rs, decode_scenario)
    }

    fn get_scenario(&self, id: i64) -> Result<Option<ScenarioRecord>, AppError> {
        let rs = self
            .conn
            .query_with(
                &format!("SELECT {SCENARIO_COLS} FROM scenario WHERE id = ?1"),
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "get_scenario", None))?;
        decode_opt_row(rs, decode_scenario)
    }

    fn get_asset_risk_map(&self) -> Result<BTreeMap<i64, Value>, AppError> {
        let rs = self
            .conn
            .query("SELECT id, risk FROM asset WHERE risk <> '{}' ORDER BY id ASC")
            .map_err(|e| map_db_err(self.conn, e, "get_asset_risk_map", None))?;
        let mut map = BTreeMap::new();
        for row in &rs.rows {
            map.insert(req_i64(row, 0, "id")?, req_json(row, 1, "risk")?);
        }
        Ok(map)
    }
}

// ============================================================================
// StoreRead delegation for FerrousWriteTx
// ============================================================================

impl StoreRead for FerrousWriteTx<'_> {
    fn get_institution(&self, id: i64) -> Result<Option<Institution>, AppError> {
        self.read_view().get_institution(id)
    }

    fn get_institution_by_name(&self, name: &str) -> Result<Option<Institution>, AppError> {
        self.read_view().get_institution_by_name(name)
    }

    fn list_institutions(&self, filter: &InstitutionFilter) -> Result<Vec<Institution>, AppError> {
        self.read_view().list_institutions(filter)
    }

    fn list_all_institutions(&self) -> Result<Vec<Institution>, AppError> {
        self.read_view().list_all_institutions()
    }

    fn get_account(&self, id: i64) -> Result<Option<Account>, AppError> {
        self.read_view().get_account(id)
    }

    fn get_account_by_name(&self, name: &str) -> Result<Option<Account>, AppError> {
        self.read_view().get_account_by_name(name)
    }

    fn list_accounts(&self, filter: &AccountFilter) -> Result<Vec<Account>, AppError> {
        self.read_view().list_accounts(filter)
    }

    fn list_all_accounts(&self) -> Result<Vec<Account>, AppError> {
        self.read_view().list_all_accounts()
    }

    fn account_last_updated_at(&self, account_id: i64) -> Result<Option<String>, AppError> {
        self.read_view().account_last_updated_at(account_id)
    }

    fn get_asset(&self, id: i64) -> Result<Option<Asset>, AppError> {
        self.read_view().get_asset(id)
    }

    fn get_asset_by_kind_symbol(
        &self,
        kind: AssetKind,
        symbol: &str,
    ) -> Result<Option<Asset>, AppError> {
        self.read_view().get_asset_by_kind_symbol(kind, symbol)
    }

    fn list_assets(&self, filter: &AssetFilter) -> Result<Vec<Asset>, AppError> {
        self.read_view().list_assets(filter)
    }

    fn list_all_assets(&self) -> Result<Vec<Asset>, AppError> {
        self.read_view().list_all_assets()
    }

    fn get_entry(&self, id: i64) -> Result<Option<LedgerEntry>, AppError> {
        self.read_view().get_entry(id)
    }

    fn list_entries(&self, filter: &EntryFilter) -> Result<Vec<LedgerEntry>, AppError> {
        self.read_view().list_entries(filter)
    }

    fn list_all_active_entries(&self) -> Result<Vec<LedgerEntry>, AppError> {
        self.read_view().list_all_active_entries()
    }

    fn next_entry_sequence(&self, account_id: i64, date: Date) -> Result<i64, AppError> {
        self.read_view().next_entry_sequence(account_id, date)
    }

    fn exists_active_external_id(
        &self,
        account_id: i64,
        external_id: &str,
    ) -> Result<bool, AppError> {
        self.read_view()
            .exists_active_external_id(account_id, external_id)
    }

    fn get_valuation(&self, id: i64) -> Result<Option<Valuation>, AppError> {
        self.read_view().get_valuation(id)
    }

    fn find_active_valuation(
        &self,
        account_id: i64,
        asset_id: i64,
        date: Date,
    ) -> Result<Option<Valuation>, AppError> {
        self.read_view()
            .find_active_valuation(account_id, asset_id, date)
    }

    fn list_valuations(&self, filter: &ValuationFilter) -> Result<Vec<Valuation>, AppError> {
        self.read_view().list_valuations(filter)
    }

    fn list_all_active_valuations(&self) -> Result<Vec<Valuation>, AppError> {
        self.read_view().list_all_active_valuations()
    }

    fn list_positions(&self) -> Result<Vec<Position>, AppError> {
        self.read_view().list_positions()
    }

    fn list_holdings(&self) -> Result<Vec<Holding>, AppError> {
        self.read_view().list_holdings()
    }

    fn list_lots(&self) -> Result<Vec<Lot>, AppError> {
        self.read_view().list_lots()
    }

    fn get_audit_entry(&self, id: i64) -> Result<Option<AuditEntry>, AppError> {
        self.read_view().get_audit_entry(id)
    }

    fn list_audit_entries(&self, filter: &AuditFilter) -> Result<Vec<AuditEntry>, AppError> {
        self.read_view().list_audit_entries(filter)
    }

    fn get_idempotency_key(
        &self,
        key: &str,
        actor: &str,
        capability: &str,
    ) -> Result<Option<IdempotencyRecord>, AppError> {
        self.read_view().get_idempotency_key(key, actor, capability)
    }

    fn get_api_token_by_hash(&self, token_hash: &str) -> Result<Option<ApiToken>, AppError> {
        self.read_view().get_api_token_by_hash(token_hash)
    }

    fn get_api_token_by_name(&self, name: &str) -> Result<Option<ApiToken>, AppError> {
        self.read_view().get_api_token_by_name(name)
    }

    fn list_api_tokens(&self) -> Result<Vec<ApiToken>, AppError> {
        self.read_view().list_api_tokens()
    }

    fn get_setting(&self, key: &str) -> Result<Option<SettingRecord>, AppError> {
        self.read_view().get_setting(key)
    }

    fn database_file(&self) -> DatabaseFile {
        self.read_view().database_file()
    }

    fn schema_metadata(&self) -> Result<Vec<SchemaObject>, AppError> {
        self.read_view().schema_metadata()
    }

    fn sql_query(&self, sql: &str, max_rows: usize) -> Result<SqlQueryResult, AppError> {
        self.read_view().sql_query(sql, max_rows)
    }

    fn list_restore_points(&self) -> Result<Vec<RestorePointInfo>, AppError> {
        self.read_view().list_restore_points()
    }

    fn list_allocation_classes(
        &self,
        include_archived: bool,
    ) -> Result<Vec<AllocationClass>, AppError> {
        self.read_view().list_allocation_classes(include_archived)
    }

    fn get_allocation_class(&self, id: i64) -> Result<Option<AllocationClass>, AppError> {
        self.read_view().get_allocation_class(id)
    }

    fn get_allocation_class_by_code(
        &self,
        code: &str,
    ) -> Result<Option<AllocationClass>, AppError> {
        self.read_view().get_allocation_class_by_code(code)
    }

    fn list_asset_kind_classes(&self) -> Result<Vec<AssetKindClass>, AppError> {
        self.read_view().list_asset_kind_classes()
    }

    fn get_asset_allocation_class_map(&self) -> Result<BTreeMap<i64, i64>, AppError> {
        self.read_view().get_asset_allocation_class_map()
    }

    fn get_price(&self, asset_id: i64, date: Date) -> Result<Option<Price>, AppError> {
        self.read_view().get_price(asset_id, date)
    }

    fn list_prices(&self, filter: &PriceFilter) -> Result<Vec<Price>, AppError> {
        self.read_view().list_prices(filter)
    }

    fn list_all_prices(&self) -> Result<Vec<Price>, AppError> {
        self.read_view().list_all_prices()
    }

    fn get_latest_price(
        &self,
        asset_id: i64,
        on_or_before: Date,
    ) -> Result<Option<Price>, AppError> {
        self.read_view().get_latest_price(asset_id, on_or_before)
    }

    fn list_fx_rates(&self, filter: &FxFilter) -> Result<Vec<FxRate>, AppError> {
        self.read_view().list_fx_rates(filter)
    }

    fn list_all_fx_rates(&self) -> Result<Vec<FxRate>, AppError> {
        self.read_view().list_all_fx_rates()
    }

    fn list_index_values(&self, filter: &IndexFilter) -> Result<Vec<IndexValue>, AppError> {
        self.read_view().list_index_values(filter)
    }

    fn list_all_index_values(&self) -> Result<Vec<IndexValue>, AppError> {
        self.read_view().list_all_index_values()
    }

    fn list_holidays(&self, calendar: Option<&str>) -> Result<Vec<Holiday>, AppError> {
        self.read_view().list_holidays(calendar)
    }

    fn get_market_usage(
        &self,
        source: &str,
        month: &str,
    ) -> Result<Option<MarketUsageRecord>, AppError> {
        self.read_view().get_market_usage(source, month)
    }

    fn list_market_usage(&self, month: Option<&str>) -> Result<Vec<MarketUsageRecord>, AppError> {
        self.read_view().list_market_usage(month)
    }

    fn list_portfolio_snapshots(
        &self,
        filter: &SnapshotFilter,
    ) -> Result<Vec<PortfolioSnapshot>, AppError> {
        self.read_view().list_portfolio_snapshots(filter)
    }

    fn list_snapshot_positions(&self, date: Date) -> Result<Vec<SnapshotPosition>, AppError> {
        self.read_view().list_snapshot_positions(date)
    }

    fn list_snapshot_positions_range(
        &self,
        from: Date,
        to: Date,
    ) -> Result<Vec<SnapshotPosition>, AppError> {
        self.read_view().list_snapshot_positions_range(from, to)
    }

    fn list_income_entries(
        &self,
        from: Option<Date>,
        to: Option<Date>,
    ) -> Result<Vec<LedgerEntry>, AppError> {
        self.read_view().list_income_entries(from, to)
    }

    fn list_routines(&self) -> Result<Vec<RoutineRecord>, AppError> {
        self.read_view().list_routines()
    }

    fn list_routine_runs(
        &self,
        routine: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RoutineRunRecord>, AppError> {
        self.read_view().list_routine_runs(routine, limit)
    }

    fn get_dashboard_session_by_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<DashboardSessionRecord>, AppError> {
        self.read_view().get_dashboard_session_by_hash(token_hash)
    }

    fn list_active_dashboard_sessions(
        &self,
        now_iso: &str,
    ) -> Result<Vec<DashboardSessionRecord>, AppError> {
        self.read_view().list_active_dashboard_sessions(now_iso)
    }

    fn get_document(&self, id: i64) -> Result<Option<DocumentRecord>, AppError> {
        self.read_view().get_document(id)
    }

    fn get_document_by_sha256(&self, sha256: &str) -> Result<Option<DocumentRecord>, AppError> {
        self.read_view().get_document_by_sha256(sha256)
    }

    fn get_document_with_content(&self, id: i64) -> Result<Option<DocumentWithContent>, AppError> {
        self.read_view().get_document_with_content(id)
    }

    fn list_documents(&self, filter: &DocumentFilter) -> Result<Vec<DocumentRecord>, AppError> {
        self.read_view().list_documents(filter)
    }

    fn get_import_batch(&self, id: i64) -> Result<Option<ImportBatchRecord>, AppError> {
        self.read_view().get_import_batch(id)
    }

    fn list_import_batches(
        &self,
        filter: &ImportBatchFilter,
    ) -> Result<Vec<ImportBatchRecord>, AppError> {
        self.read_view().list_import_batches(filter)
    }

    fn list_import_entries(&self, batch_id: i64) -> Result<Vec<ImportEntryRecord>, AppError> {
        self.read_view().list_import_entries(batch_id)
    }

    fn list_import_declared_positions(
        &self,
        batch_id: i64,
    ) -> Result<Vec<ImportDeclaredPositionRecord>, AppError> {
        self.read_view().list_import_declared_positions(batch_id)
    }

    fn search_text(&self, query: &SearchQuery) -> Result<Vec<SearchHit>, AppError> {
        self.read_view().search_text(query)
    }

    fn get_active_policy(&self) -> Result<Option<AllocationPolicyRecord>, AppError> {
        self.read_view().get_active_policy()
    }

    fn get_policy_as_of(&self, as_of: Date) -> Result<Option<AllocationPolicyRecord>, AppError> {
        self.read_view().get_policy_as_of(as_of)
    }

    fn get_policy_by_id(&self, id: i64) -> Result<Option<AllocationPolicyRecord>, AppError> {
        self.read_view().get_policy_by_id(id)
    }

    fn list_policies(&self) -> Result<Vec<AllocationPolicyRecord>, AppError> {
        self.read_view().list_policies()
    }

    fn get_cashflow_month(&self, month: &str) -> Result<Option<CashflowMonthRecord>, AppError> {
        self.read_view().get_cashflow_month(month)
    }

    fn list_cashflow_months(
        &self,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<CashflowMonthRecord>, AppError> {
        self.read_view().list_cashflow_months(from, to)
    }

    fn get_report(&self, id: i64) -> Result<Option<ReportRecord>, AppError> {
        self.read_view().get_report(id)
    }

    fn list_reports(&self, filter: &ReportFilter) -> Result<Vec<ReportRecord>, AppError> {
        self.read_view().list_reports(filter)
    }

    fn list_alerts(&self, filter: &AlertFilter) -> Result<Vec<AlertRecord>, AppError> {
        self.read_view().list_alerts(filter)
    }

    fn get_alert(&self, id: i64) -> Result<Option<AlertRecord>, AppError> {
        self.read_view().get_alert(id)
    }

    fn list_notifications(
        &self,
        status: Option<NotificationStatus>,
    ) -> Result<Vec<NotificationRecord>, AppError> {
        self.read_view().list_notifications(status)
    }

    fn get_decision(&self, id: i64) -> Result<Option<DecisionRecord>, AppError> {
        self.read_view().get_decision(id)
    }

    fn list_decisions(&self, filter: &DecisionFilter) -> Result<Vec<DecisionRecord>, AppError> {
        self.read_view().list_decisions(filter)
    }

    fn list_goals(&self, status: Option<GoalStatus>) -> Result<Vec<Goal>, AppError> {
        self.read_view().list_goals(status)
    }
    fn get_goal(&self, id: i64) -> Result<Option<Goal>, AppError> {
        self.read_view().get_goal(id)
    }
    fn list_stress_scenarios(
        &self,
        include_inactive: bool,
    ) -> Result<Vec<StressScenarioRecord>, AppError> {
        self.read_view().list_stress_scenarios(include_inactive)
    }
    fn get_stress_scenario(&self, id: i64) -> Result<Option<StressScenarioRecord>, AppError> {
        self.read_view().get_stress_scenario(id)
    }
    fn list_scenarios(&self, include_discarded: bool) -> Result<Vec<ScenarioRecord>, AppError> {
        self.read_view().list_scenarios(include_discarded)
    }
    fn get_scenario(&self, id: i64) -> Result<Option<ScenarioRecord>, AppError> {
        self.read_view().get_scenario(id)
    }
    fn get_asset_risk_map(&self) -> Result<BTreeMap<i64, Value>, AppError> {
        self.read_view().get_asset_risk_map()
    }
    fn list_tax_payments(&self, include_voided: bool) -> Result<Vec<TaxPaymentRecord>, AppError> {
        self.read_view().list_tax_payments(include_voided)
    }
    fn get_tax_payment(&self, id: i64) -> Result<Option<TaxPaymentRecord>, AppError> {
        self.read_view().get_tax_payment(id)
    }
    fn list_tax_carryforwards(
        &self,
        include_voided: bool,
    ) -> Result<Vec<TaxCarryforwardRecord>, AppError> {
        self.read_view().list_tax_carryforwards(include_voided)
    }
    fn get_tax_carryforward(&self, id: i64) -> Result<Option<TaxCarryforwardRecord>, AppError> {
        self.read_view().get_tax_carryforward(id)
    }
    fn list_tax_assessments(&self) -> Result<Vec<AssessmentRow>, AppError> {
        self.read_view().list_tax_assessments()
    }
    fn latest_wallet_readings(
        &self,
        account_id: Option<i64>,
    ) -> Result<Vec<WalletReading>, AppError> {
        FerrousWriteTx::latest_wallet_readings(self, account_id)
    }
}

// ============================================================================
// StoreWrite implementation for FerrousWriteTx
// ============================================================================

impl StoreWrite for FerrousWriteTx<'_> {
    fn insert_institution(&mut self, input: &NewInstitution) -> Result<Institution, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO institution (name, kind, country, created_at) \
                 VALUES (?1, ?2, ?3, ?4) RETURNING id",
                [
                    Param::from(input.name.as_str()),
                    Param::from(institution_kind_str(input.kind)),
                    Param::from(input.country.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_institution", Some("name")))?;

        let id = extract_returning_id(out, "insert_institution")?;
        Ok(Institution {
            id,
            name: input.name.clone(),
            kind: input.kind,
            country: input.country.clone(),
            created_at: input.created_at.clone(),
        })
    }

    fn update_institution(&mut self, input: &UpdateInstitution) -> Result<Institution, AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE institution SET name = ?1, kind = ?2, country = ?3 WHERE id = ?4",
                [
                    Param::from(input.name.as_str()),
                    Param::from(institution_kind_str(input.kind)),
                    Param::from(input.country.as_str()),
                    Param::from(input.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_institution", Some("name")))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Instituição {} não encontrada.", input.id),
                Vec::new(),
            ));
        }

        self.get_institution(input.id)?.ok_or_else(|| {
            AppError::not_found(
                format!("Instituição {} não encontrada.", input.id),
                Vec::new(),
            )
        })
    }

    fn restore_institution(&mut self, snapshot: &Institution) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE institution SET name = ?1, kind = ?2, country = ?3, created_at = ?4 WHERE id = ?5",
                [
                    Param::from(snapshot.name.as_str()),
                    Param::from(institution_kind_str(snapshot.kind)),
                    Param::from(snapshot.country.as_str()),
                    Param::from(snapshot.created_at.as_str()),
                    Param::from(snapshot.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "restore_institution", Some("name")))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            self.conn
                .execute_with(
                    "INSERT INTO institution (id, name, kind, country, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    [
                        Param::from(snapshot.id),
                        Param::from(snapshot.name.as_str()),
                        Param::from(institution_kind_str(snapshot.kind)),
                        Param::from(snapshot.country.as_str()),
                        Param::from(snapshot.created_at.as_str()),
                    ],
                )
                .map_err(|e| {
                    map_db_err(self.conn, e, "restore_institution_insert", Some("name"))
                })?;
        }
        Ok(())
    }

    fn delete_institution(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with("DELETE FROM institution WHERE id = ?1", [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "delete_institution", None))?;
        Ok(())
    }

    fn insert_account(&mut self, input: &NewAccount) -> Result<Account, AppError> {
        let external_refs_str = serde_json::to_string(&input.external_refs).map_err(|_| {
            AppError::internal(
                "encode-account-refs",
                "Falha ao serializar referências externas da conta.",
            )
        })?;
        let out = self
            .conn
            .execute_with(
                "INSERT INTO account (
                    institution_id, name, kind, tracking_mode, jurisdiction, currency, status,
                    history_complete_since, synthetic_asset_id, external_refs, notes, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) RETURNING id",
                [
                    Param::from(input.institution_id),
                    Param::from(input.name.as_str()),
                    Param::from(account_kind_str(input.kind)),
                    Param::from(tracking_mode_str(input.tracking_mode)),
                    Param::from(jurisdiction_str(input.jurisdiction)),
                    Param::from(input.currency.as_str()),
                    Param::from(account_status_str(input.status)),
                    opt_date_param(input.history_complete_since),
                    opt_i64_param(input.synthetic_asset_id),
                    Param::from(external_refs_str),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.created_at.as_str()),
                    Param::from(input.updated_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_account", Some("name")))?;

        let id = extract_returning_id(out, "insert_account")?;
        Ok(Account {
            id,
            institution_id: input.institution_id,
            name: input.name.clone(),
            kind: input.kind,
            tracking_mode: input.tracking_mode,
            jurisdiction: input.jurisdiction,
            currency: input.currency.clone(),
            status: input.status,
            history_complete_since: input.history_complete_since,
            synthetic_asset_id: input.synthetic_asset_id,
            external_refs: input.external_refs.clone(),
            notes: input.notes.clone(),
            created_at: input.created_at.clone(),
            updated_at: input.updated_at.clone(),
        })
    }

    fn update_account(&mut self, input: &UpdateAccount) -> Result<Account, AppError> {
        let external_refs_str = serde_json::to_string(&input.external_refs).map_err(|_| {
            AppError::internal(
                "encode-account-refs",
                "Falha ao serializar referências externas da conta.",
            )
        })?;
        let out = self
            .conn
            .execute_with(
                "UPDATE account SET
                    institution_id = ?1, name = ?2, kind = ?3, tracking_mode = ?4,
                    jurisdiction = ?5, currency = ?6, status = ?7, history_complete_since = ?8,
                    synthetic_asset_id = ?9, external_refs = ?10, notes = ?11, updated_at = ?12
                 WHERE id = ?13",
                [
                    Param::from(input.institution_id),
                    Param::from(input.name.as_str()),
                    Param::from(account_kind_str(input.kind)),
                    Param::from(tracking_mode_str(input.tracking_mode)),
                    Param::from(jurisdiction_str(input.jurisdiction)),
                    Param::from(input.currency.as_str()),
                    Param::from(account_status_str(input.status)),
                    opt_date_param(input.history_complete_since),
                    opt_i64_param(input.synthetic_asset_id),
                    Param::from(external_refs_str),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.updated_at.as_str()),
                    Param::from(input.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_account", Some("name")))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Conta {} não encontrada.", input.id),
                Vec::new(),
            ));
        }

        self.get_account(input.id)?.ok_or_else(|| {
            AppError::not_found(format!("Conta {} não encontrada.", input.id), Vec::new())
        })
    }

    fn restore_account(&mut self, snapshot: &Account) -> Result<(), AppError> {
        let external_refs_str = serde_json::to_string(&snapshot.external_refs).map_err(|_| {
            AppError::internal(
                "encode-account-refs",
                "Falha ao serializar referências externas da conta.",
            )
        })?;
        let out = self
            .conn
            .execute_with(
                "UPDATE account SET
                    institution_id = ?1, name = ?2, kind = ?3, tracking_mode = ?4,
                    jurisdiction = ?5, currency = ?6, status = ?7, history_complete_since = ?8,
                    synthetic_asset_id = ?9, external_refs = ?10, notes = ?11,
                    created_at = ?12, updated_at = ?13
                 WHERE id = ?14",
                [
                    Param::from(snapshot.institution_id),
                    Param::from(snapshot.name.as_str()),
                    Param::from(account_kind_str(snapshot.kind)),
                    Param::from(tracking_mode_str(snapshot.tracking_mode)),
                    Param::from(jurisdiction_str(snapshot.jurisdiction)),
                    Param::from(snapshot.currency.as_str()),
                    Param::from(account_status_str(snapshot.status)),
                    opt_date_param(snapshot.history_complete_since),
                    opt_i64_param(snapshot.synthetic_asset_id),
                    Param::from(external_refs_str.as_str()),
                    opt_str_param(snapshot.notes.as_deref()),
                    Param::from(snapshot.created_at.as_str()),
                    Param::from(snapshot.updated_at.as_str()),
                    Param::from(snapshot.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "restore_account", Some("name")))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            self.conn
                .execute_with(
                    "INSERT INTO account (
                        id, institution_id, name, kind, tracking_mode, jurisdiction, currency, status,
                        history_complete_since, synthetic_asset_id, external_refs, notes, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    [
                        Param::from(snapshot.id),
                        Param::from(snapshot.institution_id),
                        Param::from(snapshot.name.as_str()),
                        Param::from(account_kind_str(snapshot.kind)),
                        Param::from(tracking_mode_str(snapshot.tracking_mode)),
                        Param::from(jurisdiction_str(snapshot.jurisdiction)),
                        Param::from(snapshot.currency.as_str()),
                        Param::from(account_status_str(snapshot.status)),
                        opt_date_param(snapshot.history_complete_since),
                        opt_i64_param(snapshot.synthetic_asset_id),
                        Param::from(external_refs_str.as_str()),
                        opt_str_param(snapshot.notes.as_deref()),
                        Param::from(snapshot.created_at.as_str()),
                        Param::from(snapshot.updated_at.as_str()),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "restore_account_insert", Some("name")))?;
        }
        Ok(())
    }

    fn delete_account(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with("DELETE FROM account WHERE id = ?1", [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "delete_account", None))?;
        Ok(())
    }

    fn insert_asset(&mut self, input: &NewAsset) -> Result<Asset, AppError> {
        let identifiers_str = serde_json::to_string(&input.identifiers).map_err(|_| {
            AppError::internal(
                "encode-asset-identifiers",
                "Falha ao serializar identificadores do ativo.",
            )
        })?;
        let terms_str = serde_json::to_string(&input.terms).map_err(|_| {
            AppError::internal("encode-asset-terms", "Falha ao serializar termos do ativo.")
        })?;

        let out = self
            .conn
            .execute_with(
                "INSERT INTO asset (
                    kind, symbol, name, currency, identifiers, terms, reserved,
                    price_source, status, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) RETURNING id",
                [
                    Param::from(input.kind.as_str()),
                    opt_str_param(input.symbol.as_deref()),
                    Param::from(input.name.as_str()),
                    Param::from(input.currency.as_str()),
                    Param::from(identifiers_str),
                    Param::from(terms_str),
                    Param::from(input.reserved),
                    opt_str_param(input.price_source.as_deref()),
                    Param::from(asset_status_str(input.status)),
                    Param::from(input.created_at.as_str()),
                    Param::from(input.updated_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_asset", Some("symbol")))?;

        let id = extract_returning_id(out, "insert_asset")?;
        Ok(Asset {
            id,
            kind: input.kind,
            symbol: input.symbol.clone(),
            name: input.name.clone(),
            currency: input.currency.clone(),
            identifiers: input.identifiers.clone(),
            terms: input.terms.clone(),
            reserved: input.reserved,
            price_source: input.price_source.clone(),
            status: input.status,
            created_at: input.created_at.clone(),
            updated_at: input.updated_at.clone(),
        })
    }

    fn update_asset(&mut self, input: &UpdateAsset) -> Result<Asset, AppError> {
        let identifiers_str = serde_json::to_string(&input.identifiers).map_err(|_| {
            AppError::internal(
                "encode-asset-identifiers",
                "Falha ao serializar identificadores do ativo.",
            )
        })?;
        let terms_str = serde_json::to_string(&input.terms).map_err(|_| {
            AppError::internal("encode-asset-terms", "Falha ao serializar termos do ativo.")
        })?;

        let out = self
            .conn
            .execute_with(
                "UPDATE asset SET
                    kind = ?1, symbol = ?2, name = ?3, currency = ?4, identifiers = ?5,
                    terms = ?6, reserved = ?7, price_source = ?8, status = ?9, updated_at = ?10
                 WHERE id = ?11",
                [
                    Param::from(input.kind.as_str()),
                    opt_str_param(input.symbol.as_deref()),
                    Param::from(input.name.as_str()),
                    Param::from(input.currency.as_str()),
                    Param::from(identifiers_str),
                    Param::from(terms_str),
                    Param::from(input.reserved),
                    opt_str_param(input.price_source.as_deref()),
                    Param::from(asset_status_str(input.status)),
                    Param::from(input.updated_at.as_str()),
                    Param::from(input.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_asset", Some("symbol")))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Ativo {} não encontrado.", input.id),
                Vec::new(),
            ));
        }

        self.get_asset(input.id)?.ok_or_else(|| {
            AppError::not_found(format!("Ativo {} não encontrado.", input.id), Vec::new())
        })
    }

    fn restore_asset(&mut self, snapshot: &Asset) -> Result<(), AppError> {
        let identifiers_str = serde_json::to_string(&snapshot.identifiers).map_err(|_| {
            AppError::internal(
                "encode-asset-identifiers",
                "Falha ao serializar identificadores do ativo.",
            )
        })?;
        let terms_str = serde_json::to_string(&snapshot.terms).map_err(|_| {
            AppError::internal("encode-asset-terms", "Falha ao serializar termos do ativo.")
        })?;

        let out = self
            .conn
            .execute_with(
                "UPDATE asset SET
                    kind = ?1, symbol = ?2, name = ?3, currency = ?4, identifiers = ?5,
                    terms = ?6, reserved = ?7, price_source = ?8, status = ?9,
                    created_at = ?10, updated_at = ?11
                 WHERE id = ?12",
                [
                    Param::from(snapshot.kind.as_str()),
                    opt_str_param(snapshot.symbol.as_deref()),
                    Param::from(snapshot.name.as_str()),
                    Param::from(snapshot.currency.as_str()),
                    Param::from(identifiers_str.as_str()),
                    Param::from(terms_str.as_str()),
                    Param::from(snapshot.reserved),
                    opt_str_param(snapshot.price_source.as_deref()),
                    Param::from(asset_status_str(snapshot.status)),
                    Param::from(snapshot.created_at.as_str()),
                    Param::from(snapshot.updated_at.as_str()),
                    Param::from(snapshot.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "restore_asset", Some("symbol")))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            self.conn
                .execute_with(
                    "INSERT INTO asset (
                        id, kind, symbol, name, currency, identifiers, terms, reserved,
                        price_source, status, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    [
                        Param::from(snapshot.id),
                        Param::from(snapshot.kind.as_str()),
                        opt_str_param(snapshot.symbol.as_deref()),
                        Param::from(snapshot.name.as_str()),
                        Param::from(snapshot.currency.as_str()),
                        Param::from(identifiers_str.as_str()),
                        Param::from(terms_str.as_str()),
                        Param::from(snapshot.reserved),
                        opt_str_param(snapshot.price_source.as_deref()),
                        Param::from(asset_status_str(snapshot.status)),
                        Param::from(snapshot.created_at.as_str()),
                        Param::from(snapshot.updated_at.as_str()),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "restore_asset_insert", Some("symbol")))?;
        }
        Ok(())
    }

    fn delete_asset(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with("DELETE FROM asset WHERE id = ?1", [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "delete_asset", None))?;
        Ok(())
    }

    fn insert_entry(&mut self, input: &InsertLedgerEntry) -> Result<LedgerEntry, AppError> {
        let e = &input.entry;
        let out = self
            .conn
            .execute_with(
                "INSERT INTO ledger_entry (
                    account_id, date, settlement_date, sequence, type, asset_id,
                    quantity, unit_price, gross_amount, fees, tax_withheld, net_amount, fx_rate,
                    currency, counterpart_account_id, related_entry_id, external_id, fingerprint,
                    source, notes, created_by, created_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                    ?14, ?15, ?16, ?17, ?18,
                    ?19, ?20, ?21, ?22
                ) RETURNING id",
                [
                    Param::from(e.account_id),
                    Param::from(e.date.to_string()),
                    opt_date_param(e.settlement_date),
                    Param::from(input.sequence),
                    Param::from(e.entry_type.as_str()),
                    opt_i64_param(e.asset_id),
                    opt_dec_param(e.quantity),
                    opt_dec_param(e.unit_price),
                    opt_dec_param(e.gross_amount),
                    opt_dec_param(e.fees),
                    opt_dec_param(e.tax_withheld),
                    Param::from(canonical_decimal(e.net_amount)),
                    opt_dec_param(e.fx_rate),
                    Param::from(e.currency.as_str()),
                    opt_i64_param(e.counterpart_account_id),
                    opt_i64_param(e.related_entry_id),
                    opt_str_param(e.external_id.as_deref()),
                    Param::from(input.fingerprint.as_str()),
                    Param::from(entry_source_str(e.source)),
                    opt_str_param(e.notes.as_deref()),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|err| map_db_err(self.conn, err, "insert_entry", Some("external_id")))?;

        let id = extract_returning_id(out, "insert_entry")?;
        Ok(LedgerEntry {
            id,
            account_id: e.account_id,
            date: e.date,
            settlement_date: e.settlement_date,
            sequence: input.sequence,
            entry_type: e.entry_type,
            asset_id: e.asset_id,
            quantity: e.quantity,
            unit_price: e.unit_price,
            gross_amount: e.gross_amount,
            fees: e.fees,
            tax_withheld: e.tax_withheld,
            net_amount: e.net_amount,
            currency: e.currency.clone(),
            fx_rate: e.fx_rate,
            counterpart_account_id: e.counterpart_account_id,
            related_entry_id: e.related_entry_id,
            external_id: e.external_id.clone(),
            fingerprint: input.fingerprint.clone(),
            source: e.source,
            notes: e.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            voided_at: None,
            voided_by: None,
            void_reason: None,
        })
    }

    fn update_entry(&mut self, input: &UpdateLedgerEntryFields) -> Result<LedgerEntry, AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE ledger_entry SET
                    date = ?1, settlement_date = ?2, quantity = ?3, unit_price = ?4,
                    gross_amount = ?5, fees = ?6, tax_withheld = ?7, net_amount = ?8,
                    fx_rate = ?9, notes = ?10, fingerprint = ?11
                 WHERE id = ?12",
                [
                    Param::from(input.date.to_string()),
                    opt_date_param(input.settlement_date),
                    opt_dec_param(input.quantity),
                    opt_dec_param(input.unit_price),
                    opt_dec_param(input.gross_amount),
                    opt_dec_param(input.fees),
                    opt_dec_param(input.tax_withheld),
                    Param::from(canonical_decimal(input.net_amount)),
                    opt_dec_param(input.fx_rate),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.fingerprint.as_str()),
                    Param::from(input.id),
                ],
            )
            .map_err(|err| map_db_err(self.conn, err, "update_entry", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Lançamento {} não encontrado.", input.id),
                Vec::new(),
            ));
        }

        self.get_entry(input.id)?.ok_or_else(|| {
            AppError::not_found(
                format!("Lançamento {} não encontrado.", input.id),
                Vec::new(),
            )
        })
    }

    fn void_entry(
        &mut self,
        id: i64,
        voided_at: &str,
        voided_by: &str,
        reason: &str,
    ) -> Result<LedgerEntry, AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE ledger_entry SET voided_at = ?1, voided_by = ?2, void_reason = ?3 WHERE id = ?4",
                [
                    Param::from(voided_at),
                    Param::from(voided_by),
                    Param::from(reason),
                    Param::from(id),
                ],
            )
            .map_err(|err| map_db_err(self.conn, err, "void_entry", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Lançamento {id} não encontrado."),
                Vec::new(),
            ));
        }

        self.get_entry(id)?.ok_or_else(|| {
            AppError::not_found(format!("Lançamento {id} não encontrado."), Vec::new())
        })
    }

    fn unvoid_entry(&mut self, id: i64) -> Result<LedgerEntry, AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE ledger_entry SET voided_at = NULL, voided_by = NULL, void_reason = NULL WHERE id = ?1",
                [Param::from(id)],
            )
            .map_err(|err| map_db_err(self.conn, err, "unvoid_entry", Some("external_id")))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Lançamento {id} não encontrado."),
                Vec::new(),
            ));
        }

        self.get_entry(id)?.ok_or_else(|| {
            AppError::not_found(format!("Lançamento {id} não encontrado."), Vec::new())
        })
    }

    fn restore_entry(&mut self, snapshot: &LedgerEntry) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE ledger_entry SET
                    account_id = ?1, date = ?2, settlement_date = ?3, sequence = ?4,
                    type = ?5, asset_id = ?6, quantity = ?7, unit_price = ?8,
                    gross_amount = ?9, fees = ?10, tax_withheld = ?11, net_amount = ?12,
                    fx_rate = ?13, currency = ?14, counterpart_account_id = ?15,
                    related_entry_id = ?16, external_id = ?17, fingerprint = ?18,
                    source = ?19, notes = ?20, created_by = ?21, created_at = ?22,
                    voided_at = ?23, voided_by = ?24, void_reason = ?25
                 WHERE id = ?26",
                [
                    Param::from(snapshot.account_id),
                    Param::from(snapshot.date.to_string()),
                    opt_date_param(snapshot.settlement_date),
                    Param::from(snapshot.sequence),
                    Param::from(snapshot.entry_type.as_str()),
                    opt_i64_param(snapshot.asset_id),
                    opt_dec_param(snapshot.quantity),
                    opt_dec_param(snapshot.unit_price),
                    opt_dec_param(snapshot.gross_amount),
                    opt_dec_param(snapshot.fees),
                    opt_dec_param(snapshot.tax_withheld),
                    Param::from(canonical_decimal(snapshot.net_amount)),
                    opt_dec_param(snapshot.fx_rate),
                    Param::from(snapshot.currency.as_str()),
                    opt_i64_param(snapshot.counterpart_account_id),
                    opt_i64_param(snapshot.related_entry_id),
                    opt_str_param(snapshot.external_id.as_deref()),
                    Param::from(snapshot.fingerprint.as_str()),
                    Param::from(entry_source_str(snapshot.source)),
                    opt_str_param(snapshot.notes.as_deref()),
                    Param::from(snapshot.created_by.as_str()),
                    Param::from(snapshot.created_at.as_str()),
                    opt_str_param(snapshot.voided_at.as_deref()),
                    opt_str_param(snapshot.voided_by.as_deref()),
                    opt_str_param(snapshot.void_reason.as_deref()),
                    Param::from(snapshot.id),
                ],
            )
            .map_err(|err| map_db_err(self.conn, err, "restore_entry", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            self.conn
                .execute_with(
                    "INSERT INTO ledger_entry (
                        id, account_id, date, settlement_date, sequence, type, asset_id,
                        quantity, unit_price, gross_amount, fees, tax_withheld, net_amount, fx_rate,
                        currency, counterpart_account_id, related_entry_id, external_id, fingerprint,
                        source, notes, created_by, created_at, voided_at, voided_by, void_reason
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                        ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                        ?15, ?16, ?17, ?18, ?19,
                        ?20, ?21, ?22, ?23, ?24, ?25, ?26
                    )",
                    [
                        Param::from(snapshot.id),
                        Param::from(snapshot.account_id),
                        Param::from(snapshot.date.to_string()),
                        opt_date_param(snapshot.settlement_date),
                        Param::from(snapshot.sequence),
                        Param::from(snapshot.entry_type.as_str()),
                        opt_i64_param(snapshot.asset_id),
                        opt_dec_param(snapshot.quantity),
                        opt_dec_param(snapshot.unit_price),
                        opt_dec_param(snapshot.gross_amount),
                        opt_dec_param(snapshot.fees),
                        opt_dec_param(snapshot.tax_withheld),
                        Param::from(canonical_decimal(snapshot.net_amount)),
                        opt_dec_param(snapshot.fx_rate),
                        Param::from(snapshot.currency.as_str()),
                        opt_i64_param(snapshot.counterpart_account_id),
                        opt_i64_param(snapshot.related_entry_id),
                        opt_str_param(snapshot.external_id.as_deref()),
                        Param::from(snapshot.fingerprint.as_str()),
                        Param::from(entry_source_str(snapshot.source)),
                        opt_str_param(snapshot.notes.as_deref()),
                        Param::from(snapshot.created_by.as_str()),
                        Param::from(snapshot.created_at.as_str()),
                        opt_str_param(snapshot.voided_at.as_deref()),
                        opt_str_param(snapshot.voided_by.as_deref()),
                        opt_str_param(snapshot.void_reason.as_deref()),
                    ],
                )
                .map_err(|err| map_db_err(self.conn, err, "restore_entry_insert", None))?;
        }
        Ok(())
    }

    fn insert_valuation(&mut self, input: &NewValuation) -> Result<Valuation, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO valuation (
                    account_id, asset_id, date, amount, currency, fx_rate,
                    source, notes, created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) RETURNING id",
                [
                    Param::from(input.account_id),
                    Param::from(input.asset_id),
                    Param::from(input.date.to_string()),
                    Param::from(canonical_decimal(input.amount)),
                    Param::from(input.currency.as_str()),
                    opt_dec_param(input.fx_rate),
                    Param::from(valuation_source_str(input.source)),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|err| map_db_err(self.conn, err, "insert_valuation", Some("date")))?;

        let id = extract_returning_id(out, "insert_valuation")?;
        Ok(Valuation {
            id,
            account_id: input.account_id,
            asset_id: input.asset_id,
            date: input.date,
            amount: input.amount,
            currency: input.currency.clone(),
            fx_rate: input.fx_rate,
            source: input.source,
            notes: input.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            voided_at: None,
        })
    }

    fn void_valuation(&mut self, id: i64, voided_at: &str) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE valuation SET voided_at = ?1 WHERE id = ?2",
                [Param::from(voided_at), Param::from(id)],
            )
            .map_err(|err| map_db_err(self.conn, err, "void_valuation", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Valor declarado {id} não encontrado."),
                Vec::new(),
            ));
        }
        Ok(())
    }

    fn unvoid_valuation(&mut self, id: i64) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE valuation SET voided_at = NULL WHERE id = ?1",
                [Param::from(id)],
            )
            .map_err(|err| map_db_err(self.conn, err, "unvoid_valuation", Some("date")))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Valor declarado {id} não encontrado."),
                Vec::new(),
            ));
        }
        Ok(())
    }

    fn replace_derived_state(&mut self, state: &ReprocessedState) -> Result<(), AppError> {
        // Explicit WHERE clauses satisfy `ExecutionLimits { allow_unfiltered_write: false }`.
        self.conn
            .execute("DELETE FROM position WHERE account_id >= 0")
            .map_err(|e| map_db_err(self.conn, e, "clear_position", None))?;
        self.conn
            .execute("DELETE FROM holding WHERE asset_id >= 0")
            .map_err(|e| map_db_err(self.conn, e, "clear_holding", None))?;
        self.conn
            .execute("DELETE FROM lot WHERE id >= 0")
            .map_err(|e| map_db_err(self.conn, e, "clear_lot", None))?;

        for pos in &state.positions {
            self.conn
                .execute_with(
                    "INSERT INTO position (account_id, asset_id, quantity) VALUES (?1, ?2, ?3)",
                    [
                        Param::from(pos.account_id),
                        Param::from(pos.asset_id),
                        Param::from(canonical_decimal(pos.quantity.value())),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "insert_position", None))?;
        }

        for h in &state.holdings {
            self.conn
                .execute_with(
                    "INSERT INTO holding (
                        asset_id, jurisdiction, quantity, total_cost, avg_price,
                        currency, total_cost_brl, avg_price_brl
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    [
                        Param::from(h.asset_id),
                        Param::from(jurisdiction_str(h.jurisdiction)),
                        Param::from(canonical_decimal(h.quantity.value())),
                        Param::from(canonical_decimal(h.total_cost)),
                        Param::from(canonical_decimal(h.avg_price)),
                        Param::from(h.currency.as_str()),
                        Param::from(canonical_decimal(h.total_cost_brl)),
                        Param::from(canonical_decimal(h.avg_price_brl)),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "insert_holding", None))?;
        }

        for lot in &state.lots {
            let terms_str = serde_json::to_string(&lot.terms).map_err(|_| {
                AppError::internal("encode-lot-terms", "Falha ao serializar termos do lote.")
            })?;
            self.conn
                .execute_with(
                    "INSERT INTO lot (
                        account_id, asset_id, origin_entry_id, date,
                        initial_quantity, remaining_quantity, unit_cost, unit_cost_brl,
                        currency, terms
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    [
                        Param::from(lot.account_id),
                        Param::from(lot.asset_id),
                        Param::from(lot.origin_entry_id),
                        Param::from(lot.date.to_string()),
                        Param::from(canonical_decimal(lot.initial_quantity.value())),
                        Param::from(canonical_decimal(lot.remaining_quantity.value())),
                        Param::from(canonical_decimal(lot.unit_cost)),
                        Param::from(canonical_decimal(lot.unit_cost_brl)),
                        Param::from(lot.currency.as_str()),
                        Param::from(terms_str),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "insert_lot", None))?;
        }

        Ok(())
    }

    fn insert_audit_entry(&mut self, input: &NewAuditEntry) -> Result<AuditEntry, AppError> {
        let input_str = serde_json::to_string(&input.input).map_err(|_| {
            AppError::internal(
                "encode-audit-input",
                "Falha ao serializar entrada de auditoria.",
            )
        })?;
        let effect_str = serde_json::to_string(&input.effect).map_err(|_| {
            AppError::internal(
                "encode-audit-effect",
                "Falha ao serializar efeito de auditoria.",
            )
        })?;

        let out = self
            .conn
            .execute_with(
                "INSERT INTO audit_log (
                    at, actor, capability, level, input, effect, reason, undoes_id, restore_point
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) RETURNING id",
                [
                    Param::from(input.at.as_str()),
                    Param::from(input.actor.as_str()),
                    Param::from(input.capability.as_str()),
                    Param::from(input.level.as_str()),
                    Param::from(input_str),
                    Param::from(effect_str),
                    opt_str_param(input.reason.as_deref()),
                    opt_i64_param(input.undoes_id),
                    opt_str_param(input.restore_point.as_deref()),
                ],
            )
            .map_err(|err| map_db_err(self.conn, err, "insert_audit_entry", None))?;

        let id = extract_returning_id(out, "insert_audit_entry")?;
        Ok(AuditEntry {
            id,
            at: input.at.clone(),
            actor: input.actor.clone(),
            capability: input.capability.clone(),
            level: input.level,
            input: input.input.clone(),
            effect: input.effect.clone(),
            reason: input.reason.clone(),
            undoes_id: input.undoes_id,
            undone_by_id: None,
            restore_point: input.restore_point.clone(),
        })
    }

    fn mark_audit_undone(&mut self, target_id: i64, undone_by_id: i64) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE audit_log SET undone_by_id = ?1 WHERE id = ?2",
                [Param::from(undone_by_id), Param::from(target_id)],
            )
            .map_err(|err| map_db_err(self.conn, err, "mark_audit_undone", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Registro de auditoria {target_id} não encontrado."),
                Vec::new(),
            ));
        }
        Ok(())
    }

    fn put_idempotency_key(&mut self, record: &IdempotencyRecord) -> Result<(), AppError> {
        let result_str = serde_json::to_string(&record.result).map_err(|_| {
            AppError::internal(
                "encode-idempotency-result",
                "Falha ao serializar resultado de idempotência.",
            )
        })?;
        // FERROUSDB(FDB-14): Column `"key"` must be double-quoted.
        self.conn
            .execute_with(
                "INSERT OR REPLACE INTO idempotency_key (\"key\", actor, capability, result, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                [
                    Param::from(record.key.as_str()),
                    Param::from(record.actor.as_str()),
                    Param::from(record.capability.as_str()),
                    Param::from(result_str),
                    Param::from(record.created_at.as_str()),
                ],
            )
            .map_err(|err| map_db_err(self.conn, err, "put_idempotency_key", Some("key")))?;
        Ok(())
    }

    fn insert_api_token(&mut self, input: &NewApiToken) -> Result<ApiToken, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO api_token (name, token_hash, profile, created_at) \
                 VALUES (?1, ?2, ?3, ?4) RETURNING id",
                [
                    Param::from(input.name.as_str()),
                    Param::from(input.token_hash.as_str()),
                    Param::from(input.profile.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|err| map_db_err(self.conn, err, "insert_api_token", Some("name")))?;

        let id = extract_returning_id(out, "insert_api_token")?;
        Ok(ApiToken {
            id,
            name: input.name.clone(),
            token_hash: input.token_hash.clone(),
            profile: input.profile,
            created_at: input.created_at.clone(),
            last_used_at: None,
            revoked_at: None,
        })
    }

    fn touch_api_token_last_used(&mut self, id: i64, at: &str) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE api_token SET last_used_at = ?1 WHERE id = ?2",
                [Param::from(at), Param::from(id)],
            )
            .map_err(|err| map_db_err(self.conn, err, "touch_api_token_last_used", None))?;
        Ok(())
    }

    fn revoke_api_token(&mut self, name: &str, revoked_at: &str) -> Result<ApiToken, AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE api_token SET revoked_at = ?1 WHERE name = ?2",
                [Param::from(revoked_at), Param::from(name)],
            )
            .map_err(|err| map_db_err(self.conn, err, "revoke_api_token", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Token '{name}' não encontrado."),
                Vec::new(),
            ));
        }

        self.get_api_token_by_name(name)?.ok_or_else(|| {
            AppError::not_found(format!("Token '{name}' não encontrado."), Vec::new())
        })
    }

    fn upsert_setting(
        &mut self,
        key: &str,
        value: &Value,
        updated_at: &str,
    ) -> Result<(), AppError> {
        let value_str = serde_json::to_string(value).map_err(|_| {
            AppError::internal(
                "encode-setting-value",
                "Falha ao serializar valor da preferência.",
            )
        })?;
        // FERROUSDB(FDB-14): Column `"key"` must be double-quoted.
        self.conn
            .execute_with(
                "INSERT OR REPLACE INTO setting (\"key\", value, updated_at) VALUES (?1, ?2, ?3)",
                [
                    Param::from(key),
                    Param::from(value_str),
                    Param::from(updated_at),
                ],
            )
            .map_err(|err| map_db_err(self.conn, err, "upsert_setting", Some("key")))?;
        Ok(())
    }

    fn create_restore_point(
        &mut self,
        name: &str,
        created_at: &str,
    ) -> Result<RestorePointInfo, AppError> {
        validate_restore_point_name(name)?;
        let exists = self.list_restore_points()?.iter().any(|rp| rp.name == name)
            || self.pending_restore_points.iter().any(|rp| rp == name);
        if exists {
            return Err(AppError::duplicate(
                "name",
                format!("Já existe um ponto de restauração chamado '{name}'."),
                "Escolha um nome único para o ponto de restauração.",
            ));
        }

        // FerrousDB refuses `create_restore_point` while a transaction is active, so we queue
        // it to be materialized immediately after COMMIT (and skipped automatically on dry_run/rollback).
        self.pending_restore_points.push(name.to_string());
        Ok(RestorePointInfo {
            name: name.to_string(),
            created_at: created_at.to_string(),
            size_bytes: None,
        })
    }

    // --- Phase 1: Allocation classes ---
    fn upsert_allocation_class(
        &mut self,
        input: &UpsertAllocationClass,
    ) -> Result<(AllocationClass, bool), AppError> {
        match input.id {
            Some(id) => {
                let out = self
                    .conn
                    .execute_with(
                        "UPDATE allocation_class SET code = ?1, name = ?2, sort_order = ?3, archived = ?4 WHERE id = ?5",
                        [
                            Param::from(input.code.as_str()),
                            Param::from(input.name.as_str()),
                            Param::from(input.sort_order),
                            Param::from(input.archived),
                            Param::from(id),
                        ],
                    )
                    .map_err(|e| map_db_err(self.conn, e, "upsert_allocation_class", Some("code")))?;

                if matches!(out, Output::Affected { rows: 0, .. }) {
                    return Err(AppError::not_found(
                        format!("Classe de alocação {id} não encontrada."),
                        Vec::new(),
                    ));
                }

                let updated = self.get_allocation_class(id)?.ok_or_else(|| {
                    AppError::not_found(
                        format!("Classe de alocação {id} não encontrada."),
                        Vec::new(),
                    )
                })?;
                Ok((updated, false))
            }
            None => {
                if let Some(existing) = self.get_allocation_class_by_code(&input.code)? {
                    self.conn
                        .execute_with(
                            "UPDATE allocation_class SET name = ?1, sort_order = ?2, archived = ?3 WHERE id = ?4",
                            [
                                Param::from(input.name.as_str()),
                                Param::from(input.sort_order),
                                Param::from(input.archived),
                                Param::from(existing.id),
                            ],
                        )
                        .map_err(|e| {
                            map_db_err(self.conn, e, "upsert_allocation_class", Some("code"))
                        })?;
                    return Ok((
                        AllocationClass {
                            id: existing.id,
                            code: existing.code,
                            name: input.name.clone(),
                            sort_order: input.sort_order,
                            archived: input.archived,
                        },
                        false,
                    ));
                }

                let out = self
                    .conn
                    .execute_with(
                        "INSERT INTO allocation_class (code, name, sort_order, archived) \
                         VALUES (?1, ?2, ?3, ?4) RETURNING id",
                        [
                            Param::from(input.code.as_str()),
                            Param::from(input.name.as_str()),
                            Param::from(input.sort_order),
                            Param::from(input.archived),
                        ],
                    )
                    .map_err(|e| {
                        map_db_err(self.conn, e, "upsert_allocation_class", Some("code"))
                    })?;

                let id = extract_returning_id(out, "upsert_allocation_class")?;
                Ok((
                    AllocationClass {
                        id,
                        code: input.code.clone(),
                        name: input.name.clone(),
                        sort_order: input.sort_order,
                        archived: input.archived,
                    },
                    true,
                ))
            }
        }
    }

    fn restore_allocation_class(&mut self, snapshot: &AllocationClass) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE allocation_class SET code = ?1, name = ?2, sort_order = ?3, archived = ?4 WHERE id = ?5",
                [
                    Param::from(snapshot.code.as_str()),
                    Param::from(snapshot.name.as_str()),
                    Param::from(snapshot.sort_order),
                    Param::from(snapshot.archived),
                    Param::from(snapshot.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "restore_allocation_class", Some("code")))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            self.conn
                .execute_with(
                    "INSERT INTO allocation_class (id, code, name, sort_order, archived) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    [
                        Param::from(snapshot.id),
                        Param::from(snapshot.code.as_str()),
                        Param::from(snapshot.name.as_str()),
                        Param::from(snapshot.sort_order),
                        Param::from(snapshot.archived),
                    ],
                )
                .map_err(|e| {
                    map_db_err(
                        self.conn,
                        e,
                        "restore_allocation_class_insert",
                        Some("code"),
                    )
                })?;
        }
        Ok(())
    }

    fn delete_allocation_class(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "DELETE FROM allocation_class WHERE id = ?1",
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "delete_allocation_class", None))?;
        Ok(())
    }

    fn set_asset_kind_class(
        &mut self,
        kind: AssetKind,
        allocation_class_id: i64,
    ) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE asset_kind_class SET allocation_class_id = ?1 WHERE asset_kind = ?2",
                [Param::from(allocation_class_id), Param::from(kind.as_str())],
            )
            .map_err(|e| map_db_err(self.conn, e, "set_asset_kind_class", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            self.conn
                .execute_with(
                    "INSERT INTO asset_kind_class (asset_kind, allocation_class_id) VALUES (?1, ?2)",
                    [Param::from(kind.as_str()), Param::from(allocation_class_id)],
                )
                .map_err(|e| map_db_err(self.conn, e, "set_asset_kind_class", None))?;
        }
        Ok(())
    }

    fn remove_asset_kind_class(&mut self, kind: AssetKind) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "DELETE FROM asset_kind_class WHERE asset_kind = ?1",
                [Param::from(kind.as_str())],
            )
            .map_err(|e| map_db_err(self.conn, e, "remove_asset_kind_class", None))?;
        Ok(())
    }

    fn set_asset_allocation_class(
        &mut self,
        asset_id: i64,
        allocation_class_id: Option<i64>,
    ) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE asset SET allocation_class_id = ?1 WHERE id = ?2",
                [opt_i64_param(allocation_class_id), Param::from(asset_id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "set_asset_allocation_class", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Ativo {asset_id} não encontrado."),
                Vec::new(),
            ));
        }
        Ok(())
    }

    // --- Phase 1: Prices (manual source prevails over external on same (asset_id, date)) ---
    fn upsert_price(&mut self, input: &UpsertPrice) -> Result<Price, AppError> {
        if let Some(existing) = self.get_price(input.asset_id, input.date)? {
            // Manual prices always prevail over collected external prices on the same (asset_id, date).
            if existing.source == "manual" && input.source != "manual" {
                return Ok(existing);
            }
            self.conn
                .execute_with(
                    "UPDATE price SET close = ?1, currency = ?2, source = ?3, collected_at = ?4, suspect = ?5 WHERE id = ?6",
                    [
                        Param::from(canonical_decimal(input.close)),
                        Param::from(input.currency.as_str()),
                        Param::from(input.source.as_str()),
                        Param::from(input.collected_at.as_str()),
                        Param::from(input.suspect),
                        Param::from(existing.id),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "upsert_price_update", None))?;
            return Ok(Price {
                id: existing.id,
                asset_id: input.asset_id,
                date: input.date,
                close: input.close,
                currency: input.currency.clone(),
                source: input.source.clone(),
                collected_at: input.collected_at.clone(),
                suspect: input.suspect,
            });
        }

        let out = self
            .conn
            .execute_with(
                "INSERT INTO price (asset_id, date, close, currency, source, collected_at, suspect) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING id",
                [
                    Param::from(input.asset_id),
                    Param::from(input.date.to_string()),
                    Param::from(canonical_decimal(input.close)),
                    Param::from(input.currency.as_str()),
                    Param::from(input.source.as_str()),
                    Param::from(input.collected_at.as_str()),
                    Param::from(input.suspect),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "upsert_price_insert", Some("date")))?;

        let id = extract_returning_id(out, "upsert_price_insert")?;
        Ok(Price {
            id,
            asset_id: input.asset_id,
            date: input.date,
            close: input.close,
            currency: input.currency.clone(),
            source: input.source.clone(),
            collected_at: input.collected_at.clone(),
            suspect: input.suspect,
        })
    }

    fn restore_price(&mut self, snapshot: &Price) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE price SET asset_id = ?1, date = ?2, close = ?3, currency = ?4, source = ?5, collected_at = ?6, suspect = ?7 WHERE id = ?8",
                [
                    Param::from(snapshot.asset_id),
                    Param::from(snapshot.date.to_string()),
                    Param::from(canonical_decimal(snapshot.close)),
                    Param::from(snapshot.currency.as_str()),
                    Param::from(snapshot.source.as_str()),
                    Param::from(snapshot.collected_at.as_str()),
                    Param::from(snapshot.suspect),
                    Param::from(snapshot.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "restore_price", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            // Clear any conflicting row occupying the same (asset_id, date) before restoring original id.
            self.conn
                .execute_with(
                    "DELETE FROM price WHERE asset_id = ?1 AND date = ?2",
                    [
                        Param::from(snapshot.asset_id),
                        Param::from(snapshot.date.to_string()),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "restore_price_clear", None))?;
            self.conn
                .execute_with(
                    "INSERT INTO price (id, asset_id, date, close, currency, source, collected_at, suspect) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    [
                        Param::from(snapshot.id),
                        Param::from(snapshot.asset_id),
                        Param::from(snapshot.date.to_string()),
                        Param::from(canonical_decimal(snapshot.close)),
                        Param::from(snapshot.currency.as_str()),
                        Param::from(snapshot.source.as_str()),
                        Param::from(snapshot.collected_at.as_str()),
                        Param::from(snapshot.suspect),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "restore_price_insert", None))?;
        }
        Ok(())
    }

    fn delete_price(&mut self, asset_id: i64, date: Date) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "DELETE FROM price WHERE asset_id = ?1 AND date = ?2",
                [Param::from(asset_id), Param::from(date.to_string())],
            )
            .map_err(|e| map_db_err(self.conn, e, "delete_price", None))?;
        Ok(())
    }

    // --- Phase 1: FX rates ---
    fn upsert_fx_rate(&mut self, input: &UpsertFxRate) -> Result<FxRate, AppError> {
        self.conn
            .execute_with(
                "INSERT OR REPLACE INTO fx_rate (currency, date, buy, sell, source, collected_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                [
                    Param::from(input.currency.as_str()),
                    Param::from(input.date.to_string()),
                    Param::from(canonical_decimal(input.buy)),
                    Param::from(canonical_decimal(input.sell)),
                    Param::from(input.source.as_str()),
                    Param::from(input.collected_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "upsert_fx_rate", None))?;

        Ok(FxRate {
            currency: input.currency.clone(),
            date: input.date,
            buy: input.buy,
            sell: input.sell,
            source: input.source.clone(),
            collected_at: input.collected_at.clone(),
        })
    }

    // --- Phase 1: Index values ---
    fn upsert_index_value(&mut self, input: &UpsertIndexValue) -> Result<IndexValue, AppError> {
        let code = input.index_code.trim().to_ascii_uppercase();
        self.conn
            .execute_with(
                "INSERT OR REPLACE INTO index_value (index_code, date, value, source, collected_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                [
                    Param::from(code.as_str()),
                    Param::from(input.date.to_string()),
                    Param::from(canonical_decimal(input.value)),
                    Param::from(input.source.as_str()),
                    Param::from(input.collected_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "upsert_index_value", None))?;

        Ok(IndexValue {
            index_code: code,
            date: input.date,
            value: input.value,
            source: input.source.clone(),
            collected_at: input.collected_at.clone(),
        })
    }

    // --- Phase 1: Holidays ---
    fn upsert_holiday(&mut self, input: &UpsertHoliday) -> Result<Holiday, AppError> {
        self.conn
            .execute_with(
                "INSERT OR REPLACE INTO holiday (calendar, date, name) VALUES (?1, ?2, ?3)",
                [
                    Param::from(input.calendar.as_str()),
                    Param::from(input.date.to_string()),
                    Param::from(input.name.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "upsert_holiday", None))?;

        Ok(Holiday {
            calendar: input.calendar.clone(),
            date: input.date,
            name: input.name.clone(),
        })
    }

    // --- Phase 1: Market usage ---
    fn increment_market_usage(
        &mut self,
        source: &str,
        month: &str,
        delta: i64,
    ) -> Result<MarketUsageRecord, AppError> {
        if let Some(existing) = self.get_market_usage(source, month)? {
            let new_calls = existing.calls + delta;
            self.conn
                .execute_with(
                    "UPDATE market_usage SET calls = ?1 WHERE source = ?2 AND month = ?3",
                    [
                        Param::from(new_calls),
                        Param::from(source),
                        Param::from(month),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "increment_market_usage", None))?;
            Ok(MarketUsageRecord {
                source: source.to_string(),
                month: month.to_string(),
                calls: new_calls,
            })
        } else {
            self.conn
                .execute_with(
                    "INSERT INTO market_usage (source, month, calls) VALUES (?1, ?2, ?3)",
                    [Param::from(source), Param::from(month), Param::from(delta)],
                )
                .map_err(|e| map_db_err(self.conn, e, "increment_market_usage", None))?;
            Ok(MarketUsageRecord {
                source: source.to_string(),
                month: month.to_string(),
                calls: delta,
            })
        }
    }

    // --- Phase 1: Snapshots ---
    fn upsert_portfolio_snapshot(
        &mut self,
        snapshot: &PortfolioSnapshot,
        positions: &[SnapshotPosition],
    ) -> Result<(), AppError> {
        let date_str = snapshot.date.to_string();
        // Filtered DELETE satisfies `ExecutionLimits { allow_unfiltered_write: false }` and clears
        // FK dependents before updating/inserting the parent snapshot row.
        self.conn
            .execute_with(
                "DELETE FROM snapshot_position WHERE date = ?1",
                [Param::from(date_str.as_str())],
            )
            .map_err(|e| map_db_err(self.conn, e, "clear_snapshot_position", None))?;

        let out = self
            .conn
            .execute_with(
                "UPDATE portfolio_snapshot SET
                    net_worth_brl = ?1, investable_brl = ?2, daily_flow_brl = ?3,
                    oldest_data = ?4, missing_count = ?5, stale_count = ?6, computed_at = ?7
                 WHERE date = ?8",
                [
                    Param::from(canonical_decimal(snapshot.net_worth_brl)),
                    Param::from(canonical_decimal(snapshot.investable_brl)),
                    Param::from(canonical_decimal(snapshot.daily_flow_brl)),
                    opt_date_param(snapshot.oldest_data),
                    Param::from(snapshot.missing_count),
                    Param::from(snapshot.stale_count),
                    Param::from(snapshot.computed_at.as_str()),
                    Param::from(date_str.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "upsert_portfolio_snapshot_update", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            self.conn
                .execute_with(
                    "INSERT INTO portfolio_snapshot (
                        date, net_worth_brl, investable_brl, daily_flow_brl,
                        oldest_data, missing_count, stale_count, computed_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    [
                        Param::from(date_str.as_str()),
                        Param::from(canonical_decimal(snapshot.net_worth_brl)),
                        Param::from(canonical_decimal(snapshot.investable_brl)),
                        Param::from(canonical_decimal(snapshot.daily_flow_brl)),
                        opt_date_param(snapshot.oldest_data),
                        Param::from(snapshot.missing_count),
                        Param::from(snapshot.stale_count),
                        Param::from(snapshot.computed_at.as_str()),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "upsert_portfolio_snapshot_insert", None))?;
        }

        for pos in positions {
            self.conn
                .execute_with(
                    "INSERT INTO snapshot_position (
                        date, account_id, asset_id, quantity, price_used, price_date,
                        valuation_method, value_original, currency, value_brl,
                        allocation_class_id, freshness
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    [
                        Param::from(pos.date.to_string()),
                        Param::from(pos.account_id),
                        Param::from(pos.asset_id),
                        Param::from(canonical_decimal(pos.quantity.value())),
                        opt_dec_param(pos.price_used),
                        opt_date_param(pos.price_date),
                        Param::from(valuation_method_str(pos.valuation_method)),
                        opt_dec_param(pos.value_original),
                        Param::from(pos.currency.as_str()),
                        opt_dec_param(pos.value_brl),
                        opt_i64_param(pos.allocation_class_id),
                        Param::from(freshness_status_str(pos.freshness)),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "insert_snapshot_position", None))?;
        }

        Ok(())
    }

    // --- Phase 1: Routines ---
    fn update_routine_schedule(
        &mut self,
        name: &str,
        last_run_at: Option<&str>,
        next_run_at: Option<&str>,
    ) -> Result<(), AppError> {
        let rs = self
            .conn
            .query_with(
                "SELECT last_run_at, next_run_at FROM routine WHERE name = ?1",
                [Param::from(name)],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_routine_schedule_read", None))?;
        let Some(row) = rs.rows.first() else {
            return Err(AppError::not_found(
                format!("Rotina '{name}' não encontrada."),
                Vec::new(),
            ));
        };
        let cur_last = opt_str(row, 0, "last_run_at")?;
        let cur_next = opt_str(row, 1, "next_run_at")?;
        let effective_last = last_run_at.or(cur_last.as_deref());
        let effective_next = next_run_at.or(cur_next.as_deref());

        self.conn
            .execute_with(
                "UPDATE routine SET last_run_at = ?1, next_run_at = ?2 WHERE name = ?3",
                [
                    opt_str_param(effective_last),
                    opt_str_param(effective_next),
                    Param::from(name),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_routine_schedule", None))?;
        Ok(())
    }

    fn insert_routine_run(
        &mut self,
        routine: &str,
        started_at: &str,
    ) -> Result<RoutineRunRecord, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO routine_run (routine, started_at, status, summary) \
                 VALUES (?1, ?2, ?3, ?4) RETURNING id",
                [
                    Param::from(routine),
                    Param::from(started_at),
                    Param::from("running"),
                    Param::from("{}"),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_routine_run", None))?;

        let id = extract_returning_id(out, "insert_routine_run")?;
        Ok(RoutineRunRecord {
            id,
            routine: routine.to_string(),
            started_at: started_at.to_string(),
            finished_at: None,
            status: "running".to_string(),
            summary: serde_json::json!({}),
            error: None,
        })
    }

    fn finish_routine_run(
        &mut self,
        id: i64,
        finished_at: &str,
        status: &str,
        summary: &Value,
        error: Option<&str>,
    ) -> Result<RoutineRunRecord, AppError> {
        let summary_str = serde_json::to_string(summary).map_err(|_| {
            AppError::internal(
                "encode-routine-summary",
                "Falha ao serializar resumo da execução de rotina.",
            )
        })?;
        let out = self
            .conn
            .execute_with(
                "UPDATE routine_run SET finished_at = ?1, status = ?2, summary = ?3, error = ?4 WHERE id = ?5",
                [
                    Param::from(finished_at),
                    Param::from(status),
                    Param::from(summary_str),
                    opt_str_param(error),
                    Param::from(id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "finish_routine_run", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Execução de rotina {id} não encontrada."),
                Vec::new(),
            ));
        }

        let sql = format!("SELECT {ROUTINE_RUN_COLS} FROM routine_run WHERE id = ?1");
        let rs = self
            .conn
            .query_with(&sql, [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "get_routine_run", None))?;
        decode_opt_row(rs, decode_routine_run)?.ok_or_else(|| {
            AppError::not_found(
                format!("Execução de rotina {id} não encontrada."),
                Vec::new(),
            )
        })
    }

    // --- Phase 1: Dashboard sessions & login codes ---
    fn insert_login_code(
        &mut self,
        code_hash: &str,
        created_at: &str,
        expires_at: &str,
    ) -> Result<DashboardLoginCodeRecord, AppError> {
        self.conn
            .execute_with(
                "INSERT OR REPLACE INTO dashboard_login_code (code_hash, created_at, expires_at, used_at) \
                 VALUES (?1, ?2, ?3, NULL)",
                [
                    Param::from(code_hash),
                    Param::from(created_at),
                    Param::from(expires_at),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_login_code", Some("code_hash")))?;

        Ok(DashboardLoginCodeRecord {
            code_hash: code_hash.to_string(),
            created_at: created_at.to_string(),
            expires_at: expires_at.to_string(),
            used_at: None,
        })
    }

    fn consume_login_code(
        &mut self,
        code_hash: &str,
        used_at: &str,
    ) -> Result<Option<DashboardLoginCodeRecord>, AppError> {
        let sql = format!(
            "SELECT {DASHBOARD_LOGIN_CODE_COLS} FROM dashboard_login_code WHERE code_hash = ?1"
        );
        let rs = self
            .conn
            .query_with(&sql, [Param::from(code_hash)])
            .map_err(|e| map_db_err(self.conn, e, "consume_login_code_read", None))?;
        let Some(mut rec) = decode_opt_row(rs, decode_dashboard_login_code)? else {
            return Ok(None);
        };
        if rec.used_at.is_some() || rec.expires_at.as_str() < used_at {
            return Ok(None);
        }

        let out = self
            .conn
            .execute_with(
                "UPDATE dashboard_login_code SET used_at = ?1 WHERE code_hash = ?2 AND used_at IS NULL",
                [Param::from(used_at), Param::from(code_hash)],
            )
            .map_err(|e| map_db_err(self.conn, e, "consume_login_code_update", None))?;
        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Ok(None);
        }

        rec.used_at = Some(used_at.to_string());
        Ok(Some(rec))
    }

    fn insert_dashboard_session(
        &mut self,
        token_hash: &str,
        created_at: &str,
        expires_at: &str,
    ) -> Result<DashboardSessionRecord, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO dashboard_session (token_hash, created_at, last_seen_at, expires_at, revoked_at) \
                 VALUES (?1, ?2, ?3, ?4, NULL) RETURNING id",
                [
                    Param::from(token_hash),
                    Param::from(created_at),
                    Param::from(created_at),
                    Param::from(expires_at),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_dashboard_session", Some("token_hash")))?;

        let id = extract_returning_id(out, "insert_dashboard_session")?;
        Ok(DashboardSessionRecord {
            id,
            token_hash: token_hash.to_string(),
            created_at: created_at.to_string(),
            last_seen_at: created_at.to_string(),
            expires_at: expires_at.to_string(),
            revoked_at: None,
        })
    }

    fn touch_dashboard_session(
        &mut self,
        id: i64,
        last_seen_at: &str,
        expires_at: &str,
    ) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE dashboard_session SET last_seen_at = ?1, expires_at = ?2 WHERE id = ?3",
                [
                    Param::from(last_seen_at),
                    Param::from(expires_at),
                    Param::from(id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "touch_dashboard_session", None))?;
        Ok(())
    }

    fn revoke_all_dashboard_sessions(&mut self, revoked_at: &str) -> Result<usize, AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE dashboard_session SET revoked_at = ?1 WHERE revoked_at IS NULL",
                [Param::from(revoked_at)],
            )
            .map_err(|e| map_db_err(self.conn, e, "revoke_all_dashboard_sessions", None))?;
        let count = match out {
            Output::Affected { rows, .. } => rows,
            _ => 0,
        };
        Ok(count)
    }

    // --- Phase 2: Documents, import batches, and ledger links ---
    fn insert_document(&mut self, input: &NewDocument) -> Result<DocumentRecord, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO document (
                    sha256, filename, mime, size_bytes, content, text, kind,
                    account_id, period_start, period_end, registered_by, registered_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) RETURNING id",
                [
                    Param::from(input.sha256.as_str()),
                    Param::from(input.filename.as_str()),
                    Param::from(input.mime.as_str()),
                    Param::from(input.size_bytes),
                    Param::from(input.content.clone()),
                    opt_str_param(input.text.as_deref()),
                    Param::from(input.kind.as_str()),
                    opt_i64_param(input.account_id),
                    opt_date_param(input.period_start),
                    opt_date_param(input.period_end),
                    Param::from(input.registered_by.as_str()),
                    Param::from(input.registered_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_document", Some("sha256")))?;

        let id = extract_returning_id(out, "insert_document")?;
        Ok(DocumentRecord {
            id,
            sha256: input.sha256.clone(),
            filename: input.filename.clone(),
            mime: input.mime.clone(),
            size_bytes: input.size_bytes,
            text: input.text.clone(),
            kind: input.kind,
            account_id: input.account_id,
            period_start: input.period_start,
            period_end: input.period_end,
            registered_by: input.registered_by.clone(),
            registered_at: input.registered_at.clone(),
        })
    }

    fn insert_import_batch(
        &mut self,
        input: &NewImportBatch,
    ) -> Result<ImportBatchRecord, AppError> {
        let new_assets_str = serde_json::to_string(&input.new_assets).map_err(|_| {
            AppError::internal(
                "encode-import-batch-new-assets",
                "Falha ao serializar ativos novos do lote de importação.",
            )
        })?;
        let validation_str = serde_json::to_string(&input.validation).map_err(|_| {
            AppError::internal(
                "encode-import-batch-validation",
                "Falha ao serializar validação do lote de importação.",
            )
        })?;
        let importer_str = input.importer.as_deref().unwrap_or("");
        let out = self
            .conn
            .execute_with(
                "INSERT INTO import_batch (
                    document_id, status, importer, created_by, created_at,
                    period_start, period_end, new_assets, validation
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) RETURNING id",
                [
                    Param::from(input.document_id),
                    Param::from(input.status.as_str()),
                    Param::from(importer_str),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                    opt_date_param(input.period_start),
                    opt_date_param(input.period_end),
                    Param::from(new_assets_str),
                    Param::from(validation_str),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_import_batch", None))?;

        let id = extract_returning_id(out, "insert_import_batch")?;
        Ok(ImportBatchRecord {
            id,
            document_id: input.document_id,
            status: input.status,
            importer: input.importer.clone().filter(|s| !s.is_empty()),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            period_start: input.period_start,
            period_end: input.period_end,
            new_assets: input.new_assets.clone(),
            validation: input.validation.clone(),
            restore_point: None,
            committed_at: None,
            committed_by: None,
            reverted_at: None,
        })
    }

    fn update_import_batch(
        &mut self,
        batch: &ImportBatchRecord,
    ) -> Result<ImportBatchRecord, AppError> {
        let new_assets_str = serde_json::to_string(&batch.new_assets).map_err(|_| {
            AppError::internal(
                "encode-import-batch-new-assets",
                "Falha ao serializar ativos novos do lote de importação.",
            )
        })?;
        let validation_str = serde_json::to_string(&batch.validation).map_err(|_| {
            AppError::internal(
                "encode-import-batch-validation",
                "Falha ao serializar validação do lote de importação.",
            )
        })?;
        let importer_str = batch.importer.as_deref().unwrap_or("");
        let out = self
            .conn
            .execute_with(
                "UPDATE import_batch SET
                    status = ?1, importer = ?2, period_start = ?3, period_end = ?4,
                    new_assets = ?5, validation = ?6, restore_point = ?7,
                    committed_at = ?8, committed_by = ?9, reverted_at = ?10
                 WHERE id = ?11",
                [
                    Param::from(batch.status.as_str()),
                    Param::from(importer_str),
                    opt_date_param(batch.period_start),
                    opt_date_param(batch.period_end),
                    Param::from(new_assets_str),
                    Param::from(validation_str),
                    opt_str_param(batch.restore_point.as_deref()),
                    opt_str_param(batch.committed_at.as_deref()),
                    opt_str_param(batch.committed_by.as_deref()),
                    opt_str_param(batch.reverted_at.as_deref()),
                    Param::from(batch.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_import_batch", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Lote de importação {} não encontrado.", batch.id),
                Vec::new(),
            ));
        }

        self.get_import_batch(batch.id)?.ok_or_else(|| {
            AppError::not_found(
                format!("Lote de importação {} não encontrado.", batch.id),
                Vec::new(),
            )
        })
    }

    fn insert_import_entries(
        &mut self,
        entries: &[NewImportEntry],
    ) -> Result<Vec<ImportEntryRecord>, AppError> {
        let mut inserted = Vec::with_capacity(entries.len());
        for input in entries {
            let payload_str = serde_json::to_string(&input.payload).map_err(|_| {
                AppError::internal(
                    "encode-import-entry-payload",
                    "Falha ao serializar carga do lançamento proposto.",
                )
            })?;
            let issues_str = serde_json::to_string(&input.issues).map_err(|_| {
                AppError::internal(
                    "encode-import-entry-issues",
                    "Falha ao serializar avisos do lançamento proposto.",
                )
            })?;
            let out = self
                .conn
                .execute_with(
                    "INSERT INTO import_entry (
                        batch_id, line_no, payload, source_ref, status, issues
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6) RETURNING id",
                    [
                        Param::from(input.batch_id),
                        Param::from(input.line_no),
                        Param::from(payload_str),
                        opt_str_param(input.source_ref.as_deref()),
                        Param::from(input.status.as_str()),
                        Param::from(issues_str),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "insert_import_entries", None))?;

            let id = extract_returning_id(out, "insert_import_entries")?;
            inserted.push(ImportEntryRecord {
                id,
                batch_id: input.batch_id,
                line_no: input.line_no,
                payload: input.payload.clone(),
                source_ref: input.source_ref.clone(),
                status: input.status,
                issues: input.issues.clone(),
                ledger_entry_id: None,
            });
        }
        Ok(inserted)
    }

    fn update_import_entry(
        &mut self,
        entry: &ImportEntryRecord,
    ) -> Result<ImportEntryRecord, AppError> {
        let payload_str = serde_json::to_string(&entry.payload).map_err(|_| {
            AppError::internal(
                "encode-import-entry-payload",
                "Falha ao serializar carga do lançamento proposto.",
            )
        })?;
        let issues_str = serde_json::to_string(&entry.issues).map_err(|_| {
            AppError::internal(
                "encode-import-entry-issues",
                "Falha ao serializar avisos do lançamento proposto.",
            )
        })?;
        let out = self
            .conn
            .execute_with(
                "UPDATE import_entry SET
                    line_no = ?1, payload = ?2, source_ref = ?3,
                    status = ?4, issues = ?5, ledger_entry_id = ?6
                 WHERE id = ?7",
                [
                    Param::from(entry.line_no),
                    Param::from(payload_str),
                    opt_str_param(entry.source_ref.as_deref()),
                    Param::from(entry.status.as_str()),
                    Param::from(issues_str),
                    opt_i64_param(entry.ledger_entry_id),
                    Param::from(entry.id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_import_entry", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Lançamento proposto {} não encontrado.", entry.id),
                Vec::new(),
            ));
        }

        Ok(entry.clone())
    }

    fn upsert_import_declared_positions(
        &mut self,
        batch_id: i64,
        positions: &[NewImportDeclaredPosition],
    ) -> Result<Vec<ImportDeclaredPositionRecord>, AppError> {
        if self.get_import_batch(batch_id)?.is_none() {
            return Err(AppError::not_found(
                format!("Lote de importação {batch_id} não encontrado."),
                Vec::new(),
            ));
        }

        let mut merged: Vec<NewImportDeclaredPosition> = self
            .list_import_declared_positions(batch_id)?
            .into_iter()
            .map(|p| NewImportDeclaredPosition {
                account_id: p.account_id,
                asset_ref: p.asset_ref,
                date: p.date,
                quantity: p.quantity,
            })
            .collect();

        for pos in positions {
            if let Some(existing) = merged.iter_mut().find(|p| {
                p.account_id == pos.account_id
                    && p.asset_ref.eq_ignore_ascii_case(&pos.asset_ref)
                    && p.date == pos.date
            }) {
                existing.quantity = pos.quantity;
            } else {
                merged.push(pos.clone());
            }
        }

        // Filtered DELETE required under writer `allow_unfiltered_write: false`.
        self.conn
            .execute_with(
                "DELETE FROM import_declared_position WHERE batch_id = ?1",
                [Param::from(batch_id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "clear_import_declared_positions", None))?;

        for pos in &merged {
            self.conn
                .execute_with(
                    "INSERT INTO import_declared_position (
                        batch_id, account_id, asset_ref, date, quantity
                    ) VALUES (?1, ?2, ?3, ?4, ?5)",
                    [
                        Param::from(batch_id),
                        Param::from(pos.account_id),
                        Param::from(pos.asset_ref.as_str()),
                        Param::from(pos.date.to_string()),
                        Param::from(canonical_decimal(pos.quantity)),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "insert_import_declared_position", None))?;
        }

        self.list_import_declared_positions(batch_id)
    }

    fn link_ledger_entry_import(
        &mut self,
        entry_id: i64,
        batch_id: i64,
        document_id: i64,
    ) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE ledger_entry SET import_batch_id = ?1, document_id = ?2 WHERE id = ?3",
                [
                    Param::from(batch_id),
                    Param::from(document_id),
                    Param::from(entry_id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "link_ledger_entry_import", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Lançamento {entry_id} não encontrado."),
                Vec::new(),
            ));
        }

        Ok(())
    }

    fn update_account_history_complete_since(
        &mut self,
        account_id: i64,
        date: Option<Date>,
        updated_at: &str,
    ) -> Result<Account, AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE account SET history_complete_since = ?1, updated_at = ?2 WHERE id = ?3",
                [
                    opt_date_param(date),
                    Param::from(updated_at),
                    Param::from(account_id),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_account_history_complete_since", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Conta {account_id} não encontrada."),
                Vec::new(),
            ));
        }

        self.get_account(account_id)?.ok_or_else(|| {
            AppError::not_found(format!("Conta {account_id} não encontrada."), Vec::new())
        })
    }

    // --- Phase 3: Allocation Policy, Cashflow, Reports, and Decisions ---
    fn insert_allocation_policy(
        &mut self,
        input: &NewAllocationPolicy,
    ) -> Result<AllocationPolicyRecord, AppError> {
        let rules_str = serde_json::to_string(&input.rules).map_err(|_| {
            AppError::internal(
                "encode-allocation-policy-rules",
                "Falha ao serializar regras da política de alocação.",
            )
        })?;
        let out = self
            .conn
            .execute_with(
                "INSERT INTO allocation_policy (
                    version, status, effective_from, rules, text, reason, created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) RETURNING id",
                [
                    Param::from(input.version),
                    Param::from(input.status.as_str()),
                    Param::from(input.effective_from.to_string()),
                    Param::from(rules_str),
                    Param::from(input.text.as_str()),
                    opt_str_param(input.reason.as_deref()),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_policy_db_err(self.conn, e, "insert_allocation_policy"))?;

        let policy_id = extract_returning_id(out, "insert_allocation_policy")?;

        for t in &input.targets {
            self.conn
                .execute_with(
                    "INSERT INTO policy_target (
                        policy_id, allocation_class_id, target_pct, band_pct
                    ) VALUES (?1, ?2, ?3, ?4)",
                    [
                        Param::from(policy_id),
                        Param::from(t.allocation_class_id),
                        Param::from(canonical_decimal(t.target_pct)),
                        Param::from(canonical_decimal(t.band_pct)),
                    ],
                )
                .map_err(|e| {
                    map_db_err(
                        self.conn,
                        e,
                        "insert_policy_target",
                        Some("allocation_class_id"),
                    )
                })?;
        }

        let targets = self.read_view().load_policy_targets(policy_id)?;
        Ok(AllocationPolicyRecord {
            id: policy_id,
            version: input.version,
            status: input.status,
            effective_from: input.effective_from,
            rules: input.rules.clone(),
            text: input.text.clone(),
            reason: input.reason.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            targets,
        })
    }

    fn set_allocation_policy_status(
        &mut self,
        id: i64,
        status: AllocationPolicyStatus,
    ) -> Result<AllocationPolicyRecord, AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE allocation_policy SET status = ?1 WHERE id = ?2",
                [Param::from(status.as_str()), Param::from(id)],
            )
            .map_err(|e| map_policy_db_err(self.conn, e, "set_allocation_policy_status"))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            return Err(AppError::not_found(
                format!("Política {id} não encontrada."),
                Vec::new(),
            ));
        }

        self.get_policy_by_id(id)?.ok_or_else(|| {
            AppError::not_found(format!("Política {id} não encontrada."), Vec::new())
        })
    }

    fn delete_allocation_policy(&mut self, id: i64) -> Result<(), AppError> {
        // Delete child target rows first (foreign keys are always enforced in FerrousDB).
        self.conn
            .execute_with(
                "DELETE FROM policy_target WHERE policy_id = ?1",
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "delete_policy_targets", None))?;
        self.conn
            .execute_with(
                "DELETE FROM allocation_policy WHERE id = ?1",
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "delete_allocation_policy", None))?;
        Ok(())
    }

    fn upsert_cashflow_month(
        &mut self,
        input: &UpsertCashflowMonth,
    ) -> Result<CashflowMonthRecord, AppError> {
        if let Some(existing) = self.get_cashflow_month(&input.month)? {
            self.conn
                .execute_with(
                    "UPDATE cashflow_month SET
                        income = ?1, expenses = ?2, extraordinary_income = ?3,
                        extraordinary_expenses = ?4, notes = ?5, updated_at = ?6
                     WHERE month = ?7",
                    [
                        Param::from(canonical_decimal(input.income)),
                        Param::from(canonical_decimal(input.expenses)),
                        Param::from(canonical_decimal(input.extraordinary_income)),
                        Param::from(canonical_decimal(input.extraordinary_expenses)),
                        opt_str_param(input.notes.as_deref()),
                        Param::from(input.now_iso.as_str()),
                        Param::from(input.month.as_str()),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "upsert_cashflow_month_update", None))?;
            return Ok(CashflowMonthRecord {
                month: existing.month,
                income: input.income,
                expenses: input.expenses,
                extraordinary_income: input.extraordinary_income,
                extraordinary_expenses: input.extraordinary_expenses,
                notes: input.notes.clone(),
                created_by: existing.created_by,
                created_at: existing.created_at,
                updated_at: input.now_iso.clone(),
            });
        }

        self.conn
            .execute_with(
                "INSERT INTO cashflow_month (
                    month, income, expenses, extraordinary_income, extraordinary_expenses,
                    notes, created_by, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                [
                    Param::from(input.month.as_str()),
                    Param::from(canonical_decimal(input.income)),
                    Param::from(canonical_decimal(input.expenses)),
                    Param::from(canonical_decimal(input.extraordinary_income)),
                    Param::from(canonical_decimal(input.extraordinary_expenses)),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.actor.as_str()),
                    Param::from(input.now_iso.as_str()),
                    Param::from(input.now_iso.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "upsert_cashflow_month_insert", Some("month")))?;

        Ok(CashflowMonthRecord {
            month: input.month.clone(),
            income: input.income,
            expenses: input.expenses,
            extraordinary_income: input.extraordinary_income,
            extraordinary_expenses: input.extraordinary_expenses,
            notes: input.notes.clone(),
            created_by: input.actor.clone(),
            created_at: input.now_iso.clone(),
            updated_at: input.now_iso.clone(),
        })
    }

    fn restore_cashflow_month(&mut self, snapshot: &CashflowMonthRecord) -> Result<(), AppError> {
        let out = self
            .conn
            .execute_with(
                "UPDATE cashflow_month SET
                    income = ?1, expenses = ?2, extraordinary_income = ?3,
                    extraordinary_expenses = ?4, notes = ?5, created_by = ?6,
                    created_at = ?7, updated_at = ?8
                 WHERE month = ?9",
                [
                    Param::from(canonical_decimal(snapshot.income)),
                    Param::from(canonical_decimal(snapshot.expenses)),
                    Param::from(canonical_decimal(snapshot.extraordinary_income)),
                    Param::from(canonical_decimal(snapshot.extraordinary_expenses)),
                    opt_str_param(snapshot.notes.as_deref()),
                    Param::from(snapshot.created_by.as_str()),
                    Param::from(snapshot.created_at.as_str()),
                    Param::from(snapshot.updated_at.as_str()),
                    Param::from(snapshot.month.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "restore_cashflow_month_update", None))?;

        if matches!(out, Output::Affected { rows: 0, .. }) {
            self.conn
                .execute_with(
                    "INSERT INTO cashflow_month (
                        month, income, expenses, extraordinary_income, extraordinary_expenses,
                        notes, created_by, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    [
                        Param::from(snapshot.month.as_str()),
                        Param::from(canonical_decimal(snapshot.income)),
                        Param::from(canonical_decimal(snapshot.expenses)),
                        Param::from(canonical_decimal(snapshot.extraordinary_income)),
                        Param::from(canonical_decimal(snapshot.extraordinary_expenses)),
                        opt_str_param(snapshot.notes.as_deref()),
                        Param::from(snapshot.created_by.as_str()),
                        Param::from(snapshot.created_at.as_str()),
                        Param::from(snapshot.updated_at.as_str()),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "restore_cashflow_month_insert", None))?;
        }
        Ok(())
    }

    fn delete_cashflow_month(&mut self, month: &str) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "DELETE FROM cashflow_month WHERE month = ?1",
                [Param::from(month)],
            )
            .map_err(|e| map_db_err(self.conn, e, "delete_cashflow_month", None))?;
        Ok(())
    }

    fn insert_report(&mut self, input: &NewReport) -> Result<ReportRecord, AppError> {
        let data_str = serde_json::to_string(&input.data).map_err(|_| {
            AppError::internal(
                "encode-report-data",
                "Falha ao serializar dados estruturados do relatório.",
            )
        })?;
        let out = self
            .conn
            .execute_with(
                "INSERT INTO report (
                    kind, title, period, body, data, created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING id",
                [
                    Param::from(input.kind.as_str()),
                    Param::from(input.title.as_str()),
                    opt_str_param(input.period.as_deref()),
                    Param::from(input.body.as_str()),
                    Param::from(data_str),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_report", None))?;

        let id = extract_returning_id(out, "insert_report")?;
        Ok(ReportRecord {
            id,
            kind: input.kind,
            title: input.title.clone(),
            period: input.period.clone(),
            body: input.body.clone(),
            data: input.data.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
        })
    }

    fn delete_report(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with("DELETE FROM report WHERE id = ?1", [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "delete_report", None))?;
        Ok(())
    }

    fn insert_alert(&mut self, input: &NewAlert) -> Result<AlertRecord, AppError> {
        let c = &input.condition;
        let data_str = encode_json(&c.data, "encode-alert-data")?;
        let out = self
            .conn
            .execute_with(
                "INSERT INTO alert (
                    kind, severity, group_key, subject_kind, subject_ref, subject_label,
                    title, body, data, status, created_by, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'open', ?10, ?11, ?11) RETURNING id",
                [
                    Param::from(c.kind.as_str()),
                    Param::from(c.severity.as_str()),
                    Param::from(c.group_key.as_str()),
                    Param::from(c.subject_kind.as_str()),
                    Param::from(c.subject_ref.as_str()),
                    Param::from(c.subject_label.as_str()),
                    Param::from(c.title.as_str()),
                    Param::from(c.body.as_str()),
                    Param::from(data_str),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_alert", None))?;
        let id = extract_returning_id(out, "insert_alert")?;
        Ok(AlertRecord {
            id,
            kind: c.kind,
            severity: c.severity,
            group_key: c.group_key.clone(),
            subject_kind: c.subject_kind,
            subject_ref: c.subject_ref.clone(),
            subject_label: c.subject_label.clone(),
            title: c.title.clone(),
            body: c.body.clone(),
            data: c.data.clone(),
            status: AlertStatus::Open,
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            updated_at: input.created_at.clone(),
            seen_at: None,
            dismissed_at: None,
            resolved_at: None,
        })
    }

    fn update_alert(&mut self, alert: &AlertRecord) -> Result<(), AppError> {
        let data_str = encode_json(&alert.data, "encode-alert-data")?;
        self.conn
            .execute_with(
                "UPDATE alert SET
                    kind = ?2, severity = ?3, group_key = ?4, subject_kind = ?5,
                    subject_ref = ?6, subject_label = ?7, title = ?8, body = ?9, data = ?10,
                    status = ?11, updated_at = ?12, seen_at = ?13, dismissed_at = ?14,
                    resolved_at = ?15
                WHERE id = ?1",
                [
                    Param::from(alert.id),
                    Param::from(alert.kind.as_str()),
                    Param::from(alert.severity.as_str()),
                    Param::from(alert.group_key.as_str()),
                    Param::from(alert.subject_kind.as_str()),
                    Param::from(alert.subject_ref.as_str()),
                    Param::from(alert.subject_label.as_str()),
                    Param::from(alert.title.as_str()),
                    Param::from(alert.body.as_str()),
                    Param::from(data_str),
                    Param::from(alert.status.as_str()),
                    Param::from(alert.updated_at.as_str()),
                    opt_str_param(alert.seen_at.as_deref()),
                    opt_str_param(alert.dismissed_at.as_deref()),
                    opt_str_param(alert.resolved_at.as_deref()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_alert", None))?;
        Ok(())
    }

    fn insert_notification(
        &mut self,
        input: &NewNotification,
    ) -> Result<NotificationRecord, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO notification (
                    channel, alert_id, report_id, severity, status, attempts, created_at,
                    next_attempt_at
                ) VALUES (?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6) RETURNING id",
                [
                    Param::from(input.channel.as_str()),
                    opt_i64_param(input.alert_id),
                    opt_i64_param(input.report_id),
                    Param::from(input.severity.as_str()),
                    Param::from(input.created_at.as_str()),
                    Param::from(input.next_attempt_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_notification", None))?;
        let id = extract_returning_id(out, "insert_notification")?;
        Ok(NotificationRecord {
            id,
            channel: input.channel.clone(),
            alert_id: input.alert_id,
            report_id: input.report_id,
            severity: input.severity,
            status: NotificationStatus::Pending,
            attempts: 0,
            created_at: input.created_at.clone(),
            next_attempt_at: input.next_attempt_at.clone(),
            sent_at: None,
            error: None,
        })
    }

    fn update_notification(&mut self, notification: &NotificationRecord) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE notification SET
                    status = ?2, attempts = ?3, next_attempt_at = ?4, sent_at = ?5, error = ?6
                WHERE id = ?1",
                [
                    Param::from(notification.id),
                    Param::from(notification.status.as_str()),
                    Param::from(notification.attempts),
                    Param::from(notification.next_attempt_at.as_str()),
                    opt_str_param(notification.sent_at.as_deref()),
                    opt_str_param(notification.error.as_deref()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_notification", None))?;
        Ok(())
    }

    fn insert_decision(&mut self, input: &NewDecision) -> Result<DecisionRecord, AppError> {
        let context_str = serde_json::to_string(&input.context).map_err(|_| {
            AppError::internal(
                "encode-decision-context",
                "Falha ao serializar contexto da decisão.",
            )
        })?;
        let out = self
            .conn
            .execute_with(
                "INSERT INTO decision (
                    date, title, body, context, report_id, review_on, created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) RETURNING id",
                [
                    Param::from(input.date.to_string()),
                    Param::from(input.title.as_str()),
                    Param::from(input.body.as_str()),
                    Param::from(context_str),
                    opt_i64_param(input.report_id),
                    opt_date_param(input.review_on),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_decision", None))?;

        let id = extract_returning_id(out, "insert_decision")?;
        Ok(DecisionRecord {
            id,
            date: input.date,
            title: input.title.clone(),
            body: input.body.clone(),
            context: input.context.clone(),
            report_id: input.report_id,
            review_on: input.review_on,
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
        })
    }

    fn delete_decision(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with("DELETE FROM decision WHERE id = ?1", [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "delete_decision", None))?;
        Ok(())
    }

    // --- Phase 6: Goals, stress scenarios, scenarios and asset risk overrides ---
    fn insert_goal(&mut self, input: &NewGoal) -> Result<Goal, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO goal (
                    name, kind, scope, target_amount, currency, target_date, priority,
                    params, notes, status, created_by, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) RETURNING id",
                [
                    Param::from(input.name.as_str()),
                    Param::from(input.kind.as_str()),
                    Param::from(input.scope.as_str()),
                    opt_dec_param(input.target_amount),
                    Param::from(input.currency.as_str()),
                    opt_date_param(input.target_date),
                    Param::from(input.priority),
                    Param::from(json_text(&input.params, "goal-params")?),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.status.as_str()),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_goal", None))?;
        let id = extract_returning_id(out, "insert_goal")?;
        Ok(Goal {
            id,
            name: input.name.clone(),
            kind: input.kind,
            scope: input.scope.clone(),
            target_amount: input.target_amount,
            currency: input.currency.clone(),
            target_date: input.target_date,
            priority: input.priority,
            params: input.params.clone(),
            notes: input.notes.clone(),
            status: input.status,
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            updated_at: input.created_at.clone(),
        })
    }

    fn update_goal(&mut self, goal: &Goal) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE goal SET name = ?2, kind = ?3, scope = ?4, target_amount = ?5,
                    currency = ?6, target_date = ?7, priority = ?8, params = ?9, notes = ?10,
                    status = ?11, updated_at = ?12
                 WHERE id = ?1",
                [
                    Param::from(goal.id),
                    Param::from(goal.name.as_str()),
                    Param::from(goal.kind.as_str()),
                    Param::from(goal.scope.as_str()),
                    opt_dec_param(goal.target_amount),
                    Param::from(goal.currency.as_str()),
                    opt_date_param(goal.target_date),
                    Param::from(goal.priority),
                    Param::from(json_text(&goal.params, "goal-params")?),
                    opt_str_param(goal.notes.as_deref()),
                    Param::from(goal.status.as_str()),
                    Param::from(goal.updated_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_goal", None))?;
        Ok(())
    }

    fn delete_goal(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with("DELETE FROM goal WHERE id = ?1", [Param::from(id)])
            .map_err(|e| map_db_err(self.conn, e, "delete_goal", None))?;
        Ok(())
    }

    fn insert_tax_payment(&mut self, input: &NewTaxPayment) -> Result<TaxPaymentRecord, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO tax_payment (
                    period, revenue_code, amount, fine, interest, paid_on, document_id, notes,
                    created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) RETURNING id",
                [
                    Param::from(input.period.as_str()),
                    Param::from(input.revenue_code.as_str()),
                    Param::from(canonical_decimal(input.amount)),
                    opt_dec_param(input.fine),
                    opt_dec_param(input.interest),
                    Param::from(input.paid_on.to_string()),
                    opt_i64_param(input.document_id),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_tax_payment", None))?;
        let id = extract_returning_id(out, "insert_tax_payment")?;
        Ok(TaxPaymentRecord {
            id,
            period: input.period.clone(),
            revenue_code: input.revenue_code.clone(),
            amount: input.amount,
            fine: input.fine,
            interest: input.interest,
            paid_on: input.paid_on,
            document_id: input.document_id,
            notes: input.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            voided_at: None,
            void_reason: None,
        })
    }

    fn void_tax_payment(&mut self, id: i64, voided_at: &str, reason: &str) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE tax_payment SET voided_at = ?2, void_reason = ?3 WHERE id = ?1",
                [Param::from(id), Param::from(voided_at), Param::from(reason)],
            )
            .map_err(|e| map_db_err(self.conn, e, "void_tax_payment", None))?;
        Ok(())
    }

    fn unvoid_tax_payment(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE tax_payment SET voided_at = NULL, void_reason = NULL WHERE id = ?1",
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "unvoid_tax_payment", None))?;
        Ok(())
    }

    fn insert_tax_carryforward(
        &mut self,
        input: &NewTaxCarryforward,
    ) -> Result<TaxCarryforwardRecord, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO tax_carryforward (
                    category, period, loss, notes, created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6) RETURNING id",
                [
                    Param::from(input.category.as_str()),
                    Param::from(input.period.as_str()),
                    Param::from(canonical_decimal(input.loss)),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_tax_carryforward", Some("category")))?;
        let id = extract_returning_id(out, "insert_tax_carryforward")?;
        Ok(TaxCarryforwardRecord {
            id,
            category: input.category,
            period: input.period.clone(),
            loss: input.loss,
            notes: input.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            voided_at: None,
        })
    }

    fn void_tax_carryforward(&mut self, id: i64, voided_at: &str) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE tax_carryforward SET voided_at = ?2 WHERE id = ?1",
                [Param::from(id), Param::from(voided_at)],
            )
            .map_err(|e| map_db_err(self.conn, e, "void_tax_carryforward", None))?;
        Ok(())
    }

    fn unvoid_tax_carryforward(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE tax_carryforward SET voided_at = NULL WHERE id = ?1",
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "unvoid_tax_carryforward", Some("category")))?;
        Ok(())
    }

    fn replace_tax_assessments(&mut self, rows: &[AssessmentRow]) -> Result<(), AppError> {
        // An explicit WHERE satisfies `ExecutionLimits { allow_unfiltered_write: false }`.
        self.conn
            .execute("DELETE FROM tax_assessment WHERE period >= ''")
            .map_err(|e| map_db_err(self.conn, e, "clear_tax_assessment", None))?;
        for row in rows {
            let reasons = serde_json::to_string(&row.review_reasons).map_err(|_| {
                AppError::internal(
                    "encode-tax-review-reasons",
                    "Falha ao serializar os motivos de conferência.",
                )
            })?;
            self.conn
                .execute_with(
                    "INSERT INTO tax_assessment (
                        period, category, jurisdiction, rule_set, sales_total, result,
                        exempt_gain, loss_used, loss_balance, tax_base, tax, needs_review,
                        review_reasons
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    [
                        Param::from(row.period.as_str()),
                        Param::from(row.category.as_str()),
                        Param::from(jurisdiction_str(row.jurisdiction)),
                        Param::from(row.rule_set.as_str()),
                        Param::from(canonical_decimal(row.sales_total)),
                        Param::from(canonical_decimal(row.result)),
                        Param::from(canonical_decimal(row.exempt_gain)),
                        Param::from(canonical_decimal(row.loss_used)),
                        Param::from(canonical_decimal(row.loss_balance)),
                        Param::from(canonical_decimal(row.tax_base)),
                        Param::from(canonical_decimal(row.tax)),
                        Param::from(row.needs_review),
                        Param::from(reasons),
                    ],
                )
                .map_err(|e| map_db_err(self.conn, e, "insert_tax_assessment", None))?;
        }
        Ok(())
    }

    fn insert_wallet_readings(
        &mut self,
        readings: &[NewWalletReading],
    ) -> Result<Vec<WalletReading>, AppError> {
        FerrousWriteTx::insert_wallet_readings(self, readings)
    }

    fn insert_stress_scenario(
        &mut self,
        input: &NewStressScenario,
    ) -> Result<StressScenarioRecord, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO stress_scenario (
                    name, shocks, notes, builtin, active, created_at, updated_at
                ) VALUES (?1, ?2, ?3, false, ?4, ?5, ?6) RETURNING id",
                [
                    Param::from(input.name.as_str()),
                    Param::from(json_text(&input.shocks, "stress-shocks")?),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.active),
                    Param::from(input.created_at.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_stress_scenario", None))?;
        let id = extract_returning_id(out, "insert_stress_scenario")?;
        Ok(StressScenarioRecord {
            id,
            name: input.name.clone(),
            shocks: input.shocks.clone(),
            notes: input.notes.clone(),
            builtin: false,
            active: input.active,
            created_at: input.created_at.clone(),
            updated_at: input.created_at.clone(),
        })
    }

    fn update_stress_scenario(&mut self, scenario: &StressScenarioRecord) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE stress_scenario SET name = ?2, shocks = ?3, notes = ?4, active = ?5,
                    updated_at = ?6
                 WHERE id = ?1",
                [
                    Param::from(scenario.id),
                    Param::from(scenario.name.as_str()),
                    Param::from(json_text(&scenario.shocks, "stress-shocks")?),
                    opt_str_param(scenario.notes.as_deref()),
                    Param::from(scenario.active),
                    Param::from(scenario.updated_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_stress_scenario", None))?;
        Ok(())
    }

    fn delete_stress_scenario(&mut self, id: i64) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "DELETE FROM stress_scenario WHERE id = ?1",
                [Param::from(id)],
            )
            .map_err(|e| map_db_err(self.conn, e, "delete_stress_scenario", None))?;
        Ok(())
    }

    fn insert_scenario(&mut self, input: &NewScenario) -> Result<ScenarioRecord, AppError> {
        let out = self
            .conn
            .execute_with(
                "INSERT INTO scenario (
                    name, storage, base_at, notes, created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6) RETURNING id",
                [
                    Param::from(input.name.as_str()),
                    Param::from(input.storage.as_str()),
                    Param::from(input.base_at.as_str()),
                    opt_str_param(input.notes.as_deref()),
                    Param::from(input.created_by.as_str()),
                    Param::from(input.created_at.as_str()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "insert_scenario", None))?;
        let id = extract_returning_id(out, "insert_scenario")?;
        Ok(ScenarioRecord {
            id,
            name: input.name.clone(),
            storage: input.storage.clone(),
            base_at: input.base_at.clone(),
            notes: input.notes.clone(),
            created_by: input.created_by.clone(),
            created_at: input.created_at.clone(),
            discarded_at: None,
            discard_reason: None,
        })
    }

    fn update_scenario(&mut self, scenario: &ScenarioRecord) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE scenario SET name = ?2, notes = ?3, discarded_at = ?4, discard_reason = ?5
                 WHERE id = ?1",
                [
                    Param::from(scenario.id),
                    Param::from(scenario.name.as_str()),
                    opt_str_param(scenario.notes.as_deref()),
                    opt_str_param(scenario.discarded_at.as_deref()),
                    opt_str_param(scenario.discard_reason.as_deref()),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "update_scenario", None))?;
        Ok(())
    }

    fn set_asset_risk(&mut self, asset_id: i64, risk: &Value) -> Result<(), AppError> {
        self.conn
            .execute_with(
                "UPDATE asset SET risk = ?2 WHERE id = ?1",
                [
                    Param::from(asset_id),
                    Param::from(json_text(risk, "asset-risk")?),
                ],
            )
            .map_err(|e| map_db_err(self.conn, e, "set_asset_risk", None))?;
        Ok(())
    }
}
