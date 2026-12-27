use jiff::civil::Date;
use pfip_domain::{
    AdjustmentIssue, DataQualityInput, QualityIssue, SuspectPriceIssue, build_data_quality_report,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::capabilities::common::evaluate_as_of;
use crate::capabilities::import::{ImportDivergenceIssue, load_unresolved_divergences};
use crate::capability::{Capability, Level, Toolset};
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::StoreRead;

// ============================================================================
// 23. data_quality_get
// ============================================================================

/// Parâmetros para consultar o diagnóstico consolidado de qualidade dos dados.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DataQualityGetInput {
    /// Data civil de referência (`AAAA-MM-DD`); padrão: hoje em `America/Sao_Paulo`.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Relatório consolidado de qualidade dos dados na data de referência.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DataQualityGetOutput {
    /// Data civil de referência do diagnóstico (`AAAA-MM-DD`).
    #[schemars(with = "String")]
    pub as_of: Date,
    /// Data do dado mais antigo usado nas posições avaliadas, quando houver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub oldest_data: Option<Date>,
    /// Posições sem cotação/valor disponível e contas ativas sem posições avaliadas.
    pub missing_prices: Vec<QualityIssue>,
    /// Posições cujo dado de avaliação ultrapassou o prazo de atualização do tipo de ativo.
    pub stale_valuations: Vec<QualityIssue>,
    /// Contas ativas em modo `ledger` sem data confirmada de histórico completo até `as_of`.
    pub incomplete_history: Vec<QualityIssue>,
    /// Cotações de mercado marcadas como suspeitas (variação anormal).
    pub suspect_prices: Vec<SuspectPriceIssue>,
    /// Lançamentos do tipo `adjustment` ativos até `as_of` para conferência.
    pub unexplained_adjustments: Vec<AdjustmentIssue>,
    /// Divergências de conferência de posição aceitas com `allow_mismatch` em lotes confirmados.
    #[serde(default)]
    pub import_divergences: Vec<ImportDivergenceIssue>,
    /// Quantidade total de pendências somadas nas listas de diagnóstico.
    pub total_issues: usize,
}

pub struct DataQualityGet;

impl Capability for DataQualityGet {
    const NAME: &'static str = "data_quality_get";
    const TITLE: &'static str = "Qualidade dos dados";
    const DESCRIPTION: &'static str = "Lista posições sem cotação ou valor declarado, valores declarados vencidos, contas em modo ledger com histórico incompleto, cotações marcadas como suspeitas e lançamentos de ajuste manual até a data de referência (`as_of`). Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 1;
    const HTTP: bool = true;

    type Input = DataQualityGetInput;
    type Output = DataQualityGetOutput;

    fn call_options(input: &Self::Input) -> CallOptions {
        CallOptions {
            as_of: input.as_of,
            ..CallOptions::default()
        }
    }

    fn run_read(
        ctx: &Ctx,
        store: &dyn StoreRead,
        _input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let as_of = ctx.effective_as_of();
        let evaluated = evaluate_as_of(store, as_of)?;
        let report = build_data_quality_report(&DataQualityInput {
            as_of,
            evaluations: &evaluated.evaluations,
            accounts: &evaluated.maps.accounts,
            assets: &evaluated.maps.assets,
            prices: &evaluated.prices,
            entries: &evaluated.entries,
        });

        let import_divergences = load_unresolved_divergences(store)?;
        let total_issues = report.total_issues + import_divergences.len();

        Ok(DataQualityGetOutput {
            as_of: report.as_of,
            oldest_data: report.oldest_data,
            missing_prices: report.missing_prices,
            stale_valuations: report.stale_valuations,
            incomplete_history: report.incomplete_history,
            suspect_prices: report.suspect_prices,
            unexplained_adjustments: report.unexplained_adjustments,
            import_divergences,
            total_issues,
        })
    }
}
