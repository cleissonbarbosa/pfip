//! Shared synthetic world for the phase 7 tax tests. Every value is fictitious.

#![allow(dead_code)]

use std::collections::BTreeMap;

use jiff::civil::{Date, date};
use pfip_domain::{
    Account, AccountKind, AccountStatus, Asset, AssetKind, AssetStatus, BusinessCalendar, Currency,
    EntrySource, EntryType, FxRate, Jurisdiction, LedgerEntry, RealizedGain, TrackingMode,
    reprocess_ledger,
};
use pfip_tax::{LossCarryforward, TaxContext, TaxPayment};
use rust_decimal::Decimal;
use serde_json::json;

pub fn d(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid test decimal")
}

pub const BROKER: i64 = 1;
pub const BROKER_2: i64 = 2;
pub const CRYPTO_EXCHANGE: i64 = 3;
pub const WALLET: i64 = 4;
pub const FOREIGN_BROKER: i64 = 5;
pub const FOREIGN_CRYPTO: i64 = 6;
pub const PENSION: i64 = 7;

pub const STOCK_A: i64 = 1;
pub const STOCK_B: i64 = 2;
pub const ETF: i64 = 3;
pub const BDR: i64 = 4;
pub const FII: i64 = 5;
pub const FIAGRO: i64 = 6;
pub const BTC: i64 = 7;
pub const ETH: i64 = 8;
pub const USDT: i64 = 9;
pub const US_STOCK: i64 = 10;
pub const TREASURY: i64 = 11;
pub const BANK_BOND: i64 = 12;
pub const EXEMPT_BOND: i64 = 13;
pub const US_ETF: i64 = 14;
pub const FUND: i64 = 15;

