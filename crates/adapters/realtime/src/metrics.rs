//! The gateway's metrics (spec §4.3), in the `prometheus` registry the composition root hands
//! over, beside the HTTP adapter's: nothing is global, and every label takes bounded values
//! (ADR-0029).

use prometheus::{IntCounter, IntCounterVec, IntGauge, Opts, Registry};
use thiserror::Error;

use crate::close::CloseReason;
use crate::session::Ending;

/// The label of a session that the client closed first.
const CLOSED_BY_THE_CLIENT: &str = "client";

/// The label of a session that ended without a close: the connection broke, or took no frame.
const LOST: &str = "lost";

/// The label of a session whose task was stopped before it ended, as the shutdown stops those
/// still open past the close's grace.
const ABORTED: &str = "aborted";

/// The gateway's metrics could not be registered, as when the registry holds them already: a
/// fault of the composition root. The cause is the [`source`](std::error::Error::source).
#[derive(Debug, Error)]
#[error("the realtime gateway's metrics could not be registered")]
pub struct MetricsError(#[source] prometheus::Error);

/// The type of an event a session sent, as its metric counts it. A user's events are counted
/// under one value, since their producers choose their types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EventType {
    Ready,
    Error,
    Resync,
    Tick,
    Trend,
    User,
}

impl EventType {
    const ALL: [Self; 6] = [
        Self::Ready,
        Self::Error,
        Self::Resync,
        Self::Tick,
        Self::Trend,
        Self::User,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Error => "error",
            Self::Resync => "resync",
            Self::Tick => "tick",
            Self::Trend => "trend",
            Self::User => "user",
        }
    }
}

/// The sessions open, how they ended, the events they sent and the ticks they skipped.
#[derive(Debug, Clone)]
pub(crate) struct GatewayMetrics {
    open: IntGauge,
    closes: IntCounterVec,
    sent: IntCounterVec,
    ticks_dropped: IntCounter,
}

impl GatewayMetrics {
    /// Registers `realtime_connections_open`, `realtime_closes_total`,
    /// `realtime_events_sent_total` and `realtime_ticks_dropped_total` in `registry`.
    pub(crate) fn register(registry: &Registry) -> Result<Self, MetricsError> {
        let open = IntGauge::new(
            "realtime_connections_open",
            "Websocket sessions open on this node.",
        )
        .map_err(MetricsError)?;
        let closes = IntCounterVec::new(
            Opts::new(
                "realtime_closes_total",
                "Websocket sessions ended, by the code the gateway closed them with, `client` \
                 when the client closed first, `lost` when the connection ended without a close, \
                 or `aborted` when the shutdown stopped the session before it ended.",
            ),
            &["code"],
        )
        .map_err(MetricsError)?;
        let sent = IntCounterVec::new(
            Opts::new(
                "realtime_events_sent_total",
                "Events sent to websocket clients, by type: `user` for every event of a user.",
            ),
            &["type"],
        )
        .map_err(MetricsError)?;
        let ticks_dropped = IntCounter::new(
            "realtime_ticks_dropped_total",
            "Ticks superseded by a newer one of their instrument before a connection that follows \
             it was sent them.",
        )
        .map_err(MetricsError)?;
        for collector in [
            Box::new(open.clone()) as Box<dyn prometheus::core::Collector>,
            Box::new(closes.clone()),
            Box::new(sent.clone()),
            Box::new(ticks_dropped.clone()),
        ] {
            registry.register(collector).map_err(MetricsError)?;
        }
        let metrics = Self {
            open,
            closes,
            sent,
            ticks_dropped,
        };
        // Every series from the start, at 0, so that a rate over one is never missing.
        for label in labels() {
            metrics
                .closes
                .get_metric_with_label_values(&[&label])
                .map_err(MetricsError)?;
        }
        for kind in EventType::ALL {
            metrics
                .sent
                .get_metric_with_label_values(&[kind.label()])
                .map_err(MetricsError)?;
        }
        Ok(metrics)
    }

    /// Counts an event of `kind` sent. A failure is logged and dropped, as in
    /// [`ended`](Self::ended).
    pub(crate) fn sent(&self, kind: EventType) {
        let counted = self
            .sent
            .get_metric_with_label_values(&[kind.label()])
            .map(|counter| counter.inc());
        if let Err(error) = counted {
            tracing::warn!(error = %error, "a realtime event sent could not be counted");
        }
    }

    /// Counts `count` ticks superseded before a connection was sent them.
    pub(crate) fn ticks_dropped(&self, count: u64) {
        self.ticks_dropped.inc_by(count);
    }

    /// Counts a session as open until the value it returns is dropped, a panic included.
    pub(crate) fn opened(&self) -> OpenSession {
        self.open.inc();
        OpenSession {
            metrics: self.clone(),
            ended: false,
        }
    }

    /// Counts a session that ended under `label`. A failure is logged and dropped: the metrics
    /// never cost a session anything.
    fn count_end(&self, label: &str) {
        let counted = self
            .closes
            .get_metric_with_label_values(&[label])
            .map(|counter| counter.inc());
        if let Err(error) = counted {
            // The error says how many labels were given, never their values.
            tracing::warn!(error = %error, "a websocket's end could not be counted");
        }
    }
}

/// A session counted as open. Dropped before its end is counted, as when the shutdown aborts its
/// task, it is counted as `aborted`.
pub(crate) struct OpenSession {
    metrics: GatewayMetrics,
    ended: bool,
}

impl OpenSession {
    /// Counts the session as ended as `ending` says, and no longer open.
    pub(crate) fn ended(mut self, ending: Ending) {
        self.ended = true;
        self.metrics.count_end(&label_of(ending));
    }
}

impl Drop for OpenSession {
    fn drop(&mut self) {
        self.metrics.open.dec();
        if !self.ended {
            self.metrics.count_end(ABORTED);
        }
    }
}

/// The label of `ending`: the code the gateway closed with, `client` or `lost`.
fn label_of(ending: Ending) -> String {
    match ending {
        Ending::Closed(reason) => reason.code().to_string(),
        Ending::ClientClosed => CLOSED_BY_THE_CLIENT.to_owned(),
        Ending::Lost => LOST.to_owned(),
    }
}

/// Every label a close can take.
fn labels() -> impl Iterator<Item = String> {
    CloseReason::ALL
        .into_iter()
        .map(Ending::Closed)
        .chain([Ending::ClientClosed, Ending::Lost])
        .map(label_of)
        .chain([ABORTED.to_owned()])
}
