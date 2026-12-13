//! The mailer's tests that need no Docker (BAR-15 plan, Task 14): the URL it is given, the message
//! it builds, and its attempts against servers on `127.0.0.1` that answer as a script says. Its
//! contract with a real server, TLS included, is `tests/int_smtp.rs`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use barras_testkit::closed_port;
use prometheus::Registry;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::attempts;
use crate::retry::Jitter;
use crate::smtp::{TlsMode, upgrades};
use crate::{
    NotAnAddress, ProviderError, ProviderMetrics, SmtpBuildError, SmtpMailer, SmtpSettings,
    SmtpUrl, SmtpUrlError,
};

/// The sender of every test's mailer.
const SENDER: &str = "codes@example.com";

/// The subject and the text of every test's email: Spanish, so not ASCII.
const SUBJECT: &str = "Tu código de Barras";
const TEXT: &str = "Tu código es 123456. Vence en 10 minutos.\nSi no lo pediste, ignóralo.";

/// Waits nothing between attempts, so that a test of the retries takes no time.
#[derive(Debug)]
struct NoWait;

impl Jitter for NoWait {
    fn draw(&self, _upper: Duration) -> Duration {
        Duration::ZERO
    }
}

/// The mailer of `url`, from [`SENDER`], with `settings`, its metrics in `registry`, waiting
/// nothing between attempts.
fn mailer(url: &SmtpUrl, settings: SmtpSettings, registry: &Registry) -> SmtpMailer {
    let metrics = ProviderMetrics::register(registry).unwrap();
    SmtpMailer::with_jitter(url, SENDER, settings, &metrics, Box::new(NoWait)).unwrap()
}

/// The URL of a server on `127.0.0.1` at `port`.
fn local(port: u16) -> SmtpUrl {
    SmtpUrl::parse(&format!("smtp://127.0.0.1:{port}")).unwrap()
}

/// The same, signed in as `a@b` with the password `p/ss+w`, each percent-encoded.
fn signed_in(port: u16) -> SmtpUrl {
    SmtpUrl::parse(&format!("smtp://a%40b:p%2Fss%2Bw@127.0.0.1:{port}")).unwrap()
}

/// What a scripted server answers to the commands a test turns on.
#[derive(Debug, Clone, Copy)]
struct Script {
    /// The reply to `MAIL FROM`.
    mail: &'static str,
    /// The reply to the end of the data.
    end_of_data: &'static str,
    /// The reply to `AUTH`, when the server offers it, as PLAIN alone.
    auth: Option<&'static str>,
    /// Whether it answers `QUIT`; when it does not, it holds the connection open.
    answers_quit: bool,
}

/// A server that takes every message, and offers no sign-in.
const TAKES: Script = Script {
    mail: "250 2.1.0 OK",
    end_of_data: "250 2.0.0 queued",
    auth: None,
    answers_quit: true,
};

/// What a client sent in one session: each command line, and the data of the message, without
/// the line that ends it.
#[derive(Debug, Default, Clone)]
struct Session {
    commands: Vec<String>,
    data: Option<Vec<u8>>,
}

/// An SMTP server on `127.0.0.1` that answers as its [`Script`] says, and keeps each session. It
/// offers no extension but the AUTH of its script: neither STARTTLS, nor 8BITMIME, nor SMTPUTF8, so
/// that a message must reach it in ASCII.
struct ScriptedServer {
    port: u16,
    sessions: Arc<Mutex<Vec<Session>>>,
    accepting: JoinHandle<()>,
}

impl ScriptedServer {
    async fn start(script: Script) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let sessions = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&sessions);
        let accepting = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, script, Arc::clone(&kept)));
            }
        });
        Self {
            port,
            sessions,
            accepting,
        }
    }

    fn sessions(&self) -> Vec<Session> {
        self.sessions.lock().unwrap().clone()
    }
}

