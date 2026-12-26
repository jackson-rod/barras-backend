//! The identity routes (BAR-14 spec §3.11; BAR-97 spec §3.19): the consent, the sign-in with a
//! code sent by email, the session's refresh and sign-out, the signed-in user, their sessions and
//! their passkeys.

mod dto;
mod routes;

pub(crate) use dto::Plan;
pub use routes::{IdentityUseCases, identity_routes};
