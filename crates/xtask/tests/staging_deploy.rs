//! `infra/staging/deploy.sh`, the one command the deploy key may run on staging's machine, on a
//! machine that is a temporary folder: git is real, with a repository for GitHub's; docker, flock and
//! sleep are stand-ins, and docker's writes down each call.

#![allow(clippy::unwrap_used, clippy::expect_used)] // integration test crate: every item is test code

mod support;

use std::fs;

use support::Repo;

const SCRIPT: &str = "infra/staging/deploy.sh";

/// Docker as the script sees it. It notes each call, its options that never change left out; it
/// fails the call that `$HOME/fail` names, as `<nth> <words of the call>`; it runs, for each service,
/// the commit it was last brought up at; and a service `$HOME/crashes` names restarts for ever.
const DOCKER: &str = r#"
call="$*"
call="${call/compose --project-directory "$BARRAS_STATE/current" --env-file \/dev\/null --file "$BARRAS_STATE/"/}"
echo "$call" >> "$HOME/calls"
if [ -f "$HOME/fail" ]; then
    read -r nth words < "$HOME/fail"
    if [[ $call == *"$words"* ]] && [ "$(grep -cF -- "$words" "$HOME/calls")" = "$nth" ]; then exit 1; fi
fi
service="${call##* }"
case "$call" in
    *" up "*) echo "$API_SHA" > "$HOME/running-$service" ;;
    *" ps "*) if [ -f "$HOME/running-$service" ]; then echo "$service"; fi ;;
    "inspect --format {{.RestartCount}}"*) echo 0 ;;
    "inspect --format {{.State.Status}}"*)
        if [ -f "$HOME/crashes" ] && [ "$(cat "$HOME/crashes")" = "$service" ]; then echo "restarting 4"; else echo "running 0"; fi ;;
    "inspect --format {{.Config.Image}}"*) echo "registry.test/owner/barras-$service:$(cat "$HOME/running-$service")" ;;
esac
"#;

struct Machine {
    repo: Repo,
}

impl Machine {
    /// A machine as `setup.sh` leaves it, where nothing was deployed yet.
    fn new() -> Machine {
        let repo = Repo::new();
        repo.git(&["checkout", "--quiet", "-b", "develop"]);
        for file in [
            SCRIPT,
            "infra/staging/compose.yaml",
            "infra/staging/caddy/Caddyfile",
            "infra/staging/sql/roles.sql",
        ] {
            repo.copy_from_workspace(file);
        }
        repo.git(&["add", "."]);
        repo.commit("chore(BAR-1): add staging's files");
        fs::create_dir_all(repo.outside("etc")).unwrap();
        fs::write(
            repo.outside("etc/staging.conf"),
            "API_HOST=api.staging.example.test\nIMAGES=registry.test/owner\n",
        )
        .unwrap();
        fs::create_dir_all(repo.outside("state")).unwrap();
        let clone = repo.outside("state/repository");
        repo.git(&["clone", "--quiet", ".", clone.to_str().unwrap()]);
        repo.stand_in("docker", DOCKER);
        repo.stand_in("flock", "exit 0");
        repo.stand_in("sleep", "exit 0");
        Machine { repo }
    }

    /// A commit on `develop` whose Compose file starts with `line`, a comment.
    fn commit(&self, line: &str) -> String {
        let file = self.repo.path("infra/staging/compose.yaml");
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, format!("{line}\n{text}")).unwrap();
        self.repo.git(&["add", "."]);
        self.repo.commit("chore(BAR-1): change staging")
    }

    fn run(&self, args: &[&str]) -> (Option<i32>, String, String) {
        let etc = self.repo.outside("etc");
        let state = self.repo.outside("state");
        self.repo.script_with(
            SCRIPT,
            args,
            &[("BARRAS_ETC", &etc), ("BARRAS_STATE", &state)],
        )
    }

    /// The calls of docker since the last time this was asked.
    fn calls(&self) -> Vec<String> {
        let file = self.repo.outside("calls");
        let calls = fs::read_to_string(&file).unwrap_or_default();
        fs::write(&file, "").unwrap();
        calls.lines().map(str::to_owned).collect()
    }

    /// Makes the `nth` call from now on that holds `words` fail.
    fn fail(&self, nth: u32, words: &str) {
        self.calls();
        fs::write(self.repo.outside("fail"), format!("{nth} {words}\n")).unwrap();
    }

    /// The first line of the Compose file in use, if there is one.
    fn in_use(&self) -> Option<String> {
        let text = fs::read_to_string(self.repo.outside("state/current/compose.yaml")).ok()?;
        text.lines().next().map(str::to_owned)
    }

    fn deploy(&self, sha: &str) {
        let (code, _, errors) = self.run(&[&format!("deploy {sha}")]);
        assert_eq!(code, Some(0), "{errors}");
    }
}

/// The calls that change something, by what each does.
fn steps(calls: &[String]) -> Vec<&'static str> {
    const STEPS: &[(&str, &str)] = &[
        (" pull ", "pull"),
        (" up --detach postgres valkey", "stores"),
        (" psql ", "roles"),
        (" run ", "migrate"),
        (" up --detach --no-deps ingest", "ingest"),
        (" up --detach --no-deps api", "api"),
        (" up --detach --no-deps caddy", "caddy"),
        (" caddy reload ", "reload"),
    ];
    calls
        .iter()
        .filter_map(|call| STEPS.iter().find(|(words, _)| call.contains(words)))
        .map(|(_, step)| *step)
        .collect()
}

