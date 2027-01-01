//! Billing's wiring: the ports of its use cases, which its routes and the webhook's door call.
//!
//! Without the settings of RevenueCat billing is off (BAR-54 plan R12): the subscription and the plan
//! still read from the database, and everything else answers `BILLING_UNAVAILABLE` before it
//! reaches a port, so the ports to RevenueCat and Valkey are [`Unwired`].

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_crypto::{RandomCustomerIds, WebhookSignatures};
use barras_adapter_http::{BillingUseCases, SubscriptionNotices};
use barras_adapter_postgres::{NoticeRepository, Pools, SubscriptionRepository};
use barras_adapter_providers::{ClientSettings, RevenueCat};
use barras_adapter_redis::{InvalidScope, Valkey, ValkeySyncLimit};
use barras_billing::application::{
    CustomerReader, GetCustomer, GetPlan, GetSubscription, HandleNotice, SyncSubscription,
};
use barras_billing::domain::billing_switch::BillingSwitch;
use barras_billing::domain::customer::{Customer, CustomerId};
use barras_billing::domain::errors::BillingError;
use barras_billing::domain::external_text::{NoticeId, NoticeKind};
use barras_billing::domain::reading::{CustomerAnswer, NewReading, Reading, TestPurchases};
use barras_billing::ports::{
    CustomerIds, DueCursor, DueCustomer, Kept, NoticeSignatures, NoticeStore, PlanEvents,
    SubscriptionSource, SubscriptionStore, SyncLimit,
};
use barras_identity::ports::Plans;
use barras_kernel::{Clock, SystemClock, UserId};
use time::OffsetDateTime;

use crate::plan_events::UserPlanEvents;
use crate::plans::BilledPlans;

/// Every port billing's use cases take, and the clock they read.
pub struct BillingPorts {
    switch: BillingSwitch,
    store: Arc<dyn SubscriptionStore>,
    notices: Arc<dyn NoticeStore>,
    signatures: Arc<dyn NoticeSignatures>,
    source: Arc<dyn SubscriptionSource>,
    limit: Arc<dyn SyncLimit>,
    ids: Arc<dyn CustomerIds>,
    events: Arc<dyn PlanEvents>,
    test_purchases: TestPurchases,
    clock: Arc<dyn Clock>,
}

impl BillingPorts {
    /// The stores on `pools`, at the time `clock` gives, identity's too in the binary, with billing
    /// off. Nothing connects until one is used.
    pub fn wire(pools: &Pools, clock: Arc<dyn Clock>) -> Self {
        Self {
            store: Arc::new(SubscriptionRepository::new(pools)),
            notices: Arc::new(NoticeRepository::new(pools)),
            clock,
            ..Self::offline()
        }
    }

    /// These ports with billing on: a person's subscriptions read at `revenuecat`, whose notices
    /// `signatures` checks, and whose `test_purchases` count or not; their limit and the events
    /// of a change of plan, on `valkey`. Nothing connects until a port is used.
    ///
    /// # Errors
    ///
    /// A limit whose scope the rate limiter refuses.
    pub fn switched_on(
        self,
        valkey: &Valkey,
        revenuecat: RevenueCat,
        signatures: WebhookSignatures,
        test_purchases: TestPurchases,
    ) -> Result<Self, InvalidScope> {
        Ok(Self {
            switch: BillingSwitch::On,
            signatures: Arc::new(signatures),
            source: Arc::new(revenuecat),
            limit: Arc::new(ValkeySyncLimit::new(valkey)?),
            ids: Arc::new(RandomCustomerIds::new()),
            events: Arc::new(UserPlanEvents {
                log: valkey.event_log(),
                clock: self.clock.clone(),
            }),
            test_purchases,
            ..self
        })
    }

    /// How RevenueCat is asked while a request waits: two attempts of 1.5 seconds each, which fit in
    /// the 3.5 that the use cases give one request's readings (BAR-54 plan R8b).
    pub fn request_settings() -> ClientSettings {
        ClientSettings {
            request_timeout: Duration::from_millis(1_500),
            attempts: 2,
            ..ClientSettings::default()
        }
    }

    /// The plan of each person as these ports' store has it, for identity.
    pub(crate) fn plans(&self) -> Arc<dyn Plans> {
        Arc::new(BilledPlans(GetPlan {
            store: self.store.clone(),
            clock: self.clock.clone(),
        }))
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        let unwired = Arc::new(Unwired);
        Self {
            switch: BillingSwitch::Off,
            store: unwired.clone(),
            notices: unwired.clone(),
            signatures: unwired.clone(),
            source: unwired.clone(),
            limit: unwired.clone(),
            ids: unwired.clone(),
            events: unwired,
            test_purchases: TestPurchases::Drop,
            clock: Arc::new(SystemClock),
        }
    }

    /// The use cases of the routes of billing, on these ports.
    pub(crate) fn use_cases(&self) -> BillingUseCases {
        BillingUseCases {
            get_subscription: GetSubscription {
                store: self.store.clone(),
                clock: self.clock.clone(),
            },
            get_customer: GetCustomer {
                switch: self.switch,
                store: self.store.clone(),
                ids: self.ids.clone(),
                clock: self.clock.clone(),
            },
            sync: SyncSubscription {
                switch: self.switch,
                limit: self.limit.clone(),
                store: self.store.clone(),
                reader: self.reader(),
                events: self.events.clone(),
                clock: self.clock.clone(),
            },
        }
    }

