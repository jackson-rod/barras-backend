//! `KeySetRefresher`: the tasks that keep the key sets of Apple and Google loaded in the verifier
//! of their ID tokens, one per provider (BAR-16 plan R7). Every fetch runs in its provider's task,
//! never on a request's path: a token whose key the set lacks only nudges it.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_crypto::{IdTokens, KeyMissing, PublishedKey};
use barras_adapter_providers::{JsonWebKey, KeySetSource};
use barras_identity::domain::provider::Provider;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};

/// How long a loaded set stands before it is fetched again.
const REFRESH: Duration = Duration::from_secs(6 * 60 * 60);

/// The least time between two fetches of a provider's set, whatever asked for them: a failure
/// before the first load, or a run of tokens whose key the set lacks, costs one fetch a minute.
const COOLDOWN: Duration = Duration::from_secs(60);

/// The code of a set in which the verifier can use no key, a code of the log alone.
const NO_USABLE_KEY: &str = "KEY_SET_NO_USABLE_KEY";

/// What a provider's set is read from: its URL in the binary, a fake in the tests.
#[async_trait]
pub trait FetchKeySet: Send + Sync + 'static {
    /// Reads the set, every key as published; a failure answers its stable code alone, which is
    /// all the log keeps.
    async fn fetch(&self) -> Result<Vec<PublishedKey>, &'static str>;
}

#[async_trait]
impl FetchKeySet for KeySetSource {
    async fn fetch(&self) -> Result<Vec<PublishedKey>, &'static str> {
        let set = Self::fetch(self).await.map_err(|error| error.code())?;
        Ok(set.keys.into_iter().map(published).collect())
    }
}

/// A key as the providers adapter reads it, as the verifier takes it: each member as given.
fn published(key: JsonWebKey) -> PublishedKey {
    PublishedKey {
        kty: key.kty,
        kid: key.kid,
        alg: key.alg,
        usage: key.usage,
        n: key.n,
        e: key.e,
    }
}

/// The verifier's `KeyMissing`: a token that names a key its provider's set lacks wakes that
/// provider's task, at once and without waiting for it.
#[derive(Default)]
pub struct Nudges {
    apple: Notify,
    google: Notify,
}

impl Nudges {
    const fn of(&self, provider: Provider) -> &Notify {
        match provider {
            Provider::Apple => &self.apple,
            Provider::Google => &self.google,
        }
    }
}

impl KeyMissing for Nudges {
    fn key_missing(&self, provider: Provider) {
        self.of(provider).notify_one();
    }
}

/// What the refresher runs on: the verifier it loads, the nudges that verifier gives, and each
/// provider's source.
pub struct KeySets {
    pub id_tokens: Arc<IdTokens>,
    pub nudges: Arc<Nudges>,
    pub apple: Arc<dyn FetchKeySet>,
    pub google: Arc<dyn FetchKeySet>,
}

/// The two tasks, Apple's and Google's, that fetch their sets and load them.
pub struct KeySetRefresher {
    tasks: [JoinHandle<()>; 2],
}

impl KeySetRefresher {
    /// Spawns a task per provider on the current runtime; each fetches its set at once.
    pub fn spawn(sets: KeySets) -> Self {
        let KeySets {
            id_tokens,
            nudges,
            apple,
            google,
        } = sets;
        let task = |provider, source| {
            tokio::spawn(refresh(
                provider,
                source,
                Arc::clone(&id_tokens),
                Arc::clone(&nudges),
            ))
        };
        Self {
            tasks: [task(Provider::Apple, apple), task(Provider::Google, google)],
        }
    }

    /// Ends both tasks, a fetch in flight included, which then logs nothing; the sets loaded stay
    /// in the verifier. Returns once both have ended, so that nothing they do comes after.
    pub async fn stop(mut self) {
        for task in &self.tasks {
            task.abort();
        }
        for task in &mut self.tasks {
            // A task that `abort` ended is what is asked; only one that panicked before is told.
            if let Err(error) = task.await
                && error.is_panic()
            {
                tracing::error!(error = %error, "a key set's refresher ended in a panic");
            }
        }
    }
}

/// A refresher dropped without [`stop`](KeySetRefresher::stop), as when the servers fail before
/// the shutdown, ends its tasks all the same, without waiting for them: a dropped `JoinHandle`
/// would leave its task running.
impl Drop for KeySetRefresher {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// Fetches `provider`'s set and loads it, for as long as the task runs: again a minute after a
/// failure until a set loads, then every [`REFRESH`], or once a [`COOLDOWN`] has passed since the
/// last fetch when a token names a key the set lacks. A failure leaves the set loaded before in
/// place (BAR-16 plan R7).
async fn refresh(
    provider: Provider,
    source: Arc<dyn FetchKeySet>,
    id_tokens: Arc<IdTokens>,
    nudges: Arc<Nudges>,
) {
    let nudge = nudges.of(provider);
    let mut loaded = false;
    loop {
        let fetched_at = Instant::now();
        match fetch_and_load(provider, source.as_ref(), &id_tokens).await {
            Ok(()) => loaded = true,
            Err(code) => {
                tracing::warn!(
                    provider = provider.as_str(),
                    code,
                    "a key set was not fetched"
                );
            }
        }
        // The fetch just made answers the nudges that came while it ran: a token that still names
        // a key the set lacks nudges again, and is answered once the minute ends.
        let _ = std::pin::pin!(nudge.notified()).enable();
        sleep_until(fetched_at + COOLDOWN).await;
        if loaded {
            tokio::select! {
                () = sleep_until(fetched_at + REFRESH) => {}
                () = nudge.notified() => {}
            }
        }
    }
}

async fn fetch_and_load(
    provider: Provider,
    source: &dyn FetchKeySet,
    id_tokens: &IdTokens,
) -> Result<(), &'static str> {
    let keys = source.fetch().await?;
    id_tokens
        .load(provider, keys)
        .map(|_| ())
        .map_err(|_| NO_USABLE_KEY)
}

#[cfg(test)]
mod tests;
