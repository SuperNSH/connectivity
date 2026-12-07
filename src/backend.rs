use std::{future::Future, pin::Pin};

use crate::{error::ConnectivityError, types::PlatformSnapshot};

#[cfg(not(target_arch = "wasm32"))]
pub type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
#[cfg(target_arch = "wasm32")]
pub type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformEvent;

pub trait Backend: Send + Sync {
    fn snapshot(&self) -> BackendFuture<'_, Result<PlatformSnapshot, ConnectivityError>>;

    fn watch(
        &self,
        sink: tokio::sync::mpsc::UnboundedSender<PlatformEvent>,
    ) -> Result<(), ConnectivityError>;

    fn stop_watching(&self);
}
