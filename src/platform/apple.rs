use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{CStr, c_char, c_void},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use block2::{Block, RcBlock, StackBlock};
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

use crate::{
    address,
    backend::{Backend, BackendFuture, PlatformEvent},
    error::{ConnectivityError, ErrorKind},
    types::{ConnectionType, InterfaceInfo, PlatformSnapshot},
};

type NwObject = *mut c_void;
type Addresses = HashMap<String, Vec<(IpAddr, Option<u8>)>>;

const NW_PATH_STATUS_SATISFIED: u32 = 1;
const NW_INTERFACE_TYPE_OTHER: u32 = 0;
const NW_INTERFACE_TYPE_WIFI: u32 = 1;
const NW_INTERFACE_TYPE_CELLULAR: u32 = 2;
const NW_INTERFACE_TYPE_WIRED: u32 = 3;
const NW_INTERFACE_TYPE_LOOPBACK: u32 = 4;

const SNAPSHOT_DEADLINE: Duration = Duration::from_secs(5);
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> NwObject;
    fn nw_path_monitor_set_queue(monitor: NwObject, queue: &DispatchQueue);
    fn nw_path_monitor_set_update_handler(monitor: NwObject, handler: &Block<dyn Fn(NwObject)>);
    fn nw_path_monitor_start(monitor: NwObject);
    fn nw_path_monitor_cancel(monitor: NwObject);
    fn nw_path_get_status(path: NwObject) -> u32;
    fn nw_path_is_expensive(path: NwObject) -> bool;
    fn nw_path_enumerate_interfaces<'a>(path: NwObject, block: &Block<dyn Fn(NwObject) -> u8 + 'a>);
    fn nw_interface_get_type(interface: NwObject) -> u32;
    fn nw_interface_get_name(interface: NwObject) -> *const c_char;
    fn nw_release(object: NwObject);
}

#[link(name = "CFNetwork", kind = "framework")]
unsafe extern "C" {
    fn CFNetworkCopySystemProxySettings() -> *mut c_void;
}

#[derive(Default)]
pub(crate) struct NativeBackend {
    watch: Mutex<Option<Watch>>,
}

struct Monitor(NwObject);

// SAFETY: os_objects are reference counted and safe to use and release from any thread.
unsafe impl Send for Monitor {}

impl Monitor {
    fn start(
        queue: &DispatchQueue,
        on_path: impl Fn(Path) + 'static,
    ) -> Result<Monitor, ConnectivityError> {
        // SAFETY: a plain constructor; a null result is checked.
        let raw = unsafe { nw_path_monitor_create() };
        if raw.is_null() {
            return Err(ErrorKind::Backend.into());
        }
        let handler = RcBlock::new(move |path: NwObject| on_path(read_path(path)));
        // SAFETY: `raw` is a live monitor; Network copies the block and retains the queue.
        unsafe {
            nw_path_monitor_set_queue(raw, queue);
            nw_path_monitor_set_update_handler(raw, &handler);
            nw_path_monitor_start(raw);
        }
        Ok(Monitor(raw))
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: cancel stops further updates; the release balances the create.
        unsafe {
            nw_path_monitor_cancel(self.0);
            nw_release(self.0);
        }
    }
}

struct Watch {
    _monitor: Monitor,
    sink: Arc<Mutex<Option<UnboundedSender<PlatformEvent>>>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}

type PathInterface = (String, u32);

#[derive(Default)]
struct Path {
    interfaces: Vec<PathInterface>,
    satisfied: bool,
    expensive: bool,
    ultra_constrained: bool,
}

fn ultra_constrained(path: NwObject) -> bool {
    // SAFETY: a valid C string; a missing symbol (before macOS and iOS 26) is null.
    let symbol = unsafe { libc::dlsym(RTLD_DEFAULT, c"nw_path_is_ultra_constrained".as_ptr()) };
    if symbol.is_null() {
        return false;
    }
    // SAFETY: the symbol has this signature in <Network/path.h>.
    let check =
        unsafe { std::mem::transmute::<*mut c_void, extern "C" fn(NwObject) -> bool>(symbol) };
    check(path)
}

