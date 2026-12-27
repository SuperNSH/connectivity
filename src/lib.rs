#[cfg(not(target_arch = "wasm32"))]
mod address;
mod backend;
mod error;
mod fake;
mod native;
mod platform;
mod probe;
mod rt;
mod types;

use std::sync::{
    Arc, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicBool, Ordering},
};

use nsh_core::prelude::*;
use tokio::sync::{mpsc, watch};

pub use backend::{Backend, BackendFuture, PlatformEvent};
pub use error::{ConnectivityError, ErrorKind};
pub use fake::{FakeBackend, FakeProbe};
pub use native::{NativeConnectivity, NativeInterface, NativeSnapshot};
pub use probe::{HttpProbe, Probe, classify};
pub use types::{
    CellularGeneration, Configuration, ConnectionType, DEFAULT_REACHABILITY_URL, InterfaceInfo,
    NetworkDetails, NetworkState, PlatformSnapshot, ProbeOutcome, Reachability,
};

use types::{listed, state_of};

#[native_module("nsh-connectivity/native")]
fn native(registry: &mut Registry) {
    registry.class::<NativeConnectivity>();
}

#[derive(Clone)]
pub struct Connectivity {
    inner: Arc<Inner>,
}

struct Inner {
    backend: Arc<dyn Backend>,
    probe: Arc<dyn Probe>,
    config: Mutex<Configuration>,
    shared: Mutex<Shared>,
    stop: watch::Sender<u64>,
}

type Answer = Option<Result<NetworkState, ConnectivityError>>;

#[derive(Default)]
struct Shared {
    current: Option<NetworkState>,
    types: Option<Vec<ConnectionType>>,
    reach: (Reachability, bool),
    hub: Option<Arc<Hub>>,
    inflight: Option<watch::Receiver<Answer>>,
}

struct Hub {
    states: watch::Sender<NetworkState>,
    types: watch::Sender<Vec<ConnectionType>>,
    watching: AtomicBool,
}

#[derive(Debug)]
pub struct ConnectivityStream {
    rx: watch::Receiver<Vec<ConnectionType>>,
    last: Option<Vec<ConnectionType>>,
}

impl ConnectivityStream {
    pub async fn next(&mut self) -> Option<Vec<ConnectionType>> {
        loop {
            let types = self.rx.borrow_and_update().clone();
            if self.last.as_ref() != Some(&types) {
                self.last = Some(types.clone());
                return Some(types);
            }
            if self.rx.changed().await.is_err() {
                return None;
            }
        }
    }
}

impl Default for Connectivity {
    fn default() -> Self {
        Self::new()
    }
}

impl Connectivity {
    pub fn new() -> Self {
        Self::build(platform::default_backend(), Arc::new(HttpProbe))
    }

    pub fn with_backend(backend: impl Backend + 'static) -> Self {
        Self::build(Arc::new(backend), Arc::new(HttpProbe))
    }

    #[must_use]
    pub fn with_probe(self, probe: impl Probe + 'static) -> Self {
        let config = self.config();
        let built = Self::build(self.inner.backend.clone(), Arc::new(probe));
        built.configure(config);
        built
    }

    fn build(backend: Arc<dyn Backend>, probe: Arc<dyn Probe>) -> Self {
        Connectivity {
            inner: Arc::new(Inner {
                backend,
                probe,
                config: Mutex::new(Configuration::default()),
                shared: Mutex::new(Shared::default()),
                stop: watch::channel(0).0,
            }),
        }
    }

    pub async fn check_connectivity(&self) -> Result<Vec<ConnectionType>, ConnectivityError> {
        let snapshot = self.guarded(self.inner.backend.snapshot()).await?;
        Ok(listed(&snapshot.types))
    }

