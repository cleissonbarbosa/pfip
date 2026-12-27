//! Risk attributes, exposure, concentration, FGC coverage and liquidity
//! (`docs/dominio/risco.md`, Phase 6).
//!
//! Every function here is deterministic and works on already valued positions
//! ([`RiskPosition`]). Values keep full precision; rounding happens at output.

use std::collections::{BTreeMap, BTreeSet};

use jiff::ToSpan;
use jiff::civil::Date;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::account::{Account, Jurisdiction};
use crate::asset::{Asset, AssetKind, ValuationMethod};
use crate::error::DomainError;
use crate::institution::{Institution, InstitutionKind};
use crate::networth::Scope;
use crate::rules::fgc::FgcRuleSet;

/// Country of positions that have none (crypto, stablecoins).
pub const COUNTRY_NONE: &str = "none";
/// Country of foreign assets whose country was not given.
pub const COUNTRY_FOREIGN_UNSPECIFIED: &str = "foreign";
/// Exposure currency of crypto assets.
pub const CURRENCY_CRYPTO: &str = "crypto";
/// Issuer of every `treasury` title.
pub const TREASURY_ISSUER: &str = "Tesouro Nacional";

/// Exempt-bond products covered by the FGC (`docs/dominio/risco.md`).
const FGC_EXEMPT_PRODUCTS: [&str; 5] = ["lci", "lca", "lcd", "lh", "li"];

// ---------------------------------------------------------------------------
// Attribute enums
// ---------------------------------------------------------------------------

/// What drives the return of a position.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub enum Indexer {
    #[serde(rename = "post")]
    PostFixed,
    #[serde(rename = "pre")]
    PreFixed,
    #[serde(rename = "inflation")]
    Inflation,
    #[serde(rename = "fx")]
    Fx,
    #[serde(rename = "equity")]
    Equity,
    #[serde(rename = "crypto")]
    Crypto,
    #[serde(rename = "goods")]
    Goods,
    #[serde(rename = "other")]
    Other,
}

impl Indexer {
    pub const ALL: [Self; 8] = [
        Self::PostFixed,
        Self::PreFixed,
        Self::Inflation,
        Self::Fx,
        Self::Equity,
        Self::Crypto,
        Self::Goods,
        Self::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PostFixed => "post",
            Self::PreFixed => "pre",
            Self::Inflation => "inflation",
            Self::Fx => "fx",
            Self::Equity => "equity",
            Self::Crypto => "crypto",
            Self::Goods => "goods",
            Self::Other => "other",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PostFixed => "Pós-fixado",
            Self::PreFixed => "Prefixado",
            Self::Inflation => "Inflação",
            Self::Fx => "Câmbio",
            Self::Equity => "Renda variável",
            Self::Crypto => "Cripto",
            Self::Goods => "Bens",
            Self::Other => "Outros",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|i| i.as_str() == value)
    }
}

/// How fast a position turns into cash, in increasing order of delay.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LiquidityBand {
    Immediate,
    Days,
    Month,
    AtMaturity,
    Restricted,
    Illiquid,
}

impl LiquidityBand {
    pub const ALL: [Self; 6] = [
        Self::Immediate,
        Self::Days,
        Self::Month,
        Self::AtMaturity,
        Self::Restricted,
        Self::Illiquid,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Immediate => "immediate",
            Self::Days => "days",
            Self::Month => "month",
            Self::AtMaturity => "at_maturity",
            Self::Restricted => "restricted",
            Self::Illiquid => "illiquid",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Immediate => "Imediata",
            Self::Days => "Em poucos dias",
            Self::Month => "Em até um mês",
            Self::AtMaturity => "No vencimento",
            Self::Restricted => "Restrita",
            Self::Illiquid => "Ilíquida",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.as_str() == value)
    }
}

/// Which stress shock moves a position.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StressFactor {
    EquityBr,
    RealEstateFunds,
    EquityForeign,
    Crypto,
    Property,
    InterestRate,
}

impl StressFactor {
    pub const ALL: [Self; 6] = [
        Self::EquityBr,
        Self::RealEstateFunds,
        Self::EquityForeign,
        Self::Crypto,
        Self::Property,
        Self::InterestRate,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::EquityBr => "equity_br",
            Self::RealEstateFunds => "real_estate_funds",
            Self::EquityForeign => "equity_foreign",
            Self::Crypto => "crypto",
            Self::Property => "property",
            Self::InterestRate => "interest_rate",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == value)
    }
}

// ---------------------------------------------------------------------------
// Overrides (`asset.risk`)
// ---------------------------------------------------------------------------

/// Per-asset overrides of the kind rules, stored as JSON in `asset.risk`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RiskOverrides {
    pub exposure_currency: Option<String>,
    pub country: Option<String>,
    pub issuer: Option<String>,
    pub issuer_group: Option<String>,
    pub indexer: Option<Indexer>,
    pub liquidity: Option<LiquidityBand>,
    pub fgc_covered: Option<bool>,
    /// `Some(None)` is the explicit "none" (no stress factor).
    pub stress_factor: Option<Option<StressFactor>>,
}

const OVERRIDE_KEYS: [&str; 8] = [
    "exposure_currency",
    "country",
    "issuer",
    "issuer_group",
    "indexer",
    "liquidity",
    "fgc_covered",
    "stress_factor",
];

