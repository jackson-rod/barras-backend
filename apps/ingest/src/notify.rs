//! `barras-ingest notify <user id> <kind>`: sends a person a fixed test notification through
//! settings' `SendNotification`, the use case every later notification goes through, and prints
//! what came of it (BAR-31 plan S8, S9). It is refused in production. Like the commands of
//! `barras-api`, it starts no logs, and says on standard error what failed. No line it prints
//! names a token, an address or the person.

use std::io::{self, Write};
use std::num::NonZeroU32;
use std::process::ExitCode;
use std::sync::Arc;

use barras_adapter_http::Metrics;
use barras_adapter_postgres::{DeviceTokenRepository, Pools, PushTicketRepository};
use barras_adapter_providers::{
    ClientSettings, ExpoPushSender, ProviderMetrics, SourceUrl, UserAgent,
};
use barras_bootstrap::{
    AppEnv, ConfigError, Environment, Secret, build_runtime, report_failure, with_sources,
};
use barras_identity::domain::session::SessionLifetimes;
use barras_kernel::{AppError, SystemClock, UserId, fixed_code};
use barras_settings::application::{SendNotification, SendNotificationInput};
use barras_settings::domain::delivery::SendOutcome;
use barras_settings::domain::errors::SettingsError;
use barras_settings::domain::notification::{Notification, NotificationTexts};
use barras_settings::domain::notification_kind::NotificationKind;

use crate::SERVICE;
use crate::config::{
    APP_ENV, DatabaseUrlValue, INGEST_DATABASE_URL, INGEST_EXPO_ACCESS_TOKEN, INGEST_EXPO_PUSH_URL,
    SourceUrlValue,
};

/// What the command answers in production, where a test notification would reach real people.
const REFUSED_IN_PRODUCTION: &str = "notify is refused in production";

/// What the command is asked to send: to whom, and as which kind.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NotifyRequest {
    user: UserId,
    kind: NotificationKind,
}

impl NotifyRequest {
    /// The request the two arguments make, or `None` when either is not one: the user id a
    /// canonical UUID, the kind one of the four codes.
    pub(crate) fn parse(user: &str, kind: &str) -> Option<Self> {
        Some(Self {
            user: UserId::parse(user).ok()?,
            kind: fixed_code::choose(kind).ok()?,
        })
    }
}

/// The settings of `notify`, apart from the binary's: the command needs the push service's, which
/// the serving binary may go without (BAR-31 plan R3; BAR-57 plan R12). Its `Debug` shows neither the database URL nor the token.
#[derive(Debug)]
pub struct NotifyConfig {
    /// Production refuses the command.
    pub env: AppEnv,
    /// The database the person's sessions, tokens and settings are read from.
    pub database_url: Secret<DatabaseUrlValue>,
    /// Expo's push service, which the notification is sent through.
    pub push_url: SourceUrlValue,
    /// The access token of Expo's robot user, which the service's enhanced security asks for.
    pub access_token: Secret<String>,
}

impl NotifyConfig {
    /// Every variable the configuration reads, in the order it reads them.
    pub const VARIABLES: &[&str] = &[
        APP_ENV,
        INGEST_DATABASE_URL,
        INGEST_EXPO_PUSH_URL,
        INGEST_EXPO_ACCESS_TOKEN,
    ];

    /// The configuration `env` holds, or every variable that is missing or not valid, at once.
    pub fn from_env(mut env: Environment) -> Result<Self, ConfigError> {
        let app_env = env.required(APP_ENV);
        let database_url = env.required(INGEST_DATABASE_URL);
        let push_url = env.required(INGEST_EXPO_PUSH_URL);
        let access_token = env.required(INGEST_EXPO_ACCESS_TOKEN);
        let config = (|| {
            Some(Self {
                env: app_env?,
                database_url: database_url?,
                push_url: push_url?,
                access_token: access_token?,
            })
        })();
        env.finish(config)
    }
}

/// Sends the notification `request` asks for, and returns the exit status.
pub(crate) fn notify(request: NotifyRequest) -> ExitCode {
    let config = match NotifyConfig::from_env(Environment::from_process()) {
        Ok(config) => config,
        Err(error) => return report_failure(&error),
    };
    if let Err(refused) = allowed_in(config.env) {
        return report_failure(&refused);
    }
    let runtime = match build_runtime() {
        Ok(runtime) => runtime,
        Err(error) => return report_failure(&with_sources(&error)),
    };
    match runtime.block_on(send(config, request)) {
        Ok(outcome) => write_line(io::stdout().lock(), &outcome_line(&outcome)),
        Err(failure) => report_failure(&failure),
    }
}

