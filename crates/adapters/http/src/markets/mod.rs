//! The routes of markets: the catalog of instruments (BAR-33 plan R5, R6, R11, S5, S9), and
//! Mercados, its instruments with their prices (BAR-32 spec §3.8), the favourites (§3.12) and the
//! trends (§3.11); and what Pro follows, the lists of instruments and the price alerts (BAR-53 spec
//! §3.10, §3.11).

mod dto;
mod routes;
mod tracker_routes;

pub use routes::{MarketsUseCases, markets_routes};
pub use tracker_routes::{TrackerUseCases, tracker_routes};