impl RiskOverrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Canonical JSON for storage (only the keys that were given).
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        if let Some(v) = &self.exposure_currency {
            map.insert("exposure_currency".into(), json!(v));
        }
        if let Some(v) = &self.country {
            map.insert("country".into(), json!(v));
        }
        if let Some(v) = &self.issuer {
            map.insert("issuer".into(), json!(v));
        }
        if let Some(v) = &self.issuer_group {
            map.insert("issuer_group".into(), json!(v));
        }
        if let Some(v) = self.indexer {
            map.insert("indexer".into(), json!(v.as_str()));
        }
        if let Some(v) = self.liquidity {
            map.insert("liquidity".into(), json!(v.as_str()));
        }
        if let Some(v) = self.fgc_covered {
            map.insert("fgc_covered".into(), json!(v));
        }
        if let Some(v) = self.stress_factor {
            map.insert(
                "stress_factor".into(),
                json!(v.map_or("none", StressFactor::as_str)),
            );
        }
        Value::Object(map)
    }

    fn given(&self) -> [(&'static str, bool); 8] {
        [
            ("exposure_currency", self.exposure_currency.is_some()),
            ("country", self.country.is_some()),
            ("issuer", self.issuer.is_some()),
            ("issuer_group", self.issuer_group.is_some()),
            ("indexer", self.indexer.is_some()),
            ("liquidity", self.liquidity.is_some()),
            ("fgc_covered", self.fgc_covered.is_some()),
            ("stress_factor", self.stress_factor.is_some()),
        ]
    }
}

fn risk_error(field: &str, message: impl Into<String>, hint: impl Into<String>) -> DomainError {
    DomainError::validation(format!("risk.{field}"), message, hint)
}

fn text_field(key: &str, value: &Value) -> Result<String, DomainError> {
    let text = value.as_str().map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Err(risk_error(
            key,
            format!("O campo '{key}' precisa ser um texto não vazio."),
            "Informe o valor como texto, ou retire o campo para voltar à regra do tipo.",
        ));
    }
    Ok(text.to_string())
}

