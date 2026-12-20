//! The rule a database URL follows: it names every part the driver connects with, and whether
//! the connection verifies the server over TLS, so that no part comes from anywhere else.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use log::LevelFilter;
use sqlx::ConnectOptions;
use sqlx::postgres::{PgConnectOptions, PgSslMode};
use url::{Host, Url};

/// A statement that runs longer is logged at `warn`, with its SQL and its duration (spec §6.2).
/// sqlx's own threshold is 1 second.
const SLOW_STATEMENT: Duration = Duration::from_millis(250);

/// A database URL that names its host, port, user, password and database itself, and either
/// verifies the server over TLS against a root it names or connects without TLS.
///
/// sqlx fills whatever a URL leaves out from the `PG*` environment variables and `~/.pgpass`,
/// which would be a second place where the configuration lives (ADR-0016), and its getters show
/// a part filled in that way as if the URL had named it. So the rule reads the URL itself, with
/// the crate sqlx reads it with, and sets the TLS mode and the root itself, whatever sqlx's
/// default and `PGSSLMODE` or `PGSSLROOTCERT` say (BAR-12 spec §3.6). `PGSSLCERT` and `PGSSLKEY`
/// still reach the options, since sqlx offers no way to clear them: no environment of ours sets
/// them. Nor can it clear `PGHOSTADDR`, which since sqlx 0.9.1 is the address it connects to
/// whatever host the URL names: while it holds one, every URL is refused (BAR-109 spec §3.4).
///
/// It holds the password, so it has no `Debug`: the driver's options and the URL both print it.
pub struct DatabaseUrl {
    url: Url,
    options: PgConnectOptions,
}

impl DatabaseUrl {
    /// The URL `text`, or the first problem it has: its scheme is `postgres` or `postgresql`;
    /// it names its host, port, user, password and database; its host is one host, no list, and
    /// no IPv6 address in brackets, which no database of ours needs (a name such as `localhost`
    /// reaches `::1`); it has no query string, or one that holds `sslmode=verify-full` and
    /// `sslrootcert=<absolute path>`, each once, in either order, and nothing else; the
    /// environment gives the driver no address to connect to in place of its host; and the
    /// driver can read it.
    pub fn parse(text: &str) -> Result<Self, UrlProblem> {
        let url = Url::parse(text).map_err(|_| UrlProblem::NotAUrl)?;
        if !matches!(url.scheme(), "postgres" | "postgresql") {
            return Err(UrlProblem::NotPostgres);
        }
        match url.host() {
            None => return Err(UrlProblem::NoHost),
            Some(Host::Domain("")) => return Err(UrlProblem::NoHost),
            Some(Host::Ipv6(_)) => return Err(UrlProblem::BracketedIpv6),
            // Encoded too: the driver decodes the host when it names a socket's folder.
            Some(Host::Domain(host))
                if host.contains(',') || host.contains("%2C") || host.contains("%2c") =>
            {
                return Err(UrlProblem::CommaInHost);
            }
            Some(_) => {}
        }
        if url.port().is_none() {
            return Err(UrlProblem::NoPort);
        }
        if url.username().is_empty() {
            return Err(UrlProblem::NoUser);
        }
        if url.password().is_none_or(str::is_empty) {
            return Err(UrlProblem::NoPassword);
        }
        if url.path().trim_start_matches('/').is_empty() {
            return Err(UrlProblem::NoDatabase);
        }
        let root = verified_root(&url)?;
        if names_an_address(PgConnectOptions::new_without_pgpass()) {
            return Err(UrlProblem::AddressInEnvironment);
        }
        // The driver reads the rest; the two parameters are set below, as the rule read them.
        let mut without_query = url.clone();
        without_query.set_query(None);
        let options =
            PgConnectOptions::from_url(&without_query).map_err(|_| UrlProblem::Unreadable)?;
        let options = match root {
            Some(root) => options.ssl_mode(PgSslMode::VerifyFull).ssl_root_cert(root),
            None => options.ssl_mode(PgSslMode::Disable),
        };
        Ok(Self {
            url,
            // sqlx's event for each statement has no message, which every log line must have,
            // and shows the SQL at `debug`; a slow statement's event has one (plan, refinement 3).
            options: options
                .log_statements(LevelFilter::Off)
                .log_slow_statements(LevelFilter::Warn, SLOW_STATEMENT),
        })
    }

    /// The options every connection of this crate starts from.
    pub(crate) fn connect_options(&self) -> PgConnectOptions {
        self.options.clone()
    }

