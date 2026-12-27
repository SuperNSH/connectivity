import { NativeConnectivity } from "nsh-connectivity/native";
import type { Probe } from "./backend";
import { DEFAULT_CONFIGURATION, type ProbeOutcome } from "./types";

export type FetchLike = (
  url: string,
  init: { method: string; mode?: "no-cors"; redirect?: "manual"; signal?: AbortSignal },
) => Promise<{ status: number; type?: string }>;

export function classify(status: number): ProbeOutcome {
  return status === 204 ? "reachable" : "captivePortal";
}

export function httpProbe(fetchImpl?: FetchLike): Probe {
  return async (url, timeoutMs) => {
    const isDefault = url === DEFAULT_CONFIGURATION.reachabilityUrl;
    if (fetchImpl === undefined && isDefault) {
      try {
        return (await NativeConnectivity.probeDefault(timeoutMs)) as ProbeOutcome;
      } catch {
        return "unreachable";
      }
    }
    const run = fetchImpl ?? (globalThis.fetch as unknown as FetchLike | undefined);
    if (run === undefined) return "unreachable";
    const signal = typeof AbortSignal.timeout === "function" ? AbortSignal.timeout(timeoutMs) : undefined;
    try {
      const response = await run(url, { method: "GET", redirect: "manual", signal });
      return response.type === "opaqueredirect" ? "captivePortal" : classify(response.status);
    } catch {
      if (!isDefault) return "unreachable";
    }
    try {
      const response = await run(url, { method: "GET", mode: "no-cors", signal });
      return response.type === "opaque" ? "reachable" : classify(response.status);
    } catch {
      return "unreachable";
    }
  };
}
