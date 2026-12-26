//! What two or more of the module's use cases share.

mod cash_flows;
mod followed_prices;
mod kept_places;

pub(super) use cash_flows::{cash_flows, rated_days};
pub(super) use followed_prices::followed_prices;
pub(super) use kept_places::kept_places;