/// Parses and validates `asset.risk`. `null` and `{}` mean no override.
pub fn parse_risk_overrides(value: &Value) -> Result<RiskOverrides, DomainError> {
    let map = match value {
        Value::Null => return Ok(RiskOverrides::default()),
        Value::Object(map) => map,
        _ => {
            return Err(DomainError::validation(
                "risk",
                "Os ajustes de risco precisam ser um objeto.",
                "Use, por exemplo, {\"country\": \"US\"}.",
            ));
        }
    };
    let mut out = RiskOverrides::default();
    for (key, raw) in map {
        match key.as_str() {
            "exposure_currency" => {
                let text = text_field(key, raw)?;
                let valid = text == CURRENCY_CRYPTO
                    || (text.len() == 3 && text.chars().all(|c| c.is_ascii_alphabetic()));
                if !valid {
                    return Err(risk_error(
                        key,
                        format!("Moeda de exposição inválida: '{text}'."),
                        "Use um código de moeda de três letras, como USD, ou crypto.",
                    ));
                }
                out.exposure_currency = Some(if text == CURRENCY_CRYPTO {
                    text
                } else {
                    text.to_ascii_uppercase()
                });
            }
            "country" => {
                let text = text_field(key, raw)?;
                if text.len() != 2 || !text.chars().all(|c| c.is_ascii_alphabetic()) {
                    return Err(risk_error(
                        key,
                        format!("País inválido: '{text}'."),
                        "Use o código de duas letras do país, como BR ou US.",
                    ));
                }
                out.country = Some(text.to_ascii_uppercase());
            }
            "issuer" => out.issuer = Some(text_field(key, raw)?),
            "issuer_group" => out.issuer_group = Some(text_field(key, raw)?),
            "indexer" => {
                let text = text_field(key, raw)?;
                out.indexer = Some(Indexer::parse(&text).ok_or_else(|| {
                    risk_error(
                        key,
                        format!("Indexador inválido: '{text}'."),
                        "Use post, pre, inflation, fx, equity, crypto, goods ou other.",
                    )
                })?);
            }
            "liquidity" => {
                let text = text_field(key, raw)?;
                out.liquidity = Some(LiquidityBand::parse(&text).ok_or_else(|| {
                    risk_error(
                        key,
                        format!("Faixa de liquidez inválida: '{text}'."),
                        "Use immediate, days, month, at_maturity, restricted ou illiquid.",
                    )
                })?);
            }
            "fgc_covered" => {
                out.fgc_covered = Some(raw.as_bool().ok_or_else(|| {
                    risk_error(
                        key,
                        "O campo 'fgc_covered' precisa ser verdadeiro ou falso.",
                        "Use true ou false.",
                    )
                })?);
            }
            "stress_factor" => {
                let text = text_field(key, raw)?;
                out.stress_factor = Some(if text == "none" {
                    None
                } else {
                    Some(StressFactor::parse(&text).ok_or_else(|| {
                        risk_error(
                            key,
                            format!("Fator de estresse inválido: '{text}'."),
                            "Use equity_br, real_estate_funds, equity_foreign, crypto, property, interest_rate ou none.",
                        )
                    })?)
                });
            }
            other => {
                return Err(risk_error(
                    other,
                    format!("Ajuste de risco desconhecido: '{other}'."),
                    format!("Os ajustes aceitos são: {}.", OVERRIDE_KEYS.join(", ")),
                ));
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Attributes
// ---------------------------------------------------------------------------

/// The risk attributes of one position, after the kind rules and the overrides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RiskAttributes {
    pub exposure_currency: String,
    pub country: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer_group: Option<String>,
    pub indexer: Indexer,
    pub liquidity: LiquidityBand,
    pub fgc_covered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stress_factor: Option<StressFactor>,
    /// Attributes that came from an override.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub adjusted: BTreeSet<String>,
    /// Terms missing for a rule (`issuer`, `product`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incomplete: Vec<String>,
}

fn term_text(asset: &Asset, key: &str) -> Option<String> {
    asset
        .terms
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn indexer_from_terms(asset: &Asset) -> Option<Indexer> {
    match term_text(asset, "indexer")?.to_ascii_uppercase().as_str() {
        "CDI" | "CDI_PLUS" | "SELIC" => Some(Indexer::PostFixed),
        "IPCA_PLUS" => Some(Indexer::Inflation),
        "PRE" => Some(Indexer::PreFixed),
        _ => None,
    }
}

fn treasury_indexer(asset: &Asset) -> Indexer {
    let text = name_key(&format!(
        "{} {}",
        asset.name,
        asset.symbol.as_deref().unwrap_or_default()
    ));
    if text.contains("selic") {
        Indexer::PostFixed
    } else if text.contains("prefixado") {
        Indexer::PreFixed
    } else if text.contains("ipca") || text.contains("renda+") || text.contains("educa+") {
        Indexer::Inflation
    } else {
        Indexer::Other
    }
}

/// Derives the risk attributes of `asset` held in `account` (`docs/dominio/risco.md`).
pub fn derive_risk_attributes(
    asset: &Asset,
    account: &Account,
    institution: Option<&Institution>,
    overrides: &RiskOverrides,
) -> RiskAttributes {
    use AssetKind as K;
    let kind = asset.kind;
    let mut incomplete = Vec::new();

    let exposure_currency = match kind {
        K::Bdr => "USD".to_string(),
        K::Crypto => CURRENCY_CRYPTO.to_string(),
        _ => asset.currency.as_str().to_string(),
    };

    let country = match kind {
        K::Crypto | K::Stablecoin => COUNTRY_NONE.to_string(),
        K::StockForeign | K::EtfForeign | K::Reit | K::Bdr => {
            COUNTRY_FOREIGN_UNSPECIFIED.to_string()
        }
        K::Cash => match institution {
            Some(inst) if inst.country.trim().len() == 2 => inst.country.trim().to_uppercase(),
            _ if account.jurisdiction == Jurisdiction::Foreign => {
                COUNTRY_FOREIGN_UNSPECIFIED.to_string()
            }
            _ => "BR".to_string(),
        },
        _ => "BR".to_string(),
    };

    let institution_name = institution.map(|i| i.name.trim().to_string());
    let issuer = match kind {
        K::BankBond | K::ExemptBond | K::CorporateBond => {
            let issuer = term_text(asset, "issuer");
            if issuer.is_none() {
                incomplete.push("issuer".to_string());
            }
            issuer
        }
        K::Treasury => Some(TREASURY_ISSUER.to_string()),
        K::StockBr => Some(match asset.symbol.as_deref().map(str::trim) {
            Some(symbol) if !symbol.is_empty() => {
                symbol.chars().take(4).collect::<String>().to_uppercase()
            }
            _ => asset.name.trim().to_string(),
        }),
        K::Cash | K::Pension | K::Fgts | K::TradingBalance => institution_name,
        K::Crypto | K::RealEstate | K::Vehicle => None,
        _ => Some(asset.name.trim().to_string()),
    };

    let indexer = match kind {
        K::BankBond | K::ExemptBond | K::CorporateBond => {
            indexer_from_terms(asset).unwrap_or(Indexer::Other)
        }
        K::Treasury => indexer_from_terms(asset).unwrap_or_else(|| treasury_indexer(asset)),
        K::Cash if asset.currency.as_str() == "BRL" => Indexer::PostFixed,
        K::Cash | K::Stablecoin => Indexer::Fx,
        K::StockBr
        | K::Fii
        | K::Fiagro
        | K::EtfBr
        | K::Bdr
        | K::StockForeign
        | K::EtfForeign
        | K::Reit => Indexer::Equity,
        K::Crypto => Indexer::Crypto,
        K::RealEstate | K::Vehicle => Indexer::Goods,
        K::Fund | K::EtfFixedIncomeBr | K::Pension | K::Fgts | K::TradingBalance => Indexer::Other,
    };

    let liquidity = match kind {
        K::Cash => LiquidityBand::Immediate,
        K::BankBond => {
            if asset.terms.get("daily_liquidity").and_then(Value::as_bool) == Some(true) {
                LiquidityBand::Immediate
            } else {
                LiquidityBand::AtMaturity
            }
        }
        K::ExemptBond | K::CorporateBond => LiquidityBand::AtMaturity,
        K::Fund => LiquidityBand::Month,
        K::Pension | K::Fgts => LiquidityBand::Restricted,
        K::RealEstate | K::Vehicle => LiquidityBand::Illiquid,
        _ => LiquidityBand::Days,
    };

    let fgc_covered = match kind {
        K::BankBond => true,
        K::ExemptBond => match term_text(asset, "product") {
            Some(product) => FGC_EXEMPT_PRODUCTS.contains(&product.to_lowercase().as_str()),
            None => {
                incomplete.push("product".to_string());
                false
            }
        },
        K::Cash => institution.is_some_and(|i| i.kind == InstitutionKind::Bank),
        _ => false,
    };

    let mut attrs = RiskAttributes {
        exposure_currency,
        country,
        issuer_group: issuer.clone(),
        issuer,
        indexer,
        liquidity,
        fgc_covered,
        stress_factor: None,
        adjusted: BTreeSet::new(),
        incomplete,
    };

    // Overrides replace the kind rules, one attribute at a time.
    for (name, given) in overrides.given() {
        if given {
            attrs.adjusted.insert(name.to_string());
        }
    }
    if let Some(v) = &overrides.exposure_currency {
        attrs.exposure_currency = v.clone();
    }
    if let Some(v) = &overrides.country {
        attrs.country = v.clone();
    }
    if let Some(v) = &overrides.issuer {
        attrs.issuer = Some(v.clone());
        attrs.issuer_group = Some(v.clone());
        attrs.incomplete.retain(|m| m != "issuer");
    }
    if let Some(v) = &overrides.issuer_group {
        attrs.issuer_group = Some(v.clone());
    }
    if let Some(v) = overrides.indexer {
        attrs.indexer = v;
    }
    if let Some(v) = overrides.liquidity {
        attrs.liquidity = v;
    }
    if let Some(v) = overrides.fgc_covered {
        attrs.fgc_covered = v;
        attrs.incomplete.retain(|m| m != "product");
    }

    attrs.stress_factor = match overrides.stress_factor {
        Some(v) => v,
        None => match kind {
            K::StockBr | K::EtfBr => Some(StressFactor::EquityBr),
            K::Fii | K::Fiagro => Some(StressFactor::RealEstateFunds),
            K::StockForeign | K::EtfForeign | K::Reit | K::Bdr => Some(StressFactor::EquityForeign),
            K::Crypto => Some(StressFactor::Crypto),
            K::RealEstate => Some(StressFactor::Property),
            K::Treasury if matches!(attrs.indexer, Indexer::PreFixed | Indexer::Inflation) => {
                Some(StressFactor::InterestRate)
            }
            _ => None,
        },
    };
    attrs
}

/// Comparison key for names: trimmed, lower case, without accents, single spaces.
pub fn name_key(text: &str) -> String {
    let folded: String = text
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        })
        .collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Portuguese label of an asset kind (same as the dashboard's).
pub fn asset_kind_label(kind: AssetKind) -> &'static str {
    use AssetKind as K;
    match kind {
        K::StockBr => "Ação Brasil",
        K::EtfBr => "ETF Brasil",
        K::Fii => "FII",
        K::Fiagro => "Fiagro",
        K::Bdr => "BDR",
        K::StockForeign => "Ação exterior",
        K::EtfForeign => "ETF exterior",
        K::Reit => "REIT",
        K::Treasury => "Tesouro Direto",
        K::BankBond => "CDB / RDB",
        K::ExemptBond => "LCI / LCA / CRI / CRA",
        K::CorporateBond => "Debênture",
        K::EtfFixedIncomeBr => "ETF renda fixa",
        K::Fund => "Fundo",
        K::Pension => "Previdência",
        K::Crypto => "Criptoativo",
        K::Stablecoin => "Stablecoin",
        K::Cash => "Caixa",
        K::Fgts => "FGTS",
        K::RealEstate => "Imóvel",
        K::Vehicle => "Veículo",
        K::TradingBalance => "Saldo em corretora",
    }
}

fn currency_label(code: &str) -> String {
    match code {
        "BRL" => "Real".to_string(),
        "USD" => "Dólar".to_string(),
        "EUR" => "Euro".to_string(),
        CURRENCY_CRYPTO => "Cripto".to_string(),
        other => other.to_string(),
    }
}

fn country_label(code: &str) -> String {
    match code {
        "BR" => "Brasil".to_string(),
        "US" => "Estados Unidos".to_string(),
        COUNTRY_FOREIGN_UNSPECIFIED => "Exterior, país não informado".to_string(),
        COUNTRY_NONE => "Sem país".to_string(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Positions
// ---------------------------------------------------------------------------

/// One valued position with everything the risk measures need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskPosition {
    pub account_id: i64,
    pub asset_id: i64,
    pub asset_name: String,
    pub asset_kind: AssetKind,
    pub institution_id: Option<i64>,
    pub institution_name: Option<String>,
    pub class_id: i64,
    pub class_code: String,
    pub class_name: String,
    pub investable: bool,
    /// `None` when the position has no value on the reference date.
    pub value_brl: Option<Decimal>,
    pub method: ValuationMethod,
    pub maturity_date: Option<Date>,
    pub attrs: RiskAttributes,
}

/// A position left out of a rule for lack of a term.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IncompleteItem {
    pub account_id: i64,
    pub asset_id: i64,
    pub asset_name: String,
    pub missing: String,
}

pub(crate) fn pct_of(value: Decimal, total: Decimal) -> Decimal {
    if total.is_zero() {
        Decimal::ZERO
    } else {
        value * Decimal::ONE_HUNDRED / total
    }
}

/// Groups values by key, keeping as label the spelling with the largest value.
#[derive(Default)]
struct Grouper {
    groups: BTreeMap<String, Group>,
}

#[derive(Default)]
struct Group {
    value: Decimal,
    variants: BTreeMap<String, Decimal>,
    adjusted: bool,
}

/// `(key, label, value, adjusted)`.
type Grouped = (String, String, Decimal, bool);

impl Grouper {
    fn add(&mut self, key: String, label: &str, value: Decimal, adjusted: bool) {
        let group = self.groups.entry(key).or_default();
        group.value += value;
        *group.variants.entry(label.to_string()).or_default() += value;
        group.adjusted |= adjusted;
    }

    /// Sorted by value descending, then key.
    fn into_sorted(self) -> Vec<Grouped> {
        let mut out: Vec<Grouped> = self
            .groups
            .into_iter()
            .map(|(key, g)| {
                let mut label = String::new();
                let mut best: Option<Decimal> = None;
                for (variant, v) in &g.variants {
                    if best.is_none_or(|b| *v > b) {
                        best = Some(*v);
                        label.clone_from(variant);
                    }
                }
                (key, label, g.value, g.adjusted)
            })
            .collect();
        out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        out
    }
}

fn in_scope(p: &RiskPosition, scope: Scope) -> bool {
    match scope {
        Scope::Total => true,
        Scope::Investable => p.investable,
    }
}

// ---------------------------------------------------------------------------
// Exposure
// ---------------------------------------------------------------------------

/// Dimension of `exposure_get`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ExposureDimension {
    Class,
    AssetKind,
    Currency,
    Country,
    Institution,
    Issuer,
    Indexer,
    Liquidity,
}

impl ExposureDimension {
    pub const ALL: [Self; 8] = [
        Self::Class,
        Self::AssetKind,
        Self::Currency,
        Self::Country,
        Self::Institution,
        Self::Issuer,
        Self::Indexer,
        Self::Liquidity,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Class => "class",
            Self::AssetKind => "asset_kind",
            Self::Currency => "currency",
            Self::Country => "country",
            Self::Institution => "institution",
            Self::Issuer => "issuer",
            Self::Indexer => "indexer",
            Self::Liquidity => "liquidity",
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, DomainError> {
        Self::ALL
            .into_iter()
            .find(|d| d.as_str() == value.trim())
            .ok_or_else(|| {
                DomainError::validation(
                    "dimension",
                    format!("Dimensão de exposição inválida: '{value}'."),
                    "Use class, asset_kind, currency, country, institution, issuer, indexer ou liquidity.",
                )
            })
    }

    fn attribute(self) -> Option<&'static str> {
        match self {
            Self::Currency => Some("exposure_currency"),
            Self::Country => Some("country"),
            Self::Issuer => Some("issuer"),
            Self::Indexer => Some("indexer"),
            Self::Liquidity => Some("liquidity"),
            Self::Class | Self::AssetKind | Self::Institution => None,
        }
    }
}

/// One category of an exposure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExposureItem {
    pub key: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub share_pct: Decimal,
    /// Some position in the category got the attribute from an override.
    pub adjusted: bool,
}

/// Result of [`compute_exposure`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exposure {
    pub dimension: ExposureDimension,
    pub scope: Scope,
    pub total: Decimal,
    pub items: Vec<ExposureItem>,
    /// Positions in scope without a value (left out).
    pub unvalued: usize,
    pub incomplete: Vec<IncompleteItem>,
}

/// Splits the valued positions of `scope` by `dimension`, largest first.
pub fn compute_exposure(
    positions: &[RiskPosition],
    dimension: ExposureDimension,
    scope: Scope,
) -> Exposure {
    let mut grouper = Grouper::default();
    let mut total = Decimal::ZERO;
    let mut unvalued = 0usize;
    let mut incomplete = Vec::new();
    let attribute = dimension.attribute();
    for p in positions.iter().filter(|p| in_scope(p, scope)) {
        for missing in &p.attrs.incomplete {
            incomplete.push(IncompleteItem {
                account_id: p.account_id,
                asset_id: p.asset_id,
                asset_name: p.asset_name.clone(),
                missing: missing.clone(),
            });
        }
        let Some(value) = p.value_brl else {
            unvalued += 1;
            continue;
        };
        total += value;
        let adjusted = attribute.is_some_and(|a| p.attrs.adjusted.contains(a));
        let (key, label) = match dimension {
            ExposureDimension::Class => (p.class_code.clone(), p.class_name.clone()),
            ExposureDimension::AssetKind => (
                p.asset_kind.as_str().to_string(),
                asset_kind_label(p.asset_kind).to_string(),
            ),
            ExposureDimension::Currency => (
                p.attrs.exposure_currency.clone(),
                currency_label(&p.attrs.exposure_currency),
            ),
            ExposureDimension::Country => {
                (p.attrs.country.clone(), country_label(&p.attrs.country))
            }
            ExposureDimension::Institution => match (p.institution_id, &p.institution_name) {
                (Some(id), Some(name)) => (id.to_string(), name.clone()),
                _ => ("none".to_string(), "Sem instituição".to_string()),
            },
            ExposureDimension::Issuer => match &p.attrs.issuer {
                Some(issuer) => (name_key(issuer), issuer.trim().to_string()),
                None => ("none".to_string(), "Sem emissor".to_string()),
            },
            ExposureDimension::Indexer => (
                p.attrs.indexer.as_str().to_string(),
                p.attrs.indexer.label().to_string(),
            ),
            ExposureDimension::Liquidity => (
                p.attrs.liquidity.as_str().to_string(),
                p.attrs.liquidity.label().to_string(),
            ),
        };
        grouper.add(key, &label, value, adjusted);
    }
    let items = grouper
        .into_sorted()
        .into_iter()
        .map(|(key, label, value, adjusted)| ExposureItem {
            key,
            label,
            value_brl: value,
            share_pct: pct_of(value, total),
            adjusted,
        })
        .collect();
    Exposure {
        dimension,
        scope,
        total,
        items,
        unvalued,
        incomplete,
    }
}

// ---------------------------------------------------------------------------
// Policy risk limits (`risk_limits`)
// ---------------------------------------------------------------------------

/// Required emergency reserve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReserveRule {
    /// Reserva pedida, em reais.
    Amount(
        #[serde(with = "rust_decimal::serde::str")]
        #[schemars(with = "String")]
        Decimal,
    ),
    /// Reserva pedida, em meses da despesa média recorrente de 12 meses.
    MonthsOfExpenses(
        #[serde(with = "rust_decimal::serde::str")]
        #[schemars(with = "String")]
        Decimal,
    ),
}

