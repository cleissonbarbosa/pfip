//! Rounding of the results for display. The assessment carries exact decimals from one
//! period to the next; what reaches the person is rounded to cents here, half to even, as
//! in the rest of the platform. Taxes are already whole cents, with the fractions dropped.

use pfip_domain::round_output_2;
use rust_decimal::Decimal;

use crate::annual::{
    AssetItem, BalanceAccountResult, IncomeBlock, MinimumTaxComponents, TaxYearReport,
};
use crate::darf::Darf;
use crate::estimate::{SaleEstimate, SalesEstimate};
use crate::foreign::ForeignYearAssessment;
use crate::income::WithholdingCheck;
use crate::monthly::{CategoryAssessment, MonthAssessment, TaxOperation};

/// Rounds every amount in reais of a result to cents, for display.
pub trait RoundOutput {
    fn round_output(&mut self);

    /// The same value, rounded for display.
    fn rounded(mut self) -> Self
    where
        Self: Sized,
    {
        self.round_output();
        self
    }
}

fn r2(value: &mut Decimal) {
    *value = round_output_2(*value);
}

fn r2_opt(value: &mut Option<Decimal>) {
    if let Some(inner) = value {
        r2(inner);
    }
}

impl<T: RoundOutput> RoundOutput for Vec<T> {
    fn round_output(&mut self) {
        for item in self {
            item.round_output();
        }
    }
}

impl RoundOutput for TaxOperation {
    fn round_output(&mut self) {
        r2(&mut self.sale_brl);
        r2(&mut self.fees_brl);
        r2(&mut self.cost_brl);
        r2(&mut self.result_brl);
    }
}

impl RoundOutput for CategoryAssessment {
    fn round_output(&mut self) {
        r2(&mut self.sales_total_brl);
        r2(&mut self.result_brl);
        r2(&mut self.exempt_gain_brl);
        r2(&mut self.loss_before_brl);
        r2(&mut self.loss_used_brl);
        r2(&mut self.loss_after_brl);
        r2(&mut self.tax_base_brl);
        for line in &mut self.lines {
            r2(&mut line.sales_total_brl);
            r2(&mut line.result_brl);
        }
        if let Some(exemption) = &mut self.exemption {
            r2(&mut exemption.sales_total_brl);
        }
        if let Some(reporting) = &mut self.reporting {
            r2(&mut reporting.operations_total_brl);
        }
    }
}

impl RoundOutput for MonthAssessment {
    fn round_output(&mut self) {
        self.categories.round_output();
        self.operations.round_output();
        r2(&mut self.irrf.recorded_brl);
        r2(&mut self.irrf.expected_brl);
        r2(&mut self.irrf.balance_before_brl);
        r2(&mut self.irrf.used_brl);
        r2(&mut self.irrf.balance_after_brl);
        r2(&mut self.exchange_tax_brl);
        r2(&mut self.exchange_tax_due_brl);
        r2(&mut self.crypto_tax_due_brl);
    }
}

impl RoundOutput for Darf {
    fn round_output(&mut self) {
        r2(&mut self.amount_brl);
        r2(&mut self.carried_in_brl);
        r2(&mut self.total_brl);
        r2(&mut self.paid_brl);
        r2(&mut self.balance_brl);
        for payment in &mut self.payments {
            r2(&mut payment.amount_brl);
        }
    }
}

impl RoundOutput for ForeignYearAssessment {
    fn round_output(&mut self) {
        r2(&mut self.sales_total_brl);
        r2(&mut self.income_brl);
        r2(&mut self.gains_brl);
        r2(&mut self.losses_brl);
        r2(&mut self.result_brl);
        r2(&mut self.loss_before_brl);
        r2(&mut self.loss_used_brl);
        r2(&mut self.loss_after_brl);
        r2(&mut self.tax_base_brl);
        r2(&mut self.tax_before_credit_brl);
        r2(&mut self.foreign_tax_paid_brl);
        r2(&mut self.foreign_tax_credit_brl);
        r2(&mut self.tax_brl);
        for credit in &mut self.credits {
            r2(&mut credit.gross_brl);
            r2(&mut credit.withheld_brl);
            r2(&mut credit.limit_brl);
            r2(&mut credit.credit_brl);
        }
    }
}

impl RoundOutput for WithholdingCheck {
    fn round_output(&mut self) {
        r2(&mut self.expected_brl);
        r2(&mut self.recorded_brl);
        r2(&mut self.difference_brl);
    }
}

impl RoundOutput for SaleEstimate {
    fn round_output(&mut self) {
        r2(&mut self.sale_brl);
        r2(&mut self.cost_brl);
        r2(&mut self.gain_brl);
        r2(&mut self.tax_brl);
        r2(&mut self.effective_rate_pct);
        r2(&mut self.loss_used_brl);
        if let Some(effect) = &mut self.month_effect {
            r2(&mut effect.sales_before_brl);
            r2(&mut effect.sales_after_brl);
        }
    }
}

impl RoundOutput for SalesEstimate {
    fn round_output(&mut self) {
        r2(&mut self.total_tax_brl);
        for item in &mut self.items {
            item.estimate.round_output();
            r2(&mut item.apportioned_tax_brl);
        }
    }
}

impl RoundOutput for AssetItem {
    fn round_output(&mut self) {
        r2(&mut self.cost_start_brl);
        r2(&mut self.cost_end_brl);
    }
}

impl RoundOutput for IncomeBlock {
    fn round_output(&mut self) {
        // The total is the sum of the exact lines, rounded once.
        r2(&mut self.total_brl);
        for item in &mut self.items {
            r2(&mut item.amount_brl);
            r2(&mut item.gross_brl);
            r2(&mut item.withheld_brl);
        }
    }
}

impl RoundOutput for BalanceAccountResult {
    fn round_output(&mut self) {
        r2_opt(&mut self.value_start_brl);
        r2_opt(&mut self.value_end_brl);
        r2(&mut self.net_deposits_brl);
        r2_opt(&mut self.declared_result_brl);
    }
}

impl RoundOutput for MinimumTaxComponents {
    fn round_output(&mut self) {
        r2(&mut self.dividends_brl);
        r2(&mut self.jcp_brl);
        r2(&mut self.exchange_net_result_brl);
        r2(&mut self.foreign_result_brl);
        r2(&mut self.dividend_tax_withheld_brl);
    }
}

impl RoundOutput for TaxYearReport {
    fn round_output(&mut self) {
        self.assets.round_output();
        self.exempt_income.round_output();
        self.exclusive_income.round_output();
        self.review_income.round_output();
        for row in &mut self.variable_income {
            for category in &mut row.categories {
                r2(&mut category.result_brl);
                r2(&mut category.exempt_gain_brl);
                r2(&mut category.loss_used_brl);
                r2(&mut category.tax_base_brl);
                r2(&mut category.tax_brl);
            }
            r2(&mut row.irrf_recorded_brl);
            r2(&mut row.irrf_used_brl);
            r2(&mut row.tax_due_brl);
            r2(&mut row.paid_brl);
        }
        for row in &mut self.crypto {
            r2(&mut row.sales_total_brl);
            r2(&mut row.result_brl);
            r2(&mut row.exempt_gain_brl);
            r2(&mut row.tax_base_brl);
            r2(&mut row.tax_brl);
            r2(&mut row.paid_brl);
        }
        self.foreign.round_output();
        for balance in &mut self.loss_balances {
            r2(&mut balance.loss_brl);
        }
        r2(&mut self.irrf_unused_brl);
        self.withholding_checks.round_output();
        self.balance_accounts.round_output();
        self.minimum_tax_components.round_output();
    }
}
