//! What the testkit reads from `compose.yaml`: the image of a service, and the command it runs.
//! The testkit's containers start from the services the developers run, so the two never drift
//! apart.

use std::fs;

use crate::repository_file;

/// The image of `service` in `compose.yaml`, as testcontainers takes it: the name, and the tag
/// with its digest.
pub(crate) fn compose_image(service: &str) -> (String, String) {
    image_reference(&compose_file(), service)
}

/// The command of `service` in `compose.yaml`, one argument per item.
pub(crate) fn compose_command(service: &str) -> Vec<String> {
    command(&compose_file(), service)
}

fn compose_file() -> String {
    fs::read_to_string(repository_file("compose.yaml"))
        .unwrap_or_else(|error| panic!("cannot read compose.yaml: {error}"))
}

/// The image of `service`, as testcontainers takes it: the name, and the tag with its digest.
/// The service names it on one `image:` line, pinned by tag and digest; the throwaway database of
/// the justfile reads the `postgres` service's image the same way. Read by the service, so that
/// another service beside it, with an image of its own, changes nothing.
fn image_reference(compose: &str, service: &str) -> (String, String) {
    let [reference] = own_values(compose, service, "image")[..] else {
        panic!(
            "the {service} service of compose.yaml must name its image on one `image:` line; it \
             has {}",
            own_values(compose, service, "image").len()
        );
    };
    let word = reference.split_whitespace().next().unwrap_or_default();
    let reference = word.trim_matches(['"', '\'']);
    let pinned = reference.split_once('@').and_then(|(named, digest)| {
        // A `:` before the last `/` is a registry's port, not a tag.
        let tag_start = named
            .rfind(':')
            .filter(|&colon| !named[colon..].contains('/'))?;
        let tag = &named[tag_start + 1..];
        (!tag.is_empty() && !digest.is_empty())
            .then(|| (named[..tag_start].to_owned(), format!("{tag}@{digest}")))
    });
    pinned.unwrap_or_else(|| {
        panic!(
            "the image of compose.yaml must be pinned by tag and digest, as in name:tag@sha256:…"
        )
    })
}

/// The command of `service`: its one `command:` line, written as a flow sequence of strings in
/// double quotes, such as `["valkey-server", "--save", ""]`. The form allows an empty argument,
/// which a plain YAML scalar cannot hold, and quoting every item keeps YAML from reading `no` as
/// a boolean. Any other form fails the test: this reader is no YAML parser.
fn command(compose: &str, service: &str) -> Vec<String> {
    let values = own_values(compose, service, "command");
    let [value] = values[..] else {
        panic!(
            "the {service} service of compose.yaml must name its command on one `command:` line; \
             it has {}",
            values.len()
        );
    };
    flow_sequence(value).unwrap_or_else(|| {
        panic!(
            "the command of the {service} service of compose.yaml must be a list of strings in \
             double quotes on one line, as in [\"valkey-server\", \"--save\", \"\"]"
        )
    })
}

/// The items of `value`, a flow sequence of strings in double quotes with no escape in them,
/// followed by nothing but a comment; `None` for any other text.
fn flow_sequence(value: &str) -> Option<Vec<String>> {
    let mut rest = value.trim_start().strip_prefix('[')?.trim_start();
    let mut items = Vec::new();
    if let Some(after) = rest.strip_prefix(']') {
        rest = after;
    } else {
        loop {
            let quoted = rest.strip_prefix('"')?;
            let end = quoted.find('"')?;
            let item = &quoted[..end];
            if item.contains('\\') {
                return None;
            }
            items.push(item.to_owned());
            rest = quoted[end + 1..].trim_start();
            if let Some(after) = rest.strip_prefix(',') {
                rest = after.trim_start();
            } else {
                rest = rest.strip_prefix(']')?;
                break;
            }
        }
    }
    let rest = rest.trim_start();
    (rest.is_empty() || rest.starts_with('#')).then_some(items)
}

