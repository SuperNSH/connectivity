import { open, test } from "nsh/test";

test("the native backend reports this machine and probes it unasked", async () => {
  const app = await open("../App.tsx");
  await app.waitFor("text:connected true", { timeout: 20000 });
  await app.waitFor("text:address yes", { timeout: 20000 });
  await app.waitFor("text:reach reachable", { timeout: 20000 });
  await app.waitFor("text:second reachable", { timeout: 20000 });
});
