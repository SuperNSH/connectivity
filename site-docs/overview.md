---
title: Overview & Installation
summary: Network type, changes and internet reachability for Native Shell Rust and TSX apps.
---

## What it is

`nsh-connectivity` tells you which kind of network the device is on, when that changes, and whether the internet is actually reachable. Reachability comes from a real HTTP request that must end in a 204, so a connected network alone does not count as online. Some redirecting captive portals can still pass, see [Watching the network](/connectivity/latest/docs/guides/watch-network/).

## Installation

```bash
# TSX
nsh add nsh-connectivity

# Rust
cargo add nsh-connectivity
```

## Quick Start

```tsx
import { Connectivity } from "nsh-connectivity";
import { rustBackend } from "nsh-connectivity/rust";

const connectivity = new Connectivity({ backend: rustBackend() });

export async function checkOnline(): Promise<boolean> {
  const state = await connectivity.refresh();
  return state.isInternetReachable === "reachable";
}
```
```rust
use nsh_connectivity::{Connectivity, ConnectivityError, Reachability};

pub async fn check_online() -> Result<bool, ConnectivityError> {
    let state = Connectivity::new().refresh().await?;
    Ok(state.is_internet_reachable == Reachability::Reachable)
}
```

`refresh` runs the reachability probe. `fetch` reads the network without probing.

## Platform support

| Platform | Current network | Change events | Details filled in |
|---|---|---|---|
| macOS, iOS | yes | yes | expensive flag; no SSID or IP address |
| Android | yes | no | expensive flag; no SSID or IP address |
| Windows | yes | yes | SSID on Wi-Fi, expensive flag; no IP address |
| Linux | yes | yes | IP address and subnet; no SSID |
| Web | online or offline only | yes | none; online is reported as `wifi` |

## Limits

- On Android, listeners and subscriptions get the current state but never a change. No error is raised. Call `refresh` again when you need a new reading.
- No backend fills `bssid`, signal strength, frequency, link speed, cellular generation or carrier.
- On the web the probe is subject to CORS, so set a reachability URL that your page may request.
- The default probe URL is `https://connectivitycheck.gstatic.com/generate_204`. Only a 204 answer counts as reachable.
- The project README says the code has not been run on a device or in a browser.

Next: [Watch the network](/connectivity/latest/docs/guides/watch-network/).
