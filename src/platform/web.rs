use std::{
    cell::RefCell,
    collections::HashMap,
    future::ready,
    sync::atomic::{AtomicU32, Ordering},
};

use tokio::sync::mpsc::UnboundedSender;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

use crate::backend::{Backend, BackendFuture, PlatformEvent};
use crate::error::{ConnectivityError, ErrorKind};
use crate::types::{ConnectionType, PlatformSnapshot};

static NEXT: AtomicU32 = AtomicU32::new(0);

pub(crate) struct NativeBackend {
    id: u32,
}

impl Default for NativeBackend {
    fn default() -> Self {
        NativeBackend {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }
}

impl Drop for NativeBackend {
    fn drop(&mut self) {
        stop_listening(self.id);
    }
}

#[derive(Debug, Clone, Copy)]
enum Online {
    Yes,
    No,
    NoNavigator,
}

struct Listener {
    target: web_sys::EventTarget,
    event: &'static str,
    closure: Closure<dyn FnMut()>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self
            .target
            .remove_event_listener_with_callback(self.event, self.closure.as_ref().unchecked_ref());
    }
}

thread_local! {
    static WATCHES: RefCell<HashMap<u32, Vec<Listener>>> = const { RefCell::new(HashMap::new()) };
}

fn not_available() -> ConnectivityError {
    ConnectivityError::new(ErrorKind::NotAvailable)
}

fn backend() -> ConnectivityError {
    ConnectivityError::new(ErrorKind::Backend)
}

fn property(target: &JsValue, name: &str) -> Option<JsValue> {
    js_sys::Reflect::get(target, &JsValue::from_str(name))
        .ok()
        .filter(|value| !value.is_null() && !value.is_undefined())
}

fn navigator() -> Option<JsValue> {
    property(&js_sys::global(), "navigator")
}

fn connection() -> Option<JsValue> {
    property(&navigator()?, "connection")
}

fn snapshot_for(online: Online, radio: Option<&str>, save_data: bool) -> PlatformSnapshot {
    let types = match online {
        Online::Yes => vec![match radio {
            Some("wifi") => ConnectionType::Wifi,
            Some("cellular") => ConnectionType::Cellular,
            Some("ethernet") => ConnectionType::Ethernet,
            Some("bluetooth") => ConnectionType::Bluetooth,
            Some("wimax") => ConnectionType::WiMax,
            Some("other") => ConnectionType::Other,
            _ => ConnectionType::Unknown,
        }],
        Online::No => Vec::new(),
        Online::NoNavigator => vec![ConnectionType::Unknown],
    };
    let is_expensive = matches!(online, Online::Yes) && (save_data || radio == Some("cellular"));
    PlatformSnapshot {
        types,
        is_expensive,
        ..PlatformSnapshot::default()
    }
}

fn read() -> PlatformSnapshot {
    let online = match navigator()
        .and_then(|navigator| property(&navigator, "onLine"))
        .and_then(|value| value.as_bool())
    {
        Some(true) => Online::Yes,
        Some(false) => Online::No,
        None => Online::NoNavigator,
    };
    let connection = connection();
    let radio = connection
        .as_ref()
        .and_then(|connection| property(connection, "type"))
        .and_then(|value| value.as_string());
    let save_data = connection
        .as_ref()
        .and_then(|connection| property(connection, "saveData"))
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    snapshot_for(online, radio.as_deref(), save_data)
}

fn listen(
    target: web_sys::EventTarget,
    event: &'static str,
    sink: UnboundedSender<PlatformEvent>,
) -> Result<Listener, ConnectivityError> {
    let closure = Closure::<dyn FnMut()>::new(move || {
        let _ = sink.send(PlatformEvent);
    });
    target
        .add_event_listener_with_callback(event, closure.as_ref().unchecked_ref())
        .map_err(|_| backend())?;
    Ok(Listener {
        target,
        event,
        closure,
    })
}