/// Sharp-drop alert: investable net worth falling more than `pct` within `days`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SharpDropRule {
    /// Queda, em percentual, da TWR da carteira investível que dispara o alerta.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub pct: Decimal,
    /// Janela, em dias corridos.
    pub days: u32,
}

/// The optional risk limits of the allocation policy (`docs/dominio/alocacao.md`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RiskLimits {
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    /// Teto, em percentual, da participação de um ativo na carteira investível.
    pub max_asset_pct: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    /// Teto, em percentual, por emissor.
    pub max_issuer_pct: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    /// Teto, em percentual, por instituição.
    pub max_institution_pct: Option<Decimal>,
    /// Reserva de emergência pedida: `{"amount": "30000"}` ou `{"months_of_expenses": "6"}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserve: Option<ReserveRule>,
    /// Alerta de queda acentuada: `{"pct": "10", "days": 30}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharp_drop: Option<SharpDropRule>,
}

fn limit_error(field: &str, message: impl Into<String>, hint: impl Into<String>) -> DomainError {
    DomainError::validation(format!("risk_limits.{field}"), message, hint)
}

fn decimal_text(field: &str, value: &Value) -> Result<Decimal, DomainError> {
    value
        .as_str()
        .and_then(|s| Decimal::from_str_exact(s.trim()).ok())
        .ok_or_else(|| {
            limit_error(
                field,
                format!("O campo '{field}' precisa ser um número decimal em texto."),
                "Use texto com ponto decimal, como \"20\" ou \"7.5\".",
            )
        })
}

