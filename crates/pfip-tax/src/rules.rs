//! Dated tax rule sets (`docs/dominio/impostos.md`,
//! `docs/roadmap/especificacoes/fase-7-impostos.md`, section 2.1).
//!
//! Every rate, limit and revenue code used by the assessment lives here, as data, with the
//! official source in a comment. A value never appears loose in the code. Changing a rule
//! means adding a rule set; the older ones are never edited, so reassessing a past month
//! gives the same result.
//!
//! All values were checked on 2026-12-09 against the sources cited below.

use std::sync::LazyLock;

use jiff::civil::{Date, date};
use pfip_domain::AssetKind;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::darf::DarfTax;
use crate::period::Month;

/// Rules of the monthly assessment of the Brazilian exchange.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExchangeRules {
    /// Alíquota de ações, ETFs e BDRs em operações comuns, em %.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub common_rate_pct: Decimal,
    /// Alíquota de day trade, em %.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub day_trade_rate_pct: Decimal,
    /// Alíquota de FII e Fiagro, em %.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub fii_rate_pct: Decimal,
    /// Total de vendas de ações no mês até o qual o ganho é isento, em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub stock_exemption_limit: Decimal,
    /// IRRF das operações comuns, em % do valor da venda.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub irrf_common_rate_pct: Decimal,
    /// Valor de IRRF de operações comuns no mês até o qual a retenção é dispensada, em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub irrf_common_waiver: Decimal,
    /// IRRF de day trade, em % do resultado positivo.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub irrf_day_trade_rate_pct: Decimal,
    /// Código de receita do DARF da bolsa.
    pub darf_code: String,
}

/// Rules common to every DARF.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DarfRules {
    /// Valor mínimo de um DARF, em reais. Abaixo dele, o valor soma ao dos períodos seguintes.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub minimum: Decimal,
    /// Em dezembro, o último dia útil do ano não conta para o vencimento.
    pub skip_last_business_day_of_year: bool,
}

/// One bracket of the capital-gain table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GainBracket {
    /// Ganho até o qual a faixa vale, em reais. Nulo na última faixa.
    #[serde(default, with = "rust_decimal::serde::str_option")]
    #[schemars(with = "Option<String>")]
    pub up_to: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub rate_pct: Decimal,
}

/// Rules of crypto assets under Brazilian custody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CryptoRules {
    /// Total de vendas no mês até o qual o ganho é isento, em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub exemption_limit: Decimal,
    /// Faixas de alíquota conforme o ganho.
    pub brackets: Vec<GainBracket>,
    /// Código de receita do DARF de criptoativos.
    pub darf_code: String,
    /// Total de operações no mês acima do qual há informação mensal à Receita, em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub reporting_limit: Decimal,
}

/// Rules of investments held abroad.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ForeignRules {
    /// Alíquota sobre o rendimento líquido do ano, em %.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub rate_pct: Decimal,
}

/// Withholding on dividends above a monthly amount.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DividendWithholding {
    /// Valor pago pela mesma empresa no mês acima do qual há retenção, em reais.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub monthly_threshold: Decimal,
    /// Alíquota retida sobre o total, em %.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub rate_pct: Decimal,
}

/// Rules of income distributions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IncomeRules {
    /// Alíquota retida sobre JCP, em %.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub jcp_rate_pct: Decimal,
    /// Retenção sobre dividendos altos. Nula quando não existe.
    #[serde(default)]
    pub dividend_withholding: Option<DividendWithholding>,
    /// Alíquota retida sobre distribuição de ETF de renda variável, em %.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub etf_distribution_rate_pct: Decimal,
}

/// One row of the regressive fixed-income table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TermRate {
    /// Prazo, em dias corridos, até o qual a alíquota vale. Nulo na última linha.
    #[serde(default)]
    pub up_to_days: Option<i64>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub rate_pct: Decimal,
}

/// How far a "Bens e Direitos" code was confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CodeStatus {
    /// Número confirmado em fonte da Receita.
    Confirmed,
    /// Nome oficial conferido; o número vem só de fonte secundária.
    SecondarySource,
    /// As fontes divergem.
    Divergent,
}