impl Drop for ScriptedServer {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

/// One session of a [`ScriptedServer`].
async fn serve(stream: TcpStream, script: Script, sessions: Arc<Mutex<Vec<Session>>>) {
    let index = {
        let mut sessions = sessions.lock().unwrap();
        sessions.push(Session::default());
        sessions.len() - 1
    };
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    writer.write_all(b"220 scripted ESMTP\r\n").await.unwrap();
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let command = String::from_utf8_lossy(&line).trim_end().to_owned();
        sessions.lock().unwrap()[index]
            .commands
            .push(command.clone());
        let verb = command
            .split(' ')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let reply = match verb.as_str() {
            "EHLO" if script.auth.is_some() => "250-scripted\r\n250 AUTH PLAIN",
            "EHLO" => "250 scripted",
            "AUTH" => script.auth.unwrap_or("502 5.5.2 not implemented"),
            "MAIL" => script.mail,
            "RCPT" | "RSET" | "NOOP" => "250 2.0.0 OK",
            "DATA" => {
                writer.write_all(b"354 go ahead\r\n").await.unwrap();
                let data = read_data(&mut reader).await;
                sessions.lock().unwrap()[index].data = Some(data);
                script.end_of_data
            }
            "QUIT" if script.answers_quit => {
                let _ = writer.write_all(b"221 2.0.0 bye\r\n").await;
                return;
            }
            "QUIT" => std::future::pending().await,
            _ => "502 5.5.2 not implemented",
        };
        writer
            .write_all(format!("{reply}\r\n").as_bytes())
            .await
            .unwrap();
    }
}

/// The data of a message, up to the line `.` that ends it, which it leaves out.
async fn read_data(reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> Vec<u8> {
    let mut data = Vec::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).await.unwrap() == 0 || line == b".\r\n" {
            return data;
        }
        data.extend_from_slice(&line);
    }
}

/// The header `name` of the message `data`, as it was written.
fn header<'a>(data: &'a str, name: &str) -> Option<&'a str> {
    data.lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
}

