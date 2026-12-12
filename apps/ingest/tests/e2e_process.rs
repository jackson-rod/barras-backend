//! The real `barras-ingest` binary, started as an operator starts it (spec §8, §9.2): it refuses
//! to start without its configuration, naming each variable and never a value; it serves its
//! internal port on the address it is given, reports its database there as the critical probe
//! `postgres` without ever showing a credential, prunes the runs past their 90 days once it
//! starts (BAR-6 spec §4.2, §4.5), logs JSON outside `local`, the event of a run that succeeded
//! among it (BAR-12 spec §3.14), and stops with status 0 on SIGTERM, its database connections
//! closed. Neither a closed standard error nor a worker count for tokio in the environment turns
//! a run into a panic. `.env.example` holds a configuration it accepts.
//!
//! The address the binary binds is `127.0.0.1:0`: the system picks a free port, so no other
//! process can take it first, and the test reads the port from the `listening` line. A binary
//! that was started is always ended within a deadline, by `terminate` or `run_within`, never
//! dropped: a drop kills it, and a killed binary writes no coverage profile.
//!
//! No test reaches the local database that `.env.example` names: a binary that serves gets a
//! container of its test's own, or a port where nothing listens.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::thread;
use std::time::{Duration, Instant};

use barras_adapter_http::testing::{TestResponse, fetch};
use barras_adapter_postgres::{DatabaseUrl, migrate};
use barras_bootstrap::{AppEnv, Environment, LogLevel};
use barras_ingest::IngestConfig;
use barras_testkit::process::{
    BinaryCommand, RunningBinary, address_in, closed_pipe, describe, is_listening, json_lines,
    text, with_example_values,
};
use barras_testkit::{PostgresContainer, closed_port, env_file, repository_file};
use serde_json::{Value, json};

const BINARY: &str = env!("CARGO_BIN_EXE_barras-ingest");

/// How long a start, a run or a stop may take before the test fails: far longer than any takes,
/// for an instrumented build on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// A free port of the loopback interface, which the system picks when the binary binds it.
const ANY_PORT: &str = "127.0.0.1:0";

/// The password of every database URL a test gives the binary, which no output may show.
const PASSWORD: &str = "hunter2-secret";

/// What a probe of a database that cannot be reached answers. The pool gives up on a connection
/// after two seconds and the probe on an answer after two seconds too, so whichever of the two
/// the runtime's timer ends first gives the sentence; each is one of a fixed set.
const NO_ANSWER_IN_TIME: [&str; 2] = [
    "no connection within 2 seconds",
    "did not answer within 2 seconds",
];

/// How many sessions the binary has in a container's server: each of its connections names
/// itself after it.
const BINARY_SESSIONS: &str =
    "SELECT count(*) FROM pg_stat_activity WHERE application_name = 'barras-ingest'";

/// `GET path` on `addr`, from a test that has no runtime of its own.
fn get(addr: SocketAddr, path: &str) -> TestResponse {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(fetch(addr, path))
}

/// A database URL at a port where nothing listens: the pool is built without connecting, so the
/// binary serves with it, and its readiness says the database is down.
fn unreachable_database() -> String {
    format!(
        "postgres://barras:{PASSWORD}@127.0.0.1:{}/barras",
        closed_port()
    )
}

/// The binary with the values of `.env.example`, its database at `database` instead of the local
/// one the file names.
fn with_database(database: &str) -> BinaryCommand {
    with_example_values(BINARY).env("INGEST_DATABASE_URL", database)
}

/// Waits until `done` says so, within the test's patience.
fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "{what} after {PATIENCE:?}");
        thread::sleep(Duration::from_millis(50));
    }
}

/// A binary that listens on its internal address.
struct Serving {
    binary: RunningBinary,
    internal: SocketAddr,
}

/// Starts the binary with the values of `.env.example`, its database at `database`, `variables`
/// over them and any free port for its address, and waits until it logs where it listens.
fn serve(database: &str, variables: &[(&str, &str)]) -> Serving {
    let binary = variables
        .iter()
        .fold(with_database(database), |command, (name, value)| {
            command.env(name, value)
        })
        .env("INGEST_INTERNAL_BIND_ADDR", ANY_PORT)
        .spawn();
    let Some(listening) = binary.wait_for_line(is_listening, PATIENCE) else {
        let output = binary.terminate(PATIENCE);
        panic!(
            "the binary did not log where it listens: {}",
            describe(&output)
        );
    };
    Serving {
        internal: address_in(&listening, "internal_addr"),
        binary,
    }
}

