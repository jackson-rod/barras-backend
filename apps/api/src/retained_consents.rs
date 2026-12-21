//! `barras-api retained-consents` (BAR-112 plan S10): what is kept of the consents of the
//! accounts deleted under an address, the proof of consent the law asks to keep after the account
//! is gone (Ley 1581, art. 9).
//!
//! It reads `APP_ENV`, `API_DATABASE_URL` and `API_RETENTION_KEY` alone, and the address from
//! one line of its standard input, never its command line, where the shell's history and the
//! process list would keep it. It prints each account deleted under the address, `deleted <time>`,
//! then each consent that account had accepted, `  <version> accepted <time>`, the times in
//! RFC 3339; with none, `nothing is kept for this address`. Why it stopped goes to standard error
//! in a sentence that never quotes the address. Like the database commands, it starts no logs.

use std::io::{self, BufRead};
use std::num::NonZeroU32;
use std::process::ExitCode;
use std::sync::Arc;

use barras_adapter_crypto::RetentionDigests;
use barras_adapter_postgres::{DeletionRepository, Pools};
use barras_bootstrap::{Environment, report_failure, with_sources};
use barras_identity::application::FindRetainedConsents;
use barras_identity::domain::email_address::EmailAddress;
use barras_identity::ports::RetainedProof;

use crate::config::RetainedConsentsConfig;
use crate::database_commands::run;
use crate::deletion_trail::rfc3339;

/// Far more than an address holds (254 characters), so that the one line read is bounded.
const MOST_READ: u64 = 1024;

/// What the command answers for an address it cannot read as one. It never quotes the line,
/// which may be anything the operator pasted.
const NOT_AN_ADDRESS: &str = "the line read from standard input is not a valid email address";

/// What it prints when no deletion is recorded under the address.
const NOTHING_KEPT: &str = "nothing is kept for this address";

/// `barras-api retained-consents`: finds what is kept under the address of the first line of
/// standard input.
pub(crate) fn retained_consents() -> ExitCode {
    let config = match RetainedConsentsConfig::from_env(Environment::from_process()) {
        Ok(config) => config,
        Err(error) => return report_failure(&error),
    };
    let address = match read_address(io::stdin().lock()) {
        Ok(address) => address,
        Err(refused) => return report_failure(&refused),
    };
    run(async move {
        let url = config.database_url.expose().get();
        // One connection at most: one query, then the command ends.
        let pools = Pools::new("barras-api", url, url, NonZeroU32::MIN);
        let find = FindRetainedConsents {
            retention: Arc::new(RetentionDigests::new(
                config.retention_key.into_exposed().into_inner(),
            )),
            deletions: Arc::new(DeletionRepository::new(&pools)),
        };
        match find.execute(&address).await {
            Ok(proofs) => (proof_lines(&proofs), Ok(())),
            Err(error) => (Vec::new(), Err(with_sources(&error))),
        }
    })
}

/// The address on the first line of `input`, white space around it left out; or why there is
/// none, in a sentence that never quotes what was read.
fn read_address(input: impl BufRead) -> Result<EmailAddress, String> {
    let mut line = String::new();
    match input.take(MOST_READ).read_line(&mut line) {
        Ok(_) => EmailAddress::parse(&line).map_err(|_| NOT_AN_ADDRESS.to_owned()),
        // Bytes that are not UTF-8 are no address either.
        Err(error) if error.kind() == io::ErrorKind::InvalidData => Err(NOT_AN_ADDRESS.to_owned()),
        Err(error) => Err(format!("standard input could not be read: {error}")),
    }
}

/// Each account deleted, the oldest first, each followed by the consents it had accepted, or the
/// one line that says nothing is kept.
fn proof_lines(proofs: &[RetainedProof]) -> Vec<String> {
    if proofs.is_empty() {
        return vec![NOTHING_KEPT.to_owned()];
    }
    proofs
        .iter()
        .flat_map(|proof| {
            std::iter::once(format!("deleted {}", rfc3339(proof.deleted_at))).chain(
                proof.consents.iter().map(|consent| {
                    format!(
                        "  {} accepted {}",
                        consent.version.as_str(),
                        rfc3339(consent.accepted_at)
                    )
                }),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use barras_identity::domain::consent::ConsentVersion;
    use barras_identity::ports::RetainedConsent;
    use time::{Duration, OffsetDateTime};

    use super::*;

    fn at(unix_seconds: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(unix_seconds).unwrap()
    }

    fn consent(version: &str, accepted_at: OffsetDateTime) -> RetainedConsent {
        RetainedConsent {
            version: ConsentVersion::parse(version).unwrap(),
            accepted_at,
        }
    }

    #[test]
    fn each_account_deleted_is_a_line_followed_by_its_consents_in_order() {
        let proofs = [
            RetainedProof {
                // 2026-03-01T10:00:00Z
                deleted_at: at(1772359200),
                consents: vec![
                    consent("draft-1", at(1735787045)),
                    consent("v2", at(1748736000)),
                ],
            },
            RetainedProof {
                deleted_at: at(1796083199) + Duration::milliseconds(500),
                consents: Vec::new(),
            },
        ];

        assert_eq!(
            proof_lines(&proofs),
            [
                "deleted 2026-03-01T10:00:00Z",
                "  draft-1 accepted 2025-01-02T03:04:05Z",
                "  v2 accepted 2025-06-01T00:00:00Z",
                "deleted 2026-11-30T23:59:59.5Z",
            ]
        );
    }

    #[test]
    fn with_no_account_deleted_the_one_line_says_nothing_is_kept() {
        assert_eq!(proof_lines(&[]), [NOTHING_KEPT]);
    }

    #[test]
    fn the_address_is_the_first_line_trimmed_whatever_follows() {
        let address = read_address(&b"  Ana@Barras.test \nluis@barras.test\n"[..]).unwrap();

        assert_eq!(address, EmailAddress::parse("ana@barras.test").unwrap());
    }

    #[test]
    fn a_line_that_is_no_address_is_refused_without_being_quoted() {
        for input in [
            &b"ana.lopez-at-barras.test\n"[..],
            b"",
            b"\n",
            b"ana@barras.test \xff\n",
            b"ana@barras\n",
        ] {
            let refused = read_address(input).unwrap_err();

            assert_eq!(refused, NOT_AN_ADDRESS, "{input:?}");
        }
    }

    #[test]
    fn a_line_longer_than_any_address_is_refused() {
        let long = format!("{}@barras.test", "a".repeat(2000));

        assert_eq!(read_address(long.as_bytes()).unwrap_err(), NOT_AN_ADDRESS);
    }

    #[test]
    fn an_input_that_cannot_be_read_says_so() {
        struct Broken;

        impl io::Read for Broken {
            fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }
        }

        let refused = read_address(io::BufReader::new(Broken)).unwrap_err();

        assert!(
            refused.starts_with("standard input could not be read: "),
            "{refused}"
        );
    }
}
