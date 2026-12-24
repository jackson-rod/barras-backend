//! `CapitalFigure`: what a person holds, shown in one currency, and how much it changed (BAR-22
//! spec §3.8, §3.10, §3.11). `DayCapital` is what it is computed from.

use barras_kernel::Currency;
use barras_kernel::currencies::CURRENCIES;
use barras_kernel::fixed_code::FixedCode;

use crate::domain::asset_class::AssetClass;
use crate::domain::change::Change;
use crate::domain::conversion::DayRates;
use crate::domain::figure::{Figure, FigureTooLarge};
use crate::domain::periods::Periods;

/// What is held of one class in one currency, in that currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassSum {
    pub class: AssetClass,
    pub currency: Currency,
    pub amount: Figure,
}

/// What is held in a currency without a rate, all classes together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnconvertedSum {
    pub currency: Currency,
    pub amount: Figure,
}

/// A figure of today, with its change over each period: `None` when that cannot be measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measured {
    pub value: Figure,
    pub change: Periods<Option<Change>>,
}

/// The figure of one class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassFigure {
    pub class: AssetClass,
    pub figure: Measured,
}

/// What a person holds, shown in `currency`: the total, and every class in the order of
/// `AssetClass::ALL`, the empty ones included. The classes add up to the total to the cent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapitalFigure {
    pub currency: Currency,
    pub total: Measured,
    pub classes: Vec<ClassFigure>,
}

/// What a person held on one day, as far as it can be shown in another currency, and the rates it
/// is converted at: those of that same day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayCapital {
    held: Vec<ClassSum>,
    rates: DayRates,
}

impl DayCapital {
    /// What is held today. A currency without a rate today is left out, of this day and of every
    /// one compared with it: `unconverted` tells it apart.
    pub fn today(held: &[ClassSum], rates: DayRates) -> Self {
        Self {
            held: rated(held, &rates),
            rates,
        }
    }

    /// What was held on an earlier day, to compare this one with. `None` when the day says
    /// nothing, as one before the person's first does, or when it has no rate for a currency held
    /// now: the comparison would take that currency's whole value for a change.
    pub fn baseline(&self, held: &[ClassSum], rates: DayRates) -> Option<Self> {
        let measurable = !held.is_empty() && self.held.iter().all(|sum| rates.has(sum.currency));
        measurable.then(|| Self {
            held: rated(held, &self.rates),
            rates,
        })
    }

    /// Every sum in one currency, at the day's rates, each rounded. `None` when the day has no
    /// rate for that currency or for one that was held.
    fn shown_in(&self, currency: Currency) -> Result<Option<Vec<ClassSum>>, FigureTooLarge> {
        if !self.rates.has(currency) {
            return Ok(None);
        }
        let shown = |sum: &ClassSum| {
            let amount = self.rates.convert(sum.amount, sum.currency, currency)?;
            Ok(amount.map(|amount| ClassSum {
                class: sum.class,
                currency,
                amount,
            }))
        };
        self.held.iter().map(shown).collect()
    }
}

/// The sums that count: those whose currency has a rate. One of 0, as an empty account's, is worth
/// 0 at any rate, so it is left out, and the day it is compared with needs no rate for it.
fn rated(held: &[ClassSum], rates: &DayRates) -> Vec<ClassSum> {
    let rated = held
        .iter()
        .filter(|sum| sum.amount != Figure::ZERO && rates.has(sum.currency));
    rated.copied().collect()
}

/// One figure per offered currency that has a rate today, in the order of the offered list.
pub fn figures(
    today: &DayCapital,
    baselines: &Periods<Option<DayCapital>>,
) -> Result<Vec<CapitalFigure>, FigureTooLarge> {
    let figure_in = |currency| figure_in(currency, today, baselines).transpose();
    CURRENCIES.into_iter().filter_map(figure_in).collect()
}

fn figure_in(
    currency: Currency,
    today: &DayCapital,
    baselines: &Periods<Option<DayCapital>>,
) -> Result<Option<CapitalFigure>, FigureTooLarge> {
    let Some(now) = today.shown_in(currency)? else {
        return Ok(None);
    };
    let then = baselines.as_ref().try_map(|day| match day {
        Some(day) => day.shown_in(currency),
        None => Ok(None),
    })?;
    let classes = AssetClass::ALL.iter().map(|&class| {
        let figure = measured(&now, &then, |sum| sum.class == class)?;
        Ok(ClassFigure { class, figure })
    });
    Ok(Some(CapitalFigure {
        currency,
        total: measured(&now, &then, |_| true)?,
        classes: classes.collect::<Result<_, _>>()?,
    }))
}

