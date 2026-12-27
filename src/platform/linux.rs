use std::{
    collections::HashMap,
    io,
    net::IpAddr,
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use futures_util::StreamExt;
use netdev::{Interface, interface::types::InterfaceType};
use netlink_sys::{AsyncSocket, AsyncSocketExt, SocketAddr, TokioSocket, protocols::NETLINK_ROUTE};
use tokio::{sync::mpsc::UnboundedSender, task::AbortHandle};
use zbus::MessageStream;

use super::linux_bus;
use crate::{
    address,
    backend::{Backend, BackendFuture, PlatformEvent},
    error::{ConnectivityError, ErrorKind},
    types::{ConnectionType, InterfaceInfo, PlatformSnapshot},
};

#[derive(Default)]
pub(crate) struct NativeBackend {
    watch: Mutex<Option<Watch>>,
}

const SNAPSHOT_DEADLINE: Duration = Duration::from_secs(5);

// why: rtnetlink group bits for links, IPv4 and IPv6 addresses and routes.
const GROUPS: u32 = 0x1 | 0x10 | 0x40 | 0x100 | 0x400;
const ENOBUFS: i32 = 105;

const ROUTE_UP: u32 = 0x1;
const ROUTE_REJECT: u32 = 0x200;
const TUN_DEVICE: u32 = 0x1;

struct Watch(AbortHandle);

impl Drop for Watch {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default, Clone)]
struct Facts {
    metric: Option<u64>,
    physical: bool,
    devtype: Option<String>,
    tun_flags: Option<u32>,
    lower: Option<ConnectionType>,
}

fn io_error(err: io::Error) -> ConnectivityError {
    match err.raw_os_error() {
        Some(errno) => ConnectivityError::new(ErrorKind::Backend).with_status(i64::from(errno)),
        None => ConnectivityError::new(ErrorKind::Backend),
    }
}

fn connection_type(iface: &Interface) -> Option<ConnectionType> {
    if iface.is_loopback() {
        return None;
    }
    match iface.if_type {
        InterfaceType::Ethernet
        | InterfaceType::Ethernet3Megabit
        | InterfaceType::FastEthernetT
        | InterfaceType::FastEthernetFx
        | InterfaceType::GigabitEthernet => Some(ConnectionType::Ethernet),
        InterfaceType::Wireless80211 => Some(ConnectionType::Wifi),
        InterfaceType::Wwan | InterfaceType::Wwanpp | InterfaceType::Wwanpp2 => {
            Some(ConnectionType::Cellular)
        }
        InterfaceType::Wman => Some(ConnectionType::WiMax),
        InterfaceType::Tunnel => Some(ConnectionType::Vpn),
        InterfaceType::Loopback => None,
        InterfaceType::Unknown | InterfaceType::UnknownWithValue(_) if iface.is_tun() => {
            Some(ConnectionType::Vpn)
        }
        _ => Some(ConnectionType::Other),
    }
}

fn kind(iface: &Interface, facts: &Facts) -> Option<ConnectionType> {
    let detected = connection_type(iface)?;
    let named = match facts.devtype.as_deref() {
        Some("wlan") => Some(ConnectionType::Wifi),
        Some("wwan") => Some(ConnectionType::Cellular),
        Some("bluetooth") => Some(ConnectionType::Bluetooth),
        Some("wimax") => Some(ConnectionType::WiMax),
        Some("wireguard") => Some(ConnectionType::Vpn),
        _ => None,
    };
    if let Some(named) = named {
        return Some(named);
    }
    if facts.tun_flags.is_some_and(|flags| flags & TUN_DEVICE != 0) {
        return Some(ConnectionType::Vpn);
    }
    Some(facts.lower.unwrap_or(detected))
}

fn type_strength(connection: ConnectionType) -> u8 {
    match connection {
        ConnectionType::Ethernet => 80,
        ConnectionType::Wifi => 70,
        ConnectionType::Cellular => 60,
        ConnectionType::Satellite => 50,
        ConnectionType::WiMax => 45,
        ConnectionType::Vpn => 40,
        ConnectionType::Bluetooth => 30,
        ConnectionType::Other => 20,
        ConnectionType::Unknown => 10,
        ConnectionType::None => 0,
    }
}