#[tokio::test]
async fn a_server_that_takes_the_message_gets_it_once_in_ascii() {
    let server = ScriptedServer::start(TAKES).await;
    let registry = Registry::new();
    let mailer = mailer(&local(server.port), SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    mailer.send(&email).await.unwrap();

    let sessions = server.sessions();
    assert_eq!(sessions.len(), 1);
    let session = &sessions[0];
    assert_eq!(session.commands[0], "EHLO example.com");
    assert!(
        session
            .commands
            .contains(&"MAIL FROM:<codes@example.com>".to_owned())
    );
    assert!(
        session
            .commands
            .contains(&"RCPT TO:<persona@example.org>".to_owned())
    );
    let data = session.data.clone().unwrap();
    assert!(data.is_ascii());
    let data = String::from_utf8(data).unwrap();
    assert_eq!(header(&data, "From"), Some("Barras <codes@example.com>"));
    assert_eq!(header(&data, "To"), Some("persona@example.org"));
    assert_eq!(
        header(&data, "Content-Type"),
        Some("text/plain; charset=utf-8")
    );
    let message_id = header(&data, "Message-ID").unwrap();
    let id = message_id
        .strip_prefix('<')
        .and_then(|id| id.strip_suffix("@example.com>"))
        .unwrap();
    assert_eq!(uuid::Uuid::parse_str(id).unwrap().get_version_num(), 7);
    assert_eq!(attempts(&registry, "smtp"), ["succeeded 1"]);
}

#[tokio::test]
async fn each_email_has_its_own_message_id() {
    let mailer = mailer(&local(25), SmtpSettings::default(), &Registry::new());

    let first = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();
    let second = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let id = |bytes: &[u8]| {
        header(std::str::from_utf8(bytes).unwrap(), "Message-ID")
            .unwrap()
            .to_owned()
    };
    assert_ne!(id(&first.bytes), id(&second.bytes));
}

#[tokio::test]
async fn a_reply_4xx_after_the_data_is_retried_with_the_same_bytes() {
    let server = ScriptedServer::start(Script {
        end_of_data: "451 4.3.0 try again later",
        ..TAKES
    })
    .await;
    let registry = Registry::new();
    let mailer = mailer(&local(server.port), SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    let sent: Vec<Vec<u8>> = server
        .sessions()
        .into_iter()
        .map(|session| session.data.unwrap())
        .collect();
    assert_eq!(sent.len(), 3);
    assert!(sent.iter().all(|data| *data == sent[0]));
    assert_eq!(attempts(&registry, "smtp"), ["unavailable 3"]);
}

#[tokio::test]
async fn a_reply_4xx_to_the_sender_is_retried() {
    let server = ScriptedServer::start(Script {
        mail: "451 4.3.0 try again later",
        ..TAKES
    })
    .await;
    let registry = Registry::new();
    let mailer = mailer(&local(server.port), SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    assert_eq!(server.sessions().len(), 3);
    assert_eq!(attempts(&registry, "smtp"), ["unavailable 3"]);
}

#[tokio::test]
async fn a_url_with_credentials_signs_in_with_them_decoded() {
    let server = ScriptedServer::start(Script {
        auth: Some("235 2.7.0 accepted"),
        ..TAKES
    })
    .await;
    let registry = Registry::new();
    let mailer = mailer(&signed_in(server.port), SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    mailer.send(&email).await.unwrap();

    let sessions = server.sessions();
    assert_eq!(sessions.len(), 1);
    // `\0a@b\0p/ss+w` in base64: no identity to act for, then the user and the password.
    let sign_in = "AUTH PLAIN AGFAYgBwL3NzK3c=".to_owned();
    assert!(
        sessions[0].commands.contains(&sign_in),
        "{:?}",
        sessions[0].commands
    );
    assert!(sessions[0].data.is_some());
}

#[tokio::test]
async fn credentials_the_server_refuses_are_rejected_without_a_retry() {
    let server = ScriptedServer::start(Script {
        auth: Some("535 5.7.8 bad credentials"),
        ..TAKES
    })
    .await;
    let registry = Registry::new();
    let mailer = mailer(&signed_in(server.port), SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    assert!(matches!(error, ProviderError::Rejected { status: 535 }));
    assert_eq!(server.sessions().len(), 1);
    assert_eq!(attempts(&registry, "smtp"), ["rejected 1"]);
}

#[tokio::test]
async fn credentials_for_a_server_that_offers_no_sign_in_send_nothing() {
    // lettre refuses to go on without a way to sign in, with no reply to tell why: a session that
    // ended early, which the next attempt may not meet.
    let server = ScriptedServer::start(TAKES).await;
    let registry = Registry::new();
    let mailer = mailer(&signed_in(server.port), SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    let sessions = server.sessions();
    assert_eq!(sessions.len(), 3);
    assert!(sessions.iter().all(|session| session.data.is_none()));
    assert_eq!(attempts(&registry, "smtp"), ["unavailable 3"]);
}

#[tokio::test]
async fn a_reply_5xx_is_rejected_without_a_retry() {
    let server = ScriptedServer::start(Script {
        mail: "550 5.7.1 not allowed",
        ..TAKES
    })
    .await;
    let registry = Registry::new();
    let mailer = mailer(&local(server.port), SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    assert!(matches!(error, ProviderError::Rejected { status: 550 }));
    assert_eq!(server.sessions().len(), 1);
    assert_eq!(attempts(&registry, "smtp"), ["rejected 1"]);
}

#[tokio::test]
async fn a_server_that_never_answers_times_out_after_three_attempts() {
    // It accepts each connection and keeps it open, but never greets.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let silent = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });
    let registry = Registry::new();
    let settings = SmtpSettings {
        send_deadline: Duration::from_millis(100),
        ..SmtpSettings::default()
    };
    let mailer = mailer(&local(port), settings, &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_TIMEOUT");
    assert_eq!(attempts(&registry, "smtp"), ["timeout 3"]);
    silent.abort();
}

#[tokio::test]
async fn a_message_the_server_took_is_sent_once_though_it_never_answers_the_quit() {
    let server = ScriptedServer::start(Script {
        answers_quit: false,
        ..TAKES
    })
    .await;
    let registry = Registry::new();
    let settings = SmtpSettings {
        send_deadline: Duration::from_millis(300),
        ..SmtpSettings::default()
    };
    let mailer = mailer(&local(server.port), settings, &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    mailer.send(&email).await.unwrap();

    let sessions = server.sessions();
    assert_eq!(sessions.len(), 1);
    assert!(sessions[0].data.is_some());
    assert_eq!(attempts(&registry, "smtp"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_closed_port_is_unavailable_after_three_attempts() {
    let registry = Registry::new();
    let mailer = mailer(&local(closed_port()), SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    assert_eq!(attempts(&registry, "smtp"), ["unavailable 3"]);
}

#[tokio::test]
async fn a_required_upgrade_that_the_server_does_not_offer_sends_nothing() {
    // It offers a sign-in, which must not be taken in plaintext either.
    let server = ScriptedServer::start(Script {
        auth: Some("235 2.7.0 accepted"),
        ..TAKES
    })
    .await;
    let registry = Registry::new();
    let url = SmtpUrl {
        mode: TlsMode::Required,
        ..signed_in(server.port)
    };
    let mailer = mailer(&url, SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    let sessions = server.sessions();
    assert_eq!(sessions.len(), 3);
    for session in sessions {
        assert!(session.data.is_none());
        assert!(
            session
                .commands
                .iter()
                .all(|command| command.starts_with("EHLO") || command == "QUIT"),
            "{:?}",
            session.commands
        );
    }
}

#[tokio::test]
async fn an_smtps_mailer_speaks_tls_from_the_first_byte() {
    // The server greets in plaintext, which a TLS handshake cannot read.
    let server = ScriptedServer::start(TAKES).await;
    let registry = Registry::new();
    let url = SmtpUrl {
        mode: TlsMode::Wrapper,
        ..local(server.port)
    };
    let mailer = mailer(&url, SmtpSettings::default(), &registry);
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let error = mailer.send(&email).await.unwrap_err();

    assert_eq!(error.code(), "PROVIDER_UNAVAILABLE");
    let sessions = server.sessions();
    assert_eq!(sessions.len(), 3);
    for session in sessions {
        assert!(
            !session
                .commands
                .iter()
                .any(|command| command.starts_with("EHLO")),
            "{:?}",
            session.commands
        );
    }
}

#[test]
fn only_a_loopback_connection_upgrades_as_its_server_offers() {
    for offering in [true, false] {
        assert!(upgrades(TlsMode::Required, offering));
        assert_eq!(upgrades(TlsMode::Opportunistic, offering), offering);
        assert!(!upgrades(TlsMode::Wrapper, offering));
    }
}

#[test]
fn an_smtps_url_is_tls_from_the_first_byte_on_port_465() {
    let url = SmtpUrl::parse("smtps://mail.example.com").unwrap();

    assert_eq!(url.mode, TlsMode::Wrapper);
    assert_eq!(url.host, "mail.example.com");
    assert_eq!(url.port, 465);
}

#[test]
fn an_smtp_url_requires_starttls_on_port_587() {
    let url = SmtpUrl::parse("smtp://mail.example.com").unwrap();

    assert_eq!(url.mode, TlsMode::Required);
    assert_eq!(url.port, 587);
}

#[test]
fn an_smtp_url_keeps_its_port() {
    assert_eq!(
        SmtpUrl::parse("smtps://mail.example.com:2465")
            .unwrap()
            .port,
        2465
    );
}

#[test]
fn an_smtp_url_on_a_loopback_host_upgrades_when_it_can() {
    for text in [
        "smtp://127.0.0.1:1025",
        "smtp://127.1.2.3:1025",
        "smtp://[::1]:1025",
        "smtp://localhost:1025",
        "smtp://LocalHost:1025",
    ] {
        assert_eq!(
            SmtpUrl::parse(text).unwrap().mode,
            TlsMode::Opportunistic,
            "{text}"
        );
    }
}

#[test]
fn an_smtp_url_on_another_host_requires_starttls() {
    // Each looks like a loopback host and is not one by the check, so it fails safe.
    for text in [
        "smtp://128.0.0.1",
        "smtp://[::2]",
        "smtp://localhost.example.com",
        "smtp://localhost.",
        "smtp://127.0.0.1.example.com",
        "smtp://[::ffff:127.0.0.1]",
        "smtp://0x7f.1",
    ] {
        assert_eq!(
            SmtpUrl::parse(text).unwrap().mode,
            TlsMode::Required,
            "{text}"
        );
    }
}

#[test]
fn an_ipv6_host_loses_its_brackets() {
    assert_eq!(SmtpUrl::parse("smtp://[::1]:1025").unwrap().host, "::1");
}

#[test]
fn an_smtp_url_takes_its_credentials_decoded() {
    let url = SmtpUrl::parse("smtps://a%40b:p%2Fss%2Bw@mail.example.com").unwrap();

    assert_eq!(
        url.credentials,
        Some(("a@b".to_owned(), "p/ss+w".to_owned()))
    );
    assert_eq!(
        SmtpUrl::parse("smtps://mail.example.com")
            .unwrap()
            .credentials,
        None
    );
}

#[test]
fn every_other_smtp_url_is_refused_without_being_quoted() {
    for (text, refused) in [
        ("mail.example.com", SmtpUrlError::NotAUrl),
        ("https://mail.example.com", SmtpUrlError::NotSmtp),
        ("smtp:mail.example.com", SmtpUrlError::NoHost),
        ("smtp://", SmtpUrlError::NoHost),
        (
            "smtp://mail.example.com/client.example.com",
            SmtpUrlError::HasPath,
        ),
        (
            "smtp://mail.example.com?tls=required",
            SmtpUrlError::HasQuery,
        ),
        ("smtp://mail.example.com?", SmtpUrlError::HasQuery),
        (
            "smtp://mail.example.com#insecure",
            SmtpUrlError::HasFragment,
        ),
        ("smtp://mail.example.com#", SmtpUrlError::HasFragment),
        ("smtp://user@mail.example.com", SmtpUrlError::Credentials),
        ("smtp://:secret@mail.example.com", SmtpUrlError::Credentials),
        (
            "smtp://user:%FF@mail.example.com",
            SmtpUrlError::Credentials,
        ),
    ] {
        let error = SmtpUrl::parse(text).unwrap_err();
        assert_eq!(error, refused, "{text}");
        let sentence = error.to_string();
        assert!(!sentence.contains("example"), "{sentence}");
        assert!(!sentence.contains("secret"), "{sentence}");
    }
}

#[test]
fn an_smtp_url_shows_its_host_alone() {
    let url = SmtpUrl::parse("smtps://user:secret@mail.example.com").unwrap();

    let shown = format!("{url:?}");

    assert!(shown.contains("mail.example.com"), "{shown}");
    assert!(!shown.contains("user"), "{shown}");
    assert!(!shown.contains("secret"), "{shown}");
}

#[test]
fn a_mailer_shows_its_host_alone() {
    let url = SmtpUrl::parse("smtps://user:secret@mail.example.com").unwrap();

    let shown = format!(
        "{:?}",
        mailer(&url, SmtpSettings::default(), &Registry::new())
    );

    assert!(shown.contains("mail.example.com"), "{shown}");
    assert!(!shown.contains("secret"), "{shown}");
    assert!(!shown.contains("codes"), "{shown}");
}

#[test]
fn an_email_shows_none_of_its_content() {
    let mailer = mailer(&local(25), SmtpSettings::default(), &Registry::new());
    let email = mailer
        .compose("persona@example.org", SUBJECT, TEXT)
        .unwrap();

    let shown = format!("{email:?}");

    assert!(!shown.contains("persona"), "{shown}");
    assert!(!shown.contains("123456"), "{shown}");
}

#[test]
fn a_recipient_that_is_not_an_address_is_refused() {
    let mailer = mailer(&local(25), SmtpSettings::default(), &Registry::new());

    // The last two are addresses, but not in ASCII, which a server without SMTPUTF8 cannot take.
    for recipient in [
        "persona",
        "persona@",
        "persona (yo)@example.org",
        "josé@example.org",
        "persona@ejemplo.ñ",
    ] {
        assert_eq!(
            mailer.compose(recipient, SUBJECT, TEXT).unwrap_err(),
            NotAnAddress,
            "{recipient}"
        );
    }
}

#[test]
fn a_sender_that_is_not_an_address_is_refused() {
    let metrics = ProviderMetrics::register(&Registry::new()).unwrap();

    for sender in ["codes", "códigos@example.com"] {
        let error =
            SmtpMailer::new(&local(25), sender, SmtpSettings::default(), &metrics).unwrap_err();

        assert!(matches!(error, SmtpBuildError::Sender), "{sender}");
    }
}

#[test]
fn an_extra_root_that_is_not_a_certificate_is_refused() {
    let metrics = ProviderMetrics::register(&Registry::new()).unwrap();
    let settings = SmtpSettings {
        extra_root: Some("not a certificate".to_owned()),
        ..SmtpSettings::default()
    };

    let error = SmtpMailer::new(&local(25), SENDER, settings, &metrics).unwrap_err();

    assert!(matches!(error, SmtpBuildError::ExtraRoot));
}

#[test]
fn an_extra_root_that_reads_as_pem_but_holds_no_certificate_is_refused_with_its_cause() {
    let metrics = ProviderMetrics::register(&Registry::new()).unwrap();
    let settings = SmtpSettings {
        extra_root: Some(
            "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n".to_owned(),
        ),
        ..SmtpSettings::default()
    };

    let error = SmtpMailer::new(&local(25), SENDER, settings, &metrics).unwrap_err();

    assert!(matches!(error, SmtpBuildError::Tls(_)));
    assert!(std::error::Error::source(&error).is_some());
}

#[test]
fn the_settings_default_to_two_seconds_to_connect_and_ten_to_send() {
    let settings = SmtpSettings::default();

    assert_eq!(settings.connect_timeout, Duration::from_secs(2));
    assert_eq!(settings.send_deadline, Duration::from_secs(10));
    assert_eq!(settings.extra_root, None);
}
