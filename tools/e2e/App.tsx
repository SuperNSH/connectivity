import { mount, signal, Text, View } from "nsh";
import { Connectivity, type NetworkState } from "nsh-connectivity";
import { rustBackend } from "nsh-connectivity/rust";

const first = new Connectivity({ backend: rustBackend() });
const second = new Connectivity({ backend: rustBackend() });
const connected = signal("connected ?");
const reach = signal("reach ?");
const address = signal("address ?");
const other = signal("second ?");

first.addEventListener((state: NetworkState) => {
  console.log(`E2E first ${JSON.stringify(state)}`);
  connected.set(`connected ${state.isConnected}`);
  reach.set(`reach ${state.isInternetReachable}`);
  address.set(state.details?.ipAddress ? "address yes" : "address no");
});
second.addEventListener((state: NetworkState) => {
  console.log(`E2E second ${JSON.stringify(state)}`);
  other.set(`second ${state.isInternetReachable}`);
});

function App() {
  return (
    <View class="flex-1 gap-3 p-4">
      <Text class="text-foreground">{connected()}</Text>
      <Text class="text-foreground">{reach()}</Text>
      <Text class="text-foreground">{address()}</Text>
      <Text class="text-foreground">{other()}</Text>
    </View>
  );
}

mount(App);
