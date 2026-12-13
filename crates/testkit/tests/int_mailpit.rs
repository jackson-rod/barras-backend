//! The Mailpit container of a test, checked through the Docker command line and its two ports:
//! where it listens, that it keeps a message sent to it and shows it through its API, that it can
//! require STARTTLS, and that it goes away with the test.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::Command;
use std::time::Duration;

use barras_testkit::{MailpitContainer, TestAuthority};

/// What `docker` printed, trimmed; the test fails when the command does.
fn docker(args: &[&str]) -> String {
    let output = Command::new("docker").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "docker {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A plaintext SMTP session, spoken line by line, so that the test sees each reply as sent.
struct Smtp {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Smtp {
    /// Connects to `url`, `smtp://127.0.0.1:<port>`, and answers the session with the server's
    /// greeting.
    fn connect(url: &str) -> (Self, String) {
        let address = url.strip_prefix("smtp://").unwrap();
        let stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut session = Self {
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
        };
        let greeting = session.reply();
        (session, greeting)
    }

    /// Sends `line` and answers the server's reply.
    fn send(&mut self, line: &str) -> String {
        self.writer
            .write_all(format!("{line}\r\n").as_bytes())
            .unwrap();
        self.reply()
    }

    /// One reply, its lines joined by `\n`: each line of a reply but its last has a `-` after
    /// the code.
    fn reply(&mut self) -> String {
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            self.reader.read_line(&mut line).unwrap();
            let line = line.trim_end().to_owned();
            let last = line.as_bytes().get(3) != Some(&b'-');
            lines.push(line);
            if last {
                return lines.join("\n");
            }
        }
    }
}

/// The status and the body of `GET <path>` at `api_url`. HTTP/1.0, so that the body comes whole,
/// never in chunks, and the server closes the connection after it.
fn get(api_url: &str, path: &str) -> (u16, String) {
    let address = api_url.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(address).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {address}\r\n\r\n").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, body.to_owned())
}

#[tokio::test]
async fn a_container_keeps_what_it_receives_shows_it_through_its_api_and_goes_away_when_dropped() {
    let container = MailpitContainer::start().await;

    // Its SMTP port and its API alone, each on the loopback address: the API asks no password.
    let published = docker(&["port", container.id()]);
    let mut lines: Vec<&str> = published.lines().collect();
    lines.sort_unstable();
    let [smtp, api] = lines[..] else {
        panic!("two published ports: {published}");
    };
    let smtp = smtp.strip_prefix("1025/tcp -> 127.0.0.1:").unwrap();
    let api = api.strip_prefix("8025/tcp -> 127.0.0.1:").unwrap();
    assert_eq!(container.smtp_url(), format!("smtp://127.0.0.1:{smtp}"));
    assert_eq!(container.api_url(), format!("http://127.0.0.1:{api}"));
    assert_eq!(
        docker(&[
            "inspect",
            "--format",
            r#"{{index .Config.Labels "barras-test"}}"#,
            container.id()
        ]),
        "1"
    );

    let (mut session, greeting) = Smtp::connect(container.smtp_url());
    assert!(greeting.starts_with("220 "), "{greeting}");
    assert!(session.send("EHLO barras.test").starts_with("250"));
    assert!(
        session
            .send("MAIL FROM:<codes@barras.test>")
            .starts_with("250")
    );
    assert!(
        session
            .send("RCPT TO:<person@barras.test>")
            .starts_with("250")
    );
    assert!(session.send("DATA").starts_with("354"));
    let sent = session.send("Subject: barras test\r\n\r\nA body.\r\n.");
    assert!(sent.starts_with("250"), "{sent}");

    let (status, body) = get(container.api_url(), "/api/v1/messages");
    assert_eq!(status, 200, "{body}");
    let messages: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(messages["total"], 1, "{body}");
    assert_eq!(messages["messages"][0]["Subject"], "barras test", "{body}");

    let id = container.id().to_owned();
    drop(container);
    let left = docker(&[
        "ps",
        "--all",
        "--quiet",
        "--no-trunc",
        "--filter",
        &format!("id={id}"),
    ]);
    assert_eq!(left, "");
}

#[tokio::test]
async fn a_tls_container_offers_starttls_and_refuses_a_message_before_it() {
    let authority = TestAuthority::new(env!("CARGO_TARGET_TMPDIR"));
    let container = MailpitContainer::start_tls(&authority.server_certificate()).await;

    let (mut session, greeting) = Smtp::connect(container.smtp_url());
    assert!(greeting.starts_with("220 "), "{greeting}");
    let hello = session.send("EHLO barras.test");
    assert!(
        hello.lines().any(|line| line.ends_with("STARTTLS")),
        "{hello}"
    );
    // 530: STARTTLS first (BAR-15 plan, A.C).
    let refused = session.send("MAIL FROM:<codes@barras.test>");
    assert!(refused.starts_with("530"), "{refused}");

    let (status, body) = get(container.api_url(), "/api/v1/messages");
    assert_eq!(status, 200, "{body}");
    let messages: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(messages["total"], 0, "{body}");
}
