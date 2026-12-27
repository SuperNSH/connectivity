import type { ConnectivityBackend, Probe, Timers } from "./backend";
import { type ConnectivityErrorCode, ConnectivityError } from "./errors";
import type { PlatformEvent, PlatformSnapshot, ProbeOutcome } from "./types";

export interface MemoryBackend extends ConnectivityBackend {
  setSnapshot(answer: PlatformSnapshot | ConnectivityErrorCode): void;
  setWatchError(code: ConnectivityErrorCode | null): void;
  emitEvent(): boolean;
  watchers(): number;
  stopped(): number;
  snapshots(): number;
}

export const WIFI_SNAPSHOT: PlatformSnapshot = {
  types: ["wifi"],
  interface: { name: "wlan0", type: "wifi", ipAddress: "192.168.1.20", subnet: "255.255.255.0", ssid: "Home" },
  isExpensive: false,
};

export function memoryBackend(): MemoryBackend {
  let answer: PlatformSnapshot | ConnectivityErrorCode = WIFI_SNAPSHOT;
  let watchError: ConnectivityErrorCode | null = null;
  let sink: ((event: PlatformEvent) => void) | null = null;
  let watchers = 0;
  let stopped = 0;
  let snapshots = 0;
  return {
    snapshot() {
      snapshots += 1;
      const now = answer;
      return typeof now === "string" ? Promise.reject(new ConnectivityError(now)) : Promise.resolve(structuredCopy(now));
    },
    watch(next) {
      if (watchError !== null) {
        const code = watchError;
        watchError = null;
        return Promise.reject(new ConnectivityError(code));
      }
      sink = next;
      watchers += 1;
      return Promise.resolve();
    },
    stopWatching() {
      sink = null;
      stopped += 1;
    },
    setSnapshot(next) {
      answer = next;
    },
    setWatchError(code) {
      watchError = code;
    },
    emitEvent() {
      if (sink === null) return false;
      sink({});
      return true;
    },
    watchers: () => watchers,
    stopped: () => stopped,
    snapshots: () => snapshots,
  };
}

function structuredCopy(snapshot: PlatformSnapshot): PlatformSnapshot {
  return {
    ...snapshot,
    types: [...snapshot.types],
    interface: snapshot.interface === null ? null : { ...snapshot.interface },
    interfaces: snapshot.interfaces?.map((found) => ({ ...found })),
  };
}

export interface ScriptedProbe {
  readonly probe: Probe;
  setOutcome(outcome: ProbeOutcome | null): void;
  probes(): number;
  urls(): string[];
}

export function scriptedProbe(outcome: ProbeOutcome | null): ScriptedProbe {
  let next = outcome;
  const urls: string[] = [];
  return {
    probe: (url) => {
      urls.push(url);
      const now = next;
      return now === null ? new Promise<ProbeOutcome>(() => {}) : Promise.resolve(now);
    },
    setOutcome(value) {
      next = value;
    },
    probes: () => urls.length,
    urls: () => [...urls],
  };
}

export interface ManualClock extends Timers {
  now(): number;
  advance(ms: number): Promise<void>;
  settle(): Promise<void>;
}

export function manualClock(): ManualClock {
  let now = 0;
  let nextId = 1;
  const timers = new Map<number, { at: number; run: () => void }>();
  const settle = async () => {
    for (let i = 0; i < 50; i++) await Promise.resolve();
  };
  return {
    setTimeout(run, ms) {
      const id = nextId++;
      timers.set(id, { at: now + Math.max(0, ms), run });
      return id;
    },
    clearTimeout(handle) {
      timers.delete(handle as number);
    },
    now: () => now,
    settle,
    async advance(ms) {
      const target = now + ms;
      await settle();
      for (;;) {
        let due: [number, { at: number; run: () => void }] | null = null;
        for (const entry of timers) {
          if (entry[1].at <= target && (due === null || entry[1].at < due[1].at)) due = entry;
        }
        if (due === null) break;
        timers.delete(due[0]);
        now = due[1].at;
        due[1].run();
        await settle();
      }
      now = target;
      await settle();
    },
  };
}
