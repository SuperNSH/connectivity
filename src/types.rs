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
    pub is_expensive: bool,
}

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
            reachability_url: "https://connectivitycheck.gstatic.com/generate_204".to_owned(),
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
    let interface = snapshot.interface.as_ref();
    NetworkState {
        connection_type,
        is_connected: true,
        is_internet_reachable: reachability,
        details: Some(NetworkDetails {
            is_connection_expensive: snapshot.is_expensive,
            captive_portal,
            ssid: interface.and_then(|i| i.ssid.clone()),
            ip_address: interface.and_then(|i| i.ip_address.clone()),
            subnet: interface.and_then(|i| i.subnet.clone()),
            ..NetworkDetails::default()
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
    fn wire_strings_match_the_ts_values() {
        assert_eq!(ConnectionType::WiMax.as_str(), "wimax");
        assert_eq!(ProbeOutcome::CaptivePortal.as_str(), "captivePortal");
        assert_eq!(CellularGeneration::Generation5.as_str(), "5g");
        assert_eq!(Reachability::Unknown.as_str(), "unknown");
    }
}
