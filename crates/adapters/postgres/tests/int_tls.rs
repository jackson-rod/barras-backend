//! Postgres over TLS against a real server, in a container of each test's own that serves TLS
//! alone, with a certificate of the test's own authority: the pools, `migrate` and the jobs'
//! locks verify the server against the URL's root, refuse a server they cannot verify in a
//! sentence of the fixed set, and connect without TLS when the URL says nothing of it, which such
//! a server refuses.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::io;
use std::num::NonZeroU32;

use barras_adapter_postgres::{
    DatabaseUnavailable, DatabaseUrl, JobLocks, MigrateError, Pools, migrate,
};
use barras_testkit::{PostgresContainer, TestAuthority};

/// How a test's connections name themselves.
const APPLICATION: &str = "barras-api";

/// A job's name, for its lock.
const JOB: &str = "verified_job";

fn authority() -> TestAuthority {
    TestAuthority::new(env!("CARGO_TARGET_TMPDIR"))
}

/// Pools whose two roles share one pool on `url`.
fn pools_for(url: &str) -> Pools {
    let url = DatabaseUrl::parse(url).unwrap();
    Pools::new(APPLICATION, &url, &url, NonZeroU32::new(2).unwrap())
}

/// What the readiness check of the primary pool and `migrate` say of the server at `url`, which
/// both must refuse before a statement runs.
async fn refusals_of(url: &str) -> [DatabaseUnavailable; 2] {
    let probe = pools_for(url).check_primary().await.unwrap_err();
    let migration = match migrate(&DatabaseUrl::parse(url).unwrap()).await {
        Err(MigrateError::Unavailable(unavailable)) => Some(unavailable),
        _ => None,
    }
    .expect("migrate is refused a connection");
    [probe, migration]
}

/// sqlx's rustls stream hands a refused certificate back as an I/O error of kind `InvalidData`,
/// whose own text is rustls's: the sentence keeps the kind alone.
fn assert_is_the_refused_handshake(refusal: &DatabaseUnavailable) {
    assert_eq!(
        refusal,
        &DatabaseUnavailable::ConnectionFailed(io::ErrorKind::InvalidData)
    );
    assert_eq!(refusal.to_string(), "the connection failed: invalid data");
}

#[tokio::test]
async fn a_pool_verifies_the_server_and_its_session_uses_tls() {
    let authority = authority();
    let container = PostgresContainer::start_tls(&authority.server_certificate()).await;
    let pools = pools_for(&container.verified_url(&authority));

    pools.check_primary().await.unwrap();
    let ssl: bool = sqlx::query_scalar("SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()")
        .fetch_one(pools.primary())
        .await
        .unwrap();

    assert!(ssl);
}

#[tokio::test]
async fn migrate_verifies_the_server_and_applies_the_migrations_over_tls() {
    let authority = authority();
    let container = PostgresContainer::start_tls(&authority.server_certificate()).await;

    let applied = migrate(&DatabaseUrl::parse(&container.verified_url(&authority)).unwrap())
        .await
        .unwrap();

    // The server lets in TCP over TLS alone, so the migrations came that way.
    assert!(!applied.is_empty());
    assert_eq!(
        container.psql("SELECT to_regclass('barras.ingest_runs') IS NOT NULL"),
        "t"
    );
}

#[tokio::test]
async fn a_jobs_lock_is_taken_on_a_session_that_uses_tls() {
    let authority = authority();
    let container = PostgresContainer::start_tls(&authority.server_certificate()).await;
    let pools = pools_for(&container.verified_url(&authority));
    let locks = JobLocks::new(&pools);

    let lock = locks.try_lock(JOB).await.unwrap().unwrap();

    // The lock's connection is detached from the pool, so its session is read from the server.
    assert_eq!(
        container.psql(
            "SELECT s.ssl FROM pg_locks l JOIN pg_stat_ssl s USING (pid) \
             WHERE l.locktype = 'advisory' AND l.granted"
        ),
        "t"
    );
    lock.release().await.unwrap();
}

#[tokio::test]
async fn a_server_that_another_authority_signed_is_refused_in_a_sentence_of_the_set() {
    let (ours, theirs) = (authority(), authority());
    let container = PostgresContainer::start_tls(&theirs.server_certificate()).await;

    for refusal in refusals_of(&container.verified_url(&ours)).await {
        assert_is_the_refused_handshake(&refusal);
    }
}

#[tokio::test]
async fn a_server_whose_certificate_names_another_host_is_refused_in_a_sentence_of_the_set() {
    let authority = authority();
    let certificate = authority.server_certificate_for("db.example");
    let container = PostgresContainer::start_tls(&certificate).await;

    for refusal in refusals_of(&container.verified_url(&authority)).await {
        assert_is_the_refused_handshake(&refusal);
    }
}

#[tokio::test]
async fn a_url_without_tls_connects_in_plaintext_which_the_server_refuses() {
    let authority = authority();
    let container = PostgresContainer::start_tls(&authority.server_certificate()).await;

    // `no pg_hba.conf entry`: the server's rules let in no connection without TLS.
    for refusal in refusals_of(container.url()).await {
        assert_eq!(
            refusal,
            DatabaseUnavailable::Refused {
                sqlstate: Some("28000".to_owned())
            }
        );
    }
}
