import type { Probe } from "./backend";
import type { ProbeOutcome } from "./types";

export type FetchLike = (url: string, init: { method: string; signal?: AbortSignal }) => Promise<{ status: number }>;

export function classify(status: number): ProbeOutcome {
  return status === 204 ? "reachable" : "captivePortal";
}

export function httpProbe(fetchImpl?: FetchLike): Probe {
  return async (url, timeoutMs) => {
    const run = fetchImpl ?? (globalThis.fetch as unknown as FetchLike | undefined);
    if (run === undefined) return "unreachable";
    try {
      const signal = typeof AbortSignal.timeout === "function" ? AbortSignal.timeout(timeoutMs) : undefined;
      const response = await run(url, { method: "GET", signal });
      return classify(response.status);
    } catch {
      return "unreachable";
    }
  };
}
