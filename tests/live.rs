#![cfg(not(target_arch = "wasm32"))]

use nsh_connectivity::Connectivity;

#[tokio::test]
#[ignore = "reads this machine's real network; CI runs it"]
async fn the_live_connection_has_an_address_and_a_mask() {
    let state = Connectivity::new().fetch(None).await.expect("fetch");
    assert!(state.is_connected, "{state:?}");
    let details = state.details.expect("connected");
    assert!(details.ip_address.is_some(), "no address: {details:?}");
    assert!(details.subnet.is_some(), "no mask: {details:?}");
}

#[tokio::test]
#[ignore = "needs CONNECTIVITY_IFACE, the interface of the default route; CI sets it"]
async fn fetch_knows_the_interface_by_the_name_the_os_gives_it() {
    let name = std::env::var("CONNECTIVITY_IFACE").expect("CONNECTIVITY_IFACE");
    let connectivity = Connectivity::new();
    let whole = connectivity.fetch(None).await.expect("fetch");
    let named = connectivity
        .fetch(Some(&name))
        .await
        .unwrap_or_else(|error| panic!("fetch({name:?}) failed: {error}"));
    assert_eq!(
        named.details.expect("details").ip_address,
        whole.details.expect("details").ip_address,
    );
}
