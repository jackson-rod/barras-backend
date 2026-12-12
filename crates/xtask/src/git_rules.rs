//! Branch-name and commit-message rules, checked by git hooks and CI.

use regex::Regex;

const TYPES: &str = "feat|fix|refactor|perf|test|docs|chore|ci|build";
const MAX_BRANCH_LEN: usize = 50;
const MAX_SUBJECT_LEN: usize = 100;

fn matches(pattern: &str, text: &str) -> Result<bool, String> {
    compiled(pattern).map(|re| re.is_match(text))
}

fn compiled(pattern: &str) -> Result<Regex, String> {
    // Built per call: the checks run once per process, and a bad pattern then
    // surfaces as an error instead of a panic.
    Regex::new(pattern).map_err(|e| format!("internal error: invalid pattern {pattern:?}: {e}"))
}

/// Accepts `main`, `develop` and `type/BAR-<n>-short-slug` of at most 50 characters.
pub fn check_branch_name(name: &str) -> Result<(), String> {
    if name == "main" || name == "develop" {
        return Ok(());
    }
    // Refused, not passed as a detached `HEAD` is: CI passes the branch's name, and a
    // remote can hold a branch named `HEAD`, which passing it would let through.
    if name == "HEAD" {
        return Err(
            "branch name rule: \"HEAD\" names no branch; give the branch's name, or no name to check the current branch"
                .to_owned(),
        );
    }
    let length = name.chars().count();
    if length > MAX_BRANCH_LEN {
        return Err(format!(
            "branch name rule: at most {MAX_BRANCH_LEN} characters, got {length}: {name:?}"
        ));
    }
    let pattern = format!("^({TYPES})/BAR-[0-9]+-[a-z0-9]+(-[a-z0-9]+)*$");
    if matches(&pattern, name)? {
        Ok(())
    } else {
        Err(format!(
            "branch name rule: expected type/BAR-<n>-short-slug with type one of {}, got {name:?}",
            TYPES.replace('|', ", ")
        ))
    }
}

/// `None` for a detached `HEAD`, otherwise the trimmed branch name.
pub fn branch_to_check(raw: &str) -> Option<&str> {
    let name = raw.trim();
    (name != "HEAD").then_some(name)
}

/// Checks a commit message file as git hands it to the `commit-msg` hook. The rules read
/// the message without its comment lines and git's scissors diff, which git drops when it
/// cleans the message up. The skip-CI markers read the whole file: `git commit -m` keeps
/// a line that starts with `#`, the scissors line and all after it, and nothing in the file
/// tells that from a `git commit -v` diff. A marker kept would stop CI from running at all,
/// so `git commit -v` fails when its diff shows one.
pub fn check_commit_file(raw: &str) -> Result<(), String> {
    check_commit_message(&strip_git_noise(raw))?;
    check_skip_markers(raw)
}

/// Removes what git adds to a commit message file: CRLF, comment lines and the scissors diff.
fn strip_git_noise(raw: &str) -> String {
    let normalised = raw.replace("\r\n", "\n");
    let kept: Vec<&str> = normalised
        .lines()
        // Only git's scissors line cuts; ">8" in ordinary text must not hide the trailers after it.
        .take_while(|line| !(line.starts_with('#') && line.contains(">8")))
        .filter(|line| !line.starts_with('#'))
        .collect();
    let mut text = kept.join("\n");
    text.truncate(text.trim_end().len());
    text.push('\n');
    text
}

/// Checks the subject format, and rejects AI attribution and the markers that skip CI
/// anywhere in the message.
pub fn check_commit_message(message: &str) -> Result<(), String> {
    check_subject(first_line(message))?;
    check_text(message)
}