    /// Whether `other` is the same URL, as the `url` crate writes both out.
    pub(crate) fn is_same_as(&self, other: &Self) -> bool {
        self.url == other.url
    }
}

/// Whether `defaults`, what the driver takes from the environment, hold an address it would connect
/// to in place of a URL's host. Only the URL it writes back shows one. It writes the host and the
/// user there unescaped, and panics when they break it, so the environment's are replaced.
fn names_an_address(defaults: PgConnectOptions) -> bool {
    defaults
        .host("localhost")
        .username("barras")
        .to_url_lossy()
        .query_pairs()
        .any(|(key, _)| key == "hostaddr")
}

/// The root that `url`'s query has the connection verify the server against, `None` when it has
/// no query string, or the first problem of its query. It reads the query as sqlx does, so `+`
/// stands for a space.
fn verified_root(url: &Url) -> Result<Option<PathBuf>, UrlProblem> {
    if url.query().is_none() {
        return Ok(None);
    }
    let (mut mode, mut root) = (None, None);
    for (key, value) in url.query_pairs() {
        let parameter = match key.as_ref() {
            "sslmode" => &mut mode,
            "sslrootcert" => &mut root,
            _ => return Err(UrlProblem::OtherParameter),
        };
        if parameter.replace(value).is_some() {
            return Err(UrlProblem::RepeatedParameter);
        }
    }
    let (Some(mode), Some(root)) = (mode, root) else {
        return Err(UrlProblem::TlsIncomplete);
    };
    if mode != "verify-full" {
        return Err(UrlProblem::OtherTlsMode);
    }
    if !Path::new(root.as_ref()).is_absolute() {
        return Err(UrlProblem::RelativeRoot);
    }
    Ok(Some(PathBuf::from(root.into_owned())))
}

/// Why a text is not a database URL: one sentence of a fixed set, which never quotes the text,
/// since a URL holds its password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlProblem {
    /// It is not a URL at all.
    NotAUrl,
    /// Its scheme is neither `postgres` nor `postgresql`.
    NotPostgres,
    /// It names no host.
    NoHost,
    /// Its host is an IPv6 address in brackets, which no database of ours needs.
    BracketedIpv6,
    /// Its host holds a comma, written or percent-encoded, as a list of hosts does: sqlx reads
    /// the list as one name, and never connects.
    CommaInHost,
    /// It names no port.
    NoPort,
    /// It names no user.
    NoUser,
    /// It names no password, or an empty one.
    NoPassword,
    /// It names no database.
    NoDatabase,
    /// Its query string has a parameter other than `sslmode` and `sslrootcert`, or sqlx's other
    /// spellings of them. Through one, sqlx would take the host, the port, the user, the password
    /// or the database from somewhere the rule does not read, let `options` or
    /// `application_name` contest the settings the binary gives each connection, and log the
    /// value of a key it does not know.
    OtherParameter,
    /// It names `sslmode` or `sslrootcert` more than once: sqlx would take the last, and a reader
    /// the first.
    RepeatedParameter,
    /// It has a query string without both `sslmode` and `sslrootcert`, an empty one included.
    TlsIncomplete,
    /// Its `sslmode` is not `verify-full`: any other mode trusts a server that it cannot verify,
    /// or connects without TLS, which a URL without a query string already says.
    OtherTlsMode,
    /// Its `sslrootcert` is not an absolute path, so the folder the binary runs in would decide
    /// which file it is.
    RelativeRoot,
    /// The environment variable `PGHOSTADDR` holds an address, which the driver would connect to in
    /// place of the URL's host.
    AddressInEnvironment,
    /// It follows the rule, but the driver cannot read it, as with a password that decodes to
    /// something other than UTF-8.
    Unreadable,
}

impl fmt::Display for UrlProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self {
            Self::NotAUrl => "is not a URL",
            Self::NotPostgres => "does not start with postgres:// or postgresql://",
            Self::NoHost => "names no host",
            Self::BracketedIpv6 => {
                "names its host by an IPv6 address in brackets: it must use a name or an IPv4 address"
            }
            Self::CommaInHost => "has a comma in its host: it must name one host, never a list",
            Self::NoPort => "names no port",
            Self::NoUser => "names no user",
            Self::NoPassword => "names no password",
            Self::NoDatabase => "names no database",
            Self::OtherParameter => {
                "has a query parameter other than sslmode and sslrootcert, which alone it may have"
            }
            Self::RepeatedParameter => "names sslmode or sslrootcert more than once",
            Self::TlsIncomplete => {
                "has a query string without both sslmode and sslrootcert: it must have both, or \
                 no query string"
            }
            Self::OtherTlsMode => "has an sslmode other than verify-full",
            Self::RelativeRoot => "has an sslrootcert that is not an absolute path",
            Self::AddressInEnvironment => {
                "does not decide the server while PGHOSTADDR is set, since the driver connects to \
                 that address instead: it must be unset"
            }
            Self::Unreadable => "cannot be read by the database driver",
        };
        write!(f, "the database URL {what}")
    }
}