#[test]
fn an_empty_environment_stops_the_binary_naming_every_variable() {
    let output = BinaryCommand::new(BINARY).run_within(PATIENCE);

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    let lines: Vec<&str> = text(&output.stderr).lines().collect();
    assert_eq!(lines.len(), IngestConfig::VARIABLES.len(), "{lines:?}");
    for (line, name) in lines.iter().zip(IngestConfig::VARIABLES) {
        assert!(
            line.starts_with(&format!("{name} is missing: expected ")),
            "{line}"
        );
    }
    // Nothing logged, so nothing listened.
    assert_eq!(text(&output.stdout), "");
}

#[test]
fn an_app_env_that_is_not_valid_stops_the_binary_before_it_listens() {
    let output = with_example_values(BINARY)
        .env("APP_ENV", "development")
        .env("INGEST_INTERNAL_BIND_ADDR", ANY_PORT)
        .run_within(PATIENCE);

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    let stderr = text(&output.stderr);
    assert_eq!(
        stderr,
        "APP_ENV is not valid: expected one of local, staging, production\n"
    );
    assert!(!stderr.contains("development"), "{stderr}");
    // Nothing logged: the logs did not start, and the listener comes after them.
    assert_eq!(text(&output.stdout), "");
}

/// The line of the metrics that counts the pruning job's runs that succeeded, at `count`.
fn prunings_that_succeeded(count: u32) -> String {
    format!(r#"ingest_job_runs_total{{job="prune_ingest_runs",outcome="succeeded"}} {count}"#)
}

// A runtime of the test's own, which the container must be dropped in, so each request is sent
// with `fetch` on it.
#[tokio::test]
async fn with_the_database_up_the_binary_is_ready_and_prunes_the_runs_past_90_days_at_start() {
    let container = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(container.url()).unwrap())
        .await
        .unwrap();
    // A run of 100 days ago, which the pruning deletes, and one of 89 days ago, which it keeps.
    container.psql(
        "INSERT INTO barras.ingest_runs \
             (id, job, attempt, slot, started_at, finished_at, outcome, instance) \
         SELECT gen_random_uuid(), 'sample', 1, at, at, at, 'succeeded', gen_random_uuid() \
         FROM (VALUES (now() - interval '100 days'), (now() - interval '89 days')) AS runs (at)",
    );
    let serving = serve(container.url(), &[("APP_ENV", "staging")]);

    // No run of the pruning job has succeeded yet, so it catches up with its latest slot at once;
    // its record is written before it is counted.
    let deadline = Instant::now() + PATIENCE;
    let metrics = loop {
        let metrics = text(fetch(serving.internal, "/metrics").await.bytes()).to_owned();
        if metrics.contains(&prunings_that_succeeded(1)) {
            break metrics;
        }
        assert!(Instant::now() < deadline, "no pruning succeeded: {metrics}");
        thread::sleep(Duration::from_millis(50));
    };
    let health = fetch(serving.internal, "/health").await;
    let output = serving.binary.terminate(PATIENCE);
    wait_until("the binary's sessions were still open", || {
        container.psql(BINARY_SESSIONS) == "0"
    });
    let abandoned =
        container.psql("SELECT sessions_abandoned FROM pg_stat_database WHERE datname = 'barras'");

    assert_eq!(health.status, 200);
    let health = health.json();
    assert_eq!(health["status"], "ok");
    assert_eq!(health["service"], "barras-ingest");
    assert_eq!(health["version"], env!("CARGO_PKG_VERSION"));
    let reported: Vec<(&Value, &Value, &Value)> = health["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|dependency| {
            (
                &dependency["name"],
                &dependency["critical"],
                &dependency["status"],
            )
        })
        .collect();
    assert_eq!(reported, [(&json!("postgres"), &json!(true), &json!("up"))]);
    let jobs = container.psql("SELECT job FROM barras.ingest_runs ORDER BY started_at");
    assert_eq!(jobs, "sample\nprune_ingest_runs");
    // Its slot is the latest at 03:00 in Bogotá, 08:00 in UTC.
    let pruning = container.psql(
        "SELECT attempt, outcome, to_char(slot AT TIME ZONE 'UTC', 'HH24:MI') \
         FROM barras.ingest_runs WHERE job = 'prune_ingest_runs'",
    );
    assert_eq!(pruning, "1|succeeded|08:00");
    assert!(metrics.contains("\nbarras_build_info{"), "{metrics}");
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    // The pool closed its connections before the binary exited, and the lock its own once
    // released. A connection that the end of the process cut instead would count as abandoned.
    assert_eq!(abandoned, "0");
}