/// Checks a pull request's title, on the first line, and its description. A squash merge
/// makes the title the subject of a commit that git did not write, so the title takes no
/// merge or revert exemption.
pub fn check_pr_text(text: &str) -> Result<(), String> {
    check_subject_format(first_line(text))?;
    check_text(text)
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

/// The rules that hold over the whole text, whoever wrote its first line.
fn check_text(text: &str) -> Result<(), String> {
    check_attribution(text)?;
    check_skip_markers(text)
}

/// The markers that make GitHub start no workflow run: the five bracketed ones, and the
/// skip-checks trailer. A run that never starts never fails, so no check would see the
/// change, and a squash merge carries the title and may carry the description onto
/// develop. GitHub does not document its matching to the letter, so case and the spaces
/// inside are ignored, and the trailer counts anywhere.
const SKIP_MARKERS: &str = concat!(
    r"(?i)\[\s*(skip\s+ci|ci\s+skip|no\s+ci|skip\s+actions|actions\s+skip)\s*\]",
    r"|skip-checks\s*:\s*true",
);

fn check_skip_markers(message: &str) -> Result<(), String> {
    let found = compiled(SKIP_MARKERS)?.find(message);
    match found {
        Some(marker) => Err(format!(
            "no skip-CI marker rule: GitHub starts no CI run for a message that holds {:?}; remove it",
            marker.as_str()
        )),
        None => Ok(()),
    }
}

/// The merge and revert subjects that git and GitHub write themselves. Only these skip the
/// subject rule, so "Merge the two config loaders" cannot pass as one.
const GENERATED_SUBJECT: &str = concat!(
    r"^(Merge pull request #[0-9]+ from \S.*",
    r"|Merge (branch|remote-tracking branch|tag) '[^']+'.*",
    r"|Merge [0-9a-f]{4,40} into [0-9a-f]{4,40}",
    r#"|Revert ".+".*)$"#,
);

fn check_subject(subject: &str) -> Result<(), String> {
    if matches(GENERATED_SUBJECT, subject)? {
        return Ok(());
    }
    check_subject_format(subject)
}

fn check_subject_format(subject: &str) -> Result<(), String> {
    let length = subject.chars().count();
    if length > MAX_SUBJECT_LEN {
        return Err(format!(
            "commit subject rule: at most {MAX_SUBJECT_LEN} characters, got {length}: {subject:?}"
        ));
    }
    let pattern = format!(r"^({TYPES})\(BAR-[0-9]+\): [a-z].*$");
    if matches(&pattern, subject)? {
        Ok(())
    } else {
        Err(format!(
            "commit subject rule: expected type(BAR-<n>): description starting in lower case, got {subject:?}"
        ))
    }
}

/// Lower case. A person whose name is one of these, as a whole word, is refused too; that
/// cost is accepted.
const AI_NAMES: &[&str] = &[
    "claude",
    "anthropic",
    "copilot",
    "cursor",
    "codex",
    "chatgpt",
    "openai",
    "gemini",
    "devin",
];
/// Matched against a lower-cased line from its first letter, so a quote's `>`, a list mark
/// or an emoji before the key hides nothing, and a list mark that is one letter or a roman
/// numeral, as in `a)` or `iv.`, may stand before it too. The words of a key may be joined
/// by any dash, an underscore or a space, and a space may stand before the colon, plain or
/// fullwidth: a reader takes each of these for a trailer, whether or not a tool parses it
/// as one.
const TRAILER: &str = r"^(?:(?:\p{L}|[ivx]{1,4})[.)]\s*)?(?:co[\p{Pd}_\s]*authored|signed[\p{Pd}_\s]*off|generated|assisted)[\p{Pd}_\s]*by\s*[:\x{FF1A}]";
/// A "generated with/by" or "made with/by" line, from the same start. Any space may stand
/// between the two words, and the second is a whole word: "made without" and "generated
/// bytes" begin no such line.
const SENTENCE: &str =
    r"^(?:(?:\p{L}|[ivx]{1,4})[.)]\s*)?(?:generated|made)\s+(?:with|by)(?:\P{L}|$)";
const SESSION_LINKS: &[&str] = &[
    "claude.ai/code",
    "claude.ai/share",
    "claude.com/claude-code",
];

/// Attribution is a trailer that names an AI tool after its colon, a "generated with/by" or
/// "made with/by" line that names one, or a link to a tool's session. Anything broader
/// would refuse honest sentences such as "openapi.json is generated with utoipa".
fn check_attribution(message: &str) -> Result<(), String> {
    let trailer_key = compiled(TRAILER)?;
    let sentence_start = compiled(SENTENCE)?;
    for line in message.lines() {
        let lower = line.to_lowercase();
        let sentence = lower.trim_start_matches(|c: char| !c.is_alphabetic());
        let trailer = trailer_key
            .find(sentence)
            .and_then(|key| sentence.get(key.end()..))
            .is_some_and(names_ai);
        let made = sentence_start.is_match(sentence) && names_ai(&lower);
        let session = SESSION_LINKS.iter().any(|link| lower.contains(link));
        if trailer || made || session {
            return Err(format!("no AI attribution rule: remove {line:?}"));
        }
    }
    Ok(())
}

/// A name counts only as a whole word: no letter on either side. So "precursor" and a
/// person's name that holds a listed one pass, while a version after a name, as in a
/// model's, still matches.
fn names_ai(lower: &str) -> bool {
    AI_NAMES.iter().any(|name| {
        lower.match_indices(name).any(|(start, _)| {
            let before = lower.get(..start).and_then(|text| text.chars().next_back());
            let after = lower
                .get(start + name.len()..)
                .and_then(|text| text.chars().next());
            !before.is_some_and(char::is_alphabetic) && !after.is_some_and(char::is_alphabetic)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_names() {
        let exactly_50 = format!("feat/BAR-2-{}", "a".repeat(39));
        let over_50 = format!("feat/BAR-2-{}", "a".repeat(40));
        for ok in [
            "main",
            "develop",
            "build/BAR-2-workspace-skeleton",
            "feat/BAR-1700-trade-log-cursor",
            exactly_50.as_str(),
        ] {
            assert!(check_branch_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "feature/BAR-2-x",
            "feat/bar-2-x",
            "feat/BAR-2_x",
            "feat/BAR-2-X",
            "feat/BAR-x",
            "feat/BAR-2-",
            "BAR-2-x",
            over_50.as_str(),
        ] {
            assert!(check_branch_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn head_given_as_a_name_names_no_branch() {
        assert_eq!(
            check_branch_name("HEAD"),
            Err("branch name rule: \"HEAD\" names no branch; give the branch's name, or no name to check the current branch".to_owned())
        );
    }

    #[test]
    fn a_detached_head_is_skipped() {
        assert_eq!(branch_to_check("HEAD\n"), None);
        assert_eq!(branch_to_check("feat/BAR-2-x\n"), Some("feat/BAR-2-x"));
    }

    #[test]
    fn commit_subjects() {
        for ok in [
            "build(BAR-2): add the cargo workspace",
            "feat(BAR-1700): serve the trade log one page per request",
            "Merge pull request #3 from jackson-rod/docs/BAR-1-seed-docs",
            "Merge 1a2b3c into 4d5e6f",
            "Revert \"build(BAR-2): add the cargo workspace\"",
        ] {
            assert!(check_commit_message(ok).is_ok(), "{ok}");
        }
        let too_long = format!("docs(BAR-1): {}", "a".repeat(88)); // 101 characters
        for bad in [
            "add the workspace",
            "build: add the workspace",
            "build(BAR-2): Add the workspace",
            "build(bar-2): add",
            "wip(BAR-2): add",
            too_long.as_str(),
        ] {
            assert!(check_commit_message(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_real_merge_and_revert_subjects_are_exempt() {
        for ok in [
            "Merge pull request #3 from jackson-rod/docs/BAR-1-seed-docs",
            "Merge branch 'develop' into build/BAR-2-workspace-skeleton",
            "Merge remote-tracking branch 'origin/develop' into develop",
            "Merge 1a2b3c4 into 4d5e6f7",
            "Revert \"build(BAR-2): add the cargo workspace\"",
        ] {
            assert!(check_commit_message(ok).is_ok(), "{ok}");
        }
        for bad in [
            "Merge the two config loaders into one",
            "Revert the kernel change",
        ] {
            assert!(check_commit_message(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_pull_request_title_takes_no_exemption() {
        let description = "\n\n## Ticket\n\nBAR-2:\n";
        assert!(check_pr_text(&format!("build(BAR-2): add the workspace{description}")).is_ok());
        for title in [
            "Merge pull request #3 from jackson-rod/docs/BAR-1-seed-docs",
            "Merge branch 'develop' into build/BAR-2-workspace-skeleton",
            "Revert \"build(BAR-2): add the cargo workspace\"",
        ] {
            let text = format!("{title}{description}");
            assert!(check_commit_message(&text).is_ok(), "{title}");
            assert!(check_pr_text(&text).is_err(), "{title}");
        }
        for bad in [
            "build(BAR-2): add the workspace\n\nMade with Claude\n",
            "build(BAR-2): add the workspace\n\nDocs only [skip ci].\n",
        ] {
            assert!(check_pr_text(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ai_attribution_is_rejected() {
        for body in [
            "Co-Authored-By: Claude <noreply@anthropic.com>",
            "co-authored-by: Claude Fable 5.2 <noreply@anthropic.com>",
            "🤖 Generated with [Claude Code](https://claude.com/claude-code)",
            "Session: https://claude.ai/code/session_123",
        ] {
            let message = format!("build(BAR-2): add the workspace\n\n{body}\n");
            assert!(check_commit_message(&message).is_err(), "{body}");
        }
        assert!(check_commit_message("docs(BAR-1): explain the ADR format\n\nCo-Authored-By: Ana Gomez <ana@example.com>\n").is_ok());
    }

    #[test]
    fn ordinary_sentences_are_not_attribution() {
        for body in [
            "openapi.json is generated with utoipa and committed.",
            "The client is generated with openapi-typescript.",
            "See https://docs.claude.com/en/api/messages for the request shape.",
            "Generated with the release profile to measure the real cost.",
        ] {
            let message = format!("docs(BAR-3): describe the contract pipeline\n\n{body}\n");
            assert!(check_commit_message(&message).is_ok(), "{body}");
        }
    }

    #[test]
    fn attribution_in_its_other_forms_is_rejected() {
        for body in [
            "  Co-Authored-By: Claude <noreply@anthropic.com>",
            "Co-authored-by: Copilot <copilot@example.com>",
            "Co-authored-by: Cursor Agent <agent@example.com>",
            "Generated-by: Claude Code",
            "Assisted-by: Claude",
            "Signed-off-by: Claude <noreply@anthropic.com>",
            "Generated by Claude Code",
            "🤖 Generated with [Claude Code](https://claude.com/claude-code)",
            "https://claude.ai/code/session_123",
            "https://claude.ai/share/abc",
        ] {
            let message = format!("build(BAR-2): add the workspace\n\n{body}\n");
            assert!(check_commit_message(&message).is_err(), "{body}");
        }
    }

    #[test]
    fn a_listed_name_inside_a_longer_word_is_not_attribution() {
        for body in [
            "Generated by the precursor of the release script.",
            "Signed-off-by: Claudette Devinder <claudette.devinder@example.com>",
        ] {
            let message = format!("docs(BAR-3): describe the release script\n\n{body}\n");
            assert!(check_commit_message(&message).is_ok(), "{body}");
        }
    }

    #[test]
    fn attribution_after_a_mark_with_a_spaced_key_or_made_with_is_rejected() {
        for body in [
            "Co-authored-by : Claude <bot@example.com>",
            "Co-authored-by\t: Claude <bot@example.com>",
            "> Co-authored-by: Claude <bot@example.com>",
            "- Co-authored by: Claude <bot@example.com>",
            "co authored by: Claude <bot@example.com>",
            "Signed off by: Claude <bot@example.com>",
            "Made with Claude",
            "Made by Cursor",
            "* made with [Copilot](https://example.com/tool)",
            // A version after a name still matches; a whole name is found after the same
            // letters inside a longer word.
            "Co-authored-by: Gemini2 <bot@example.com>",
            "Made with the precursor of Cursor",
        ] {
            let message = format!("build(BAR-2): add the workspace\n\n{body}\n");
            assert!(check_commit_message(&message).is_err(), "{body}");
        }
    }

    #[test]
    fn a_trailer_key_in_any_spelling_or_after_a_letter_mark_is_attribution() {
        for body in [
            "Co\u{2010}authored\u{2010}by: Claude <bot@example.com>",
            "Co\u{2013}authored\u{2013}by: Claude <bot@example.com>",
            "Co_authored_by: Claude <bot@example.com>",
            "Co-authored-by\u{FF1A} Claude <bot@example.com>",
            "a) Co-authored-by: Claude <bot@example.com>",
            "iv. Signed-off-by: Claude <bot@example.com>",
            "Generated  with Claude",
            "Generated\u{a0}with Claude",
            "b) Made by Cursor",
        ] {
            let message = format!("build(BAR-2): add the workspace\n\n{body}\n");
            assert!(check_commit_message(&message).is_err(), "{body}");
        }
    }

    #[test]
    fn with_and_by_inside_a_longer_word_begin_no_attribution() {
        for body in [
            "Made without a cursor: the page is read whole.",
            "Made within the cursor module.",
            "Generated bytes for the cursor of the page.",
            "Made bythe way of a cursor.",
            "Done. Made with the cursor of the page.",
        ] {
            let message = format!("docs(BAR-3): describe the pages\n\n{body}\n");
            assert!(check_commit_message(&message).is_ok(), "{body}");
        }
    }

    #[test]
    fn a_skip_marker_on_a_comment_line_or_below_the_scissors_is_refused() {
        // `git commit -m` keeps both lines in the commit.
        let on_a_comment = "feat(BAR-1): add a thing\n\n#[skip ci]\n";
        assert!(check_commit_file(on_a_comment).is_err());
        let below = concat!(
            "feat(BAR-1): add a thing\n",
            "# ------------------------ >8 ------------------------\n",
            "[skip ci]\n",
        );
        assert!(check_commit_file(below).is_err());
        let clean = "feat(BAR-1): add a thing\n# Please enter the commit message.\n";
        assert!(check_commit_file(clean).is_ok());
    }

    #[test]
    fn a_marker_that_makes_github_skip_the_run_is_refused_anywhere_in_any_case() {
        for marker in [
            "[skip ci]",
            "[ci skip]",
            "[no ci]",
            "[skip actions]",
            "[actions skip]",
            "[Skip CI]",
            "[NO CI]",
            "[ skip  actions ]",
        ] {
            for message in [
                format!("docs(BAR-3): fix a typo in the readme {marker}\n"),
                format!(
                    "docs(BAR-3): fix a typo in the readme\n\nNothing to build here {marker}.\n"
                ),
            ] {
                assert!(check_commit_message(&message).is_err(), "{message}");
            }
        }
        for trailer in ["skip-checks: true", "skip-checks:true", "Skip-Checks: TRUE"] {
            let as_a_trailer = format!("docs(BAR-3): fix a typo in the readme\n\n\n{trailer}\n");
            let in_the_body = format!("docs(BAR-3): fix a typo\n\n{trailer} and more.\n");
            for message in [as_a_trailer, in_the_body] {
                assert!(check_commit_message(&message).is_err(), "{message}");
            }
        }
    }

    #[test]
    fn words_about_skipping_ci_are_not_a_marker() {
        for body in [
            "The docs job could skip CI work, but it does not.",
            "skip-checks: false",
            "A [skip] list and a [ci] note.",
        ] {
            let message = format!("docs(BAR-3): explain the CI\n\n{body}\n");
            assert!(check_commit_message(&message).is_ok(), "{body}");
        }
    }

    #[test]
    fn git_noise_is_not_part_of_the_message() {
        let raw = "build(BAR-2): add the workspace\r\n\r\n# Please enter the commit message\r\n# ------------------------ >8 ------------------------\r\ndiff --git a/x b/x\r\n+Generated with a tool\r\n";
        assert_eq!(strip_git_noise(raw), "build(BAR-2): add the workspace\n");
        assert!(check_commit_message(&strip_git_noise(raw)).is_ok());
    }

    #[test]
    fn only_the_scissors_line_cuts_the_message() {
        let raw = "perf(BAR-2): cache the quote lookup\n\np99 latency >8s before this change\n\nCo-Authored-By: Claude <noreply@anthropic.com>\n";
        let message = strip_git_noise(raw);
        assert!(message.contains("p99 latency >8s before this change"));
        assert!(check_commit_message(&message).is_err());
    }
}
