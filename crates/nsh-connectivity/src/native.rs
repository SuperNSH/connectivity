use std::sync::Arc;

use nsh_core::prelude::*;
use tokio::sync::{mpsc, watch};

use crate::{
    backend::{Backend, PlatformEvent},
    error::ConnectivityError,
    platform,
    types::{InterfaceInfo, PlatformSnapshot},
};

#[derive(JsObject, Clone, Debug)]
pub struct NativeInterface {
    pub name: String,
    pub kind: String,
    pub ip_address: Option<String>,
    pub subnet: Option<String>,
    pub ssid: Option<String>,
}

#[derive(JsObject, Clone, Debug)]
pub struct NativeSnapshot {
    pub types: Vec<String>,
    pub interface: Option<NativeInterface>,
    pub is_expensive: bool,
}

#[class]
pub struct NativeConnectivity {
    backend: Arc<dyn Backend>,
    events: Option<mpsc::UnboundedReceiver<PlatformEvent>>,
    stopped: watch::Sender<u64>,
}

#[class]
impl NativeConnectivity {
    pub fn new() -> NativeConnectivity {
        NativeConnectivity {
            backend: platform::default_backend(),
            events: None,
            stopped: watch::channel(0).0,
        }
    }

    pub async fn snapshot(this: Instance<Self>) -> Result<NativeSnapshot, JsError> {
        let backend = this.with(|native| native.backend.clone());
        let snapshot = backend.snapshot().await.map_err(into_js)?;
        Ok(to_native(snapshot))
    }

    pub async fn watch(this: Instance<Self>) -> Result<(), JsError> {
        let backend = this.with(|native| native.backend.clone());
        let (sink, events) = mpsc::unbounded_channel();
        backend.watch(sink).map_err(into_js)?;
        this.with_mut(|native| native.events = Some(events));
        Ok(())
    }

    pub async fn next_event(this: Instance<Self>) -> bool {
        let (events, mut stopped) =
            this.with_mut(|native| (native.events.take(), native.stopped.subscribe()));
        let Some(mut events) = events else {
            return false;
        };
        let event = tokio::select! {
            biased;
            _ = stopped.changed() => None,
            event = events.recv() => event,
        };
        if event.is_some() {
            this.with_mut(|native| {
                if native.events.is_none() {
                    native.events = Some(events);
                }
            });
        }
        event.is_some()
    }

    pub fn stop_watching(&mut self) {
        self.backend.stop_watching();
        self.events = None;
        self.stopped
            .send_modify(|epoch| *epoch = epoch.wrapping_add(1));
    }
}

impl Default for NativeConnectivity {
    fn default() -> Self {
        Self::new()
    }
}

fn into_js(error: ConnectivityError) -> JsError {
    JsError::Error(error.message().to_owned()).with_code(error.code())
}

fn to_native(snapshot: PlatformSnapshot) -> NativeSnapshot {
    NativeSnapshot {
        types: snapshot
            .types
            .iter()
            .map(|t| t.as_str().to_owned())
            .collect(),
        interface: snapshot.interface.map(|i: InterfaceInfo| NativeInterface {
            name: i.name,
            kind: i.r#type.as_str().to_owned(),
            ip_address: i.ip_address,
            subnet: i.subnet,
            ssid: i.ssid,
        }),
        is_expensive: snapshot.is_expensive,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{error::ErrorKind, types::ConnectionType};

    #[test]
    fn a_snapshot_crosses_as_ts_strings() {
        let native = to_native(PlatformSnapshot {
            types: vec![ConnectionType::Wifi, ConnectionType::Vpn],
            interface: Some(InterfaceInfo {
                name: "en0".to_owned(),
                r#type: ConnectionType::Wifi,
                ip_address: None,
                subnet: None,
                ssid: None,
            }),
            is_expensive: true,
        });
        assert_eq!(native.types, vec!["wifi", "vpn"]);
        let interface = native.interface.expect("interface crosses");
        assert_eq!(interface.kind, "wifi");
        assert_eq!(interface.name, "en0");
        assert!(native.is_expensive);
    }

    #[test]
    fn a_rejection_carries_the_code() {
        let error = into_js(ConnectivityError::new(ErrorKind::NotAvailable));
        assert_eq!(
            error,
            JsError::Error(ErrorKind::NotAvailable.message().to_owned())
                .with_code("ERR_CONNECTIVITY_NOT_AVAILABLE")
        );
    }
}
