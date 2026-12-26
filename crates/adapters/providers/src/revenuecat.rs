//! RevenueCat, which sells Pro through the stores (BAR-53 spec §3.2; BAR-54 plan R6, R7, R7b, R7c,
//! R11; ADR-0060): billing's `SubscriptionSource` and `CustomerRemover`, as one provider of the
//! template, `revenuecat`, over version 2 of its API.
//!
//! The customer's id is a credential and goes in the path of each request, so nothing here logs or
//! quotes a URL.

use std::collections::HashSet;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use barras_billing::domain::customer::CustomerId;
use barras_billing::domain::errors::BillingError;
use barras_billing::domain::external_text::SubscriptionId;
use barras_billing::domain::management_link::ManagementLink;
use barras_billing::domain::reading::CustomerAnswer;
use barras_billing::domain::subscription::{
    PurchaseEnvironment, Store, Subscription, SubscriptionState,
};
use barras_billing::ports::{CustomerRemover, Removal, SubscriptionSource};
use serde::{Deserialize, Deserializer};
use time::OffsetDateTime;
use url::Url;

use crate::client::{Call, Idempotent, json};
use crate::error::{Cause, Kind};
use crate::pace::Pace;
use crate::{
    Attribution, BearerToken, BuildError, ClientSettings, ProviderClient, ProviderError,
    ProviderMetrics, SourceUrl, UserAgent,
};

/// RevenueCat's provider's name, which labels its metrics.
pub const NAME: &str = "revenuecat";

/// Who keeps the subscriptions, and its documentation.
pub const ATTRIBUTION: Attribution = Attribution {
    source: "RevenueCat",
    text: "Subscriptions kept by RevenueCat.",
    link: "https://www.revenuecat.com/docs/api-v2",
};

/// The most subscriptions RevenueCat gives in one page.
const PAGE: usize = 100;
/// The most pages read of one customer. Nobody has a thousand subscriptions.
const PAGES: usize = 10;
/// Far more than a page of 100 takes, at some 2 KB each.
const MAX_BODY_BYTES: usize = 1024 * 1024;

/// The id of a project of RevenueCat, such as `proj1ab2c3d4`: letters, digits, `_` and `-`, 64 at
/// most, so that it is one segment of a path as it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevenueCatProject(String);

impl RevenueCatProject {
    pub fn parse(text: &str) -> Option<Self> {
        let is_one = (1..=64).contains(&text.len())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
        is_one.then(|| Self(text.to_owned()))
    }
}

/// What RevenueCat holds of each customer, read and deleted with the secret key of the project.
pub struct RevenueCat {
    client: ProviderClient,
    /// The project's customers, to which a request adds one's id.
    customers: Url,
    key: BearerToken,
}

impl RevenueCat {
    /// Where RevenueCat serves its API.
    pub const API: &str = "https://api.revenuecat.com";

    /// The project `project` of the API at `base`, [`Self::API`] but in a test, with its secret
    /// `key`. A key that is not a bearer token is refused, quoting nothing.
    pub fn new(
        base: &SourceUrl,
        project: &RevenueCatProject,
        key: String,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        let key = BearerToken::new(key).map_err(|source| BuildError::AccessToken {
            provider: NAME,
            source,
        })?;
        let client = ProviderClient::new(
            NAME,
            user_agent,
            settings.reading_at_most(MAX_BODY_BYTES),
            metrics,
        )?;
        let base = base.url();
        let customers = below(base, &["v2", "projects", &project.0, "customers"])
            .ok_or(BuildError::BaseUrl { provider: NAME })?;
        Ok(Self {
            client: client.accepting_json(),
            customers,
            key,
        })
    }

    /// The same, whose every attempt starts at least `between` after the one before: for the jobs,
    /// which ask for one customer after another and leave the rest of RevenueCat's limit to the
    /// requests.
    pub fn paced(self, between: Duration) -> Self {
        Self {
            client: self.client.paced(Pace::new(between)),
            ..self
        }
    }

    /// Who keeps the subscriptions.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// The address of `customer`, or of what is under them.
    fn address(&self, customer: CustomerId, rest: &[&str]) -> Result<Url, ProviderError> {
        let id = customer.expose().to_string();
        let mut path = vec![id.as_str()];
        path.extend(rest);
        // `new` has added to the same URL already, so this never fails.
        below(&self.customers, &path).ok_or(ProviderError::InsecureOrigin)
    }

