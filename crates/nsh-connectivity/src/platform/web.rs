use std::cell::RefCell;
use std::future::ready;

use tokio::sync::mpsc::UnboundedSender;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};

use crate::backend::{Backend, BackendFuture, PlatformEvent};
use crate::error::{ConnectivityError, ErrorKind};
use crate::types::{ConnectionType, PlatformSnapshot};

pub(crate) struct NativeBackend;

enum Online {
    Yes,
    No,
    NoNavigator,
}

struct WatchState {
    target: web_sys::EventTarget,
    online: Closure<dyn FnMut()>,
    offline: Closure<dyn FnMut()>,
}

thread_local! {
    static WATCH: RefCell<Option<WatchState>> = const { RefCell::new(None) };
}

fn not_available() -> ConnectivityError {
    ConnectivityError::new(ErrorKind::NotAvailable)
}

fn backend() -> ConnectivityError {
    ConnectivityError::new(ErrorKind::Backend)
}

fn snapshot_for(online: Online) -> PlatformSnapshot {
    let types = match online {
        Online::Yes => vec![ConnectionType::Wifi],
        Online::No => Vec::new(),
        Online::NoNavigator => vec![ConnectionType::Unknown],
    };
    PlatformSnapshot {
        types,
        interface: None,
        is_expensive: false,
    }
}

fn read_online() -> Online {
    if let Some(window) = web_sys::window() {
        return if window.navigator().on_line() {
            Online::Yes
        } else {
            Online::No
        };
    }
    let global = js_sys::global();
    let navigator = match js_sys::Reflect::get(&global, &JsValue::from_str("navigator")) {
        Ok(value) if !value.is_null_or_undefined() => value,
        _ => return Online::NoNavigator,
    };
    if let Some(worker_navigator) = navigator.dyn_ref::<web_sys::WorkerNavigator>() {
        return if worker_navigator.on_line() {
            Online::Yes
        } else {
            Online::No
        };
    }
    match js_sys::Reflect::get(&navigator, &JsValue::from_str("onLine"))
        .ok()
        .and_then(|value| value.as_bool())
    {
        Some(true) => Online::Yes,
        Some(false) => Online::No,
        None => Online::NoNavigator,
    }
}

fn event_target() -> Option<web_sys::EventTarget> {
    if let Some(window) = web_sys::window() {
        return Some(window.into());
    }
    js_sys::global().dyn_into::<web_sys::EventTarget>().ok()
}

fn listener(sink: UnboundedSender<PlatformEvent>) -> Closure<dyn FnMut()> {
    Closure::<dyn FnMut()>::new(move || {
        let _ = sink.send(PlatformEvent);
    })
}

fn detach(state: &WatchState) {
    let _ = state
        .target
        .remove_event_listener_with_callback("online", state.online.as_ref().unchecked_ref());
    let _ = state
        .target
        .remove_event_listener_with_callback("offline", state.offline.as_ref().unchecked_ref());
}

fn stop_listening() {
    if let Some(state) = WATCH.with(|watch| watch.borrow_mut().take()) {
        detach(&state);
    }
}

impl Backend for NativeBackend {
    fn snapshot(&self) -> BackendFuture<'_, Result<PlatformSnapshot, ConnectivityError>> {
        Box::pin(ready(Ok(snapshot_for(read_online()))))
    }

    fn watch(&self, sink: UnboundedSender<PlatformEvent>) -> Result<(), ConnectivityError> {
        stop_listening();
        let target = event_target().ok_or_else(not_available)?;
        let online = listener(sink.clone());
        let offline = listener(sink);

        if target
            .add_event_listener_with_callback("online", online.as_ref().unchecked_ref())
            .is_err()
        {
            return Err(backend());
        }
        if target
            .add_event_listener_with_callback("offline", offline.as_ref().unchecked_ref())
            .is_err()
        {
            let _ = target
                .remove_event_listener_with_callback("online", online.as_ref().unchecked_ref());
            return Err(backend());
        }

        WATCH.with(|watch| {
            *watch.borrow_mut() = Some(WatchState {
                target,
                online,
                offline,
            })
        });
        Ok(())
    }

    fn stop_watching(&self) {
        stop_listening();
    }
}

#[cfg(test)]
mod tests {
    use super::{NativeBackend, Online, backend, not_available, snapshot_for};
    use crate::error::ErrorKind;
    use crate::types::ConnectionType;

    #[test]
    fn online_maps_to_wifi() {
        let snapshot = snapshot_for(Online::Yes);
        assert_eq!(snapshot.types, vec![ConnectionType::Wifi]);
    }

    #[test]
    fn offline_maps_to_nothing_live() {
        assert!(snapshot_for(Online::No).types.is_empty());
    }

    #[test]
    fn missing_navigator_maps_to_unknown() {
        let snapshot = snapshot_for(Online::NoNavigator);
        assert_eq!(snapshot.types, vec![ConnectionType::Unknown]);
    }

    #[test]
    fn snapshot_names_no_interface_and_is_never_expensive() {
        for online in [Online::Yes, Online::No, Online::NoNavigator] {
            let snapshot = snapshot_for(online);
            assert!(snapshot.interface.is_none());
            assert!(!snapshot.is_expensive);
        }
    }

    #[test]
    fn a_missing_event_target_is_not_available() {
        let error = not_available();
        assert_eq!(error.kind(), ErrorKind::NotAvailable);
        assert_eq!(error.status(), None);
        assert_eq!(error.code(), "ERR_CONNECTIVITY_NOT_AVAILABLE");
    }

    #[test]
    fn a_listener_refusal_is_backend_without_status() {
        let error = backend();
        assert_eq!(error.kind(), ErrorKind::Backend);
        assert_eq!(error.status(), None);
        assert_eq!(error.code(), "ERR_CONNECTIVITY_BACKEND");
    }

    #[test]
    fn native_backend_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<NativeBackend>();
    }
}
