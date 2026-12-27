---
title: Rust & TSX API
summary: Public exports of the nsh-connectivity crate and TSX package.
---

## Rust

| Export | Purpose |
|---|---|
| `Connectivity` | `new`, `with_backend`, `with_probe`, `check_connectivity`, `fetch`, `refresh`, `state`, `configure`, `config`, `subscribe`, `on_connectivity_changed`, `stop` |
| `ConnectivityStream` | `next` yields the list of connection types |
| `NetworkState`, `NetworkDetails`, `ConnectionType`, `Reachability`, `CellularGeneration` | state types |
| `Configuration` | `reachability_url`, `reachability_timeout`, `debounce`, `probe_on_events` |
| `ConnectivityError`, `ErrorKind` | `kind`, `status`, `code` |
| `Backend`, `BackendFuture`, `PlatformEvent`, `PlatformSnapshot`, `InterfaceInfo` | platform seam |
| `Probe`, `HttpProbe`, `ProbeOutcome`, `classify` | reachability probe |
| `FakeBackend`, `FakeProbe` | test doubles |
| `NativeConnectivity`, `NativeSnapshot`, `NativeInterface` | native module behind `nsh-connectivity/native` |

## TSX

| Import | Exports |
|---|---|
| `nsh-connectivity` | `Connectivity`, `ConnectivityOptions`, `useNetInfo`, `addEventListener`, `fetch`, `refresh`, `configure`, `defaultConnectivity` |
| `nsh-connectivity` | `rustBackend`, `httpProbe`, `classify`, `FetchLike`, `ConnectivityBackend`, `Probe`, `Timers`, `SYSTEM_TIMERS` |
| `nsh-connectivity` | `NetworkState`, `NetworkDetails`, `InterfaceInfo`, `ConnectionType`, `Reachability`, `CellularGeneration`, `Configuration`, `PlatformEvent`, `PlatformSnapshot`, `ProbeOutcome`, `DEFAULT_CONFIGURATION`, `UNKNOWN_STATE` |
| `nsh-connectivity` | `ConnectivityError`, `ConnectivityErrorCode`, `asConnectivityError`, `isConnectivityErrorCode` |
| `nsh-connectivity` | `memoryBackend`, `MemoryBackend`, `scriptedProbe`, `ScriptedProbe`, `manualClock`, `ManualClock`, `WIFI_SNAPSHOT` |
| `nsh-connectivity/rust` | `rustBackend` |
| `nsh-connectivity/memory` | memory backend, scripted probe and manual clock |

A `Connectivity` instance also has `checkConnectivity`, `onConnectivityChanged`, `state`, `configuration` and `stop`.

## Error codes

`ERR_CONNECTIVITY_NOT_AVAILABLE`, `ERR_CONNECTIVITY_PERMISSION_DENIED`, `ERR_CONNECTIVITY_CANCELLED`, `ERR_CONNECTIVITY_TIMEOUT`, `ERR_CONNECTIVITY_UNKNOWN_INTERFACE`, `ERR_CONNECTIVITY_BACKEND`, `ERR_CONNECTIVITY_INVALID_ARGUMENT`.