fn account(
    id: i64,
    institution_id: i64,
    name: &str,
    kind: AccountKind,
    tracking_mode: TrackingMode,
    jurisdiction: Jurisdiction,
    currency: Currency,
) -> Account {
    Account {
        id,
        institution_id,
        name: name.to_string(),
        kind,
        tracking_mode,
        jurisdiction,
        currency,
        status: AccountStatus::Active,
        history_complete_since: Some(date(2020, 1, 1)),
        synthetic_asset_id: None,
        external_refs: json!({}),
        notes: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

fn asset(id: i64, kind: AssetKind, symbol: &str, currency: Currency) -> Asset {
    Asset {
        id,
        kind,
        symbol: Some(symbol.to_string()),
        name: format!("Ativo {symbol}"),
        currency,
        identifiers: json!({}),
        terms: json!({}),
        reserved: false,
        price_source: None,
        status: AssetStatus::Active,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

/// The synthetic accounts and assets.
pub struct World {
    pub accounts: BTreeMap<i64, Account>,
    pub assets: BTreeMap<i64, Asset>,
}

impl Default for World {
    fn default() -> Self {
        use AccountKind::*;
        use Jurisdiction::*;
        use TrackingMode::*;
        let brl = Currency::brl;
        let usd = Currency::usd;
        let accounts = [
            account(BROKER, 10, "Corretora Alfa", Brokerage, Ledger, Br, brl()),
            account(BROKER_2, 20, "Corretora Beta", Brokerage, Ledger, Br, brl()),
            account(
                CRYPTO_EXCHANGE,
                30,
                "Exchange Gama",
                CryptoExchange,
                Ledger,
                Br,
                brl(),
            ),
            account(
                WALLET,
                40,
                "Carteira própria",
                CryptoWallet,
                Ledger,
                Br,
                brl(),
            ),
            account(
                FOREIGN_BROKER,
                50,
                "Corretora Delta",
                Brokerage,
                Ledger,
                Foreign,
                usd(),
            ),
            account(
                FOREIGN_CRYPTO,
                60,
                "Exchange Épsilon",
                CryptoExchange,
                Ledger,
                Foreign,
                usd(),
            ),
            account(PENSION, 70, "Previdência Zeta", Pension, Balance, Br, brl()),
        ]
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
        let assets = [
            asset(STOCK_A, AssetKind::StockBr, "AAAA3", brl()),
            asset(STOCK_B, AssetKind::StockBr, "BBBB3", brl()),
            asset(ETF, AssetKind::EtfBr, "ETFA11", brl()),
            asset(BDR, AssetKind::Bdr, "BDRA34", brl()),
            asset(FII, AssetKind::Fii, "FIIA11", brl()),
            asset(FIAGRO, AssetKind::Fiagro, "AGRO11", brl()),
            asset(BTC, AssetKind::Crypto, "BTC", brl()),
            asset(ETH, AssetKind::Crypto, "ETH", brl()),
            asset(USDT, AssetKind::Stablecoin, "USDT", brl()),
            asset(US_STOCK, AssetKind::StockForeign, "USAA", usd()),
            asset(TREASURY, AssetKind::Treasury, "TESOURO-2029", brl()),
            asset(BANK_BOND, AssetKind::BankBond, "CDB-ALFA", brl()),
            asset(EXEMPT_BOND, AssetKind::ExemptBond, "LCI-ALFA", brl()),
            asset(US_ETF, AssetKind::EtfForeign, "USET", usd()),
            asset(FUND, AssetKind::Fund, "FUNDO-ALFA", brl()),
        ]
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
        Self { accounts, assets }
    }
}

/// Builds ledger entries with increasing ids.
#[derive(Default)]
pub struct Ledger {
    pub entries: Vec<LedgerEntry>,
}

impl Ledger {
    fn push(&mut self, mut entry: LedgerEntry) -> i64 {
        entry.id = self.entries.len() as i64 + 1;
        entry.fingerprint = format!("fp-{}", entry.id);
        let id = entry.id;
        self.entries.push(entry);
        id
    }

    fn blank(account_id: i64, on: Date, entry_type: EntryType, sequence: i64) -> LedgerEntry {
        LedgerEntry {
            id: 0,
            account_id,
            date: on,
            settlement_date: None,
            sequence,
            entry_type,
            asset_id: None,
            quantity: None,
            unit_price: None,
            gross_amount: None,
            fees: None,
            tax_withheld: None,
            net_amount: Decimal::ZERO,
            currency: Currency::brl(),
            fx_rate: None,
            counterpart_account_id: None,
            related_entry_id: None,
            external_id: None,
            fingerprint: String::new(),
            source: EntrySource::Manual,
            notes: None,
            created_by: "test".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
            voided_at: None,
            voided_by: None,
            void_reason: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn trade(
        &mut self,
        account_id: i64,
        on: Date,
        entry_type: EntryType,
        asset_id: i64,
        qty: &str,
        price: &str,
        fees: &str,
    ) -> &mut LedgerEntry {
        let sequence = if entry_type == EntryType::Buy { 30 } else { 50 };
        let mut entry = Self::blank(account_id, on, entry_type, sequence);
        let gross = d(qty) * d(price);
        entry.asset_id = Some(asset_id);
        entry.quantity = Some(d(qty));
        entry.unit_price = Some(d(price));
        entry.gross_amount = Some(gross);
        entry.fees = Some(d(fees));
        entry.net_amount = if entry_type == EntryType::Buy {
            gross + d(fees)
        } else {
            gross - d(fees)
        };
        self.push(entry);
        self.entries.last_mut().unwrap()
    }

    pub fn buy(&mut self, account_id: i64, on: Date, asset_id: i64, qty: &str, price: &str) -> i64 {
        self.trade(account_id, on, EntryType::Buy, asset_id, qty, price, "0")
            .id
    }

    pub fn buy_with_fees(
        &mut self,
        account_id: i64,
        on: Date,
        asset_id: i64,
        qty: &str,
        price: &str,
        fees: &str,
    ) -> i64 {
        self.trade(account_id, on, EntryType::Buy, asset_id, qty, price, fees)
            .id
    }

    pub fn sell(
        &mut self,
        account_id: i64,
        on: Date,
        asset_id: i64,
        qty: &str,
        price: &str,
    ) -> i64 {
        self.trade(account_id, on, EntryType::Sell, asset_id, qty, price, "0")
            .id
    }

    pub fn sell_with_fees(
        &mut self,
        account_id: i64,
        on: Date,
        asset_id: i64,
        qty: &str,
        price: &str,
        fees: &str,
    ) -> i64 {
        self.trade(account_id, on, EntryType::Sell, asset_id, qty, price, fees)
            .id
    }

    /// A sale with income tax withheld at source recorded on the entry.
    pub fn sell_with_irrf(
        &mut self,
        account_id: i64,
        on: Date,
        asset_id: i64,
        qty: &str,
        price: &str,
        irrf: &str,
    ) -> i64 {
        let entry = self.trade(account_id, on, EntryType::Sell, asset_id, qty, price, "0");
        entry.tax_withheld = Some(d(irrf));
        entry.net_amount -= d(irrf);
        entry.id
    }

    pub fn redeem(
        &mut self,
        account_id: i64,
        on: Date,
        asset_id: i64,
        qty: &str,
        price: &str,
    ) -> i64 {
        self.trade(
            account_id,
            on,
            EntryType::Redemption,
            asset_id,
            qty,
            price,
            "0",
        )
        .id
    }

    /// A trade in US dollars, with the PTAX rate of the day.
    #[allow(clippy::too_many_arguments)]
    pub fn trade_fx(
        &mut self,
        account_id: i64,
        on: Date,
        entry_type: EntryType,
        asset_id: i64,
        qty: &str,
        price: &str,
        fx_rate: &str,
    ) -> i64 {
        let entry = self.trade(account_id, on, entry_type, asset_id, qty, price, "0");
        entry.currency = Currency::usd();
        entry.fx_rate = Some(d(fx_rate));
        entry.id
    }

    /// An income entry (dividend, JCP, distribution, interest, lending fee).
    pub fn income(
        &mut self,
        account_id: i64,
        on: Date,
        entry_type: EntryType,
        asset_id: i64,
        gross: &str,
        withheld: &str,
    ) -> i64 {
        let mut entry = Self::blank(account_id, on, entry_type, 40);
        entry.asset_id = Some(asset_id);
        entry.gross_amount = Some(d(gross));
        entry.tax_withheld = Some(d(withheld));
        entry.net_amount = d(gross) - d(withheld);
        self.push(entry)
    }

    /// An income entry in US dollars, with the PTAX rate of the day.
    #[allow(clippy::too_many_arguments)]
    pub fn income_fx(
        &mut self,
        account_id: i64,
        on: Date,
        entry_type: EntryType,
        asset_id: i64,
        gross: &str,
        withheld: &str,
        fx_rate: &str,
    ) -> i64 {
        let id = self.income(account_id, on, entry_type, asset_id, gross, withheld);
        let entry = self.entries.last_mut().unwrap();
        entry.currency = Currency::usd();
        entry.fx_rate = Some(d(fx_rate));
        id
    }

    /// A staking reward: quantity received and its market value on the day.
    pub fn reward(&mut self, account_id: i64, on: Date, asset_id: i64, qty: &str, value: &str) {
        let mut entry = Self::blank(account_id, on, EntryType::Reward, 30);
        entry.asset_id = Some(asset_id);
        entry.quantity = Some(d(qty));
        entry.gross_amount = Some(d(value));
        entry.net_amount = d(value);
        self.push(entry);
    }

    /// A network fee paid in the asset itself (phase 8): quantity, no money.
    pub fn fee_in_kind(&mut self, account_id: i64, on: Date, asset_id: i64, qty: &str) -> i64 {
        let mut entry = Self::blank(account_id, on, EntryType::Fee, 60);
        entry.asset_id = Some(asset_id);
        entry.quantity = Some(d(qty));
        self.push(entry)
    }

    /// A fee paid in money.
    pub fn cash_fee(&mut self, account_id: i64, on: Date, amount: &str) -> i64 {
        let mut entry = Self::blank(account_id, on, EntryType::Fee, 60);
        entry.net_amount = d(amount);
        self.push(entry)
    }

    pub fn last_mut(&mut self) -> &mut LedgerEntry {
        self.entries.last_mut().unwrap()
    }
}

/// Everything an assessment reads, owned, so a test can borrow a [`TaxContext`] from it.
pub struct Case {
    pub world: World,
    pub entries: Vec<LedgerEntry>,
    pub gains: Vec<RealizedGain>,
    pub carryforwards: Vec<LossCarryforward>,
    pub payments: Vec<TaxPayment>,
    pub fx_rates: Vec<FxRate>,
    pub calendar: BusinessCalendar,
}

impl Case {
    pub fn new(ledger: Ledger) -> Self {
        Self::in_world(World::default(), ledger)
    }

    pub fn in_world(world: World, ledger: Ledger) -> Self {
        let state = reprocess_ledger(&ledger.entries, &world.accounts, &world.assets, None)
            .expect("the synthetic ledger reprocesses");
        Self {
            world,
            entries: ledger.entries,
            gains: state.realized_gains,
            carryforwards: Vec::new(),
            payments: Vec::new(),
            fx_rates: Vec::new(),
            calendar: BusinessCalendar::br_national(2023, 2028),
        }
    }

    pub fn ctx(&self) -> TaxContext<'_> {
        TaxContext {
            entries: &self.entries,
            accounts: &self.world.accounts,
            assets: &self.world.assets,
            gains: &self.gains,
            carryforwards: &self.carryforwards,
            payments: &self.payments,
            fx_rates: &self.fx_rates,
        }
    }
}

/// A PTAX rate of the US dollar for a day.
pub fn usd_rate(on: Date, buy: &str, sell: &str) -> FxRate {
    FxRate {
        currency: Currency::usd(),
        date: on,
        buy: d(buy),
        sell: d(sell),
        source: "test".to_string(),
        collected_at: "2026-01-01T00:00:00Z".to_string(),
    }
}
