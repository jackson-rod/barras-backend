//! `Options`: every catalog the onboarding and the settings offer, from the module's code.

use barras_kernel::Institution;
use barras_kernel::fixed_code::FixedCode;
use barras_settings::application;
use barras_settings::domain::budget_plan::BudgetPlan;
use barras_settings::domain::crypto::Crypto;
use serde::Serialize;
use utoipa::ToSchema;

use super::currency_code;

/// The codes a person may pick now, in the order the app shows them; the app holds the text
/// of each in its own languages. A code retired since is not here, though a person who picked
/// it before keeps it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Options {
    /// The currencies a person may show amounts in and give their income and expenses in.
    currencies: Vec<String>,
    /// The currency the app shows amounts in when the person chose none.
    default_display_currency: String,
    cryptos: Vec<OptionCrypto>,
    /// How interested a person is in stocks.
    stock_interests: Vec<&'static str>,
    institutions: Vec<OptionInstitution>,
    /// The kinds of fixed monthly expenses.
    expense_kinds: Vec<&'static str>,
    budget_plans: Vec<OptionBudgetPlan>,
    /// The financial goals.
    goals: Vec<&'static str>,
    /// The languages the app speaks.
    languages: Vec<&'static str>,
    /// The periods over which Home shows the change of the person's capital.
    home_periods: Vec<&'static str>,
    /// The tours of the app.
    tours: Vec<&'static str>,
}

/// A cryptocurrency a person may follow.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OptionCrypto {
    code: &'static str,
    /// Its ticker, as `BTC`; `null` for `other`.
    ticker: Option<&'static str>,
}

/// A bank, wallet or broker a person may use.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OptionInstitution {
    code: &'static str,
    /// Its group: `bank`, `neobank_or_wallet`, `exchange_or_broker` or `other`.
    group: &'static str,
    /// Its name, which the app shows as it is; `null` for `other`, which the app names in its
    /// own languages.
    name: Option<&'static str>,
}

/// A budget plan, with its split; `custom`'s is the person's own, so its shares are `null`.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OptionBudgetPlan {
    code: &'static str,
    spending: Option<u8>,
    saving: Option<u8>,
    investing: Option<u8>,
}

fn codes<T: FixedCode>(items: Vec<T>) -> Vec<&'static str> {
    items.into_iter().map(FixedCode::code).collect()
}

impl From<Crypto> for OptionCrypto {
    fn from(crypto: Crypto) -> Self {
        Self {
            code: crypto.code(),
            ticker: crypto.ticker(),
        }
    }
}

impl From<Institution> for OptionInstitution {
    fn from(institution: Institution) -> Self {
        Self {
            code: institution.code(),
            group: institution.group().code(),
            name: institution.name(),
        }
    }
}

impl From<BudgetPlan> for OptionBudgetPlan {
    fn from(plan: BudgetPlan) -> Self {
        let split = plan.split();
        Self {
            code: plan.code(),
            spending: split.map(|split| split.spending),
            saving: split.map(|split| split.saving),
            investing: split.map(|split| split.investing),
        }
    }
}

impl From<application::Options> for Options {
    fn from(options: application::Options) -> Self {
        Self {
            currencies: options.currencies.into_iter().map(currency_code).collect(),
            default_display_currency: currency_code(options.default_display_currency),
            cryptos: options
                .cryptos
                .into_iter()
                .map(OptionCrypto::from)
                .collect(),
            stock_interests: codes(options.stock_interests),
            institutions: options
                .institutions
                .into_iter()
                .map(OptionInstitution::from)
                .collect(),
            expense_kinds: codes(options.expense_kinds),
            budget_plans: options
                .budget_plans
                .into_iter()
                .map(OptionBudgetPlan::from)
                .collect(),
            goals: codes(options.goals),
            languages: codes(options.languages),
            home_periods: codes(options.home_periods),
            tours: codes(options.tours),
        }
    }
}