/// Whether the command may run in `env`: anywhere but production.
fn allowed_in(env: AppEnv) -> Result<(), &'static str> {
    match env {
        AppEnv::Production => Err(REFUSED_IN_PRODUCTION),
        AppEnv::Local | AppEnv::Staging => Ok(()),
    }
}

/// Sends the notification through the use case, on a pool of one connection, the person's live
/// sessions judged by identity's lifetimes at the system's time; or the line that says why not.
async fn send(config: NotifyConfig, request: NotifyRequest) -> Result<SendOutcome, String> {
    let sender = push_sender(config.push_url.get(), config.access_token.into_exposed())?;
    let url = config.database_url.expose().get();
    // One connection at most: the targets are one query, and the writes follow it.
    let pools = Pools::new(SERVICE.name, url, url, NonZeroU32::MIN);
    let send = SendNotification {
        tokens: Arc::new(DeviceTokenRepository::new(
            &pools,
            SessionLifetimes::STANDARD,
        )),
        sender: Arc::new(sender),
        tickets: Arc::new(PushTicketRepository::new(&pools)),
        clock: Arc::new(SystemClock),
    };
    let outcome = send
        .execute(SendNotificationInput {
            user: request.user,
            kind: request.kind,
            texts: texts(),
        })
        .await;
    pools.close().await;
    outcome.map_err(|error| failure_line(&error))
}

/// The client of Expo's push service, with the binary's user agent and a registry of its own,
/// which nothing serves; or the sentence that says why it could not be built, which names no
/// value: not the URL, not the token.
fn push_sender(url: &SourceUrl, access_token: String) -> Result<ExpoPushSender, String> {
    let metrics = Metrics::new(SERVICE).map_err(|error| error.to_string())?;
    let provider_metrics =
        ProviderMetrics::register(metrics.registry()).map_err(|error| error.to_string())?;
    let user_agent =
        UserAgent::new(SERVICE.name, SERVICE.version).map_err(|error| error.to_string())?;
    ExpoPushSender::new(
        url,
        access_token,
        &user_agent,
        ClientSettings::default(),
        &provider_metrics,
    )
    .map_err(|error| error.to_string())
}

/// The test notification of S8, in both languages.
fn texts() -> NotificationTexts {
    NotificationTexts {
        es: Notification {
            title: "Barras".to_owned(),
            body: "Esta es una notificación de prueba. Si la ves, las notificaciones de Barras \
                   llegan a este teléfono."
                .to_owned(),
        },
        en: Notification {
            title: "Barras".to_owned(),
            body: "This is a test notification. If you see it, Barras notifications reach this \
                   phone."
                .to_owned(),
        },
    }
}

/// The one line that says what the send came to: counts and codes alone.
fn outcome_line(outcome: &SendOutcome) -> String {
    match outcome {
        SendOutcome::KindOff => "nothing sent: the kind is turned off".to_owned(),
        SendOutcome::NoToken => "nothing sent: no live session has a push token".to_owned(),
        SendOutcome::Sent {
            taken,
            refused,
            unregistered,
            unregistered_left,
            tickets_left,
        } => {
            let codes = if refused.is_empty() {
                String::new()
            } else {
                let codes: Vec<&str> = refused.iter().map(|refusal| refusal.code()).collect();
                format!(" ({})", codes.join(", "))
            };
            let left = counted(*unregistered_left, "unregistered not deleted");
            let without_receipt = counted(*tickets_left, "taken whose receipt will not be read");
            format!(
                "sent: {taken} taken, {} refused{codes}, {unregistered} unregistered{left}\
                 {without_receipt}",
                refused.len()
            )
        }
    }
}

/// One more count of the line, left out when it is none.
fn counted(count: usize, what: &str) -> String {
    if count == 0 {
        String::new()
    } else {
        format!(", {count} {what}")
    }
}

/// The line of a send that failed: the failure's stable code alone, since its sources may quote
/// a token or the service's answer.
fn failure_line(error: &SettingsError) -> String {
    format!("the notification was not sent: {}", error.code())
}

