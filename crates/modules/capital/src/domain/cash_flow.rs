//! `CashFlow`: what came in and went out over some days, shown in one currency (BAR-43 spec §3.5;
//! BAR-44 plan R8). The days are any range, so that a month and a week are added up alike.

use std::cmp::Reverse;

use barras_kernel::currencies::CURRENCIES;
use barras_kernel::{Currency, Month, TimeZone};
use time::{Date, Duration};

use crate::domain::capital_figure::added_by_key;
use crate::domain::category_choice::CategoryChoice;
use crate::domain::conversion::DayRates;
use crate::domain::exchange_rate::{Attribution, ExchangeRate};
use crate::domain::figure::{Figure, FigureTooLarge};
use crate::domain::transaction_kind::TransactionKind;

/// Whole days as a person lives them: from the first one's midnight in their time zone to the end
/// of the last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaysInZone {
    pub first: Date,
    pub last: Date,
    pub zone: TimeZone,
}

impl DaysInZone {
    pub fn of_month(month: Month, zone: TimeZone) -> Self {
        Self {
            first: month.first_day(),
            last: month.last_day(),
            zone,
        }
    }

    /// The week `day` is in, from its Monday to its Sunday (BAR-43 spec §3.6).
    pub fn of_week(day: Date, zone: TimeZone) -> Self {
        let since_monday = i64::from(day.weekday().number_days_from_monday());
        let first = day.saturating_sub(Duration::days(since_monday));
        Self {
            first,
            last: first.saturating_add(Duration::days(6)),
            zone,
        }
    }
}

/// The income or the expenses of one category, in one currency, on one Bogotá day, the day the rate
/// they convert at is of. It is the part that is converted and rounded once: every figure adds such
/// parts, so that all of them agree to the cent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategorySum {
    /// It says the kind too.
    pub category: CategoryChoice,
    pub currency: Currency,
    pub day: Date,
    pub amount: Figure,
}

/// What was spent on one category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CategoryExpense {
    pub category: CategoryChoice,
    pub amount: Figure,
}

/// What came in and went out, in `currency`. The categories add up to the expenses, to the cent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CashFlow {
    pub currency: Currency,
    pub income: Figure,
    pub expenses: Figure,
    /// The income less the expenses, below 0 when more went out than came in.
    pub left: Figure,
    /// The categories with an expense, the largest first.
    pub by_category: Vec<CategoryExpense>,
}

/// What came in and went out over some days, in every currency it can be shown in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CashFlows {
    /// One per offered currency with a rate today and on the day of every sum it shows, the peso's
    /// always among them, in the order of the offered list. A currency that lacks one of those
    /// rates is left out, rather than shown with a part missing.
    pub converted: Vec<CashFlow>,
    /// The sums whose currency had no rate on their day, which no other figure counts: one per
    /// currency, in that currency.
    pub unconverted: Vec<CashFlow>,
    /// Whom the rates are owed to, each once.
    pub sources: Vec<Attribution>,
}

impl CashFlows {
    /// Shows `sums` in every currency. `rates` are those in force on `today`, the Bogotá day, and on
    /// the day of each sum.
    pub fn of(
        today: Date,
        sums: &[CategorySum],
        rates: &[ExchangeRate],
    ) -> Result<Self, FigureTooLarge> {
        let todays = DayRates::of(today, rates);
        let (rated, unrated): (Vec<DatedSum>, Vec<DatedSum>) = sums
            .iter()
            .map(|sum| (*sum, DayRates::of(sum.day, rates)))
            .partition(|(sum, rates)| rates.has(sum.currency));
        let offered = CURRENCIES
            .into_iter()
            .filter(|currency| todays.has(*currency));
        let converted = offered.filter_map(|currency| shown_in(currency, &rated).transpose());
        let unrated = unrated
            .iter()
            .map(|(sum, _)| (sum.currency, (sum.category, sum.amount)));
        let unconverted = by_currency(unrated).into_iter();
        let owed = rates.iter().flat_map(|rate| &rate.attributions);
        Ok(Self {
            converted: converted.collect::<Result<_, _>>()?,
            unconverted: unconverted
                .map(|(currency, parts)| CashFlow::adding_up(currency, parts))
                .collect::<Result<_, _>>()?,
            sources: Attribution::each_once(owed),
        })
    }
}

/// A sum with the rates of its day.
type DatedSum = (CategorySum, DayRates);

/// What a figure adds: some money of a category.
type Part = (CategoryChoice, Figure);

/// Every sum in one currency, each converted and rounded by itself, then added. `None` when that
/// currency has no rate on the day of one of them.
fn shown_in(currency: Currency, sums: &[DatedSum]) -> Result<Option<CashFlow>, FigureTooLarge> {
    let part = |(sum, rates): &DatedSum| {
        let amount = rates.convert(sum.amount, sum.currency, currency)?;
        Ok(amount.map(|amount| (sum.category, amount)))
    };
    let parts: Option<Vec<Part>> = sums.iter().map(part).collect::<Result<_, _>>()?;
    parts
        .map(|parts| CashFlow::adding_up(currency, parts))
        .transpose()
}

/// The parts of each currency, in the order each first comes.
fn by_currency(parts: impl Iterator<Item = (Currency, Part)>) -> Vec<(Currency, Vec<Part>)> {
    let mut grouped: Vec<(Currency, Vec<Part>)> = Vec::new();
    for (currency, part) in parts {
        match grouped.iter_mut().find(|(known, _)| *known == currency) {
            Some((_, group)) => group.push(part),
            None => grouped.push((currency, vec![part])),
        }
    }
    grouped
}

impl CashFlow {
    /// Adds up `parts`, which are in `currency` already.
    fn adding_up(currency: Currency, parts: Vec<Part>) -> Result<Self, FigureTooLarge> {
        let (income, spent): (Vec<Part>, Vec<Part>) = parts
            .into_iter()
            .partition(|(category, _)| category.kind() == TransactionKind::Income);
        let total = |parts: &[Part]| {
            let mut amounts = parts.iter().map(|(_, amount)| *amount);
            amounts.try_fold(Figure::ZERO, Figure::checked_add)
        };
        let (income, expenses) = (total(&income)?, total(&spent)?);
        let mut by_category: Vec<CategoryExpense> = added_by_key(spent.into_iter())?
            .into_iter()
            .map(|(category, amount)| CategoryExpense { category, amount })
            .collect();
        by_category.sort_by_key(|expense| Reverse(expense.amount));
        Ok(Self {
            currency,
            income,
            expenses,
            left: income.checked_sub(expenses)?,
            by_category,
        })
    }
}

#[cfg(test)]
mod tests;