fn read_path(path: NwObject) -> Path {
    // SAFETY: Network hands the handler a live path for the duration of the call.
    let satisfied = unsafe { nw_path_get_status(path) } == NW_PATH_STATUS_SATISFIED;
    if !satisfied {
        return Path::default();
    }
    let interfaces = RefCell::new(Vec::<PathInterface>::new());
    let block = StackBlock::new(|interface: NwObject| {
        // SAFETY: the interface is live during the enumeration; the name is a C string
        let (name, kind) = unsafe {
            let name = nw_interface_get_name(interface);
            let name = if name.is_null() {
                String::new()
            } else {
                CStr::from_ptr(name).to_string_lossy().into_owned()
            };
            (name, nw_interface_get_type(interface))
        };
        interfaces.borrow_mut().push((name, kind));
        1u8
    });
    // SAFETY: the path is live; the block outlives the synchronous enumeration.
    let expensive = unsafe {
        nw_path_enumerate_interfaces(path, &block);
        nw_path_is_expensive(path)
    };
    Path {
        interfaces: interfaces.into_inner(),
        satisfied,
        expensive,
        ultra_constrained: ultra_constrained(path),
    }
}

fn connection_type(name: &str, kind: u32) -> Option<ConnectionType> {
    match kind {
        NW_INTERFACE_TYPE_WIFI => Some(ConnectionType::Wifi),
        NW_INTERFACE_TYPE_CELLULAR => Some(ConnectionType::Cellular),
        NW_INTERFACE_TYPE_WIRED => Some(ConnectionType::Ethernet),
        NW_INTERFACE_TYPE_LOOPBACK => None,
        NW_INTERFACE_TYPE_OTHER
            if ["utun", "ipsec", "ppp", "tun", "tap"]
                .iter()
                .any(|prefix| name.starts_with(prefix)) =>
        {
            Some(ConnectionType::Vpn)
        }
        _ => Some(ConnectionType::Other),
    }
}

fn snapshot_from(path: &Path, addresses: &Addresses) -> PlatformSnapshot {
    let mut types: Vec<ConnectionType> = Vec::new();
    let mut vpn = false;
    let mut interfaces = Vec::new();
    for (name, kind) in &path.interfaces {
        let Some(connection) = connection_type(name, *kind) else {
            continue;
        };
        let (ip_address, subnet) = address::pick(addresses.get(name).cloned().unwrap_or_default());
        interfaces.push(InterfaceInfo {
            name: name.clone(),
            r#type: connection,
            ip_address,
            subnet,
            ..InterfaceInfo::default()
        });
        if connection == ConnectionType::Vpn {
            vpn = true;
        } else if !types.contains(&connection) {
            types.push(connection);
        }
    }
    if path.ultra_constrained {
        types.insert(0, ConnectionType::Satellite);
    }
    if vpn {
        types.push(ConnectionType::Vpn);
    }
    let interface = interfaces
        .iter()
        .find(|i| i.r#type != ConnectionType::Vpn)
        .or_else(|| interfaces.first())
        .cloned();
    PlatformSnapshot {
        types,
        interface,
        interfaces,
        is_expensive: path.expensive,
        captive_portal: false,
    }
}

fn prefix(mask: IpAddr) -> u8 {
    match mask {
        IpAddr::V4(mask) => u32::from(mask).count_ones() as u8,
        IpAddr::V6(mask) => u128::from(mask).count_ones() as u8,
    }
}

fn socket_address(raw: *const libc::sockaddr) -> Option<IpAddr> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: getifaddrs hands out sockaddrs whose family names their real type.
    unsafe {
        match i32::from((*raw).sa_family) {
            libc::AF_INET => {
                let address = raw.cast::<libc::sockaddr_in>().read_unaligned();
                Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(
                    address.sin_addr.s_addr,
                ))))
            }
            libc::AF_INET6 => {
                let address = raw.cast::<libc::sockaddr_in6>().read_unaligned();
                Some(IpAddr::V6(Ipv6Addr::from(address.sin6_addr.s6_addr)))
            }
            _ => None,
        }
    }
}

fn addresses() -> Addresses {
    let mut found = Addresses::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `head`, freed below.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return found;
    }
    let mut next = head;
    while !next.is_null() {
        // SAFETY: a node of the list getifaddrs returned, not yet freed.
        let entry = unsafe { &*next };
        if let Some(address) = socket_address(entry.ifa_addr) {
            // SAFETY: the name is a C string that lives as long as the list.
            let name = unsafe { CStr::from_ptr(entry.ifa_name) }
                .to_string_lossy()
                .into_owned();
            let mask = socket_address(entry.ifa_netmask).map(prefix);
            found.entry(name).or_default().push((address, mask));
        }
        next = entry.ifa_next;
    }
    // SAFETY: `head` came from getifaddrs and nothing borrows it now.
    unsafe { libc::freeifaddrs(head) };
    found
}

