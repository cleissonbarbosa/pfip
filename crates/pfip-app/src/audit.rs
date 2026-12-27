use jiff::civil::Date;
use pfip_domain::{
    Account, AllocationClass, Asset, AssetKind, Goal, Institution, LedgerEntry, Price, Valuation,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ports::{
    AlertRecord, AllocationPolicyRecord, CashflowMonthRecord, DecisionRecord, ImportBatchStatus,
    ReportRecord, ScenarioRecord, StressScenarioRecord, TaxCarryforwardRecord, TaxPaymentRecord,
};

/// One alert written by a routine's reconciliation, with its state before and after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertChangeEntry {
    /// `created`, `refreshed`, `escalated`, `reopened` ou `resolved`.
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<AlertRecord>,
    pub after: AlertRecord,
}

/// Dates of the prices one `price_history_import` saved for one asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportedPriceDates {
    pub asset_id: i64,
    #[schemars(with = "Vec<String>")]
    pub dates: Vec<Date>,
}

/// One institution -> account pair written to the saved institution map
/// (`import.institution_map`) by `import_batch_commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstitutionMapChange {
    /// Nome da instituição como aparece no mapeamento salvo.
    pub institution: String,
    /// Conta que o nome tinha antes da confirmação; nulo quando o nome não estava no mapeamento.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_account_id: Option<i64>,
    /// Conta gravada pela confirmação do lote.
    pub account_id: i64,
}

/// One key of the saved asset change map (`import.asset_change_map`) written by
/// `import_batch_commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetChangeMapChange {
    /// Chave `"CODIGO_NOVO|AAAA-MM-DD"`: o código que chega e a data da linha.
    pub key: String,
    /// Ativo de origem que a chave tinha antes da confirmação; nulo quando não estava no mapa.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_source: Option<String>,
    /// Ativo de origem gravado pela confirmação do lote.
    pub source: String,
}

/// One investment -> asset pair written to the saved investment map
/// (`import.pluggy_investment_map`) by `import_batch_commit` (phase 9, section 2.5) or by
/// `pluggy_investment_link` (section 2.12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InvestmentMapChange {
    /// Identificador do investimento no Meu Pluggy.
    pub investment_id: String,
    /// Ativo que o investimento tinha antes; nulo quando não estava no mapa.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_asset_id: Option<i64>,
    /// Ativo gravado no mapa.
    pub asset_id: i64,
}

/// The payload a `import_batch_add_entries` answer replaced, restored by `audit_undo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnsweredImportEntry {
    /// Identificador do `import_entry` respondido.
    pub entry_id: i64,
    /// Carga do lançamento proposto antes da resposta.
    pub previous_payload: Value,
}

