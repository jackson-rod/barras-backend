//! `infra/staging/secrets.sh`, which writes the secret files of staging's machine.

#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tempfile::TempDir;

/// What the owner types, in the order it is asked.
const ANSWERS: &str = "\
smtp://user:p%40ss$1#2@smtp.example.test:587
no-reply@example.test
co.barras.app
123-ios.apps.googleusercontent.com
TEAMID1234.co.barras.app
co.barras.app@00:11
expo-token
proj1ab2c3d4
sk_revenuecat_that_reads
sk_revenuecat_that_writes
whsec_revenuecat
";
/// Lines of `ANSWERS` that may be left empty, RevenueCat's: the last four.
const OPTIONAL: usize = 4;
const FILES: [&str; 4] = ["api.env", "ingest.env", "migrate.env", "roles.env"];

fn workspace(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(file)
}

fn run(etc: &TempDir) -> Option<i32> {
    run_answering(etc, ANSWERS)
}

fn run_answering(etc: &TempDir, answers: &str) -> Option<i32> {
    let mut child = Command::new(workspace("infra/staging/secrets.sh"))
        .env("BARRAS_ETC", etc.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // A run that refuses to start asks nothing, and may have closed its input already.
    let _ = child.stdin.take().unwrap().write_all(answers.as_bytes());
    child.wait().unwrap().code()
}

fn read(etc: &TempDir, file: &str) -> BTreeMap<String, String> {
    fs::read_to_string(etc.path().join(file))
        .unwrap()
        .lines()
        .map(|line| line.split_once('=').unwrap())
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

#[test]
fn every_variable_of_the_example_is_drawn_asked_or_set_by_the_compose_file() {
    let etc = tempfile::tempdir().unwrap();
    assert_eq!(run(&etc), Some(0));
    let compose = fs::read_to_string(workspace("infra/staging/compose.yaml")).unwrap();
    let example = fs::read_to_string(workspace(".env.example")).unwrap();
    let (api, ingest) = (read(&etc, "api.env"), read(&etc, "ingest.env"));
    let names = example
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, _)| name);
    for name in names {
        let given = [
            api.contains_key(name),
            ingest.contains_key(name),
            compose.contains(&format!("\n      {name}: ")),
        ];
        assert_eq!(
            given.iter().filter(|given| **given).count(),
            1,
            "{name} is given by {given:?} of api.env, ingest.env and compose.yaml, not by one"
        );
    }
}

#[test]
fn staging_goes_without_revenuecat_whose_answers_may_all_be_empty() {
    let etc = tempfile::tempdir().unwrap();
    let typed: Vec<&str> = ANSWERS.lines().collect();
    let required = &typed[..typed.len() - OPTIONAL];
    let answers = format!("{}\n{}", required.join("\n"), "\n".repeat(OPTIONAL));

    assert_eq!(run_answering(&etc, &answers), Some(0));

    let api = read(&etc, "api.env");
    for name in ["PROJECT", "SECRET_KEY", "WEBHOOK_SECRET"] {
        assert_eq!(api[&format!("API_REVENUECAT_{name}")], "", "{name}");
    }
    let ingest = read(&etc, "ingest.env");
    for name in ["PROJECT", "SECRET_KEY"] {
        assert_eq!(ingest[&format!("INGEST_REVENUECAT_{name}")], "", "{name}");
    }
}

#[test]
fn each_file_is_the_owners_alone_and_holds_the_values_as_typed() {
    let etc = tempfile::tempdir().unwrap();
    assert_eq!(run(&etc), Some(0));
    for file in FILES {
        let mode = fs::metadata(etc.path().join(file)).unwrap().permissions();
        assert_eq!(mode.mode() & 0o777, 0o600, "{file}");
    }
    let (api, ingest) = (read(&etc, "api.env"), read(&etc, "ingest.env"));
    let smtp = "smtp://user:p%40ss$1#2@smtp.example.test:587";
    assert_eq!(api["API_SMTP_URL"], smtp);
    assert_eq!(ingest["INGEST_SMTP_URL"], smtp);
}