/// The sums that `counts` takes, added up now and on each baseline day, and their changes.
fn measured(
    now: &[ClassSum],
    then: &Periods<Option<Vec<ClassSum>>>,
    counts: impl Fn(&ClassSum) -> bool,
) -> Result<Measured, FigureTooLarge> {
    let add_up = |sums: &[ClassSum]| {
        let mut counted = sums.iter().filter(|sum| counts(sum));
        counted.try_fold(Figure::ZERO, |total, sum| total.checked_add(sum.amount))
    };
    let value = add_up(now)?;
    let change = then.as_ref().try_map(|day| {
        let since = |day: &Vec<ClassSum>| Change::between(add_up(day)?, value);
        day.as_ref().map(since).transpose()
    })?;
    Ok(Measured { value, change })
}

/// What is held of each class in each currency, in the order each pair first comes.
pub fn by_class_and_currency(
    held: impl IntoIterator<Item = ClassSum>,
) -> Result<Vec<ClassSum>, FigureTooLarge> {
    let parts = held
        .into_iter()
        .map(|sum| ((sum.class, sum.currency), sum.amount));
    let sums = added_by_key(parts)?.into_iter();
    Ok(sums
        .map(|((class, currency), amount)| ClassSum {
            class,
            currency,
            amount,
        })
        .collect())
}

/// What is held in each currency that has no rate, in the order each first comes.
pub fn unconverted(
    held: &[ClassSum],
    rates: &DayRates,
) -> Result<Vec<UnconvertedSum>, FigureTooLarge> {
    let unrated = held.iter().filter(|sum| !rates.has(sum.currency));
    let sums = added_by_key(unrated.map(|sum| (sum.currency, sum.amount)))?.into_iter();
    Ok(sums
        .map(|(currency, amount)| UnconvertedSum { currency, amount })
        .collect())
}

