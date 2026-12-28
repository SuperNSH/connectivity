use std::{
    ffi::c_void,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
};

use tokio::sync::mpsc::UnboundedSender;
use windows::{
    Networking::{
        Connectivity::{
            ConnectionProfile, NetworkConnectivityLevel, NetworkCostType, NetworkInformation,
            NetworkStatusChangedEventHandler,
        },
        NetworkOperators::MobileBroadbandModem,
    },
    Security::Authorization::AppCapabilityAccess::{AppCapability, AppCapabilityAccessStatus},
    Win32::{
        Foundation::HANDLE,
        NetworkManagement::{
            IpHelper::{
                GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
                GET_ADAPTERS_ADDRESSES_FLAGS, GetAdaptersAddresses, GetIfEntry2,
                IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2,
            },
            Ndis::NdisPhysicalMediumBluetooth,
            WiFi::{
                DOT11_BSS_TYPE, DOT11_SSID, WLAN_BSS_LIST, WLAN_CONNECTION_ATTRIBUTES,
                WLAN_INTF_OPCODE, dot11_BSS_type_any, wlan_intf_opcode_current_connection,
            },
        },
        Networking::WinSock::{
            AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS,
        },
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{BOOL, GUID, HSTRING, s, w},
};

use crate::{
    address,
    backend::{Backend, BackendFuture, PlatformEvent},
    error::{ConnectivityError, ErrorKind},
    types::{CellularGeneration, ConnectionType, InterfaceInfo, PlatformSnapshot},
};

#[derive(Default)]
pub(crate) struct NativeBackend {
    watch: Mutex<Option<Watch>>,
}

const IF_TYPE_ETHERNET: u32 = 6;
const IF_TYPE_PPP: u32 = 23;
const IF_TYPE_PROP_VIRTUAL: u32 = 53;
const IF_TYPE_IEEE80211: u32 = 71;
const IF_TYPE_TUNNEL: u32 = 131;
const IF_TYPE_WWANPP: u32 = 243;
const IF_TYPE_WWANPP2: u32 = 244;

const ERROR_BUFFER_OVERFLOW: u32 = 111;
const HARDWARE_INTERFACE: u8 = 1;

struct Watch {
    token: i64,
    sink: Arc<Mutex<Option<UnboundedSender<PlatformEvent>>>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let _ = NetworkInformation::RemoveNetworkStatusChanged(self.token);
    }
}

fn hresult(error: windows::core::Error) -> ConnectivityError {
    ConnectivityError::new(ErrorKind::Backend).with_status(i64::from(error.code().0))
}

fn iana_type(if_type: u32) -> ConnectionType {
    match if_type {
        IF_TYPE_ETHERNET => ConnectionType::Ethernet,
        IF_TYPE_IEEE80211 => ConnectionType::Wifi,
        IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => ConnectionType::Cellular,
        IF_TYPE_TUNNEL | IF_TYPE_PPP | IF_TYPE_PROP_VIRTUAL => ConnectionType::Vpn,
        _ => ConnectionType::Other,
    }
}

fn strength(connection: ConnectionType) -> u8 {
    match connection {
        ConnectionType::Ethernet => 6,
        ConnectionType::Wifi => 5,
        ConnectionType::Cellular => 4,
        ConnectionType::Bluetooth => 3,
        ConnectionType::Other => 2,
        ConnectionType::Vpn => 1,
        _ => 0,
    }
}

fn ordered(mut types: Vec<ConnectionType>, primary: Option<ConnectionType>) -> Vec<ConnectionType> {
    types.sort_by_key(|t| {
        let first = Some(*t) == primary && *t != ConnectionType::Vpn;
        std::cmp::Reverse((first, strength(*t)))
    });
    types.dedup();
    types
}

fn counted(kind: ConnectionType, hardware: bool, internet: bool) -> bool {
    internet
        || hardware
        || matches!(
            kind,
            ConnectionType::Vpn | ConnectionType::Cellular | ConnectionType::Bluetooth
        )
}

fn generation(class: u32) -> Option<CellularGeneration> {
    const NEW_RADIO: u32 = 64 | 128;
    const LTE: u32 = 32 | 4_194_304;
    const THIRD: u32 = 4 | 8 | 16 | 131_072 | 262_144 | 524_288 | 1_048_576 | 2_097_152;
    const SECOND: u32 = 1 | 2 | 65_536;
    [
        (NEW_RADIO, CellularGeneration::Generation5),
        (LTE, CellularGeneration::Generation4),
        (THIRD, CellularGeneration::Generation3),
        (SECOND, CellularGeneration::Generation2),
    ]
    .into_iter()
    .find(|(bits, _)| class & bits != 0)
    .map(|(_, generation)| generation)
}

