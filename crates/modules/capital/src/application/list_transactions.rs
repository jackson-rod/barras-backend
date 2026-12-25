//! `ListTransactions`: a person's income and expenses, newest first, a page at a time (BAR-43 spec
//! §3.2, §3.5).

use std::sync::Arc;

use barras_kernel::{Month, Page, PageLimit, UserId};

use crate::domain::account::AccountId;
use crate::domain::category_choice::CategoryFilter;
use crate::domain::errors::CapitalError;
use crate::domain::transaction::{MonthInZone, Transaction, TransactionFilter, TransactionKey};
use crate::domain::transaction_kind::TransactionKind;
use crate::ports::{PersonZone, TransactionStore};

/// What to list, how many, and the last one of the page before, which the boundary decodes from its
/// cursor. A part left out keeps every transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListTransactionsInput {
    pub user: UserId,
    pub month: Option<Month>,
    pub kind: Option<TransactionKind>,
    pub category: Option<CategoryFilter>,
    pub account: Option<AccountId>,
    pub limit: PageLimit,
    pub after: Option<TransactionKey>,
}

/// Reads a page of the person's transactions, those of archived accounts included. A month is one of
/// their time zone, which is asked for only then.
pub struct ListTransactions {
    pub transactions: Arc<dyn TransactionStore>,
    pub zones: Arc<dyn PersonZone>,
}

impl ListTransactions {
    pub async fn execute(
        &self,
        input: ListTransactionsInput,
    ) -> Result<Page<Transaction>, CapitalError> {
        let month = match input.month {
            Some(month) => Some(MonthInZone {
                month,
                zone: self.zones.of(input.user).await?,
            }),
            None => None,
        };
        let filter = TransactionFilter {
            month,
            kind: input.kind,
            category: input.category,
            account: input.account,
        };
        self.transactions
            .list(input.user, filter, input.limit, input.after)
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::TimeZone;
    use time::macros::datetime;

    use super::*;

    use crate::application::tests::{
        accounts_out_of_reach, add, ago, assert_code, assert_unavailable, bank,
        categories_out_of_reach, category, close, expense, income, listing, open, own, retire,
        spend,
    };
    use crate::domain::category::CategoryId;
    use crate::domain::transaction_kind::TransactionKind::{Expense, Income};
    use crate::testing::Fakes;

    async fn listed(fakes: &Fakes, input: ListTransactionsInput) -> Vec<Transaction> {
        fakes
            .list_transactions()
            .execute(input)
            .await
            .unwrap()
            .items
    }

    #[tokio::test]
    async fn the_pages_hold_every_transaction_once_newest_first_then_by_id() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let mut expected = Vec::new();
        for days in [2, 1, 2, 3, 2] {
            let recorded = spend(&fakes, user, income(account, 1, ago(days))).await;
            expected.push(recorded.transaction);
        }
        expected.sort_by_key(|one| std::cmp::Reverse(TransactionKey::of(one)));

        let mut input = ListTransactionsInput {
            limit: PageLimit::new(2).unwrap(),
            ..listing(user)
        };
        let mut given = Vec::new();
        for goes_on in [true, true, false] {
            let page = fakes.list_transactions().execute(input).await.unwrap();
            given.extend(page.items);
            assert_eq!(page.next.is_some(), goes_on);
            input.after = page
                .next
                .map(|next| TransactionKey::decode(next.as_str()).unwrap());
        }

        assert_eq!(given, expected);
    }

    #[tokio::test]
    async fn each_part_of_the_filter_keeps_what_meets_it_and_they_add_up() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let one = open(&fakes, bank(user, 5)).await.id;
        let two = open(&fakes, bank(user, 0)).await.id;
        let mine = add(&fakes, category(user, Expense, "Mascotas")).await.id;
        let pet = own(expense(one, 5, ago(1)), mine, Expense);
        let pet = spend(&fakes, user, pet).await.transaction;
        let other = spend(&fakes, user, expense(two, 1, ago(2)))
            .await
            .transaction;
        let gain = spend(&fakes, user, income(two, 1, ago(3)))
            .await
            .transaction;
        // Archived since, and theirs still.
        retire(&fakes, user, mine).await;
        close(&fakes, user, one).await;
        let code = |kind| Some(CategoryFilter::code(kind, "other").unwrap());
        let all = listing(user);

