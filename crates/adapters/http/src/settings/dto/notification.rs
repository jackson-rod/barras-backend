//! `SettingsNotification`: the body that turns one kind of push notification on or off (BAR-97
//! spec §3.14; BAR-31 plan S12).

use barras_kernel::UserId;
use barras_settings::application::SetNotificationInput;
use barras_settings::domain::notification_kind::NotificationKind;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::refusals::Refusals;

/// One switch of the notifications: a switch has two positions, so both fields are required and
/// `null` means nothing.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SettingsNotification {
    /// The kind of notification: `price_alerts`, `trends`, `news` or `goals`.
    // Each read as an `Option`, so that `null` answers `is required` as a field left out does,
    // and one answer names both: serde would stop at the first field it misses.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    kind: Option<String>,
    /// Whether the person wants notifications of the kind.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    enabled: Option<bool>,
}

impl SettingsNotification {
    pub(crate) fn into_input(self, user: UserId) -> Result<SetNotificationInput, ApiError> {
        let mut refusals = Refusals::default();
        let kind = refusals
            .require("kind", self.kind)
            .and_then(|code| refusals.code::<NotificationKind>("kind", &code));
        let enabled = refusals.require("enabled", self.enabled);
        let (kind, enabled) = refusals.finish(kind.zip(enabled))?;
        Ok(SetNotificationInput {
            user,
            kind,
            enabled,
        })
    }
}
