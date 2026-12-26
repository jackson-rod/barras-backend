//! Budgets' `Spending`, bridged to capital, which knows what a person spent (BAR-43 spec §3.6;
//! BAR-45 plan R2): a module depends on no other, so the composition root hands the call of the port
//! to capital's use case.

use async_trait::async_trait;
use barras_budgets::domain::budget::{BudgetCategory, CategoryId};
use barras_budgets::domain::errors::BudgetsError;
use barras_budgets::domain::spending::{
    Attribution, CategorySpent, CurrencySpent, CurrentSpending, PeriodSpent,
};
use barras_budgets::ports::Spending;
use barras_capital::application::{GetSpending, PeriodFlows};
use barras_capital::domain::cash_flow::CashFlow;
use barras_capital::domain::category_choice::{CategoryChoice, DefaultCategory};
use barras_capital::domain::exchange_rate;
use barras_kernel::UserId;

/// The expenses capital adds up.
pub(crate) struct SpentInCapital(pub(crate) GetSpending);

#[async_trait]
impl Spending for SpentInCapital {
    async fn current(&self, user: UserId) -> Result<CurrentSpending, BudgetsError> {
        let spending = self.0.execute(user).await;
        let spending = spending.map_err(|cause| BudgetsError::Unavailable(Box::new(cause)))?;
        // Capital asks for the rates of both periods once, and credits all of them in each.
        let sources = spending.month.flows.sources.iter().map(attribution);
        Ok(CurrentSpending {
            sources: sources.collect(),
            month: period(spending.month),
            week: period(spending.week),
        })
    }
}

fn period(period: PeriodFlows) -> PeriodSpent {
    let spent = |flows: Vec<CashFlow>| flows.into_iter().map(spent).collect();
    PeriodSpent {
        first: period.first,
        last: period.last,
        converted: spent(period.flows.converted),
        unconverted: spent(period.flows.unconverted),
    }
}

fn spent(flow: CashFlow) -> CurrencySpent {
    let by_category = flow.by_category.into_iter().filter_map(|expense| {
        Some(CategorySpent {
            category: category(expense.category)?,
            amount: expense.amount,
        })
    });
    CurrencySpent {
        currency: flow.currency,
        total: flow.expenses,
        by_category: by_category.collect(),
    }
}

/// `None` for a category of income, which no expense has.
fn category(category: CategoryChoice) -> Option<BudgetCategory> {
    match category {
        CategoryChoice::Default(DefaultCategory::Expense(category)) => {
            Some(BudgetCategory::Default(category))
        }
        CategoryChoice::Default(DefaultCategory::Income(_)) => None,
        CategoryChoice::Own { id, .. } => {
            Some(BudgetCategory::Own(CategoryId::from_uuid(id.as_uuid())))
        }
    }
}