fn addresses(iface: &Interface) -> Vec<(IpAddr, Option<u8>)> {
    let v4 = iface
        .ipv4
        .iter()
        .map(|net| (IpAddr::V4(net.addr()), Some(net.prefix_len())));
    let v6 = iface
        .ipv6
        .iter()
        .map(|net| (IpAddr::V6(net.addr()), Some(net.prefix_len())));
    v4.chain(v6).collect()
}

fn routable(address: &IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => !v4.is_loopback() && !v4.is_link_local(),
        IpAddr::V6(v6) => !v6.is_loopback() && !v6.is_unicast_link_local(),
    }
}

fn interface_info(iface: &Interface, kind: ConnectionType) -> InterfaceInfo {
    let (ip_address, subnet) = address::pick(addresses(iface));
    InterfaceInfo {
        name: iface.name.clone(),
        r#type: kind,
        ip_address,
        subnet,
        ..InterfaceInfo::default()
    }
}

fn counted(iface: &Interface, kind: ConnectionType, facts: &Facts) -> bool {
    let device =
        facts.physical || matches!(facts.devtype.as_deref(), Some("bluetooth") | Some("wwan"));
    facts.metric.is_some()
        || kind == ConnectionType::Vpn
        || (device
            && addresses(iface)
                .iter()
                .any(|(address, _)| routable(address)))
}