#[test]
fn anything_but_a_command_and_a_full_sha_is_refused_before_any_call() {
    let machine = Machine::new();
    let sha = machine.commit("# one");
    let refused = [
        String::new(),
        "deploy".to_owned(),
        sha.clone(),
        format!("migrate {sha}"),
        format!("deploy {}", &sha[..39]),
        format!("deploy {sha}0"),
        format!("deploy {}", "A".repeat(40)),
        format!("deploy  {sha}"),
        format!(" deploy {sha}"),
        format!("deploy {sha} "),
        format!("deploy {sha}; id"),
        format!("deploy {sha}\nid"),
        format!("id\ndeploy {sha}"),
        "deploy develop".to_owned(),
    ];
    for request in &refused {
        let (code, _, errors) = machine.run(&[request]);
        assert_eq!(code, Some(2), "{request:?}: {errors}");
    }
    assert_eq!(machine.run(&[]).0, Some(2));
    assert_eq!(machine.run(&["deploy", &sha]).0, Some(2));
    assert_eq!(machine.calls(), Vec::<String>::new());
    assert!(!machine.repo.outside("state/lock").exists());
}

#[test]
fn a_commit_that_is_not_on_develop_is_refused_before_any_call() {
    let machine = Machine::new();
    machine.repo.git(&["checkout", "--quiet", "-b", "other"]);
    let elsewhere = machine.commit("# elsewhere");
    machine.repo.git(&["checkout", "--quiet", "develop"]);
    for sha in [elsewhere, "0".repeat(40)] {
        for command in ["deploy", "rollback"] {
            let (code, _, errors) = machine.run(&[&format!("{command} {sha}")]);
            assert_eq!(code, Some(1));
            assert!(errors.contains("is not a commit of develop"), "{errors}");
        }
    }
    assert_eq!(machine.calls(), Vec::<String>::new());
}

#[test]
fn a_deploy_goes_in_order_takes_the_commits_files_and_says_what_runs() {
    let machine = Machine::new();
    let sha = machine.commit("# one");
    let (code, output, errors) = machine.run(&[&format!("deploy {sha}")]);
    assert_eq!(code, Some(0), "{errors}");
    assert_eq!(
        steps(&machine.calls()),
        [
            "pull", "stores", "roles", "migrate", "roles", "ingest", "api", "caddy", "reload"
        ]
    );
    assert_eq!(output, format!("ingest {sha}\napi {sha}\n"));
    assert_eq!(machine.in_use().as_deref(), Some("# one"));
}

#[test]
fn a_deploy_that_fails_before_its_services_leaves_what_ran() {
    for (nth, words, last) in [
        (1, " pull ", "pull"),
        (1, " psql ", "roles"),
        (1, " run ", "migrate"),
        (2, " psql ", "roles"),
    ] {
        let machine = Machine::new();
        machine.deploy(&machine.commit("# one"));
        let next = machine.commit("# two");
        machine.fail(nth, words);
        let (code, output, _) = machine.run(&[&format!("deploy {next}")]);
        assert_ne!(code, Some(0), "{words}");
        assert_eq!(output, "", "{words}");
        let calls = machine.calls();
        assert_eq!(steps(&calls).last(), Some(&last), "{words}");
        assert_eq!(machine.in_use().as_deref(), Some("# one"), "{words}");
    }
}

#[test]
fn a_service_that_does_not_stay_up_fails_the_deploy() {
    for service in ["valkey", "ingest", "api", "caddy"] {
        let machine = Machine::new();
        let sha = machine.commit("# one");
        fs::write(machine.repo.outside("crashes"), service).unwrap();
        let (code, output, errors) = machine.run(&[&format!("deploy {sha}")]);
        assert_eq!(code, Some(1));
        assert_eq!(output, "");
        assert!(
            errors.contains(&format!("{service} does not stay up")),
            "{errors}"
        );
    }
}

#[test]
fn a_rollback_swaps_the_images_alone() {
    let machine = Machine::new();
    let first = machine.commit("# one");
    machine.deploy(&first);
    machine.deploy(&machine.commit("# two"));
    machine.calls();
    let (code, output, errors) = machine.run(&[&format!("rollback {first}")]);
    assert_eq!(code, Some(0), "{errors}");
    assert_eq!(steps(&machine.calls()), ["pull", "ingest", "api"]);
    assert_eq!(output, format!("ingest {first}\napi {first}\n"));
    assert_eq!(machine.in_use().as_deref(), Some("# two"));
}

#[test]
fn a_rollback_needs_a_deploy_before_it() {
    let machine = Machine::new();
    let sha = machine.commit("# one");
    let (code, _, errors) = machine.run(&[&format!("rollback {sha}")]);
    assert_eq!(code, Some(1));
    assert!(errors.contains("nothing was ever deployed"), "{errors}");
    assert_eq!(steps(&machine.calls()), Vec::<&str>::new());
}

#[test]
fn a_run_while_another_holds_the_lock_is_refused() {
    let machine = Machine::new();
    let sha = machine.commit("# one");
    machine.repo.stand_in("flock", "exit 1");
    let (code, _, errors) = machine.run(&[&format!("deploy {sha}")]);
    assert_eq!(code, Some(1));
    assert!(
        errors.contains("another deploy or rollback is running"),
        "{errors}"
    );
    assert_eq!(machine.calls(), Vec::<String>::new());
}
