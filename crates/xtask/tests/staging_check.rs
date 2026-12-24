//! `infra/check.sh`, what `just infra-check` runs, on copies of the files it reads. Docker is a
//! stand-in that always succeeds, so what these tests see refused, the script refuses by itself.

#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::fs;

use support::Repo;

const STAGING: &str = "infra/staging/compose.yaml";
/// In two pieces, as in the script: `infra/` is what the check searches, but a reader greps for it.
const MARKER: &str = concat!("cluster", "_name");

/// A repository holding the files the check reads, as this one has them.
fn repository() -> Repo {
    let repo = Repo::new();
    for file in [
        "compose.yaml",
        "infra/check.sh",
        STAGING,
        "infra/staging/caddy/Caddyfile",
    ] {
        repo.copy_from_workspace(file);
    }
    repo.stand_in("docker", "exit 0");
    repo
}

/// The check on a copy whose staging file has `change` made to the image's line of `service`: its
/// exit code and its errors.
fn check_with(service: &str, change: fn(&str) -> String) -> (Option<i32>, String) {
    let repo = repository();
    let text = fs::read_to_string(repo.path(STAGING)).unwrap();
    let (_, after) = text.split_once(&format!("\n  {service}:\n")).unwrap();
    let image = after
        .lines()
        .find(|line| line.trim_start().starts_with("image: "))
        .unwrap();
    fs::write(repo.path(STAGING), text.replacen(image, &change(image), 1)).unwrap();
    repo.script("infra/check.sh", &[])
}

#[test]
fn the_repositorys_own_files_pass() {
    let (code, errors) = repository().script("infra/check.sh", &[]);
    assert_eq!(code, Some(0), "{errors}");
}

/// An error's DETAIL quotes the values of the row it is about, such as the name of a category that
/// is taken, and personal data never reaches a log.
#[test]
fn staging_s_postgres_logs_no_detail_of_an_error() {
    let text = fs::read_to_string(repository().path(STAGING)).unwrap();
    let (_, after) = text.split_once("\n  postgres:\n").unwrap();
    let service = after.split("\n\n").next().unwrap();
    let command = service
        .lines()
        .find(|line| line.trim_start().starts_with("command: "));
    assert_eq!(
        command.map(str::trim),
        Some(r#"command: ["postgres", "-c", "log_error_verbosity=terse"]"#)
    );
}

#[test]
fn a_file_of_infra_that_names_the_local_postgres_setting_is_refused() {
    let repo = repository();
    fs::write(
        repo.path("infra/staging/notes.md"),
        format!("{MARKER}=barras-local\n"),
    )
    .unwrap();
    let (code, errors) = repo.script("infra/check.sh", &[]);
    assert_eq!(code, Some(1));
    assert!(errors.contains("marks the local Postgres"), "{errors}");
}

#[test]
fn an_image_that_the_tests_do_not_run_is_refused_by_its_services_name() {
    let another_tag: fn(&str) -> String = |image| image.replacen('@', "-other@", 1);
    let another_digest: fn(&str) -> String = |image| format!("{image}0");
    let no_image: fn(&str) -> String = |image| image.replacen("image:", "# image:", 1);
    for service in ["postgres", "valkey"] {
        for change in [another_tag, another_digest, no_image] {
            let (code, errors) = check_with(service, change);
            assert_eq!(code, Some(1), "{errors}");
            assert!(errors.starts_with(&format!("{service}: ")), "{errors}");
        }
    }
}
