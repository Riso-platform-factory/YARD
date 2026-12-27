use super::*;
use futures::{FutureExt, poll};
use std::hash::DefaultHasher;

#[test]
fn byte_keys_sample_the_start_middle_and_end() {
    let hash = |offset: usize| {
        let mut bytes = vec![0; 1024];
        bytes[offset] = 1;
        let mut hasher = DefaultHasher::new();
        SourceKey(ImageSource::Bytes(bytes.into())).hash(&mut hasher);
        hasher.finish()
    };
    for position in [0, 512, 1023] {
        assert_ne!(hash(position), hash(128));
    }
}

#[test]
fn slots_are_fifo_even_if_a_waiter_is_cancelled_after_wakeup() {
    futures::executor::block_on(async {
        let slots = Semaphore::new(1);
        let acquire = || slots.acquire();
        let permit = acquire().await;
        let mut first = Box::pin(acquire());
        let mut second = Box::pin(acquire());
        assert!(poll!(&mut first).is_pending());
        assert!(poll!(&mut second).is_pending());
        drop(permit);
        assert!(
            acquire().now_or_never().is_none(),
            "a new arrival jumped the queue"
        );
        drop(first);
        let permit = second
            .now_or_never()
            .expect("next waiter inherits the slot");
        drop(permit);
        assert!(acquire().now_or_never().is_some());
    });
}
