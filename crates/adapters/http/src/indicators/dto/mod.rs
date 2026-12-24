//! The query and the answers of the routes of indicators (BAR-39 plan, Contract).

mod attribution;
mod bank_rates;
mod figures;
mod observation_page;
mod observations;

pub(super) use bank_rates::BankRates;
pub(super) use figures::Indicators;
pub(super) use observation_page::ObservationPage;
pub(super) use observations::Observations;
