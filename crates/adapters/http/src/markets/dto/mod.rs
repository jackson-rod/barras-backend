//! The query of the catalog's list and the answers of its routes (BAR-33 plan R5, R6, S9). The
//! query reads each parameter as it travels and checks it by hand through `Refusals`, so that one
//! `VALIDATION_FAILED` names every parameter at once.

mod instrument;
mod instrument_page;

pub(super) use instrument::{Instrument, Instruments};
pub(super) use instrument_page::InstrumentPage;