fn snapshot_from(links: Vec<(Interface, Facts)>) -> PlatformSnapshot {
    struct Live {
        info: InterfaceInfo,
        counted: bool,
        metric: Option<u64>,
    }
    let mut live: Vec<Live> = links
        .into_iter()
        .filter(|(iface, _)| iface.is_up() && iface.is_running())
        .filter_map(|(iface, facts)| {
            let kind = kind(&iface, &facts)?;
            Some(Live {
                counted: counted(&iface, kind, &facts),
                metric: facts.metric,
                info: interface_info(&iface, kind),
            })
        })
        .collect();
    let physical = live
        .iter()
        .any(|link| link.counted && link.info.r#type != ConnectionType::Vpn);
    if !physical {
        for link in &mut live {
            link.counted &= link.metric.is_some();
        }
    }
    live.sort_by(|a, b| {
        let key = |link: &Live| {
            (
                !link.counted,
                link.info.r#type == ConnectionType::Vpn,
                link.metric.unwrap_or(u64::MAX),
                std::cmp::Reverse(type_strength(link.info.r#type)),
            )
        };
        key(a)
            .cmp(&key(b))
            .then_with(|| a.info.name.cmp(&b.info.name))
    });

    let primary = live.first().filter(|link| link.counted);
    let mut types: Vec<ConnectionType> = live
        .iter()
        .filter(|link| link.counted)
        .map(|link| link.info.r#type)
        .collect();
    let first = primary.map(|link| link.info.r#type);
    types.sort_by_key(|t| {
        (
            *t == ConnectionType::Vpn,
            Some(*t) != first,
            std::cmp::Reverse(type_strength(*t)),
        )
    });
    types.dedup();

    PlatformSnapshot {
        types,
        interface: primary.map(|link| link.info.clone()),
        is_expensive: first == Some(ConnectionType::Cellular),
        captive_portal: false,
        interfaces: live.into_iter().map(|link| link.info).collect(),
    }
}

fn default_routes(v4: &str, v6: &str) -> HashMap<String, u64> {
    let mut found: HashMap<String, u64> = HashMap::new();
    let mut add = |name: &str, metric: u64| {
        let entry = found.entry(name.to_owned()).or_insert(metric);
        *entry = (*entry).min(metric);
    };
    let hex = |text: &str| u32::from_str_radix(text, 16).ok();
    let usable = |flags: u32| flags & ROUTE_UP != 0 && flags & ROUTE_REJECT == 0;
    for line in v4.lines().skip(1) {
        let field: Vec<&str> = line.split_whitespace().collect();
        if field.len() > 7
            && field[1] == "00000000"
            && field[7] == "00000000"
            && hex(field[3]).is_some_and(usable)
            && let Ok(metric) = field[6].parse()
        {
            add(field[0], metric);
        }
    }
    for line in v6.lines() {
        let field: Vec<&str> = line.split_whitespace().collect();
        if field.len() > 9
            && field[0].bytes().all(|b| b == b'0')
            && field[1] == "00"
            && field[9] != "lo"
            && hex(field[8]).is_some_and(usable)
            && let Some(metric) = hex(field[5])
        {
            add(field[9], u64::from(metric));
        }
    }
    found
}

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn devtype(sys: &Path) -> Option<String> {
    read(sys.join("uevent"))
        .lines()
        .find_map(|line| line.strip_prefix("DEVTYPE=").map(str::to_owned))
}

fn facts(sys: &Path, metric: Option<u64>) -> Facts {
    let lower = std::fs::read_dir(sys)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("lower_"))
        .map(|entry| entry.path())
        .find(|lower| lower.join("device").exists())
        .map(|lower| {
            if devtype(&lower).as_deref() == Some("wlan") {
                ConnectionType::Wifi
            } else {
                ConnectionType::Ethernet
            }
        });
    let tun_flags = read(sys.join("tun_flags"));
    Facts {
        metric,
        physical: sys.join("device").exists() || lower.is_some(),
        devtype: devtype(sys),
        tun_flags: u32::from_str_radix(tun_flags.trim().trim_start_matches("0x"), 16).ok(),
        lower,
    }
}

fn enumerate() -> PlatformSnapshot {
    let routes = default_routes(&read("/proc/net/route"), &read("/proc/net/ipv6_route"));
    let links = netdev::get_interfaces()
        .into_iter()
        .map(|iface| {
            let sys = Path::new("/sys/class/net").join(&iface.name);
            let facts = facts(&sys, routes.get(&iface.name).copied());
            (iface, facts)
        })
        .collect();
    snapshot_from(links)
}

fn open_socket() -> io::Result<TokioSocket> {
    let mut socket = TokioSocket::new(NETLINK_ROUTE)?;
    socket.socket_mut().bind(&SocketAddr::new(0, GROUPS))?;
    Ok(socket)
}

async fn signal(signals: &mut Option<MessageStream>) {
    if let Some(stream) = signals {
        if stream.next().await.is_some() {
            return;
        }
        *signals = None;
    }
    std::future::pending::<()>().await;
}

async fn forward(mut socket: TokioSocket, sink: UnboundedSender<PlatformEvent>) {
    if sink.send(PlatformEvent).is_err() {
        return;
    }
    let mut signals = linux_bus::changes().await;
    let mut backoff = Duration::from_secs(1);
    loop {
        tokio::select! {
            _ = sink.closed() => return,
            _ = signal(&mut signals) => {}
            received = socket.recv_from_full() => match received {
                Ok(_) => backoff = Duration::from_secs(1),
                Err(error) if error.raw_os_error() == Some(ENOBUFS) => {}
                Err(_) => {
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                    if let Ok(reopened) = open_socket() {
                        socket = reopened;
                    }
                }
            },
        }
        if sink.send(PlatformEvent).is_err() {
            return;
        }
    }
}

impl NativeBackend {
    fn lock(&self) -> MutexGuard<'_, Option<Watch>> {
        self.watch.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Backend for NativeBackend {
    fn snapshot(&self) -> BackendFuture<'_, Result<PlatformSnapshot, ConnectivityError>> {
        Box::pin(async move {
            let Ok(handle) = tokio::runtime::Handle::try_current() else {
                return Ok(enumerate());
            };
            let join = handle.spawn_blocking(enumerate);
            let mut snapshot = match tokio::time::timeout(SNAPSHOT_DEADLINE, join).await {
                Ok(Ok(snapshot)) => snapshot,
                Ok(Err(_)) => return Err(ConnectivityError::new(ErrorKind::Backend)),
                Err(_) => return Err(ConnectivityError::new(ErrorKind::Timeout)),
            };
            linux_bus::enrich(&mut snapshot).await;
            Ok(snapshot)
        })
    }

    fn watch(&self, sink: UnboundedSender<PlatformEvent>) -> Result<(), ConnectivityError> {
        let handle = tokio::runtime::Handle::try_current()
            .map_err(|_| ConnectivityError::new(ErrorKind::Backend))?;
        let socket = open_socket().map_err(io_error)?;
        let task = handle.spawn(forward(socket, sink));
        *self.lock() = Some(Watch(task.abort_handle()));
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
    use std::net::{Ipv4Addr, Ipv6Addr};

    const UP_RUNNING: u32 = 0x1 | 0x40;
    const UP_RUNNING_LOOPBACK: u32 = 0x1 | 0x40 | 0x8;
    const UP_RUNNING_POINT_TO_POINT: u32 = 0x1 | 0x40 | 0x10;

    fn interface(name: &str, if_type: InterfaceType, flags: u32) -> Interface {
        let mut iface = Interface::dummy();
        iface.name = name.to_string();
        iface.if_type = if_type;
        iface.flags = flags;
        iface
    }

    fn addressed(name: &str, if_type: InterfaceType, flags: u32) -> Interface {
        let mut iface = interface(name, if_type, flags);
        iface.ipv4 = vec![
            netdev::ipnet::Ipv4Net::new(Ipv4Addr::new(192, 168, 1, 10), 24)
                .expect("valid test network"),
        ];
        iface
    }

    fn device() -> Facts {
        Facts {
            physical: true,
            ..Facts::default()
        }
    }

    fn routed(metric: u64) -> Facts {
        Facts {
            metric: Some(metric),
            ..device()
        }
    }

    fn tunnel(name: &str) -> (Interface, Facts) {
        (
            interface(
                name,
                InterfaceType::UnknownWithValue(65534),
                UP_RUNNING_POINT_TO_POINT,
            ),
            Facts::default(),
        )
    }

    #[test]
    fn ethernet_family_maps_to_ethernet() {
        for if_type in [
            InterfaceType::Ethernet,
            InterfaceType::Ethernet3Megabit,
            InterfaceType::FastEthernetT,
            InterfaceType::FastEthernetFx,
            InterfaceType::GigabitEthernet,
        ] {
            let iface = interface("eth0", if_type, UP_RUNNING);
            assert_eq!(connection_type(&iface), Some(ConnectionType::Ethernet));
        }
    }

    #[test]
    fn wireless80211_maps_to_wifi() {
        let iface = interface("wlan0", InterfaceType::Wireless80211, UP_RUNNING);
        assert_eq!(connection_type(&iface), Some(ConnectionType::Wifi));
    }

    #[test]
    fn wwan_kinds_map_to_cellular() {
        for if_type in [
            InterfaceType::Wwan,
            InterfaceType::Wwanpp,
            InterfaceType::Wwanpp2,
        ] {
            let iface = interface("wwan0", if_type, UP_RUNNING);
            assert_eq!(connection_type(&iface), Some(ConnectionType::Cellular));
        }
    }

    #[test]
    fn wiman_and_tunnel_map_to_wimax_and_vpn() {
        let wimax = interface("wmx0", InterfaceType::Wman, UP_RUNNING);
        assert_eq!(connection_type(&wimax), Some(ConnectionType::WiMax));
        let tunnel = interface("tun1", InterfaceType::Tunnel, UP_RUNNING);
        assert_eq!(connection_type(&tunnel), Some(ConnectionType::Vpn));
    }

    #[test]
    fn unrecognized_kinds_map_to_other() {
        for if_type in [
            InterfaceType::Unknown,
            InterfaceType::UnknownWithValue(65534),
            InterfaceType::Bridge,
            InterfaceType::Ppp,
            InterfaceType::Slip,
        ] {
            let iface = interface("odd0", if_type, UP_RUNNING);
            assert_eq!(connection_type(&iface), Some(ConnectionType::Other));
        }
    }

    #[test]
    fn point_to_point_unknown_interface_maps_to_vpn() {
        let (tun, _) = tunnel("tun0");
        assert_eq!(connection_type(&tun), Some(ConnectionType::Vpn));
    }

    #[test]
    fn sysfs_names_what_the_link_type_cannot() {
        let iface = interface("x0", InterfaceType::Ethernet, UP_RUNNING);
        let named = |devtype: &str| {
            let facts = Facts {
                devtype: Some(devtype.to_owned()),
                ..Facts::default()
            };
            kind(&iface, &facts)
        };
        assert_eq!(named("bluetooth"), Some(ConnectionType::Bluetooth));
        assert_eq!(named("wwan"), Some(ConnectionType::Cellular));
        assert_eq!(named("wlan"), Some(ConnectionType::Wifi));
        let tun = Facts {
            tun_flags: Some(0x1001),
            ..Facts::default()
        };
        assert_eq!(kind(&iface, &tun), Some(ConnectionType::Vpn));
        let tap = Facts {
            tun_flags: Some(0x1002),
            ..Facts::default()
        };
        assert_eq!(kind(&iface, &tap), Some(ConnectionType::Ethernet));
        let bridge = interface("br0", InterfaceType::Bridge, UP_RUNNING);
        let over_cable = Facts {
            lower: Some(ConnectionType::Ethernet),
            ..routed(100)
        };
        assert_eq!(kind(&bridge, &over_cable), Some(ConnectionType::Ethernet));
    }

    #[test]
    fn loopback_and_down_interfaces_are_not_connectivity() {
        let lo = addressed("lo", InterfaceType::Loopback, UP_RUNNING_LOOPBACK);
        let down = addressed("wlan0", InterfaceType::Wireless80211, 0);
        let no_carrier = addressed("eth9", InterfaceType::Ethernet, 0x1);
        let snapshot = snapshot_from(vec![
            (lo, device()),
            (down, device()),
            (no_carrier, routed(1)),
        ]);
        assert!(snapshot.types.is_empty());
        assert!(snapshot.interface.is_none());
        assert!(snapshot.interfaces.is_empty());
        assert!(!snapshot.is_expensive);
    }

    #[test]
    fn virtual_links_without_a_route_are_listed_but_not_counted() {
        let docker = addressed("docker0", InterfaceType::Ethernet, UP_RUNNING);
        let idle = interface("eth1", InterfaceType::Ethernet, UP_RUNNING);
        let snapshot = snapshot_from(vec![(docker, Facts::default()), (idle, device())]);
        assert!(snapshot.types.is_empty(), "{snapshot:?}");
        assert!(snapshot.interface.is_none());
        assert_eq!(snapshot.interfaces.len(), 2);
    }

    #[test]
    fn a_tunnel_alone_counts_only_when_it_carries_the_default_route() {
        assert!(snapshot_from(vec![tunnel("utun0")]).types.is_empty());
        let (tun, mut facts) = tunnel("tun0");
        facts.metric = Some(50);
        assert_eq!(
            snapshot_from(vec![(tun, facts)]).types,
            vec![ConnectionType::Vpn]
        );
    }

    #[test]
    fn snapshot_orders_the_primary_first_and_vpn_last() {
        let links = vec![
            (
                addressed("wlan1", InterfaceType::Wireless80211, UP_RUNNING),
                device(),
            ),
            tunnel("tun0"),
            (
                addressed("eth0", InterfaceType::Ethernet, UP_RUNNING),
                device(),
            ),
            (
                addressed("wlan0", InterfaceType::Wireless80211, UP_RUNNING),
                device(),
            ),
        ];
        let snapshot = snapshot_from(links);
        assert_eq!(
            snapshot.types,
            vec![
                ConnectionType::Ethernet,
                ConnectionType::Wifi,
                ConnectionType::Vpn
            ]
        );
        assert_eq!(snapshot.interface.expect("strongest reported").name, "eth0");
    }

    #[test]
    fn the_default_route_interface_leads() {
        let eth = addressed("eth0", InterfaceType::Ethernet, UP_RUNNING);
        let wlan = addressed("wlan0", InterfaceType::Wireless80211, UP_RUNNING);
        let snapshot = snapshot_from(vec![(eth, device()), (wlan, routed(600))]);
        assert_eq!(
            snapshot.types,
            vec![ConnectionType::Wifi, ConnectionType::Ethernet]
        );
        let reported = snapshot.interface.expect("default route reported");
        assert_eq!(reported.name, "wlan0");
    }

    #[test]
    fn a_cellular_primary_is_expensive() {
        let wwan = addressed("wwan0", InterfaceType::Wwan, UP_RUNNING);
        assert!(snapshot_from(vec![(wwan, routed(700))]).is_expensive);
    }

    #[test]
    fn interface_info_prefers_ipv4_with_dotted_mask() {
        let iface = addressed("wlan0", InterfaceType::Wireless80211, UP_RUNNING);
        let info = interface_info(&iface, ConnectionType::Wifi);
        assert_eq!(info.ip_address.as_deref(), Some("192.168.1.10"));
        assert_eq!(info.subnet.as_deref(), Some("255.255.255.0"));
        assert_eq!(info.ssid, None);
    }

    #[test]
    fn interface_info_reports_ipv6_address_with_its_mask() {
        let mut iface = interface("eth0", InterfaceType::Ethernet, UP_RUNNING);
        iface.ipv6 = vec![
            netdev::ipnet::Ipv6Net::new(
                "2001:db8::1"
                    .parse::<Ipv6Addr>()
                    .expect("valid test address"),
                64,
            )
            .expect("valid test network"),
        ];
        let info = interface_info(&iface, ConnectionType::Ethernet);
        assert_eq!(info.ip_address.as_deref(), Some("2001:db8::1"));
        assert_eq!(info.subnet.as_deref(), Some("ffff:ffff:ffff:ffff::"));
    }

    #[test]
    fn default_routes_are_read_from_both_tables() {
        let v4 = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n\
                  eth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
                  wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
                  docker0\t000011AC\t00000000\t0001\t0\t0\t0\t0000FFFF\t0\t0\t0\n";
        let zero = "0".repeat(32);
        let v6 = format!(
            "{zero} 00 {zero} 00 {zero} 00000400 00000000 00000000 00000003 wlan0\n\
             {zero} 00 {zero} 00 {zero} ffffffff 00000001 00000000 00200200 lo\n"
        );
        let routes = default_routes(v4, &v6);
        assert_eq!(
            routes,
            HashMap::from([("eth0".to_owned(), 100), ("wlan0".to_owned(), 600)])
        );
    }

    #[test]
    fn io_errors_map_to_backend_with_the_errno_as_status() {
        let error = io_error(std::io::Error::from_raw_os_error(13));
        assert_eq!(error.kind(), ErrorKind::Backend);
        assert_eq!(error.status(), Some(13));
        assert_eq!(error.code(), "ERR_CONNECTIVITY_BACKEND");

        let unsourced = io_error(std::io::Error::other("netlink socket closed"));
        assert_eq!(unsourced.kind(), ErrorKind::Backend);
        assert_eq!(unsourced.status(), None);
    }

    #[tokio::test]
    async fn snapshot_resolves_once_within_its_deadline() {
        let state =
            tokio::time::timeout(Duration::from_secs(10), NativeBackend::default().snapshot())
                .await
                .expect("snapshot resolves exactly once");
        assert!(state.is_ok());
    }

    #[tokio::test]
    async fn watch_forwards_events_and_stop_watching_is_idempotent() {
        let backend = NativeBackend::default();
        let (sink, mut events) = tokio::sync::mpsc::unbounded_channel();
        backend
            .watch(sink)
            .expect("netlink watch needs no privileges");
        let first = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
        assert!(first.is_ok_and(|event| event.is_some()), "no initial event");

        backend.stop_watching();
        backend.stop_watching();

        let mut drained = 0;
        loop {
            match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
                Ok(Some(_)) => {
                    drained += 1;
                    assert!(drained < 1024, "event stream never closed");
                }
                Ok(None) => break,
                Err(_) => panic!("event stream did not close after stop_watching"),
            }
        }
    }
}