    /// The webhook of RevenueCat, on these ports.
    pub(crate) fn notices(&self) -> SubscriptionNotices {
        SubscriptionNotices::new(HandleNotice {
            switch: self.switch,
            signatures: self.signatures.clone(),
            notices: self.notices.clone(),
            store: self.store.clone(),
            reader: self.reader(),
            events: self.events.clone(),
            clock: self.clock.clone(),
        })
    }

    fn reader(&self) -> Arc<CustomerReader> {
        Arc::new(CustomerReader {
            store: self.store.clone(),
            source: self.source.clone(),
            test_purchases: self.test_purchases,
            clock: self.clock.clone(),
        })
    }
}

/// Every port of an app that has no billing: each call answers unavailable.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("billing is not wired: this app has none")
    }
}

impl Error for Unwired {}

fn unwired<T>() -> Result<T, BillingError> {
    Err(BillingError::Unavailable(Box::new(Unwired)))
}

#[async_trait]
impl SubscriptionStore for Unwired {
    async fn reading(&self, _user: UserId) -> Result<Option<Reading>, BillingError> {
        unwired()
    }

    async fn readings(&self, _users: &[UserId]) -> Result<HashMap<UserId, Reading>, BillingError> {
        unwired()
    }

    async fn customer(&self, _user: UserId) -> Result<Option<Customer>, BillingError> {
        unwired()
    }

    async fn keep_customer(
        &self,
        _user: UserId,
        _drawn: CustomerId,
        _now: OffsetDateTime,
    ) -> Result<CustomerId, BillingError> {
        unwired()
    }

    async fn named(&self, _names: &[CustomerId]) -> Result<Vec<Customer>, BillingError> {
        unwired()
    }

    async fn keep(&self, _customer: Customer, _new: NewReading) -> Result<Kept, BillingError> {
        unwired()
    }

    async fn due(
        &self,
        _now: OffsetDateTime,
        _after: Option<DueCursor>,
        _limit: u16,
    ) -> Result<Vec<DueCustomer>, BillingError> {
        unwired()
    }

    async fn postpone(
        &self,
        _due: DueCustomer,
        _until: OffsetDateTime,
    ) -> Result<(), BillingError> {
        unwired()
    }
}

#[async_trait]
impl NoticeStore for Unwired {
    async fn is_handled(&self, _id: &NoticeId) -> Result<bool, BillingError> {
        unwired()
    }

    async fn keep(
        &self,
        _id: &NoticeId,
        _kind: &NoticeKind,
        _at: OffsetDateTime,
    ) -> Result<(), BillingError> {
        unwired()
    }

    async fn prune(&self, _before: OffsetDateTime) -> Result<u64, BillingError> {
        unwired()
    }
}

impl NoticeSignatures for Unwired {
    fn check(
        &self,
        _body: &[u8],
        _signature: &str,
        _now: OffsetDateTime,
    ) -> Result<(), BillingError> {
        unwired()
    }
}

#[async_trait]
impl SubscriptionSource for Unwired {
    async fn read(
        &self,
        _customer: CustomerId,
        _within: Duration,
    ) -> Result<CustomerAnswer, BillingError> {
        unwired()
    }
}

#[async_trait]
impl SyncLimit for Unwired {
    async fn sync(&self, _user: UserId) -> Result<(), BillingError> {
        unwired()
    }
}

impl CustomerIds for Unwired {
    fn draw(&self) -> Result<CustomerId, BillingError> {
        unwired()
    }
}

#[async_trait]
impl PlanEvents for Unwired {
    /// Nothing to send: with no reading, no plan changes.
    async fn plan_changed(&self, _user: UserId) {}
}

#[cfg(test)]
mod tests {
    use barras_adapter_http::HttpApp;
    use barras_adapter_http::testing::{TestClient, TestRequest};
    use barras_kernel::AppError;

    use super::*;
    use crate::{Dependencies, build_app};

    #[tokio::test]
    async fn an_offline_app_answers_unavailable_for_each_use_case() {
        let use_cases = BillingPorts::offline().use_cases();
        let user = UserId::generate();

        let read = use_cases.get_subscription.execute(user).await;
        let customer = use_cases.get_customer.execute(user).await;
        let synced = use_cases.sync.execute(user).await;

        assert_eq!(read.unwrap_err().code(), BillingError::UNAVAILABLE);
        assert_eq!(customer.unwrap_err().code(), BillingError::UNAVAILABLE);
        assert_eq!(synced.unwrap_err().code(), BillingError::UNAVAILABLE);
    }

    #[tokio::test]
    async fn the_app_serves_the_webhook_which_answers_unavailable_while_billing_is_off() {
        let app = build_app(Dependencies::offline().unwrap()).unwrap();
        let http: &HttpApp = app.http();

        let answer = TestClient::new(http)
            .send(TestRequest::new("POST", SubscriptionNotices::PATH).body("{}"))
            .await;

        assert_eq!(answer.status, 503);
        assert_eq!(
            answer.error_code().as_deref(),
            Some(BillingError::UNAVAILABLE)
        );
    }
}
