//! The client: one URL, a connection for commands built without connecting, and the readiness
//! check.

use std::fmt;
use std::time::Duration;

use redis::aio::{ConnectionManager, ConnectionManagerConfig};
use redis::{Client, Cmd, FromRedisValue, ScriptInvocation};

use crate::fanout::{publish_tick, publish_trend};
use crate::{
    EventLog, Fanout, LatestValues, Limit, RateLimiter, Tick, Trend, ValkeyError,
    ValkeyUnavailable, ValkeyUrl,
};

/// How long every command may take, waiting for a connection included. redis-rs makes a command
/// wait while it reconnects, up to 9.5 seconds with its defaults, so the adapter gives up first
/// (plan, refinement 1).
pub(crate) const COMMAND_LIMIT: Duration = Duration::from_secs(1);

/// The client of one Valkey, from one URL. It connects to nothing when it is built, so that
/// `barras-api` serves while Valkey is down; its connection for commands opens on the first
/// command, and reconnects on its own after Valkey drops it. Every command gives up after one
/// second, waiting for a connection included. The node's subscription has a connection of its
/// own ([`fanout`](Self::fanout)).
///
/// Cloning shares the connection. It has no `Debug` of the driver's, which shows the user name.
#[derive(Clone)]
pub struct Valkey {
    /// The driver's settings, from which the subscription's connection is made.
    client: Client,
    commands: Commands,
}

impl Valkey {
    /// The client of `url`. It must be called inside a tokio runtime, where the connection keeps
    /// a task that watches for the server dropping it. It fails only when the driver refuses its
    /// own settings, which these are not.
    pub fn new(url: &ValkeyUrl) -> Result<Self, ValkeyError> {
        let config = ConnectionManagerConfig::new()
            // redis-rs's defaults, written out so that an upgrade cannot change them unseen; an
            // answer has the whole of the command's limit.
            .set_connection_timeout(Some(COMMAND_LIMIT))
            .set_response_timeout(Some(COMMAND_LIMIT));
        let client = Client::open(url.connection_info())?;
        let manager = ConnectionManager::new_lazy_with_config(client.clone(), config)?;
        Ok(Self {
            client,
            commands: Commands { manager },
        })
    }

    /// The users' event streams, on this client's connection.
    pub fn event_log(&self) -> EventLog {
        EventLog::new(self.commands.clone())
    }

    /// The latest values, such as the instruments' last quotes, on this client's connection.
    pub fn latest_values(&self) -> LatestValues {
        LatestValues::new(self.commands.clone())
    }

    /// The rate limiter of `scope`, a fixed name of the caller's own without `:`, such as
    /// `connect`, which allows each key `limit`, on this client's connection.
    pub fn rate_limiter(&self, scope: &'static str, limit: Limit) -> RateLimiter {
        RateLimiter::new(self.commands.clone(), scope, limit)
    }

    /// A subscription to the realtime channels, on a connection of its own, which connects when
    /// it is first awaited. A node takes one, and fans its messages out in memory (ADR-0011).
    /// Like [`new`](Self::new), it must be called inside a tokio runtime, and fails only when
    /// the driver refuses its own settings.
    pub fn fanout(&self) -> Result<Fanout, ValkeyError> {
        Fanout::new(self.client.clone())
    }

    /// Publishes `tick` to every node's fanout. The time is kept to the millisecond.
    pub async fn publish_tick(&self, tick: &Tick) -> Result<(), ValkeyError> {
        publish_tick(&self.commands, tick).await
    }

    /// Publishes `trend` to every node's fanout. The time is kept to the millisecond.
    pub async fn publish_trend(&self, trend: &Trend) -> Result<(), ValkeyError> {
        publish_trend(&self.commands, trend).await
    }

    /// Whether Valkey answers: one `PING`, which gives up after one second. Its error is a
    /// sentence of a fixed set.
    pub async fn check(&self) -> Result<(), ValkeyUnavailable> {
        let answer: String = self
            .commands
            .query(&redis::cmd("PING"))
            .await
            .map_err(|error| ValkeyUnavailable::from(&error))?;
        if answer == "PONG" {
            Ok(())
        } else {
            Err(ValkeyUnavailable::ProtocolViolated)
        }
    }
}

impl fmt::Debug for Valkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Valkey").finish_non_exhaustive()
    }
}

/// The connection for commands, each limited to [`COMMAND_LIMIT`].
#[derive(Clone)]
pub(crate) struct Commands {
    manager: ConnectionManager,
}

impl Commands {
    /// The answer to `command`, read as `T`.
    pub(crate) async fn query<T: FromRedisValue>(&self, command: &Cmd) -> Result<T, ValkeyError> {
        let mut manager = self.manager.clone();
        match tokio::time::timeout(COMMAND_LIMIT, command.query_async(&mut manager)).await {
            Ok(answer) => Ok(answer?),
            Err(_) => Err(ValkeyError::NoAnswerInTime),
        }
    }

    /// The answer to the script `invocation`, read as `T`. The script is sent by its hash, and
    /// loaded again when Valkey has lost it, as after a restart: both within the limit.
    pub(crate) async fn invoke<T: FromRedisValue>(
        &self,
        invocation: &ScriptInvocation<'_>,
    ) -> Result<T, ValkeyError> {
        let mut manager = self.manager.clone();
        match tokio::time::timeout(COMMAND_LIMIT, invocation.invoke_async(&mut manager)).await {
            Ok(answer) => Ok(answer?),
            Err(_) => Err(ValkeyError::NoAnswerInTime),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_client_is_built_without_a_server() {
        let url = ValkeyUrl::parse("redis://127.0.0.1:9").unwrap();

        let valkey = Valkey::new(&url).unwrap();

        assert_eq!(format!("{valkey:?}"), "Valkey { .. }");
    }
}
