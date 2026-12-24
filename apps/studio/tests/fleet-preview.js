// Standalone browser fixture. No desktop bridge or AWS commands.
import { mount, tick } from "svelte";
import { mockIPC } from "@tauri-apps/api/mocks";
import { GeneratorSession } from "../src/lib/generators.svelte.ts";
import LoadGenerators from "../src/lib/LoadGenerators.svelte";
import "../src/app.css";

// ?subscription=private|active|required|pending|denied|error opens the launch wizard.
// For required, a second check simulates the buyer accepting in another window.
const subscription = new URLSearchParams(location.search).get("subscription");
// ?subscription=active&replace simulates retirement between review and launch.
const replace = new URLSearchParams(location.search).has("replace");
let currentAmi = "ami-00000001";
let checks = 0;
const session = new GeneratorSession(() => ({}));
function connect(instance) {
  const { ip, region } = session.cloud.machines[instance];
  session.peers[ip] = {
    id: ip,
    connection: instance,
    location: "AWS · " + region,
    ip,
    cpu: 1,
    memory: 2 ** 31,
  };
  return { ip, forwarded: true };
}
mockIPC((command, args) => {
  switch (command) {
    case "cloud_profiles":
      return ["simulation"];
    case "cloud_setup":
      return { sso: false };
    case "cloud_test_connection":
      return {
        account: "123456789012", arn: "Simulation", ami: currentAmi,
        listing: subscription === "private" ? null : "https://example.invalid/",
        subscription: { status: subscription === "required" && checks++ ? "active" : subscription, message: "Simulated failure" },
      };
    case "open_help_link":
      return;
    case "cloud_groups":
      return { scope: args.credentials.region + "/preview", groups: [{id:"sg-12345678",name:"Simulation",problem:null}] };
    case "cloud_launch":
      if (!replace) throw new Error("Launch disabled in preview");
      currentAmi = "ami-00000002";
      if (args.ami !== currentAmi) return { updatedAmi: currentAmi };
      return { instances: Array.from({ length: args.count }, (_, i) => "i-sim-" + i) };
    case "cloud_connect":
      if (replace) session.cloud.machines[args.instance].ip = "192.0.2." + (1 + Number(args.instance.split("-").pop()));
      return connect(args.instance);
    case "cloud_terminate":
      delete session.peers[session.cloud.machines[args.instance].ip];
      return;
    case "generator_command":
      return;
    default:
      throw new Error("Unavailable in simulation");
  }
});
const ready = new URLSearchParams(location.search).has("ready");
session.loaded = true;
session.cloud.profile = "simulation";
for (let n = 1; !subscription && n <= 100; n++) {
  const instance = "i-" + n.toString(16).padStart(17, "0");
  const ip = "192.0.2." + n;
  const waiting = !ready && n > 94 && n <= 98;
  session.cloud.machines[instance] = {
    instance,
    region: "us-east-1",
    ip,
    size: "c8g.medium",
    launchedAt: Date.now(),
    waiting,
    stopping: false,
    status: waiting ? "Authenticating…" : "Offline",
    error: ready
      ? ""
      : n === 99
        ? "Connection timed out on TCP 7357."
        : n === 100
          ? "Generator disconnected during startup."
          : "",
  };
  if (ready || n <= 94) connect(instance);
}
if (!subscription) session.cloud.batch = { count: 100, ids: Object.keys(session.cloud.machines) };
mount(LoadGenerators, {
  target: document.querySelector("#preview"),
  props: {
    session,
    showResults() {},
    async refresh() {},
  },
});
tick().then(() =>
  document.querySelector('[title="Launch an AWS load generator"]').click(),
);