    pub async fn fetch(&self, interface: Option<&str>) -> Result<NetworkState, ConnectivityError> {
        if interface == Some("") {
            return Err(ErrorKind::InvalidArgument.into());
        }
        let snapshot = self.guarded(self.inner.backend.snapshot()).await?;
        let state = self.absorb(&snapshot, None);
        let Some(name) = interface else {
            return Ok(state);
        };
        let primary = snapshot.interface.as_ref().filter(|i| i.name == name);
        if let Some(found) = primary {
            return Ok(NetworkState {
                connection_type: found.r#type,
                ..state
            });
        }
        let found = snapshot
            .interfaces
            .iter()
            .find(|i| i.name == name)
            .ok_or(ErrorKind::UnknownInterface)?;
        let alone = PlatformSnapshot {
            types: vec![found.r#type],
            interface: Some(found.clone()),
            is_expensive: found.r#type == ConnectionType::Cellular,
            ..PlatformSnapshot::default()
        };
        Ok(state_of(&alone, Reachability::Unknown, false))
    }

    pub async fn refresh(&self) -> Result<NetworkState, ConnectivityError> {
        self.guarded(async {
            loop {
                let (mut answer, leader) = {
                    let mut shared = self.shared();
                    match &shared.inflight {
                        Some(rx) if rx.has_changed().is_ok() => (rx.clone(), None),
                        _ => {
                            let (tx, rx) = watch::channel(None);
                            shared.inflight = Some(rx.clone());
                            (rx, Some(tx))
                        }
                    }
                };
                if let Some(tx) = leader {
                    let clear = ClearInflight(&self.inner);
                    let result = self.guarded(self.cycle()).await;
                    drop(clear);
                    tx.send_replace(Some(result.clone()));
                    return result;
                }
                if let Ok(value) = answer.wait_for(Option::is_some).await {
                    return value.clone().unwrap_or(Err(ErrorKind::Cancelled.into()));
                }
            }
        })
        .await
    }

    pub async fn state(&self) -> Result<NetworkState, ConnectivityError> {
        {
            let shared = self.shared();
            let watched = shared
                .hub
                .as_ref()
                .is_some_and(|hub| hub.watching.load(Ordering::SeqCst));
            if watched && let Some(current) = &shared.current {
                return Ok(current.clone());
            }
        }
        self.fetch(None).await
    }

    pub fn configure(&self, config: Configuration) {
        *self
            .inner
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = config;
    }

    pub fn config(&self) -> Configuration {
        self.inner
            .config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub async fn subscribe(&self) -> Result<watch::Receiver<NetworkState>, ConnectivityError> {
        self.hub(|hub| hub.states.subscribe()).await
    }

    pub async fn on_connectivity_changed(&self) -> Result<ConnectivityStream, ConnectivityError> {
        let rx = self.hub(|hub| hub.types.subscribe()).await?;
        Ok(ConnectivityStream { rx, last: None })
    }

    pub fn stop(&self) {
        self.inner
            .stop
            .send_modify(|epoch| *epoch = epoch.wrapping_add(1));
        let hub = self.shared().hub.take();
        if hub.is_some_and(|hub| hub.watching.load(Ordering::SeqCst)) {
            self.inner.backend.stop_watching();
        }
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.inner.shared()
    }

    async fn guarded<T>(
        &self,
        work: impl Future<Output = Result<T, ConnectivityError>>,
    ) -> Result<T, ConnectivityError> {
        let mut stop = self.inner.stop.subscribe();
        tokio::select! {
            biased;
            _ = stop.changed() => Err(ErrorKind::Cancelled.into()),
            result = work => result,
        }
    }

    async fn cycle(&self) -> Result<NetworkState, ConnectivityError> {
        let snapshot = self.inner.backend.snapshot().await?;
        if snapshot.types.is_empty() {
            return Ok(self.absorb(&snapshot, None));
        }
        let outcome = self.run_probe().await;
        Ok(self.absorb(&snapshot, Some(outcome)))
    }

    async fn run_probe(&self) -> ProbeOutcome {
        let config = self.config();
        let probe = self
            .inner
            .probe
            .probe(&config.reachability_url, config.reachability_timeout);
        tokio::select! {
            outcome = probe => outcome,
            _ = rt::sleep(config.reachability_timeout) => ProbeOutcome::Unreachable,
        }
    }

    fn absorb(&self, snapshot: &PlatformSnapshot, outcome: Option<ProbeOutcome>) -> NetworkState {
        let mut shared = self.shared();
        let same_path = shared.types.as_deref() == Some(snapshot.types.as_slice());
        let reach = match outcome {
            Some(ProbeOutcome::Reachable) => (Reachability::Reachable, false),
            Some(ProbeOutcome::CaptivePortal) => (Reachability::Unreachable, true),
            Some(ProbeOutcome::Unreachable) => (Reachability::Unreachable, false),
            None if same_path => shared.reach,
            None => (Reachability::Unknown, false),
        };
        let state = state_of(snapshot, reach.0, reach.1);
        shared.reach = reach;
        shared.types = Some(snapshot.types.clone());
        shared.current = Some(state.clone());
        if let Some(hub) = &shared.hub {
            hub.publish(&state, listed(&snapshot.types));
        }
        state
    }

    async fn hub<R>(&self, take: impl FnOnce(&Hub) -> R) -> Result<R, ConnectivityError> {
        if let Some(hub) = &self.shared().hub {
            return Ok(take(hub));
        }
        let fresh = self.fetch(None).await?;
        let config = self.config();
        let mut shared = self.shared();
        if let Some(hub) = &shared.hub {
            return Ok(take(hub));
        }
        let (sink, events) = mpsc::unbounded_channel();
        let nudge = sink.clone();
        let watching = self.inner.backend.watch(sink).is_ok();
        let current = shared.current.clone().unwrap_or(fresh);
        if watching
            && config.probe_on_events
            && current.is_connected
            && current.is_internet_reachable == Reachability::Unknown
        {
            let _ = nudge.send(PlatformEvent);
        }
        drop(nudge);
        let types = listed(shared.types.as_deref().unwrap_or_default());
        let hub = Arc::new(Hub {
            states: watch::channel(current).0,
            types: watch::channel(types).0,
            watching: AtomicBool::new(watching),
        });
        let taken = take(&hub);
        if watching {
            let task = event_loop(
                Connectivity {
                    inner: self.inner.clone(),
                },
                hub.clone(),
                events,
                self.inner.stop.subscribe(),
            );
            if rt::spawn(task).is_err() {
                self.inner.backend.stop_watching();
                return Err(ErrorKind::NotAvailable.into());
            }
        }
        shared.hub = Some(hub);
        Ok(taken)
    }

    fn retire(&self, hub: &Arc<Hub>) -> bool {
        let mut shared = self.shared();
        if hub.states.receiver_count() > 0 || hub.types.receiver_count() > 0 {
            return false;
        }
        if shared.hub.as_ref().is_some_and(|h| Arc::ptr_eq(h, hub)) {
            shared.hub = None;
            self.inner.backend.stop_watching();
        }
        true
    }

    async fn on_change(&self) -> Result<(), ConnectivityError> {
        let snapshot = self.inner.backend.snapshot().await?;
        let outcome = if self.config().probe_on_events && !snapshot.types.is_empty() {
            Some(self.run_probe().await)
        } else {
            None
        };
        self.absorb(&snapshot, outcome);
        Ok(())
    }
}

impl Inner {
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Hub {
    fn publish(&self, state: &NetworkState, types: Vec<ConnectionType>) {
        self.states.send_if_modified(|now| {
            let changed = now != state;
            if changed {
                *now = state.clone();
            }
            changed
        });
        self.types.send_if_modified(|now| {
            let changed = *now != types;
            if changed {
                *now = types;
            }
            changed
        });
    }

    async fn unsubscribed(&self) {
        self.states.closed().await;
        self.types.closed().await;
    }
}

struct ClearInflight<'a>(&'a Inner);

impl Drop for ClearInflight<'_> {
    fn drop(&mut self) {
        self.0.shared().inflight = None;
    }
}

async fn event_loop(
    connectivity: Connectivity,
    hub: Arc<Hub>,
    mut events: mpsc::UnboundedReceiver<PlatformEvent>,
    mut stop: watch::Receiver<u64>,
) {
    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => return,
            _ = hub.unsubscribed() => {
                if connectivity.retire(&hub) {
                    return;
                }
                continue;
            }
            event = events.recv() => if event.is_none() {
                return;
            },
        }
        let mut open = true;
        loop {
            let debounce = connectivity.config().debounce;
            tokio::select! {
                biased;
                _ = stop.changed() => return,
                event = events.recv() => match event {
                    Some(_) => continue,
                    None => {
                        open = false;
                        break;
                    }
                },
                _ = rt::sleep(debounce) => break,
            }
        }
        tokio::select! {
            biased;
            _ = stop.changed() => return,
            _ = connectivity.on_change() => {}
        }
        if !open {
            return;
        }
    }
}