    fn call(&self, within: Duration) -> Call<'_> {
        Call::starting(&self.key, within, is_resource_missing)
    }

    async fn subscriptions(
        &self,
        customer: CustomerId,
        within: Duration,
    ) -> Result<CustomerAnswer, ProviderError> {
        let call = self.call(within);
        let address = self.address(customer, &["subscriptions"])?;
        let mut read: Vec<Found> = Vec::new();
        for _ in 0..PAGES {
            let last = read.last().map(|last| last.subscription.id.as_str());
            let page = self
                .client
                .ask(Idempotent::Get, &page_after(&address, last), &call, page_of)
                .await?;
            let Some(page) = page else {
                return if read.is_empty() {
                    Ok(CustomerAnswer::Unknown)
                } else {
                    // Known a page ago, so what was read is not all there was.
                    Err(not_whole())
                };
            };
            let leads_nowhere = page.more && page.found.is_empty();
            read.extend(page.found);
            if leads_nowhere || has_one_twice(&read) {
                return Err(not_whole());
            }
            if !page.more {
                return Ok(CustomerAnswer::Known(bought(read)));
            }
        }
        Err(not_whole())
    }
}

#[async_trait]
impl SubscriptionSource for RevenueCat {
    async fn read(
        &self,
        customer: CustomerId,
        within: Duration,
    ) -> Result<CustomerAnswer, BillingError> {
        self.subscriptions(customer, within)
            .await
            .map_err(unavailable)
    }
}

#[async_trait]
impl CustomerRemover for RevenueCat {
    /// RevenueCat answers before it deletes: its 200 says that it will, and only its 404 that it
    /// has.
    async fn remove(
        &self,
        customer: CustomerId,
        within: Duration,
    ) -> Result<Removal, BillingError> {
        let address = self.address(customer, &[]).map_err(unavailable)?;
        let taken = self
            .client
            .ask(Idempotent::Delete, &address, &self.call(within), |_| Ok(()))
            .await
            .map_err(unavailable)?;
        Ok(taken.map_or(Removal::Gone, |()| Removal::Asked))
    }
}

/// Names the source's host alone: the key is a credential.
impl fmt::Debug for RevenueCat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RevenueCat")
            .field("host", &self.customers.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

fn unavailable(error: ProviderError) -> BillingError {
    BillingError::Unavailable(error.into())
}

fn not_whole() -> ProviderError {
    ProviderError::UnexpectedResponse(Cause::new(Kind::NotTheSubscriptions))
}

/// `base` with `segments` added to its path, each escaped; none for a URL that takes no path.
fn below(base: &Url, segments: &[&str]) -> Option<Url> {
    let mut url = base.clone();
    url.path_segments_mut()
        .ok()?
        .pop_if_empty()
        .extend(segments);
    Some(url)
}

fn page_after(address: &Url, last: Option<&str>) -> Url {
    let mut url = address.clone();
    let mut query = url.query_pairs_mut();
    query.append_pair("limit", &PAGE.to_string());
    if let Some(last) = last {
        query.append_pair("starting_after", last);
    }
    drop(query);
    url
}

/// Whether one came twice: pages that overlap do not say what is missing between them.
fn has_one_twice(read: &[Found]) -> bool {
    let ids: HashSet<&str> = read
        .iter()
        .map(|found| found.subscription.id.as_str())
        .collect();
    ids.len() < read.len()
}

/// Those the customer bought. One that somebody shares with them, or was assigned, is Pro for whoever
/// paid alone; and so is one in a word we do not know (BAR-54 plan R6).
fn bought(read: Vec<Found>) -> Vec<Subscription> {
    read.into_iter()
        .filter(|found| found.purchased)
        .map(|found| found.subscription)
        .collect()
}

/// The body of an answer other than a success, as RevenueCat writes it.
#[derive(Deserialize)]
struct Refusal {
    r#type: String,
}

/// Whether the body of a 404 is RevenueCat's own, and not that of something else at the address.
fn is_resource_missing(body: &[u8]) -> bool {
    json::<Refusal>(body).is_ok_and(|refusal| refusal.r#type == "resource_missing")
}

struct Page {
    found: Vec<Found>,
    more: bool,
}

/// One of a page, and whether the customer is who bought it.
struct Found {
    subscription: Subscription,
    purchased: bool,
}

/// A page as RevenueCat writes it.
#[derive(Deserialize)]
struct PageRecord {
    items: Vec<SubscriptionRecord>,
    #[serde(default, deserialize_with = "next_page")]
    next_page: NextPage,
}

/// Whether another page follows. Its address is not kept: no address of an answer is followed.
#[derive(Default, PartialEq)]
enum NextPage {
    /// The field is left out, which RevenueCat's document gives as the sign of the last page.
    #[default]
    Unsaid,
    Last,
    There,
}

fn next_page<'de, D: Deserializer<'de>>(deserializer: D) -> Result<NextPage, D::Error> {
    let address: Option<String> = Option::deserialize(deserializer)?;
    Ok(address.map_or(NextPage::Last, |_| NextPage::There))
}

#[derive(Deserialize)]
struct SubscriptionRecord {
    id: String,
    gives_access: bool,
    /// Milliseconds since 1970; null for one paused with no date, or without an end. Left out, it is
    /// refused and never read as a null, which would give Pro without an end.
    #[serde(deserialize_with = "written")]
    ends_at: Option<i64>,
    auto_renewal_status: String,
    status: String,
    environment: String,
    store: String,
    management_url: Option<String>,
    ownership: String,
}

/// A value that may be null but not left out, which serde lets an `Option` be.
fn written<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}

fn page_of(body: &[u8]) -> Result<Page, Cause> {
    let record: PageRecord = json(body)?;
    let refused = || Cause::new(Kind::NotTheSubscriptions);
    // A full page is where another may follow, so there silence is not taken as the end.
    if record.next_page == NextPage::Unsaid && record.items.len() >= PAGE {
        return Err(refused());
    }
    let found = record
        .items
        .into_iter()
        .map(found_of)
        .collect::<Option<_>>()
        .ok_or_else(refused)?;
    Ok(Page {
        found,
        more: record.next_page == NextPage::There,
    })
}

fn found_of(record: SubscriptionRecord) -> Option<Found> {
    Some(Found {
        purchased: record.ownership == "purchased",
        subscription: subscription_of(record)?,
    })
}

/// The subscription of `record`; none when its id or its end cannot be read.
fn subscription_of(record: SubscriptionRecord) -> Option<Subscription> {
    let ends_at = match record.ends_at {
        Some(milliseconds) => Some(moment(milliseconds)?),
        None => None,
    };
    Some(Subscription {
        id: SubscriptionId::parse(&record.id).ok()?,
        gives_access: record.gives_access,
        ends_at,
        renews: renews(&record.auto_renewal_status),
        state: state_of(&record.status),
        store: store_of(&record.store),
        environment: environment_of(&record.environment),
        // A link we would not open costs nobody their Pro: the app shows none.
        management_link: record
            .management_url
            .and_then(|link| ManagementLink::parse(&link).ok()),
    })
}

fn moment(milliseconds: i64) -> Option<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(milliseconds) * 1_000_000).ok()
}