/// Whether `line` is the JSON event of a run that succeeded, whichever job ran.
fn is_a_run_that_succeeded(line: &str) -> bool {
    serde_json::from_str::<Value>(line)
        .is_ok_and(|json| json["fields"]["message"] == "a run succeeded")
}

// The evidence of a healthy job that staging's logs hold (BAR-12 spec §3.14, §7). A runtime of
// the test's own, which the container must be dropped in.
#[tokio::test]
async fn a_run_that_succeeds_logs_its_job_slot_attempt_and_seconds_as_json() {
    let container = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(container.url()).unwrap())
        .await
        .unwrap();
    let serving = serve(container.url(), &[("APP_ENV", "staging")]);

    // The pruning job catches up with its latest slot at start, and logs once it is recorded.
    let logged = serving
        .binary
        .wait_for_line(is_a_run_that_succeeded, PATIENCE);
    let output = serving.binary.terminate(PATIENCE);

    assert!(logged.is_some(), "no run succeeded: {}", describe(&output));
    let successes: Vec<Value> = json_lines(&output.stdout)
        .into_iter()
        .filter(|line| line["fields"]["message"] == "a run succeeded")
        .collect();
    let [success] = successes.as_slice() else {
        panic!("not one run succeeded: {}", describe(&output));
    };
    assert_eq!(success["level"], "INFO", "{success}");
    let fields = &success["fields"];
    assert_eq!(fields["job"], "prune_ingest_runs", "{success}");
    assert_eq!(fields["attempt"], 1, "{success}");
    let slot = fields["slot"].as_str().unwrap_or_default();
    assert!(!slot.is_empty(), "{success}");
    let seconds = fields["seconds"].as_f64();
    assert!(seconds.is_some_and(|seconds| seconds >= 0.0), "{success}");
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
}

#[test]
fn with_the_database_at_a_closed_port_readiness_is_503_and_no_output_shows_the_password() {
    let serving = serve(&unreachable_database(), &[("APP_ENV", "staging")]);

    let health = get(serving.internal, "/health");
    let metrics = get(serving.internal, "/metrics");
    let public_route = get(serving.internal, "/api/v1/health");
    let output = serving.binary.terminate(PATIENCE);

    assert_eq!(health.status, 503);
    let health = health.json();
    assert_eq!(health["service"], "barras-ingest");
    assert_eq!(health["version"], env!("CARGO_PKG_VERSION"));
    let dependencies = health["dependencies"].as_array().unwrap();
    assert_eq!(dependencies.len(), 1, "{dependencies:?}");
    assert_eq!(dependencies[0]["name"], "postgres");
    assert_eq!(dependencies[0]["critical"], true);
    assert_eq!(dependencies[0]["status"], "down");
    let error = dependencies[0]["error"].as_str().unwrap();
    assert!(NO_ANSWER_IN_TIME.contains(&error), "{error}");
    assert_eq!(metrics.status, 200);
    let metrics = text(metrics.bytes());
    let build_info = format!(
        r#"barras_build_info{{service="barras-ingest",version="{}"}} 1"#,
        env!("CARGO_PKG_VERSION")
    );
    assert!(metrics.contains(&build_info), "{metrics}");
    // The runner's, in the same registry: the pruning job cannot run without its database.
    assert!(metrics.contains(&prunings_that_succeeded(0)), "{metrics}");
    // The ingestor has no public API.
    assert_eq!(public_route.status, 404);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    for printed in [&output.stdout, &output.stderr] {
        assert!(!text(printed).contains(PASSWORD), "{}", describe(&output));
    }
}

#[test]
fn sigterm_stops_the_binary_with_status_0() {
    let serving = serve(&unreachable_database(), &[]);

    let output = serving.binary.terminate(PATIENCE);

    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert_eq!(text(&output.stderr), "");
}

#[test]
fn outside_local_every_line_of_the_log_is_json_from_listening_to_stopped() {
    let serving = serve(&unreachable_database(), &[("APP_ENV", "production")]);

    let health = get(serving.internal, "/health");
    let output = serving.binary.terminate(PATIENCE);

    assert_eq!(health.status, 503);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    let lines = json_lines(&output.stdout);
    let messages: Vec<&str> = lines
        .iter()
        .map(|line| line["fields"]["message"].as_str().unwrap())
        .collect();
    // The internal port logs no request; the runner logs what it could not do without its
    // database, and that it stops.
    assert_eq!(messages.first(), Some(&"listening"), "{messages:?}");
    assert_eq!(messages.last(), Some(&"stopped"), "{messages:?}");
    for logged in ["shutting down", "the job runner stops"] {
        assert!(messages.contains(&logged), "{messages:?}");
    }
}

