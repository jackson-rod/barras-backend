//! `ListContributions`: what was set aside for a goal and taken back (BAR-50 spec §3.9).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use barras_kernel::{Currency, Page, PageLimit, UserId};

use crate::domain::contribution::{Contribution, ContributionKey};
use crate::domain::errors::GoalsError;
use crate::domain::goal::GoalId;
use crate::domain::measured::PlaceMissing;
use crate::domain::place::PlaceId;
use crate::ports::{GoalStore, Places};

/// Which contributions, and from where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListContributionsInput {
    pub user: UserId,
    pub goal: GoalId,
    pub limit: PageLimit,
    pub after: Option<ContributionKey>,
}

/// A contribution, with the currency of its place when that is not the goal's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedContribution {
    pub contribution: Contribution,
    /// That of `contribution.place_amount`, there whenever it is.
    pub place_currency: Option<Currency>,
}

/// Answers the contributions of a goal, newest first, whatever the goal's state.
pub struct ListContributions {
    pub goals: Arc<dyn GoalStore>,
    pub places: Arc<dyn Places>,
}

impl ListContributions {
    pub async fn execute(
        &self,
        input: ListContributionsInput,
    ) -> Result<Page<ListedContribution>, GoalsError> {
        let ListContributionsInput {
            user,
            goal,
            limit,
            after,
        } = input;
        let page = self.goals.contributions(user, goal, limit, after).await?;
        // Only those places whose currency the answer needs: most are in the goal's.
        let converted = page.items.iter().filter(|row| row.place_amount.is_some());
        let ids: BTreeSet<PlaceId> = converted.map(|row| row.place).collect();
        let currencies = if ids.is_empty() {
            BTreeMap::new()
        } else {
            let ids: Vec<PlaceId> = ids.into_iter().collect();
            self.places.currencies(user, &ids).await?
        };
        let items = page.items.into_iter().map(|row| listed(row, &currencies));
        Ok(Page {
            items: items.collect::<Result<_, _>>()?,
            next: page.next,
        })
    }
}

fn listed(
    contribution: Contribution,
    currencies: &BTreeMap<PlaceId, Currency>,
) -> Result<ListedContribution, GoalsError> {
    let place_currency = match contribution.place_amount {
        Some(_) => Some(
            *currencies
                .get(&contribution.place)
                .ok_or_else(|| GoalsError::Unavailable(Box::new(PlaceMissing)))?,
        ),
        None => None,
    };
    Ok(ListedContribution {
        contribution,
        place_currency,
    })
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;
    use crate::application::tests::{
        add, adding, assert_code, assert_unavailable, made, place, place_in,
    };
    use crate::domain::amount::tests::amount;
    use crate::testing::Fakes;

    fn input(user: UserId, goal: GoalId, limit: u32) -> ListContributionsInput {
        ListContributionsInput {
            user,
            goal,
            limit: PageLimit::new(limit).unwrap(),
            after: None,
        }
    }

    #[tokio::test]
    async fn they_come_newest_first_by_their_date_a_page_at_a_time() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let goal = made(&fakes, user, "100").await;
        let bank = place(&fakes, user);
        // Recorded in another order than they are dated.
        let mut expected = vec![];
        for days in [2, 0, 1] {
            let mut input = adding(&fakes, user, goal, bank, "1");
            input.contribution.occurred_at -= Duration::days(days);
            expected.push((days, input.id));
            fakes.record_contribution().execute(input).await.unwrap();
        }
        expected.sort();
        // No place is read, since every one is in the goal's currency.
        fakes.places.outage.set(true);
        let list = fakes.list_contributions();
        let mut page = list.execute(input(user, goal, 2)).await.unwrap();
        assert_eq!(page.items.len(), 2);
        let next = page.next.take().unwrap();
        let rest = ListContributionsInput {
            after: Some(ContributionKey::decode(next.as_str()).unwrap()),
            ..input(user, goal, 2)
        };
        let rest = list.execute(rest).await.unwrap();
        assert_eq!(rest.next, None);
        page.items.extend(rest.items);
        let listed = page.items.iter().map(|listed| listed.contribution.id);
        let expected = expected.iter().map(|(_, id)| *id);
        assert_eq!(listed.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn the_money_in_another_currency_carries_it() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let goal = made(&fakes, user, "100").await;
        add(&fakes, user, goal, place(&fakes, user), "1").await;
        fakes.clock.advance(Duration::minutes(1));
        let mut dollars = adding(
            &fakes,
            user,
            goal,
            place_in(&fakes, user, Currency::USD),
            "4",
        );
        dollars.contribution.place_amount = Some(amount("0.01"));
        fakes.record_contribution().execute(dollars).await.unwrap();
        let list = fakes.list_contributions();
        // A currency needs no price.
        fakes.places.prices_outage.set(true);
        let page = list.execute(input(user, goal, 50)).await.unwrap();
        let shown = page.items.iter().map(|listed| listed.place_currency);
        assert_eq!(shown.collect::<Vec<_>>(), [Some(Currency::USD), None]);
        fakes.places.outage.set(true);
        assert_unavailable(list.execute(input(user, goal, 50)).await);
    }

    #[tokio::test]
    async fn another_person_s_goal_is_not_found() {
        let fakes = Fakes::default();
        let goal = made(&fakes, UserId::generate(), "100").await;
        let list = fakes.list_contributions();
        let refused = list.execute(input(UserId::generate(), goal, 50)).await;
        assert_code(refused, "GOAL_NOT_FOUND");
        fakes.goals.outage.set(true);
        assert_unavailable(list.execute(input(UserId::generate(), goal, 50)).await);
    }
}
