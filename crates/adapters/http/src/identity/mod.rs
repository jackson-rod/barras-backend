//! The identity routes (BAR-14 spec §3.11): the consent, the sign-in with a code sent by email,
//! the session's refresh and sign-out, and the signed-in user.

mod dto;
mod routes;

pub use routes::{IdentityUseCases, identity_routes};
