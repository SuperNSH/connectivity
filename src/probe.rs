use std::time::Duration;

use crate::{
    backend::BackendFuture,
    types::{DEFAULT_REACHABILITY_URL, ProbeOutcome},
};

pub trait Probe: Send + Sync {
    fn probe(&self, url: &str, timeout: Duration) -> BackendFuture<'_, ProbeOutcome>;
}

pub fn classify(status: u16) -> ProbeOutcome {
    if status == 204 {
        ProbeOutcome::Reachable
    } else {
        ProbeOutcome::CaptivePortal
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct HttpProbe;

#[cfg(not(target_arch = "wasm32"))]
impl Probe for HttpProbe {
    fn probe(&self, url: &str, timeout: Duration) -> BackendFuture<'_, ProbeOutcome> {
        let url = url.to_owned();
        Box::pin(async move {
            let portal =
                (url == DEFAULT_REACHABILITY_URL).then_some(crate::types::DEFAULT_PORTAL_URL);
            crate::rt::blocking(move || check(&url, portal, timeout))
                .await
                .unwrap_or(ProbeOutcome::Unreachable)
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn check(url: &str, portal: Option<&str>, timeout: Duration) -> ProbeOutcome {
    let Some(portal) = portal else {
        return get(url, timeout);
    };
    match get(url, timeout * 3 / 4) {
        ProbeOutcome::Unreachable => match get(portal, timeout / 5) {
            ProbeOutcome::CaptivePortal => ProbeOutcome::CaptivePortal,
            _ => ProbeOutcome::Unreachable,
        },
        answered => answered,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn get(url: &str, timeout: Duration) -> ProbeOutcome {
    #[cfg(target_os = "android")]
    if url.starts_with("https:") {
        return crate::platform::system_get(url, timeout)
            .map_or(ProbeOutcome::Unreachable, classify);
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false);
    #[cfg(not(target_os = "android"))]
    let config = config.tls_config(
        ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build(),
    );
    #[cfg(target_vendor = "apple")]
    let config = match crate::platform::system_proxy(url) {
        Some(proxy) if ureq::Proxy::try_from_env().is_none() => config.proxy(Some(proxy)),
        _ => config,
    };
    let agent: ureq::Agent = config.build().into();
    match agent.get(url).call() {
        Ok(response) => classify(response.status().as_u16()),
        Err(_) => ProbeOutcome::Unreachable,
    }
}

#[cfg(target_arch = "wasm32")]
impl Probe for HttpProbe {
    fn probe(&self, url: &str, timeout: Duration) -> BackendFuture<'_, ProbeOutcome> {
        let url = url.to_owned();
        Box::pin(async move { web_get(&url, timeout).await })
    }
}

#[cfg(target_arch = "wasm32")]
async fn web_get(url: &str, timeout: Duration) -> ProbeOutcome {
    if let Some((status, kind)) = fetch(url, timeout, "cors", "manual").await {
        return if kind == "opaqueredirect" {
            ProbeOutcome::CaptivePortal
        } else {
            classify(status)
        };
    }
    if url != DEFAULT_REACHABILITY_URL {
        return ProbeOutcome::Unreachable;
    }
    match fetch(url, timeout, "no-cors", "follow").await {
        Some((_, kind)) if kind == "opaque" => ProbeOutcome::Reachable,
        Some((status, _)) => classify(status),
        None => ProbeOutcome::Unreachable,
    }
}

#[cfg(target_arch = "wasm32")]
async fn fetch(url: &str, timeout: Duration, mode: &str, redirect: &str) -> Option<(u16, String)> {
    use wasm_bindgen::{JsCast, JsValue};
    let global = js_sys::global();
    let fetch = js_sys::Reflect::get(&global, &JsValue::from_str("fetch"))
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let init = web_sys::RequestInit::new();
    init.set_method("GET");
    for (key, value) in [
        ("mode", mode),
        ("redirect", redirect),
        ("cache", "no-store"),
    ] {
        js_sys::Reflect::set(&init, &JsValue::from_str(key), &JsValue::from_str(value)).ok()?;
    }
    let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
    init.set_signal(Some(&web_sys::AbortSignal::timeout_with_u32(ms)));
    let promise = fetch
        .call2(&global, &JsValue::from_str(url), &init)
        .ok()?
        .dyn_into::<js_sys::Promise>()
        .ok()?;
    let response = wasm_bindgen_futures::JsFuture::from(promise).await.ok()?;
    let kind = js_sys::Reflect::get(&response, &JsValue::from_str("type"))
        .ok()?
        .as_string()
        .unwrap_or_default();
    let response = response.dyn_into::<web_sys::Response>().ok()?;
    Some((response.status(), kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_204_is_reachable() {
        assert_eq!(classify(204), ProbeOutcome::Reachable);
        for status in [200, 302, 404, 500, 511] {
            assert_eq!(classify(status), ProbeOutcome::CaptivePortal);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn serve(status: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("loopback");
        let url = format!("http://{}/", listener.local_addr().expect("address"));
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let _ = stream.read(&mut [0; 4096]);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        url
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_portal_that_breaks_https_is_found_over_plain_http() {
        let wait = Duration::from_secs(8);
        let broken = {
            let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("loopback");
            format!("https://{}/", closed.local_addr().expect("address"))
        };
        let login = serve("302 Found");
        let open = serve("204 No Content");
        assert_eq!(
            check(&broken, Some(&login), wait),
            ProbeOutcome::CaptivePortal
        );
        assert_eq!(check(&broken, Some(&open), wait), ProbeOutcome::Unreachable);
        assert_eq!(check(&broken, None, wait), ProbeOutcome::Unreachable);
        assert_eq!(check(&open, Some(&login), wait), ProbeOutcome::Reachable);
    }
}
