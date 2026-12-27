import { Text, View } from "nsh";
import { Connectivity, useNetInfo } from "nsh-connectivity";
import { rustBackend } from "nsh-connectivity/rust";

const connectivity = new Connectivity({ backend: rustBackend() });

export function NetworkBadge() {
  const state = useNetInfo({}, connectivity);
  return (
    <View class="p-4">
      <Text class="text-foreground">{`${state().connectionType} ${state().isInternetReachable}`}</Text>
    </View>
  );
}
