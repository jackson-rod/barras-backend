//! The port of the limit on the connections a peer opens (spec §6.1).

use std::net::IpAddr;
use std::time::Duration;

use async_trait::async_trait;

use super::PortError;

/// The limit on the websockets one address opens, shared by every node. `barras-api` bridges it
/// to Valkey's rate limiter.
#[async_trait]
pub trait ConnectLimiter: Send + Sync {
    /// Counts a connection of `peer`, and answers whether it is within the limit.
    async fn check(&self, peer: IpAddr) -> Result<ConnectDecision, PortError>;
}

/// What the limiter answers a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectDecision {
    /// Within the limit.
    Allowed,
    /// Over the limit: the peer may try again after `retry_after`.
    Limited { retry_after: Duration },
}