struct Adapter {
    guid: u128,
    name: String,
    index: u32,
    addresses: Vec<(IpAddr, Option<u8>)>,
    link_speed_mbps: Option<u32>,
}

fn parse_guid(name: &str) -> Option<u128> {
    let hex: String = name.chars().filter(char::is_ascii_hexdigit).collect();
    (hex.len() == 32)
        .then(|| u128::from_str_radix(&hex, 16).ok())
        .flatten()
}

fn socket_address(socket: &SOCKET_ADDRESS) -> Option<IpAddr> {
    let raw = socket.lpSockaddr;
    if raw.is_null() {
        return None;
    }
    // SAFETY: the system hands out sockaddrs whose family names their real type.
    unsafe {
        let family = (*raw).sa_family;
        if family == AF_INET {
            let address = raw.cast::<SOCKADDR_IN>().read_unaligned();
            let octets = address.sin_addr.S_un.S_addr.to_ne_bytes();
            Some(IpAddr::V4(Ipv4Addr::from(octets)))
        } else if family == AF_INET6 {
            let address = raw.cast::<SOCKADDR_IN6>().read_unaligned();
            Some(IpAddr::V6(Ipv6Addr::from(address.sin6_addr.u.Byte)))
        } else {
            None
        }
    }
}

fn adapters() -> Vec<Adapter> {
    let flags = GET_ADAPTERS_ADDRESSES_FLAGS(
        GAA_FLAG_SKIP_ANYCAST.0 | GAA_FLAG_SKIP_MULTICAST.0 | GAA_FLAG_SKIP_DNS_SERVER.0,
    );
    let mut size = 16 * 1024u32;
    let mut buffer = Vec::<u64>::new();
    let mut status = ERROR_BUFFER_OVERFLOW;
    for _ in 0..3 {
        buffer.resize((size as usize).div_ceil(8), 0);
        // SAFETY: the buffer is 8-byte aligned and at least `size` bytes long.
        status = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC.0),
                flags,
                None,
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
            )
        };
        if status != ERROR_BUFFER_OVERFLOW {
            break;
        }
    }
    let mut found = Vec::new();
    if status != 0 {
        return found;
    }
    let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !next.is_null() {
        // SAFETY: a node of the list the call wrote into `buffer`, which is still alive.
        let entry = unsafe { &*next };
        next = entry.Next;
        // SAFETY: both strings are NUL terminated and live in `buffer`.
        let (guid, name) = unsafe {
            (
                entry.AdapterName.to_string(),
                entry.FriendlyName.to_string(),
            )
        };
        let Some(guid) = guid.ok().as_deref().and_then(parse_guid) else {
            continue;
        };
        let mut addresses = Vec::new();
        let mut unicast = entry.FirstUnicastAddress;
        while !unicast.is_null() {
            // SAFETY: as above.
            let address = unsafe { &*unicast };
            if let Some(ip) = socket_address(&address.Address) {
                addresses.push((ip, Some(address.OnLinkPrefixLength)));
            }
            unicast = address.Next;
        }
        let speed = entry.TransmitLinkSpeed;
        found.push(Adapter {
            guid,
            name: name.unwrap_or_default(),
            // SAFETY: the union always holds the length and index pair.
            index: unsafe { entry.Anonymous1.Anonymous.IfIndex },
            addresses,
            link_speed_mbps: (speed != u64::MAX && speed >= 1_000_000)
                .then(|| u32::try_from(speed / 1_000_000).unwrap_or(u32::MAX)),
        });
    }
    found
}

fn hardware_and_medium(index: u32) -> (bool, bool) {
    let mut row = MIB_IF_ROW2 {
        InterfaceIndex: index,
        ..MIB_IF_ROW2::default()
    };
    // SAFETY: the row names the interface by index and is otherwise zeroed.
    if unsafe { GetIfEntry2(&mut row) }.0 != 0 {
        return (true, false);
    }
    (
        row.InterfaceAndOperStatusFlags._bitfield & HARDWARE_INTERFACE != 0,
        row.PhysicalMediumType == NdisPhysicalMediumBluetooth,
    )
}

type Symbol = unsafe extern "system" fn() -> isize;
type Open = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
type Close = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
type Query = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    WLAN_INTF_OPCODE,
    *const c_void,
    *mut u32,
    *mut *mut c_void,
    *mut i32,
) -> u32;
type BssList = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    *const DOT11_SSID,
    DOT11_BSS_TYPE,
    BOOL,
    *const c_void,
    *mut *mut WLAN_BSS_LIST,
) -> u32;
type Free = unsafe extern "system" fn(*const c_void);

