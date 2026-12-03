import type { PlatformEvent, PlatformSnapshot, ProbeOutcome } from "./types";

export interface ConnectivityBackend {
  snapshot(): Promise<PlatformSnapshot>;
  watch(sink: (event: PlatformEvent) => void): Promise<void>;
  stopWatching(): void;
}

export type Probe = (url: string, timeoutMs: number) => Promise<ProbeOutcome>;

export interface Timers {
  setTimeout(run: () => void, ms: number): unknown;
  clearTimeout(handle: unknown): void;
}

export const SYSTEM_TIMERS: Timers = {
  setTimeout: (run, ms) => setTimeout(run, ms),
  clearTimeout: (handle) => clearTimeout(handle as number),
};
