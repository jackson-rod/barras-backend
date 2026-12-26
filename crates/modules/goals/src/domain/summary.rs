//! `Summary`: the person's active goals together, in the currency they show their money in (BAR-50
//! spec §3.6; BAR-51 plan R6).

use barras_kernel::{Currency, Figure, FigureTooLarge};

use crate::domain::progress::percent;

/// The active goals in one currency, as the store adds them up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveGoals {
    pub currency: Currency,
    /// How many there are.
    pub count: usize,
    pub saved: Figure,
    pub targets: Figure,
}

/// A sum to convert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrencySum {
    pub currency: Currency,
    pub amount: Figure,
}

/// Whom a rate is owed to, as the screen that shows a figure made of it must say (ADR-0012).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attribution {
    /// The source, named as it asks to be.
    pub source: &'static str,
    /// The sentence to show beside the figures.
    pub text: &'static str,
    /// The page the attribution links to.
    pub link: &'static str,
}

/// Some sums in one currency, at the rates Home uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    /// One for each sum asked for, in that order, `None` for one whose currency has no rate. `None`
    /// for them all when the currency asked for has none itself.
    pub amounts: Option<Vec<Option<Figure>>>,
    /// Whom the rates are owed to, each once.
    pub sources: Vec<Attribution>,
}

/// What is saved and what is wanted, all together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sums {
    pub saved: Figure,
    pub targets: Figure,
    /// `progress::percent` of the two, at most 99, `None` when the targets add up to 0, as those of no goal do.
    pub percent: Option<Figure>,
}

/// The active goals in one currency that `sums` does not count, in that currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unconverted {
    pub currency: Currency,
    pub saved: Figure,
    pub targets: Figure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// How many active goals there are, those not converted included.
    pub count: usize,
    /// The currency of `sums`.
    pub currency: Currency,
    /// `None` when `currency` has no rate.
    pub sums: Option<Sums>,
    /// So that no sum passes for whole (ADR-0043).
    pub unconverted: Vec<Unconverted>,
}

/// The sums a summary needs converted, two for each currency: what is saved, then the targets.
pub fn to_convert(active: &[ActiveGoals]) -> Vec<CurrencySum> {
    let sums = active.iter().flat_map(|goals| {
        [goals.saved, goals.targets].map(|amount| CurrencySum {
            currency: goals.currency,
            amount,
        })
    });
    sums.collect()
}

impl Summary {
    /// Of the `active` goals, with `converted` the answer to `to_convert` of them in `currency`.
    pub fn of(
        active: &[ActiveGoals],
        currency: Currency,
        converted: &Converted,
    ) -> Result<Self, FigureTooLarge> {
        let mut amounts = converted.amounts.iter().flatten().copied();
        let (mut saved, mut targets) = (Figure::ZERO, Figure::ZERO);
        let mut unconverted = vec![];
        for goals in active {
            // Both are read before either is judged, so that each pair stays its own currency's.
            let pair = (amounts.next().flatten(), amounts.next().flatten());
            if let (Some(of_saved), Some(of_targets)) = pair {
                saved = saved.checked_add(of_saved)?;
                targets = targets.checked_add(of_targets)?;
            } else {
                unconverted.push(Unconverted {
                    currency: goals.currency,
                    saved: goals.saved,
                    targets: goals.targets,
                });
            }
        }
        // Each active goal is short of its target, though the sums, once converted and rounded to the
        // cent, may be equal.
        let short = Figure::from_thousandths(99_000)?;
        let sums = Sums {
            saved,
            targets,
            percent: percent(saved, targets).map(|percent| percent.min(short)),
        };
        Ok(Self {
            count: active.iter().map(|goals| goals.count).sum(),
            currency,
            sums: converted.amounts.is_some().then_some(sums),
            unconverted,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::amount::tests::figure;

    fn goals(currency: Currency, count: usize, saved: &str, targets: &str) -> ActiveGoals {
        ActiveGoals {
            currency,
            count,
            saved: figure(saved),
            targets: figure(targets),
        }
    }

    fn converted(amounts: Option<Vec<Option<&str>>>) -> Converted {
        let amounts = amounts.map(|amounts| {
            let amounts = amounts.into_iter();
            amounts.map(|amount| amount.map(figure)).collect()
        });
        Converted {
            amounts,
            sources: vec![],
        }
    }

    fn left_out(goals: ActiveGoals) -> Unconverted {
        Unconverted {
            currency: goals.currency,
            saved: goals.saved,
            targets: goals.targets,
        }
    }

    #[test]
    fn it_adds_what_is_converted_and_lists_what_is_not() {
        let active = [
            goals(Currency::COP, 2, "1000", "4000"),
            goals(Currency::VES, 1, "7", "9"),
            goals(Currency::USD, 3, "1", "2"),
        ];
        let asked = to_convert(&active);
        assert_eq!(asked.len(), 6);
        assert_eq!(
            (asked[2].currency, asked[2].amount, asked[3].amount),
            (Currency::VES, figure("7"), figure("9"))
        );
        let answer = vec![
            Some("1000"),
            Some("4000"),
            None,
            None,
            Some("3999"),
            Some("8000"),
        ];

        let summary = Summary::of(&active, Currency::COP, &converted(Some(answer))).unwrap();

        assert_eq!((summary.count, summary.currency), (6, Currency::COP));
        let sums = Sums {
            saved: figure("4999"),
            targets: figure("12000"),
            percent: Some(figure("41")),
        };
        assert_eq!(summary.sums, Some(sums));
        assert_eq!(summary.unconverted, [left_out(active[1])]);
    }

    #[test]
    fn sums_that_only_rounding_makes_equal_never_say_100() {
        let active = [goals(Currency::COP, 1, "999990", "1000000")];
        let answer = vec![Some("250"), Some("250")];
        let summary = Summary::of(&active, Currency::USD, &converted(Some(answer))).unwrap();
        assert_eq!(summary.sums.unwrap().percent, Some(figure("99")));
    }

    #[test]
    fn without_a_rate_of_the_currency_shown_there_are_no_sums_and_every_goal_is_listed() {
        let active = [
            goals(Currency::COP, 1, "1", "2"),
            goals(Currency::VES, 1, "3", "4"),
        ];
        let summary = Summary::of(&active, Currency::VES, &converted(None)).unwrap();
        assert_eq!((summary.count, summary.sums), (2, None));
        assert_eq!(summary.unconverted, active.map(left_out));
    }

    #[test]
    fn no_goal_adds_up_to_0_with_no_percent() {
        let summary = Summary::of(&[], Currency::COP, &converted(Some(vec![]))).unwrap();
        let sums = Sums {
            saved: Figure::ZERO,
            targets: Figure::ZERO,
            percent: None,
        };
        assert_eq!((summary.count, summary.sums), (0, Some(sums)));
        assert_eq!(summary.unconverted, []);
    }

    #[test]
    fn a_sum_past_a_figure_is_an_error() {
        let active = [
            goals(Currency::USD, 1, "1", "2"),
            goals(Currency::EUR, 1, "1", "2"),
        ];
        let largest = Some("79228162514264337593543950.33");
        let answer = converted(Some(vec![largest; 4]));
        let refused = Summary::of(&active, Currency::COP, &answer);
        assert_eq!(refused, Err(FigureTooLarge));
    }
}