        for (input, expected) in [
            (all, vec![&pet, &other, &gain]),
            (
                ListTransactionsInput {
                    kind: Some(Income),
                    ..all
                },
                vec![&gain],
            ),
            (
                ListTransactionsInput {
                    account: Some(one),
                    ..all
                },
                vec![&pet],
            ),
            (
                ListTransactionsInput {
                    category: Some(CategoryFilter::Own(mine)),
                    ..all
                },
                vec![&pet],
            ),
            (
                ListTransactionsInput {
                    category: code(None),
                    ..all
                },
                vec![&other, &gain],
            ),
            (
                ListTransactionsInput {
                    category: code(Some(Expense)),
                    kind: Some(Expense),
                    account: Some(two),
                    ..all
                },
                vec![&other],
            ),
            (
                ListTransactionsInput {
                    kind: Some(Income),
                    account: Some(one),
                    ..all
                },
                vec![],
            ),
        ] {
            let items = listed(&fakes, input).await;
            assert_eq!(items.iter().collect::<Vec<_>>(), expected, "{input:?}");
        }
    }

    #[tokio::test]
    async fn a_month_is_one_of_the_person_s_time_zone() {
        let fakes = Fakes::default();
        fakes.clock.set(datetime!(2027-01-15 12:00 UTC));
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        // 23:30 of 31 December in Bogotá.
        let late = income(account, 1, datetime!(2027-01-01 04:30 UTC));
        let late = spend(&fakes, user, late).await.transaction;
        let in_month = |month| ListTransactionsInput {
            month: Some(Month::parse(month).unwrap()),
            ..listing(user)
        };

        let december = listed(&fakes, in_month("2026-12")).await;
        assert_eq!(december, std::slice::from_ref(&late));
        assert_eq!(listed(&fakes, in_month("2027-01")).await, []);
        fakes.zones.set(user, TimeZone::parse("UTC").unwrap());
        assert_eq!(listed(&fakes, in_month("2026-12")).await, []);
        assert_eq!(listed(&fakes, in_month("2027-01")).await, [late]);
    }

    #[tokio::test]
    async fn an_account_or_a_category_that_is_not_the_person_s_is_not_found() {
        let fakes = Fakes::default();
        // The archived one of the three is the person's own, and lists what it has.
        let [another, _, none] = accounts_out_of_reach(&fakes).await;
        for (user, account) in [another, none] {
            // Their own is found, and is not this one.
            open(&fakes, bank(user, 0)).await;
            let input = ListTransactionsInput {
                account: Some(account),
                ..listing(user)
            };
            let refused = fakes.list_transactions().execute(input).await;
            assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);
        }
        let [another, _, _] = categories_out_of_reach(&fakes).await;
        for (user, id) in [another, (another.0, CategoryId::generate())] {
            let input = ListTransactionsInput {
                category: Some(CategoryFilter::Own(id)),
                ..listing(user)
            };
            let refused = fakes.list_transactions().execute(input).await;
            assert_code(refused, CapitalError::CATEGORY_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down_and_the_zone_matters_to_a_month_alone() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        fakes.zones.outage.set(true);
        assert_eq!(listed(&fakes, listing(user)).await, []);
        let input = ListTransactionsInput {
            month: Some(Month::parse("2026-12").unwrap()),
            ..listing(user)
        };
        assert_unavailable(fakes.list_transactions().execute(input).await);

        fakes.transactions.outage.set(true);
        assert_unavailable(fakes.list_transactions().execute(listing(user)).await);
    }
}
