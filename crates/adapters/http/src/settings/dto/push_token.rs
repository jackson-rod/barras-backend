//! `SettingsPushToken`: the body that keeps the push token of the session that asks (BAR-97 spec
//! §3.15; BAR-31 plan R1, S12).

use barras_kernel::{SessionId, UserId};
use barras_settings::application::KeepPushTokenInput;
use barras_settings::domain::push_token::PushToken;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// The push token Expo gave this installation of the app, kept for the session that sends it.
// No `Debug`: whoever holds the token can send to the phone.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsPushToken {
    /// `ExponentPushToken[…]` or `ExpoPushToken[…]`, at most 200 characters, as
    /// `getExpoPushTokenAsync` gives it.
    // Read as an `Option`, so that `null` answers `is required` as a token left out does.
    #[garde(skip)]
    #[schema(required = true, nullable = false, max_length = 200)]
    token: Option<String>,
}

impl SettingsPushToken {
    /// The token for the session that asks; every rule it breaks is `is not valid`, which quotes
    /// nothing of it.
    pub(crate) fn into_input(
        self,
        user: UserId,
        session: SessionId,
    ) -> Result<KeepPushTokenInput, ApiError> {
        let mut refusals = Refusals::default();
        let token = refusals
            .require("token", self.token)
            .and_then(|text| refusals.read("token", PushToken::new(&text), IS_NOT_VALID));
        let token = refusals.finish(token)?;
        Ok(KeepPushTokenInput {
            user,
            session,
            token,
        })
    }
}
