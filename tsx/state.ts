import { type ConnectivityBackend, type Probe, SYSTEM_TIMERS, type Timers } from "./backend";
import { asConnectivityError, ConnectivityError } from "./errors";
import { httpProbe } from "./probe";
import { rustBackend } from "./rust";
import {
  type Configuration,
  type ConnectionType,
  DEFAULT_CONFIGURATION,
  listed,
  type NetworkState,
  type PlatformSnapshot,
  type ProbeOutcome,
  type Reachability,
  sameValue,
  stateOf,
} from "./types";

export interface ConnectivityOptions {
  backend?: ConnectivityBackend;
  probe?: Probe;
  timers?: Timers;
  configuration?: Partial<Configuration>;
}

type StateListener = (state: NetworkState) => void;
type TypesListener = (types: ConnectionType[]) => void;

export class Connectivity {
  private readonly backend: ConnectivityBackend;
  private readonly probe: Probe;
  private readonly timers: Timers;
  private config: Configuration;
  private current: NetworkState | null = null;
  private types: ConnectionType[] | null = null;
  private reach: [Reachability, boolean] = ["unknown", false];
  private inflight: Promise<NetworkState> | null = null;
  private readonly cancels = new Set<(error: ConnectivityError) => void>();
  private readonly stateListeners = new Set<StateListener>();
  private readonly typesListeners = new Set<TypesListener>();
  private lastTypes: ConnectionType[] | null = null;
  private generation = 0;
  private watching = false;
  private hubOpen = false;
  private opening: (() => void)[] | null = null;
  private debounce: unknown = null;

  constructor(options: ConnectivityOptions = {}) {
    this.backend = options.backend ?? rustBackend();
    this.probe = options.probe ?? httpProbe();
    this.timers = options.timers ?? SYSTEM_TIMERS;
    this.config = { ...DEFAULT_CONFIGURATION, ...options.configuration };
  }

  checkConnectivity(): Promise<ConnectionType[]> {
    return this.guarded(async () => listed((await this.snapshot()).types));
  }

  onConnectivityChanged(listener: TypesListener): () => void {
    this.typesListeners.add(listener);
    this.openHub(() => {
      if (this.typesListeners.has(listener) && this.types !== null) listener(listed(this.types));
    });
    return () => this.leave(() => this.typesListeners.delete(listener));
  }

  fetch(interfaceName?: string): Promise<NetworkState> {
    if (interfaceName === "") return Promise.reject(new ConnectivityError("ERR_CONNECTIVITY_INVALID_ARGUMENT"));
    return this.guarded(async () => {
      const snapshot = await this.snapshot();
      const state = this.absorb(snapshot, null);
      if (interfaceName === undefined) return state;
      const primary = snapshot.interface;
      if (primary !== null && primary.name === interfaceName) return { ...state, connectionType: primary.type };
      const found = snapshot.interfaces?.find((candidate) => candidate.name === interfaceName);
      if (found === undefined) throw new ConnectivityError("ERR_CONNECTIVITY_UNKNOWN_INTERFACE");
      const alone = { types: [found.type], interface: found, isExpensive: found.type === "cellular" };
      return stateOf(alone, "unknown", false);
    });
  }

  refresh(): Promise<NetworkState> {
    if (this.inflight === null) {
      const cycle = this.cycle();
      this.inflight = cycle;
      const clear = () => {
        if (this.inflight === cycle) this.inflight = null;
      };
      cycle.then(clear, clear);
    }
    const shared = this.inflight;
    return this.guarded(() => shared);
  }

  state(): Promise<NetworkState> {
    const current = this.current;
    if (this.watching && current !== null) return Promise.resolve(current);
    return this.fetch();
  }

  configure(config: Partial<Configuration>): void {
    this.config = { ...this.config, ...config };
  }

  configuration(): Configuration {
    return { ...this.config };
  }

  addEventListener(listener: StateListener): () => void {
    this.stateListeners.add(listener);
    this.openHub(() => {
      if (this.stateListeners.has(listener) && this.current !== null) listener(this.current);
    });
    return () => this.leave(() => this.stateListeners.delete(listener));
  }

  stop(): void {
    const cancelled = new ConnectivityError("ERR_CONNECTIVITY_CANCELLED");
    for (const cancel of [...this.cancels]) cancel(cancelled);
    this.cancels.clear();
    this.inflight = null;
    this.stateListeners.clear();
    this.typesListeners.clear();
    this.closeHub();
  }

  private async snapshot(): Promise<PlatformSnapshot> {
    try {
      return await this.backend.snapshot();
    } catch (error) {
      throw asConnectivityError(error);
    }
  }

