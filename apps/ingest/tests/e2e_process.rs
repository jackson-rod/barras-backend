//! The real `barras-ingest` binary, started as an operator starts it (spec §8, §9.2): it refuses
//! to start without its configuration, naming each variable and never a value; it serves its
//! internal port on the address it is given, reports its database there as the critical probe
//! `postgres` and Valkey as the optional one `valkey` (BAR-34 plan S14) without ever showing a
//! credential, prunes the runs past their 90 days once it
//! starts (BAR-6 spec §4.2, §4.5), runs the jobs of the rates at start, storing the day's rates
//! from their sources or recording why it could not (BAR-21 plan S12), and the one of the capital
//! snapshots, writing the day before (BAR-25 plan S6), logs JSON outside
//! `local`, the event of a run that succeeded among it (BAR-12 spec §3.14), and stops with status
//! 0 on SIGTERM, its database connections closed. Neither a closed standard error nor a worker
//! count for tokio in the environment turns a run into a panic. `.env.example` holds a
//! configuration it accepts.
//!
//! The address the binary binds is `127.0.0.1:0`: the system picks a free port, so no other
//! process can take it first, and the test reads the port from the `listening` line. A binary
//! that was started is always ended within a deadline, by `terminate` or `run_within`, never
//! dropped: a drop kills it, and a killed binary writes no coverage profile.
//!
//! No test reaches the local database, the local Valkey or the sources that `.env.example` names: a
//! binary that serves gets a container of its test's own, or a port where nothing listens, for its
//! database and its Valkey, and a port where nothing listens, or a recording its test writes, for
//! each source.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // integration test crate: every item is test code

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::thread;
use std::time::{Duration, Instant};

use barras_adapter_http::testing::{TestResponse, fetch};
use barras_adapter_jobs::Schedule;
use barras_adapter_postgres::{DatabaseUrl, migrate};
use barras_bootstrap::{AppEnv, Environment, LogLevel};
use barras_ingest::{IngestConfig, NotifyConfig};
use barras_kernel::bogota_date;
use barras_testkit::process::{
    BinaryCommand, RunningBinary, address_in, closed_pipe, describe, is_listening, json_lines,
    text, with_example_values,
};
use barras_testkit::{
    PostgresContainer, RecordedSource, SeedFolder, ValkeyContainer, closed_port, env_file,
    repository_file,
};
use serde_json::{Value, json};
use time::macros::time;
use time::{Date, OffsetDateTime};

const BINARY: &str = env!("CARGO_BIN_EXE_barras-ingest");

/// How long a start, a run or a stop may take before the test fails: far longer than any takes,
/// for an instrumented build on a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// A free port of the loopback interface, which the system picks when the binary binds it.
const ANY_PORT: &str = "127.0.0.1:0";

/// The password of every database URL a test gives the binary, which no output may show.
const PASSWORD: &str = "hunter2-secret";

/// An address where no machine answers (TEST-NET-1, RFC 5737), which no output may show.
const ADDRESS_ELSEWHERE: &str = "192.0.2.10";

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
/// one the file names, the sources of its rates, Bitstamp, El Espectador, the OECD and the banks' rates at closed ports instead of the
/// internet, and its mail server and its Valkey at closed ports instead of the local ones: a run of `fx_trm` fails there, and
/// so does one of `fx_pairs` that finds the day's TRM, and each is tried again.
fn with_database(database: &str) -> BinaryCommand {
    with_example_values(BINARY)
        .env("INGEST_DATABASE_URL", database)
        .env(
            "INGEST_TRM_URL",
            format!("http://127.0.0.1:{}/resource/32sa-8pi3.json", closed_port()),
        )
        .env(
            "INGEST_FX_PAIRS_URL",
            format!("http://127.0.0.1:{}/v6/latest/USD", closed_port()),
        )
        .env(
            "INGEST_SMTP_URL",
            format!("smtp://127.0.0.1:{}", closed_port()),
        )
        .env(
            "INGEST_VALKEY_URL",
            format!("redis://:{PASSWORD}@127.0.0.1:{}", closed_port()),
        )
        .env(
            "INGEST_BITSTAMP_STREAM_URL",
            format!("ws://127.0.0.1:{}", closed_port()),
        )
        .env(
            "INGEST_BITSTAMP_REST_URL",
            format!("http://127.0.0.1:{}", closed_port()),
        )
        .env(
            "INGEST_EL_ESPECTADOR_URL",
            format!("http://127.0.0.1:{}/economia/", closed_port()),
        )
        .env(
            "INGEST_OECD_URL",
            format!("http://127.0.0.1:{}/public/rest/data", closed_port()),
        )
        .env(
            "INGEST_BANK_RATES_URL",
            format!("http://127.0.0.1:{}/resource/axk9-g2nh.json", closed_port()),
        )
}

