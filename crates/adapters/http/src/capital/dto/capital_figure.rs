//! `CapitalFigure`: a person's capital in one currency, as Home's route answers it.

use barras_capital::domain::change::Change;
use barras_capital::domain::dashboard::CurrencyBlock;
use barras_capital::domain::periods::Periods;
use barras_capital::domain::{capital_figure, dashboard_holding};
use barras_kernel::fixed_code::FixedCode;
use serde::Serialize;
use utoipa::ToSchema;

/// The person's capital in one currency. The classes add up to the total. Each holding is converted
/// and rounded by itself, so the holdings of a class may differ from it by some cents.
// No `Debug`: it holds what a person owns, as each schema of this file does.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CapitalFigure {
    #[schema(pattern = "^[A-Z]{3}$")]
    currency: String,
    /// All that is held, as a decimal string with two places; below zero when the accounts owe
    /// more than the rest is worth.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    total: String,
    change: CapitalChange,
    /// The capital of each class: always `crypto`, `stocks` and `bank`, in that order.
    classes: Vec<ClassFigure>,
    /// What each holding is worth in this currency, in the order of the dashboard's `holdings`.
    holdings: Vec<HoldingFigure>,
}

/// How much a figure changed since the end of an earlier day, with what was bought and sold in
/// between. A period is `null` when nothing is known of its day, and when that day has no rate for
/// this currency or for one that counts in the figure now or counted in it then.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CapitalChange {
    /// Since yesterday.
    one_day: Option<PeriodChange>,
    /// Since 7 days ago.
    seven_days: Option<PeriodChange>,
    /// Since 30 days ago.
    thirty_days: Option<PeriodChange>,
}

/// How much a figure changed in a period.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PeriodChange {
    /// The money it went up by, or down when below zero, as a decimal string with two places.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    amount: String,
    /// The same as a percent of what it was, with two places. `null` when it was nothing or
    /// below zero, and when the percent is too large to say.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    percent: Option<String>,
}

/// The capital of one class.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClassFigure {
    /// `crypto`, `stocks` or `bank`, which counts every account.
    class: String,
    /// What is held of it, as a decimal string with two places. That of `bank` is below zero when
    /// the accounts owe more than the rest of it is worth.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    value: String,
    change: CapitalChange,
}

/// What one holding is worth in the currency of the figures.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HoldingFigure {
    /// The id of the holding in the dashboard's `holdings`.
    #[schema(format = "uuid")]
    id: String,
    /// Its value, as a decimal string with two places; that of an account may be below zero.
    /// `null` when its own currency has no rate today.
    #[schema(pattern = r"^-?[0-9]{1,26}\.[0-9]{2}$")]
    value: Option<String>,
}

impl From<CurrencyBlock> for CapitalFigure {
    fn from(block: CurrencyBlock) -> Self {
        let capital = block.capital;
        Self {
            currency: capital.currency.as_str().to_owned(),
            total: capital.total.value.amount().to_string(),
            change: capital.total.change.into(),
            classes: capital.classes.into_iter().map(Into::into).collect(),
            holdings: block.holdings.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<Periods<Option<Change>>> for CapitalChange {
    fn from(change: Periods<Option<Change>>) -> Self {
        let Periods {
            one_day,
            seven_days,
            thirty_days,
        } = change.map(|change| change.map(PeriodChange::from));
        Self {
            one_day,
            seven_days,
            thirty_days,
        }
    }
}

impl From<Change> for PeriodChange {
    fn from(change: Change) -> Self {
        Self {
            amount: change.amount.amount().to_string(),
            percent: change.percent.map(|percent| percent.decimal().to_string()),
        }
    }
}

impl From<capital_figure::ClassFigure> for ClassFigure {
    fn from(class: capital_figure::ClassFigure) -> Self {
        Self {
            class: class.class.code().to_owned(),
            value: class.figure.value.amount().to_string(),
            change: class.figure.change.into(),
        }
    }
}

impl From<dashboard_holding::HoldingFigure> for HoldingFigure {
    fn from(holding: dashboard_holding::HoldingFigure) -> Self {
        Self {
            id: holding.id.to_string(),
            value: holding.value.map(|value| value.amount().to_string()),
        }
    }
}