fn stop_listening(id: u32) {
    let listeners = WATCHES.try_with(|watches| watches.borrow_mut().remove(&id));
    drop(listeners);
}

impl Backend for NativeBackend {
    fn snapshot(&self) -> BackendFuture<'_, Result<PlatformSnapshot, ConnectivityError>> {
        Box::pin(ready(Ok(read())))
    }

    fn watch(&self, sink: UnboundedSender<PlatformEvent>) -> Result<(), ConnectivityError> {
        stop_listening(self.id);
        let target = js_sys::global()
            .dyn_into::<web_sys::EventTarget>()
            .map_err(|_| not_available())?;
        let mut listeners = vec![
            listen(target.clone(), "online", sink.clone())?,
            listen(target, "offline", sink.clone())?,
        ];
        if let Some(changing) =
            connection().and_then(|value| value.dyn_into::<web_sys::EventTarget>().ok())
        {
            listeners.push(listen(changing, "change", sink)?);
        }
        WATCHES.with(|watches| watches.borrow_mut().insert(self.id, listeners));
        Ok(())
    }

    fn stop_watching(&self) {
        stop_listening(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::{NativeBackend, Online, backend, not_available, snapshot_for};
    use crate::backend::Backend;
    use crate::error::ErrorKind;
    use crate::types::ConnectionType;
    use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

    wasm_bindgen_test_configure!(run_in_browser);

    #[wasm_bindgen_test]
    fn online_takes_the_type_the_browser_names() {
        let named = |radio| snapshot_for(Online::Yes, radio, false).types;
        assert_eq!(named(Some("wifi")), vec![ConnectionType::Wifi]);
        assert_eq!(named(Some("cellular")), vec![ConnectionType::Cellular]);
        assert_eq!(named(Some("ethernet")), vec![ConnectionType::Ethernet]);
        assert_eq!(named(Some("mixed")), vec![ConnectionType::Unknown]);
        assert_eq!(named(None), vec![ConnectionType::Unknown]);
    }

    #[wasm_bindgen_test]
    fn cellular_and_data_saving_are_expensive() {
        assert!(snapshot_for(Online::Yes, Some("cellular"), false).is_expensive);
        assert!(snapshot_for(Online::Yes, Some("wifi"), true).is_expensive);
        assert!(!snapshot_for(Online::Yes, Some("wifi"), false).is_expensive);
        assert!(!snapshot_for(Online::No, Some("cellular"), true).is_expensive);
    }

    #[wasm_bindgen_test]
    fn offline_maps_to_nothing_live() {
        assert!(
            snapshot_for(Online::No, Some("wifi"), false)
                .types
                .is_empty()
        );
    }

    #[wasm_bindgen_test]
    fn missing_navigator_maps_to_unknown() {
        let snapshot = snapshot_for(Online::NoNavigator, None, false);
        assert_eq!(snapshot.types, vec![ConnectionType::Unknown]);
    }

    #[wasm_bindgen_test]
    fn refusals_carry_their_codes() {
        assert_eq!(not_available().code(), "ERR_CONNECTIVITY_NOT_AVAILABLE");
        assert_eq!(super::backend().kind(), ErrorKind::Backend);
        assert_eq!(backend().status(), None);
    }

    #[wasm_bindgen_test]
    fn stopping_one_watcher_leaves_the_other_listening() {
        let first = NativeBackend::default();
        let second = NativeBackend::default();
        let (sink, mut events) = tokio::sync::mpsc::unbounded_channel();
        first.watch(sink).expect("first watch");
        let (other, _other_events) = tokio::sync::mpsc::unbounded_channel();
        second.watch(other).expect("second watch");
        second.stop_watching();
        let online = web_sys::Event::new("online").expect("event");
        web_sys::window()
            .expect("window")
            .dispatch_event(&online)
            .expect("dispatch");
        assert!(events.try_recv().is_ok());
        first.stop_watching();
    }

    #[wasm_bindgen_test]
    fn native_backend_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<NativeBackend>();
    }
}
