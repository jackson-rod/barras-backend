//! A port for a container that a test stops and starts again.

use std::hash::{BuildHasher, RandomState};
use std::net::{Ipv4Addr, TcpListener};
use std::ops::Range;

/// Ports that nothing hands out by itself. The system gives a connection or a listener that names
/// no port one from 32768 up on Linux and from 49152 up on macOS, and Docker does the same for a
/// container, so a port from there can be taken at any time, a stopped container's included.
const UNASSIGNED: Range<u16> = 20_000..30_000;

/// A port of `127.0.0.1` for a container that must keep it while it is stopped: free now, and
/// one that neither Docker nor the system gives to anything else. The search starts at a random
/// port, so that tests that run at once, each in its own process, rarely pick the same.
pub fn restart_port() -> u16 {
    let ports = UNASSIGNED.len();
    let first = RandomState::new().hash_one(()) as usize % ports;
    UNASSIGNED
        .cycle()
        .skip(first)
        .take(ports)
        .find(|&port| TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok())
        .unwrap_or_else(|| panic!("no port of 127.0.0.1 in {UNASSIGNED:?} is free"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_is_free_and_below_those_the_system_hands_out() {
        for _ in 0..100 {
            let port = restart_port();

            assert!(UNASSIGNED.contains(&port), "{port}");
            assert!(port < 32_768, "{port}");
            TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        }
    }
}
