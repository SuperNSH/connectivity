---
title: Network Status Screen
summary: A screen that shows the connection type and checks reachability on demand.
---

## Complete screen

`useNetInfo` keeps the first line current. The button runs a fresh probe.

```tsx
import { mount, signal, Text, View } from "nsh";
import { Connectivity, ConnectivityError, useNetInfo } from "nsh-connectivity";
import { rustBackend } from "nsh-connectivity/rust";

const connectivity = new Connectivity({ backend: rustBackend() });
const result = signal("Not checked");

async function check(): Promise<void> {
  try {
    const state = await connectivity.refresh();
    result.set(state.isInternetReachable);
  } catch (error) {
    result.set(error instanceof ConnectivityError ? error.code : String(error));
  }
}

function App() {
  const state = useNetInfo({}, connectivity);
  return (
    <View class="flex-1 gap-3 p-4">
      <Text class="text-foreground">{state().connectionType}</Text>
      <Text class="text-foreground">{result()}</Text>
      <Text role="button" onPress={check}>Check internet</Text>
    </View>
  );
}

mount(App);
```

The repository has a fuller [TSX demo](https://github.com/SuperNSH/connectivity/blob/master/examples/demo/App.tsx) and a [Rust app](https://github.com/SuperNSH/connectivity/blob/master/examples/rust-app/src/lib.rs).
