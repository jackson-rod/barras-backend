//! `ListObservations`: the months of a series, the newest first (BAR-32 spec §3.13, §3.17).

use std::sync::Arc;

use barras_kernel::{Clock, Entitlements, Feature, PageLimit};

use crate::domain::attribution::Attribution;
use crate::domain::errors::IndicatorsError;
use crate::domain::observation::Observation;
use crate::domain::period::Period;
use crate::domain::series::Series;
use crate::ports::ObservationStore;

/// How many months a plan without `FullHistory` sees: the newest ones.
const NEWEST: u32 = 12;

/// What `ListObservations` is asked: of which series; the months before which one; and what the
/// person who asks may see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListObservationsInput {
    pub series: Series,
    pub before: Option<Period>,
    pub entitlements: Entitlements,
}

/// A page of a series' months.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListObservationsOutput {
    pub items: Vec<Observation>,
    /// The month the next page comes before; none on the last page, and always none for a plan
    /// without `FullHistory`.
    pub next: Option<Period>,
    /// Whether older months exist, whatever the plan lets the person see.
    pub more: bool,
    /// Whom the months are owed to; no one when there are none.
    pub sources: Vec<Attribution>,
}

/// The months of a series: every one, 50 a page, with `FullHistory`; the 12 newest without it. The
/// plan is judged before anything is read.
pub struct ListObservations {
    pub observations: Arc<dyn ObservationStore>,
    pub attribution: Attribution,
    pub clock: Arc<dyn Clock>,
}

impl ListObservations {
    pub async fn execute(
        &self,
        input: ListObservationsInput,
    ) -> Result<ListObservationsOutput, IndicatorsError> {
        let sees_all = input
            .entitlements
            .allows(Feature::FullHistory, self.clock.now());
        if input.before.is_some() && !sees_all {
            return Err(IndicatorsError::PlanRequired);
        }
        let limit = if sees_all { PageLimit::MAX } else { NEWEST };
        // One past the limit, to know whether others follow.
        let mut items = self
            .observations
            .newest(input.series, input.before, limit + 1)
            .await?;
        let more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let next = items
            .last()
            .filter(|_| more && sees_all)
            .map(|last| last.period);
        let sources = (!items.is_empty()).then_some(self.attribution);
        Ok(ListObservationsOutput {
            items,
            next,
            more,
            sources: sources.into_iter().collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Plan;
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::percent::tests::percent;
    use crate::domain::period::tests::period;
    use crate::testing::{DANE, Fakes};

    const NOW: OffsetDateTime = datetime!(2026-12-23 15:00 UTC);

    /// The fakes with as many months of inflation, the newest November 2026.
    fn fakes_of(months: u16) -> Fakes {
        let fakes = Fakes::default();
        fakes.clock.set(NOW);
        let kept: Vec<_> = (0..months)
            .map(|back| Observation {
                period: period("2026-11").back(back),
                value: percent("6.62"),
            })
            .collect();
        fakes.observations.hold(Series::Inflation, &kept);
        fakes
    }

    async fn list(
        fakes: &Fakes,
        before: Option<Period>,
        entitlements: Entitlements,
    ) -> Result<ListObservationsOutput, IndicatorsError> {
        let input = ListObservationsInput {
            series: Series::Inflation,
            before,
            entitlements,
        };
        fakes.list_observations().execute(input).await
    }

    fn pro() -> Entitlements {
        Entitlements::new(Plan::Pro, None)
    }

    #[tokio::test]
    async fn lite_sees_the_12_newest_and_whether_there_are_more() {
        for (months, more) in [(12, false), (13, true)] {
            let page = list(&fakes_of(months), None, Entitlements::lite())
                .await
                .unwrap();
            assert_eq!(page.items.len(), 12);
            assert_eq!(page.items[0].period, period("2026-11"));
            assert_eq!((page.more, page.next), (more, None));
            assert_eq!(page.sources, [DANE]);
        }
    }

    #[tokio::test]
    async fn pro_reads_every_month_a_page_after_another() {
        let fakes = fakes_of(101);
        let mut before = None;
        let mut read = Vec::new();
        for (length, more) in [(50, true), (50, true), (1, false)] {
            let page = list(&fakes, before, pro()).await.unwrap();
            assert_eq!((page.items.len(), page.more), (length, more));
            assert_eq!(page.next.is_some(), more);
            read.extend(page.items.iter().map(|month| month.period));
            before = page.next;
        }
        let every: Vec<_> = (0..101).map(|back| period("2026-11").back(back)).collect();
        assert_eq!(read, every);
    }

    #[tokio::test]
    async fn a_cursor_needs_the_plan_before_anything_is_read() {
        let fakes = fakes_of(13);
        fakes.observations.outage.set(true);
        let ended = Entitlements::new(Plan::Pro, Some(NOW - Duration::SECOND));
        for entitlements in [Entitlements::lite(), ended] {
            let page = list(&fakes, Some(period("2026-01")), entitlements).await;
            assert_code(page, IndicatorsError::PLAN_REQUIRED);
        }
        let page = list(&fakes, None, Entitlements::lite()).await;
        assert_code(page, IndicatorsError::UNAVAILABLE);
    }

    #[tokio::test]
    async fn a_series_without_months_owes_no_one() {
        let page = list(&fakes_of(0), None, pro()).await.unwrap();
        assert_eq!(
            page,
            ListObservationsOutput {
                items: vec![],
                next: None,
                more: false,
                sources: vec![]
            }
        );
    }
}