/// Writes `line` to `out`. `println!` would panic on a standard output that was closed; this
/// reports it like any other failure, though the notification was sent.
fn write_line(mut out: impl Write, line: &str) -> ExitCode {
    match writeln!(out, "{line}").and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => report_failure(&format!("what was done could not be written: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use barras_bootstrap::ProblemKind;
    use barras_settings::domain::delivery::PushRefusal;

    use super::*;

    /// A person, by the canonical form of their id.
    const PERSON: &str = "01900000-0000-7000-8000-000000000001";

    /// What the tests keep secret; no output may show them.
    const PASSWORD: &str = "hunter2-secret";
    const TOKEN: &str = "unit-notify-robot-token";

    /// A whole configuration, every value valid, with `changed` over it.
    fn environment(changed: &[(&'static str, &str)]) -> Environment {
        let database = format!("postgres://barras:{PASSWORD}@db.example:5432/barras");
        let valid = [
            ("APP_ENV", "staging"),
            ("INGEST_DATABASE_URL", database.as_str()),
            (
                "INGEST_EXPO_PUSH_URL",
                "https://exp.host/--/api/v2/push/send",
            ),
            ("INGEST_EXPO_ACCESS_TOKEN", TOKEN),
        ];
        let pairs: Vec<(&str, String)> = valid
            .iter()
            .chain(changed)
            .map(|&(name, value)| (name, value.to_owned()))
            .collect();
        Environment::from_pairs(pairs)
    }

    fn sent(taken: usize, refused: Vec<PushRefusal>, unregistered: usize, left: usize) -> String {
        outcome_line(&SendOutcome::Sent {
            taken,
            refused,
            unregistered,
            unregistered_left: left,
            tickets_left: 0,
        })
    }

    /// A standard output nobody reads any more.
    struct Closed;

    impl Write for Closed {
        fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }

    #[test]
    fn a_canonical_user_id_and_each_of_the_four_kinds_make_a_request() {
        for (code, kind) in [
            ("price_alerts", NotificationKind::PriceAlerts),
            ("trends", NotificationKind::Trends),
            ("news", NotificationKind::News),
            ("goals", NotificationKind::Goals),
        ] {
            assert_eq!(
                NotifyRequest::parse(PERSON, code),
                Some(NotifyRequest {
                    user: UserId::parse(PERSON).unwrap(),
                    kind,
                }),
                "{code}"
            );
        }
    }

    #[test]
    fn a_user_id_that_is_not_a_canonical_uuid_makes_no_request() {
        for user in [
            "01900000-0000-7000-8000-00000000000A",
            "{01900000-0000-7000-8000-000000000001}",
            "01900000000070008000000000000001",
            " 01900000-0000-7000-8000-000000000001",
            "a person",
            "",
        ] {
            assert_eq!(NotifyRequest::parse(user, "trends"), None, "{user}");
        }
    }

    #[test]
    fn a_kind_that_is_not_one_of_the_four_codes_makes_no_request() {
        for kind in ["Trends", "price-alerts", "marketing", " news", ""] {
            assert_eq!(NotifyRequest::parse(PERSON, kind), None, "{kind}");
        }
    }

    #[test]
    fn the_four_variables_are_read_into_their_types() {
        let config = NotifyConfig::from_env(environment(&[])).unwrap();

        assert_eq!(config.env, AppEnv::Staging);
        assert_eq!(
            config.push_url.get().url().as_str(),
            "https://exp.host/--/api/v2/push/send"
        );
        assert_eq!(config.access_token.into_exposed(), TOKEN);
    }

    #[test]
    fn an_empty_environment_names_the_four_variables_in_the_order_read() {
        let env = Environment::from_pairs(std::iter::empty::<(&str, &str)>());

        let error = NotifyConfig::from_env(env).unwrap_err();

        let named: Vec<_> = error
            .problems()
            .iter()
            .map(|problem| (problem.name(), problem.kind()))
            .collect();
        assert_eq!(
            named,
            [
                ("APP_ENV", ProblemKind::Missing),
                ("INGEST_DATABASE_URL", ProblemKind::Missing),
                ("INGEST_EXPO_PUSH_URL", ProblemKind::Missing),
                ("INGEST_EXPO_ACCESS_TOKEN", ProblemKind::Missing),
            ]
        );
        assert_eq!(
            NotifyConfig::VARIABLES,
            [
                "APP_ENV",
                "INGEST_DATABASE_URL",
                "INGEST_EXPO_PUSH_URL",
                "INGEST_EXPO_ACCESS_TOKEN",
            ]
        );
    }

    #[test]
    fn the_configuration_shows_neither_the_database_url_nor_the_token() {
        let config = NotifyConfig::from_env(environment(&[])).unwrap();

        let shown = format!("{config:?}");

        assert!(shown.contains("database_url: [redacted]"), "{shown}");
        assert!(shown.contains("access_token: [redacted]"), "{shown}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(!shown.contains(TOKEN), "{shown}");
    }

    #[test]
    fn the_variables_of_serving_are_neither_needed_nor_read() {
        let env = environment(&[("LOG_LEVEL", "loud"), ("INGEST_TRM_URL", "ftp://x")]);

        assert!(NotifyConfig::from_env(env).is_ok());
    }

    #[test]
    fn production_alone_refuses_the_command() {
        assert_eq!(allowed_in(AppEnv::Production), Err(REFUSED_IN_PRODUCTION));
        assert_eq!(allowed_in(AppEnv::Staging), Ok(()));
        assert_eq!(allowed_in(AppEnv::Local), Ok(()));
    }

    #[test]
    fn a_send_prints_its_counts() {
        assert_eq!(
            sent(1, Vec::new(), 0, 0),
            "sent: 1 taken, 0 refused, 0 unregistered"
        );
    }

    #[test]
    fn a_send_with_refusals_names_each_refusals_code_in_order() {
        let refused = vec![
            PushRefusal::MessageTooBig,
            PushRefusal::Other,
            PushRefusal::MessageTooBig,
        ];

        assert_eq!(
            sent(2, refused, 1, 0),
            "sent: 2 taken, 3 refused (message_too_big, other, message_too_big), 1 unregistered"
        );
    }

    #[test]
    fn the_unregistered_tokens_that_could_not_be_deleted_are_counted_last() {
        assert_eq!(
            sent(0, vec![PushRefusal::InvalidCredentials], 3, 2),
            "sent: 0 taken, 1 refused (invalid_credentials), 3 unregistered, \
             2 unregistered not deleted"
        );
    }

    #[test]
    fn what_was_taken_without_a_receipt_to_read_is_counted_too() {
        let outcome = SendOutcome::Sent {
            taken: 2,
            refused: Vec::new(),
            unregistered: 0,
            unregistered_left: 0,
            tickets_left: 1,
        };
        assert_eq!(
            outcome_line(&outcome),
            "sent: 2 taken, 0 refused, 0 unregistered, 1 taken whose receipt will not be read"
        );
    }

    #[test]
    fn nothing_sent_says_why() {
        assert_eq!(
            outcome_line(&SendOutcome::KindOff),
            "nothing sent: the kind is turned off"
        );
        assert_eq!(
            outcome_line(&SendOutcome::NoToken),
            "nothing sent: no live session has a push token"
        );
    }

    #[test]
    fn a_failure_names_its_code_and_nothing_of_its_source() {
        let error = SettingsError::PushUnavailable("no answer for ExponentPushToken[x]".into());

        assert_eq!(
            failure_line(&error),
            "the notification was not sent: PUSH_UNAVAILABLE"
        );
    }

    #[test]
    fn the_line_is_written_whole_with_its_end() {
        let mut written = Vec::new();

        let status = write_line(&mut written, "nothing sent: the kind is turned off");

        assert_eq!(status, ExitCode::SUCCESS);
        assert_eq!(written, b"nothing sent: the kind is turned off\n");
    }

    #[test]
    fn an_output_that_cannot_be_written_fails_the_command() {
        assert_eq!(write_line(Closed, "sent"), ExitCode::FAILURE);
    }

    #[test]
    fn a_token_that_is_not_a_bearer_token_is_refused_naming_no_value() {
        let url = SourceUrl::parse("https://exp.host/--/api/v2/push/send").unwrap();

        let refused = push_sender(&url, "not a token".to_owned()).err();

        assert_eq!(
            refused.as_deref(),
            Some("the access token of the provider `expo_push` is not a bearer token")
        );
    }

    #[test]
    fn a_bearer_token_builds_the_client() {
        let url = SourceUrl::parse("https://exp.host/--/api/v2/push/send").unwrap();

        assert!(push_sender(&url, TOKEN.to_owned()).is_ok());
    }
}
