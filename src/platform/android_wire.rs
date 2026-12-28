use std::net::IpAddr;

use crate::{
    address,
    types::{CellularGeneration, ConnectionType, InterfaceInfo, PlatformSnapshot},
};

const TRANSPORT_CELLULAR: u8 = 0;
const TRANSPORT_WIFI: u8 = 1;
const TRANSPORT_BLUETOOTH: u8 = 2;
const TRANSPORT_ETHERNET: u8 = 3;
const TRANSPORT_VPN: u8 = 4;
const TRANSPORT_WIFI_AWARE: u8 = 5;
const TRANSPORT_LOWPAN: u8 = 6;
const TRANSPORT_USB: u8 = 8;
const TRANSPORT_THREAD: u8 = 9;
const TRANSPORT_SATELLITE: u8 = 10;

const TRANSPORTS: [(u8, ConnectionType); 10] = [
    (TRANSPORT_ETHERNET, ConnectionType::Ethernet),
    (TRANSPORT_WIFI, ConnectionType::Wifi),
    (TRANSPORT_CELLULAR, ConnectionType::Cellular),
    (TRANSPORT_SATELLITE, ConnectionType::Satellite),
    (TRANSPORT_BLUETOOTH, ConnectionType::Bluetooth),
    (TRANSPORT_USB, ConnectionType::Ethernet),
    (TRANSPORT_WIFI_AWARE, ConnectionType::Other),
    (TRANSPORT_LOWPAN, ConnectionType::Other),
    (TRANSPORT_THREAD, ConnectionType::Other),
    (TRANSPORT_VPN, ConnectionType::Vpn),
];

const HEAD: usize = 3;
const RECORD: usize = 11;

fn types_from(transports: &str) -> Vec<ConnectionType> {
    let found: Vec<u8> = transports
        .split(',')
        .filter_map(|t| t.parse().ok())
        .collect();
    let mut types = Vec::new();
    for (transport, connection) in TRANSPORTS {
        if found.contains(&transport) && !types.contains(&connection) {
            types.push(connection);
        }
    }
    types
}

fn addresses(list: &str) -> impl Iterator<Item = (IpAddr, Option<u8>)> + '_ {
    list.split(',').filter_map(|entry| {
        let (address, prefix) = entry.split_once('/')?;
        let address = address.split('%').next()?.parse().ok()?;
        Some((address, prefix.parse().ok()))
    })
}

fn ssid(raw: &str) -> Option<String> {
    if raw.is_empty() || raw == "<unknown ssid>" {
        return None;
    }
    let unquoted = raw
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(raw);
    (!unquoted.is_empty()).then(|| unquoted.to_owned())
}

fn bssid(raw: &str) -> Option<String> {
    (!raw.is_empty() && raw != "02:00:00:00:00:00" && raw != "00:00:00:00:00:00")
        .then(|| raw.to_lowercase())
}

fn positive(raw: &str) -> Option<u32> {
    raw.parse().ok().filter(|value| *value > 0)
}

fn strength(raw: &str) -> Option<u8> {
    raw.parse()
        .ok()
        .filter(|dbm| (-126..0).contains(dbm))
        .map(address::strength_from_dbm)
}

fn generation(technology: &str) -> Option<CellularGeneration> {
    match technology.parse::<u8>().ok()? {
        1 | 2 | 4 | 7 | 11 | 16 => Some(CellularGeneration::Generation2),
        3 | 5 | 6 | 8 | 9 | 10 | 12 | 14 | 15 | 17 => Some(CellularGeneration::Generation3),
        13 | 19 => Some(CellularGeneration::Generation4),
        20 => Some(CellularGeneration::Generation5),
        _ => None,
    }
}