fn text(value: Option<Retained<NSString>>) -> Option<String> {
    value
        .map(|value| value.to_string())
        .filter(|value| !value.is_empty())
}

#[cfg(target_os = "macos")]
fn frequency(channel: isize, band: isize) -> Option<u32> {
    let channel = u32::try_from(channel).ok().filter(|c| *c > 0)?;
    match band {
        1 if channel == 14 => Some(2484),
        1 => Some(2407 + 5 * channel),
        2 => Some(5000 + 5 * channel),
        3 if channel == 2 => Some(5935),
        3 => Some(5950 + 5 * channel),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn radio(interface: &mut InterfaceInfo) {
    use objc2_core_wlan::CWWiFiClient;

    if interface.r#type != ConnectionType::Wifi {
        return;
    }
    // SAFETY: CoreWLAN's shared client and its getters are safe to call from any thread.
    unsafe {
        let name = NSString::from_str(&interface.name);
        let Some(wlan) = CWWiFiClient::sharedWiFiClient().interfaceWithName(Some(&name)) else {
            return;
        };
        interface.ssid = text(wlan.ssid());
        interface.bssid = text(wlan.bssid()).map(|bssid| bssid.to_lowercase());
        let rssi = wlan.rssiValue();
        interface.strength = (rssi < 0).then(|| address::strength_from_dbm(rssi as i32));
        let rate = wlan.transmitRate();
        interface.link_speed_mbps = (rate >= 1.0).then_some(rate as u32);
        interface.frequency_mhz = wlan
            .wlanChannel()
            .and_then(|channel| frequency(channel.channelNumber(), channel.channelBand().0));
    }
}

#[cfg(any(test, target_os = "ios"))]
fn generation(technology: &str) -> Option<crate::types::CellularGeneration> {
    use crate::types::CellularGeneration::*;
    let technology = technology.strip_prefix("CTRadioAccessTechnology")?;
    match technology {
        "GPRS" | "Edge" | "CDMA1x" => Some(Generation2),
        "WCDMA" | "HSDPA" | "HSUPA" | "CDMAEVDORev0" | "CDMAEVDORevA" | "CDMAEVDORevB"
        | "eHRPD" => Some(Generation3),
        "LTE" => Some(Generation4),
        "NRNSA" | "NR" => Some(Generation5),
        _ => None,
    }
}

#[cfg(target_os = "ios")]
fn radio(interface: &mut InterfaceInfo) {
    use objc2_core_telephony::CTTelephonyNetworkInfo;

    if interface.r#type != ConnectionType::Cellular {
        return;
    }
    // SAFETY: a new info object and a getter that returns a copy.
    let technologies =
        unsafe { CTTelephonyNetworkInfo::new().serviceCurrentRadioAccessTechnology() };
    interface.cellular_generation = technologies.and_then(|services| {
        services
            .allValues()
            .to_vec()
            .iter()
            .filter_map(|technology| generation(&technology.to_string()))
            .max_by_key(|generation| generation.as_str())
    });
}

fn enrich(path: &Path) -> PlatformSnapshot {
    let mut snapshot = snapshot_from(path, &addresses());
    for interface in snapshot
        .interfaces
        .iter_mut()
        .chain(&mut snapshot.interface)
    {
        radio(interface);
    }
    snapshot
}