/// Adds the amounts of each key. The keys are few, so a list serves as the map.
pub(super) fn added_by_key<K: PartialEq>(
    parts: impl Iterator<Item = (K, Figure)>,
) -> Result<Vec<(K, Figure)>, FigureTooLarge> {
    let mut sums: Vec<(K, Figure)> = Vec::new();
    for (key, amount) in parts {
        match sums.iter_mut().find(|(known, _)| *known == key) {
            Some((_, sum)) => *sum = sum.checked_add(amount)?,
            None => sums.push((key, amount)),
        }
    }
    Ok(sums)
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::exchange_rate::ExchangeRate;
    use crate::domain::exchange_rate::tests::pesos;
    use crate::domain::figure::tests::{LARGEST, figure};

    const COP: Currency = Currency::COP;
    const USD: Currency = Currency::USD;
    const EUR: Currency = Currency::EUR;
    const VES: Currency = Currency::VES;

    fn sum(class: AssetClass, currency: Currency, amount: &str) -> ClassSum {
        ClassSum {
            class,
            currency,
            amount: figure(amount),
        }
    }

    /// A day with these rates, each in pesos.
    fn rates(rates: &[(Currency, &str)]) -> DayRates {
        let day = date!(2026 - 12 - 17);
        let rates: Vec<ExchangeRate> = rates
            .iter()
            .map(|(currency, text)| ExchangeRate {
                day,
                currency: *currency,
                pesos: pesos(text),
                attributions: Vec::new(),
            })
            .collect();
        DayRates::of(day, &rates)
    }

    /// Compared with one day alone, a day ago.
    fn a_day_ago(baseline: Option<DayCapital>) -> Periods<Option<DayCapital>> {
        Periods {
            one_day: baseline,
            ..Periods::default()
        }
    }

    /// Each figure's currency and its total's change since a day ago, as the wire writes it.
    fn changes(
        today: &DayCapital,
        baseline: Option<DayCapital>,
    ) -> Vec<(Currency, Option<String>)> {
        figures(today, &a_day_ago(baseline))
            .unwrap()
            .into_iter()
            .map(|shown| {
                let change = shown.total.change.one_day;
                (
                    shown.currency,
                    change.map(|change| change.amount.amount().to_string()),
                )
            })
            .collect()
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_owned())
    }

    #[test]
    fn nothing_held_is_0_in_every_class_and_every_rated_currency() {
        let today = DayCapital::today(&[], rates(&[(USD, "4000")]));
        let zero = Measured {
            value: Figure::ZERO,
            change: Periods::default(),
        };
        let shown = figures(
            &today,
            &a_day_ago(today.baseline(&[], rates(&[(USD, "4000")]))),
        );
        let expected = [COP, USD].map(|currency| CapitalFigure {
            currency,
            total: zero,
            classes: [AssetClass::Crypto, AssetClass::Stocks, AssetClass::Bank]
                .map(|class| ClassFigure {
                    class,
                    figure: zero,
                })
                .to_vec(),
        });
        assert_eq!(shown, Ok(expected.to_vec()));
    }

    #[test]
    fn each_part_is_converted_and_rounded_and_the_classes_add_up_to_the_total() {
        let held = [
            sum(AssetClass::Bank, COP, "1.00"),
            sum(AssetClass::Bank, USD, "0.01"),
            sum(AssetClass::Crypto, COP, "1.00"),
            sum(AssetClass::Stocks, COP, "1.00"),
        ];
        // A peso is a third of a dollar: 0.33 each, so three of them are 0.99 and not 1.00.
        let today = DayCapital::today(&held, rates(&[(USD, "3")]));
        let shown = figures(&today, &Periods::default()).unwrap();
        let values: Vec<(Currency, String, Vec<String>)> = shown
            .iter()
            .map(|shown| {
                let text = |measured: &Measured| measured.value.amount().to_string();
                let classes = shown.classes.iter().map(|class| text(&class.figure));
                (shown.currency, text(&shown.total), classes.collect())
            })
            .collect();
        let expected = [
            (COP, "3.03", ["1.00", "1.00", "1.03"]),
            (USD, "1.00", ["0.33", "0.33", "0.34"]),
        ]
        .map(|(currency, total, classes)| {
            (
                currency,
                total.to_owned(),
                classes.map(str::to_owned).to_vec(),
            )
        });
        assert_eq!(values, expected);
    }

    #[test]
    fn each_day_is_converted_at_its_own_rates() {
        let held = [sum(AssetClass::Crypto, USD, "10.00")];
        let today = DayCapital::today(&held, rates(&[(USD, "4000")]));
        let then = today.baseline(&held, rates(&[(USD, "3900")]));
        // The same dollars are worth more pesos, and as many dollars.
        assert_eq!(
            changes(&today, then),
            [(COP, some("1000.00")), (USD, some("0.00"))]
        );
    }

    #[test]
    fn a_class_changes_from_0_when_something_else_was_held() {
        let today = DayCapital::today(
            &[
                sum(AssetClass::Crypto, COP, "30.00"),
                sum(AssetClass::Bank, COP, "100.00"),
            ],
            rates(&[]),
        );
        let then = today.baseline(
            &[
                sum(AssetClass::Stocks, COP, "20.00"),
                sum(AssetClass::Bank, COP, "80.00"),
            ],
            rates(&[]),
        );
        let shown = figures(&today, &a_day_ago(then)).unwrap();
        let classes: Vec<_> = shown[0]
            .classes
            .iter()
            .map(|class| {
                let change = class.figure.change.one_day.unwrap();
                let percent = change.percent.map(|percent| percent.decimal().to_string());
                (change.amount.amount().to_string(), percent)
            })
            .collect();
        assert_eq!(
            classes,
            [
                ("30.00".to_owned(), None),
                ("-20.00".to_owned(), some("-100.00")),
                ("20.00".to_owned(), some("25.00")),
            ]
        );
    }

    #[test]
    fn a_day_that_says_nothing_is_no_baseline() {
        let today = DayCapital::today(&[sum(AssetClass::Bank, COP, "1.00")], rates(&[]));
        assert_eq!(today.baseline(&[], rates(&[])), None);
        assert_eq!(changes(&today, None), [(COP, None)]);
    }

    #[test]
    fn a_currency_without_a_rate_today_stays_out_of_every_day() {
        let held = [
            sum(AssetClass::Bank, COP, "1000000.00"),
            sum(AssetClass::Bank, VES, "500.00"),
        ];
        let today = DayCapital::today(&held, rates(&[]));
        // That day had a rate for it: it stays out all the same.
        let then = today.baseline(
            &[
                sum(AssetClass::Bank, COP, "900000.00"),
                sum(AssetClass::Bank, VES, "500.00"),
            ],
            rates(&[(VES, "40")]),
        );
        assert_eq!(changes(&today, then), [(COP, some("100000.00"))]);
    }

    #[test]
    fn a_held_currency_without_a_rate_that_day_leaves_no_change_at_all() {
        let pesos = sum(AssetClass::Bank, COP, "1.00");
        let bolivares = sum(AssetClass::Crypto, VES, "1.00");
        let today = DayCapital::today(&[pesos, bolivares], rates(&[(VES, "40"), (USD, "4000")]));
        // Held now, whether or not it was then.
        for held in [&[pesos][..], &[pesos, bolivares]] {
            assert_eq!(today.baseline(held, rates(&[(USD, "4000")])), None);
        }
        // Held then alone.
        let today = DayCapital::today(&[pesos], rates(&[(VES, "40"), (USD, "4000")]));
        let then = today.baseline(&[pesos, bolivares], rates(&[(USD, "4000")]));
        assert_eq!(
            changes(&today, then),
            [(COP, None), (USD, None), (VES, None)]
        );
    }

    #[test]
    fn nothing_held_of_a_currency_needs_no_rate_that_day() {
        let pesos = sum(AssetClass::Bank, COP, "3.00");
        let empty = sum(AssetClass::Bank, VES, "0.00");
        let that_day = || rates(&[(USD, "4000")]);
        let today = DayCapital::today(&[pesos, empty], rates(&[(VES, "40")]));
        // Empty now, then, or both days.
        for held in [&[pesos][..], &[pesos, empty]] {
            let then = today.baseline(held, that_day());
            assert_eq!(
                changes(&today, then),
                [(COP, some("0.00")), (VES, None)],
                "{held:?}"
            );
        }
        // A day whose accounts were all empty is known all the same.
        let then = today.baseline(&[empty], that_day());
        assert_eq!(changes(&today, then), [(COP, some("3.00")), (VES, None)]);
    }

    #[test]
    fn a_shown_currency_without_a_rate_that_day_loses_its_change_alone() {
        let held = [sum(AssetClass::Bank, COP, "8000.00")];
        let today = DayCapital::today(&held, rates(&[(USD, "4000"), (EUR, "4000")]));
        let then = today.baseline(&held, rates(&[(USD, "8000")]));
        assert_eq!(
            changes(&today, then),
            [(COP, some("0.00")), (USD, some("1.00")), (EUR, None)]
        );
    }

    #[test]
    fn a_total_past_the_largest_figure_is_refused() {
        let held = [
            sum(AssetClass::Crypto, COP, LARGEST),
            sum(AssetClass::Stocks, COP, "0.01"),
        ];
        let today = DayCapital::today(&held, rates(&[]));
        assert_eq!(figures(&today, &Periods::default()), Err(FigureTooLarge));
        assert_eq!(
            by_class_and_currency([held[0], held[0]]),
            Err(FigureTooLarge)
        );
    }

    #[test]
    fn what_is_held_adds_up_by_class_and_currency() {
        let held = [
            sum(AssetClass::Bank, COP, "1.00"),
            sum(AssetClass::Bank, USD, "2.00"),
            sum(AssetClass::Crypto, USD, "4.00"),
            sum(AssetClass::Bank, USD, "8.00"),
        ];
        assert_eq!(
            by_class_and_currency(held),
            Ok(vec![
                sum(AssetClass::Bank, COP, "1.00"),
                sum(AssetClass::Bank, USD, "10.00"),
                sum(AssetClass::Crypto, USD, "4.00"),
            ])
        );
    }

    #[test]
    fn what_has_no_rate_adds_up_by_currency_whatever_its_class() {
        let held = [
            sum(AssetClass::Bank, VES, "500.00"),
            sum(AssetClass::Bank, COP, "1.00"),
            sum(AssetClass::Bank, EUR, "0.00"),
            sum(AssetClass::Stocks, VES, "0.50"),
        ];
        let expected = [(VES, "500.50"), (EUR, "0.00")].map(|(currency, amount)| UnconvertedSum {
            currency,
            amount: figure(amount),
        });
        assert_eq!(
            unconverted(&held, &rates(&[(USD, "4000")])),
            Ok(expected.to_vec())
        );
    }
}
