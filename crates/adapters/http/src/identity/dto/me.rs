//! The `data` of `GET /me`, `POST /me/consent` and `DELETE /me/deletion`, and the `user` of a
//! sign-in.

use barras_identity::domain::sign_in;
use barras_kernel as kernel;
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// The signed-in user: who they are, what they may use, and the consent they accepted.
// No `Debug`: it holds the email address, the name and the phone number.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Me {
    #[schema(format = "uuid")]
    id: String,
    #[schema(format = "email")]
    email: String,
    // Described on its type: utoipa would wrap an inline schema that has a description of its
    // own in an `allOf` with an object, which no string matches.
    #[schema(inline)]
    role: Role,
    #[schema(inline)]
    plan: Plan,
    /// When the plan ends, as a trial does; `null` while it does not end.
    #[schema(value_type = Option<String>, format = DateTime)]
    plan_expires_at: Option<Timestamp>,
    /// The latest version of the consent the user accepted.
    #[schema(pattern = "^[a-z0-9.-]{1,32}$")]
    consent_version: String,
    /// Whether that version is the current one: when it is not, the app asks again.
    consent_current: bool,
    #[schema(value_type = String, format = DateTime)]
    created_at: Timestamp,
    /// The name the app greets the user by; `null` until onboarding's first step is saved.
    #[schema(min_length = 1, max_length = 50)]
    name: Option<String>,
    /// The user's phone number, in the shape of E.164; `null` unless they gave one.
    #[schema(pattern = r"^\+[1-9][0-9]{6,14}$")]
    phone: Option<String>,
    /// When the deletion the user asked for is due; `null` while none is pending.
    #[schema(value_type = Option<String>, format = DateTime)]
    deletion_due_at: Option<Timestamp>,
}

/// The user's role.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
enum Role {
    Trader,
}

/// The user's plan.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Plan {
    Lite,
    Pro,
}

impl From<kernel::Role> for Role {
    fn from(role: kernel::Role) -> Self {
        match role {
            kernel::Role::Trader => Self::Trader,
        }
    }
}

impl From<kernel::Plan> for Plan {
    fn from(plan: kernel::Plan) -> Self {
        match plan {
            kernel::Plan::Lite => Self::Lite,
            kernel::Plan::Pro => Self::Pro,
        }
    }
}

impl From<sign_in::Me> for Me {
    fn from(me: sign_in::Me) -> Self {
        Self {
            id: me.id.to_string(),
            email: me.email.as_str().to_owned(),
            role: me.role.into(),
            plan: me.entitlements.plan().into(),
            plan_expires_at: me.entitlements.expires_at().map(Timestamp::from),
            consent_version: me.consent_version.as_str().to_owned(),
            consent_current: me.consent_current,
            created_at: me.created_at.into(),
            name: me.name.map(|name| name.as_str().to_owned()),
            phone: me.phone.map(|phone| phone.as_str().to_owned()),
            deletion_due_at: me.deletion_due_at.map(Timestamp::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_plan_is_written_as_its_code() {
        assert_eq!(
            serde_json::to_value(Plan::from(kernel::Plan::Pro)).unwrap(),
            json!("PRO")
        );
        assert_eq!(
            serde_json::to_value(Plan::from(kernel::Plan::Lite)).unwrap(),
            json!("LITE")
        );
    }
}
