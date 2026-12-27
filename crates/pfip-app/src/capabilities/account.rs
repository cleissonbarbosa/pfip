use jiff::civil::Date;
use pfip_domain::{
    Account, AccountKind, AccountStatus, AssetKind, AssetStatus, Currency, Jurisdiction,
    TrackingMode,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::audit::AuditEffect;
use crate::capabilities::common::{
    PageInfo, paginate_fetched, parse_page_params, validate_non_empty,
};
use crate::capability::{Capability, Level, Toolset, WriteOutcome};
use crate::connections::validate_account_external_refs;
use crate::context::{CallOptions, Ctx};
use crate::error::AppError;
use crate::ports::{AccountFilter, NewAccount, NewAsset, StoreRead, StoreWrite, UpdateAccount};

fn synthetic_asset_kind_for(account_kind: AccountKind) -> AssetKind {
    match account_kind {
        AccountKind::Trading => AssetKind::TradingBalance,
        AccountKind::Pension => AssetKind::Pension,
        AccountKind::Fgts => AssetKind::Fgts,
        AccountKind::PersonalAssets => AssetKind::RealEstate,
        AccountKind::Bank
        | AccountKind::Brokerage
        | AccountKind::CryptoExchange
        | AccountKind::CryptoWallet => AssetKind::Cash,
    }
}

// ============================================================================
// 6. account_list
// ============================================================================

/// Filtros e paginação para listar contas cadastradas.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AccountListInput {
    /// Filtra por identificador da instituição.
    #[serde(default)]
    pub institution_id: Option<i64>,
    /// Filtra pela situação da conta (`active` ou `closed`).
    #[serde(default)]
    pub status: Option<AccountStatus>,
    /// Filtra pelo modo de acompanhamento (`ledger` ou `balance`).
    #[serde(default)]
    pub tracking_mode: Option<TrackingMode>,
    /// Filtra pela jurisdição fiscal (`br` ou `foreign`).
    #[serde(default)]
    pub jurisdiction: Option<Jurisdiction>,
    /// Quantidade máxima de itens na página (padrão 50, máximo 200).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Cursor opaco retornado na página anterior.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// Conta cadastrada enriquecida com a data mais recente de atualização de dados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AccountListItem {
    /// Dados completos do cadastro da conta.
    #[serde(flatten)]
    pub account: Account,
    /// Data mais recente (`AAAA-MM-DD`) de lançamento ou valor declarado registrado na conta.
    #[serde(default)]
    pub last_updated_at: Option<String>,
}

/// Lista paginada de contas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AccountListOutput {
    /// Contas retornadas na página atual, com data da última atualização.
    pub items: Vec<AccountListItem>,
    /// Metadados de paginação.
    pub page: PageInfo,
}

pub struct AccountList;

impl Capability for AccountList {
    const NAME: &'static str = "account_list";
    const TITLE: &'static str = "Listar contas";
    const DESCRIPTION: &'static str = "Lista as contas cadastradas, com modo de acompanhamento (`ledger` ou `balance`), jurisdição, situação e data da última atualização (`last_updated_at`). Aceita filtros e paginação.";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;

    type Input = AccountListInput;
    type Output = AccountListOutput;

    fn run_read(
        _ctx: &Ctx,
        store: &dyn StoreRead,
        input: Self::Input,
    ) -> Result<Self::Output, AppError> {
        let (limit, offset) = parse_page_params(input.limit, input.cursor.as_deref())?;
        let fetched = store.list_accounts(&AccountFilter {
            institution_id: input.institution_id,
            status: input.status,
            tracking_mode: input.tracking_mode,
            jurisdiction: input.jurisdiction,
            limit: limit + 1,
            offset,
        })?;
        let (accounts, page) = paginate_fetched(fetched, limit, offset);
        let mut items = Vec::with_capacity(accounts.len());
        for account in accounts {
            let last_updated_at = store.account_last_updated_at(account.id)?;
            items.push(AccountListItem {
                account,
                last_updated_at,
            });
        }
        Ok(AccountListOutput { items, page })
    }
}

