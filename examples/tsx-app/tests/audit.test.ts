import { expect, test } from "nsh/test";
import {
  Connectivity,
  type FetchLike,
  httpProbe,
  manualClock,
  memoryBackend,
  type NetworkState,
  scriptedProbe,
} from "nsh-connectivity";

const DEFAULT_URL = "https://connectivitycheck.gstatic.com/generate_204";

function setup() {
  const backend = memoryBackend();
  const clock = manualClock();
  const probe = scriptedProbe("reachable");
  const connectivity = new Connectivity({ backend, probe: probe.probe, timers: clock });
  return { backend, clock, probe, connectivity };
}

test("a listener learns reachability without a platform event", async () => {
  const { connectivity, clock, probe } = setup();
  const seen: NetworkState[] = [];
  connectivity.addEventListener((state) => seen.push(state));
  await clock.advance(2000);
  expect(seen[seen.length - 1]?.isInternetReachable).toBe("reachable");
  expect(probe.probes()).toBe(1);
});

test("a new subscription reads the network again", async () => {
  const { connectivity, clock, backend } = setup();
  const leave = connectivity.addEventListener(() => {});
  await clock.advance(2000);
  leave();
  backend.setSnapshot({ types: ["ethernet"], interface: null, isExpensive: false });
  const seen: NetworkState[] = [];
  connectivity.addEventListener((state) => seen.push(state));
  await clock.settle();
  expect(seen[0]?.connectionType).toBe("ethernet");
});

test("state reads again while nothing watches", async () => {
  const { connectivity, backend } = setup();
  await connectivity.state();
  backend.setSnapshot({ types: ["cellular"], interface: null, isExpensive: true });
  expect((await connectivity.state()).connectionType).toBe("cellular");
});

test("an abandoned first refresh leaves the second running", async () => {
  const backend = memoryBackend();
  const clock = manualClock();
  const connectivity = new Connectivity({
    backend,
    timers: clock,
    probe: () => new Promise((resolve) => clock.setTimeout(() => resolve("reachable"), 1000)),
  });
  void connectivity.refresh();
  const second = connectivity.refresh();
  await clock.advance(1000);
  expect((await second).isInternetReachable).toBe("reachable");
});

test("the probe does not follow redirects", async () => {
  const seen: unknown[] = [];
  const answer = ((_url: string, init: unknown) => {
    seen.push(init);
    return Promise.resolve({ status: 302 });
  }) as unknown as FetchLike;
  expect(await httpProbe(answer)("http://a.test/", 1000)).toBe("captivePortal");
  expect((seen[0] as { redirect?: string }).redirect).toBe("manual");
});

test("a redirect the browser hides is a captive portal", async () => {
  const answer = (() => Promise.resolve({ status: 0, type: "opaqueredirect" })) as unknown as FetchLike;
  expect(await httpProbe(answer)("http://a.test/", 1000)).toBe("captivePortal");
});

test("a browser without CORS on the default endpoint still reads online", async () => {
  const answer = ((_url: string, init: { mode?: string }) =>
    init.mode === "no-cors"
      ? Promise.resolve({ status: 0, type: "opaque" })
      : Promise.reject(new TypeError("blocked by CORS"))) as unknown as FetchLike;
  expect(await httpProbe(answer)(DEFAULT_URL, 1000)).toBe("reachable");
  expect(await httpProbe(answer)("https://a.test/", 1000)).toBe("unreachable");
});
