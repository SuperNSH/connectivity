# Changelog

## [0.5.2] - 2026-12-31

- Require NSH 0.12.0.

## [0.5.1] - 2026-12-30

- Require NSH 0.12.0.

## [0.5.0] - 2026-12-28

- Android delivers change events. The crate adds the normal permissions `ACCESS_WIFI_STATE` and `READ_BASIC_PHONE_STATE` to the app; neither prompts.
- Listeners learn reachability without a platform event or `refresh()`. `state()` and a new subscription read the network again when nothing is watching.
- Each `Connectivity` instance watches on its own, so `stop()` on one leaves the others running. In Rust, dropping the first `refresh()` no longer cancels the other callers.
- Linux counts an interface only with a default route, a tunnel, or a physical device with an address.
- `captivePortal` also comes from the system on Android, Windows and NetworkManager.
- `ipAddress` and `subnet` are filled on every native platform, and `isConnectionExpensive` on Linux and the web. Wi-Fi and cellular details are filled where the system gives them without a new prompt. On iOS the network name needs the Wi-Fi information entitlement and location access.
- `fetch(name)` accepts any live interface. On Windows the name is the adapter name, not the network name.
- Web: the connection type comes from `navigator.connection`, else `"unknown"` instead of `"wifi"`.
- The probe does not follow redirects, uses the system trust store, and uses the system proxy on macOS, Windows and Android.
- The default probe address is `https://connectivitycheck.gstatic.com/generate_204`, so Google sees the device's IP address. `configure` replaces it.
- The macOS job's commands passed locally on 2026-12-28 while GitHub's macOS runners were busy.

## [0.4.0] - 2026-12-27

- Require NSH 0.11.1.

## [0.3.0] - 2026-12-24

- Require NSH 0.11.0.

## [0.2.0] - 2026-12-18

- Require NSH 0.10.1.

## [0.1.0] - 2026-12-09

- Move the crate and TypeScript package to the unified root layout, and require NSH 0.9.0.
- CI run [48341496776](https://github.com/SuperNSH/connectivity/actions/runs/48341496776) passed every Linux, Windows, Android and web job; with GitHub's macOS runners unavailable, the macOS and iOS jobs' commands passed locally on 2026-12-09.

## [0.0.1] - 2026-11-24

- First release on crates.io.
