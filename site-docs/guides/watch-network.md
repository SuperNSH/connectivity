---
title: Watch the Network
summary: Show live network state, react to changes and tune the reachability probe.
---

## Show the state in a screen

`useNetInfo` returns an accessor. Call it inside JSX so the text updates. The listener is removed when the component is cleaned up.

```tsx
import { Text, View } from "nsh";
import { Connectivity, useNetInfo } from "nsh-connectivity";
import { rustBackend } from "nsh-connectivity/rust";

const connectivity = new Connectivity({ backend: rustBackend() });

export function Status() {
  const state = useNetInfo({ debounceMs: 500 }, connectivity);
  return (
    <View class="p-4">
      <Text class="text-foreground">{state().isConnected ? state().connectionType : "offline"}</Text>
    </View>
  );
}
```

## Listen outside the UI

In TSX, `addEventListener` returns a function that removes the listener. In Rust, `subscribe` returns a Tokio watch receiver and must be called inside a Tokio runtime. NSH runs its tasks inside one.

```tsx
import { Connectivity } from "nsh-connectivity";
import { rustBackend } from "nsh-connectivity/rust";

const connectivity = new Connectivity({ backend: rustBackend() });

export function watch(): () => void {
  return connectivity.addEventListener((state) => {
    console.log(state.connectionType, state.isInternetReachable);
  });
}
```
```rust
use nsh_connectivity::{Connectivity, ConnectivityError};

pub async fn watch(connectivity: Connectivity) -> Result<(), ConnectivityError> {
    let mut states = connectivity.subscribe().await?;
    while states.changed().await.is_ok() {
        let state = states.borrow().clone();
        println!("{}", state.connection_type.as_str());
    }
    Ok(())
}
```

`stop` cancels calls in progress with `ERR_CONNECTIVITY_CANCELLED` and ends watching. In TSX it also removes all listeners.

## Configure the probe

```tsx
import { Connectivity } from "nsh-connectivity";
import { rustBackend } from "nsh-connectivity/rust";

const connectivity = new Connectivity({
  backend: rustBackend(),
  configuration: {
    reachabilityUrl: "https://example.com/generate_204",
    reachabilityTimeoutMs: 5000,
    probeOnEvents: true,
  },
});
```
```rust
use std::time::Duration;
use nsh_connectivity::{Configuration, Connectivity};

pub fn configured() -> Connectivity {
    let connectivity = Connectivity::new();
    let mut configuration = Configuration::default();
    configuration.reachability_url = "https://example.com/generate_204".to_owned();
    configuration.reachability_timeout = Duration::from_secs(5);
    connectivity.configure(configuration);
    connectivity
}
```

Replace the example URL with an endpoint you control that answers 204. Any other status is treated as a captive portal: `isInternetReachable` is `unreachable` and `details.captivePortal` is true. The Rust probe on native platforms does not follow redirects, so a redirect counts as a captive portal. The default TSX probe and the Rust web probe use `fetch`, which follows redirects, so a redirect that ends in a 204 reads as reachable.

## Test without a network

```tsx
import { Connectivity, memoryBackend, scriptedProbe } from "nsh-connectivity";

const backend = memoryBackend();
const probe = scriptedProbe("captivePortal");
const connectivity = new Connectivity({ backend, probe: probe.probe });
```
```rust
use nsh_connectivity::{Connectivity, FakeBackend, FakeProbe, ProbeOutcome};

pub fn fake() -> Connectivity {
    Connectivity::with_backend(FakeBackend::new())
        .with_probe(FakeProbe::answering(ProbeOutcome::CaptivePortal))
}
```
