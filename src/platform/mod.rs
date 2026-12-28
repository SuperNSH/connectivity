#[cfg(target_os = "android")]
mod android;
#[cfg(any(target_os = "android", all(test, not(target_arch = "wasm32"))))]
mod android_wire;
#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_bus;
#[cfg(any(
    test,
    not(any(
        target_vendor = "apple",
        target_os = "android",
        target_os = "linux",
        target_os = "windows",
        target_arch = "wasm32"
    ))
))]
mod unsupported;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_os = "windows")]
mod windows;

use std::sync::Arc;

use crate::backend::Backend;

#[cfg(target_os = "android")]
use android::NativeBackend;
#[cfg(target_vendor = "apple")]
use apple::NativeBackend;
#[cfg(target_os = "linux")]
use linux::NativeBackend;
#[cfg(not(any(
    target_vendor = "apple",
    target_os = "android",
    target_os = "linux",
    target_os = "windows",
    target_arch = "wasm32"
)))]
use unsupported::NativeBackend;
#[cfg(target_arch = "wasm32")]
use web::NativeBackend;
#[cfg(target_os = "windows")]
use windows::NativeBackend;

#[cfg(target_os = "android")]
pub(crate) use android::system_get;
#[cfg(target_vendor = "apple")]
pub(crate) use apple::system_proxy;

pub(crate) fn default_backend() -> Arc<dyn Backend> {
    Arc::new(NativeBackend::default())
}

#[cfg(all(
    test,
    any(target_vendor = "apple", target_os = "linux", target_os = "windows")
))]
mod tests {
    use std::time::Duration;
    use tokio::sync::mpsc::{error::TryRecvError, unbounded_channel};

    #[tokio::test]
    async fn a_second_watcher_leaves_the_first_one_open() {
        let first = super::default_backend();
        let second = super::default_backend();
        let (sink, mut events) = unbounded_channel();
        first.watch(sink).expect("first watch");
        let (other, _other_events) = unbounded_channel();
        second.watch(other).expect("second watch");
        second.stop_watching();
        tokio::time::sleep(Duration::from_secs(1)).await;
        let left = loop {
            match events.try_recv() {
                Ok(_) => continue,
                Err(error) => break error,
            }
        };
        assert_eq!(left, TryRecvError::Empty, "the first watch was closed");
        first.stop_watching();
    }
}