impl std::error::Error for UrlProblem {}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the tests keep secret; no problem may show it.
    const PASSWORD: &str = "hunter2-secret";

    fn problem_of(url: &str) -> UrlProblem {
        match DatabaseUrl::parse(url) {
            Ok(_) => panic!("{url} was accepted"),
            Err(problem) => problem,
        }
    }

    #[test]
    fn a_url_that_names_every_part_is_accepted() {
        for url in [
            format!("postgres://barras:{PASSWORD}@127.0.0.1:5433/barras"),
            format!("postgresql://barras:{PASSWORD}@127.0.0.1:5433/barras"),
            format!("postgres://barras:{PASSWORD}@localhost:5432/barras"),
            format!("postgres://barras:{PASSWORD}@db.example.com:5432/barras"),
            // A socket folder as the host, percent-encoded as the driver reads it.
            format!("postgres://barras:{PASSWORD}@%2Ftmp%2Fsockets:5432/barras"),
            // Percent-encoded user and password.
            "postgres://bar%40ras:hunter%202@127.0.0.1:5432/barras".to_owned(),
        ] {
            assert!(DatabaseUrl::parse(&url).is_ok(), "{url}");
        }
    }

    #[test]
    fn a_url_that_leaves_a_part_out_is_refused_naming_the_part() {
        for (url, expected) in [
            ("not a url", UrlProblem::NotAUrl),
            ("", UrlProblem::NotAUrl),
            ("mysql://u:p@127.0.0.1:5432/db", UrlProblem::NotPostgres),
            ("http://u:p@127.0.0.1:5432/db", UrlProblem::NotPostgres),
            ("postgres:///db", UrlProblem::NoHost),
            ("postgres:db", UrlProblem::NoHost),
            ("postgres://u:p@[::1]:5432/db", UrlProblem::BracketedIpv6),
            ("postgres://u:p@127.0.0.1/db", UrlProblem::NoPort),
            ("postgres://127.0.0.1:5432/db", UrlProblem::NoUser),
            ("postgres://:p@127.0.0.1:5432/db", UrlProblem::NoUser),
            ("postgres://u@127.0.0.1:5432/db", UrlProblem::NoPassword),
            ("postgres://u:@127.0.0.1:5432/db", UrlProblem::NoPassword),
            ("postgres://u:p@127.0.0.1:5432", UrlProblem::NoDatabase),
            ("postgres://u:p@127.0.0.1:5432/", UrlProblem::NoDatabase),
            // Valid by the rule, but not to the driver.
            (
                "postgres://u:p%FF@127.0.0.1:5432/db",
                UrlProblem::Unreadable,
            ),
        ] {
            assert_eq!(problem_of(url), expected, "{url:?}");
        }
    }

    /// What the options of `url` say of TLS: its mode, and the root they verify the server
    /// against, as sqlx writes it, `file: <path>`. sqlx has no getter for the root.
    fn tls_of(url: &str) -> (PgSslMode, Option<String>) {
        let options = DatabaseUrl::parse(url).unwrap().connect_options();
        let root = options
            .to_url_lossy()
            .query_pairs()
            .find(|(key, _)| key == "sslrootcert")
            .map(|(_, root)| root.into_owned());
        (options.get_ssl_mode(), root)
    }

    /// A URL whose query is `query`, its root at an absolute path.
    fn with_query(query: &str) -> String {
        format!("postgres://u:p@127.0.0.1:5432/db?{query}")
    }

    #[test]
    fn a_url_without_a_query_string_connects_without_tls() {
        // sqlx's default, `prefer`, and `PGSSLMODE` would otherwise decide.
        let (mode, _) = tls_of("postgres://u:p@127.0.0.1:5432/db");

        assert!(matches!(mode, PgSslMode::Disable), "{mode:?}");
    }

    #[test]
    fn a_url_with_both_tls_parameters_verifies_the_server_against_its_root() {
        for query in [
            "sslmode=verify-full&sslrootcert=/etc/barras/root.pem",
            "sslrootcert=/etc/barras/root.pem&sslmode=verify-full",
            // Percent-encoded, as a path with a reserved character must be.
            "sslmode=verify-full&sslrootcert=%2Fetc%2Fbarras%2Froot.pem",
        ] {
            let (mode, root) = tls_of(&with_query(query));

            assert!(matches!(mode, PgSslMode::VerifyFull), "{query}: {mode:?}");
            assert_eq!(
                root.as_deref(),
                Some("file: /etc/barras/root.pem"),
                "{query}"
            );
        }
    }

    #[test]
    fn a_url_with_both_tls_parameters_is_another_url_than_the_one_without() {
        let plain = DatabaseUrl::parse("postgres://u:p@127.0.0.1:5432/db").unwrap();
        let verified =
            DatabaseUrl::parse(&with_query("sslmode=verify-full&sslrootcert=/root.pem")).unwrap();

        assert!(!plain.is_same_as(&verified));
        assert!(verified.is_same_as(&verified));
    }

    #[test]
    fn a_url_with_another_query_parameter_is_refused_whatever_it_holds() {
        // The keys that replace one of the URL's own parts; the settings the binary sets itself;
        // sqlx's other spellings of the two parameters, and libpq's client certificate; one the
        // driver does not know, whose value it would log; and no key at all.
        for query in [
            "host=/tmp",
            "hostaddr=127.0.0.1",
            "port=5432",
            "user=u",
            "password=p",
            "dbname=db",
            "options=-c%20statement_timeout%3D0",
            "application_name=other",
            "ssl-mode=verify-full&sslrootcert=/root.pem",
            "sslmode=verify-full&ssl-root-cert=/root.pem",
            "sslmode=verify-full&ssl-ca=/root.pem",
            "sslmode=verify-full&sslrootcert=/root.pem&sslcert=/client.pem",
            "sslmode=verify-full&sslrootcert=/root.pem&sslkey=/client.key",
            "SSLMODE=verify-full&sslrootcert=/root.pem",
            "statement-cache-capacity=0",
            "unknown=x",
            "=x",
        ] {
            assert_eq!(
                problem_of(&with_query(query)),
                UrlProblem::OtherParameter,
                "{query}"
            );
        }
    }

    #[test]
    fn a_url_with_a_tls_parameter_twice_is_refused() {
        for query in [
            "sslmode=verify-full&sslmode=verify-full&sslrootcert=/root.pem",
            "sslmode=verify-full&sslrootcert=/root.pem&sslrootcert=/other.pem",
            "sslmode=disable&sslmode=verify-full&sslrootcert=/root.pem",
        ] {
            assert_eq!(
                problem_of(&with_query(query)),
                UrlProblem::RepeatedParameter,
                "{query}"
            );
        }
    }

    #[test]
    fn a_url_with_one_tls_parameter_alone_or_an_empty_query_is_refused() {
        // An empty query string too: no setting of a connection comes from the URL but these two
        // (plan, refinement 10).
        for query in [
            "sslmode=verify-full",
            "sslmode=disable",
            "sslrootcert=/root.pem",
            "",
            "&",
        ] {
            assert_eq!(
                problem_of(&with_query(query)),
                UrlProblem::TlsIncomplete,
                "{query}"
            );
        }
    }

    #[test]
    fn a_url_with_another_tls_mode_is_refused() {
        for mode in [
            "disable",
            "allow",
            "prefer",
            "require",
            "verify-ca",
            "VERIFY-FULL",
            "verify-full%20",
            "",
        ] {
            let query = format!("sslmode={mode}&sslrootcert=/root.pem");

            assert_eq!(
                problem_of(&with_query(&query)),
                UrlProblem::OtherTlsMode,
                "{query}"
            );
        }
    }

    #[test]
    fn a_url_whose_root_is_not_an_absolute_path_is_refused() {
        for root in ["root.pem", "./root.pem", "certs/root.pem", "~/root.pem", ""] {
            let query = format!("sslmode=verify-full&sslrootcert={root}");

            assert_eq!(
                problem_of(&with_query(&query)),
                UrlProblem::RelativeRoot,
                "{query}"
            );
        }
    }

    #[test]
    fn a_host_with_a_comma_is_refused_written_or_encoded() {
        // The driver reads a list of hosts as one name, and decodes a socket's folder.
        for url in [
            "postgres://u:p@127.0.0.1,10.0.0.1:5432/db",
            "postgres://u:p@db1.example,db2.example:5432/db",
            "postgres://u:p@db1.example,:5432/db",
            "postgres://u:p@db1.example%2Cdb2.example:5432/db",
            "postgres://u:p@%2Ftmp%2Fa%2cb:5432/db",
        ] {
            assert_eq!(problem_of(url), UrlProblem::CommaInHost, "{url}");
        }
    }

    // A test cannot set PGHOSTADDR, so the refusal itself is tested through the real binaries.
    #[test]
    fn an_address_among_the_drivers_defaults_is_seen_whatever_the_others_hold() {
        // What PGHOST and PGUSER may hold, which no URL can.
        let defaults = || {
            PgConnectOptions::new_without_pgpass()
                .host("no host")
                .username("a/b@c")
        };

        assert!(names_an_address(defaults().hostaddr([192, 0, 2, 10])));
        assert!(names_an_address(
            defaults().hostaddr([0, 0, 0, 0, 0, 0, 0, 1])
        ));
        assert!(!names_an_address(defaults()));
    }

    #[test]
    fn each_problem_is_a_fixed_sentence() {
        for (problem, sentence) in [
            (UrlProblem::NotAUrl, "the database URL is not a URL"),
            (
                UrlProblem::NotPostgres,
                "the database URL does not start with postgres:// or postgresql://",
            ),
            (UrlProblem::NoHost, "the database URL names no host"),
            (
                UrlProblem::BracketedIpv6,
                "the database URL names its host by an IPv6 address in brackets: it must use a \
                 name or an IPv4 address",
            ),
            (
                UrlProblem::CommaInHost,
                "the database URL has a comma in its host: it must name one host, never a list",
            ),
            (UrlProblem::NoPort, "the database URL names no port"),
            (UrlProblem::NoUser, "the database URL names no user"),
            (UrlProblem::NoPassword, "the database URL names no password"),
            (UrlProblem::NoDatabase, "the database URL names no database"),
            (
                UrlProblem::OtherParameter,
                "the database URL has a query parameter other than sslmode and sslrootcert, \
                 which alone it may have",
            ),
            (
                UrlProblem::RepeatedParameter,
                "the database URL names sslmode or sslrootcert more than once",
            ),
            (
                UrlProblem::TlsIncomplete,
                "the database URL has a query string without both sslmode and sslrootcert: it \
                 must have both, or no query string",
            ),
            (
                UrlProblem::OtherTlsMode,
                "the database URL has an sslmode other than verify-full",
            ),
            (
                UrlProblem::RelativeRoot,
                "the database URL has an sslrootcert that is not an absolute path",
            ),
            (
                UrlProblem::AddressInEnvironment,
                "the database URL does not decide the server while PGHOSTADDR is set, since the \
                 driver connects to that address instead: it must be unset",
            ),
            (
                UrlProblem::Unreadable,
                "the database URL cannot be read by the database driver",
            ),
        ] {
            assert_eq!(problem.to_string(), sentence);
        }
    }

    #[test]
    fn no_problem_shows_the_password_or_any_other_part_of_the_url() {
        for url in [
            format!("mysql://barras:{PASSWORD}@127.0.0.1:5432/barras"),
            format!("postgres://barras:{PASSWORD}@127.0.0.1/barras"),
            format!("postgres://barras:{PASSWORD}@127.0.0.1:5432/barras?password={PASSWORD}"),
            format!("postgres://barras:{PASSWORD}@127.0.0.1:5432/barras?{PASSWORD}=1"),
            format!(
                "postgres://barras:{PASSWORD}@127.0.0.1:5432/barras?application_name={PASSWORD}"
            ),
            format!("postgres://barras:{PASSWORD}@127.0.0.1,{PASSWORD}:5432/barras"),
            format!(
                "postgres://barras:{PASSWORD}@127.0.0.1:5432/barras?sslmode={PASSWORD}\
                 &sslrootcert=/root.pem"
            ),
            format!(
                "postgres://barras:{PASSWORD}@127.0.0.1:5432/barras?sslmode=verify-full\
                 &sslrootcert={PASSWORD}"
            ),
            format!("postgres://barras:{PASSWORD}@127.0.0.1:5432/barras?sslrootcert={PASSWORD}"),
            format!("postgres://barras:{PASSWORD}%FF@127.0.0.1:5432/barras"),
        ] {
            let problem = problem_of(&url);

            for shown in [problem.to_string(), format!("{problem:?}")] {
                assert!(!shown.contains(PASSWORD), "{shown}");
                assert!(!shown.contains("127.0.0.1"), "{shown}");
                assert!(!shown.contains("barras:"), "{shown}");
            }
        }
    }
}
