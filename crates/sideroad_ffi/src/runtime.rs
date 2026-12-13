use std::future::Future;
use std::sync::LazyLock;

use tokio::runtime::{Builder, Runtime};

use crate::error::{Result, SideroadError};

/// Runtime shared by every operation started from Swift.
static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    Builder::new_multi_thread()
        .enable_all()
        .thread_name("sideroad")
        .build()
        .expect("failed to start the Tokio runtime")
});

/// Runs `future` on the shared runtime and waits for its result.
///
/// The returned future does not depend on Tokio, so it can be polled by the
/// executor UniFFI uses for Swift `async` calls.
pub(crate) async fn spawn<F, T>(future: F) -> Result<T>
where
    F: Future<Output = Result<T>> + Send + 'static,
    T: Send + 'static,
{
    RUNTIME
        .spawn(future)
        .await
        .map_err(|e| SideroadError::failed(format!("The operation stopped unexpectedly: {e}")))?
}

/// Like [`spawn`], for operations whose callbacks block their thread while
/// waiting for the user (two-factor code, certificate reset confirmation).
///
/// The future runs on a dedicated blocking thread, so waiting there does not
/// stall the other tasks of the runtime.
pub(crate) async fn spawn_blocking<F, Fut, T>(make_future: F) -> Result<T>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = Result<T>>,
    T: Send + 'static,
{
    let handle = RUNTIME.handle().clone();
    RUNTIME
        .spawn_blocking(move || handle.block_on(make_future()))
        .await
        .map_err(|e| SideroadError::failed(format!("The operation stopped unexpectedly: {e}")))?
}

/// Waits for a future from Swift while on a blocking thread.
///
/// Only call this from a closure run by [`spawn_blocking`].
pub(crate) fn wait_for<F: Future>(future: F) -> F::Output {
    futures::executor::block_on(future)
}

/// Runs `future` to completion on a new single-threaded runtime, for futures
/// that are not `Send`. Blocks the calling thread.
pub(crate) fn block_on_current_thread<F: Future>(future: F) -> F::Output {
    Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("failed to start a Tokio runtime")
        .block_on(future)
}
