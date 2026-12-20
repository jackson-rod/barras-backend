//! Identity's `SecurityEvents` as a line of the log and a count (ADR-0046; BAR-97 spec §3.7): the
//! line says which session or passkey an event was about, and the count, which the alarms read,
//! says only that it happened.

use barras_identity::ports::{SecurityEvent, SecurityEvents};
use prometheus::{IntCounter, IntCounterVec, Opts, Registry};

/// Writes each security event as one line of the log and counts it by its code.
pub struct LoggedSecurityEvents {
    refresh_token_reused: IntCounter,
    passkey_counter_refused: IntCounter,
}

impl LoggedSecurityEvents {
    /// Registers the count in `registry`, which refuses a name it holds already. The series of
    /// every event is made now, so that an alarm sees the first event as a rise from zero.
    ///
    /// # Errors
    ///
    /// The registry holds the count already.
    pub fn register(registry: &Registry) -> Result<Self, prometheus::Error> {
        let counts = IntCounterVec::new(
            Opts::new("security_events_total", "The security events, by event."),
            &["event"],
        )?;
        let [refresh_token_reused, passkey_counter_refused] =
            SecurityEvent::ALL.map(|event| counts.get_metric_with_label_values(&[event]));
        registry.register(Box::new(counts))?;
        Ok(Self {
            refresh_token_reused: refresh_token_reused?,
            passkey_counter_refused: passkey_counter_refused?,
        })
    }
}

impl SecurityEvents for LoggedSecurityEvents {
    fn report(&self, event: SecurityEvent) {
        let (count, id) = match event {
            SecurityEvent::RefreshTokenReused { session } => {
                (&self.refresh_token_reused, session.as_uuid())
            }
            SecurityEvent::PasskeyCounterRefused { passkey } => {
                (&self.passkey_counter_refused, passkey.as_uuid())
            }
        };
        count.inc();
        // The id stays in the log: a label takes bounded values.
        tracing::warn!(event = event.code(), %id, "a security event");
    }
}

#[cfg(test)]
mod tests {
    use barras_identity::domain::passkey::PasskeyId;
    use barras_kernel::SessionId;
    use prometheus::{Encoder as _, TextEncoder};
    use serde_json::{Value, json};

    use super::*;
    use crate::tests::support::logged;

    /// The samples `registry` serves, without the lines that describe them.
    fn samples(registry: &Registry) -> Vec<String> {
        let mut text = Vec::new();
        TextEncoder::new()
            .encode(&registry.gather(), &mut text)
            .unwrap();
        String::from_utf8(text)
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    }

    /// The counts of the passkeys refused and of the tokens reused, as the registry serves them.
    fn counts(passkeys: u32, tokens: u32) -> [String; 2] {
        [
            format!("security_events_total{{event=\"passkey_counter_refused\"}} {passkeys}"),
            format!("security_events_total{{event=\"refresh_token_reused\"}} {tokens}"),
        ]
    }

    /// Reports `event` alone: the fields of its one line, which is a warning, and the samples
    /// after it.
    async fn reported(event: SecurityEvent) -> (Value, Vec<String>) {
        let registry = Registry::new();
        let events = LoggedSecurityEvents::register(&registry).unwrap();

        let ((), text, lines) = logged(async { events.report(event) }).await;

        assert_eq!(lines.len(), 1, "{text}");
        assert_eq!(lines[0]["level"], "WARN", "{text}");
        (lines[0]["fields"].clone(), samples(&registry))
    }

    // So that an alarm sees the first event of each as a rise.
    #[test]
    fn every_event_is_counted_from_zero() {
        let registry = Registry::new();

        let _events = LoggedSecurityEvents::register(&registry).unwrap();

        assert_eq!(samples(&registry), counts(0, 0));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_refresh_token_used_twice_is_one_line_of_its_session_and_one_count() {
        let session = SessionId::generate();

        let (fields, samples) = reported(SecurityEvent::RefreshTokenReused { session }).await;

        assert_eq!(
            fields,
            json!({
                "message": "a security event",
                "event": "refresh_token_reused",
                "id": session.to_string(),
            })
        );
        assert_eq!(samples, counts(0, 1));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_passkey_whose_counter_went_back_is_one_line_of_its_id_and_one_count() {
        let passkey = PasskeyId::generate();

        let (fields, samples) = reported(SecurityEvent::PasskeyCounterRefused { passkey }).await;

        assert_eq!(
            fields,
            json!({
                "message": "a security event",
                "event": "passkey_counter_refused",
                "id": passkey.to_string(),
            })
        );
        assert_eq!(samples, counts(1, 0));
    }

    #[test]
    fn a_registry_counts_the_events_once() {
        let registry = Registry::new();
        let _first = LoggedSecurityEvents::register(&registry).unwrap();

        assert!(LoggedSecurityEvents::register(&registry).is_err());
    }
}
