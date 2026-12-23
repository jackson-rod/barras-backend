//! `both`: two reads at once, for the use cases, which take no runtime.

use std::future::poll_fn;
use std::pin::pin;
use std::task::Poll;

/// Runs two reads at once, on the task of the caller, and answers both once both have ended. A
/// module takes no runtime, whose `join!` would do this (BAR-26 plan S7).
pub async fn both<A: Future, B: Future>(first: A, second: B) -> (A::Output, B::Output) {
    let (mut first, mut second) = (pin!(first), pin!(second));
    let (mut of_first, mut of_second) = (None, None);
    poll_fn(move |context| {
        // A future that has answered is never polled again.
        if of_first.is_none() {
            of_first = answer(first.as_mut().poll(context));
        }
        if of_second.is_none() {
            of_second = answer(second.as_mut().poll(context));
        }
        match (of_first.take(), of_second.take()) {
            (Some(first), Some(second)) => Poll::Ready((first, second)),
            (first, second) => {
                (of_first, of_second) = (first, second);
                Poll::Pending
            }
        }
    })
    .await
}

fn answer<T>(poll: Poll<T>) -> Option<T> {
    match poll {
        Poll::Ready(answer) => Some(answer),
        Poll::Pending => None,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::task::{Context, Waker};

    use super::*;

    /// A future that answers once it has been polled `waits` times, and panics if polled again.
    async fn after<T>(waits: usize, answer: T) -> T {
        let mut left = waits;
        poll_fn(|_| {
            if left == 0 {
                return Poll::Ready(());
            }
            left -= 1;
            Poll::Pending
        })
        .await;
        answer
    }

    /// How many polls the future took, and its answer.
    fn polls<T>(future: impl Future<Output = T>) -> (usize, T) {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        for polls in 1..=10 {
            if let Poll::Ready(answer) = future.as_mut().poll(&mut context) {
                return (polls, answer);
            }
        }
        panic!("no answer in ten polls");
    }

    #[test]
    fn both_reads_run_at_once_and_both_end() {
        for (first, second, expected) in [(0, 0, 1), (3, 0, 4), (0, 3, 4), (2, 3, 4), (3, 2, 4)] {
            assert_eq!(
                polls(both(after(first, 'a'), after(second, 'b'))),
                (expected, ('a', 'b'))
            );
        }
    }

    #[test]
    fn neither_read_waits_for_the_other_to_start() {
        let started = Cell::new(false);
        let waits_for_it = poll_fn(|_| {
            if started.get() {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        });
        let starts = async { started.set(true) };
        assert_eq!(polls(both(waits_for_it, starts)).0, 2);
    }
}