/// Typed before/after mutation record stored as JSON in `audit_log.effect`
/// so `audit_undo` can deterministically reverse any write capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuditEffect {
    /// Criação ou atualização de uma instituição.
    InstitutionUpsert {
        created: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<Institution>,
        after: Institution,
    },
    /// Criação ou atualização de uma conta (e eventual ativo sintético criado para conta `balance`).
    AccountUpsert {
        created: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<Account>,
        after: Account,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        created_synthetic_asset: Option<Asset>,
    },
    /// Criação ou atualização de um ativo. `risk_before`/`risk_after` existem quando a chamada
    /// trouxe ajustes de risco (`asset.risk`).
    AssetUpsert {
        created: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<Asset>,
        after: Asset,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        risk_before: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        risk_after: Option<Value>,
    },
    /// Criação ou atualização de uma classe de alocação e seus vínculos padrão em `asset_kind_class`.
    AllocationClassUpsert {
        created: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<AllocationClass>,
        after: AllocationClass,
        #[serde(default)]
        previous_kind_mappings: Vec<(AssetKind, Option<i64>)>,
    },
    /// Registro de um ou mais lançamentos.
    EntryRecord { created_ids: Vec<i64> },
    /// Edição de campos de um lançamento existente.
    EntryUpdate {
        before: LedgerEntry,
        after: LedgerEntry,
    },
    /// Anulação de um lançamento existente.
    EntryVoid {
        before: LedgerEntry,
        after: LedgerEntry,
    },
    /// Registro de um valor declarado (com eventual substituição/anulação do anterior na mesma data).
    ValuationRecord {
        created: Valuation,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replaced_voided_id: Option<i64>,
    },
    /// Registro manual de uma cotação de fechamento.
    PriceRecord {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<Price>,
        after: Price,
    },
    /// Coleta em lote de cotações, taxas PTAX e índices nas fontes externas.
    PriceRefresh {
        #[schemars(with = "String")]
        as_of: Date,
        prices_saved: usize,
        fx_rates_saved: usize,
        index_values_saved: usize,
        holidays_saved: usize,
    },
    /// Importação do arquivo anual de cotações da B3 (`price_history_import`).
    PriceHistoryImport {
        file_name: String,
        sha256: String,
        year: i16,
        /// Cotações gravadas pela importação, por ativo (apagadas pelo desfazer).
        #[serde(default)]
        inserted: Vec<ImportedPriceDates>,
        /// Intervalo de retratos refeitos depois da gravação.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<String>")]
        snapshots_from: Option<Date>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<String>")]
        snapshots_to: Option<Date>,
    },
    /// Registro de documento de origem (imutável).
    DocumentRegister {
        document_id: i64,
        sha256: String,
        already_existed: bool,
    },
    /// Execução de importador determinístico criando lote em conferência.
    ImportRun {
        batch_id: i64,
        document_id: i64,
        importer: String,
        entries_count: usize,
    },
    /// Abertura de lote vazio para leitura de documento pela IA.
    ImportBatchCreate { batch_id: i64, document_id: i64 },
    /// Acréscimo ou ajuste de lançamentos propostos em um lote em conferência.
    ImportBatchAddEntries {
        batch_id: i64,
        #[serde(default)]
        added_entry_ids: Vec<i64>,
        previous_status: ImportBatchStatus,
        /// Lines answered in `answers`, with the payload each had before.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        answered_entries: Vec<AnsweredImportEntry>,
    },
    /// Confirmação atômica de um lote de importação (desfeito via `audit_undo` -> `reverted`).
    ImportBatchCommit {
        batch_id: i64,
        document_id: i64,
        #[serde(default)]
        created_asset_ids: Vec<i64>,
        #[serde(default)]
        created_entry_ids: Vec<i64>,
        #[serde(default)]
        replaced_opening_entry_ids: Vec<i64>,
        #[serde(default)]
        previous_account_history_since: Vec<(i64, Option<String>)>,
        previous_status: ImportBatchStatus,
        #[serde(default)]
        recorded_divergence: bool,
        /// Pairs this commit wrote to the saved institution map (undone by `audit_undo`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        institution_map_changes: Vec<InstitutionMapChange>,
        /// Keys this commit wrote to the saved asset change map (undone by `audit_undo`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        asset_change_map_changes: Vec<AssetChangeMapChange>,
        /// Investments this commit wrote to the saved investment map (undone by `audit_undo`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        investment_map_changes: Vec<InvestmentMapChange>,
        /// Other batches of a joint commit (`companion_batch_ids`), reverted together.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        companion_batch_ids: Vec<i64>,
        /// `batch_review` alerts this commit resolved, as they were before. Undoing the
        /// commit does not bring them back: a reverted batch is no longer in review.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        resolved_alerts: Vec<AlertRecord>,
    },
    /// Descarte de um lote em conferência antes da confirmação.
    ImportBatchDiscard {
        batch_id: i64,
        previous_status: ImportBatchStatus,
        /// The `batch_review` alert this discard resolved, as it was before; undoing the
        /// discard brings it back.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_alert: Option<AlertRecord>,
    },
    /// Registro de uma nova versão da política de investimentos (`policy_set`).
    PolicySet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        archived_policy_id: Option<i64>,
        after: AllocationPolicyRecord,
    },
    /// Registro ou atualização de fluxo de caixa mensal (`cashflow_record`).
    CashflowRecord {
        created: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<CashflowMonthRecord>,
        after: CashflowMonthRecord,
    },
    /// Registro de uma entrada no diário de decisões (`decision_record`).
    DecisionRecord { created: DecisionRecord },
    /// Criação de um relatório persistido (`report_create`). Um relatório `monthly_close` com
    /// período resolve o alerta de fechamento do mês; um relatório de token `unattended`
    /// enfileira um aviso.
    ReportCreate {
        created: ReportRecord,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_alert: Option<AlertRecord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notification_id: Option<i64>,
    },
    /// Alerta marcado como visto ou dispensado (`alert_ack`).
    AlertAck {
        before: AlertRecord,
        after: AlertRecord,
    },
    /// Alertas criados, atualizados ou resolvidos por uma rotina determinística.
    AlertReconcile {
        routine: String,
        changes: Vec<AlertChangeEntry>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notification_ids: Vec<i64>,
    },
    /// Execução manual de uma rotina (`routine_run`).
    RoutineRun {
        routine: String,
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run_id: Option<i64>,
    },
    /// Criação ou alteração de um cenário de estresse (`stress_scenario_upsert`).
    StressScenarioUpsert {
        created: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<StressScenarioRecord>,
        after: StressScenarioRecord,
    },
    /// Criação ou alteração de uma meta (`goal_upsert`).
    GoalUpsert {
        created: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<Goal>,
        after: Goal,
    },
    /// Registro de um pagamento de DARF (`tax_payment_record`).
    TaxPaymentRecord { payment: TaxPaymentRecord },
    /// Saldo de prejuízo a compensar informado (`tax_carryforward_set`).
    TaxCarryforwardSet {
        created: TaxCarryforwardRecord,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replaced: Option<TaxCarryforwardRecord>,
    },
    /// Criação de um cenário "e se" e da sua cópia (`scenario_create`).
    ScenarioCreate { scenario: ScenarioRecord },
    /// Descarte de um cenário "e se" (`scenario_discard`).
    ScenarioDiscard {
        before: ScenarioRecord,
        after: ScenarioRecord,
    },
    /// Criação de um ponto de restauração do banco.
    RestorePointCreate { name: String },
    /// Investimentos do Open Finance ligados a ativos no mapa de investimentos
    /// (`pluggy_investment_link`).
    PluggyInvestmentLink { changes: Vec<InvestmentMapChange> },
    // The four `Crypto*` variants below come from the removed crypto strategy (phases 10
    // and 11, ADR 0032). They stay only so the audit records already written can still be
    // read. No capability writes them, and `audit_undo` refuses them.
    /// Preferência da estratégia de criptoativos removida (somente histórico).
    CryptoSetting {
        key: String,
        before: Value,
        after: Value,
    },
    /// Decisão do agente da estratégia de criptoativos removida (somente histórico).
    CryptoAgentDecision { run_id: i64, decision_id: i64 },
    /// Execução da estratégia de criptoativos removida (somente histórico).
    CryptoRunStarted { run_id: i64 },
    /// Fato da estratégia de criptoativos removida (somente histórico).
    CryptoFact { reference: String },
    /// Operação inversa executada por `audit_undo`.
    Undo {
        undone_audit_id: i64,
        summary: String,
    },
}
