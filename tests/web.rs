#![cfg(target_arch = "wasm32")]

use std::time::Duration;

use nsh_connectivity::{
    Configuration, ConnectionType, Connectivity, HttpProbe, Probe, ProbeOutcome,
};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

const SERVER: &str = "http://127.0.0.1:8765";
const WAIT: Duration = Duration::from_secs(20);

#[wasm_bindgen_test]
async fn the_default_probe_reaches_an_online_browser() {
    let url = Configuration::default().reachability_url;
    assert_eq!(HttpProbe.probe(&url, WAIT).await, ProbeOutcome::Reachable);
}

#[wasm_bindgen_test]
async fn a_204_with_cors_is_reachable() {
    let url = format!("{SERVER}/generate_204");
    assert_eq!(HttpProbe.probe(&url, WAIT).await, ProbeOutcome::Reachable);
}

#[wasm_bindgen_test]
async fn a_redirect_is_a_captive_portal() {
    let url = format!("{SERVER}/redirect");
    assert_eq!(
        HttpProbe.probe(&url, WAIT).await,
        ProbeOutcome::CaptivePortal
    );
}

#[wasm_bindgen_test]
async fn a_browser_that_names_no_radio_is_not_assumed_to_be_on_wifi() {
    let types = Connectivity::new()
        .check_connectivity()
        .await
        .expect("check");
    assert_eq!(types, vec![ConnectionType::Unknown]);
}
