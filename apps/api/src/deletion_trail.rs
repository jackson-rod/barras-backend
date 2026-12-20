//! Identity's `DeletionTrail` as a line of the log (BAR-97 spec §3.11): what was deleted and the ids
//! it had, and nothing of what it held. The log outlives the rows, so it is where the trail is
//! read.

use barras_identity::ports::{DeletionFact, DeletionTrail};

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
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_identity::domain::passkey::PasskeyId;
    use barras_kernel::UserId;
    use serde_json::json;

    use super::*;
    use crate::tests::support::logged;

    #[tokio::test(flavor = "current_thread")]
    async fn a_passkey_removed_is_one_line_of_its_ids_alone() {
        let user = UserId::generate();
        let passkey = PasskeyId::generate();

        let ((), text, lines) = logged(async {
            LoggedDeletions.record(DeletionFact::PasskeyRemoved { user, passkey });
        })
        .await;

        assert_eq!(lines.len(), 1, "{text}");
        assert_eq!(lines[0]["level"], "INFO", "{text}");
        assert_eq!(
            lines[0]["fields"],
            json!({
                "message": "a deletion",
                "fact": "passkey_removed",
                "user_id": user.to_string(),
                "passkey_id": passkey.to_string(),
            })
        );
    }
}