#[test]
fn a_worker_count_for_tokio_in_the_environment_is_never_read() {
    let serving = serve(&unreachable_database(), &[("TOKIO_WORKER_THREADS", "abc")]);

    let health = get(serving.internal, "/health");
    let output = serving.binary.terminate(PATIENCE);

    // Answered: the binary serves, its database down.
    assert_eq!(health.status, 503);
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert_eq!(text(&output.stderr), "");
}

#[test]
fn an_address_already_taken_stops_the_binary_and_the_log_says_why() {
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let internal = taken.local_addr().unwrap();

    let output = with_database(&unreachable_database())
        .env("APP_ENV", "staging")
        .env("INGEST_INTERNAL_BIND_ADDR", internal.to_string())
        .run_within(PATIENCE);

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    let lines = json_lines(&output.stdout);
    let failure = lines.last().unwrap();
    assert_eq!(failure["level"], "ERROR", "{failure}");
    assert_eq!(
        failure["fields"]["message"], "barras-ingest stopped on a failure",
        "{failure}"
    );
    // The listener and the address, then the cause the system gave.
    let error = failure["fields"]["error"].as_str().unwrap();
    let listener = format!("the internal listener could not bind {internal}: ");
    assert!(error.starts_with(&listener), "{error}");
    assert!(error.contains("Address already in use"), "{error}");
    assert_eq!(text(&output.stderr), "");
}

#[test]
fn a_closed_standard_error_does_not_turn_a_failure_into_a_panic() {
    // The configuration's problems, then the usage, each with nowhere to go.
    for (args, status) in [(&[][..], 1), (&["--help"][..], 2)] {
        let output = args
            .iter()
            .fold(BinaryCommand::new(BINARY), |command, arg| command.arg(arg))
            .stderr(closed_pipe())
            .run_within(PATIENCE);

        assert_eq!(
            output.status.code(),
            Some(status),
            "{args:?}: {}",
            describe(&output)
        );
    }
}

#[test]
fn a_command_line_it_does_not_know_prints_the_usage_and_exits_with_status_2() {
    for args in [&["serve"][..], &["--help"], &["openapi"]] {
        let output = args
            .iter()
            .fold(BinaryCommand::new(BINARY), |command, arg| command.arg(arg))
            .run_within(PATIENCE);

        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            describe(&output)
        );
        let stderr = text(&output.stderr);
        assert!(
            stderr.starts_with("usage: barras-ingest"),
            "{args:?}: {stderr}"
        );
        assert_eq!(text(&output.stdout), "", "{args:?}");
    }
}

#[test]
fn an_argument_that_is_not_unicode_is_a_command_line_it_does_not_know() {
    use std::os::unix::ffi::OsStrExt;

    let output = BinaryCommand::new(BINARY)
        .arg(std::ffi::OsStr::from_bytes(b"ser\xffve"))
        .run_within(PATIENCE);

    assert_eq!(output.status.code(), Some(2), "{}", describe(&output));
    assert!(text(&output.stderr).starts_with("usage: barras-ingest"));
}

#[test]
fn the_configuration_loads_from_the_values_of_env_example() {
    let variables = env_file(repository_file(".env.example"));

    let config = IngestConfig::from_env(Environment::from_pairs(variables)).unwrap();

    assert_eq!(config.env, AppEnv::Local);
    assert_eq!(config.log_level, LogLevel::Info);
    assert_eq!(
        config.internal_bind_addr,
        "127.0.0.1:9081".parse::<SocketAddr>().unwrap()
    );
    assert_eq!(config.database_pool_size.get(), 4);
}

#[test]
fn every_variable_of_the_configuration_is_in_env_example() {
    let written: Vec<String> = env_file(repository_file(".env.example"))
        .into_iter()
        .map(|(name, _)| name)
        .collect();

    for name in IngestConfig::VARIABLES {
        assert!(
            written.iter().any(|written| written == name),
            "{name} is not in .env.example"
        );
    }
}

#[test]
fn every_variable_in_env_example_is_read_by_this_binary_or_belongs_to_the_api() {
    for (name, _) in env_file(repository_file(".env.example")) {
        assert!(
            IngestConfig::VARIABLES.contains(&name.as_str()) || name.starts_with("API_"),
            "{name} is in .env.example, but barras-ingest does not read it, and it is not an \
             API_ variable of barras-api: a variable no binary reads any more"
        );
    }
}