/// Group and code of one kind of asset in "Bens e Direitos".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetCodeRule {
    pub kind: AssetKind,
    /// Símbolo a que a linha se restringe (`BTC`). Nulo: vale para o tipo todo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    pub group: String,
    pub code: String,
    pub status: CodeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A point the research did not confirm in a primary source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnverifiedItem {
    /// Identificador estável do item (`bdr_dividends`).
    pub key: String,
    /// Questão em aberto correspondente (`Q-70`).
    pub question: String,
    pub text: String,
}

/// One dated set of tax rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaxRuleSet {
    pub id: String,
    #[schemars(with = "String")]
    pub valid_from: Date,
    /// Último dia de vigência. Nulo no conjunto em vigor.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub valid_to: Option<Date>,
    /// Data em que os valores foram conferidos nas fontes.
    #[schemars(with = "String")]
    pub verified_on: Date,
    /// Último ano-calendário para o qual o conjunto foi conferido.
    pub verified_through: i16,
    pub exchange: ExchangeRules,
    pub darf: DarfRules,
    pub crypto: CryptoRules,
    pub foreign: ForeignRules,
    pub income: IncomeRules,
    /// Tabela regressiva da renda fixa.
    pub fixed_income: Vec<TermRate>,
    /// Prazo, em dias corridos, abaixo do qual o resgate de renda fixa também paga IOF.
    pub fixed_income_iof_days: i64,
    /// Ano do programa da declaração de que vêm os códigos de Bens e Direitos.
    pub asset_codes_program_year: i16,
    pub asset_codes: Vec<AssetCodeRule>,
    /// Pontos sem confirmação em fonte primária: o resultado afetado sai "a conferir".
    pub unverified: Vec<UnverifiedItem>,
    pub sources: Vec<String>,
}

impl TaxRuleSet {
    /// Fixed-income rate for an application held for `days` calendar days.
    pub fn fixed_income_rate_pct(&self, days: i64) -> Decimal {
        self.fixed_income
            .iter()
            .find(|row| row.up_to_days.is_none_or(|limit| days <= limit))
            .or(self.fixed_income.last())
            .map(|row| row.rate_pct)
            .unwrap_or(Decimal::ZERO)
    }

    /// The first bracket of the crypto capital-gain table.
    pub fn crypto_first_bracket(&self) -> Option<&GainBracket> {
        self.crypto.brackets.first()
    }

    /// The unverified item with this key, if the rule set carries it.
    pub fn unverified_item(&self, key: &str) -> Option<&UnverifiedItem> {
        self.unverified.iter().find(|item| item.key == key)
    }

    /// The revenue code this rule set uses for a tax.
    pub fn darf_code(&self, tax: DarfTax) -> &str {
        match tax {
            DarfTax::Exchange => &self.exchange.darf_code,
            DarfTax::Crypto => &self.crypto.darf_code,
        }
    }
}

/// Key of the unverified item about FII and Fiagro sharing one loss balance.
pub const UNVERIFIED_FII_FIAGRO_LOSS: &str = "fii_fiagro_loss";
/// Key of the unverified item about dividends of BDRs.
pub const UNVERIFIED_BDR_DIVIDENDS: &str = "bdr_dividends";
/// Key of the unverified item about securities lending.
pub const UNVERIFIED_STOCK_LENDING: &str = "stock_lending";
/// Key of the unverified item about balance-tracked trading accounts.
pub const UNVERIFIED_TRADING_BALANCE: &str = "trading_balance";

fn pct(text: &str) -> Decimal {
    Decimal::from_str_exact(text).expect("rule value is a valid decimal")
}

fn code(
    kind: AssetKind,
    symbol: Option<&str>,
    group: &str,
    code: &str,
    status: CodeStatus,
    note: Option<&str>,
) -> AssetCodeRule {
    AssetCodeRule {
        kind,
        symbol: symbol.map(str::to_string),
        group: group.to_string(),
        code: code.to_string(),
        status,
        note: note.map(str::to_string),
    }
}