/// Whether Pro goes on after the end. Another product is Pro too, the only thing sold; a price the
/// person has yet to accept, a pause and a word we do not know are not.
fn renews(status: &str) -> bool {
    matches!(
        status,
        "will_renew" | "has_already_renewed" | "will_change_product"
    )
}

fn state_of(status: &str) -> SubscriptionState {
    match status {
        "trialing" => SubscriptionState::Trialing,
        "active" => SubscriptionState::Active,
        "expired" => SubscriptionState::Expired,
        "in_grace_period" => SubscriptionState::InGracePeriod,
        "in_billing_retry" => SubscriptionState::InBillingRetry,
        "paused" => SubscriptionState::Paused,
        "incomplete" => SubscriptionState::Incomplete,
        _ => SubscriptionState::Unknown,
    }
}

fn store_of(store: &str) -> Store {
    match store {
        "app_store" => Store::AppStore,
        "play_store" => Store::PlayStore,
        "promotional" => Store::Promotional,
        _ => Store::Unknown,
    }
}

/// Only a purchase said to be real is: any other word is a test's.
fn environment_of(environment: &str) -> PurchaseEnvironment {
    match environment {
        "production" => PurchaseEnvironment::Production,
        _ => PurchaseEnvironment::Test,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_word_of_revenuecat_has_its_own_of_ours() {
        let states = [
            "trialing",
            "active",
            "expired",
            "in_grace_period",
            "in_billing_retry",
            "paused",
            "incomplete",
            "unknown",
        ];
        for state in states {
            use barras_kernel::fixed_code::FixedCode as _;
            assert_eq!(state_of(state).code(), state);
        }
        let renewing = [
            "will_renew",
            "will_not_renew",
            "will_change_product",
            "will_pause",
            "requires_price_increase_consent",
            "has_already_renewed",
            "",
        ]
        .map(renews);
        assert_eq!(renewing, [true, false, true, false, false, true, false]);
    }

    #[test]
    fn a_base_keeps_its_own_path_and_a_segment_cannot_leave_its_place() {
        let base = Url::parse("https://proxy.test/revenuecat/").unwrap();

        let url = below(&base, &["v2", "a/b?c"]).unwrap();

        assert_eq!(url.as_str(), "https://proxy.test/revenuecat/v2/a%2Fb%3Fc");
        assert!(below(&Url::parse("data:text/plain,a").unwrap(), &["v2"]).is_none());
    }
}