#[derive(Clone, Copy)]
struct WlanApi {
    open: Open,
    close: Close,
    query: Query,
    bss_list: BssList,
    free: Free,
}

// why: Windows Server ships without wlanapi.dll, so a load-time import would stop the app.
fn wlan_api() -> Option<WlanApi> {
    static API: OnceLock<Option<WlanApi>> = OnceLock::new();
    *API.get_or_init(|| {
        // SAFETY: a system library by name, searched for in System32 only.
        let module =
            unsafe { LoadLibraryExW(w!("wlanapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .ok()?;
        // SAFETY: each symbol is transmuted to its signature in wlanapi.h.
        unsafe {
            Some(WlanApi {
                open: std::mem::transmute::<Symbol, Open>(GetProcAddress(
                    module,
                    s!("WlanOpenHandle"),
                )?),
                close: std::mem::transmute::<Symbol, Close>(GetProcAddress(
                    module,
                    s!("WlanCloseHandle"),
                )?),
                query: std::mem::transmute::<Symbol, Query>(GetProcAddress(
                    module,
                    s!("WlanQueryInterface"),
                )?),
                bss_list: std::mem::transmute::<Symbol, BssList>(GetProcAddress(
                    module,
                    s!("WlanGetNetworkBssList"),
                )?),
                free: std::mem::transmute::<Symbol, Free>(GetProcAddress(
                    module,
                    s!("WlanFreeMemory"),
                )?),
            })
        }
    })
}

#[derive(Default)]
struct AccessPoint {
    bssid: Option<String>,
    strength: Option<u8>,
    frequency_mhz: Option<u32>,
}

// why: without location consent these WLAN calls show a system prompt on Windows 11.
fn may_read_access_point() -> bool {
    AppCapability::Create(&HSTRING::from("wiFiControl"))
        .and_then(|capability| capability.CheckAccess())
        .is_ok_and(|status| status == AppCapabilityAccessStatus::Allowed)
}

fn access_point(interface: u128) -> AccessPoint {
    let mut found = AccessPoint::default();
    if !may_read_access_point() {
        return found;
    }
    let Some(api) = wlan_api() else {
        return found;
    };
    let guid = GUID::from_u128(interface);
    let mut handle = HANDLE::default();
    let mut version = 0;
    // SAFETY: out pointers to live locals; the handle is closed below.
    if unsafe { (api.open)(2, std::ptr::null(), &mut version, &mut handle) } != 0 {
        return found;
    }
    let mut size = 0;
    let mut data: *mut c_void = std::ptr::null_mut();
    let mut value_type = 0;
    // SAFETY: `data` receives a buffer that is freed below.
    let status = unsafe {
        (api.query)(
            handle,
            &guid,
            wlan_intf_opcode_current_connection,
            std::ptr::null(),
            &mut size,
            &mut data,
            &mut value_type,
        )
    };
    let mut address = None;
    if status == 0 && !data.is_null() {
        if size as usize >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
            // SAFETY: the opcode returns WLAN_CONNECTION_ATTRIBUTES and the size was checked.
            let connection = unsafe { &*data.cast::<WLAN_CONNECTION_ATTRIBUTES>() };
            let association = &connection.wlanAssociationAttributes;
            address = Some(association.dot11Bssid);
            found.bssid = address::mac(&association.dot11Bssid);
            found.strength = u8::try_from(association.wlanSignalQuality.min(100)).ok();
        }
        // SAFETY: allocated by the query above.
        unsafe { (api.free)(data) };
    }
    if let Some(address) = address {
        let mut list: *mut WLAN_BSS_LIST = std::ptr::null_mut();
        // SAFETY: a null SSID lists every network; `list` is freed below.
        let status = unsafe {
            (api.bss_list)(
                handle,
                &guid,
                std::ptr::null(),
                dot11_BSS_type_any,
                BOOL(0),
                std::ptr::null(),
                &mut list,
            )
        };
        if status == 0 && !list.is_null() {
            // SAFETY: the list holds `dwNumberOfItems` entries until it is freed.
            unsafe {
                let entries = std::slice::from_raw_parts(
                    (*list).wlanBssEntries.as_ptr(),
                    (*list).dwNumberOfItems as usize,
                );
                found.frequency_mhz = entries
                    .iter()
                    .find(|entry| entry.dot11Bssid == address)
                    .map(|entry| entry.ulChCenterFrequency / 1000);
                (api.free)(list.cast());
            }
        }
    }
    // SAFETY: the handle opened above, closed once.
    unsafe { (api.close)(handle, std::ptr::null()) };
    found
}

fn profile_type(profile: &ConnectionProfile) -> Result<ConnectionType, windows::core::Error> {
    if profile.IsWlanConnectionProfile()? {
        return Ok(ConnectionType::Wifi);
    }
    if profile.IsWwanConnectionProfile()? {
        return Ok(ConnectionType::Cellular);
    }
    Ok(iana_type(profile.NetworkAdapter()?.IanaInterfaceType()?))
}

fn carrier() -> Option<String> {
    let name = MobileBroadbandModem::GetDefault()
        .and_then(|modem| modem.CurrentNetwork())
        .and_then(|network| network.RegisteredProviderName())
        .ok()?
        .to_string();
    (!name.is_empty()).then_some(name)
}

fn describe(
    profile: &ConnectionProfile,
    kind: ConnectionType,
    adapter: Option<&Adapter>,
) -> Result<InterfaceInfo, windows::core::Error> {
    let mut interface = InterfaceInfo {
        r#type: kind,
        ..InterfaceInfo::default()
    };
    match adapter {
        Some(adapter) => {
            interface.name = adapter.name.clone();
            (interface.ip_address, interface.subnet) = address::pick(adapter.addresses.clone());
            interface.link_speed_mbps = adapter.link_speed_mbps;
        }
        None => interface.name = profile.ProfileName()?.to_string(),
    }
    let bars = profile
        .GetSignalBars()
        .and_then(|bars| bars.Value())
        .ok()
        .map(|bars| bars.min(5) * 20);
    if profile.IsWlanConnectionProfile()? {
        interface.ssid = profile
            .WlanConnectionProfileDetails()
            .and_then(|details| details.GetConnectedSsid())
            .ok()
            .map(|ssid| ssid.to_string())
            .filter(|ssid| !ssid.is_empty());
        let point = adapter.map(|a| access_point(a.guid)).unwrap_or_default();
        interface.bssid = point.bssid;
        interface.frequency_mhz = point.frequency_mhz;
        interface.strength = point.strength.or(bars);
    }
    if profile.IsWwanConnectionProfile()? {
        interface.strength = bars;
        interface.cellular_generation = profile
            .WwanConnectionProfileDetails()
            .and_then(|details| details.GetCurrentDataClass())
            .ok()
            .and_then(|class| generation(class.0));
        interface.carrier = carrier();
    }
    Ok(interface)
}

fn read() -> Result<PlatformSnapshot, windows::core::Error> {
    let adapters = adapters();
    let internet = NetworkInformation::GetInternetConnectionProfile().ok();
    let internet_id = internet
        .as_ref()
        .and_then(|profile| profile.NetworkAdapter().ok())
        .and_then(|adapter| adapter.NetworkAdapterId().ok())
        .map(|id| id.to_u128());

    let profiles = NetworkInformation::GetConnectionProfiles()?;
    let mut live = Vec::new();
    for index in 0..profiles.Size()? {
        let profile = profiles.GetAt(index)?;
        if profile.GetNetworkConnectivityLevel()? == NetworkConnectivityLevel::None {
            continue;
        }
        let id = profile
            .NetworkAdapter()
            .and_then(|adapter| adapter.NetworkAdapterId())
            .ok()
            .map(|id| id.to_u128());
        let adapter = adapters.iter().find(|a| Some(a.guid) == id);
        let mut kind = profile_type(&profile)?;
        let (hardware, bluetooth) = adapter.map_or((true, false), |a| hardware_and_medium(a.index));
        if bluetooth {
            kind = ConnectionType::Bluetooth;
        }
        let is_internet = id.is_some() && id == internet_id;
        if !counted(kind, hardware, is_internet) {
            continue;
        }
        live.push((is_internet, describe(&profile, kind, adapter)?));
    }
    live.sort_by_key(|(is_internet, interface)| {
        let vpn = interface.r#type == ConnectionType::Vpn;
        (
            vpn,
            !is_internet,
            std::cmp::Reverse(strength(interface.r#type)),
        )
    });
    let interfaces: Vec<InterfaceInfo> = live.into_iter().map(|(_, i)| i).collect();
    let primary = interfaces.first().cloned();
    let types = ordered(
        interfaces.iter().map(|i| i.r#type).collect(),
        primary.as_ref().map(|i| i.r#type),
    );

    let mut snapshot = PlatformSnapshot {
        types,
        interface: primary,
        interfaces,
        is_expensive: false,
        captive_portal: false,
    };
    if let Some(internet) = internet {
        let cost = internet.GetConnectionCost()?;
        let cost_type = cost.NetworkCostType()?;
        let metered = cost_type == NetworkCostType::Fixed || cost_type == NetworkCostType::Variable;
        snapshot.is_expensive = metered || cost.Roaming()?;
        snapshot.captive_portal = internet.GetNetworkConnectivityLevel()?
            == NetworkConnectivityLevel::ConstrainedInternetAccess;
    }
    Ok(snapshot)
}

impl NativeBackend {
    fn lock(&self) -> MutexGuard<'_, Option<Watch>> {
        self.watch.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Backend for NativeBackend {
    fn snapshot(&self) -> BackendFuture<'_, Result<PlatformSnapshot, ConnectivityError>> {
        Box::pin(async {
            crate::rt::blocking(|| read().map_err(hresult))
                .await
                .unwrap_or_else(|| Err(ErrorKind::Backend.into()))
        })
    }

    fn watch(&self, sink: UnboundedSender<PlatformEvent>) -> Result<(), ConnectivityError> {
        self.stop_watching();
        let shared = Arc::new(Mutex::new(Some(sink)));
        let on_change = shared.clone();
        let handler = NetworkStatusChangedEventHandler::new(move |_sender| {
            let sink = on_change.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(sink) = sink.as_ref() {
                let _ = sink.send(PlatformEvent);
            }
            Ok(())
        });
        let token = NetworkInformation::NetworkStatusChanged(&handler).map_err(hresult)?;
        *self.lock() = Some(Watch {
            token,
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

    #[test]
    fn iana_types_map_to_connection_types() {
        assert_eq!(iana_type(6), ConnectionType::Ethernet);
        assert_eq!(iana_type(71), ConnectionType::Wifi);
        assert_eq!(iana_type(243), ConnectionType::Cellular);
        assert_eq!(iana_type(131), ConnectionType::Vpn);
        assert_eq!(iana_type(1), ConnectionType::Other);
    }

    #[test]
    fn types_sort_strongest_first_with_vpn_last() {
        assert_eq!(
            ordered(
                vec![
                    ConnectionType::Vpn,
                    ConnectionType::Wifi,
                    ConnectionType::Ethernet,
                    ConnectionType::Wifi
                ],
                None
            ),
            vec![
                ConnectionType::Ethernet,
                ConnectionType::Wifi,
                ConnectionType::Vpn
            ]
        );
    }

    #[test]
    fn the_internet_connection_leads_the_types() {
        assert_eq!(
            ordered(
                vec![ConnectionType::Ethernet, ConnectionType::Wifi],
                Some(ConnectionType::Wifi)
            ),
            vec![ConnectionType::Wifi, ConnectionType::Ethernet]
        );
    }

    #[test]
    fn an_idle_virtual_adapter_is_not_a_connection() {
        assert!(!counted(ConnectionType::Ethernet, false, false));
        assert!(counted(ConnectionType::Ethernet, false, true));
        assert!(counted(ConnectionType::Ethernet, true, false));
        assert!(counted(ConnectionType::Vpn, false, false));
    }

    #[test]
    fn data_classes_name_their_generation() {
        assert_eq!(generation(2), Some(CellularGeneration::Generation2));
        assert_eq!(generation(8), Some(CellularGeneration::Generation3));
        assert_eq!(generation(32), Some(CellularGeneration::Generation4));
        assert_eq!(generation(32 | 64), Some(CellularGeneration::Generation5));
        assert_eq!(generation(0), None);
    }

    #[test]
    fn adapters_carry_their_addresses() {
        assert!(adapters().iter().any(|adapter| {
            adapter
                .addresses
                .iter()
                .any(|(ip, prefix)| ip.is_loopback() && prefix.is_some())
        }));
    }

    #[test]
    fn adapter_names_parse_as_guids() {
        assert_eq!(
            parse_guid("{00000000-0000-0000-0000-0000000000FF}"),
            Some(255)
        );
        assert_eq!(parse_guid("loopback"), None);
    }

    #[test]
    fn a_missing_wireless_interface_yields_nothing() {
        let point = access_point(0);
        assert!(point.bssid.is_none() && point.frequency_mhz.is_none());
    }

    #[test]
    fn a_failed_call_carries_its_hresult() {
        let error = hresult(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x8007_0005_u32 as i32,
        )));
        assert_eq!(error.kind(), ErrorKind::Backend);
        assert_eq!(error.status(), Some(0x8007_0005_u32 as i32 as i64));
    }

    #[tokio::test]
    async fn snapshot_resolves_once() {
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            NativeBackend::default().snapshot(),
        )
        .await
        .expect("snapshot resolves");
        assert!(result.is_ok(), "{result:?}");
    }
}
