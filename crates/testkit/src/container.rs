//! What every container of the testkit shares: its label, its port on the loopback address
//! alone, and the sentence a test fails with when it cannot start one.

use std::collections::HashMap;

use testcontainers::TestcontainersError;
use testcontainers::bollard::errors::Error as DockerError;
use testcontainers::bollard::models::{HostConfig, PortBinding};
use testcontainers::core::ContainerPort;
use testcontainers::core::error::ClientError;

/// The label every test container carries, which finds one that a test killed with SIGKILL
/// left behind.
pub(crate) const LABEL: (&str, &str) = ("barras-test", "1");

/// testcontainers publishes every exposed port on all of the host's addresses; this publishes
/// each of `ports` on the loopback address alone, at its host port, or at a port Docker picks
/// when that is `None`, and no other port of the image.
pub(crate) fn publish_on_loopback(
    ports: &[(ContainerPort, Option<u16>)],
) -> impl Fn(&mut HostConfig) + Send + Sync + 'static {
    let bindings: HashMap<String, Option<Vec<PortBinding>>> = ports
        .iter()
        .map(|(port, host_port)| {
            let binding = PortBinding {
                host_ip: Some("127.0.0.1".to_owned()),
                host_port: Some(host_port.map(|port| port.to_string()).unwrap_or_default()),
            };
            (port.to_string(), Some(vec![binding]))
        })
        .collect();
    move |config: &mut HostConfig| {
        config.publish_all_ports = Some(false);
        config.port_bindings = Some(bindings.clone());
    }
}

/// What a test that cannot start `container` fails with. testcontainers reports a Docker that is
/// not running in more than one way, so the sentence stands after any failure.
pub(crate) fn start_failure(container: &str, error: &TestcontainersError) -> String {
    format!("cannot start {container}: {error}. The int_ and e2e_ tests need Docker running.")
}

/// Runs `start` at each of `ports` in turn until one is not taken, and answers what it did there.
/// Any other failure is answered at once, and the last port's when every one is taken: only a
/// taken port is worth another try, and a retry of anything else would hide a real fault.
pub(crate) async fn start_at_the_first_free_port<T>(
    ports: impl IntoIterator<Item = u16>,
    start: impl AsyncFn(u16) -> Result<T, TestcontainersError>,
) -> Result<T, TestcontainersError> {
    let mut ports = ports.into_iter().peekable();
    loop {
        let port = ports
            .next()
            .unwrap_or_else(|| panic!("a container needs at least one port to try"));
        match start(port).await {
            Err(error) if is_port_taken(&error) && ports.peek().is_some() => {}
            outcome => return outcome,
        }
    }
}

/// Whether Docker could not start a container because something holds its port. Docker answers a
/// 500 for this as for much else, so its words tell: the first when another container holds the
/// port, the second when a process of the machine does.
fn is_port_taken(error: &TestcontainersError) -> bool {
    let TestcontainersError::Client(ClientError::StartContainer(
        DockerError::DockerResponseServerError { message, .. },
    )) = error
    else {
        return false;
    };
    message.contains("port is already allocated") || message.contains("address already in use")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// What testcontainers answers when Docker refuses to start a container, saying `message`.
    fn refused(message: &str) -> TestcontainersError {
        TestcontainersError::Client(ClientError::StartContainer(
            DockerError::DockerResponseServerError {
                status_code: 500,
                message: message.to_owned(),
            },
        ))
    }

    /// The ports tried of 1, 2 and 3, and the outcome, when every start before `free` fails with
    /// `message`.
    async fn tried(free: u16, message: &str) -> (Vec<u16>, Result<u16, String>) {
        let tried = RefCell::new(Vec::new());
        let outcome = start_at_the_first_free_port([1, 2, 3], async |port| {
            tried.borrow_mut().push(port);
            if port < free {
                Err(refused(message))
            } else {
                Ok(port)
            }
        })
        .await;
        (
            tried.into_inner(),
            outcome.map_err(|error| error.to_string()),
        )
    }

    #[tokio::test]
    async fn a_port_held_by_a_container_or_a_process_leads_to_the_next_one() {
        // Docker's answers in CI (BAR-113 spec, section 2) and on a Mac.
        for message in [
            "failed to set up container networking: Bind for 127.0.0.1:33153 failed: port is \
             already allocated",
            "ports are not available: exposing port TCP 127.0.0.1:53231 -> 127.0.0.1:0: listen \
             tcp4 127.0.0.1:53231: bind: address already in use",
        ] {
            assert_eq!(tried(3, message).await, (vec![1, 2, 3], Ok(3)));
        }
    }

    #[tokio::test]
    async fn any_other_failure_is_not_tried_again() {
        let (tried, outcome) = tried(3, "no space left on device").await;

        assert_eq!(tried, [1]);
        assert!(outcome.unwrap_err().contains("no space left on device"));
    }

    #[tokio::test]
    async fn when_every_port_is_taken_the_last_failure_is_answered() {
        let (tried, outcome) = tried(4, "port is already allocated").await;

        assert_eq!(tried, [1, 2, 3]);
        assert!(outcome.unwrap_err().contains("port is already allocated"));
    }

    #[test]
    fn without_docker_the_failure_says_the_int_and_e2e_tests_need_it() {
        // What testcontainers answers when no Docker socket exists (BAR-4 plan, appendix A.7).
        let error = TestcontainersError::Client(ClientError::Init(
            DockerError::SocketNotFoundError("/var/run/docker.sock".to_owned()),
        ));

        let failure = start_failure("a Postgres container", &error);

        assert!(
            failure.starts_with("cannot start a Postgres container: "),
            "{failure}"
        );
        assert!(failure.contains("/var/run/docker.sock"), "{failure}");
        assert!(
            failure.ends_with("The int_ and e2e_ tests need Docker running."),
            "{failure}"
        );
    }

    #[test]
    fn each_port_is_published_on_the_loopback_address_alone() {
        let mut config = HostConfig::default();

        publish_on_loopback(&[
            (ContainerPort::Tcp(1025), None),
            (ContainerPort::Tcp(6379), Some(41234)),
        ])(&mut config);

        assert_eq!(config.publish_all_ports, Some(false));
        let bindings = config.port_bindings.unwrap();
        assert_eq!(bindings.len(), 2, "{bindings:?}");
        for (port, host_port) in [("1025/tcp", ""), ("6379/tcp", "41234")] {
            let [binding] = &bindings[port].as_ref().unwrap()[..] else {
                panic!("one binding of {port}: {bindings:?}");
            };
            assert_eq!(binding.host_ip.as_deref(), Some("127.0.0.1"));
            assert_eq!(binding.host_port.as_deref(), Some(host_port));
        }
    }
}
