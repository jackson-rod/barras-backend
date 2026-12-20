//! A future dropped at one of its waits, as a request's is when its app closes the connection.

use std::future::poll_fn;
use std::pin::pin;
use std::task::Poll;

/// Polls `future` each time it asks to be, and drops it at its `wait`-th wait, the first being 1;
/// whether it finished before.
pub async fn dropped_at_wait(wait: usize, future: impl Future) -> bool {
    let mut future = pin!(future);
    let mut waited = 0;
    poll_fn(|context| {
        if future.as_mut().poll(context).is_ready() {
            return Poll::Ready(true);
        }
        waited += 1;
        if waited == wait {
            return Poll::Ready(false);
        }
        Poll::Pending
    })
    .await
}