/// "Bens e Direitos" codes of the IRPF 2026 program. Only the cash, crypto and VGBL numbers
/// were confirmed at the Receita Federal ("Perguntas e Respostas IRPF 2026"); the others
/// come from secondary guides.
fn asset_codes_2026() -> Vec<AssetCodeRule> {
    use AssetKind::*;
    use CodeStatus::*;
    let foreign_share_note = "Guias indicam 03/01; o manual da Receita manda participação não controlada no exterior para 04/99.";
    vec![
        code(
            Cash,
            None,
            "06",
            "01",
            Confirmed,
            Some("Saldo no exterior pela PTAX de venda de 31 de dezembro."),
        ),
        code(Crypto, Some("BTC"), "08", "01", Confirmed, None),
        code(Crypto, None, "08", "02", Confirmed, None),
        code(Stablecoin, None, "08", "03", Confirmed, None),
        code(
            Pension,
            None,
            "99",
            "06",
            Confirmed,
            Some("Só VGBL, pelo valor dos prêmios pagos. PGBL não entra em Bens e Direitos."),
        ),
        code(StockBr, None, "03", "01", SecondarySource, None),
        code(Treasury, None, "04", "02", SecondarySource, None),
        code(BankBond, None, "04", "02", SecondarySource, None),
        code(CorporateBond, None, "04", "02", SecondarySource, None),
        code(
            ExemptBond,
            None,
            "04",
            "03",
            SecondarySource,
            Some("Poupança usa 04/01."),
        ),
        code(Bdr, None, "04", "04", SecondarySource, None),
        code(
            Fund,
            None,
            "07",
            "01",
            SecondarySource,
            Some("Fundo de ações usa 07/04; o cadastro não distingue os dois."),
        ),
        code(Fiagro, None, "07", "02", SecondarySource, None),
        code(Fii, None, "07", "03", SecondarySource, None),
        code(EtfBr, None, "07", "06", SecondarySource, None),
        code(EtfFixedIncomeBr, None, "07", "08", SecondarySource, None),
        code(EtfForeign, None, "07", "99", SecondarySource, None),
        code(
            StockForeign,
            None,
            "04",
            "99",
            Divergent,
            Some(foreign_share_note),
        ),
        code(Reit, None, "04", "99", Divergent, Some(foreign_share_note)),
    ]
}

fn unverified_items() -> Vec<UnverifiedItem> {
    let item = |key: &str, question: &str, text: &str| UnverifiedItem {
        key: key.to_string(),
        question: question.to_string(),
        text: text.to_string(),
    };
    vec![
        item(
            UNVERIFIED_BDR_DIVIDENDS,
            "Q-70",
            "Tributação dos dividendos de BDR: as fontes da Receita não citam BDR e as fontes secundárias divergem.",
        ),
        item(
            UNVERIFIED_FII_FIAGRO_LOSS,
            "Q-71",
            "Prejuízo de FII compensado com ganho de Fiagro, e o contrário: o programa da Receita usa um grupo só, mas a norma fala em fundo da mesma espécie.",
        ),
        item(
            UNVERIFIED_TRADING_BALANCE,
            "Q-76",
            "Tratamento do resultado de contas de negociação acompanhadas por saldo: nenhuma orientação oficial encontrada.",
        ),
        item(
            UNVERIFIED_STOCK_LENDING,
            "Q-81",
            "Remuneração do aluguel de ações: a lei em que a regra se apoiava foi revogada em 2025 e a regra nova não foi conferida.",
        ),
    ]
}

