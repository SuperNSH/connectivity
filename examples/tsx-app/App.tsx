import { mount, signal, Text, View } from "nsh";
import { Connectivity, ConnectivityError, memoryBackend, scriptedProbe, WIFI_SNAPSHOT } from "nsh-connectivity";

const backend = memoryBackend();
backend.setSnapshot(WIFI_SNAPSHOT);
const connectivity = new Connectivity({ backend, probe: scriptedProbe("reachable").probe });
const message = signal("checking");

function codeOf(error: unknown): string {
  return error instanceof ConnectivityError ? error.code : "unknown error";
}

connectivity.refresh().then(
  (state) => message.set(`${state.connectionType} ${state.isInternetReachable}`),
  (error: unknown) => message.set(`error ${codeOf(error)}`),
);

function App() {
  const stop = () => {
    connectivity.stop();
    message.set("stopped");
  };
  return (
    <View class="flex-1 gap-3 p-4">
      <Text testID="title" class="text-foreground">nsh-connectivity</Text>
      <Text testID="status" class="text-foreground">{message()}</Text>
      <Text testID="stop" role="button" onPress={stop} class="rounded-(--radius) bg-muted px-3 py-2">
        Stop
      </Text>
    </View>
  );
}

mount(App);
