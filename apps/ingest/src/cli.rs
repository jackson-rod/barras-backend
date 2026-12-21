//! The command line of `barras-ingest`. With no argument it runs, configured by the
//! environment; `notify <user id> <kind>` sends a person a test notification, configured by its
//! own variables and starting no logs; any other is answered with the usage.

use std::process::ExitCode;

use barras_bootstrap::{Environment, build_runtime, report_failure, report_usage, with_sources};

use crate::notify::{NotifyRequest, notify};
use crate::{IngestConfig, RunError, run};

const USAGE: &str = "\
usage: barras-ingest                           run the ingestor, configured by the environment
       barras-ingest notify <user id> <kind>   send the person a test notification of the kind";

/// What the arguments ask for.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Serve,
    Notify(NotifyRequest),
    Usage,
}

impl Command {
    fn parse(args: &[String]) -> Self {
        match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [] => Self::Serve,
            ["notify", user, kind] => {
                NotifyRequest::parse(user, kind).map_or(Self::Usage, Self::Notify)
            }
            _ => Self::Usage,
        }
    }
}

/// Does what `args`, the arguments after the binary's name, ask for, and returns the exit status.
pub fn main_with_args(args: &[String]) -> ExitCode {
    match Command::parse(args) {
        Command::Serve => serve(),
        Command::Notify(request) => notify(request),
        Command::Usage => report_usage(&USAGE),
    }
}

/// Reads the configuration, then serves until SIGTERM or Ctrl-C. A configuration with a
/// problem stops it before the runtime starts, and so before any socket is opened.
fn serve() -> ExitCode {
    let config = match IngestConfig::from_env(Environment::from_process()) {
        Ok(config) => config,
        Err(error) => return report_failure(&error),
    };
    let runtime = match build_runtime() {
        Ok(runtime) => runtime,
        Err(error) => return report_failure(&with_sources(&error)),
    };
    match runtime.block_on(run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        // The logs are what failed, so standard error is the only place left to say so.
        Err(error @ RunError::Logs(_)) => report_failure(&with_sources(&error)),
        Err(error) => {
            tracing::error!(error = %with_sources(&error), "barras-ingest stopped on a failure");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERSON: &str = "01900000-0000-7000-8000-000000000001";

    fn parse(args: &[&str]) -> Command {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        Command::parse(&args)
    }

    #[test]
    fn no_argument_serves() {
        assert_eq!(parse(&[]), Command::Serve);
    }

    #[test]
    fn notify_with_a_user_and_a_kind_sends_a_notification() {
        assert_eq!(
            parse(&["notify", PERSON, "goals"]),
            Command::Notify(NotifyRequest::parse(PERSON, "goals").unwrap())
        );
    }

    #[test]
    fn notify_with_a_bad_user_a_bad_kind_or_another_count_is_answered_with_the_usage() {
        for args in [
            &["notify", "someone", "goals"][..],
            &["notify", PERSON, "weather"],
            &["notify", PERSON],
            &["notify"],
            &["notify", PERSON, "goals", "again"],
            &["notify", "goals", PERSON],
            &["--help"],
        ] {
            assert_eq!(parse(args), Command::Usage, "{args:?}");
        }
    }

    #[test]
    fn the_usage_names_both_commands() {
        assert!(USAGE.starts_with("usage: barras-ingest "));
        assert!(USAGE.contains("barras-ingest notify <user id> <kind>"));
    }
}