// The key that writes stays out of the binary that answers the public port.
#[test]
fn each_binary_has_its_own_key_of_revenuecat() {
    let etc = tempfile::tempdir().unwrap();
    assert_eq!(run(&etc), Some(0));
    let (api, ingest) = (read(&etc, "api.env"), read(&etc, "ingest.env"));
    assert_eq!(api["API_REVENUECAT_SECRET_KEY"], "sk_revenuecat_that_reads");
    let writes = "sk_revenuecat_that_writes";
    assert_eq!(ingest["INGEST_REVENUECAT_SECRET_KEY"], writes);
    assert_eq!(api["API_REVENUECAT_WEBHOOK_SECRET"], "whsec_revenuecat");
}

#[test]
fn each_url_logs_in_with_the_password_its_server_knows_and_every_one_is_its_own() {
    let etc = tempfile::tempdir().unwrap();
    assert_eq!(run(&etc), Some(0));
    let roles = read(&etc, "roles.env");
    for (file, variable, user, password) in [
        (
            "api.env",
            "API_DATABASE_URL",
            "barras_api",
            "BARRAS_API_PASSWORD",
        ),
        (
            "ingest.env",
            "INGEST_DATABASE_URL",
            "barras_ingest",
            "BARRAS_INGEST_PASSWORD",
        ),
        (
            "migrate.env",
            "API_DATABASE_URL",
            "barras_owner",
            "BARRAS_OWNER_PASSWORD",
        ),
    ] {
        assert_eq!(
            read(&etc, file)[variable],
            format!("postgres://{user}:{}@postgres:5432/barras", roles[password])
        );
    }
    let mut passwords: Vec<_> = roles.values().collect();
    passwords.sort();
    passwords.dedup();
    assert_eq!(passwords.len(), 4);
    assert!(passwords.iter().all(|password| password.len() == 32));
    let api = read(&etc, "api.env");
    assert_ne!(api["API_HMAC_KEY"], api["API_RETENTION_KEY"]);
    assert_ne!(api["API_DRAFT_KEY"], api["API_HMAC_KEY"]);
    assert_ne!(api["API_DRAFT_KEY"], api["API_RETENTION_KEY"]);
}

#[test]
fn valkeys_own_user_can_read_its_acl_which_knows_each_binarys_password() {
    let etc = tempfile::tempdir().unwrap();
    assert_eq!(run(&etc), Some(0));
    for (path, mode) in [("valkey", 0o755), ("valkey/users.acl", 0o644)] {
        let permissions = fs::metadata(etc.path().join(path)).unwrap().permissions();
        assert_eq!(permissions.mode() & 0o777, mode, "{path}");
    }
    let acl = fs::read_to_string(etc.path().join("valkey/users.acl")).unwrap();
    let digest_in = |file: &str, variable: &str, user: &str| {
        let url = &read(&etc, file)[variable];
        let password = url
            .strip_prefix(&format!("redis://{user}:"))
            .and_then(|rest| rest.strip_suffix("@valkey:6379"))
            .unwrap();
        sha256(password)
    };
    let api = digest_in("api.env", "API_VALKEY_URL", "barras");
    let ingest = digest_in("ingest.env", "INGEST_VALKEY_URL", "ingest");
    assert_ne!(api, ingest);
    assert_eq!(
        acl.lines().collect::<Vec<_>>(),
        [
            "user default off".to_owned(),
            format!("user barras on #{api} ~barras:* &barras:* +@all -@dangerous"),
            format!(
                "user ingest on #{ingest} %W~barras:rt:quote:* &barras:rt:ticks \
                 &barras:rt:trends -@all +ping +publish +set"
            ),
        ]
    );
}

fn sha256(text: &str) -> String {
    let mut openssl = Command::new("openssl")
        .args(["dgst", "-sha256", "-r"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    openssl
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let output = String::from_utf8(openssl.wait_with_output().unwrap().stdout).unwrap();
    output.split_whitespace().next().unwrap().to_owned()
}

#[test]
fn a_second_run_changes_nothing() {
    let etc = tempfile::tempdir().unwrap();
    assert_eq!(run(&etc), Some(0));
    let before = FILES.map(|file| read(&etc, file));
    assert_eq!(run(&etc), Some(1));
    assert_eq!(FILES.map(|file| read(&etc, file)), before);
}