/// Whether `done` says so within the test's patience.
fn within_patience(done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Waits until `done` says so, within the test's patience.
fn wait_until(what: &str, done: impl Fn() -> bool) {
    assert!(within_patience(done), "{what} after {PATIENCE:?}");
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
fn an_empty_environment_stops_the_binary_naming_every_variable_it_cannot_go_without() {
    let output = BinaryCommand::new(BINARY).run_within(PATIENCE);

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    let lines: Vec<&str> = text(&output.stderr).lines().collect();
    let required: Vec<_> = IngestConfig::VARIABLES
        .iter()
        .filter(|name| !IngestConfig::OPTIONAL.contains(name))
        .collect();
    assert_eq!(lines.len(), required.len(), "{lines:?}");
    for (line, name) in lines.iter().zip(required) {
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

#[test]
fn a_database_address_in_the_environment_stops_the_binary_before_it_listens() {
    let output = with_database(&unreachable_database())
        .env("PGHOSTADDR", ADDRESS_ELSEWHERE)
        .env("INGEST_INTERNAL_BIND_ADDR", ANY_PORT)
        .run_within(PATIENCE);

    assert_eq!(output.status.code(), Some(1), "{}", describe(&output));
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with("INGEST_DATABASE_URL is not valid: expected "),
        "{stderr}"
    );
    assert!(
        stderr.ends_with(", and with PGHOSTADDR unset\n"),
        "{stderr}"
    );
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(!stderr.contains(ADDRESS_ELSEWHERE), "{stderr}");
    assert!(!stderr.contains(PASSWORD), "{stderr}");
    assert_eq!(text(&output.stdout), "");
}

/// The line of the metrics that counts the pruning job's runs that succeeded, at `count`.
fn prunings_that_succeeded(count: u32) -> String {
    format!(r#"ingest_job_runs_total{{job="prune_ingest_runs",outcome="succeeded"}} {count}"#)
}

// A runtime of the test's own, which the container must be dropped in, so each request is sent
// with `fetch` on it.
#[tokio::test]
async fn with_the_database_and_valkey_up_the_binary_is_ready_and_prunes_the_runs_past_90_days_at_start()
 {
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
    let valkey = ValkeyContainer::start().await;
    let serving = serve(
        container.url(),
        &[("APP_ENV", "staging"), ("INGEST_VALKEY_URL", valkey.url())],
    );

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
    assert_eq!(
        reported,
        [
            (&json!("postgres"), &json!(true), &json!("up")),
            (&json!("valkey"), &json!(false), &json!("up")),
        ]
    );
    // The rates' jobs run at start too, and fail, `fx_trm` at its closed port and `fx_pairs`
    // without the day's TRM, as often as they are tried: their runs are left out.
    let jobs = container.psql(
        "SELECT job FROM barras.ingest_runs WHERE job IN ('sample', 'prune_ingest_runs') \
         ORDER BY started_at",
    );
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

/// The series that only the feed and the job of Bitstamp have, while it is switched on.
const OF_BITSTAMP: [&str; 2] = [
    r#"ingest_feed_connected{job="bitstamp_market"}"#,
    r#"ingest_job_runs_total{job="market_bars",outcome="succeeded"}"#,
];

/// And that only El Espectador's job has.
const OF_EL_ESPECTADOR: &str =
    r#"ingest_job_runs_total{job="news_el_espectador",outcome="succeeded"}"#;

/// And that only the OECD's job has.
const OF_THE_OECD: &str = r#"ingest_job_runs_total{job="indicators_oecd",outcome="succeeded"}"#;

// Bitstamp is at closed ports, so what it brings is the in-process tests' of `e2e_market_data`. A
// runtime of the test's own, which the container must be dropped in.
#[tokio::test]
async fn a_source_switched_on_runs_its_feed_and_registers_its_job() {
    let container = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(container.url()).unwrap())
        .await
        .unwrap();
    let serving = serve(
        container.url(),
        &[("APP_ENV", "staging"), ("INGEST_SOURCES", "bitstamp")],
    );

    let runs = "SELECT outcome FROM barras.ingest_runs WHERE job = 'bitstamp_market'";
    let running = within_patience(|| container.psql(runs) == "running");
    let metrics = text(fetch(serving.internal, "/metrics").await.bytes()).to_owned();
    let output = serving.binary.terminate(PATIENCE);

    assert!(running, "the feed did not run: {}", describe(&output));
    for series in OF_BITSTAMP {
        assert!(metrics.contains(series), "{series}: {metrics}");
    }
    for series in [OF_EL_ESPECTADOR, OF_THE_OECD] {
        assert!(!metrics.contains(series), "{series}: {metrics}");
    }
    for provider in ["bitstamp_rest", "bitstamp_stream"] {
        let series =
            format!(r#"provider_requests_total{{outcome="succeeded",provider="{provider}"}}"#);
        assert!(metrics.contains(&series), "{series}: {metrics}");
    }
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    // One run, which the shutdown stopped in time: neither its source nor its Valkey, both down,
    // ended it.
    assert_eq!(container.psql(runs), "succeeded");
}

#[test]
fn a_source_of_a_job_switched_on_registers_its_job_and_nothing_of_the_others() {
    for (source, job, others) in [
        ("el_espectador", OF_EL_ESPECTADOR, OF_THE_OECD),
        ("oecd", OF_THE_OECD, OF_EL_ESPECTADOR),
    ] {
        let serving = serve(&unreachable_database(), &[("INGEST_SOURCES", source)]);

        let metrics = get(serving.internal, "/metrics");
        let output = serving.binary.terminate(PATIENCE);

        let metrics = text(metrics.bytes());
        let provider =
            format!(r#"provider_requests_total{{outcome="succeeded",provider="{source}"}}"#);
        for series in [job, &provider] {
            assert!(metrics.contains(series), "{series}: {metrics}");
        }
        for series in OF_BITSTAMP.into_iter().chain([others]) {
            assert!(!metrics.contains(series), "{series}: {metrics}");
        }
        assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    }
}

#[test]
fn with_no_source_only_the_jobs_without_a_switch_are_registered() {
    let serving = serve(&unreachable_database(), &[("INGEST_SOURCES", "none")]);

    let metrics = get(serving.internal, "/metrics");
    let output = serving.binary.terminate(PATIENCE);

    let metrics = text(metrics.bytes());
    for series in OF_BITSTAMP
        .into_iter()
        .chain([OF_EL_ESPECTADOR, OF_THE_OECD])
    {
        assert!(!metrics.contains(series), "{series}: {metrics}");
    }
    for job in ["prune_market_bars", "trend_scores", "bank_rates"] {
        let series = format!(r#"ingest_job_runs_total{{job="{job}",outcome="succeeded"}}"#);
        assert!(metrics.contains(&series), "{series}: {metrics}");
    }
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
}

// Its database is unreachable, so no job finds anybody to ask RevenueCat about.
#[test]
fn the_jobs_that_ask_revenuecat_are_registered_once_it_is_configured_and_the_pruning_always() {
    let configured = [
        ("INGEST_REVENUECAT_PROJECT", "proj_test"),
        ("INGEST_REVENUECAT_SECRET_KEY", "sk_test_key_of_16"),
    ];
    for (variables, asks) in [(&configured[..], true), (&[], false)] {
        let serving = serve(&unreachable_database(), variables);

        let metrics = get(serving.internal, "/metrics");
        let output = serving.binary.terminate(PATIENCE);

        let metrics = text(metrics.bytes());
        for (job, registered) in [
            ("renew_subscriptions", asks),
            ("remove_billing_customers", asks),
            ("prune_billing_notices", true),
        ] {
            let series = format!(r#"ingest_job_runs_total{{job="{job}",outcome="succeeded"}}"#);
            assert_eq!(metrics.contains(&series), registered, "{series}: {metrics}");
        }
        assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
        assert!(!text(&output.stdout).contains("sk_test_key"));
    }
}

// Its database is unreachable, so nobody is sent anything.
#[test]
fn the_jobs_that_ask_expo_are_registered_once_it_is_configured_alone() {
    let off = [
        ("INGEST_EXPO_PUSH_URL", ""),
        ("INGEST_EXPO_ACCESS_TOKEN", ""),
    ];
    let on = [("INGEST_EXPO_ACCESS_TOKEN", "e2e-process-robot-token")];
    for (variables, asks) in [(&on[..], true), (&off[..], false)] {
        let serving = serve(&unreachable_database(), variables);

        let metrics = get(serving.internal, "/metrics");
        let output = serving.binary.terminate(PATIENCE);

        let metrics = text(metrics.bytes());
        for job in ["check_price_alerts", "read_push_receipts"] {
            let series = format!(r#"ingest_job_runs_total{{job="{job}",outcome="succeeded"}}"#);
            assert_eq!(metrics.contains(&series), asks, "{series}: {metrics}");
        }
        assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
        assert!(!text(&output.stdout).contains("robot-token"));
    }
}

/// Whether `line` is the event of a pruning that succeeded. The other jobs that run at start, the
/// capital snapshots' among them, log theirs too.
fn is_a_pruning_that_succeeded(line: &Value) -> bool {
    let fields = &line["fields"];
    fields["message"] == "a run succeeded" && fields["job"] == "prune_ingest_runs"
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
    let logged = serving.binary.wait_for_line(
        |line| serde_json::from_str(line).is_ok_and(|json| is_a_pruning_that_succeeded(&json)),
        PATIENCE,
    );
    let output = serving.binary.terminate(PATIENCE);

    assert!(
        logged.is_some(),
        "no pruning succeeded: {}",
        describe(&output)
    );
    let successes: Vec<Value> = json_lines(&output.stdout)
        .into_iter()
        .filter(is_a_pruning_that_succeeded)
        .collect();
    let [success] = successes.as_slice() else {
        panic!("not one pruning succeeded: {}", describe(&output));
    };
    assert_eq!(success["level"], "INFO", "{success}");
    let fields = &success["fields"];
    assert_eq!(fields["attempt"], 1, "{success}");
    let slot = fields["slot"].as_str().unwrap_or_default();
    assert!(!slot.is_empty(), "{success}");
    let seconds = fields["seconds"].as_f64();
    assert!(seconds.is_some_and(|seconds| seconds >= 0.0), "{success}");
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
}

/// The TRM the rates' recordings carry, and the dollar's rate the tests seed.
const TRM: &str = "3459.43";

/// The schedules of `fx_trm`, each day at 06:00 in Bogotá, and `fx_pairs`, at 06:30, as the unit
/// test of `rates.rs` pins them.
const RATES_SCHEDULES: [Schedule; 2] =
    [Schedule::Daily(time!(06:00)), Schedule::Daily(time!(06:30))];

/// The longest a binary runs before a test that passes tells it to stop: a patience to log where
/// it listens, then one for what the test waits for.
const LIFETIME: Duration = Duration::from_secs(2 * PATIENCE.as_secs());

/// Waits until every slot of the rates' jobs that comes within a binary's lifetime has passed.
/// Each job runs its latest slot once at start; a slot reached while the binary runs would run it
/// again, and ask its recording an exchange it has spent (BAR-21 plan S12).
fn wait_past_the_rates_slots_to_come() {
    let now = OffsetDateTime::now_utc();
    let last_to_come = RATES_SCHEDULES
        .into_iter()
        .filter_map(|schedule| schedule.next_after(now))
        .map(|slot| (slot - now).unsigned_abs())
        .filter(|until| *until <= LIFETIME)
        .max();
    if let Some(until) = last_to_come {
        // A second past it, so that the binary's clock reads the slot as its latest at start.
        thread::sleep(until + Duration::from_secs(1));
    }
}

/// The day before `at` in Bogotá, its day and the day after.
fn days_around(at: OffsetDateTime) -> [Date; 3] {
    let today = bogota_date(at);
    [
        today.previous_day().unwrap(),
        today,
        today.next_day().unwrap(),
    ]
}

/// A source of both rates, recorded for the days around `now` in the shapes of the captured
/// recordings of the providers: the TRM, one period from the day before to the day after, and
/// the dollar's pairs, dated `now`. Each is one exchange, which the one run its job makes at start
/// spends: a request made again fails the test when the source is dropped.
async fn rates_source(now: OffsetDateTime) -> RecordedSource {
    let [yesterday, _, tomorrow] = days_around(now);
    let answer = |content_type: &str, body: &str| json!({ "status": 200, "headers": { "content-type": content_type }, "body": body });
    let recording = json!({
        "origin": "Written by the test for the day it runs on (BAR-21 plan S12).",
        "exchanges": [
            {
                "request": {
                    "method": "GET",
                    "path": "/resource/32sa-8pi3.json",
                    "query": "%24order=vigenciadesde+DESC&%24limit=30"
                },
                "response": answer("application/json;charset=utf-8", "trm.json")
            },
            {
                "request": { "method": "GET", "path": "/v6/latest/USD" },
                "response": answer("application/json", "pairs.json")
            }
        ]
    });
    let trm = json!([{
        "valor": TRM,
        "unidad": "COP",
        "vigenciadesde": format!("{yesterday}T00:00:00.000"),
        "vigenciahasta": format!("{tomorrow}T00:00:00.000")
    }]);
    let pairs = json!({
        "result": "success",
        "provider": "https://www.exchangerate-api.com",
        "documentation": "https://www.exchangerate-api.com/docs/free",
        "terms_of_use": "https://www.exchangerate-api.com/terms",
        "time_last_update_unix": now.unix_timestamp(),
        "time_eol_unix": 0,
        "base_code": "USD",
        "rates": { "USD": 1, "COP": 3457.213285, "EUR": 0.93337, "VES": 940.7704 }
    });
    let folder = SeedFolder::new(env!("CARGO_TARGET_TMPDIR"), "rates_source")
        .with("recording.json", recording.to_string())
        .with("trm.json", trm.to_string())
        .with("pairs.json", pairs.to_string());
    // The source reads every file as it starts, so the folder can go after.
    RecordedSource::start(folder.path().join("recording.json")).await
}

/// Stores the rate of `currency` on each of `days`, fetched at the start of 2000: a row that a
/// job writes again shows a time of its own.
fn seed_rates(
    container: &PostgresContainer,
    currency: &str,
    days: &[Date],
    cop_per_unit: &str,
    source: &str,
) {
    let rows: Vec<String> = days
        .iter()
        .map(|day| {
            format!("('{currency}', '{day}', {cop_per_unit}, '{source}', '2000-01-01T00:00:00Z')")
        })
        .collect();
    container.psql(&format!(
        "INSERT INTO barras.fx_rates (currency, valid_on, cop_per_unit, source, fetched_at) \
         VALUES {}",
        rows.join(", ")
    ));
}

/// Every row of `barras.fx_rates`, one a line: its currency, its day, its rate, its source and
/// when it was fetched.
fn rates(container: &PostgresContainer) -> String {
    container.psql(
        "SELECT currency, valid_on, cop_per_unit, source, fetched_at FROM barras.fx_rates \
         ORDER BY currency, valid_on",
    )
}

/// Every run of the rates' jobs, one a line: its job, its attempt, its outcome and its code.
fn rates_runs(container: &PostgresContainer) -> String {
    container.psql(
        "SELECT job, attempt, outcome, error_code FROM barras.ingest_runs \
         WHERE job IN ('fx_trm', 'fx_pairs') ORDER BY started_at",
    )
}

/// The rates' jobs with a run of `outcome`, one a line.
fn rates_jobs_with(container: &PostgresContainer, outcome: &str) -> String {
    container.psql(&format!(
        "SELECT DISTINCT job FROM barras.ingest_runs \
         WHERE job IN ('fx_trm', 'fx_pairs') AND outcome = '{outcome}' ORDER BY job"
    ))
}

// The binary reads the system's clock, so its sources are recorded for the day the test runs on
// (BAR-21 plan S12). A runtime of the test's own, which the container must be dropped in.
#[tokio::test]
async fn the_rates_jobs_store_the_days_rates_from_sources_recorded_for_the_day() {
    let container = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(container.url()).unwrap())
        .await
        .unwrap();
    let start = OffsetDateTime::now_utc();
    let source = rates_source(start).await;
    let days = days_around(start);
    // The TRM of the recording on each day it covers, so that `fx_pairs` finds the dollar's rate on
    // its day whichever job runs first, the next day's too when it runs after midnight in Bogotá.
    seed_rates(&container, "USD", &days, TRM, "datos_gov_co");
    let trm_url = format!("{}/resource/32sa-8pi3.json", source.url());
    let pairs_url = format!("{}/v6/latest/USD", source.url());
    wait_past_the_rates_slots_to_come();
    let serving = serve(
        container.url(),
        &[
            ("APP_ENV", "staging"),
            ("INGEST_TRM_URL", &trm_url),
            ("INGEST_FX_PAIRS_URL", &pairs_url),
        ],
    );

    let succeeded =
        within_patience(|| rates_jobs_with(&container, "succeeded") == "fx_pairs\nfx_trm");
    let output = serving.binary.terminate(PATIENCE);
    let end = bogota_date(OffsetDateTime::now_utc());

    assert!(
        succeeded,
        "the rates' jobs did not both succeed: {}\n{}",
        rates_runs(&container),
        describe(&output)
    );
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    // `fx_trm` wrote again each day of the period, at its own time.
    let dollar: Vec<String> = days
        .iter()
        .map(|day| format!("{day}|3459.430000|datos_gov_co|t"))
        .collect();
    assert_eq!(
        container.psql(
            "SELECT valid_on, cop_per_unit, source, fetched_at > '2000-01-01T00:00:00Z' \
             FROM barras.fx_rates WHERE currency = 'USD' ORDER BY valid_on"
        ),
        dollar.join("\n")
    );
    // `fx_pairs` crossed the euro and the bolívar on its day: the test's, or the next one when it
    // ran after midnight in Bogotá. Their figures are the in-process tests'.
    let [_, today, _] = days;
    assert_eq!(
        container.psql(&format!(
            "SELECT currency, source, valid_on BETWEEN '{today}' AND '{end}' \
             FROM barras.fx_rates WHERE currency <> 'USD' ORDER BY currency"
        )),
        "EUR|open_er_api|t\nVES|open_er_api|t"
    );
    // The source is dropped as the test ends, the binary stopped: had a job asked for its exchange
    // twice, or not at all, the test fails there.
}

// A runtime of the test's own, which the container must be dropped in.
#[tokio::test]
async fn the_rates_jobs_fail_with_their_sources_unreachable_and_leave_the_rates_as_they_were() {
    let container = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(container.url()).unwrap())
        .await
        .unwrap();
    let [yesterday, _, _] = days_around(OffsetDateTime::now_utc());
    seed_rates(&container, "USD", &[yesterday], TRM, "datos_gov_co");
    seed_rates(
        &container,
        "EUR",
        &[yesterday],
        "3706.390600",
        "open_er_api",
    );
    seed_rates(&container, "VES", &[yesterday], "3.677251", "open_er_api");
    let before = rates(&container);
    // Both sources at closed ports, as `serve` leaves them: no request reaches a recording, so the
    // test may run across a slot. `fx_pairs` meets no TRM of the day, only yesterday's, so it fails
    // before it sends any request.
    let serving = serve(container.url(), &[("APP_ENV", "staging")]);

    // A failed try is tried again, so each job may have failed more than once.
    let failed = within_patience(|| rates_jobs_with(&container, "failed") == "fx_pairs\nfx_trm");
    let output = serving.binary.terminate(PATIENCE);

    assert!(
        failed,
        "the rates' jobs did not both fail: {}\n{}",
        rates_runs(&container),
        describe(&output)
    );
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert_eq!(
        container.psql(
            "SELECT DISTINCT job, error_code FROM barras.ingest_runs \
             WHERE job IN ('fx_trm', 'fx_pairs') AND outcome = 'failed' ORDER BY job"
        ),
        "fx_pairs|TRM_MISSING\nfx_trm|PROVIDER_UNAVAILABLE"
    );
    assert_eq!(rates(&container), before);
}

// The binary reads the system's clock, so the day it writes is the one before the test's, or the
// next when midnight passes in Bogotá meanwhile. A runtime of the test's own, which the container
// must be dropped in.
#[tokio::test]
async fn the_capital_snapshots_of_the_day_before_are_written_at_start() {
    let container = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(container.url()).unwrap())
        .await
        .unwrap();
    container.psql(
        "INSERT INTO barras.users (id, email, role, created_at) \
         VALUES ('01900000-0000-7000-8000-000000000001', 'person@example.com', 'trader', now()); \
         INSERT INTO barras.accounts \
             (id, user_id, name, kind, institution, currency, balance, created_at, updated_at) \
         SELECT uuidv7(), id, 'Ahorros', 'bank', 'nu', 'COP', 1000.50, now(), now() \
         FROM barras.users; \
         INSERT INTO barras.investments \
             (id, user_id, name, class, institution, currency, quantity, value, \
              created_at, updated_at) \
         SELECT uuidv7(), id, 'Bitcoin', 'crypto', 'binance', 'USD', 0, 20, now(), now() \
         FROM barras.users",
    );
    let [first, _, _] = days_around(OffsetDateTime::now_utc());
    let serving = serve(container.url(), &[("APP_ENV", "staging")]);

    let succeeded = within_patience(|| {
        container
            .psql("SELECT DISTINCT outcome FROM barras.ingest_runs WHERE job = 'capital_snapshots'")
            == "succeeded"
    });
    let output = serving.binary.terminate(PATIENCE);
    let [last, _, _] = days_around(OffsetDateTime::now_utc());

    assert!(succeeded, "no run succeeded: {}", describe(&output));
    assert_eq!(output.status.code(), Some(0), "{}", describe(&output));
    assert_eq!(
        container.psql(&format!(
            "SELECT class, currency, amount, day BETWEEN '{first}' AND '{last}' \
             FROM barras.capital_snapshots ORDER BY class"
        )),
        "bank|COP|1000.50|t\ncrypto|USD|20.00|t"
    );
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
    assert_eq!(dependencies.len(), 2, "{dependencies:?}");
    assert_eq!(dependencies[1]["name"], "valkey");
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
    let serving = serve(
        &unreachable_database(),
        &[
            ("APP_ENV", "production"),
            ("INGEST_REVENUECAT_TEST_PURCHASES", "ignored"),
            ("INGEST_EXPO_PUSH_URL", ""),
            ("INGEST_EXPO_ACCESS_TOKEN", ""),
        ],
    );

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
    let first = [
        "billing is off: RevenueCat is not configured",
        "push notifications are off: Expo is not configured",
        "listening",
    ];
    assert_eq!(messages[..3], first, "{messages:?}");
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
fn the_configuration_of_notify_loads_from_the_values_of_env_example() {
    let variables = env_file(repository_file(".env.example"));

    let config = NotifyConfig::from_env(Environment::from_pairs(variables)).unwrap();

    assert_eq!(config.env, AppEnv::Local);
}

/// Every variable the binary reads: serving's, and those of `notify` (BAR-31 plan R3).
fn read_by_this_binary() -> impl Iterator<Item = &'static str> {
    IngestConfig::VARIABLES
        .iter()
        .chain(NotifyConfig::VARIABLES)
        .copied()
}

#[test]
fn every_variable_of_the_configuration_is_in_env_example() {
    let written: Vec<String> = env_file(repository_file(".env.example"))
        .into_iter()
        .map(|(name, _)| name)
        .collect();

    for name in read_by_this_binary() {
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
            read_by_this_binary().any(|read| read == name) || name.starts_with("API_"),
            "{name} is in .env.example, but barras-ingest does not read it, and it is not an \
             API_ variable of barras-api: a variable no binary reads any more"
        );
    }
}
