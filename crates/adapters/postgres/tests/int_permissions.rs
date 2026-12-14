//! The permission catalog in Postgres against the kernel's, its authority (ADR-0010): after every
//! migration, the roles, the permissions and the grants of the tables are exactly the code's.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::collections::BTreeSet;
use std::fmt::Debug;

use barras_adapter_postgres::{DatabaseUrl, migrate};
use barras_kernel::{Permission, Role};
use barras_testkit::PostgresContainer;
use sqlx::{Connection, PgConnection};

/// What `table` holds and the kernel lacks, then what the kernel holds and `table` lacks, one
/// line each; none when the two are equal.
fn differences<T: Ord + Debug>(
    table: &str,
    kernel: &BTreeSet<T>,
    rows: &BTreeSet<T>,
) -> Vec<String> {
    let mut problems = Vec::new();
    for extra in rows.difference(kernel) {
        problems.push(format!("{table} holds {extra:?}, which the kernel lacks"));
    }
    for missing in kernel.difference(rows) {
        problems.push(format!("{table} lacks {missing:?}, which the kernel holds"));
    }
    problems
}

#[tokio::test]
async fn every_migration_leaves_the_kernels_roles_permissions_and_grants() {
    let container = PostgresContainer::start().await;
    migrate(&DatabaseUrl::parse(container.url()).unwrap())
        .await
        .unwrap();
    let mut connection = PgConnection::connect(container.url()).await.unwrap();

    let roles: BTreeSet<String> = sqlx::query_scalar("SELECT name FROM barras.roles")
        .fetch_all(&mut connection)
        .await
        .unwrap()
        .into_iter()
        .collect();
    let permissions: BTreeSet<String> = sqlx::query_scalar("SELECT name FROM barras.permissions")
        .fetch_all(&mut connection)
        .await
        .unwrap()
        .into_iter()
        .collect();
    let grants: BTreeSet<(String, String)> =
        sqlx::query_as("SELECT role, permission FROM barras.role_permissions")
            .fetch_all(&mut connection)
            .await
            .unwrap()
            .into_iter()
            .collect();

    let kernel_roles = Role::ALL
        .iter()
        .map(|role| role.code().to_owned())
        .collect();
    let kernel_permissions = Permission::ALL
        .iter()
        .map(|permission| permission.code().to_owned())
        .collect();
    let kernel_grants = Role::ALL
        .iter()
        .flat_map(|role| {
            role.permissions()
                .iter()
                .map(|permission| (role.code().to_owned(), permission.code().to_owned()))
        })
        .collect();
    let mut problems = differences("barras.roles", &kernel_roles, &roles);
    problems.extend(differences(
        "barras.permissions",
        &kernel_permissions,
        &permissions,
    ));
    problems.extend(differences(
        "barras.role_permissions",
        &kernel_grants,
        &grants,
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
