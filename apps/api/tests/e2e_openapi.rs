//! The contract `barras-api` publishes (spec §7, §8.1): every operation of its OpenAPI document
//! carries the metadata of spec §7.2; the committed `openapi.json` is the document the code
//! generates, byte for byte; `.env.example` holds a configuration the binary accepts, to serve
//! and to run each database command.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

use std::fs;

use barras_adapter_http::metadata_problems;
use barras_adapter_postgres::{DatabaseUrl, Pools};
use barras_api::{
    ApiConfig, Dependencies, LocalDatabaseConfig, MigrateConfig, build_app, openapi_json,
};
use barras_bootstrap::{AppEnv, Environment, LogLevel};
use barras_testkit::{closed_port, env_file, repository_file};

#[test]
fn every_operation_of_the_document_has_the_metadata_of_the_contract() {
    let app = build_app(Dependencies::offline().unwrap()).unwrap();

    assert_eq!(
        metadata_problems(app.http().openapi()),
        Vec::<String>::new()
    );
}

#[test]
fn the_committed_openapi_json_is_the_document_the_code_generates() {
    let committed = fs::read_to_string(repository_file("openapi.json")).unwrap();

    let generated = openapi_json().unwrap();

    assert!(
        committed == generated,
        "openapi.json is stale: run `just openapi`"
    );
}

/// The URL `url` names, at `port` of the same host instead of its own.
fn at_port(url: &str, port: u16) -> DatabaseUrl {
    let (server, database) = url.rsplit_once('/').unwrap();
    let (host, _) = server.rsplit_once(':').unwrap();
    DatabaseUrl::parse(&format!("{host}:{port}/{database}")).unwrap()
}

// A runtime, since each pool starts a task on it; neither opens a connection.
#[tokio::test]
async fn the_configuration_loads_from_the_values_of_env_example() {
    let variables = env_file(repository_file(".env.example"));
    let value = |name: &str| {
        let (_, value) = variables
            .iter()
            .find(|(written, _)| written == name)
            .unwrap();
        value.clone()
    };

    let config = ApiConfig::from_env(Environment::from_pairs(variables.clone())).unwrap();

    assert_eq!(config.env, AppEnv::Local);
    assert_eq!(config.log_level, LogLevel::Info);
    assert_eq!(config.bind_addr, "127.0.0.1:8080".parse().unwrap());
    assert_eq!(config.internal_bind_addr, "127.0.0.1:9080".parse().unwrap());
    assert_eq!(config.database_pool_size.get(), 10);
    // A developer machine has no replica: the read URL is the primary's, so one pool serves both.
    // Asserted on the values as written, since both are then moved to the same closed port.
    assert_eq!(value("API_DATABASE_READ_URL"), value("API_DATABASE_URL"));
    // The pools are built at a port where nothing listens, rather than at the local database
    // that the file names, though they open no connection until one is needed.
    let closed = closed_port();
    let pools = Pools::new(
        "barras-api",
        &at_port(&value("API_DATABASE_URL"), closed),
        &at_port(&value("API_DATABASE_READ_URL"), closed),
        config.database_pool_size,
    );
    assert!(pools.read_is_primary());
}

#[test]
fn each_database_command_loads_its_configuration_from_the_values_of_env_example() {
    let variables = || Environment::from_pairs(env_file(repository_file(".env.example")));

    MigrateConfig::from_env(variables()).unwrap();
    let local = LocalDatabaseConfig::from_env(variables()).unwrap();

    assert_eq!(local.env, AppEnv::Local);
}

#[test]
fn every_variable_of_the_configuration_is_in_env_example() {
    let written: Vec<String> = env_file(repository_file(".env.example"))
        .into_iter()
        .map(|(name, _)| name)
        .collect();

    for name in ApiConfig::VARIABLES {
        assert!(
            written.iter().any(|written| written == name),
            "{name} is not in .env.example"
        );
    }
}

#[test]
fn every_variable_in_env_example_is_read_by_this_binary_or_belongs_to_the_ingestor() {
    for (name, _) in env_file(repository_file(".env.example")) {
        assert!(
            ApiConfig::VARIABLES.contains(&name.as_str()) || name.starts_with("INGEST_"),
            "{name} is in .env.example, but barras-api does not read it, and it is not an \
             INGEST_ variable of barras-ingest: a variable no binary reads any more"
        );
    }
}
