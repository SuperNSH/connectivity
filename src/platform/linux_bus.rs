use std::time::Duration;

use zbus::{
    Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Structure, message::Type,
};

use crate::types::{CellularGeneration, ConnectionType, InterfaceInfo, PlatformSnapshot};

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const NM_WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const NM_WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
const NM_ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const MM: &str = "org.freedesktop.ModemManager1";
const MM_MODEM: &str = "org.freedesktop.ModemManager1.Modem";
const MM_3GPP: &str = "org.freedesktop.ModemManager1.Modem.Modem3gpp";
const MM_MODEM_PREFIX: &str = "/org/freedesktop/ModemManager1/Modem/";

const DEVICE_MODEM: u32 = 8;
const CONNECTIVITY_PORTAL: u32 = 2;
const DEADLINE: Duration = Duration::from_secs(2);

async fn connect() -> Option<Connection> {
    tokio::time::timeout(DEADLINE, Connection::system())
        .await
        .ok()?
        .ok()
}

pub(super) async fn changes() -> Option<MessageStream> {
    subscribe(&connect().await?).await
}

async fn subscribe(connection: &Connection) -> Option<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(NM)
        .interface("org.freedesktop.DBus.Properties")
        .member("PropertiesChanged")
        .path(NM_PATH)
        .build()
        .ok()?;
    let stream = MessageStream::for_match_rule(rule, connection, None);
    tokio::time::timeout(DEADLINE, stream).await.ok()?.ok()
}

pub(super) async fn enrich(snapshot: &mut PlatformSnapshot) {
    let _ = tokio::time::timeout(DEADLINE, async {
        if let Some(connection) = connect().await {
            describe(&connection, snapshot).await;
        }
    })
    .await;
}