#[cfg(target_os = "ios")]
async fn hotspot(snapshot: &mut PlatformSnapshot) {
    use objc2_network_extension::NEHotspotNetwork;

    if !snapshot.types.contains(&ConnectionType::Wifi) {
        return;
    }
    type Current = (Option<String>, Option<String>);
    let (sender, answer) = oneshot::channel::<Current>();
    let sender = Mutex::new(Some(sender));
    {
        let handler = RcBlock::new(move |network: *mut NEHotspotNetwork| {
            // SAFETY: the system passes nil or a network that lives for the call.
            let current = unsafe { network.as_ref() }.map_or((None, None), |network| {
                // SAFETY: plain getters on a live object.
                unsafe { (text(Some(network.SSID())), text(Some(network.BSSID()))) }
            });
            let sender = sender.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(sender) = sender {
                let _ = sender.send(current);
            }
        });
        // SAFETY: the block is copied by the system; without the entitlement it gets nil.
        unsafe { NEHotspotNetwork::fetchCurrentWithCompletionHandler(&handler) };
    }
    let Ok(Ok((ssid, bssid))) = tokio::time::timeout(Duration::from_secs(1), answer).await else {
        return;
    };
    for interface in snapshot
        .interfaces
        .iter_mut()
        .chain(&mut snapshot.interface)
    {
        if interface.r#type == ConnectionType::Wifi {
            interface.ssid = ssid.clone();
            interface.bssid = bssid.clone();
        }
    }
}

fn proxy_setting(
    settings: &NSDictionary<NSString, AnyObject>,
    scheme: &str,
) -> Option<(String, u16)> {
    let value = |key: &str| settings.objectForKey(&NSString::from_str(&format!("{scheme}{key}")));
    let enabled = value("Enable")?.downcast::<NSNumber>().ok()?;
    if enabled.integerValue() == 0 {
        return None;
    }
    let host = value("Proxy")?.downcast::<NSString>().ok()?.to_string();
    let port = value("Port")?.downcast::<NSNumber>().ok()?.integerValue();
    let port = u16::try_from(port).ok()?;
    (!host.is_empty()).then_some((host, port))
}

fn proxy_from(settings: &NSDictionary<NSString, AnyObject>, url: &str) -> Option<ureq::Proxy> {
    let scheme = if url.starts_with("https:") {
        "HTTPS"
    } else {
        "HTTP"
    };
    let (host, port) = proxy_setting(settings, scheme)?;
    let mut builder = ureq::Proxy::builder(ureq::ProxyProtocol::Http)
        .host(&host)
        .port(port);
    let exceptions = settings
        .objectForKey(&NSString::from_str("ExceptionsList"))
        .and_then(|list| list.downcast::<NSArray>().ok());
    if let Some(exceptions) = exceptions {
        for entry in exceptions.to_vec() {
            if let Ok(entry) = entry.downcast::<NSString>() {
                builder = builder.no_proxy(&entry.to_string());
            }
        }
    }
    builder
        .no_proxy("localhost")
        .no_proxy("127.0.0.1")
        .build()
        .ok()
}

pub(crate) fn system_proxy(url: &str) -> Option<ureq::Proxy> {
    // SAFETY: the Create Rule hands over one reference, or null.
    let raw = unsafe { CFNetworkCopySystemProxySettings() };
    // SAFETY: CFDictionary is toll-free bridged to NSDictionary, keyed by strings.
    let settings = unsafe { Retained::<NSDictionary<NSString, AnyObject>>::from_raw(raw.cast()) }?;
    proxy_from(&settings, url)
}

type Reply = Arc<Mutex<Option<oneshot::Sender<Result<Path, ConnectivityError>>>>>;

fn reply(slot: &Reply, answer: Result<Path, ConnectivityError>) {
    let sender = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(sender) = sender {
        let _ = sender.send(answer);
    }
}

async fn current_path() -> Result<Path, ConnectivityError> {
    let (sender, answer) = oneshot::channel();
    let slot: Reply = Arc::new(Mutex::new(Some(sender)));
    let queue = DispatchQueue::new("dev.supernsh.connectivity.snapshot", None);
    let on_path = slot.clone();
    let monitor = Monitor::start(&queue, move |path| reply(&on_path, Ok(path)))?;
    let on_deadline = slot.clone();
    let deadline = DispatchTime::try_from(SNAPSHOT_DEADLINE).unwrap_or(DispatchTime::FOREVER);
    let _ = queue.after(deadline, move || {
        reply(&on_deadline, Err(ErrorKind::Timeout.into()));
    });
    let result = answer
        .await
        .unwrap_or_else(|_| Err(ErrorKind::Backend.into()));
    drop(monitor);
    drop(queue);
    result
}

