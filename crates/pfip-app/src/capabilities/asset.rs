use pfip_domain::risk::parse_risk_overrides;
use pfip_domain::{Asset, AssetKind, AssetStatus, Currency};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::audit::AuditEffect;
use crate::capabilities::common::{
    PageInfo, paginate_fetched, parse_page_params, validate_non_empty,
};
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::connections::validate_asset_chains;
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{AssetFilter, NewAsset, StoreRead, StoreWrite, UpdateAsset};

// ============================================================================
// 8. asset_search
// ============================================================================

/// Filtros e paginação para buscar ativos cadastrados.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetSearchInput {
    /// Termo textual opcional pesquisado no código (`symbol`), nome ou identificadores do ativo.
    #[serde(default)]
    pub query: Option<String>,
    /// Filtra pelo tipo de ativo do sistema (ex.: `stock_br`, `fii`, `crypto`).
    #[serde(default)]
    pub kind: Option<AssetKind>,
    /// Filtra pela situação do ativo (`active` ou `inactive`).
    #[serde(default)]
    pub status: Option<AssetStatus>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Lista paginada de ativos encontrados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetSearchOutput {
    /// Ativos encontrados na página atual.
    pub items: Vec<Asset>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct AssetSearch;

impl Capability for AssetSearch {
    const NAME: &'static str = "asset_search";
    const TITLE: &'static str = "Pesquisar ativos";
    const DESCRIPTION: &'static str = "Procura ativos cadastrados por código, nome ou identificador, com filtros opcionais por tipo e situação e paginação. Não altera dados.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = AssetSearchInput;
    type Output = AssetSearchOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        let query = input
            .query
            .map(|q| q.trim().to_string())
            .filter(|q| !q.is_empty());
        let fetched = store.list_assets(&AssetFilter {
            query,
            kind: input.kind,
            status: input.status,
            limit: limit + 1,
            offset,
        })?;
        let (items, page) = paginate_fetched(fetched, limit, offset);
        Ok(AssetSearchOutput { items, page })
    }
}

// ============================================================================
// 9. asset_get
// ============================================================================

/// Chave de busca exata para recuperar um único ativo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetGetInput {
    /// Identificador único do ativo. Informe `id` ou o par `(kind, symbol)`.
    #[serde(default)]
    pub id: Option<i64>,
    /// Tipo do ativo (obrigatório quando a busca é feita por `symbol`).
    #[serde(default)]
    pub kind: Option<AssetKind>,
    /// Código do ativo (usado junto com `kind`).
    #[serde(default)]
    pub symbol: Option<String>,
}

/// Detalhe completo de um ativo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetGetOutput {
    /// Cadastro completo do ativo encontrado.
    pub asset: Asset,
}

pub struct AssetGet;

impl Capability for AssetGet {
    const NAME: &'static str = "asset_get";
    const TITLE: &'static str = "Detalhar ativo";
    const DESCRIPTION: &'static str = "Obtém o detalhe completo de um único ativo pelo `id` ou pelo par `(kind, symbol)`. Retorna `not_found` com sugestões parecidas quando o ativo não existe.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = AssetGetInput;
    type Output = AssetGetOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let asset = match (input.id, input.kind, input.symbol.as_deref()) {
            (Some(id), _, _) => match store.get_asset(id)? {
                Some(found) => found,
                None => {
                    let suggestions = store
                        .list_all_assets()?
                        .into_iter()
                        .map(|a| {
                            format!("{} (id={})", a.symbol.as_deref().unwrap_or(&a.name), a.id)
                        })
                        .take(5)
                        .collect();
                    return Err(AppError::not_found(
                        format!("Ativo {id} não encontrado."),
                        suggestions,
                    ));
                }
            },
            (None, Some(kind), Some(raw_sym)) => {
                let sym = validate_non_empty("symbol", raw_sym)?;
                match store.get_asset_by_kind_symbol(kind, &sym)? {
                    Some(found) => found,
                    None => {
                        let sym_lower = sym.to_lowercase();
                        let prefix = &sym_lower[..sym_lower.len().min(3)];
                        let suggestions = store
                            .list_all_assets()?
                            .into_iter()
                            .filter(|a| {
                                a.kind == kind
                                    || a.symbol
                                        .as_deref()
                                        .is_some_and(|s| s.to_lowercase().contains(prefix))
                            })
                            .map(|a| {
                                format!(
                                    "{} ({}, id={})",
                                    a.symbol.as_deref().unwrap_or(&a.name),
                                    a.kind.as_str(),
                                    a.id
                                )
                            })
                            .take(5)
                            .collect();
                        return Err(AppError::not_found(
                            format!(
                                "Ativo com tipo '{}' e código '{}' não encontrado.",
                                kind.as_str(),
                                sym
                            ),
                            suggestions,
                        ));
                    }
                }
            }
            _ => {
                return Err(AppError::validation(
                    "id",
                    "Informe `id` ou o par `(kind, symbol)` para buscar o ativo.",
                    "Forneça `id` numérico ou ambos `kind` e `symbol`.",
                ));
            }
        };

        Ok(AssetGetOutput { asset })
    }
}

// ============================================================================
// 10. asset_upsert
// ============================================================================

