//! The body of `POST /me/deletion` and its answer (BAR-97 spec §3.19).

use barras_identity::application;
use barras_identity::domain::deletion;
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::timestamp::Timestamp;

/// When the person wants their account deleted.
#[derive(Debug, Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeletionRequest {
    #[garde(skip)]
    timing: DeletionTiming,
}

/// `in_30_days`, which the app offers first, or `in_24_hours`, for who does not want to wait.
// Each variant is renamed by itself: snake_case would write `in30_days`.
#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
enum DeletionTiming {
    #[serde(rename = "in_30_days")]
    In30Days,
    #[serde(rename = "in_24_hours")]
    In24Hours,
}

impl DeletionRequest {
    pub(crate) fn timing(&self) -> deletion::DeletionTiming {
        match self.timing {
            DeletionTiming::In30Days => deletion::DeletionTiming::In30Days,
            DeletionTiming::In24Hours => deletion::DeletionTiming::In24Hours,
        }
    }
}

/// The deletion pending: when it is due, and whether the person still has to unlink Apple in
/// their Apple ID's settings.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccountDeletion {
    /// The earliest time the account is deleted; it moves later only by the time the warning takes
    /// to leave.
    #[schema(value_type = String, format = DateTime)]
    due_at: Timestamp,
    /// Whether the person signs in with Apple: the app then leads them to Apple's page on removing
    /// an app.
    apple_linked: bool,
}

impl From<application::AccountDeletion> for AccountDeletion {
    fn from(deletion: application::AccountDeletion) -> Self {
        Self {
            due_at: deletion.due_at.into(),
            apple_linked: deletion.apple_linked,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_code_reads_as_its_timing() {
        for (code, timing) in [
            ("in_30_days", deletion::DeletionTiming::In30Days),
            ("in_24_hours", deletion::DeletionTiming::In24Hours),
        ] {
            let body: DeletionRequest = serde_json::from_value(json!({ "timing": code })).unwrap();

            assert_eq!(body.timing(), timing);
            assert_eq!(timing.code(), code);
        }
    }
}