fn pct_limit(field: &str, value: &Value) -> Result<Decimal, DomainError> {
    let pct = decimal_text(field, value)?;
    if pct <= Decimal::ZERO || pct > Decimal::ONE_HUNDRED {
        return Err(limit_error(
            field,
            format!("O teto '{field}' precisa ser maior que 0 e no máximo 100."),
            "Informe o percentual, como \"20\".",
        ));
    }
    Ok(pct)
}

impl RiskLimits {
    /// Parses and validates `risk_limits`. `null` and `{}` mean no limit.
    pub fn parse(value: &Value) -> Result<Self, DomainError> {
        let map = match value {
            Value::Null => return Ok(Self::default()),
            Value::Object(map) => map,
            _ => {
                return Err(DomainError::validation(
                    "risk_limits",
                    "Os tetos de risco precisam ser um objeto.",
                    "Use, por exemplo, {\"max_asset_pct\": \"20\"}.",
                ));
            }
        };
        let mut out = Self::default();
        for (key, raw) in map {
            match key.as_str() {
                "max_asset_pct" => out.max_asset_pct = Some(pct_limit(key, raw)?),
                "max_issuer_pct" => out.max_issuer_pct = Some(pct_limit(key, raw)?),
                "max_institution_pct" => out.max_institution_pct = Some(pct_limit(key, raw)?),
                "reserve" => out.reserve = Some(parse_reserve(raw)?),
                "sharp_drop" => out.sharp_drop = Some(parse_sharp_drop(raw)?),
                other => {
                    return Err(limit_error(
                        other,
                        format!("Teto de risco desconhecido: '{other}'."),
                        "Os campos aceitos são max_asset_pct, max_issuer_pct, max_institution_pct, reserve e sharp_drop.",
                    ));
                }
            }
        }
        Ok(out)
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({}))
    }
}

