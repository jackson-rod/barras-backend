//! `BankRates`: what each bank pays for savings (BAR-32 spec §3.13; BAR-39 plan R10).

use barras_indicators::application::ListBankRatesOutput;
use barras_indicators::domain::bank_rate::{self, InstitutionRates, TermRate};
use barras_kernel::fixed_code::FixedCode as _;
use serde::Serialize;
use utoipa::ToSchema;

use super::attribution::{IndicatorsAttribution, credited};

/// What the banks pay for savings and for CDTs, as each reported it last.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BankRates {
    /// In the order of the institutions of `GET /api/v1/options`. A bank that reported nothing in
    /// the last 30 days is not among them.
    items: Vec<InstitutionBankRates>,
    /// Whom the rates are owed to, which the screen that shows them must say; empty when there are
    /// none.
    sources: Vec<IndicatorsAttribution>,
}

/// The rates of a bank, each effective annual, in percent.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstitutionBankRates {
    /// The bank's code, one of the institutions of `GET /api/v1/options`.
    #[schema(example = "nu")]
    institution: &'static str,
    /// Its name, which the app shows as it is.
    #[schema(example = "Nu")]
    name: Option<&'static str>,
    /// What its savings accounts pay; `null` when it reported none.
    savings: Option<SavingsRate>,
    /// What its CDTs pay; `null` when it reported none.
    cdt: Option<CdtRates>,
}

/// What a bank's savings accounts pay.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SavingsRate {
    #[schema(pattern = r"^\d+\.\d{2}$", example = "8.65")]
    rate: String,
    /// The day the bank reported it for.
    #[schema(format = "date")]
    cut_date: String,
}

/// What a bank's CDTs pay, by their term.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CdtRates {
    /// The day the bank reported them for.
    #[schema(format = "date")]
    cut_date: String,
    /// The shortest first. A term of which the bank took nothing that day is not among them.
    terms: Vec<CdtTermRate>,
}

/// What a bank's CDTs of a term pay.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CdtTermRate {
    /// The shortest term, in days.
    #[schema(example = 90)]
    min_days: u16,
    /// The longest, in days, the same as `minDays` for a term of one length; `null` for one with
    /// no end.
    #[schema(example = 90)]
    max_days: Option<u16>,
    #[schema(pattern = r"^\d+\.\d{2}$", example = "9.10")]
    rate: String,
}

impl From<ListBankRatesOutput> for BankRates {
    fn from(output: ListBankRatesOutput) -> Self {
        Self {
            items: output.items.into_iter().map(Into::into).collect(),
            sources: credited(output.sources),
        }
    }
}

impl From<InstitutionRates> for InstitutionBankRates {
    fn from(rates: InstitutionRates) -> Self {
        Self {
            institution: rates.institution.code(),
            name: rates.institution.name(),
            savings: rates.savings.map(Into::into),
            cdt: rates.cdt.map(Into::into),
        }
    }
}

impl From<bank_rate::SavingsRate> for SavingsRate {
    fn from(savings: bank_rate::SavingsRate) -> Self {
        Self {
            rate: savings.rate.to_string(),
            cut_date: savings.cut_date.to_string(),
        }
    }
}

impl From<bank_rate::CdtRates> for CdtRates {
    fn from(cdt: bank_rate::CdtRates) -> Self {
        Self {
            cut_date: cdt.cut_date.to_string(),
            terms: cdt.terms.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<TermRate> for CdtTermRate {
    fn from(term: TermRate) -> Self {
        Self {
            min_days: term.term.min_days(),
            max_days: term.term.max_days(),
            rate: term.rate.to_string(),
        }
    }
}