// ============================================================================
// 7. account_upsert
// ============================================================================

/// Dados para criar ou atualizar uma conta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AccountUpsertInput {
    /// Identificador existente para atualização; omita para criar uma nova conta.
    #[serde(default)]
    pub id: Option<i64>,
    /// Identificador da instituição onde a conta existe.
    pub institution_id: i64,
    /// Nome único da conta (ex.: `"Corretora BR — Ações"`).
    pub name: String,
    /// Tipo da conta (`brokerage`, `bank`, `crypto_exchange`, `crypto_wallet`, `trading`, `pension`, `fgts`, `personal_assets`).
    pub kind: AccountKind,
    /// Modo de acompanhamento (`ledger` para lançamentos ou `balance` para saldo periódico).
    pub tracking_mode: TrackingMode,
    /// Jurisdição fiscal (`br` ou `foreign`).
    pub jurisdiction: Jurisdiction,
    /// Moeda principal da conta (código de 3 letras, ex.: `"BRL"`, `"USD"`).
    pub currency: Currency,
    /// Situação da conta (`active` por padrão, ou `closed`).
    #[serde(default)]
    pub status: Option<AccountStatus>,
    /// Data (`AAAA-MM-DD`) a partir da qual o histórico da conta está completo.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    pub history_complete_since: Option<Date>,
    /// Referências externas em JSON (ex.: apelidos em extratos). Em conta `crypto_wallet`, `wallet.addresses` lista os endereços públicos por rede (`ethereum`, `arbitrum`, `optimism`, `base`, `polygon`, `bnb`, `bitcoin`, `solana`), validados e sem repetição na mesma rede. Em conta `crypto_exchange`, `coinbase` liga a conexão: `{"sync": true, "auto_commit": false}`. Em conta de modo `ledger`, `pluggy` liga a conta a um item do Meu Pluggy (Open Finance): `{"item_id": "<UUID do item>", "since": "AAAA-MM-DD", "auto_commit": false}`; o item liga a uma conta só, `since` vale por padrão a data do cadastro, e a mensagem de erro nunca repete o identificador.
    #[serde(default)]
    pub external_refs: Option<Value>,
    /// Observações livres sobre a conta.
    #[serde(default)]
    pub notes: Option<String>,
    /// Quando verdadeiro, valida e simula o efeito sem gravar no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência opcional (válida por 7 dias).
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

/// Resultado da criação ou atualização de uma conta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AccountUpsertOutput {
    /// Conta criada ou atualizada (com `synthetic_asset_id` preenchido automaticamente para contas `balance`).
    pub account: Account,
    /// Verdadeiro quando uma nova conta foi criada; falso quando atualizada.
    pub created: bool,
    /// Indica se a execução ocorreu em modo de simulação (`dry_run`).
    pub dry_run: bool,
    /// Identificador do registro na trilha de auditoria (nulo em `dry_run`).
    #[serde(default)]
    pub audit_id: Option<i64>,
}

pub struct AccountUpsert;

impl Capability for AccountUpsert {
    const NAME: &'static str = "account_upsert";
    const TITLE: &'static str = "Criar ou atualizar conta";
    const DESCRIPTION: &'static str = "Cria ou atualiza uma conta vinculada a uma instituição. Para contas com `tracking_mode: balance`, cria e vincula automaticamente um ativo sintético caso ainda não exista. Suporta `dry_run` e `idempotency_key`.";
    const LEVEL: Level = Level::Reversible;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 0;
    const HTTP: bool = false;

    type Input = AccountUpsertInput;
    type Output = AccountUpsertOutput;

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
        let now_iso = ctx.clock.now_utc_iso();

        if store.get_institution(input.institution_id)?.is_none() {
            let suggestions = store
                .list_all_institutions()?
                .into_iter()
                .map(|i| format!("{} (id={})", i.name, i.id))
                .take(5)
                .collect();
            return Err(AppError::not_found(
                format!("Instituição {} não encontrada.", input.institution_id),
                suggestions,
            ));
        }