fn parse_reserve(value: &Value) -> Result<ReserveRule, DomainError> {
    let hint = "Use {\"amount\": \"30000\"} ou {\"months_of_expenses\": \"6\"}, só um dos dois.";
    let Some(map) = value.as_object() else {
        return Err(limit_error(
            "reserve",
            "A reserva precisa ser um objeto.",
            hint,
        ));
    };
    let mut entries = map.iter();
    let (Some((key, raw)), None) = (entries.next(), entries.next()) else {
        return Err(limit_error(
            "reserve",
            "Informe a reserva por valor ou por meses de despesa, só um dos dois.",
            hint,
        ));
    };
    let field = format!("reserve.{key}");
    if key != "amount" && key != "months_of_expenses" {
        return Err(limit_error(
            "reserve",
            format!("Campo de reserva desconhecido: '{key}'."),
            hint,
        ));
    }
    let amount = decimal_text(&field, raw)?;
    if amount <= Decimal::ZERO {
        return Err(limit_error(
            &field,
            "A reserva precisa ser maior que zero.",
            hint,
        ));
    }
    if key == "amount" {
        return Ok(ReserveRule::Amount(amount));
    }
    if amount > Decimal::from(120) {
        return Err(limit_error(
            &field,
            "A reserva em meses de despesa vai até 120 meses.",
            hint,
        ));
    }
    Ok(ReserveRule::MonthsOfExpenses(amount))
}

fn parse_sharp_drop(value: &Value) -> Result<SharpDropRule, DomainError> {
    let hint = "Use {\"pct\": \"10\", \"days\": 30}.";
    let Some(map) = value.as_object() else {
        return Err(limit_error(
            "sharp_drop",
            "A queda forte precisa ser um objeto.",
            hint,
        ));
    };
    if let Some(other) = map.keys().find(|k| *k != "pct" && *k != "days") {
        return Err(limit_error(
            "sharp_drop",
            format!("Campo desconhecido em sharp_drop: '{other}'."),
            hint,
        ));
    }
    let pct = pct_limit("sharp_drop.pct", map.get("pct").unwrap_or(&Value::Null))?;
    let days = map
        .get("days")
        .and_then(Value::as_u64)
        .filter(|d| (1..=365).contains(d))
        .and_then(|d| u32::try_from(d).ok())
        .ok_or_else(|| {
            limit_error(
                "sharp_drop.days",
                "O prazo da queda forte precisa ser um número inteiro de 1 a 365 dias.",
                hint,
            )
        })?;
    Ok(SharpDropRule { pct, days })
}

// ---------------------------------------------------------------------------
// Concentration
// ---------------------------------------------------------------------------

/// One asset of the investable portfolio, summed across accounts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConcentrationItem {
    pub asset_id: i64,
    pub asset_name: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub share_pct: Decimal,
}

/// A group (issuer or institution) and its share of the investable portfolio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GroupShare {
    pub key: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub share_pct: Decimal,
}

/// What a policy limit applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LimitScope {
    Asset,
    Issuer,
    Institution,
}

impl LimitScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asset => "asset",
            Self::Issuer => "issuer",
            Self::Institution => "institution",
        }
    }
}

/// A share above a policy limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LimitBreach {
    pub scope: LimitScope,
    /// Asset id, normalized issuer name or institution id.
    pub key: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub share_pct: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub limit_pct: Decimal,
    /// Value above the limit.
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub excess_brl: Decimal,
}

/// Result of [`compute_concentration`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Concentration {
    pub investable_total: Decimal,
    pub top_positions: Vec<ConcentrationItem>,
    pub top5_share_pct: Decimal,
    /// Sum of the squared shares, as a fraction (0 to 1).
    pub concentration_index: Decimal,
    pub largest_issuer: Option<GroupShare>,
    pub largest_institution: Option<GroupShare>,
    pub limit_breaches: Vec<LimitBreach>,
    pub unvalued: usize,
}

