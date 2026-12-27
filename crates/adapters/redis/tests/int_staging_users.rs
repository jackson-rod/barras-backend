//! What `barras-ingest`'s user may do in staging's Valkey, under the users the real
//! `infra/staging/secrets.sh` writes: everything the binary sends, and nothing past it.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use barras_adapter_redis::{Tick, Trend, Valkey, ValkeyUrl};
use barras_testkit::{ValkeyContainer, repository_file};
use serde_json::json;
use time::OffsetDateTime;

/// The files the script writes, in a folder of their own, removed when dropped.
struct Secrets(PathBuf);

impl Secrets {
    fn written() -> Self {
        let name = format!("staging-users-{}", std::process::id());
        let secrets = Self(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name));
        let mut script = Command::new(repository_file("infra/staging/secrets.sh"))
            .env("BARRAS_ETC", &secrets.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // Its eleven questions, none of which reaches Valkey's users.
        let answers = "made-up\n".repeat(11);
        let mut input = script.stdin.take().unwrap();
        input.write_all(answers.as_bytes()).unwrap();
        drop(input);
        assert!(script.wait().unwrap().success());
        secrets
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap()
    }
}

impl Drop for Secrets {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The URL `barras-ingest` is given, at the container instead of staging's host.
fn ingest_url(secrets: &Secrets, container: &ValkeyContainer) -> String {
    let env = secrets.read("ingest.env");
    let mut lines = env.lines();
    let url = lines.find_map(|line| line.strip_prefix("INGEST_VALKEY_URL="));
    let host = container.url().strip_prefix("redis://").unwrap();
    url.unwrap().replace("valkey:6379", host)
}

#[tokio::test]
async fn ingest_publishes_ticks_and_trends_and_keeps_quotes_and_nothing_more() {
    let secrets = Secrets::written();
    let container = ValkeyContainer::start().await;
    let users = secrets.read("valkey/users.acl");
    // The default user last, since the container's client is it until it is off.
    for user in users.lines().rev() {
        let rules: Vec<_> = user.split(' ').skip(1).collect();
        let answer = container.cli(&[&["ACL", "SETUSER"], rules.as_slice()].concat());
        assert_eq!(answer, "OK", "{}", rules[0]);
    }
    let url = ingest_url(&secrets, &container);
    let valkey = Valkey::new(&ValkeyUrl::parse(&url).unwrap()).unwrap();
    let at = OffsetDateTime::UNIX_EPOCH;
    let tick = Tick {
        symbol: "BTC-USD".to_owned(),
        at,
        data: json!({}),
    };
    let trend = Trend {
        at,
        data: json!({}),
    };

    valkey.check().await.unwrap();
    valkey.publish_tick(&tick).await.unwrap();
    valkey.publish_trend(&trend).await.unwrap();
    let quotes = valkey.latest_values();
    quotes
        .set_quote(&tick, Duration::from_secs(60))
        .await
        .unwrap();

    let mut connection = redis::Client::open(url)
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    for refused in [
        ["PUBLISH", "barras:rt:user", "{}"].as_slice(),
        &["SET", "barras:auth:code:a", "1"],
        &["GET", "barras:rt:quote:BTC-USD"],
        &["SUBSCRIBE", "barras:rt:trends"],
    ] {
        let mut command = redis::cmd(refused[0]);
        command.arg(&refused[1..]);
        let error = command
            .query_async::<redis::Value>(&mut connection)
            .await
            .unwrap_err();
        assert_eq!(error.code(), Some("NOPERM"), "{refused:?}");
    }
}
