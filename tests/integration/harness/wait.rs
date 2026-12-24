use std::time::Duration;

use tokio::time::{Instant, sleep};

/// How long a test waits on ERM or an upstream before failing.
pub const TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Polls `find` until it gives a value, or gives `None` once `TIMEOUT` passes.
pub async fn wait_for<T>(mut find: impl AsyncFnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let found = find().await;
        if found.is_some() || Instant::now() >= deadline {
            return found;
        }
        sleep(POLL_INTERVAL).await;
    }
}

/// Polls `is_done` until it holds; panics naming `what` once `TIMEOUT` passes.
pub async fn wait_until(what: &str, mut is_done: impl AsyncFnMut() -> bool) {
    let done = wait_for(async || is_done().await.then_some(())).await;
    done.unwrap_or_else(|| panic!("timed out waiting until {what}"));
}
