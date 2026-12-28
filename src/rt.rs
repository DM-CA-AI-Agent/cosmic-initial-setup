// SPDX-License-Identifier: GPL-3.0-only

//! The tokio runtime which D-Bus and other programs are driven on, and the
//! connections to the buses that the pages share.

use std::sync::LazyLock;
use tokio::sync::OnceCell;
use tokio::task::JoinHandle;

static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("failed to start the async runtime")
});

pub fn spawn<T: Send + 'static>(future: impl Future<Output = T> + Send + 'static) -> JoinHandle<T> {
    RUNTIME.spawn(future)
}

/// The shared connection to the system bus.
pub async fn system_bus() -> zbus::Result<zbus::Connection> {
    static CONNECTION: OnceCell<zbus::Connection> = OnceCell::const_new();
    CONNECTION
        .get_or_try_init(zbus::Connection::system)
        .await
        .cloned()
}
