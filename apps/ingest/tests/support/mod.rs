//! What the tests of the jobs share: the lines a run logs, read back as JSON.

use std::future::Future;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;
use tracing_subscriber::fmt::MakeWriter;

/// Where the subscriber of a test writes its lines.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'writer> MakeWriter<'writer> for Capture {
    type Writer = Self;

    fn make_writer(&'writer self) -> Self::Writer {
        self.clone()
    }
}

/// What `future` gives, and the lines logged meanwhile, in JSON. The subscriber is the default of
/// this thread alone, which on the current-thread runtime of a test is where its tasks run too.
pub async fn logged<T>(future: impl Future<Output = T>) -> (T, Vec<Value>) {
    let capture = Capture::default();
    let output = {
        let _default = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .json()
                .with_writer(capture.clone())
                .finish(),
        );
        future.await
    };
    let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    let lines = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (output, lines)
}
