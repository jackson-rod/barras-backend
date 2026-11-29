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
/// `port` on the loopback address alone, at `host_port`, or at a port Docker picks when it is
/// `None`.
pub(crate) fn publish_on_loopback(
    port: ContainerPort,
    host_port: Option<u16>,
) -> impl Fn(&mut HostConfig) + Send + Sync + 'static {
    move |config: &mut HostConfig| {
        let binding = PortBinding {
            host_ip: Some("127.0.0.1".to_owned()),
            host_port: Some(host_port.map(|port| port.to_string()).unwrap_or_default()),
        };
        config.publish_all_ports = Some(false);
        config.port_bindings = Some(HashMap::from([(port.to_string(), Some(vec![binding]))]));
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
    fn a_port_is_published_on_the_loopback_address_alone() {
        let mut picked = HostConfig::default();
        let mut fixed = HostConfig::default();

        publish_on_loopback(ContainerPort::Tcp(6379), None)(&mut picked);
        publish_on_loopback(ContainerPort::Tcp(6379), Some(41234))(&mut fixed);

        for (config, host_port) in [(picked, ""), (fixed, "41234")] {
            assert_eq!(config.publish_all_ports, Some(false));
            let bindings = config.port_bindings.unwrap();
            let [binding] = &bindings["6379/tcp"].as_ref().unwrap()[..] else {
                panic!("one binding: {bindings:?}");
            };
            assert_eq!(binding.host_ip.as_deref(), Some("127.0.0.1"));
            assert_eq!(binding.host_port.as_deref(), Some(host_port));
        }
    }
}