fn breaches(
    scope: LimitScope,
    groups: &[Grouped],
    total: Decimal,
    limit: Option<Decimal>,
) -> Vec<LimitBreach> {
    let Some(limit) = limit else {
        return Vec::new();
    };
    let cap = total * limit / Decimal::ONE_HUNDRED;
    let mut out: Vec<LimitBreach> = groups
        .iter()
        .filter(|(_, _, value, _)| *value > cap)
        .map(|(key, label, value, _)| LimitBreach {
            scope,
            key: key.clone(),
            label: label.clone(),
            value_brl: *value,
            share_pct: pct_of(*value, total),
            limit_pct: limit,
            excess_brl: *value - cap,
        })
        .collect();
    out.sort_by(|a, b| {
        b.excess_brl
            .cmp(&a.excess_brl)
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

/// Concentration of the investable portfolio: largest assets, index, issuers, institutions
/// and the policy limits (`docs/dominio/risco.md`).
pub fn compute_concentration(
    positions: &[RiskPosition],
    top_n: usize,
    limits: Option<&RiskLimits>,
) -> Concentration {
    let mut assets = Grouper::default();
    let mut issuers = Grouper::default();
    let mut institutions = Grouper::default();
    let mut total = Decimal::ZERO;
    let mut unvalued = 0usize;
    for p in positions.iter().filter(|p| p.investable) {
        let Some(value) = p.value_brl else {
            unvalued += 1;
            continue;
        };
        total += value;
        assets.add(p.asset_id.to_string(), &p.asset_name, value, false);
        if let Some(issuer) = &p.attrs.issuer {
            issuers.add(name_key(issuer), issuer.trim(), value, false);
        }
        if let (Some(id), Some(name)) = (p.institution_id, &p.institution_name) {
            institutions.add(id.to_string(), name, value, false);
        }
    }
    let mut assets = assets.into_sorted();
    // Ties by value fall back to the asset id as a number, not as text.
    assets.sort_by(|a, b| {
        b.2.cmp(&a.2).then_with(|| {
            a.0.parse::<i64>()
                .unwrap_or_default()
                .cmp(&b.0.parse::<i64>().unwrap_or_default())
        })
    });
    let issuers = issuers.into_sorted();
    let institutions = institutions.into_sorted();

    let shares: Vec<Decimal> = assets.iter().map(|a| pct_of(a.2, total)).collect();
    let top5_share_pct = shares.iter().take(5).copied().sum();
    let concentration_index = if total.is_zero() {
        Decimal::ZERO
    } else {
        assets
            .iter()
            .map(|a| {
                let f = a.2 / total;
                f * f
            })
            .sum()
    };
    let top_positions = assets
        .iter()
        .zip(&shares)
        .take(top_n)
        .map(|((key, label, value, _), share)| ConcentrationItem {
            asset_id: key.parse().unwrap_or_default(),
            asset_name: label.clone(),
            value_brl: *value,
            share_pct: *share,
        })
        .collect();
    let largest = |groups: &[Grouped]| {
        groups.first().map(|(key, label, value, _)| GroupShare {
            key: key.clone(),
            label: label.clone(),
            value_brl: *value,
            share_pct: pct_of(*value, total),
        })
    };
    let mut limit_breaches = Vec::new();
    if let Some(limits) = limits {
        limit_breaches.extend(breaches(
            LimitScope::Asset,
            &assets,
            total,
            limits.max_asset_pct,
        ));
        limit_breaches.extend(breaches(
            LimitScope::Issuer,
            &issuers,
            total,
            limits.max_issuer_pct,
        ));
        limit_breaches.extend(breaches(
            LimitScope::Institution,
            &institutions,
            total,
            limits.max_institution_pct,
        ));
    }
    Concentration {
        investable_total: total,
        top_positions,
        top5_share_pct,
        concentration_index,
        largest_issuer: largest(&issuers),
        largest_institution: largest(&institutions),
        limit_breaches,
        unvalued,
    }
}

// ---------------------------------------------------------------------------
// FGC
// ---------------------------------------------------------------------------

/// FGC-covered value of one issuer group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FgcGroup {
    pub key: String,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub covered_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub within_limit_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub above_limit_brl: Decimal,
}

/// Result of [`compute_fgc`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FgcCoverage {
    pub rule_set: FgcRuleSet,
    pub groups: Vec<FgcGroup>,
    pub within_limit_total: Decimal,
    /// Sum within the per-group limit above the global cap. Information only: the global
    /// cap counts guarantees paid in a four-year window, which the platform does not know.
    pub above_global_cap: Decimal,
}

/// FGC coverage over the whole net worth, per issuer group (`docs/dominio/risco.md`).
pub fn compute_fgc(positions: &[RiskPosition], rules: &FgcRuleSet) -> FgcCoverage {
    let mut grouper = Grouper::default();
    for p in positions.iter().filter(|p| p.attrs.fgc_covered) {
        let Some(value) = p.value_brl else { continue };
        match &p.attrs.issuer_group {
            Some(group) => grouper.add(name_key(group), group.trim(), value, false),
            None => grouper.add("none".to_string(), "Sem emissor", value, false),
        }
    }
    let groups: Vec<FgcGroup> = grouper
        .into_sorted()
        .into_iter()
        .map(|(key, label, covered, _)| {
            let within = covered.min(rules.per_institution_limit);
            FgcGroup {
                key,
                label,
                covered_brl: covered,
                within_limit_brl: within,
                above_limit_brl: covered - within,
            }
        })
        .collect();
    let within_limit_total: Decimal = groups.iter().map(|g| g.within_limit_brl).sum();
    FgcCoverage {
        rule_set: rules.clone(),
        groups,
        within_limit_total,
        above_global_cap: (within_limit_total - rules.global_cap).max(Decimal::ZERO),
    }
}

// ---------------------------------------------------------------------------
// Liquidity
// ---------------------------------------------------------------------------

/// Value in one liquidity band.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LiquidityBucket {
    pub band: LiquidityBand,
    pub label: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub share_pct: Decimal,
}

