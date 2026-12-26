//! The events the server's modules send a person, as the document describes them. Each goes out in
//! the envelope of every one of theirs, [`UserEventFrame`](crate::UserEventFrame), which the gateway
//! writes without knowing its type; so these are the document's shape alone, and each `type` is
//! here once, for the module's sender and the document to share.

use serde::Serialize;
use utoipa::ToSchema;

/// The `type` of an [`EntitlementsChangedEvent`].
pub const ENTITLEMENTS_CHANGED: &str = "entitlements.changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub enum EntitlementsChangedEventType {
    #[serde(rename = "entitlements.changed")]
    EntitlementsChanged,
}

/// The person's plan changed, or the time it ends did: the app refreshes its session, whose new
/// access token carries the plan, and reads `GET /api/v1/subscription` again. It says neither, and
/// is lost when it cannot be sent: the next refresh brings the plan all the same.
#[derive(Debug, Serialize, ToSchema)]
pub struct EntitlementsChangedEvent {
    /// The id the user's history gave it, which a client resumes from.
    #[schema(pattern = "^[0-9]+-[0-9]+$", example = "1795887455087-3")]
    pub id: String,
    pub r#type: EntitlementsChangedEventType,
    /// When the plan was read. RFC 3339, UTC.
    #[schema(value_type = String, format = DateTime)]
    pub ts: String,
    pub data: NoEventData,
}

/// An empty object: the event says that something changed, and the app reads what.
#[derive(Debug, Serialize, ToSchema)]
pub struct NoEventData {}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::RESERVED_EVENT_TYPES;

    #[test]
    fn the_document_s_type_is_the_one_sent_and_none_of_the_gateway_s_own() {
        let documented = serde_json::to_value(EntitlementsChangedEventType::EntitlementsChanged);

        assert_eq!(documented.unwrap(), ENTITLEMENTS_CHANGED);
        assert!(!RESERVED_EVENT_TYPES.contains(&ENTITLEMENTS_CHANGED));
        assert_eq!(serde_json::to_value(NoEventData {}).unwrap(), json!({}));
    }
}