impl NativeBackend {
    fn lock(&self) -> MutexGuard<'_, Option<Watch>> {
        self.watch.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Backend for NativeBackend {
    fn snapshot(&self) -> BackendFuture<'_, Result<PlatformSnapshot, ConnectivityError>> {
        Box::pin(async move {
            let path = current_path().await?;
            if !path.satisfied {
                return Ok(PlatformSnapshot::default());
            }
            #[cfg_attr(not(target_os = "ios"), allow(unused_mut))]
            let mut snapshot = crate::rt::blocking(move || enrich(&path))
                .await
                .ok_or(ErrorKind::Backend)?;
            #[cfg(target_os = "ios")]
            hotspot(&mut snapshot).await;
            Ok(snapshot)
        })
    }

    fn watch(&self, sink: UnboundedSender<PlatformEvent>) -> Result<(), ConnectivityError> {
        let mut guard = self.lock();
        guard.take();
        let shared: Arc<Mutex<Option<UnboundedSender<PlatformEvent>>>> =
            Arc::new(Mutex::new(Some(sink)));
        let on_path = shared.clone();
        let queue: DispatchRetained<DispatchQueue> =
            DispatchQueue::new("dev.supernsh.connectivity.watch", None);
        let monitor = Monitor::start(&queue, move |_path| {
            let sink = on_path.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(sink) = sink.as_ref() {
                let _ = sink.send(PlatformEvent);
            }
        })?;
        *guard = Some(Watch {
            _monitor: monitor,
            sink: shared,
        });
        Ok(())
    }

