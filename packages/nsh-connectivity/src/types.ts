export type ConnectionType =
  | "unknown"
  | "none"
  | "cellular"
  | "wifi"
  | "bluetooth"
  | "ethernet"
  | "wimax"
  | "vpn"
  | "satellite"
  | "other";

export type Reachability = "unknown" | "reachable" | "unreachable";

export type CellularGeneration = "2g" | "3g" | "4g" | "5g";

export type ProbeOutcome = "reachable" | "captivePortal" | "unreachable";

export interface InterfaceInfo {
  name: string;
  type: ConnectionType;
  ipAddress: string | null;
  subnet: string | null;
  ssid: string | null;
}

export interface NetworkDetails {
  isConnectionExpensive: boolean;
  captivePortal: boolean;
  ssid: string | null;
  bssid: string | null;
  strength: number | null;
  ipAddress: string | null;
  subnet: string | null;
  frequencyMhz: number | null;
  linkSpeedMbps: number | null;
  cellularGeneration: CellularGeneration | null;
  carrier: string | null;
}

export interface NetworkState {
  connectionType: ConnectionType;
  isConnected: boolean;
  isInternetReachable: Reachability;
  details: NetworkDetails | null;
}

export interface PlatformSnapshot {
  types: ConnectionType[];
  interface: InterfaceInfo | null;
  isExpensive: boolean;
}

export type PlatformEvent = Record<string, never>;

export interface Configuration {
  reachabilityUrl: string;
  reachabilityTimeoutMs: number;
  debounceMs: number;
  probeOnEvents: boolean;
}

export const DEFAULT_CONFIGURATION: Configuration = {
  reachabilityUrl: "https://connectivitycheck.gstatic.com/generate_204",
  reachabilityTimeoutMs: 10000,
  debounceMs: 500,
  probeOnEvents: true,
};

export const UNKNOWN_STATE: NetworkState = {
  connectionType: "unknown",
  isConnected: false,
  isInternetReachable: "unknown",
  details: null,
};

export function listed(types: readonly ConnectionType[]): ConnectionType[] {
  return types.length === 0 ? ["none"] : [...types];
}

export function stateOf(snapshot: PlatformSnapshot, reach: Reachability, captivePortal: boolean): NetworkState {
  const first = snapshot.types[0];
  if (first === undefined) {
    return { connectionType: "none", isConnected: false, isInternetReachable: "unreachable", details: null };
  }
  const iface = snapshot.interface;
  return {
    connectionType: first,
    isConnected: true,
    isInternetReachable: reach,
    details: {
      isConnectionExpensive: snapshot.isExpensive,
      captivePortal,
      ssid: iface?.ssid ?? null,
      bssid: null,
      strength: null,
      ipAddress: iface?.ipAddress ?? null,
      subnet: iface?.subnet ?? null,
      frequencyMhz: null,
      linkSpeedMbps: null,
      cellularGeneration: null,
      carrier: null,
    },
  };
}

export function sameValue(a: unknown, b: unknown): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}
