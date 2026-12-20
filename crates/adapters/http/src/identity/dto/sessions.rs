//! The `data` of `GET /api/v1/me/sessions`: the signed-in person's live sessions.

use barras_identity::application::ListedSession;
use serde::Serialize;
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// One of the signed-in person's live sessions: a device that is signed in.
// No `Debug`: it holds the name a device gave itself, which can be its owner's.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Session {
    /// The id by which the session is closed.
    #[schema(format = "uuid")]
    id: String,
    /// The name the device gave at its sign-in; `null` when it gave none.
    #[schema(min_length = 1, max_length = 64)]
    device_name: Option<String>,
    /// When the device signed in.
    #[schema(value_type = String, format = DateTime)]
    created_at: Timestamp,
    /// When the session's tokens were last refreshed, or its sign-in until then.
    #[schema(value_type = String, format = DateTime)]
    last_used_at: Timestamp,
    /// Whether it is the session that asks.
    current: bool,
}

/// The signed-in person's live sessions, the last used first, at most 50.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Sessions {
    sessions: Vec<Session>,
}

impl From<ListedSession> for Session {
    fn from(ListedSession { session, current }: ListedSession) -> Self {
        Self {
            id: session.id.to_string(),
            device_name: session.device_name.map(|name| name.as_str().to_owned()),
            created_at: session.created_at.into(),
            last_used_at: session.last_used_at.into(),
            current,
        }
    }
}

impl From<Vec<ListedSession>> for Sessions {
    fn from(sessions: Vec<ListedSession>) -> Self {
        Self {
            sessions: sessions.into_iter().map(Session::from).collect(),
        }
    }
}
