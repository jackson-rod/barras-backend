//! Identity's `DeletionTrail` as a line of the log (BAR-97 spec §3.11), as `barras-api` writes it:
//! what was deleted, and the ids it had, and nothing of what it held: never an address, a token or
//! a digest. The log outlives the rows, so it is where the trail is read. `barras-ingest` has its
//! own, since no app may depend on another and the logger is the binary's (BAR-112 plan S11); its
//! job tells only `account_deleted`, but the port is one, and every fact is written alike.

use barras_identity::ports::{DeletionFact, DeletionTrail};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Writes each deletion as one line of the log.
pub(crate) struct LoggedDeletions;

impl DeletionTrail for LoggedDeletions {
    fn record(&self, fact: DeletionFact) {
        match fact {
            DeletionFact::PasskeyRemoved { user, passkey } => {
                tracing::info!(
                    fact = "passkey_removed",
                    user_id = %user,
                    passkey_id = %passkey,
                    "a deletion"
                );
            }
            DeletionFact::DeletionAsked { user, due_at } => {
                tracing::info!(
                    fact = "deletion_asked",
                    user_id = %user,
                    due_at = %rfc3339(due_at),
                    "a deletion"
                );
            }
            DeletionFact::DeletionCancelled { user } => {
                tracing::info!(fact = "deletion_cancelled", user_id = %user, "a deletion");
            }
            DeletionFact::AccountDeleted { user } => {
                tracing::info!(fact = "account_deleted", user_id = %user, "a deletion");
            }
        }
    }
}

/// RFC 3339 has no year before 0 or after 9999, which no due time reaches; such a time is still
/// written, as `time` writes it, rather than lost from the trail.
fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_else(|_| at.to_string())
}

#[cfg(test)]
mod tests {
    use barras_identity::domain::passkey::PasskeyId;
    use barras_kernel::UserId;
    use serde_json::{Value, json};
    use time::{Duration, OffsetDateTime, PrimitiveDateTime};

    use super::*;
    use crate::tests::support::logged;

    /// The fields of the one line `fact` writes, at `INFO`.
    async fn one_line(fact: DeletionFact) -> Value {
        let ((), text, lines) = logged(async {
            LoggedDeletions.record(fact);
        })
        .await;

        assert_eq!(lines.len(), 1, "{text}");
        assert_eq!(lines[0]["level"], "INFO", "{text}");
        lines[0]["fields"].clone()
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_passkey_removed_is_one_line_of_its_ids_alone() {
        let user = UserId::generate();
        let passkey = PasskeyId::generate();

        let fields = one_line(DeletionFact::PasskeyRemoved { user, passkey }).await;

        assert_eq!(
            fields,
            json!({
                "message": "a deletion",
                "fact": "passkey_removed",
                "user_id": user.to_string(),
                "passkey_id": passkey.to_string(),
            })
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_deletion_asked_is_one_line_of_the_person_and_its_due_time() {
        let user = UserId::generate();
        let due_at = OffsetDateTime::UNIX_EPOCH + Duration::days(30);

        let fields = one_line(DeletionFact::DeletionAsked { user, due_at }).await;

        assert_eq!(
            fields,
            json!({
                "message": "a deletion",
                "fact": "deletion_asked",
                "user_id": user.to_string(),
                "due_at": "1970-01-31T00:00:00Z",
            })
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_due_time_rfc_3339_cannot_write_is_written_as_time_writes_it() {
        let user = UserId::generate();
        // RFC 3339 has no year before 0.
        let due_at = PrimitiveDateTime::MIN.assume_utc();

        let fields = one_line(DeletionFact::DeletionAsked { user, due_at }).await;

        assert_eq!(fields["due_at"], due_at.to_string());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_deletion_cancelled_is_one_line_of_the_person_alone() {
        let user = UserId::generate();

        let fields = one_line(DeletionFact::DeletionCancelled { user }).await;

        assert_eq!(
            fields,
            json!({
                "message": "a deletion",
                "fact": "deletion_cancelled",
                "user_id": user.to_string(),
            })
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_account_deleted_is_one_line_of_the_person_alone() {
        let user = UserId::generate();

        let fields = one_line(DeletionFact::AccountDeleted { user }).await;

        assert_eq!(
            fields,
            json!({
                "message": "a deletion",
                "fact": "account_deleted",
                "user_id": user.to_string(),
            })
        );
    }
}
