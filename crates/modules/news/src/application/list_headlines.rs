//! `ListHeadlines`: the headlines, the newest first (BAR-32 spec §3.10, §3.17; BAR-37 plan R8).

use std::sync::Arc;

use barras_kernel::{Clock, Entitlements, Feature, InstrumentId, PageLimit};

use crate::domain::errors::NewsError;
use crate::domain::headline::{Attribution, HeadlineId, ListedHeadline};
use crate::ports::HeadlineStore;

/// How many headlines a plan without `AllNews` sees: the newest ones (ADR-0021).
const NEWEST: u32 = 8;

/// What `ListHeadlines` is asked: of which instrument, or of all; after which headline; and what the
/// person who asks may see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListHeadlinesInput {
    pub instrument: Option<InstrumentId>,
    pub after: Option<HeadlineId>,
    pub entitlements: Entitlements,
}

/// A page of the headlines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListHeadlinesOutput {
    pub items: Vec<ListedHeadline>,
    /// What the next page comes after; none on the last page, and always none for a plan without
    /// `AllNews`.
    pub next: Option<HeadlineId>,
    /// Whether older headlines exist, whatever the plan lets the person see.
    pub more: bool,
    /// Whom the headlines are owed to.
    pub attribution: Attribution,
}

/// The headlines, whole or of one instrument: every one, 50 a page, with `AllNews`; the 8 newest
/// without it. The plan is judged before anything is read.
pub struct ListHeadlines {
    pub headlines: Arc<dyn HeadlineStore>,
    pub attribution: Attribution,
    pub clock: Arc<dyn Clock>,
}