/// Dados para criar ou atualizar um ativo no catálogo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetUpsertInput {
    /// Identificador existente para atualização; omita para criar um novo ativo.
    #[serde(default)]
    pub id: Option<i64>,
    /// Tipo fixo do ativo (`stock_br`, `fii`, `treasury`, `bank_bond`, `crypto`, etc.).
    pub kind: AssetKind,
    /// Código de negociação opcional (único dentro do mesmo `kind` quando informado).
    #[serde(default)]
    pub symbol: Option<String>,
    /// Nome legível do ativo.
    pub name: String,
    /// Moeda do ativo (código de 3 letras, ex.: `"BRL"`, `"USD"`).
    pub currency: Currency,
    /// Identificadores externos em JSON (ISIN, CNPJ etc.). Em `crypto` e `stablecoin`, `chains` diz o que o ativo é em cada rede: `"native"` para a moeda da rede ou o contrato do token (o *mint*, na Solana). Uma rede aceita um só `native` e cada contrato pertence a um só ativo ativo.
    #[serde(default)]
    pub identifiers: Option<Value>,
    /// Condições contratuais em JSON (emissor, indexador, taxa, vencimento).
    #[serde(default)]
    pub terms: Option<Value>,
    /// Marca o ativo como reserva fora da carteira investível (padrão `false`).
    #[serde(default)]
    pub reserved: Option<bool>,
    /// Fonte de cotação preferida para o ativo, quando aplicável.
    #[serde(default)]
    pub price_source: Option<String>,
    /// Situação do ativo (`active` por padrão, ou `inactive`).
    #[serde(default)]
    pub status: Option<AssetStatus>,
    /// Ajustes dos atributos de risco, quando a regra do tipo não serve: `exposure_currency`,
    /// `country` (duas letras), `issuer`, `issuer_group`, `indexer`, `liquidity`,
    /// `fgc_covered` e `stress_factor`. Substitui os ajustes anteriores; `{}` remove todos.
    /// Omitido: mantém os atuais.
    #[serde(default)]
    pub risk: Option<Value>,
    /// Quando verdadeiro, valida e simula o efeito sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da criação ou atualização de um ativo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetUpsertOutput {
    /// Ativo criado ou atualizado.
    pub asset: Asset,
    /// Ajustes de risco gravados, quando a chamada trouxe `risk`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<Value>,
    /// Verdadeiro quando um novo ativo foi criado; falso quando atualizado.
    pub created: bool,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct AssetUpsert;

impl Capability for AssetUpsert {
    const NAME: &'static str = "asset_upsert";
    const TITLE: &'static str = "Criar ou atualizar ativo";
    const DESCRIPTION: &'static str = "Cria um novo ativo ou atualiza o cadastro de um ativo existente no catálogo. Suporta `dry_run` e `idempotency_key` e grava registro na trilha de auditoria.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const HTTP: bool = false;

    type Input = AssetUpsertInput;
    type Output = AssetUpsertOutput;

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
        let name = validate_non_empty("name", &input.name)?;
        let currency = Currency::new(input.currency.as_str())?;
        let symbol = input
            .symbol
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let identifiers = input.identifiers.unwrap_or_else(|| json!({}));
        let terms = input.terms.unwrap_or_else(|| json!({}));
        let reserved = input.reserved.unwrap_or(false);
        let status = input.status.unwrap_or(AssetStatus::Active);
        validate_asset_chains(store, input.id, input.kind, status, &identifiers)?;
        let risk = input
            .risk
            .as_ref()
            .map(|raw| parse_risk_overrides(raw).map(|o| o.to_value()))
            .transpose()?;
        let now_iso = ctx.clock.now_utc_iso();

        let (asset, created, before) = match input.id {
            None => {
                let created_row = store.insert_asset(&NewAsset {
                    kind: input.kind,
                    symbol,
                    name,
                    currency,
                    identifiers,
                    terms,
                    reserved,
                    price_source: input.price_source,
                    status,
                    created_at: now_iso.clone(),
                    updated_at: now_iso,
                })?;
                (created_row, true, None)
            }
            Some(id) => {
                let Some(existing) = store.get_asset(id)? else {
                    return Err(AppError::not_found(
                        format!("Ativo {id} não encontrado."),
                        Vec::new(),
                    ));
                };
                let updated = store.update_asset(&UpdateAsset {
                    id,
                    kind: input.kind,
                    symbol,
                    name,
                    currency,
                    identifiers,
                    terms,
                    reserved,
                    price_source: input.price_source,
                    status,
                    updated_at: now_iso,
                })?;
                (updated, false, Some(existing))
            }
        };

        let (risk_before, risk_after) = match risk {
            Some(risk) => {
                let previous = if created {
                    None
                } else {
                    store.get_asset_risk_map()?.remove(&asset.id)
                };
                store.set_asset_risk(asset.id, &risk)?;
                (Some(previous.unwrap_or_else(|| json!({}))), Some(risk))
            }
            None => (None, None),
        };
        let effect = AuditEffect::AssetUpsert {
            created,
            before,
            after: asset.clone(),
            risk_before,
            risk_after: risk_after.clone(),
        };
        Ok(WriteOutcome::new(
            AssetUpsertOutput {
                asset,
                risk: risk_after,
                created,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}
