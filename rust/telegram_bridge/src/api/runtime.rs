//! The threads of this library, its own: nothing is shared with the app's bridge.

use std::future::Future;
use std::panic::AssertUnwindSafe;

use flutter_rust_bridge::for_generated::{
    lazy_static, NoOpErrorListener, SimpleAsyncRuntime, SimpleExecutor, SimpleHandler,
    SimpleThreadPool,
};
use flutter_rust_bridge::{frb, DefaultHandler};
use telegram_core::client::{Failure, FailureKind};

lazy_static! {
    // Read by the generated code instead of its own, which takes a thread a core.
    pub static ref FLUTTER_RUST_BRIDGE_HANDLER: DefaultHandler<SimpleThreadPool> = {
        #[allow(clippy::expect_used)]
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("telegram")
            .enable_all()
            .build()
            .expect("the threads of the library");
        SimpleHandler::new(
            SimpleExecutor::new(
                NoOpErrorListener,
                // No call uses it: each is async or sync.
                SimpleThreadPool(threadpool::ThreadPool::new(1)),
                SimpleAsyncRuntime(AssertUnwindSafe(runtime)),
            ),
            NoOpErrorListener,
        )
    };
}

/// Runs one call as a task of its own: a panic inside fails that call alone, as
/// `Network`, which blames no chat.
#[frb(ignore)]
pub(crate) async fn guard<T: Send + 'static>(
    work: impl Future<Output = Result<T, Failure>> + Send + 'static,
) -> Result<T, Failure> {
    tokio::spawn(work)
        .await
        .unwrap_or_else(|_| Err(Failure::of(FailureKind::Network)))
}