fn sources() -> Vec<String> {
    [
        "Lei 11.033/2004, arts. 1º, 2º e 3º (bolsa, renda fixa, isenção de ações, IRRF)",
        "Lei 8.668/1993, arts. 18 e 20-D (FII e Fiagro)",
        "Lei 9.959/2000, art. 8º (day trade)",
        "IN RFB 1.585/2015, arts. 27, 37, 56 a 59, 63 e 65",
        "Lei 9.430/1996, art. 68 (DARF mínimo)",
        "Lei 9.069/1995, art. 1º, § 5º (frações de centavo)",
        "Resolução CMN 4.880/2020, art. 3º; ADE Corat 18/2024 e 28/2025 (vencimento em dezembro)",
        "Lei 9.250/1995, arts. 6º-A e 22 (dividendos, isenção de criptoativos)",
        "Lei 8.981/1995, art. 21 (faixas do ganho de capital)",
        "Solução de Consulta Cosit 214/2021",
        "ADE Codar 16/2026 (código 1897)",
        "IN RFB 1.888/2019, art. 6º; IN RFB 2.291/2025, arts. 5º e 19 (informação mensal de criptoativos)",
        "Lei 14.754/2023, arts. 2º a 4º, 9º, 15, 17 e 24; IN RFB 2.180/2024, arts. 9º a 12 e 57 (exterior, ETFs)",
        "Lei 9.249/1995, art. 9º, com a Lei Complementar 224/2025 (JCP)",
        "Decreto 6.306/2007, art. 32 (IOF em resgates de renda fixa com menos de 30 dias)",
        "Lei 15.270/2025 (retenção sobre dividendos)",
        "Receita Federal, Perguntas e Respostas IRPF 2026",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// The rule set in force from 2024-01-01 to 2025-12-31; the later ones are edits of it.
fn base_2024() -> TaxRuleSet {
    TaxRuleSet {
        id: "br-2024-01".to_string(),
        valid_from: date(2024, 1, 1),
        valid_to: Some(date(2025, 12, 31)),
        verified_on: date(2026, 12, 9),
        verified_through: 2026,
        exchange: ExchangeRules {
            // Lei 11.033/2004, art. 2º, II; IN RFB 1.585/2015, arts. 56 e 57.
            common_rate_pct: pct("15"),
            // Lei 11.033/2004, art. 2º, I; IN RFB 1.585/2015, art. 65.
            day_trade_rate_pct: pct("20"),
            // Lei 8.668/1993, arts. 18, II, e 20-D, II; IN RFB 1.585/2015, art. 37.
            fii_rate_pct: pct("20"),
            // Lei 11.033/2004, art. 3º, I; IN RFB 1.585/2015, art. 59.
            stock_exemption_limit: pct("20000"),
            // Lei 11.033/2004, art. 2º, §§ 1º, 4º e 5º; IN RFB 1.585/2015, art. 63.
            irrf_common_rate_pct: pct("0.005"),
            irrf_common_waiver: pct("1.00"),
            // IN RFB 1.585/2015, art. 65.
            irrf_day_trade_rate_pct: pct("1"),
            // IN RFB 1.585/2015, art. 56, § 5º.
            darf_code: "6015".to_string(),
        },
        darf: DarfRules {
            // Lei 9.430/1996, art. 68.
            minimum: pct("10.00"),
            // Resolução CMN 4.880/2020, art. 3º; Agenda Tributária de dezembro de 2024 e 2025.
            skip_last_business_day_of_year: true,
        },
        crypto: CryptoRules {
            // Lei 9.250/1995, art. 22; Solução de Consulta Cosit 214/2021.
            exemption_limit: pct("35000"),
            // Lei 8.981/1995, art. 21.
            brackets: vec![
                GainBracket {
                    up_to: Some(pct("5000000")),
                    rate_pct: pct("15"),
                },
                GainBracket {
                    up_to: Some(pct("10000000")),
                    rate_pct: pct("17.5"),
                },
                GainBracket {
                    up_to: Some(pct("30000000")),
                    rate_pct: pct("20"),
                },
                GainBracket {
                    up_to: None,
                    rate_pct: pct("22.5"),
                },
            ],
            darf_code: "4600".to_string(),
            // IN RFB 1.888/2019, art. 6º.
            reporting_limit: pct("30000"),
        },
        foreign: ForeignRules {
            // Lei 14.754/2023, art. 2º.
            rate_pct: pct("15"),
        },
        income: IncomeRules {
            // Lei 9.249/1995, art. 9º, § 2º, na redação anterior à LC 224/2025.
            jcp_rate_pct: pct("15"),
            dividend_withholding: None,
            // Lei 14.754/2023, art. 24.
            etf_distribution_rate_pct: pct("15"),
        },
        // Lei 11.033/2004, art. 1º.
        fixed_income: vec![
            TermRate {
                up_to_days: Some(180),
                rate_pct: pct("22.5"),
            },
            TermRate {
                up_to_days: Some(360),
                rate_pct: pct("20"),
            },
            TermRate {
                up_to_days: Some(720),
                rate_pct: pct("17.5"),
            },
            TermRate {
                up_to_days: None,
                rate_pct: pct("15"),
            },
        ],
        // Decreto 6.306/2007, art. 32, § 1º, e tabela anexa: IOF regressivo até o 29º dia.
        fixed_income_iof_days: 30,
        asset_codes_program_year: 2026,
        asset_codes: asset_codes_2026(),
        unverified: unverified_items(),
        sources: sources(),
    }
}

static RULE_SETS: LazyLock<Vec<TaxRuleSet>> = LazyLock::new(|| {
    let first = base_2024();

    // 2026-01-01: JCP at 17.5% (Lei 9.249/1995, art. 9º, §§ 2º e 3º, with LC 224/2025) and
    // 10% withheld on dividends above R$ 50,000.00 a month from the same company
    // (Lei 9.250/1995, art. 6º-A, added by Lei 15.270/2025).
    let mut january_2026 = first.clone();
    january_2026.id = "br-2026-01".to_string();
    january_2026.valid_from = date(2026, 1, 1);
    january_2026.valid_to = Some(date(2026, 2, 28));
    january_2026.income.jcp_rate_pct = pct("17.5");
    january_2026.income.dividend_withholding = Some(DividendWithholding {
        monthly_threshold: pct("50000"),
        rate_pct: pct("10"),
    });

    // 2026-03-01: crypto DARFs use revenue code 1897 for due dates from 2026-04-29
    // (ADE Codar 16/2026). March is the first period due after that date.
    let mut march_2026 = january_2026.clone();
    march_2026.id = "br-2026-03".to_string();
    march_2026.valid_from = date(2026, 3, 1);
    march_2026.valid_to = Some(date(2026, 6, 30));
    march_2026.crypto.darf_code = "1897".to_string();

    // 2026-07-01: monthly crypto reporting above R$ 35,000.00 (IN RFB 2.291/2025,
    // arts. 5º e 19).
    let mut july_2026 = march_2026.clone();
    july_2026.id = "br-2026-07".to_string();
    july_2026.valid_from = date(2026, 7, 1);
    july_2026.valid_to = None;
    july_2026.crypto.reporting_limit = pct("35000");

    vec![first, january_2026, march_2026, july_2026]
});

/// Every tax rule set, oldest first.
pub fn tax_rule_sets() -> &'static [TaxRuleSet] {
    &RULE_SETS
}

/// First day covered by a rule set.
pub fn first_rules_date() -> Date {
    RULE_SETS[0].valid_from
}

/// The rule set in force on `on`. `None` before the first one. After the last verified
/// year the newest set still answers: the caller marks the result `rules_not_reverified`.
pub fn tax_rules_for(on: Date) -> Option<&'static TaxRuleSet> {
    RULE_SETS.iter().rev().find(|r| r.valid_from <= on)
}

/// The rule set of a month: the one in force on its last day.
pub fn tax_rules_for_month(month: Month) -> Option<&'static TaxRuleSet> {
    tax_rules_for(month.last_day())
}

/// The rule set of a year: the one in force on December 31.
pub fn tax_rules_for_year(year: i16) -> Option<&'static TaxRuleSet> {
    tax_rules_for(date(year, 12, 31))
}

/// The tax a revenue code pays, when some rule set knows the code.
pub fn tax_of_revenue_code(code: &str) -> Option<DarfTax> {
    RULE_SETS.iter().find_map(|set| {
        [DarfTax::Exchange, DarfTax::Crypto]
            .into_iter()
            .find(|tax| set.darf_code(*tax) == code)
    })
}

/// Every revenue code some rule set knows, oldest first.
pub fn known_revenue_codes() -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    for set in RULE_SETS.iter() {
        for tax in [DarfTax::Exchange, DarfTax::Crypto] {
            let code = set.darf_code(tax);
            if !codes.iter().any(|known| known == code) {
                codes.push(code.to_string());
            }
        }
    }
    codes
}