/// The text after `key:` on each of `service`'s own lines that set it: those at the service's
/// own level, not those nested deeper inside one of its keys.
fn own_values<'a>(compose: &'a str, service: &str, key: &str) -> Vec<&'a str> {
    // Each line that holds something, with its indentation, which is how YAML nests a key.
    let lines: Vec<Line<'_>> = compose
        .lines()
        .filter_map(|line| {
            let text = line.trim_start();
            (!text.is_empty() && !text.starts_with('#')).then(|| (line.len() - text.len(), text))
        })
        .collect();
    let found = inside(&lines, "services", 0).and_then(|services| {
        let level = services.first()?.0;
        inside(services, service, level)
    });
    let Some(found) = found else {
        panic!("compose.yaml must have a `{service}` service under `services:`");
    };
    let level = found.first().map_or(0, |&(indent, _)| indent);
    found
        .iter()
        .filter(|&&(indent, _)| indent == level)
        .filter_map(|&(_, text)| text.strip_prefix(key)?.strip_prefix(':'))
        .collect()
}

/// A line of a compose file that holds something: its indentation, and its text after it.
type Line<'a> = (usize, &'a str);

/// The lines of the mapping that `key:`, written at `indent`, opens among `lines`: those after
/// it that are indented deeper, up to the first that is not.
fn inside<'l, 'a>(lines: &'l [Line<'a>], key: &str, indent: usize) -> Option<&'l [Line<'a>]> {
    let opens = |text: &str| {
        text.strip_prefix(key)
            .and_then(|rest| rest.strip_prefix(':'))
            .map(str::trim_start)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('#'))
    };
    let start = 1 + lines
        .iter()
        .position(|&(at, text)| at == indent && opens(text))?;
    let length = lines[start..]
        .iter()
        .take_while(|&&(at, _)| at > indent)
        .count();
    Some(&lines[start..start + length])
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "sha256:2ea8630df176ad090ec92136dee850397c5af8781e4bcf2e4162593691c61bbc";

    fn compose_with(image_line: &str) -> String {
        format!("services:\n  postgres:\n    # image: not this one\n{image_line}\n    ports:\n")
    }

    #[test]
    fn the_image_is_the_one_compose_yaml_names_with_its_tag_and_digest() {
        let (name, tag) = compose_image("postgres");

        assert_eq!(name, "postgres");
        assert!(tag.starts_with("18."), "{tag}");
        assert!(tag.contains("@sha256:"), "{tag}");
    }

    #[test]
    fn the_valkey_image_is_the_one_compose_yaml_names_with_its_tag_and_digest() {
        let (name, tag) = compose_image("valkey");

        assert_eq!(name, "valkey/valkey");
        assert!(tag.starts_with("9."), "{tag}");
        assert!(tag.contains("@sha256:"), "{tag}");
    }

    #[test]
    fn valkey_runs_without_persistence_as_compose_yaml_says() {
        assert_eq!(
            compose_command("valkey"),
            ["valkey-server", "--save", "", "--appendonly", "no"]
        );
    }

    #[test]
    fn a_reference_splits_at_the_tag_after_the_last_slash() {
        let compose = compose_with(&format!(
            "    image: registry.example:5000/library/postgres:18.7-trixie@{DIGEST}"
        ));

        assert_eq!(
            image_reference(&compose, "postgres"),
            (
                "registry.example:5000/library/postgres".to_owned(),
                format!("18.7-trixie@{DIGEST}")
            )
        );
    }

    #[test]
    fn a_quoted_reference_followed_by_a_comment_is_read_as_written() {
        let compose = compose_with(&format!(
            "    image: \"postgres:18.7-trixie@{DIGEST}\" # pinned"
        ));

        assert_eq!(
            image_reference(&compose, "postgres"),
            ("postgres".to_owned(), format!("18.7-trixie@{DIGEST}"))
        );
    }

    /// A Postgres service and a Valkey one, each with its image and command, in either order,
    /// and other keys before, between and after them.
    fn compose_with_two_services(valkey_first: bool) -> String {
        let postgres = format!(
            "  postgres: # the local database\n    image: postgres:18.7-trixie@{DIGEST}\n    \
             command: [\"postgres\", \"-c\", \"cluster_name=barras-local\"]\n    ports:\n      \
             - \"127.0.0.1:5433:5432\"\n    healthcheck:\n      interval: 1s\n"
        );
        let valkey = format!(
            "  valkey:\n    image: valkey/valkey:9.2.1-trixie@{DIGEST}\n    command: \
             [\"valkey-server\", \"--save\", \"\"]\n    ports:\n      - \
             \"127.0.0.1:6380:6379\"\n"
        );
        let (first, second) = if valkey_first {
            (valkey, postgres)
        } else {
            (postgres, valkey)
        };
        format!(
            "name: barras\nservices:\n{first}\n  # another service\n{second}volumes:\n  data:\n"
        )
    }

    #[test]
    fn each_service_s_image_and_command_are_its_own() {
        for valkey_first in [true, false] {
            let compose = compose_with_two_services(valkey_first);

            assert_eq!(
                image_reference(&compose, "postgres"),
                ("postgres".to_owned(), format!("18.7-trixie@{DIGEST}")),
                "{compose}"
            );
            assert_eq!(
                image_reference(&compose, "valkey"),
                ("valkey/valkey".to_owned(), format!("9.2.1-trixie@{DIGEST}")),
                "{compose}"
            );
            assert_eq!(
                command(&compose, "postgres"),
                ["postgres", "-c", "cluster_name=barras-local"]
            );
            assert_eq!(command(&compose, "valkey"), ["valkey-server", "--save", ""]);
        }
    }

    #[test]
    fn an_image_line_outside_the_service_s_own_keys_is_not_read() {
        // Deeper inside the service, and in a top-level key after `services:`.
        let compose = format!(
            "services:\n  postgres:\n    labels:\n      image: not-this:1@{DIGEST}\n    image: \
             postgres:18.7-trixie@{DIGEST}\nx-other:\n  image: nor-this:1@{DIGEST}\n"
        );

        assert_eq!(
            image_reference(&compose, "postgres"),
            ("postgres".to_owned(), format!("18.7-trixie@{DIGEST}"))
        );
    }

    #[test]
    fn a_command_followed_by_a_comment_or_empty_is_read_as_written() {
        assert_eq!(
            flow_sequence(" [\"a\",\"\" , \"b c\"] # why").unwrap(),
            ["a", "", "b c"]
        );
        assert_eq!(flow_sequence("[]").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_command_in_another_form_is_not_read() {
        for value in [
            " valkey-server --save \"\"",
            " [valkey-server, --save]",
            " ['valkey-server']",
            " [\"valkey-server\" \"--save\"]",
            " [\"valkey-server\", \"--save\"",
            " [\"a\\\"b\"]",
            " [\"valkey-server\"] trailing",
            " [\"valkey-server\",]",
        ] {
            assert_eq!(flow_sequence(value), None, "{value}");
        }
    }

    #[test]
    #[should_panic(expected = "compose.yaml must have a `postgres` service")]
    fn a_compose_file_without_the_service_fails_the_test() {
        image_reference(
            &format!("services:\n  valkey:\n    image: valkey/valkey:9@{DIGEST}\n"),
            "postgres",
        );
    }

    #[test]
    #[should_panic(expected = "compose.yaml must have a `postgres` service")]
    fn a_service_key_outside_services_is_not_the_service() {
        image_reference(
            &format!("x-services:\n  postgres:\n    image: postgres:18.7-trixie@{DIGEST}\n"),
            "postgres",
        );
    }

    #[test]
    #[should_panic(expected = "must name its image on one `image:` line; it has 0")]
    fn a_service_without_an_image_fails_the_test() {
        image_reference(&compose_with("    build: ."), "postgres");
    }

    #[test]
    #[should_panic(expected = "must name its image on one `image:` line; it has 2")]
    fn a_service_with_two_images_fails_the_test() {
        image_reference(
            &compose_with(&format!(
                "    image: postgres:18.7-trixie@{DIGEST}\n    image: postgres:17@{DIGEST}"
            )),
            "postgres",
        );
    }

    #[test]
    #[should_panic(expected = "pinned by tag and digest")]
    fn an_image_without_a_digest_fails_the_test() {
        image_reference(&compose_with("    image: postgres:18.7-trixie"), "postgres");
    }

    #[test]
    #[should_panic(expected = "pinned by tag and digest")]
    fn an_image_without_a_tag_fails_the_test() {
        image_reference(
            &compose_with(&format!(
                "    image: registry.example:5000/postgres@{DIGEST}"
            )),
            "postgres",
        );
    }

    #[test]
    #[should_panic(expected = "must name its command on one `command:` line; it has 0")]
    fn a_service_without_a_command_fails_the_test() {
        command(
            &compose_with(&format!("    image: postgres:18@{DIGEST}")),
            "postgres",
        );
    }

    #[test]
    #[should_panic(expected = "must be a list of strings in double quotes on one line")]
    fn a_command_in_another_form_fails_the_test() {
        command(
            &compose_with("    command: valkey-server --save \"\""),
            "postgres",
        );
    }
}
