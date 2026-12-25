# nsh-connectivity

Network status, change events, and real internet reachability for [Native Shell](https://nsh.dev) apps, in Rust and in TSX. The API follows Flutter's [`connectivity_plus`](https://pub.dev/packages/connectivity_plus) and React Native's [`NetInfo`](https://github.com/react-native-netinfo/react-native-netinfo), so an app that knows either knows this one.

What it does:

- Reports the live connection types, strongest first: `wifi`, `cellular`, `ethernet`, `bluetooth`, `wimax`, `vpn`, `satellite`, `other`, or `none`.
- Emits debounced change events, and answers for one named interface as well as the aggregate path.
- Probes a 204 endpoint so interface-up is not mistaken for internet-up; a complete non-204 answer is a captive portal.
- Resolves every call exactly once: a value, a coded error, or a cancel.

`docs/parity.md` lists every reference API and what it does here. `docs/decisions.md` says why each choice was made.

## Install

In the app's directory:

```sh
nsh add nsh-connectivity
```

Needs NSH 0.11.0 or later.

The TSX imports are `nsh-connectivity`, `nsh-connectivity/rust` and `nsh-connectivity/memory`.

## Try the demo

The demo in `examples/demo` shows the platform's current path and probes the internet when you refresh. Open it on the web at https://supernsh.github.io/connectivity/ (the browser cannot name the radio, and the probe needs a CORS-enabled endpoint), or download a build of the latest `master`:

| Platform | Download |
|---|---|
| macOS (Apple silicon) | [connectivity-demo-macos-arm64.zip](https://github.com/SuperNSH/connectivity/releases/latest/download/connectivity-demo-macos-arm64.zip) |
| macOS (Intel) | [connectivity-demo-macos-x86_64.zip](https://github.com/SuperNSH/connectivity/releases/latest/download/connectivity-demo-macos-x86_64.zip) |
| Linux x86_64 | [connectivity-demo-linux-x86_64.tar.gz](https://github.com/SuperNSH/connectivity/releases/latest/download/connectivity-demo-linux-x86_64.tar.gz) |
| Linux arm64 | [connectivity-demo-linux-arm64.tar.gz](https://github.com/SuperNSH/connectivity/releases/latest/download/connectivity-demo-linux-arm64.tar.gz) |
| Windows x86_64 | [connectivity-demo-windows-x86_64.zip](https://github.com/SuperNSH/connectivity/releases/latest/download/connectivity-demo-windows-x86_64.zip) |
| Windows arm64 | [connectivity-demo-windows-arm64.zip](https://github.com/SuperNSH/connectivity/releases/latest/download/connectivity-demo-windows-arm64.zip) |
| iOS simulator | [connectivity-demo-ios-simulator.zip](https://github.com/SuperNSH/connectivity/releases/latest/download/connectivity-demo-ios-simulator.zip) |
| Android (arm64) | [connectivity-demo-android.apk](https://github.com/SuperNSH/connectivity/releases/latest/download/connectivity-demo-android.apk) |
| Web (static site) | [connectivity-demo-web.tar.gz](https://github.com/SuperNSH/connectivity/releases/latest/download/connectivity-demo-web.tar.gz) |

- **macOS:** the app is signed ad hoc, not notarized, and needs macOS 14 or later. macOS quarantines what a browser downloads, so clear that before opening it: `xattr -dr com.apple.quarantine <the unzipped .app>`.
- **iOS simulator:** an arm64 simulator build, so it needs Xcode with an iOS simulator runtime on an Apple silicon Mac. Unzip it and install it on a booted simulator with `xcrun simctl install booted <the unzipped .app>`, or drag the `.app` onto the simulator window.

## Install and use it in Rust

Add the crate to `Cargo.toml`:

```toml
[dependencies]
nsh-connectivity = "0.3"
```

```rust
use nsh_connectivity::{ConnectionType, Connectivity, Reachability};

async fn report(connectivity: &Connectivity) -> Result<(), nsh_connectivity::ConnectivityError> {
    let types = connectivity.check_connectivity().await?;
    if types.contains(&ConnectionType::Wifi) {
        // The path is Wi-Fi; reachability still needs a probe.
    }

    let state = connectivity.refresh().await?;
    if state.is_internet_reachable == Reachability::Reachable {
        // A 204 came back.
    }
    Ok(())
}
```

Match on `error.code()` for the cases an app handles, such as `ERR_CONNECTIVITY_PERMISSION_DENIED` or `ERR_CONNECTIVITY_CANCELLED`. `subscribe().await` gives the debounced state; `on_connectivity_changed().await` gives distinct, never-empty type lists.

## Install and use it in TSX

After `nsh add nsh-connectivity`, import as below. From a local checkout instead, add a path dependency in the app's `nsh.json`:

```json
{
  "name": "My app",
  "id": "com.example.app",
  "version": "0.1.0",
  "build": 1,
  "entry": "App.tsx",
  "dependencies": {
    "nsh-connectivity": { "path": "path/to/connectivity" }
  }
}
```

```tsx
import { mount, Text, View } from "nsh";
import { Connectivity, ConnectivityError, useNetInfo } from "nsh-connectivity";

const connectivity = new Connectivity();

function App() {
  const state = useNetInfo(undefined, connectivity);
  const current = state();
  return (
    <View class="flex-1 gap-3 p-4">
      <Text class="text-foreground">{current.connectionType}</Text>
      <Text class="text-foreground">{current.isInternetReachable}</Text>
    </View>
  );
}

mount(App);
```

`fetch()` reads the state without forcing a probe; `refresh()` forces one. `addEventListener(listener)` returns an unsubscribe function and delivers the current state first. A rejection is a `ConnectivityError` with a stable `code`; `asConnectivityError(error)` maps an unknown throw onto one.

`examples/demo` is a complete app. `examples/tsx-app` holds the TSX example and tests, and `examples/rust-app` holds the Rust example and headless test.

## Platforms

| Platform | Source | Status |
|---|---|---|
| iOS, macOS | `NWPathMonitor` through Network.framework's C API | Builds in CI. macOS runs live snapshot and watch tests |
| Android | `ConnectivityManager` over JNI | Builds in CI. Snapshot only; change events answer `ERR_CONNECTIVITY_NOT_AVAILABLE` |
| Windows | `NetworkInformation` through the `windows` crate | Builds and tests in CI |
| Linux | `netdev` for inspection, `if-watch` for events | Builds and tests in CI, including live netlink tests |
| Web | `navigator.onLine` plus `fetch` | Builds in CI. The browser cannot name the radio, so it reports `wifi` when online |
| Everything else | the unsupported backend | Answers `ERR_CONNECTIVITY_NOT_AVAILABLE` without panicking |

Limits:

- **The probe is GET-only.** 204 endpoints reject HEAD, so there is no method setting. On the web the endpoint must allow CORS, or the browser hides the status and the probe reads unreachable.
- **A complete non-204 answer is a captive portal.** The probe does not try to tell a portal from any other intercepting proxy.
- **Android has no change events.** They need a `ConnectivityManager.NetworkCallback` subclass, which is Java the crate does not ship; `watch` answers `ERR_CONNECTIVITY_NOT_AVAILABLE`.
- **Some detail fields are always empty.** No backend fills `bssid`, `strength`, `frequencyMhz`, `linkSpeedMbps`, `cellularGeneration` or `carrier`. Apple and Linux do not read the SSID; Android does not read it either. These are `null` / `None`, not errors.
- **No device or browser has run this code.** CI compiles every bridge and runs the tests on hosted runners; the probes in the Rust suite hit a loopback server, never the live internet.

## The crates it reuses, and why

- [`ureq`](https://crates.io/crates/ureq) 3 with rustls is the native probe: one GET, no async HTTP client.
- [`netdev`](https://crates.io/crates/netdev) 0.47 inspects Linux interfaces, and [`if-watch`](https://crates.io/crates/if-watch) 3.2 reports their changes over netlink.
- [`windows`](https://crates.io/crates/windows) 0.62 binds `Windows.Networking.Connectivity`.
- [`jni`](https://crates.io/crates/jni) 0.21 and [`ndk-context`](https://crates.io/crates/ndk-context) 0.1 make the Android calls over JNI.
- [`block2`](https://crates.io/crates/block2) 0.6 and [`dispatch2`](https://crates.io/crates/dispatch2) 0.3 supply the Apple block and queue for `NWPathMonitor`.
- [`web-sys`](https://crates.io/crates/web-sys), `wasm-bindgen` and `js-sys` bind the browser's `navigator.onLine` and `fetch`.
- [`tokio`](https://crates.io/crates/tokio) provides the channels, timers and task that debounce events and run the probe.
- [`thiserror`](https://crates.io/crates/thiserror) derives the crate error's `Display`.
- `nsh-core` provides NSH's reactivity and `#[native_module]`; `nsh-engine` and `nsh-testing` drive the Rust example's headless test.

## What CI does, and what it does not

CI runs on every push to `master` and on pull requests. Every job runs on GitHub's runners.

- **Format**: `cargo fmt --check` for the root crate and `examples/rust-app`.
- **Rust** on Linux, macOS and Windows: Clippy with `-D warnings` over all targets and the test suite for `nsh-connectivity` and `examples/rust-app`. The tests use the fake backend, a scripted probe, a loopback HTTP server and NSH's headless engine. The macOS job also runs Clippy for iOS and the iOS simulator.
- **Package**: `scripts/publish-crates.sh verify` and `scripts/check-nsh-add.sh`, which installs the packaged `.crate` into a fresh TSX app with `nsh add --path` and checks all three exports.
- **Cross-check** for Android and wasm: Clippy for each target, which compiles each platform's code.
- **TypeScript**: `nsh check`, `nsh build` with no warnings, and `nsh test` in `examples/tsx-app`, plus `nsh check` in `examples/demo`.
- **Demo**, on `master` only: NSH is installed with its official installer, `examples/demo` is packaged for macOS, Linux and Windows, each on both x86_64 and arm64, plus the iOS simulator, Android and the web, and the `latest` release is replaced with those nine builds. The Apple builds are added once GitHub has a free Mac; until then the release keeps the previous ones.
- **Pages**, on `master` only: the demo's web build is deployed to GitHub Pages at https://supernsh.github.io/connectivity/, from the same artifact the release takes.

CI does **not**:

- run the Android backend on a device or emulator, or the iOS build on a simulator;
- run the web backend in a browser;
- hit the live internet from a test;
- check an app's Android manifest for `ACCESS_NETWORK_STATE`.

## Development

Nothing builds on a developer's machine. Compile, test and package in CI, and read the results with `gh run`. `cargo fmt` is the only local command the repo expects.

## License

MIT, as in [LICENSE](LICENSE).