/// One title in the maturity calendar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MaturityItem {
    pub account_id: i64,
    pub asset_id: i64,
    pub asset_name: String,
    #[schemars(with = "String")]
    pub maturity_date: Date,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub value_brl: Decimal,
    /// Already matured and still held: shown in the current month.
    pub matured: bool,
}

/// Maturities of one month (`YYYY-MM`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MaturityMonth {
    pub month: String,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub amount: Decimal,
    pub items: Vec<MaturityItem>,
}

/// Outcome of the reserve check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReserveStatus {
    Ok,
    Short,
    /// Reserve in months of expenses, without recorded expenses.
    Unavailable,
    NotDefined,
}

/// The reserve compared with the immediately available value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReserveCheck {
    pub status: ReserveStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<ReserveRule>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub monthly_expense: Option<Decimal>,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub required: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str")]
    #[schemars(with = "String")]
    pub available: Decimal,
    #[serde(
        default,
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<String>")]
    pub shortfall: Option<Decimal>,
}

/// Result of [`compute_liquidity`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Liquidity {
    pub total: Decimal,
    pub buckets: Vec<LiquidityBucket>,
    pub available_immediate: Decimal,
    pub available_5_business_days: Decimal,
    pub reserve: ReserveCheck,
    pub maturities: Vec<MaturityMonth>,
    pub incomplete: Vec<IncompleteItem>,
    pub unvalued: usize,
}

/// `YYYY-MM` of a date.
pub fn month_key(date: Date) -> String {
    format!("{:04}-{:02}", date.year(), date.month())
}

/// Compares `reserve` with the immediately available value.
pub fn check_reserve(
    reserve: Option<&ReserveRule>,
    monthly_expense: Option<Decimal>,
    available: Decimal,
) -> ReserveCheck {
    let required = match reserve {
        None => None,
        Some(ReserveRule::Amount(amount)) => Some(*amount),
        Some(ReserveRule::MonthsOfExpenses(months)) => monthly_expense.map(|e| *months * e),
    };
    let status = match (reserve, required) {
        (None, _) => ReserveStatus::NotDefined,
        (Some(_), None) => ReserveStatus::Unavailable,
        (Some(_), Some(req)) if available >= req => ReserveStatus::Ok,
        (Some(_), Some(_)) => ReserveStatus::Short,
    };
    ReserveCheck {
        status,
        rule: reserve.copied(),
        monthly_expense: match reserve {
            Some(ReserveRule::MonthsOfExpenses(_)) => monthly_expense,
            _ => None,
        },
        required,
        available,
        shortfall: required.map(|req| (req - available).max(Decimal::ZERO)),
    }
}

/// Liquidity of the whole net worth: bands, available value, maturities in
/// `horizon_months` (the current month counts as the first) and the reserve.
pub fn compute_liquidity(
    positions: &[RiskPosition],
    as_of: Date,
    horizon_months: u32,
    reserve: Option<&ReserveRule>,
    monthly_expense: Option<Decimal>,
) -> Liquidity {
    let mut bands: BTreeMap<LiquidityBand, Decimal> = BTreeMap::new();
    let mut total = Decimal::ZERO;
    let mut unvalued = 0usize;
    let mut incomplete = Vec::new();
    let current = as_of.first_of_month();
    let end = current
        .checked_add(i64::from(horizon_months.max(1)).months())
        .unwrap_or(Date::MAX);
    let mut months: BTreeMap<Date, Vec<MaturityItem>> = BTreeMap::new();
    for p in positions {
        let Some(value) = p.value_brl else {
            unvalued += 1;
            continue;
        };
        total += value;
        *bands.entry(p.attrs.liquidity).or_default() += value;
        if p.attrs.liquidity != LiquidityBand::AtMaturity {
            continue;
        }
        let Some(maturity) = p.maturity_date else {
            incomplete.push(IncompleteItem {
                account_id: p.account_id,
                asset_id: p.asset_id,
                asset_name: p.asset_name.clone(),
                missing: "maturity_date".to_string(),
            });
            continue;
        };
        let month = maturity.first_of_month().max(current);
        if month >= end {
            continue;
        }
        months.entry(month).or_default().push(MaturityItem {
            account_id: p.account_id,
            asset_id: p.asset_id,
            asset_name: p.asset_name.clone(),
            maturity_date: maturity,
            value_brl: value,
            matured: maturity < as_of,
        });
    }
    let buckets = LiquidityBand::ALL
        .into_iter()
        .map(|band| {
            let value = bands.get(&band).copied().unwrap_or_default();
            LiquidityBucket {
                band,
                label: band.label().to_string(),
                value_brl: value,
                share_pct: pct_of(value, total),
            }
        })
        .collect();
    let available_immediate = bands
        .get(&LiquidityBand::Immediate)
        .copied()
        .unwrap_or_default();
    let available_5_business_days =
        available_immediate + bands.get(&LiquidityBand::Days).copied().unwrap_or_default();
    let maturities = months
        .into_iter()
        .map(|(month, mut items)| {
            items.sort_by(|a, b| {
                a.maturity_date
                    .cmp(&b.maturity_date)
                    .then_with(|| a.asset_id.cmp(&b.asset_id))
                    .then_with(|| a.account_id.cmp(&b.account_id))
            });
            MaturityMonth {
                month: month_key(month),
                amount: items.iter().map(|i| i.value_brl).sum(),
                items,
            }
        })
        .collect();
    Liquidity {
        total,
        buckets,
        available_immediate,
        available_5_business_days,
        reserve: check_reserve(reserve, monthly_expense, available_immediate),
        maturities,
        incomplete,
        unvalued,
    }
}
