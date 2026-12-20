//! The `data` of `POST /api/v1/me/sessions/end-others`.

use serde::Serialize;
use utoipa::ToSchema;

/// How many sessions the request closed.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionsEnded {
    /// The sessions closed, those past the 50 of the list included; 0 when no other was live.
    ended: u32,
}

impl From<u64> for SessionsEnded {
    fn from(ended: u64) -> Self {
        // 32 bits, since an integer that can pass 2^53 travels as a string (ADR-0005), and no
        // person has that many sessions.
        Self {
            ended: u32::try_from(ended).unwrap_or(u32::MAX),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_never_passes_what_a_json_number_holds_exactly() {
        let count =
            |ended: u64| serde_json::to_value(SessionsEnded::from(ended)).unwrap()["ended"].clone();

        assert_eq!(count(2), 2);
        assert_eq!(count(u64::MAX), u32::MAX);
    }
}
