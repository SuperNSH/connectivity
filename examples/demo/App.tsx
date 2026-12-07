import { mount, signal, Text, View } from "nsh";
import { Connectivity, ConnectivityError, type NetworkState } from "nsh-connectivity";
import { rustBackend } from "nsh-connectivity/rust";

const connectivity = new Connectivity({ backend: rustBackend() });
const state = signal("checking");

function describe(value: NetworkState): string {
  const parts: string[] = [value.connectionType, value.isInternetReachable];
  const details = value.details;
  if (details !== null) {
    if (details.ssid !== null) parts.push(`ssid ${details.ssid}`);
    if (details.ipAddress !== null) parts.push(`ip ${details.ipAddress}`);
    if (details.isConnectionExpensive) parts.push("metered");
    if (details.captivePortal) parts.push("captive portal");
  }
  return parts.join(" | ");
}

function read() {
  state.set("checking");
  connectivity.refresh().then(
    (value) => state.set(describe(value)),
    (error: unknown) => state.set(error instanceof ConnectivityError ? error.code : "unknown error"),
  );
}

function App() {
  return (
    <View class="flex-1 gap-4 p-4">
      <Text testID="title" class="text-foreground">nsh-connectivity demo</Text>
      <Text testID="state" class="text-foreground">{state()}</Text>
      <Text testID="refresh" role="button" onPress={read} class="rounded-(--radius) bg-muted px-3 py-2">
        Refresh
      </Text>
      <Text class="text-foreground">
        Refresh asks the platform for its current path, then probes a 204 endpoint.
      </Text>
    </View>
  );
}

read();
mount(App);