fn attribution(owed: &exchange_rate::Attribution) -> Attribution {
    Attribution {
        source: owed.source,
        text: owed.text,
        link: owed.link,
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_capital::application::{CreateAccountInput, RecordTransactionInput};
    use barras_capital::domain::account::AccountId;
    use barras_capital::domain::account_kind::AccountKind;
    use barras_capital::domain::amount::Amount;
    use barras_capital::domain::balance::Balance;
    use barras_capital::domain::exchange_rate::{ExchangeRate, PesosPerUnit};
    use barras_capital::domain::income_category::IncomeCategory;
    use barras_capital::domain::name::Name;
    use barras_capital::domain::transaction::{TransactionDetails, TransactionId};
    use barras_capital::testing::Fakes;
    use barras_kernel::{
        AppError as _, Clock as _, Currency, ExpenseCategory, Figure, Money, uuid_at,
    };
    use time::macros::{date, datetime};

    use super::*;

    const TRM: exchange_rate::Attribution = exchange_rate::Attribution {
        source: "The TRM",
        text: "The official rate",
        link: "https://trm.example",
    };

    fn figure(units: &str) -> Figure {
        Figure::of_sum(Money::parse_amount(units).unwrap()).unwrap()
    }

    async fn wallet(fakes: &Fakes, user: UserId, currency: Currency) -> AccountId {
        let input = CreateAccountInput {
            user,
            id: AccountId::from_uuid(uuid_at(fakes.clock.now())),
            name: Name::parse("Billetera").unwrap(),
            kind: AccountKind::Cash,
            institution: None,
            currency,
            balance: Balance::new(Money::parse_amount("0").unwrap()).unwrap(),
        };
        let made = fakes.create_account().execute(input).await;
        made.unwrap().into_record().id
    }

    #[tokio::test]
    async fn the_expenses_of_each_period_by_category_and_currency_and_whom_their_rates_are_owed_to()
    {
        let fakes = Fakes::default();
        // Thursday 24 December 2026.
        let now = datetime!(2026-12-24 17:00 UTC);
        fakes.clock.set(now);
        fakes.rates.put(ExchangeRate {
            day: date!(2026 - 12 - 01),
            currency: Currency::USD,
            pesos: PesosPerUnit::new(Money::parse_amount("4000").unwrap()).unwrap(),
            attributions: vec![TRM],
        });
        let user = UserId::generate();
        let dollars = wallet(&fakes, user, Currency::USD).await;
        let bolivares = wallet(&fakes, user, Currency::VES).await;
        let dining = ExpenseCategory::Dining;
        let expense = CategoryChoice::Default(DefaultCategory::Expense(dining));
        let income = CategoryChoice::Default(DefaultCategory::Income(IncomeCategory::Salary));
        for (account, category, units, occurred_at) in [
            (dollars, expense, "2", now),
            (dollars, expense, "1", datetime!(2026-12-10 17:00 UTC)),
            (dollars, income, "50", now),
            (bolivares, expense, "7", now),
        ] {
            let details = TransactionDetails {
                account,
                amount: Amount::new(Money::parse_amount(units).unwrap()).unwrap(),
                category,
                occurred_at,
                note: None,
            };
            let id = TransactionId::from_uuid(uuid_at(now));
            let input = RecordTransactionInput {
                user,
                id,
                details,
                repeats_monthly: false,
            };
            fakes.record_transaction().execute(input).await.unwrap();
        }

        let shown = SpentInCapital(fakes.get_spending()).current(user).await;

        let shown = shown.unwrap();
        let (month, week) = (&shown.month, &shown.week);
        let december = (date!(2026 - 12 - 01), date!(2026 - 12 - 31));
        assert_eq!((month.first, month.last), december);
        let of_the_24th = (date!(2026 - 12 - 21), date!(2026 - 12 - 27));
        assert_eq!((week.first, week.last), of_the_24th);
        let spent = |currency, units| CurrencySpent {
            currency,
            total: figure(units),
            by_category: vec![CategorySpent {
                category: BudgetCategory::Default(dining),
                amount: figure(units),
            }],
        };
        let (pesos, dollars) = (
            |units| spent(Currency::COP, units),
            |units| spent(Currency::USD, units),
        );
        assert_eq!(month.converted, vec![pesos("12000"), dollars("3")]);
        assert_eq!(week.converted, vec![pesos("8000"), dollars("2")]);
        for period in [month, week] {
            assert_eq!(period.unconverted, vec![spent(Currency::VES, "7")]);
        }
        assert_eq!(shown.sources, vec![attribution(&TRM)]);
    }

    #[test]
    fn a_category_keeps_its_code_or_its_id_and_one_of_income_is_none() {
        let id = barras_capital::domain::category::CategoryId::generate();
        let own = CategoryChoice::Own {
            id,
            kind: barras_capital::domain::transaction_kind::TransactionKind::Expense,
        };
        let expected = BudgetCategory::Own(CategoryId::from_uuid(id.as_uuid()));
        assert_eq!(category(own), Some(expected));
        let salary = DefaultCategory::Income(IncomeCategory::Salary);
        assert_eq!(category(CategoryChoice::Default(salary)), None);
    }

    #[tokio::test]
    async fn capital_that_does_not_answer_is_budgets_unavailable_and_keeps_why() {
        let fakes = Fakes::default();
        fakes.transactions.outage.set(true);
        let spending = SpentInCapital(fakes.get_spending());

        let error = spending.current(UserId::generate()).await.unwrap_err();

        assert_eq!(error.code(), BudgetsError::UNAVAILABLE);
        assert!(error.source().is_some());
    }
}
