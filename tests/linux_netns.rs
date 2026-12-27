#![cfg(target_os = "linux")]

use std::{
    process::Command,
    time::{Duration, Instant},
};

use nsh_connectivity::{
    Configuration, ConnectionType, Connectivity, FakeProbe, NetworkState, ProbeOutcome,
};
use tokio::sync::watch::Receiver;

fn ip(args: &str) {
    let status = Command::new("ip")
        .args(args.split_whitespace())
        .status()
        .expect("ip runs");
    assert!(status.success(), "ip {args}");
}

fn clean() {
    assert_ne!(
        std::fs::read_link("/proc/self/ns/net").expect("own namespace"),
        std::fs::read_link("/proc/1/ns/net").expect("init namespace"),
        "these tests delete every link: run them through tools/linux-netns.sh"
    );
    for entry in std::fs::read_dir("/sys/class/net").expect("sysfs") {
        let name = entry.expect("entry").file_name();
        let name = name.to_string_lossy();
        if name != "lo" {
            let _ = Command::new("ip").args(["link", "del", &name]).status();
        }
    }
}

fn pair(name: &str) {
    ip(&format!("link add {name} type veth peer name {name}p"));
    ip(&format!("link set {name} up"));
    ip(&format!("link set {name}p up"));
}

fn uplink() {
    pair("up0");
    ip("addr add 192.0.2.10/24 dev up0");
    ip("route add default via 192.0.2.1 dev up0");
}

fn container_bridge() {
    ip("link add docker0 type bridge");
    pair("veth1");
    ip("link set veth1p master docker0");
    ip("addr add 172.17.0.1/16 dev docker0");
    ip("link set docker0 up");
}

fn handle() -> Connectivity {
    let connectivity =
        Connectivity::new().with_probe(FakeProbe::answering(ProbeOutcome::Reachable));
    connectivity.configure(Configuration {
        debounce: Duration::from_millis(100),
        ..Configuration::default()
    });
    connectivity
}

async fn settle() {
    tokio::time::sleep(Duration::from_secs(1)).await;
}

async fn until(states: &mut Receiver<NetworkState>, wanted: ConnectionType) {
    let found = tokio::time::timeout(Duration::from_secs(10), async {
        states
            .wait_for(|state| state.connection_type == wanted)
            .await
            .map(|_| ())
    })
    .await;
    assert!(
        matches!(found, Ok(Ok(()))),
        "never saw {wanted:?}: {:?}",
        states.borrow().clone()
    );
}

#[tokio::test]
#[ignore = "needs a private network namespace; tools/linux-netns.sh runs it"]
async fn virtual_links_without_a_route_are_not_a_connection() {
    clean();
    container_bridge();
    settle().await;
    let state = handle().fetch(None).await.expect("fetch");
    assert!(!state.is_connected, "{state:?}");
    assert_eq!(state.connection_type, ConnectionType::None);
}

#[tokio::test]
#[ignore = "needs a private network namespace; tools/linux-netns.sh runs it"]
async fn the_default_route_names_the_connection() {
    clean();
    container_bridge();
    uplink();
    settle().await;
    let connectivity = handle();
    let state = connectivity.fetch(None).await.expect("fetch");
    let details = state.details.expect("connected");
    assert_eq!(details.ip_address.as_deref(), Some("192.0.2.10"));
    assert_eq!(details.subnet.as_deref(), Some("255.255.255.0"));
    assert_eq!(
        connectivity.check_connectivity().await.expect("check"),
        vec![ConnectionType::Ethernet]
    );
}

#[tokio::test]
#[ignore = "needs a private network namespace; tools/linux-netns.sh runs it"]
async fn fetch_finds_an_interface_beside_the_primary() {
    clean();
    container_bridge();
    uplink();
    let connectivity = handle();
    let deadline = Instant::now() + Duration::from_secs(10);
    let state = loop {
        match connectivity.fetch(Some("docker0")).await {
            Ok(state) => break state,
            Err(error) => assert!(Instant::now() < deadline, "docker0 exists: {error:?}"),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(
        state.details.expect("its details").ip_address.as_deref(),
        Some("172.17.0.1")
    );
}

#[tokio::test]
#[ignore = "needs a private network namespace; tools/linux-netns.sh runs it"]
async fn two_instances_follow_a_route_change_and_stop_alone() {
    clean();
    uplink();
    settle().await;
    let first = handle();
    let second = handle();
    let mut first_states = first.subscribe().await.expect("first");
    let mut second_states = second.subscribe().await.expect("second");
    until(&mut first_states, ConnectionType::Ethernet).await;
    until(&mut second_states, ConnectionType::Ethernet).await;

    ip("route del default");
    until(&mut first_states, ConnectionType::None).await;
    until(&mut second_states, ConnectionType::None).await;

    second.stop();
    ip("route add default via 192.0.2.1 dev up0");
    until(&mut first_states, ConnectionType::Ethernet).await;
}

#[tokio::test]
#[ignore = "needs a private network namespace; tools/linux-netns.sh runs it"]
async fn losing_the_carrier_is_an_event() {
    clean();
    uplink();
    settle().await;
    let connectivity = handle();
    let mut states = connectivity.subscribe().await.expect("subscribe");
    until(&mut states, ConnectionType::Ethernet).await;
    ip("link set up0p down");
    until(&mut states, ConnectionType::None).await;
    ip("link set up0p up");
    until(&mut states, ConnectionType::Ethernet).await;
}
