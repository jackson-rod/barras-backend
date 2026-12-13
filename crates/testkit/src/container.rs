//! What every container of the testkit shares: its label, its port on the loopback address
//! alone, and the sentence a test fails with when it cannot start one.

use std::collections::HashMap;

use testcontainers::TestcontainersError;
use testcontainers::bollard::models::{HostConfig, PortBinding};
use testcontainers::core::ContainerPort;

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

#[cfg(test)]
mod tests {
    use testcontainers::bollard::errors::Error as DockerError;
    use testcontainers::core::error::ClientError;

    use super::*;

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
