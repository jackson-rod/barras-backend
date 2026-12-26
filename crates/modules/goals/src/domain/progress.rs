//! `Progress`: how far a goal is, computed on every read and never stored (BAR-50 spec §3.4).

use barras_kernel::{Figure, FigureTooLarge};
use time::Date;

use crate::domain::goal::{Goal, GoalState};

/// The thousandths in a whole number.
const THOUSANDTHS: i128 = 1_000;

/// How far a goal is, in its currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub saved: Figure,
    /// `percent` of what is saved over the target. It may pass 100.
    pub percent: Figure,
    /// What is left to save, 0 once the target is reached.
    pub remaining: Figure,
    /// What to set aside each month to have it all by the date: only of an active goal with
    /// something left, whose date has not gone by.
    pub monthly: Option<Figure>,
}

impl Progress {
    /// On `today`, the person's current day in their time zone.
    pub fn of(goal: &Goal, saved: Figure, today: Date) -> Result<Self, FigureTooLarge> {
        let target = Figure::from(goal.target);
        let remaining = target.checked_sub(saved)?.max(Figure::ZERO);
        Ok(Self {
            saved,
            percent: percent(saved, target).ok_or(FigureTooLarge)?,
            remaining,
            monthly: monthly(goal, remaining, today)?,
        })
    }
}

/// `part` over `whole`, times 100, whole and rounded down, so that 100 is said only once it is
/// reached. `None` when `whole` is 0, or when no figure holds it.
pub fn percent(part: Figure, whole: Figure) -> Option<Figure> {
    let hundredfold = part.thousandths().checked_mul(100)?;
    let percent = hundredfold.checked_div(whole.thousandths())?;
    Figure::from_thousandths(percent.checked_mul(THOUSANDTHS)?).ok()
}

/// Cut in thousandths, which never changes how the one rounding rounds it: a tie goes away from zero,
/// so the third decimal decides alone.
fn monthly(goal: &Goal, remaining: Figure, today: Date) -> Result<Option<Figure>, FigureTooLarge> {
    let due_on = goal.due_on.filter(|due_on| *due_on >= today);
    let (Some(due_on), GoalState::Active, true) = (due_on, goal.state(), remaining > Figure::ZERO)
    else {
        return Ok(None);
    };
    let months = month_number(due_on) - month_number(today) + 1;
    Figure::from_thousandths(remaining.thousandths() / months).map(Some)
}

/// The months of the calendar up to the one `day` is in.
fn month_number(day: Date) -> i128 {
    i128::from(day.year()) * 12 + i128::from(u8::from(day.month()))
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::amount::tests::figure;
    use crate::domain::goal::Achievement;
    use crate::domain::goal::tests::{MADE, goal};

    const TODAY: Date = date!(2026 - 12 - 25);

    fn progress(target: &str, saved: &str) -> Progress {
        Progress::of(&goal(target), figure(saved), TODAY).unwrap()
    }

    #[test]
    fn the_percent_is_whole_and_100_only_once_the_target_is_reached() {
        for (target, saved, percent, remaining) in [
            ("300.00", "0.00", "0.00", "300.00"),
            ("300.00", "100.00", "33.00", "200.00"),
            ("300.00", "299.99", "99.00", "0.01"),
            ("300.00", "300.00", "100.00", "0.00"),
            ("300.00", "302.99", "100.00", "0.00"),
            ("300.00", "303.00", "101.00", "0.00"),
            // The ends of what a goal holds.
            (
                "0.01",
                "999999999999999999.99",
                "9999999999999999999900.00",
                "0.00",
            ),
            (
                "999999999999999999.99",
                "0.01",
                "0.00",
                "999999999999999999.98",
            ),
        ] {
            let progress = progress(target, saved);
            assert_eq!(progress.saved, figure(saved));
            assert_eq!(progress.percent, figure(percent), "{saved} of {target}");
            assert_eq!(progress.remaining, figure(remaining));
        }
    }

    #[test]
    fn nothing_has_a_percent_of_0_nor_one_past_a_figure() {
        assert_eq!(percent(figure("1"), Figure::ZERO), None);
        let largest = figure("10000000000000000000000000");
        assert_eq!(percent(largest, figure("0.01")), None);
    }

    #[test]
    fn the_months_left_count_the_current_one_and_that_of_the_date() {
        for (today, due_on, monthly) in [
            // One month, up to the day itself.
            (TODAY, date!(2026 - 12 - 26), "100.00"),
            (TODAY, TODAY, "100.00"),
            // The last day of a month, and the first of the next.
            (date!(2026 - 12 - 31), date!(2027 - 01 - 01), "50.00"),
            (date!(2026 - 12 - 01), date!(2027 - 01 - 31), "50.00"),
            // February, short and long, and across a year.
            (date!(2027 - 01 - 31), date!(2027 - 02 - 28), "50.00"),
            (date!(2028 - 02 - 29), date!(2028 - 04 - 01), "33.33"),
            (date!(2026 - 11 - 30), date!(2027 - 11 - 30), "7.69"),
            // Rounded as all money is, away from zero at a tie.
            (date!(2026 - 01 - 01), date!(2026 - 08 - 01), "12.50"),
            (date!(2026 - 01 - 01), date!(2026 - 06 - 01), "16.67"),
            (date!(2026 - 01 - 01), date!(2029 - 04 - 01), "2.50"),
        ] {
            let mut goal = goal("150");
            goal.due_on = Some(due_on);
            let progress = Progress::of(&goal, figure("50"), today).unwrap();
            assert_eq!(progress.monthly, Some(figure(monthly)), "{today} {due_on}");
        }
    }

    #[test]
    fn a_tie_of_the_monthly_amount_goes_away_from_zero() {
        let mut goal = goal("0.05");
        goal.due_on = Some(date!(2027 - 01 - 01));
        let progress = Progress::of(&goal, Figure::ZERO, TODAY).unwrap();
        assert_eq!(progress.monthly, Some(figure("0.03")));
    }

    #[test]
    fn there_is_no_monthly_amount_without_a_date_to_come_or_something_left() {
        let mut active = goal("100");
        active.due_on = Some(date!(2027 - 01 - 31));
        let monthly = |goal: &Goal, saved| {
            let progress = Progress::of(goal, figure(saved), TODAY).unwrap();
            progress.monthly
        };
        assert!(monthly(&active, "10").is_some());
        assert_eq!(monthly(&active, "100"), None);

        let mut achieved = active.clone();
        achieved.achieved = Some(Achievement {
            at: MADE,
            by_hand: true,
        });
        let mut closed = active.clone();
        closed.closed_at = Some(MADE);
        let mut late = active.clone();
        late.due_on = Some(date!(2026 - 12 - 24));
        let undated = Goal {
            due_on: None,
            ..active
        };
        for goal in [achieved, closed, late, undated] {
            assert_eq!(monthly(&goal, "10"), None);
        }
    }
}