    fn stop_watching(&self) {
        let watch = self.lock().take();
        drop(watch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(name: &str, kind: u32) -> PathInterface {
        (name.to_owned(), kind)
    }

    fn snapshot(interfaces: &[PathInterface], expensive: bool) -> PlatformSnapshot {
        let path = Path {
            interfaces: interfaces.to_vec(),
            satisfied: true,
            expensive,
            ultra_constrained: false,
        };
        snapshot_from(&path, &Addresses::new())
    }

    #[test]
    fn interface_types_map_to_connection_types() {
        assert_eq!(
            connection_type("en0", NW_INTERFACE_TYPE_WIFI),
            Some(ConnectionType::Wifi)
        );
        assert_eq!(
            connection_type("pdp_ip0", NW_INTERFACE_TYPE_CELLULAR),
            Some(ConnectionType::Cellular)
        );
        assert_eq!(
            connection_type("en5", NW_INTERFACE_TYPE_WIRED),
            Some(ConnectionType::Ethernet)
        );
        assert_eq!(connection_type("lo0", NW_INTERFACE_TYPE_LOOPBACK), None);
        assert_eq!(
            connection_type("utun3", NW_INTERFACE_TYPE_OTHER),
            Some(ConnectionType::Vpn)
        );
        assert_eq!(
            connection_type("bridge0", NW_INTERFACE_TYPE_OTHER),
            Some(ConnectionType::Other)
        );
    }

    #[test]
    fn a_vpn_is_appended_after_its_path() {
        let snapshot = snapshot(
            &[
                iface("utun3", NW_INTERFACE_TYPE_OTHER),
                iface("en0", NW_INTERFACE_TYPE_WIFI),
            ],
            false,
        );
        assert_eq!(
            snapshot.types,
            vec![ConnectionType::Wifi, ConnectionType::Vpn]
        );
        assert_eq!(snapshot.interface.expect("primary").name, "en0");
        assert_eq!(snapshot.interfaces.len(), 2);
    }

    #[test]
    fn nothing_but_loopback_is_nothing_live() {
        let snapshot = snapshot(&[iface("lo0", NW_INTERFACE_TYPE_LOOPBACK)], true);
        assert!(snapshot.types.is_empty());
        assert!(snapshot.interface.is_none());
        assert!(snapshot.is_expensive);
    }

    #[test]
    fn types_keep_path_order_without_duplicates() {
        let snapshot = snapshot(
            &[
                iface("en0", NW_INTERFACE_TYPE_WIFI),
                iface("pdp_ip0", NW_INTERFACE_TYPE_CELLULAR),
                iface("en1", NW_INTERFACE_TYPE_WIFI),
            ],
            true,
        );
        assert_eq!(
            snapshot.types,
            vec![ConnectionType::Wifi, ConnectionType::Cellular]
        );
        assert!(snapshot.is_expensive);
    }

    #[test]
    fn an_ultra_constrained_path_is_a_satellite_one() {
        let path = Path {
            interfaces: vec![iface("pdp_ip0", NW_INTERFACE_TYPE_CELLULAR)],
            satisfied: true,
            expensive: true,
            ultra_constrained: true,
        };
        assert_eq!(
            snapshot_from(&path, &Addresses::new()).types,
            vec![ConnectionType::Satellite, ConnectionType::Cellular]
        );
    }

    #[test]
    fn each_interface_carries_its_own_address() {
        let path = Path {
            interfaces: vec![
                iface("en0", NW_INTERFACE_TYPE_WIFI),
                iface("en1", NW_INTERFACE_TYPE_WIRED),
            ],
            satisfied: true,
            ..Path::default()
        };
        let addresses = Addresses::from([(
            "en1".to_owned(),
            vec![("10.0.0.7".parse().expect("address"), Some(24))],
        )]);
        let snapshot = snapshot_from(&path, &addresses);
        assert_eq!(snapshot.interface.expect("primary").ip_address, None);
        assert_eq!(
            snapshot.interfaces[1].ip_address.as_deref(),
            Some("10.0.0.7")
        );
        assert_eq!(
            snapshot.interfaces[1].subnet.as_deref(),
            Some("255.255.255.0")
        );
    }

    #[test]
    fn the_machine_has_addresses_to_read() {
        let found = addresses();
        assert!(
            found
                .values()
                .flatten()
                .any(|(address, mask)| address.is_loopback() && mask.is_some()),
            "{found:?}"
        );
    }

    #[test]
    fn radio_technologies_name_their_generation() {
        use crate::types::CellularGeneration::*;
        let named = |name: &str| generation(&format!("CTRadioAccessTechnology{name}"));
        assert_eq!(named("Edge"), Some(Generation2));
        assert_eq!(named("HSDPA"), Some(Generation3));
        assert_eq!(named("LTE"), Some(Generation4));
        assert_eq!(named("NRNSA"), Some(Generation5));
        assert_eq!(named("Unknown"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn wifi_channels_name_their_frequency() {
        assert_eq!(frequency(1, 1), Some(2412));
        assert_eq!(frequency(14, 1), Some(2484));
        assert_eq!(frequency(36, 2), Some(5180));
        assert_eq!(frequency(1, 3), Some(5955));
        assert_eq!(frequency(0, 2), None);
    }

    #[test]
    fn a_system_proxy_is_read_with_its_exceptions() {
        let keys =
            ["HTTPSEnable", "HTTPSProxy", "HTTPSPort", "ExceptionsList"].map(NSString::from_str);
        let exceptions = NSArray::from_retained_slice(&[NSString::from_str("*.local")]);
        let values: [Retained<AnyObject>; 4] = [
            NSNumber::new_isize(1).into(),
            NSString::from_str("proxy.test").into(),
            NSNumber::new_isize(3128).into(),
            exceptions.into(),
        ];
        let keys: Vec<&NSString> = keys.iter().map(|key| &**key).collect();
        let settings = NSDictionary::from_retained_objects(&keys, &values);
        let proxy = proxy_from(&settings, "https://a.test/").expect("a proxy");
        assert_eq!((proxy.host(), proxy.port()), ("proxy.test", 3128));
        let skips = |url: &str| proxy.is_no_proxy(&url.parse().expect("uri"));
        assert!(skips("https://printer.local/"));
        assert!(!skips("https://a.test/"));
        assert!(proxy_from(&settings, "http://a.test/").is_none());
    }

    #[tokio::test]
    async fn snapshot_resolves_once_within_its_deadline() {
        let result =
            tokio::time::timeout(Duration::from_secs(10), NativeBackend::default().snapshot())
                .await
                .expect("snapshot resolves");
        assert!(result.is_ok(), "{result:?}");
    }

    #[tokio::test]
    async fn watch_nudges_and_stop_watching_closes_the_stream() {
        let backend = NativeBackend::default();
        let (sink, mut events) = tokio::sync::mpsc::unbounded_channel();
        backend.watch(sink).expect("the monitor starts");
        let first = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
        assert!(matches!(first, Ok(Some(_))), "no initial update");
        backend.stop_watching();
        backend.stop_watching();
        let end = tokio::time::timeout(Duration::from_secs(5), async {
            while events.recv().await.is_some() {}
        })
        .await;
        assert!(end.is_ok(), "the stream did not close");
    }
}
