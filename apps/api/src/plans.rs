//! Identity's `Plans`, bridged to billing's `GetPlan`: the plan every session and `Me` carries
//! (BAR-54 plan R1, R2).

use std::error::Error;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use barras_billing::application::GetPlan;
use barras_identity::domain::errors::IdentityError;
use barras_identity::ports::Plans;
use barras_kernel::{Entitlements, UserId};
use tokio::time::timeout;

use crate::identity::warn_plan_unread;

/// How long the plan may take. A sign-in has spent its code by then and a refresh has rotated its
/// token, so it must end well before the request's own 5 seconds, which would lose the answer.
const PATIENCE: Duration = Duration::from_secs(1);

#[derive(Debug)]
struct TookTooLong;

impl fmt::Display for TookTooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the plan was not read within 1 second")
    }
}

impl Error for TookTooLong {}

/// The plan as billing's store has it, whether or not billing is on.
pub(crate) struct BilledPlans(pub(crate) GetPlan);

#[async_trait]
impl Plans for BilledPlans {
    async fn of(&self, user: UserId) -> Result<Entitlements, IdentityError> {
        match timeout(PATIENCE, self.0.execute(user)).await {
            Ok(Ok(plan)) => Ok(plan),
            Ok(Err(error)) => Err(IdentityError::Unavailable(Box::new(error))),
            Err(_) => Err(IdentityError::Unavailable(Box::new(TookTooLong))),
        }
    }

    fn report_unread(&self, error: &IdentityError) {
        warn_plan_unread(error);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use barras_billing::domain::customer::{Customer, CustomerId};
    use barras_billing::domain::errors::BillingError;
    use barras_billing::domain::reading::{NewReading, Reading};
    use barras_billing::ports::{DueCursor, DueCustomer, Kept, SubscriptionStore};
    use barras_billing::testing::{Fakes, subscription};
    use barras_kernel::{AppError, Plan, SystemClock};
    use time::OffsetDateTime;
    use tokio::time::Instant;

    use super::*;
    use crate::billing::BillingPorts;

    /// A store that has the connection and never answers, as a Postgres that hangs.
    struct Hangs;

    #[async_trait]
    impl SubscriptionStore for Hangs {
        async fn reading(&self, _user: UserId) -> Result<Option<Reading>, BillingError> {
            std::future::pending().await
        }

        async fn readings(
            &self,
            _users: &[UserId],
        ) -> Result<HashMap<UserId, Reading>, BillingError> {
            unimplemented_here()
        }

        async fn customer(&self, _user: UserId) -> Result<Option<Customer>, BillingError> {
            unimplemented_here()
        }

        async fn keep_customer(
            &self,
            _user: UserId,
            _drawn: CustomerId,
            _now: OffsetDateTime,
        ) -> Result<CustomerId, BillingError> {
            unimplemented_here()
        }

        async fn named(&self, _names: &[CustomerId]) -> Result<Vec<Customer>, BillingError> {
            unimplemented_here()
        }

        async fn keep(&self, _customer: Customer, _new: NewReading) -> Result<Kept, BillingError> {
            unimplemented_here()
        }

        async fn due(
            &self,
            _now: OffsetDateTime,
            _after: Option<DueCursor>,
            _limit: u16,
        ) -> Result<Vec<DueCustomer>, BillingError> {
            unimplemented_here()
        }

        async fn postpone(
            &self,
            _due: DueCustomer,
            _until: OffsetDateTime,
        ) -> Result<(), BillingError> {
            unimplemented_here()
        }
    }

    fn unimplemented_here<T>() -> Result<T, BillingError> {
        Err(BillingError::Unavailable("only the plan is read".into()))
    }

    #[tokio::test]
    async fn the_plan_is_billing_s_own() {
        let fakes = Fakes::default();
        let ana = fakes.customer(1);
        let plans = BilledPlans(fakes.get_plan());
        assert_eq!(plans.of(ana.user).await.unwrap(), Entitlements::lite());

        fakes.hold(ana, vec![subscription("a")]);

        assert_eq!(plans.of(ana.user).await.unwrap().plan(), Plan::Pro);
    }

    #[tokio::test(start_paused = true)]
    async fn a_store_that_hangs_is_given_up_after_a_second() {
        let plans = BilledPlans(GetPlan {
            store: Arc::new(Hangs),
            clock: Arc::new(SystemClock),
        });
        let started = Instant::now();

        let error = plans.of(UserId::generate()).await.unwrap_err();

        assert_eq!(started.elapsed(), PATIENCE);
        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        let source = error.source().unwrap().to_string();
        assert_eq!(source, "the plan was not read within 1 second");
    }

    #[tokio::test]
    async fn a_store_that_fails_is_identity_s_unavailable_with_its_cause() {
        let plans = BillingPorts::offline().plans();

        let error = plans.of(UserId::generate()).await.unwrap_err();

        assert_eq!(error.code(), "IDENTITY_UNAVAILABLE");
        assert!(error.source().is_some());
    }
}
