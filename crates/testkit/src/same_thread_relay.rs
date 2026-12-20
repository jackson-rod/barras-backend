//! A relay to a server of this machine, on the thread of the test that connects through it.

use std::io;
use std::net::Ipv4Addr;

use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::{Handle, RuntimeFlavor};

/// Starts a relay from a port of `127.0.0.1`, which it returns, to the port `target` of the same
/// address, for as long as the runtime lives. Its tasks run on the test's own thread, so they move
/// nothing while the test runs: an answer reaches the test only after the test has waited for it,
/// at least once, however fast the server and however slow the machine.
///
/// That holds on a runtime of one thread, which `#[tokio::test]` builds; any other is refused.
pub(crate) async fn same_thread_relay(target: u16) -> u16 {
    assert_eq!(
        Handle::current().runtime_flavor(),
        RuntimeFlavor::CurrentThread,
        "a relay on the test's thread needs a runtime of one thread"
    );
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (near, _) = listener.accept().await.unwrap();
            // A connection that fails closes both its ends, which the test's client reports.
            tokio::spawn(relay(near, target));
        }
    });
    port
}

async fn relay(mut near: TcpStream, target: u16) -> io::Result<()> {
    let mut far = TcpStream::connect((Ipv4Addr::LOCALHOST, target)).await?;
    // Each end sends at once, as the driver and the server do without a relay between them.
    near.set_nodelay(true)?;
    far.set_nodelay(true)?;
    copy_bidirectional(&mut near, &mut far).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener};
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::thread;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    use super::same_thread_relay;

    /// Long enough for a server of this machine to get a question sent straight to it. A slower
    /// machine can only make the test pass when it should fail, never the other way round.
    const WHILE_THE_TEST_RUNS: Duration = Duration::from_millis(200);

    #[tokio::test]
    async fn no_answer_arrives_before_the_test_waits_for_it() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (got_it, questions) = channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut question = [0];
            stream.read_exact(&mut question).unwrap();
            got_it.send(question).unwrap();
            stream.write_all(b"!").unwrap();
        });

        let relay = same_thread_relay(port).await;
        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, relay))
            .await
            .unwrap();
        client.write_all(b"?").await.unwrap();

        // Blocks this thread, as a test that runs without a wait holds it.
        let while_the_test_ran = questions.recv_timeout(WHILE_THE_TEST_RUNS);
        assert_eq!(while_the_test_ran, Err(RecvTimeoutError::Timeout));

        let mut answer = [0];
        client.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"!");
        assert_eq!(questions.recv(), Ok(*b"?"));
        server.join().unwrap();
    }

    #[test]
    #[should_panic(expected = "a runtime of one thread")]
    fn a_runtime_of_several_threads_is_refused() {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(same_thread_relay(0));
    }
}
