use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub(crate) fn netmask(address: IpAddr, prefix: u8) -> String {
    match address {
        IpAddr::V4(_) => {
            let bits = u32::MAX
                .checked_shl(32 - u32::from(prefix.min(32)))
                .unwrap_or(0);
            Ipv4Addr::from(bits).to_string()
        }
        IpAddr::V6(_) => {
            let bits = u128::MAX
                .checked_shl(128 - u32::from(prefix.min(128)))
                .unwrap_or(0);
            Ipv6Addr::from(bits).to_string()
        }
    }
}

fn rank(address: IpAddr) -> u8 {
    match address {
        IpAddr::V4(v4) if v4.is_loopback() || v4.is_unspecified() => 9,
        IpAddr::V4(v4) if v4.is_link_local() => 2,
        IpAddr::V4(_) => 0,
        IpAddr::V6(v6) if v6.is_loopback() || v6.is_unspecified() => 9,
        IpAddr::V6(v6) if v6.is_unicast_link_local() => 3,
        IpAddr::V6(_) => 1,
    }
}

pub(crate) fn pick(
    addresses: impl IntoIterator<Item = (IpAddr, Option<u8>)>,
) -> (Option<String>, Option<String>) {
    let best = addresses
        .into_iter()
        .filter(|(address, _)| rank(*address) < 9)
        .min_by_key(|(address, _)| rank(*address));
    match best {
        Some((address, prefix)) => (
            Some(address.to_string()),
            prefix.map(|prefix| netmask(address, prefix)),
        ),
        None => (None, None),
    }
}

#[cfg(any(test, target_os = "macos", target_os = "android"))]
pub(crate) fn strength_from_dbm(dbm: i32) -> u8 {
    dbm.saturating_add(100).saturating_mul(2).clamp(0, 100) as u8
}

#[cfg(any(test, target_os = "windows"))]
pub(crate) fn mac(bytes: &[u8]) -> Option<String> {
    (bytes.len() == 6 && bytes.iter().any(|byte| *byte != 0)).then(|| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<Vec<_>>()
            .join(":")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("address")
    }

    #[test]
    fn prefixes_become_masks() {
        assert_eq!(netmask(ip("10.0.0.1"), 24), "255.255.255.0");
        assert_eq!(netmask(ip("10.0.0.1"), 0), "0.0.0.0");
        assert_eq!(netmask(ip("10.0.0.1"), 32), "255.255.255.255");
        assert_eq!(netmask(ip("fd00::1"), 64), "ffff:ffff:ffff:ffff::");
    }

    #[test]
    fn ipv4_wins_over_ipv6_and_link_local_comes_last() {
        let (address, mask) = pick([
            (ip("fe80::1"), Some(64)),
            (ip("2001:db8::2"), Some(64)),
            (ip("192.168.0.2"), Some(16)),
        ]);
        assert_eq!(address.as_deref(), Some("192.168.0.2"));
        assert_eq!(mask.as_deref(), Some("255.255.0.0"));
        let (address, _) = pick([(ip("fe80::1"), Some(64)), (ip("2001:db8::2"), Some(64))]);
        assert_eq!(address.as_deref(), Some("2001:db8::2"));
        assert_eq!(pick([(ip("127.0.0.1"), Some(8))]), (None, None));
    }

    #[test]
    fn signal_and_hardware_addresses_are_normalised() {
        assert_eq!(strength_from_dbm(-100), 0);
        assert_eq!(strength_from_dbm(-75), 50);
        assert_eq!(strength_from_dbm(-30), 100);
        assert_eq!(
            mac(&[0xaa, 0, 1, 2, 3, 4]).as_deref(),
            Some("aa:00:01:02:03:04")
        );
        assert_eq!(mac(&[0; 6]), None);
        assert_eq!(mac(&[1, 2]), None);
    }
}
