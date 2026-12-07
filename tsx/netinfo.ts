import { type Accessor, cleanup, signal } from "nsh";
import { Connectivity } from "./state";
import { type Configuration, type NetworkState, UNKNOWN_STATE } from "./types";

let shared: Connectivity | null = null;

export function defaultConnectivity(): Connectivity {
  shared ??= new Connectivity();
  return shared;
}

export function configure(config: Partial<Configuration>): void {
  defaultConnectivity().configure(config);
}

export function fetch(interfaceName?: string): Promise<NetworkState> {
  return defaultConnectivity().fetch(interfaceName);
}

export function refresh(): Promise<NetworkState> {
  return defaultConnectivity().refresh();
}

export function addEventListener(listener: (state: NetworkState) => void): () => void {
  return defaultConnectivity().addEventListener(listener);
}

export function useNetInfo(config?: Partial<Configuration>, connectivity?: Connectivity): Accessor<NetworkState> {
  const handle = connectivity ?? defaultConnectivity();
  if (config !== undefined) handle.configure(config);
  const state = signal<NetworkState>(UNKNOWN_STATE);
  const stop = handle.addEventListener((next) => state.set(next));
  cleanup(stop);
  return state;
}