fn interface(record: &[String]) -> Option<InterfaceInfo> {
    let [
        name,
        transports,
        _,
        links,
        network,
        access_point,
        rssi,
        frequency,
        speed,
        technology,
        carrier,
    ] = record
    else {
        return None;
    };
    let types = types_from(transports);
    let kind = if types.contains(&ConnectionType::Vpn) {
        ConnectionType::Vpn
    } else {
        types.first().copied().unwrap_or(ConnectionType::Unknown)
    };
    let (ip_address, subnet) = address::pick(addresses(links));
    Some(InterfaceInfo {
        name: name.clone(),
        r#type: kind,
        ip_address,
        subnet,
        ssid: ssid(network),
        bssid: bssid(access_point),
        strength: strength(rssi),
        frequency_mhz: positive(frequency),
        link_speed_mbps: positive(speed),
        cellular_generation: generation(technology),
        carrier: (!carrier.is_empty()).then(|| carrier.clone()),
    })
}

pub(crate) fn snapshot(fields: &[String]) -> Option<PlatformSnapshot> {
    let (head, records) = fields.split_at_checked(HEAD)?;
    let [active, metered, captive] = head else {
        return None;
    };
    let mut primary = None;
    let mut interfaces = Vec::new();
    for record in records.as_chunks::<RECORD>().0 {
        let found = interface(record)?;
        if record.get(2).is_some_and(|flag| flag == "1") {
            primary = Some(found.clone());
        }
        interfaces.push(found);
    }
    Some(PlatformSnapshot {
        types: types_from(active),
        interface: primary,
        interfaces,
        is_expensive: metered == "1",
        captive_portal: captive == "1",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn transports_map_strongest_first_with_vpn_last() {
        assert_eq!(
            types_from("0,1,4,"),
            vec![
                ConnectionType::Wifi,
                ConnectionType::Cellular,
                ConnectionType::Vpn
            ]
        );
        assert!(types_from("").is_empty());
        assert_eq!(types_from("10,"), vec![ConnectionType::Satellite]);
    }

    #[test]
    fn a_report_from_the_bridge_becomes_a_snapshot() {
        let report = fields(&[
            "1,",
            "0",
            "1",
            "wlan0",
            "1,",
            "1",
            "fe80::1%wlan0/64,192.168.1.7/24,",
            "\"Home\"",
            "AA:BB:CC:00:11:22",
            "-60",
            "5180",
            "866",
            "",
            "",
            "rmnet0",
            "0,",
            "0",
            "10.0.0.2/30,",
            "",
            "",
            "",
            "",
            "",
            "20",
            "Carrier",
        ]);
        let snapshot = snapshot(&report).expect("well formed");
        assert_eq!(snapshot.types, vec![ConnectionType::Wifi]);
        assert!(snapshot.captive_portal);
        assert!(!snapshot.is_expensive);
        let primary = snapshot.interface.expect("the active network");
        assert_eq!(primary.name, "wlan0");
        assert_eq!(primary.ip_address.as_deref(), Some("192.168.1.7"));
        assert_eq!(primary.subnet.as_deref(), Some("255.255.255.0"));
        assert_eq!(primary.ssid.as_deref(), Some("Home"));
        assert_eq!(primary.bssid.as_deref(), Some("aa:bb:cc:00:11:22"));
        assert_eq!(primary.strength, Some(80));
        assert_eq!(primary.frequency_mhz, Some(5180));
        assert_eq!(primary.link_speed_mbps, Some(866));
        let mobile = &snapshot.interfaces[1];
        assert_eq!(mobile.r#type, ConnectionType::Cellular);
        assert_eq!(
            mobile.cellular_generation,
            Some(CellularGeneration::Generation5)
        );
        assert_eq!(mobile.carrier.as_deref(), Some("Carrier"));
    }

    #[test]
    fn redacted_wifi_fields_stay_empty() {
        assert_eq!(ssid("<unknown ssid>"), None);
        assert_eq!(bssid("02:00:00:00:00:00"), None);
        assert_eq!(strength("-127"), None);
        assert_eq!(positive("-1"), None);
        assert_eq!(snapshot(&fields(&["", "0"])), None);
    }

    #[test]
    fn no_active_network_is_nothing_live() {
        let snapshot = snapshot(&fields(&["", "0", "0"])).expect("well formed");
        assert!(snapshot.types.is_empty());
        assert!(snapshot.interface.is_none());
    }
}
