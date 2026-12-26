//! The plan of a sign-in or a refresh, which no failure to read it may cost (BAR-54 plan R2).

use barras_kernel::{Entitlements, UserId};

use crate::ports::Plans;

/// The person's plan, or Lite, reported, when it cannot be read. By now the code or the token is
/// spent, so an error here could sign the person out. Lite deletes nothing, and the next refresh
/// brings the plan back.
pub(crate) async fn plan_or_lite(plans: &dyn Plans, user: UserId) -> Entitlements {
    match plans.of(user).await {
        Ok(entitlements) => entitlements,
        Err(error) => {
            plans.report_unread(&error);
            Entitlements::lite()
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Plan;

    use super::*;
    use crate::testing::FakePlans;

    #[tokio::test]
    async fn a_plan_that_can_be_read_is_the_answer_and_nothing_is_reported() {
        let plans = FakePlans::default();
        let user = UserId::generate();
        plans.put(user, Entitlements::new(Plan::Pro, None));

        assert_eq!(plan_or_lite(&plans, user).await.plan(), Plan::Pro);
        assert_eq!(plans.unread(), 0);
    }

    #[tokio::test]
    async fn a_plan_that_cannot_be_read_is_lite_and_reported() {
        let plans = FakePlans::default();
        let user = UserId::generate();
        plans.put(user, Entitlements::new(Plan::Pro, None));
        plans.outage.set(true);

        assert_eq!(plan_or_lite(&plans, user).await, Entitlements::lite());
        assert_eq!(plans.unread(), 1);
    }
}
