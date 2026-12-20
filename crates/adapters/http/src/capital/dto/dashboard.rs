//! `Dashboard`: everything Home shows, as its route answers it (BAR-22 spec §3.11).

use barras_capital::domain::exchange_rate::Attribution;
use barras_capital::domain::{capital_figure, dashboard, dashboard_holding};
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

use super::activity::Activity;
use super::capital_figure::CapitalFigure;
use super::dashboard_holding::Holding;

/// Everything Home shows of the signed-in person's capital, in every currency at once: the app
/// shows the figures of the display currency, or those of COP when that one has none, and does no
/// arithmetic with money.
// No `Debug`: it holds all a person owns.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Dashboard {
    /// Today in Bogotá, the day of the figures.
    #[schema(format = "date")]
    day: String,
    /// The currencies of `figures`, in the same order: the offered ones with a rate today, COP
    /// always among them.
    #[schema(pattern = "^[A-Z]{3}$")]
    currencies: Vec<String>,
    /// What is held in a currency without a rate today, which no figure counts.
    unconverted: Vec<UnconvertedSum>,
    /// The capital in each currency of `currencies`.
    figures: Vec<CapitalFigure>,
    /// How many holdings each class has: always `crypto`, `stocks` and `bank`, in that order.
    classes: Vec<ClassCount>,
    /// The active accounts and investments: by class, then by value in COP, largest first.
    holdings: Vec<Holding>,
    /// The 10 latest movements, newest first, without the price updates. Those of an archived
    /// investment count.
    activity: Vec<Activity>,
    /// Whom the rates of the figures are owed to, which the screen that shows them must say.
    sources: Vec<RateAttribution>,
}

/// What is held in a currency without a rate today.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnconvertedSum {
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// The money held in that currency, 0 or more, as a decimal string with two places.
    #[schema(pattern = r"^[0-9]{1,26}\.[0-9]{2}$")]
    amount: String,
}

/// How many holdings a class has.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClassCount {
    /// `crypto`, `stocks` or `bank`.
    class: String,
    /// The active investments of the class.
    investments: usize,
    /// The active accounts of the class: they all count as `bank`.
    accounts: usize,
}

/// Whom the rates are owed to.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RateAttribution {
    /// The source, named as it asks to be.
    source: String,
    /// The sentence to show beside the figures.
    text: String,
    /// The page the sentence links to.
    #[schema(format = "uri")]
    link: String,
}

impl From<dashboard::Dashboard> for Dashboard {
    fn from(dashboard: dashboard::Dashboard) -> Self {
        let currencies = dashboard.blocks.iter().map(|block| block.capital.currency);
        Self {
            day: dashboard.day.to_string(),
            currencies: currencies
                .map(|currency| currency.as_str().to_owned())
                .collect(),
            unconverted: dashboard.unconverted.into_iter().map(Into::into).collect(),
            figures: dashboard.blocks.into_iter().map(Into::into).collect(),
            classes: dashboard.classes.into_iter().map(Into::into).collect(),
            holdings: dashboard.holdings.into_iter().map(Into::into).collect(),
            activity: dashboard.activity.into_iter().map(Into::into).collect(),
            sources: dashboard.sources.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<capital_figure::UnconvertedSum> for UnconvertedSum {
    fn from(sum: capital_figure::UnconvertedSum) -> Self {
        Self {
            currency: sum.currency.as_str().to_owned(),
            amount: sum.amount.amount().to_string(),
        }
    }
}

impl From<dashboard_holding::ClassCount> for ClassCount {
    fn from(count: dashboard_holding::ClassCount) -> Self {
        Self {
            class: count.class.code().to_owned(),
            investments: count.investments,
            accounts: count.accounts,
        }
    }
}

impl From<Attribution> for RateAttribution {
    fn from(attribution: Attribution) -> Self {
        Self {
            source: attribution.source.to_owned(),
            text: attribution.text.to_owned(),
            link: attribution.link.to_owned(),
        }
    }
}