  private guarded<T>(work: () => Promise<T>): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      let settled = false;
      const cancel = (error: ConnectivityError) => {
        if (settled) return;
        settled = true;
        reject(error);
      };
      this.cancels.add(cancel);
      work().then(
        (value) => {
          this.cancels.delete(cancel);
          if (settled) return;
          settled = true;
          resolve(value);
        },
        (error: unknown) => {
          this.cancels.delete(cancel);
          if (settled) return;
          settled = true;
          reject(asConnectivityError(error));
        },
      );
    });
  }

  private async cycle(): Promise<NetworkState> {
    const snapshot = await this.snapshot();
    if (snapshot.types.length === 0) return this.absorb(snapshot, null);
    const outcome = await this.runProbe();
    return this.absorb(snapshot, outcome);
  }

  private runProbe(): Promise<ProbeOutcome> {
    const { reachabilityUrl, reachabilityTimeoutMs } = this.config;
    return new Promise<ProbeOutcome>((resolve) => {
      let done = false;
      const finish = (outcome: ProbeOutcome) => {
        if (done) return;
        done = true;
        this.timers.clearTimeout(timer);
        resolve(outcome);
      };
      const timer = this.timers.setTimeout(() => finish("unreachable"), reachabilityTimeoutMs);
      this.probe(reachabilityUrl, reachabilityTimeoutMs).then(finish, () => finish("unreachable"));
    });
  }

  private absorb(snapshot: PlatformSnapshot, outcome: ProbeOutcome | null): NetworkState {
    const samePath = this.types !== null && sameValue(this.types, snapshot.types);
    let reach: [Reachability, boolean];
    if (outcome === "reachable") reach = ["reachable", false];
    else if (outcome === "captivePortal") reach = ["unreachable", true];
    else if (outcome === "unreachable") reach = ["unreachable", false];
    else reach = samePath ? this.reach : ["unknown", false];
    const state = stateOf(snapshot, reach[0], reach[1]);
    const changed = this.current === null || !sameValue(this.current, state);
    this.reach = reach;
    this.types = [...snapshot.types];
    this.current = state;
    if (this.hubOpen && this.opening === null) {
      if (changed) for (const listener of [...this.stateListeners]) listener(state);
      const types = listed(snapshot.types);
      if (this.lastTypes === null || !sameValue(this.lastTypes, types)) {
        this.lastTypes = types;
        for (const listener of [...this.typesListeners]) listener(types);
      }
    }
    return state;
  }

  private openHub(deliver: () => void): void {
    if (this.opening !== null) {
      this.opening.push(deliver);
      return;
    }
    if (this.hubOpen) {
      queueMicrotask(deliver);
      return;
    }
    this.hubOpen = true;
    const waiting = [deliver];
    this.opening = waiting;
    const generation = this.generation;
    const opened = (known: boolean) => {
      if (generation !== this.generation) return;
      this.opening = null;
      if (known) {
        this.lastTypes = listed(this.types ?? []);
        for (const run of waiting) run();
      }
      this.startWatch(generation);
    };
    this.state().then(
      () => opened(true),
      () => opened(false),
    );
  }

  private startWatch(generation: number): void {
    this.backend.watch(() => this.onEvent(generation)).then(
      () => {
        if (generation !== this.generation) {
          this.backend.stopWatching();
          return;
        }
        this.watching = true;
        const current = this.current;
        if (this.config.probeOnEvents && current?.isConnected && current.isInternetReachable === "unknown") {
          this.onEvent(generation);
        }
      },
      () => {},
    );
  }

  private onEvent(generation: number): void {
    if (generation !== this.generation) return;
    if (this.debounce !== null) this.timers.clearTimeout(this.debounce);
    this.debounce = this.timers.setTimeout(() => {
      this.debounce = null;
      void this.onChange(generation);
    }, this.config.debounceMs);
  }

  private async onChange(generation: number): Promise<void> {
    try {
      const snapshot = await this.snapshot();
      if (generation !== this.generation) return;
      const outcome = this.config.probeOnEvents && snapshot.types.length > 0 ? await this.runProbe() : null;
      if (generation !== this.generation) return;
      this.absorb(snapshot, outcome);
    } catch {
    }
  }

  private leave(remove: () => void): void {
    remove();
    if (this.hubOpen && this.stateListeners.size === 0 && this.typesListeners.size === 0) this.closeHub();
  }

  private closeHub(): void {
    this.generation += 1;
    this.hubOpen = false;
    this.opening = null;
    this.lastTypes = null;
    if (this.debounce !== null) {
      this.timers.clearTimeout(this.debounce);
      this.debounce = null;
    }
    if (this.watching) {
      this.watching = false;
      this.backend.stopWatching();
    }
  }
}
