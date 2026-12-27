import { NativeConnectivity } from "nsh-connectivity/native";
import type { ConnectivityBackend } from "./backend";
import { asConnectivityError } from "./errors";
import type { CellularGeneration, ConnectionType, InterfaceInfo, PlatformEvent, PlatformSnapshot } from "./types";

export function rustBackend(): ConnectivityBackend {
  return new RustBackend();
}

type NativeInterface = NonNullable<Awaited<ReturnType<NativeConnectivity["snapshot"]>>["interface"]>;

function toInterface(raw: NativeInterface): InterfaceInfo {
  return {
    name: raw.name,
    type: raw.kind as ConnectionType,
    ipAddress: raw.ipAddress ?? null,
    subnet: raw.subnet ?? null,
    ssid: raw.ssid ?? null,
    bssid: raw.bssid ?? null,
    strength: raw.strength ?? null,
    frequencyMhz: raw.frequencyMhz ?? null,
    linkSpeedMbps: raw.linkSpeedMbps ?? null,
    cellularGeneration: (raw.cellularGeneration ?? null) as CellularGeneration | null,
    carrier: raw.carrier ?? null,
  };
}

class RustBackend implements ConnectivityBackend {
  private native: NativeConnectivity | null = null;

  private handle(): NativeConnectivity {
    this.native ??= new NativeConnectivity();
    return this.native;
  }

  async snapshot(): Promise<PlatformSnapshot> {
    try {
      const raw = await this.handle().snapshot();
      return {
        types: raw.types as ConnectionType[],
        interface: raw.interface === null || raw.interface === undefined ? null : toInterface(raw.interface),
        interfaces: raw.interfaces.map(toInterface),
        isExpensive: raw.isExpensive,
        captivePortal: raw.captivePortal,
      };
    } catch (error) {
      throw asConnectivityError(error);
    }
  }

  async watch(sink: (event: PlatformEvent) => void): Promise<void> {
    const native = this.handle();
    try {
      await native.watch();
    } catch (error) {
      throw asConnectivityError(error);
    }
    void (async () => {
      try {
        while (await native.nextEvent()) sink({});
      } catch {
      }
    })();
  }

  stopWatching(): void {
    this.native?.stopWatching();
  }
}