impl ListHeadlines {
    pub async fn execute(
        &self,
        input: ListHeadlinesInput,
    ) -> Result<ListHeadlinesOutput, NewsError> {
        let sees_all = input
            .entitlements
            .allows(Feature::AllNews, self.clock.now());
        if input.after.is_some() && !sees_all {
            return Err(NewsError::PlanRequired);
        }
        let limit = if sees_all { PageLimit::MAX } else { NEWEST };
        // One past the limit, to know whether others follow.
        let mut items = self
            .headlines
            .newest(input.instrument, input.after, limit + 1)
            .await?;
        let more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let next = items
            .last()
            .filter(|_| more && sees_all)
            .map(|last| last.id);
        Ok(ListHeadlinesOutput {
            items,
            next,
            more,
            attribution: self.attribution,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{FixedClock, Plan};
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::headline::TaggedHeadline;
    use crate::testing::{FakeHeadlines, SAMPLE_ATTRIBUTION, headline};

    const NOW: OffsetDateTime = datetime!(2026-12-23 15:00 UTC);

    /// A store of as many headlines, a minute apart but for the last two, which share their date;
    /// every third is tagged with the instrument.
    async fn store_of(count: u32, instrument: InstrumentId) -> Arc<FakeHeadlines> {
        let one = |index: u32| TaggedHeadline {
            headline: headline(
                "El dólar baja",
                &format!("economia/{index}/"),
                NOW - Duration::MINUTE * index.min(count.saturating_sub(2)),
            ),
            instruments: if index.is_multiple_of(3) {
                vec![instrument]
            } else {
                vec![]
            },
        };
        let headlines: Vec<_> = (0..count).map(one).collect();
        let store = FakeHeadlines::default();
        store.record(&headlines, NOW).await.unwrap();
        Arc::new(store)
    }

    async fn list(
        store: &Arc<FakeHeadlines>,
        instrument: Option<InstrumentId>,
        after: Option<HeadlineId>,
        entitlements: Entitlements,
    ) -> Result<ListHeadlinesOutput, NewsError> {
        let use_case = ListHeadlines {
            headlines: store.clone(),
            attribution: SAMPLE_ATTRIBUTION,
            clock: Arc::new(FixedClock::new(NOW)),
        };
        let input = ListHeadlinesInput {
            instrument,
            after,
            entitlements,
        };
        use_case.execute(input).await
    }

    fn pro() -> Entitlements {
        Entitlements::new(Plan::Pro, None)
    }

    fn trial_ending(at: OffsetDateTime) -> Entitlements {
        Entitlements::new(Plan::Pro, Some(at))
    }

    #[tokio::test]
    async fn lite_and_an_expired_trial_get_the_8_newest_and_whether_there_are_more() {
        for (count, shown, more) in [
            (0, 0, false),
            (8, 8, false),
            (9, 8, true),
            (50, 8, true),
            (51, 8, true),
        ] {
            let store = store_of(count, InstrumentId::generate()).await;
            let newest = store.newest(None, None, 8).await.unwrap();
            for entitlements in [Entitlements::lite(), trial_ending(NOW)] {
                let output = list(&store, None, None, entitlements).await.unwrap();
                assert_eq!(output.items.len(), shown, "{count}");
                assert_eq!(output.items, newest, "{count}");
                assert_eq!((output.next, output.more), (None, more), "{count}");
            }
        }
    }

    #[tokio::test]
    async fn pro_and_a_trial_in_force_get_50_and_a_cursor_when_there_are_more() {
        for (count, shown, more) in [
            (8, 8, false),
            (9, 9, false),
            (50, 50, false),
            (51, 50, true),
        ] {
            let store = store_of(count, InstrumentId::generate()).await;
            for entitlements in [pro(), trial_ending(NOW + Duration::SECOND)] {
                let output = list(&store, None, None, entitlements).await.unwrap();
                assert_eq!((output.items.len(), output.more), (shown, more), "{count}");
                let last = output.items.last().map(|last| last.id);
                assert_eq!(output.next, last.filter(|_| more), "{count}");
            }
        }
    }

    // The 50th and the 51st share their date, so the first page ends between the two.
    #[tokio::test]
    async fn the_pages_visit_every_headline_once_the_newest_first() {
        let store = store_of(51, InstrumentId::generate()).await;
        let first = list(&store, None, None, pro()).await.unwrap();
        let second = list(&store, None, first.next, pro()).await.unwrap();
        assert_eq!((second.next, second.more), (None, false));

        let visited: Vec<_> = first.items.iter().chain(&second.items).collect();
        assert_eq!(visited.len(), 51);
        let place = |one: &ListedHeadline| (one.headline.published_at(), one.id);
        assert!(visited.windows(2).all(|two| place(two[0]) > place(two[1])));
    }

    #[tokio::test]
    async fn an_instrument_has_its_own_headlines_and_an_id_of_none_is_followed_by_none() {
        let instrument = InstrumentId::generate();
        let store = store_of(9, instrument).await;
        let output = list(&store, Some(instrument), None, pro()).await.unwrap();
        assert_eq!((output.items.len(), output.more), (3, false));
        assert_eq!(output.attribution, SAMPLE_ATTRIBUTION);
        assert!(
            output
                .items
                .iter()
                .all(|one| one.instruments == [instrument])
        );

        let untagged = list(&store, Some(InstrumentId::generate()), None, pro()).await;
        assert_eq!(untagged.unwrap().items, []);
        let unknown = list(&store, None, Some(HeadlineId::generate()), pro()).await;
        assert_eq!(unknown.unwrap().items, []);
    }

    #[tokio::test]
    async fn a_plan_that_lacks_the_cursor_is_refused_before_the_store_is_read() {
        let store = Arc::new(FakeHeadlines::default());
        store.outage.set(true);
        let after = Some(HeadlineId::generate());
        for entitlements in [Entitlements::lite(), trial_ending(NOW)] {
            let refused = list(&store, None, after, entitlements).await;
            assert_code(refused, NewsError::PLAN_REQUIRED);
        }
        assert_code(
            list(&store, None, after, pro()).await,
            NewsError::UNAVAILABLE,
        );
    }
}