        let mut external_refs = input.external_refs.unwrap_or_else(|| json!({}));
        validate_account_external_refs(input.kind, &external_refs)?;
        if external_refs.get("pluggy").is_some() {
            let others = store.list_all_accounts()?;
            crate::pluggy::validate_pluggy_refs(
                input.id,
                input.tracking_mode,
                &mut external_refs,
                &others,
                ctx.clock.today_sao_paulo(),
            )?;
        }
        let status = input.status.unwrap_or(AccountStatus::Active);

        let (account, created, before, created_synthetic_asset) = match input.id {
            None => {
                let mut created_synth = None;
                let synthetic_asset_id = if input.tracking_mode == TrackingMode::Balance {
                    let synth = store.insert_asset(&NewAsset {
                        kind: synthetic_asset_kind_for(input.kind),
                        symbol: None,
                        name: format!("Saldo — {name}"),
                        currency: currency.clone(),
                        identifiers: json!({"synthetic": true, "account_name": name}),
                        terms: json!({}),
                        reserved: false,
                        price_source: None,
                        status: AssetStatus::Active,
                        created_at: now_iso.clone(),
                        updated_at: now_iso.clone(),
                    })?;
                    let synth_id = synth.id;
                    created_synth = Some(synth);
                    Some(synth_id)
                } else {
                    None
                };

                let created_row = store.insert_account(&NewAccount {
                    institution_id: input.institution_id,
                    name,
                    kind: input.kind,
                    tracking_mode: input.tracking_mode,
                    jurisdiction: input.jurisdiction,
                    currency,
                    status,
                    history_complete_since: input.history_complete_since,
                    synthetic_asset_id,
                    external_refs,
                    notes: input.notes,
                    created_at: now_iso.clone(),
                    updated_at: now_iso,
                })?;
                (created_row, true, None, created_synth)
            }
            Some(id) => {
                let Some(existing) = store.get_account(id)? else {
                    let suggestions = store
                        .list_all_accounts()?
                        .into_iter()
                        .map(|a| format!("{} (id={})", a.name, a.id))
                        .take(5)
                        .collect();
                    return Err(AppError::not_found(
                        format!("Conta {id} não encontrada."),
                        suggestions,
                    ));
                };

                let mut created_synth = None;
                let synthetic_asset_id = if input.tracking_mode == TrackingMode::Balance
                    && existing.synthetic_asset_id.is_none()
                {
                    let synth = store.insert_asset(&NewAsset {
                        kind: synthetic_asset_kind_for(input.kind),
                        symbol: None,
                        name: format!("Saldo — {name}"),
                        currency: currency.clone(),
                        identifiers: json!({"synthetic": true, "account_name": name}),
                        terms: json!({}),
                        reserved: false,
                        price_source: None,
                        status: AssetStatus::Active,
                        created_at: now_iso.clone(),
                        updated_at: now_iso.clone(),
                    })?;
                    let synth_id = synth.id;
                    created_synth = Some(synth);
                    Some(synth_id)
                } else {
                    existing.synthetic_asset_id
                };

                let updated = store.update_account(&UpdateAccount {
                    id,
                    institution_id: input.institution_id,
                    name,
                    kind: input.kind,
                    tracking_mode: input.tracking_mode,
                    jurisdiction: input.jurisdiction,
                    currency,
                    status,
                    history_complete_since: input.history_complete_since,
                    synthetic_asset_id,
                    external_refs,
                    notes: input.notes,
                    updated_at: now_iso,
                })?;
                (updated, false, Some(existing), created_synth)
            }
        };

        let effect = AuditEffect::AccountUpsert {
            created,
            before,
            after: account.clone(),
            created_synthetic_asset,
        };
        Ok(WriteOutcome::new(
            AccountUpsertOutput {
                account,
                created,
                dry_run: ctx.options.dry_run,
                audit_id: None,
            },
            effect,
        ))
    }
}
