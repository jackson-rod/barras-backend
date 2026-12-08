//! A client that never reads and floods pings, on a real socket (the security audit of the
//! gateway): every ping it sends queues a pong that cannot be written, so the server must bound
//! what it keeps for writing, and the session must still end by its handshake's deadline.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream};
use tokio::time::{Instant, timeout};

use crate::session::{Limits, Timings};
use crate::tests::fakes::Fixture;
use crate::tests::served::serve;

/// How much the flood sends: far more than any buffer the server should keep.
const FLOOD_BYTES: usize = 32 * 1024 * 1024;

/// The most the process may grow while the server takes the flood.
const MOST_GROWTH_KIB: u64 = 12 * 1024;

/// The resident memory of this process, in KiB: nextest runs each test in a process of its own.
fn resident_kib() -> u64 {
    let pid = std::process::id().to_string();
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

/// A socket upgraded at `url`, which reads only the 101, with a small receive buffer so that the
/// server's writes block as soon as possible.
async fn upgraded(url: &str) -> TcpStream {
    let address = url.trim_start_matches("ws://").split('/').next().unwrap();
    let socket = TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    let mut stream = socket.connect(address.parse().unwrap()).await.unwrap();
    stream
        .write_all(
            b"GET /api/v1/realtime HTTP/1.1\r\nHost: barras\r\nConnection: Upgrade\r\n\
              Upgrade: websocket\r\nSec-WebSocket-Version: 13\r\n\
              Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        )
        .await
        .unwrap();
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).await.unwrap();
        head.push(byte[0]);
    }
    assert!(head.starts_with(b"HTTP/1.1 101"), "{head:?}");
    stream
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_floods_pings_and_never_reads_holds_no_more_than_the_write_limit() {
    // The spec's 5 seconds, so that the flood has time to grow even in the instrumented build of
    // `just test-cov` on a busy machine.
    let timings = Timings::SPEC;
    let handshake = timings.handshake;
    // No message budget, which would close the socket long before: what is under test is the
    // bound on what the socket keeps for writing.
    let limits = Limits {
        message_burst: u32::MAX,
        ..Limits::SPEC
    };
    let fixture = Fixture::with_limits(timings, limits).await;
    let url = serve(&fixture.gateway).await;
    let mut stream = upgraded(&url).await;
    let upgraded_at = Instant::now();
    // Masked pings of 125 bytes, with a zero mask key; each asks for a pong of 125 bytes.
    let mut ping = vec![0x89_u8, 0x80 | 125, 0, 0, 0, 0];
    ping.extend(std::iter::repeat_n(b'p', 125));
    let batch: Vec<u8> = ping
        .iter()
        .copied()
        .cycle()
        .take(ping.len() * 512)
        .collect();
    let before = resident_kib();

    // Through `write`, which writes nothing when it gives up: a stall, while the server is slow
    // to read, never cuts a ping in two, so the flood goes on after it until its time is up.
    let mut sent = 0;
    let mut at = 0;
    while sent < FLOOD_BYTES && upgraded_at.elapsed() < handshake - Duration::from_secs(1) {
        match timeout(Duration::from_millis(200), stream.write(&batch[at..])).await {
            Ok(Ok(0) | Err(_)) => break,
            Ok(Ok(written)) => {
                sent += written;
                at = (at + written) % batch.len();
            }
            Err(_) => {}
        }
    }
    let after = resident_kib();

    let grown = after.saturating_sub(before);
    eprintln!(
        "sent {} MiB of pings; the process grew {grown} KiB",
        sent >> 20
    );
    // A machine that takes the whole flood sends 32 MiB, against which a pong kept for each ping
    // would grow the process far past the bound; a busy one sends less, and still more than this.
    assert!(sent >= 4 * 1024 * 1024, "only {sent} bytes were sent");
    assert!(grown < MOST_GROWTH_KIB, "the process grew {grown} KiB");
    // The refusal at the deadline cannot be written either: the session ends by the deadline
    // and the close's grace.
    let ended_by = upgraded_at + handshake + Timings::SPEC.close_grace + Duration::from_secs(1);
    while fixture.open_sessions() > 0 {
        assert!(
            Instant::now() < ended_by,
            "the session outlived its handshake"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
