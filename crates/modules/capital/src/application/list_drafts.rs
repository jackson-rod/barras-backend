//! `ListDrafts`: what waits for a person to confirm it, newest first, a page at a time (BAR-43 spec
//! §3.9).

use std::sync::Arc;

use barras_kernel::{Page, PageLimit, UserId};

use crate::domain::draft::{Draft, DraftKey};
use crate::domain::errors::CapitalError;
use crate::ports::DraftStore;

/// How many to list, and the last one of the page before, which the boundary decodes from its
/// cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListDraftsInput {
    pub user: UserId,
    pub limit: PageLimit,
    pub after: Option<DraftKey>,
}

/// Reads a page of the person's drafts that hold something to confirm.
pub struct ListDrafts {
    pub drafts: Arc<dyn DraftStore>,
}

impl ListDrafts {
    pub async fn execute(&self, input: ListDraftsInput) -> Result<Page<Draft>, CapitalError> {
        self.drafts.list(input.user, input.limit, input.after).await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::tests::{
        ago, assert_unavailable, discard, drafts_of, purchase, read, receipt,
    };
    use crate::testing::Fakes;

    #[tokio::test]
    async fn the_pages_hold_every_draft_that_waits_once_newest_first_then_by_id() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let mut expected = Vec::new();
        for n in 0..5 {
            // Two of them at one instant.
            fakes.clock.advance(Duration::days(n % 2));
            let parts = Some(purchase(100, ago(1)));
            expected.push(read(&fakes, receipt(user, &n.to_string(), parts)).await);
        }
        expected.sort_by_key(|draft| std::cmp::Reverse(DraftKey::of(draft)));

        let mut input = ListDraftsInput {
            user,
            limit: PageLimit::new(2).unwrap(),
            after: None,
        };
        let mut given = Vec::new();
        for goes_on in [true, true, false] {
            let page = fakes.list_drafts().execute(input).await.unwrap();
            given.extend(page.items);
            assert_eq!(page.next.is_some(), goes_on);
            input.after = page
                .next
                .map(|next| DraftKey::decode(next.as_str()).unwrap());
        }
        assert_eq!(given, expected);
    }

    #[tokio::test]
    async fn a_closed_an_unreadable_and_another_person_s_are_not_listed() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let parts = || Some(purchase(100, ago(1)));
        read(&fakes, receipt(user, "unreadable", None)).await;
        read(&fakes, receipt(UserId::generate(), "theirs", parts())).await;
        let closed = read(&fakes, receipt(user, "closed", parts())).await;
        discard(&fakes, user, closed.id).await.unwrap();
        assert_eq!(drafts_of(&fakes, user).await, []);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.drafts.outage.set(true);
        let input = ListDraftsInput {
            user: UserId::generate(),
            limit: PageLimit::DEFAULT,
            after: None,
        };
        assert_unavailable(fakes.list_drafts().execute(input).await);
    }
}
