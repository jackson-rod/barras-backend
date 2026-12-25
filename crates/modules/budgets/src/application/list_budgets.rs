//! `ListBudgets`: a person's budgets, each with how it is going (BAR-43 spec §3.6).

use std::sync::Arc;

use barras_kernel::{UserId, both};
use time::Date;

use crate::domain::errors::BudgetsError;
use crate::domain::progress::MeasuredBudget;
use crate::domain::spending::{Attribution, PeriodSpent};
use crate::ports::{BudgetStore, Spending};

/// The first and the last day of a period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Days {
    pub first: Date,
    pub last: Date,
}

/// The budgets, oldest first, and the days their progress is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListBudgetsOutput {
    pub month: Days,
    pub week: Days,
    pub budgets: Vec<MeasuredBudget>,
    /// Whom the rates of the progress are owed to, each once.
    pub sources: Vec<Attribution>,
}

/// Reads the budgets and what was spent at once, however many the budgets are.
pub struct ListBudgets {
    pub budgets: Arc<dyn BudgetStore>,
    pub spending: Arc<dyn Spending>,
}

impl ListBudgets {
    pub async fn execute(&self, user: UserId) -> Result<ListBudgetsOutput, BudgetsError> {
        let (budgets, spending) = both(self.budgets.list(user), self.spending.current(user)).await;
        let (budgets, spending) = (budgets?, spending?);
        let measured = budgets
            .into_iter()
            .map(|budget| MeasuredBudget::of(budget, &spending));
        Ok(ListBudgetsOutput {
            budgets: measured.collect(),
            month: Days::of(&spending.month),
            week: Days::of(&spending.week),
            sources: spending.sources,
        })
    }
}

impl Days {
    fn of(period: &PeriodSpent) -> Self {
        Self {
            first: period.first,
            last: period.last,
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;
    use time::Duration;

    use super::*;
    use crate::application::tests::{assert_code, create, hundred};
    use crate::domain::period::Period;
    use crate::domain::spending::tests::{DINING, GROCERIES, figure, spent};
    use crate::testing::{FAKE_RATE_SOURCE, Fakes};

    #[tokio::test]
    async fn the_budgets_are_the_person_s_own_oldest_first_each_against_its_own_period() {
        let fakes = Fakes::default();
        let (ana, bea) = (UserId::generate(), UserId::generate());
        fakes.spending.change(ana, |spending| {
            spending.month.converted = vec![spent(
                Currency::COP,
                &[(GROCERIES, "60.00"), (DINING, "15.00")],
            )];
            spending.week.converted = vec![spent(Currency::COP, &[(GROCERIES, "10.00")])];
        });
        let mut asked = Vec::new();
        for input in [
            hundred(ana, Some(GROCERIES), Period::Week),
            hundred(ana, Some(GROCERIES), Period::Month),
            hundred(ana, None, Period::Month),
        ] {
            asked.push(create(&fakes, input).await.budget.id);
            fakes.clock.advance(Duration::SECOND);
        }
        create(&fakes, hundred(bea, None, Period::Month)).await;

        let shown = fakes.list_budgets().execute(ana).await.unwrap();

        let ids: Vec<_> = shown.budgets.iter().map(|one| one.budget.id).collect();
        assert_eq!(ids, asked);
        let spent = |at: usize| shown.budgets[at].progress.clone().unwrap().spent;
        let expected = (figure("10.00"), figure("60.00"), figure("75.00"));
        assert_eq!((spent(0), spent(1), spent(2)), expected);
        let current = fakes.spending.of(ana);
        assert_eq!(shown.month, Days::of(&current.month));
        assert_eq!(shown.week, Days::of(&current.week));
        assert_ne!(shown.week, shown.month);
        assert_eq!(shown.sources, vec![FAKE_RATE_SOURCE]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_or_the_spending_is_down() {
        let downs: [fn(&Fakes); 2] = [
            |fakes| fakes.budgets.outage.set(true),
            |fakes| fakes.spending.outage.set(true),
        ];
        for down in downs {
            let fakes = Fakes::default();
            down(&fakes);
            let refused = fakes.list_budgets().execute(UserId::generate()).await;
            assert_code(refused, BudgetsError::UNAVAILABLE);
        }
    }
}
