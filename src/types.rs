use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ConnectionType {
    #[default]
    Unknown,
    None,
    Cellular,
    Wifi,
    Bluetooth,
    Ethernet,
    WiMax,
    Vpn,
    Satellite,
    Other,
}

impl ConnectionType {
    pub fn as_str(self) -> &'static str {
        match self {
            ConnectionType::Unknown => "unknown",
            ConnectionType::None => "none",
            ConnectionType::Cellular => "cellular",
            ConnectionType::Wifi => "wifi",
            ConnectionType::Bluetooth => "bluetooth",
            ConnectionType::Ethernet => "ethernet",
            ConnectionType::WiMax => "wimax",
            ConnectionType::Vpn => "vpn",
            ConnectionType::Satellite => "satellite",
            ConnectionType::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Reachability {
    #[default]
    Unknown,
    Reachable,
    Unreachable,
}

impl Reachability {
    pub fn as_str(self) -> &'static str {
        match self {
            Reachability::Unknown => "unknown",
            Reachability::Reachable => "reachable",
            Reachability::Unreachable => "unreachable",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CellularGeneration {
    Generation2,
    Generation3,
    Generation4,
    Generation5,
}

impl CellularGeneration {
    pub fn as_str(self) -> &'static str {
        match self {
            CellularGeneration::Generation2 => "2g",
            CellularGeneration::Generation3 => "3g",
            CellularGeneration::Generation4 => "4g",
            CellularGeneration::Generation5 => "5g",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProbeOutcome {
    Reachable,
    CaptivePortal,
    Unreachable,
}

impl ProbeOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            ProbeOutcome::Reachable => "reachable",
            ProbeOutcome::CaptivePortal => "captivePortal",
            ProbeOutcome::Unreachable => "unreachable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InterfaceInfo {
    pub name: String,
    pub r#type: ConnectionType,
    pub ip_address: Option<String>,
    pub subnet: Option<String>,
    pub ssid: Option<String>,
    pub bssid: Option<String>,
    pub strength: Option<u8>,
    pub frequency_mhz: Option<u32>,
    pub link_speed_mbps: Option<u32>,
    pub cellular_generation: Option<CellularGeneration>,
    pub carrier: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkDetails {
    pub is_connection_expensive: bool,
    pub captive_portal: bool,
    pub ssid: Option<String>,
    pub bssid: Option<String>,
    pub strength: Option<u8>,
    pub ip_address: Option<String>,
    pub subnet: Option<String>,
    pub frequency_mhz: Option<u32>,
    pub link_speed_mbps: Option<u32>,
    pub cellular_generation: Option<CellularGeneration>,
    pub carrier: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkState {
    pub connection_type: ConnectionType,
    pub is_connected: bool,
    pub is_internet_reachable: Reachability,
    pub details: Option<NetworkDetails>,
}

impl NetworkState {
    pub fn disconnected() -> Self {
        NetworkState {
            connection_type: ConnectionType::None,
            is_connected: false,
            is_internet_reachable: Reachability::Unreachable,
            details: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlatformSnapshot {
    pub types: Vec<ConnectionType>,
    pub interface: Option<InterfaceInfo>,
    pub interfaces: Vec<InterfaceInfo>,
    pub is_expensive: bool,
    pub captive_portal: bool,
}

pub const DEFAULT_REACHABILITY_URL: &str = "https://connectivitycheck.gstatic.com/generate_204";
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const DEFAULT_PORTAL_URL: &str = "http://connectivitycheck.gstatic.com/generate_204";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Configuration {
    pub reachability_url: String,
    pub reachability_timeout: Duration,
    pub debounce: Duration,
    pub probe_on_events: bool,
}

impl Default for Configuration {
    fn default() -> Self {
        Configuration {
            reachability_url: DEFAULT_REACHABILITY_URL.to_owned(),
            reachability_timeout: Duration::from_secs(10),
            debounce: Duration::from_millis(500),
            probe_on_events: true,
        }
    }
}

pub(crate) fn listed(types: &[ConnectionType]) -> Vec<ConnectionType> {
    if types.is_empty() {
        vec![ConnectionType::None]
    } else {
        types.to_vec()
    }
}

pub(crate) fn state_of(
    snapshot: &PlatformSnapshot,
    reachability: Reachability,
    captive_portal: bool,
) -> NetworkState {
    let Some(&connection_type) = snapshot.types.first() else {
        return NetworkState::disconnected();
    };
    let found = snapshot.interface.clone().unwrap_or_default();
    NetworkState {
        connection_type,
        is_connected: true,
        is_internet_reachable: reachability,
        details: Some(NetworkDetails {
            is_connection_expensive: snapshot.is_expensive,
            captive_portal: captive_portal
                || (snapshot.captive_portal && reachability != Reachability::Reachable),
            ssid: found.ssid,
            bssid: found.bssid,
            strength: found.strength,
            ip_address: found.ip_address,
            subnet: found.subnet,
            frequency_mhz: found.frequency_mhz,
            link_speed_mbps: found.link_speed_mbps,
            cellular_generation: found.cellular_generation,
            carrier: found.carrier,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_is_never_empty() {
        assert_eq!(listed(&[]), vec![ConnectionType::None]);
        assert_eq!(
            listed(&[ConnectionType::Wifi, ConnectionType::Vpn]),
            vec![ConnectionType::Wifi, ConnectionType::Vpn]
        );
    }

    #[test]
    fn defaults_match_the_contract() {
        let config = Configuration::default();
        assert_eq!(
            config.reachability_url,
            "https://connectivitycheck.gstatic.com/generate_204"
        );
        assert_eq!(config.reachability_timeout, Duration::from_secs(10));
        assert_eq!(config.debounce, Duration::from_millis(500));
        assert!(config.probe_on_events);
    }

    #[test]
    fn an_os_captive_flag_shows_until_a_probe_gets_through() {
        let snapshot = PlatformSnapshot {
            types: vec![ConnectionType::Wifi],
            captive_portal: true,
            ..PlatformSnapshot::default()
        };
        let flag = |reach| {
            state_of(&snapshot, reach, false)
                .details
                .expect("connected")
                .captive_portal
        };
        assert!(flag(Reachability::Unknown));
        assert!(flag(Reachability::Unreachable));
        assert!(!flag(Reachability::Reachable));
    }

    #[test]
    fn every_interface_detail_reaches_the_state() {
        let snapshot = PlatformSnapshot {
            types: vec![ConnectionType::Cellular],
            interface: Some(InterfaceInfo {
                bssid: Some("00:11:22:33:44:55".to_owned()),
                strength: Some(80),
                frequency_mhz: Some(5180),
                link_speed_mbps: Some(866),
                cellular_generation: Some(CellularGeneration::Generation5),
                carrier: Some("Carrier".to_owned()),
                ..InterfaceInfo::default()
            }),
            ..PlatformSnapshot::default()
        };
        let details = state_of(&snapshot, Reachability::Unknown, false)
            .details
            .expect("connected");
        assert_eq!(details.bssid.as_deref(), Some("00:11:22:33:44:55"));
        assert_eq!(details.strength, Some(80));
        assert_eq!(details.frequency_mhz, Some(5180));
        assert_eq!(details.link_speed_mbps, Some(866));
        assert_eq!(
            details.cellular_generation,
            Some(CellularGeneration::Generation5)
        );
        assert_eq!(details.carrier.as_deref(), Some("Carrier"));
    }

    #[test]
    fn wire_strings_match_the_ts_values() {
        assert_eq!(ConnectionType::WiMax.as_str(), "wimax");
        assert_eq!(ProbeOutcome::CaptivePortal.as_str(), "captivePortal");
        assert_eq!(CellularGeneration::Generation5.as_str(), "5g");
        assert_eq!(Reachability::Unknown.as_str(), "unknown");
    }
}