async fn property(
    connection: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
    name: &str,
) -> Option<OwnedVariant> {
    connection
        .call_method(
            Some(destination),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(interface, name),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()
}

async fn number(
    connection: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
    name: &str,
) -> Option<u32> {
    let value = property(connection, destination, path, interface, name).await?;
    u32::try_from(value).ok()
}

async fn text(
    connection: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
    name: &str,
) -> Option<String> {
    let value = property(connection, destination, path, interface, name).await?;
    String::try_from(value).ok().filter(|text| !text.is_empty())
}

fn generation(technologies: u32) -> Option<CellularGeneration> {
    const NEW_RADIO: u32 = 1 << 15;
    const LTE: u32 = 1 << 14 | 1 << 16 | 1 << 17;
    const THIRD: u32 = 0b11_1110_0000 | 0b111 << 11;
    const SECOND: u32 = 0b1_1110 | 1 << 10;
    [
        (NEW_RADIO, CellularGeneration::Generation5),
        (LTE, CellularGeneration::Generation4),
        (THIRD, CellularGeneration::Generation3),
        (SECOND, CellularGeneration::Generation2),
    ]
    .into_iter()
    .find(|(bits, _)| technologies & bits != 0)
    .map(|(_, generation)| generation)
}

async fn access_point(connection: &Connection, device: &str, interface: &mut InterfaceInfo) {
    let bitrate = number(connection, NM, device, NM_WIRELESS, "Bitrate").await;
    interface.link_speed_mbps = bitrate.map(|kbps| kbps / 1000).filter(|mbps| *mbps > 0);
    let active = property(connection, NM, device, NM_WIRELESS, "ActiveAccessPoint")
        .await
        .and_then(|value| OwnedObjectPath::try_from(value).ok());
    let Some(point) = active.filter(|path| path.as_str() != "/") else {
        return;
    };
    let point = point.as_str();
    interface.ssid = property(connection, NM, point, NM_ACCESS_POINT, "Ssid")
        .await
        .and_then(|value| Vec::<u8>::try_from(value).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .filter(|ssid| !ssid.is_empty());
    interface.bssid = text(connection, NM, point, NM_ACCESS_POINT, "HwAddress")
        .await
        .map(|bssid| bssid.to_lowercase());
    interface.strength = property(connection, NM, point, NM_ACCESS_POINT, "Strength")
        .await
        .and_then(|value| u8::try_from(value).ok())
        .map(|strength| strength.min(100));
    interface.frequency_mhz = number(connection, NM, point, NM_ACCESS_POINT, "Frequency")
        .await
        .filter(|mhz| *mhz > 0);
}

async fn modem(connection: &Connection, device: &str, interface: &mut InterfaceInfo) {
    let udi = text(connection, NM, device, NM_DEVICE, "Udi").await;
    let Some(path) = udi.filter(|udi| udi.starts_with(MM_MODEM_PREFIX)) else {
        return;
    };
    interface.cellular_generation = number(connection, MM, &path, MM_MODEM, "AccessTechnologies")
        .await
        .and_then(generation);
    interface.carrier = text(connection, MM, &path, MM_3GPP, "OperatorName").await;
    interface.strength = property(connection, MM, &path, MM_MODEM, "SignalQuality")
        .await
        .and_then(|value| Structure::try_from(value).ok())
        .and_then(|quality| u32::try_from(quality.fields().first()?).ok())
        .map(|percent| percent.min(100) as u8);
}

async fn device(connection: &Connection, interface: &mut InterfaceInfo) {
    let found = connection
        .call_method(
            Some(NM),
            NM_PATH,
            Some(NM),
            "GetDeviceByIpIface",
            &interface.name.as_str(),
        )
        .await
        .ok()
        .and_then(|reply| reply.body().deserialize::<OwnedObjectPath>().ok());
    let Some(path) = found else {
        return;
    };
    let path = path.as_str();
    match interface.r#type {
        ConnectionType::Wifi => access_point(connection, path, interface).await,
        ConnectionType::Ethernet => {
            interface.link_speed_mbps = number(connection, NM, path, NM_WIRED, "Speed")
                .await
                .filter(|mbps| *mbps > 0);
        }
        _ => {}
    }
    if number(connection, NM, path, NM_DEVICE, "DeviceType").await == Some(DEVICE_MODEM) {
        modem(connection, path, interface).await;
    }
}

async fn describe(connection: &Connection, snapshot: &mut PlatformSnapshot) {
    let Some(metered) = number(connection, NM, NM_PATH, NM, "Metered").await else {
        return;
    };
    snapshot.is_expensive |= matches!(metered, 1 | 3);
    snapshot.captive_portal =
        number(connection, NM, NM_PATH, NM, "Connectivity").await == Some(CONNECTIVITY_PORTAL);
    for interface in &mut snapshot.interfaces {
        device(connection, interface).await;
        if let Some(primary) = &mut snapshot.interface
            && primary.name == interface.name
        {
            primary.clone_from(interface);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
    };

    use futures_util::StreamExt;
    use zbus::{conn::Builder, fdo, interface, zvariant::Value};

    use super::*;

    const DEVICE_PATH: &str = "/org/freedesktop/NetworkManager/Devices/";
    const POINT_PATH: &str = "/org/freedesktop/NetworkManager/AccessPoint/1";
    const MODEM_PATH: &str = "/org/freedesktop/ModemManager1/Modem/0";

    struct Bus(Child);

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    struct Manager;

    #[interface(name = "org.freedesktop.NetworkManager")]
    impl Manager {
        fn get_device_by_ip_iface(&self, iface: &str) -> fdo::Result<OwnedObjectPath> {
            let index = match iface {
                "wlan0" => 1,
                "eth0" => 2,
                "wwan0" => 3,
                _ => return Err(fdo::Error::Failed("no such device".into())),
            };
            OwnedObjectPath::try_from(format!("{DEVICE_PATH}{index}"))
                .map_err(|error| fdo::Error::Failed(error.to_string()))
        }

        #[zbus(property)]
        fn metered(&self) -> u32 {
            1
        }

        #[zbus(property)]
        fn connectivity(&self) -> u32 {
            CONNECTIVITY_PORTAL
        }
    }

    struct Device(u32, &'static str);

    #[interface(name = "org.freedesktop.NetworkManager.Device")]
    impl Device {
        #[zbus(property)]
        fn device_type(&self) -> u32 {
            self.0
        }

        #[zbus(property)]
        fn udi(&self) -> String {
            self.1.to_owned()
        }
    }

    struct Wireless;

    #[interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
    impl Wireless {
        #[zbus(property)]
        fn bitrate(&self) -> u32 {
            866_700
        }

        #[zbus(property)]
        fn active_access_point(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from(POINT_PATH).expect("path")
        }
    }

    struct Point;

    #[interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
    impl Point {
        #[zbus(property)]
        fn ssid(&self) -> Vec<u8> {
            b"Home".to_vec()
        }

        #[zbus(property)]
        fn hw_address(&self) -> String {
            "AA:BB:CC:00:11:22".to_owned()
        }

        #[zbus(property)]
        fn strength(&self) -> u8 {
            71
        }

        #[zbus(property)]
        fn frequency(&self) -> u32 {
            5180
        }
    }

    struct Wired;

    #[interface(name = "org.freedesktop.NetworkManager.Device.Wired")]
    impl Wired {
        #[zbus(property)]
        fn speed(&self) -> u32 {
            1000
        }
    }

    struct Modem;

    #[interface(name = "org.freedesktop.ModemManager1.Modem")]
    impl Modem {
        #[zbus(property)]
        fn access_technologies(&self) -> u32 {
            1 << 14
        }

        #[zbus(property)]
        fn signal_quality(&self) -> (u32, bool) {
            (55, true)
        }
    }

    struct Gsm;

    #[interface(name = "org.freedesktop.ModemManager1.Modem.Modem3gpp")]
    impl Gsm {
        #[zbus(property)]
        fn operator_name(&self) -> String {
            "Example Mobile".to_owned()
        }
    }

    fn bus() -> (Bus, String) {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon is installed");
        let mut address = String::new();
        BufReader::new(child.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("the bus prints its address");
        (Bus(child), address.trim().to_owned())
    }

    fn named(name: &str, kind: ConnectionType) -> InterfaceInfo {
        InterfaceInfo {
            name: name.to_owned(),
            r#type: kind,
            ..InterfaceInfo::default()
        }
    }

    #[test]
    fn access_technologies_name_their_generation() {
        assert_eq!(generation(1 << 4), Some(CellularGeneration::Generation2));
        assert_eq!(generation(1 << 13), Some(CellularGeneration::Generation3));
        assert_eq!(generation(1 << 14), Some(CellularGeneration::Generation4));
        assert_eq!(
            generation(1 << 14 | 1 << 15),
            Some(CellularGeneration::Generation5)
        );
        assert_eq!(generation(1), None);
    }

    #[tokio::test]
    async fn details_come_from_networkmanager_and_modemmanager() {
        let (_bus, address) = bus();
        let device = |index: u32| format!("{DEVICE_PATH}{index}");
        let _service = Builder::address(address.as_str())
            .name(NM)
            .name(MM)
            .serve_at(NM_PATH, Manager)
            .serve_at(device(1), Device(2, ""))
            .serve_at(device(1), Wireless)
            .serve_at(POINT_PATH, Point)
            .serve_at(device(2), Device(1, ""))
            .serve_at(device(2), Wired)
            .serve_at(device(3), Device(DEVICE_MODEM, MODEM_PATH))
            .serve_at(MODEM_PATH, Modem)
            .serve_at(MODEM_PATH, Gsm)
            .build()
            .await
            .expect("the mock services start");
        let client = Builder::address(address.as_str())
            .build()
            .await
            .expect("client");

        let interfaces = vec![
            named("wlan0", ConnectionType::Wifi),
            named("eth0", ConnectionType::Ethernet),
            named("wwan0", ConnectionType::Cellular),
            named("docker0", ConnectionType::Ethernet),
        ];
        let mut snapshot = PlatformSnapshot {
            types: vec![ConnectionType::Wifi],
            interface: interfaces.first().cloned(),
            interfaces,
            ..PlatformSnapshot::default()
        };
        describe(&client, &mut snapshot).await;

        assert!(snapshot.is_expensive);
        assert!(snapshot.captive_portal);
        let wifi = snapshot.interface.expect("primary");
        assert_eq!(wifi.ssid.as_deref(), Some("Home"));
        assert_eq!(wifi.bssid.as_deref(), Some("aa:bb:cc:00:11:22"));
        assert_eq!(wifi.strength, Some(71));
        assert_eq!(wifi.frequency_mhz, Some(5180));
        assert_eq!(wifi.link_speed_mbps, Some(866));
        assert_eq!(snapshot.interfaces[1].link_speed_mbps, Some(1000));
        let modem = &snapshot.interfaces[2];
        assert_eq!(
            modem.cellular_generation,
            Some(CellularGeneration::Generation4)
        );
        assert_eq!(modem.carrier.as_deref(), Some("Example Mobile"));
        assert_eq!(modem.strength, Some(55));
        assert_eq!(
            snapshot.interfaces[3],
            named("docker0", ConnectionType::Ethernet)
        );
    }

    #[tokio::test]
    async fn a_signal_from_another_object_is_no_event() {
        let (_bus, address) = bus();
        let service = Builder::address(address.as_str())
            .name(NM)
            .build()
            .await
            .expect("the mock service starts");
        let client = Builder::address(address.as_str())
            .build()
            .await
            .expect("client");
        let mut signals = subscribe(&client).await.expect("subscribe");

        for path in [
            POINT_PATH,
            "/org/freedesktop/NetworkManager/Devices/1",
            NM_PATH,
        ] {
            let changed = (NM, HashMap::<&str, Value>::new(), Vec::<&str>::new());
            service
                .emit_signal(
                    None::<&str>,
                    path,
                    "org.freedesktop.DBus.Properties",
                    "PropertiesChanged",
                    &changed,
                )
                .await
                .expect("emit");
        }

        let first = tokio::time::timeout(DEADLINE, signals.next())
            .await
            .expect("the manager's signal arrives")
            .expect("the stream is open")
            .expect("a message");
        assert_eq!(
            first.header().path().map(|path| path.as_str()),
            Some(NM_PATH)
        );
    }

    #[tokio::test]
    async fn a_bus_without_networkmanager_changes_nothing() {
        let (_bus, address) = bus();
        let client = Builder::address(address.as_str())
            .build()
            .await
            .expect("client");
        let mut snapshot = PlatformSnapshot::default();
        describe(&client, &mut snapshot).await;
        assert_eq!(snapshot, PlatformSnapshot::default());
    }
}
