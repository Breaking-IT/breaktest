"""Loopback integration tests. Run after building bt. Set BT_TEST_BIN to override."""

import base64
import contextlib
import errno
import http.server
import json
import os
from pathlib import Path
import queue
import select
import shutil
import socket
import socketserver
import subprocess
import tempfile
import threading
import time
import unittest

BT = Path(os.environ.get("BT_TEST_BIN", "target/debug/bt")).resolve()


def address():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return f"127.0.0.1:{sock.getsockname()[1]}"


class FixtureServer(http.server.ThreadingHTTPServer):
    # The standard backlog of five is smaller than the simultaneous mixed run.
    request_queue_size = 64


class Fixture(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.calls.append(self.path)
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"ok")

    def log_message(self, *args):
        pass


class Tunnel(socketserver.StreamRequestHandler):
    """Only tunnel connections to our own test generator."""

    def handle(self):
        line = self.rfile.readline()
        headers = http.client.parse_headers(self.rfile)
        if headers.get("Proxy-Authorization") != "Basic dTpw":
            self.wfile.write(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
            return
        if line != f"CONNECT {self.server.target} HTTP/1.1\r\n".encode():
            return
        with (
            contextlib.suppress(OSError),
            socket.create_connection(
                ("127.0.0.1", int(self.server.target.split(":")[1]))
            ) as peer,
        ):
            self.server.tunnels += 1
            self.wfile.write(b"HTTP/1.1 200 OK\r\n\r\n")
            while not self.server.drop.is_set():
                for source in select.select([self.connection, peer], [], [], 0.05)[0]:
                    throttle = getattr(self.server, "rate", 0) if source is self.connection else 0
                    data = source.recv(2048 if throttle else 65536)
                    muted = getattr(self.server, "mute", None)
                    if data and source is self.connection and muted and muted.is_set():
                        self.server.swallowed += len(data)
                        continue
                    if throttle:
                        self.server.transferred += len(data)
                        time.sleep(len(data) / throttle)
                    if not data:
                        return
                    (peer if source is self.connection else self.connection).sendall(
                        data
                    )


class Harness(unittest.TestCase):
    def server(self, cls, handler):
        server = cls(("127.0.0.1", 0), handler)
        server.daemon_threads = True
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return server

    def process(self, *args, stderr=None, **env):
        proc = subprocess.Popen(
            [BT, *args],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=stderr,
            text=True,
            env={**os.environ, **env},
        )

        def cleanup():
            proc.stdin.close()
            try:
                proc.wait(timeout=0.3)
            except subprocess.TimeoutExpired:
                proc.terminate()
                proc.wait(timeout=5)
            proc.stdout.close()

        self.addCleanup(cleanup)
        return proc

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.http = self.server(FixtureServer, Fixture)
        self.http.calls = []
        (self.root / "breaktest.config.ts").write_text(
            """
import {defineProject} from "breaktest";
import step from "./step";
export default defineProject({
 name: "Distributed", profiles: {local:{default:true,http:{baseUrl:"http://127.0.0.1:%s"}}},
 tests:{
  smoke:{duration:"10s",thresholds:[{scope:"request",metric:"failedCount",limit:0},
    {scope:"request",metric:"p95Ms",gte:0},{scope:"test",metric:"droppedArrivals",lte:0}],
    flows:[{flow:step,loops:3,stages:[{users:4}]}]},
  sequence:{duration:"10s",order:"sequence",setup:[step],teardown:[step],
    flows:[{flow:step,loops:1,stages:[{users:4}]},{flow:step,name:"next",loops:1,stages:[{users:2}]}]},
  shared:{duration:"10s",flows:[{flow:step,maxIterations:11,stages:[{users:4}]}]},
  control:{duration:"60s",flows:[{flow:step,stages:[{users:4}]}]},
  replay:{duration:"12s",flows:[{flow:step,loops:35,stages:[{users:4}]}]},
  five:{duration:"5s",flows:[{flow:step,loops:1,stages:[{users:5}]}]},
 }
});
"""
            % self.http.server_port
        )
        (self.root / "step.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Step"},async(vu)=>{await vu.get("/");await vu.sleep("100ms")});
""")


class DistributedCli(Harness):
    def cli(self, *args, test="smoke", **env):
        return subprocess.run(
            [BT, "run", self.root, "--test", test, "--format", "json", *args],
            text=True,
            capture_output=True,
            timeout=25,
            env={**os.environ, **env},
        )

    def finished(self, result, status="finished"):
        self.assertEqual(
            result.returncode,
            int(status != "finished"),
            result.stderr + result.stdout[-1600:],
        )
        events = [json.loads(line) for line in result.stdout.splitlines()]
        summary = next(e["summary"] for e in events if e["type"] == "finished")
        self.assertEqual(summary["status"], status)
        return summary

    def test_bare_config_records_git_commit(self):
        def git(*args):
            return subprocess.check_output(
                ["git", "-c", "user.name=Test", "-c", "user.email=test@example.test",
                 "-c", "commit.gpgSign=false", *args], cwd=self.root, text=True
            ).strip()

        git("init", "-q")
        git("add", "breaktest.config.ts", "step.ts")
        git("commit", "-qm", "Fixture")
        report = self.root / "bare.json"
        subprocess.run(
            [BT, "run", "breaktest.config.ts", "--test", "five", "--report", report],
            cwd=self.root, check=True, capture_output=True, timeout=20,
        )
        self.assertEqual(json.loads(report.read_text())["run"]["metadata"]["gitCommit"], git("rev-parse", "HEAD"))

    def test_local_and_distributed_snapshots(self):
        config = self.root / "breaktest.config.ts"
        config.write_text("""
import {defineProject, flow} from "breaktest";
export const step = flow({name:"Step"}, async vu => {vu.sample("ok", 1)});
export const secure = flow({name:"Secure"}, async vu => {vu.sample("ok", 1)});
export default defineProject({
 name:"Snapshots", profiles:{base:{default:true},strict:{http:{verifyCertificates:true}}},
 tests:{
  scoped:{duration:"5s",flows:[{flow:step,profile:"strict",loops:2,duration:"2s",pacing:"20ms",
    stages:[{users:2,ramp:"100ms",hold:"150ms"},{users:4}]}]},
  mixed:{duration:"5s",setup:[step],flows:[{flow:secure,profile:"strict",loops:1}]},
  plain:{duration:"5s",flows:[{flow:step,loops:1}]},
  override:{duration:"5s",flows:[{flow:secure,profile:"strict",loops:1}]}
 }
});
""")
        def report(test, *args):
            path = self.root / "snapshot.json"
            result = self.cli(*args, "--report", path, test=test)
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout[-800:])
            return json.loads(path.read_text())

        local = report("scoped")
        self.assertEqual(local["run"]["metadata"]["verifyTls"], "enabled")
        self.assertEqual(local["scenario"]["loadFormat"], 1)
        workload = local["scenario"]["workloads"][0]
        self.assertEqual(workload.get("profile"), "strict")
        self.assertNotIn("\nprofile ", workload["flow"])
        self.assertEqual(workload["pacing"], "20ms")
        for text in ("ramp 100ms", "hold 150ms", "2 iterations each", "2s each"):
            self.assertIn(text, workload["load"])
        addr = address()
        self.process("load-generator", "--id", "A", "--listen", addr, BT_LOAD_GENERATOR_TOKEN="test")
        remote = self.cli("--lg", "local," + addr, "--report", self.root / "remote.json",
                          test="scoped", BT_LOAD_GENERATOR_TOKEN="test")
        self.finished(remote)
        distributed = json.loads((self.root / "remote.json").read_text())
        self.assertEqual(distributed["scenario"], local["scenario"])
        self.assertEqual(distributed["run"]["metadata"]["verifyTls"], "enabled")
        for args in [(), ("--lg", "local")]:
            for test, policy in [("mixed","mixed"), ("plain","disabled"), ("override","enabled")]:
                snapshot = report(test, *args)
                self.assertEqual(snapshot["run"]["metadata"]["verifyTls"], policy)
                self.assertEqual(snapshot["scenario"]["workloads"][0]["profile"], "base" if test == "plain" else "strict")
            self.assertEqual(report("plain", *args, "--verify-tls")["run"]["metadata"]["verifyTls"], "enabled")
            scoped = report("scoped", *args, "--profile", "base")
            self.assertEqual(scoped["run"]["metadata"]["verifyTls"], "disabled")
            plain = report("plain", *args, "--profile", "base")
            self.assertEqual(plain["scenario"]["workloads"][0]["profile"], "base")
            self.assertEqual(scoped["scenario"]["workloads"][0]["profile"], "base")
            self.assertEqual(scoped["scenario"]["workloads"][0]["flow"], plain["scenario"]["workloads"][0]["flow"])

    def test_short_duration_override_excludes_all_threshold_samples(self):
        cfg = self.root / "breaktest.config.ts"
        cfg.write_text(cfg.read_text().replace(
            'smoke:{duration:"10s"', 'smoke:{duration:"20s",thresholdWarmup:"3s"'
        ).replace("flow:step,loops:3,stages:", "flow:step,stages:"))
        warning = "the thresholds leave out the first 3s of the load, and this run lasts 1s: no sample is left for them"
        for args in [(), ("--lg", "local")]:
            with self.subTest(args=args):
                report = self.root / ("distributed.json" if args else "local.json")
                result = self.cli(*args, "--duration", "1s", "--report", report)
                self.assertEqual(result.returncode, 1, result.stderr + result.stdout[-800:])
                self.assertEqual(result.stderr.count(warning), 1, result.stderr)
                data = json.loads(report.read_text())
                self.assertGreater(data["totals"]["requests"]["count"], 0)
                self.assertLess(data["run"]["seconds"], 5)
                rule = next(t for t in data["thresholds"] if t["scope"] == "request")
                self.assertEqual(rule["reason"], "no matching samples")
        cfg.write_text(cfg.read_text().replace('smoke:{duration:"20s"', 'smoke:{duration:"1s"'))
        invalid = self.cli("--lg", "local")
        self.assertNotEqual(invalid.returncode, 0)
        self.assertIn("must be shorter", invalid.stderr + invalid.stdout)

    def test_cli_mixed_endpoints_and_artifacts(self):
        a, b = address(), address()
        for name, addr in (("A", a), ("B", b)):
            self.process(
                "load-generator",
                "--id",
                name,
                "--listen",
                addr,
                BT_LOAD_GENERATOR_TOKEN="shared-value",
            )
        out = self.root / "custom"
        result = self.cli(
            "--lg",
            f"local,{a}",
            "--lg",
            "ws://" + b,
            "--lg-timeout",
            "8s",
            "--users",
            "6",
            "--profile",
            "local",
            "--run-name",
            "CLI smoke",
            "--description",
            "mixed run",
            "--results-dir",
            out,
            "--report",
            self.root / "report.json",
            "--export-result",
            self.root / "data.btresult",
            "--github-summary",
            GITHUB_STEP_SUMMARY=str(self.root / "ci.md"),
            BT_LOAD_GENERATOR_TOKEN="shared-value",
        )
        summary = self.finished(result)
        self.assertTrue((out / summary["id"]).is_dir())
        for name in ("report.json", "data.btresult", "ci.md"):
            self.assertGreater((self.root / name).stat().st_size, 0)
        self.assertEqual(len(self.http.calls), 18)
        self.assertFalse(summary["degraded"])
        self.assertEqual(summary["name"], "CLI smoke")
        self.assertEqual(summary["description"], "mixed run")
        self.assertNotIn("shared-value", result.stdout + result.stderr)
        self.assertEqual(
            {g["id"]: g["requests"] for g in summary["generators"]},
            {"local": 6, "A": 6, "B": 6},
        )

    def test_cli_runtime_parameters(self):
        config = self.root / "breaktest.config.ts"
        config.write_text(
            config.read_text().replace(
                "default:true,http:",
                'default:true,variables:{region:"${param(region,eu)}",item:"${param(item,default)}"},http:',
            )
        )
        step = self.root / "step.ts"
        step.write_text(
            step.read_text().replace(
                'vu.get("/")', 'vu.get("/"+vu.vars.region+"/"+vu.vars.item)'
            )
        )
        params = self.root / "inputs.json"
        params.write_text(
            json.dumps({"region": "eu", "item": "items", "padding": "x" * 70000})
        )
        a = address()
        self.process(
            "load-generator", "--id", "A", "--listen", a, BT_LOAD_GENERATOR_TOKEN="test"
        )
        result = self.cli(
            "--lg",
            "local," + a,
            "--param-file",
            params,
            "--param",
            "region=us",
            "--lg-timeout",
            "8s",
            BT_LOAD_GENERATOR_TOKEN="test",
        )
        summary = self.finished(result)
        self.assertEqual(
            {g["id"]: g["requests"] for g in summary["generators"]},
            {"local": 6, "A": 6},
        )
        self.assertEqual(self.http.calls, ["/us/items"] * 12)

    def test_cli_listener_busy(self):
        with socket.socket() as sock:
            try:
                sock.bind(("127.0.0.1", 7357))
                sock.listen()
            except OSError as exc:
                if exc.errno != errno.EADDRINUSE:
                    raise
            for flag in ["--lg-listen", "--lg-listen=127.0.0.1:7357"]:
                result = self.cli(
                    flag, "--lg-timeout", "3s", BT_CONTROLLER_TOKEN="test"
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("7357 is busy", result.stderr)
                self.assertNotIn("Timed out", result.stderr)

    def test_cli_rejects_self_connection(self):
        addr = address()
        result = self.cli(
            "--lg-listen=" + addr,
            "--lg",
            addr,
            "--lg-timeout",
            "4s",
            BT_CONTROLLER_TOKEN="test",
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("belongs to the controller", result.stderr)
        self.assertNotIn("Timed out", result.stderr)

    def test_cli_cancel_while_waiting(self):
        proc = self.process(
            "run",
            self.root,
            "--test",
            "smoke",
            "--lg-listen=" + address(),
            "--lg-timeout",
            "4s",
            "--control",
            "--events",
            BT_CONTROLLER_TOKEN="test",
            stderr=subprocess.PIPE,
        )
        out, err = proc.communicate("pause\nresume\nstop\n", timeout=8)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("Cancelled while waiting", err)
        self.assertFalse(
            any(
                json.loads(line)["type"] in ("startup", "running", "finished")
                for line in out.splitlines()
            )
        )
        self.assertFalse(self.http.calls)

    def test_cli_duplicate_hello_while_waiting(self):
        addr = address()
        proc = self.process(
            "run",
            self.root,
            "--test",
            "smoke",
            "--lg-listen=" + addr,
            "--lg-wait",
            "2",
            "--lg-timeout",
            "12s",
            "--events",
            BT_CONTROLLER_TOKEN="test",
        )
        events = queue.Queue()

        def receive():
            for line in proc.stdout:
                events.put(json.loads(line))

        threading.Thread(target=receive, daemon=True).start()

        def wait(kind):
            deadline = time.monotonic() + 15
            while True:
                e = events.get(timeout=max(0, deadline - time.monotonic()))
                if e["type"] == kind:
                    return e

        wait("configured")

        def dial(name):
            return self.process(
                "load-generator",
                "--id",
                name,
                "--connect",
                addr,
                BT_LOAD_GENERATOR_TOKEN="test",
            )

        dial("A")
        while "A" not in wait("generators")["items"]:
            pass
        duplicate = dial("A")
        self.assertIn("Duplicate generator ID", wait("error")["message"])
        duplicate.terminate()
        self.assertFalse(self.http.calls)
        dial("B")
        summary = wait("finished")["summary"]
        self.assertEqual(proc.wait(timeout=5), 0)
        self.assertEqual(
            {g["id"]: g["requests"] for g in summary["generators"]}, {"A": 6, "B": 6}
        )

    def test_cli_config_and_credentials(self):
        addr = address()
        self.process(
            "load-generator",
            "--id",
            "A",
            "--listen",
            addr,
            BT_LOAD_GENERATOR_TOKEN="custom-value",
        )
        config = self.root / "fleet.json"
        config.write_text(
            json.dumps(
                {
                    "generators": [
                        {"url": "local", "weight": 0.25},
                        {
                            "url": addr,
                            "id": "A",
                            "location": "Dublin",
                            "tokenEnv": "WORKER_KEY",
                            "weight": 0.75,
                        },
                    ],
                    "assign": {"flows:0": ["A", "local"]},
                }
            )
        )
        result = self.cli(
            "--lg-file",
            config,
            "--lg-timeout",
            "8s",
            WORKER_KEY="custom-value",
            BT_LOAD_GENERATOR_TOKEN="other-value",
        )
        summary = self.finished(result)
        self.assertNotIn("custom-value", result.stdout + result.stderr)
        self.assertEqual(
            {g["id"]: g["requests"] for g in summary["generators"]},
            {"local": 3, "A": 9},
        )
        self.assertEqual(summary["generators"][0]["location"], "Dublin")

    def test_cli_incoming_and_saved_studio_settings(self):
        incoming, remote = address(), address()
        home = self.root / "home"
        (home / ".bt").mkdir(parents=True)
        (home / ".bt/load-generators.json").write_text(
            json.dumps(
                {
                    "incoming": {"token": "incoming-key"},
                    "shared": "outgoing-key",
                    "outgoing": [
                        {"url": "ws://" + remote, "shared": True, "label": "endpoint"}
                    ],
                }
            )
        )
        self.process(
            "load-generator",
            "--id",
            "out",
            "--listen",
            remote,
            BT_LOAD_GENERATOR_TOKEN="outgoing-key",
        )
        for name in ("A", "B", "extra"):
            self.process(
                "load-generator",
                "--id",
                name,
                "--connect",
                incoming,
                BT_LOAD_GENERATOR_TOKEN="incoming-key",
            )
        config = {
            "generators": [
                {"id": "out", "url": "ws://" + remote},
                {"id": "A", "url": "incoming"},
                {"id": "B", "url": "incoming"},
            ]
        }
        result = self.cli(
            "--lg-studio",
            "--lg-config",
            json.dumps(config),
            f"--lg-listen={incoming}",
            "--lg-wait",
            "2",
            "--lg-timeout",
            "10s",
            HOME=str(home),
            USERPROFILE=str(home),
        )
        summary = self.finished(result)
        self.assertEqual({g["id"] for g in summary["generators"]}, {"A", "B", "out"})
        for key in ("incoming-key", "outgoing-key"):
            self.assertNotIn(key, result.stdout + result.stderr)

    def test_cli_wait_timeout_and_invalid_selections(self):
        for args in (
            ["--lg", "local,local"],
            ["--lg", "http://host"],
            ["--lg-config", '{"generators":[{"url":"local","weight":0}]}'],
            [f"--lg-listen={address()}", "--lg-wait", "2", "--lg-timeout", "250ms"],
            ["--lg", f"local,{address()}", "--lg-timeout", "250ms"],
        ):
            result = self.cli(*args, BT_LOAD_GENERATOR_TOKEN="secret-token")
            self.assertNotEqual(result.returncode, 0)
            self.assertNotIn("secret-token", result.stdout + result.stderr)
            if "--lg-timeout" in args:
                self.assertIn("Timed out", result.stderr)
        self.assertFalse(self.http.calls)

    def test_cli_failure_still_writes_report(self):
        step = self.root / "step.ts"
        step.write_text(
            step.read_text().replace(
                'await vu.sleep("100ms")', 'throw new Error("fixture")'
            )
        )
        result = self.cli("--lg", "local", "--report", self.root / "failed.html")
        summary = self.finished(result, "failed")
        self.assertGreater(summary["scriptErrors"], 0)
        self.assertTrue((self.root / "failed.html").exists())

    def test_cli_external_only(self):
        a, b = address(), address()
        for name, addr in (("A", a), ("B", b)):
            self.process(
                "load-generator",
                "--id",
                name,
                "--listen",
                addr,
                BT_LOAD_GENERATOR_TOKEN="external-value",
            )
        result = self.cli(
            "--lg",
            f"ws://{a},ws://{b}",
            "--lg-timeout",
            "10s",
            BT_LOAD_GENERATOR_TOKEN="external-value",
        )
        summary = self.finished(result)
        self.assertEqual(
            {g["id"]: g["requests"] for g in summary["generators"]}, {"A": 6, "B": 6}
        )
        self.assertEqual(len(self.http.calls), 12)
        self.assertFalse(summary["degraded"])

    def test_cli_reverse_both_retry_before_controller_starts(self):
        addr = address()
        token = "reverse-test-key"
        logs = []
        processes = []
        for name in ("A", "B"):
            log = self.root / (name + ".log")
            logs.append(log)
            with log.open("w") as err:
                processes.append(
                    self.process(
                        "load-generator",
                        "--id",
                        name,
                        "--connect",
                        "ws://" + addr,
                        stderr=err,
                        BT_LOAD_GENERATOR_TOKEN=token,
                    )
                )
            deadline = time.monotonic() + 5
            while "Retrying automatically" not in log.read_text():
                if time.monotonic() > deadline:
                    self.fail(f"{name} never reported an unavailable controller")
                time.sleep(0.05)
            # Stagger their backoffs so one connects while the other is still waiting.
            if name == "A":
                time.sleep(2)
        time.sleep(5.2)
        for proc, log in zip(processes, logs):
            self.assertIsNone(proc.poll())
            self.assertEqual(log.read_text().count("Retrying automatically"), 1)
        self.assertFalse(self.http.calls)
        result = self.cli(
            f"--lg-listen={addr}",
            "--lg-wait",
            "2",
            "--lg-timeout",
            "15s",
            BT_LOAD_GENERATOR_TOKEN=token,
        )
        summary = self.finished(result)
        events = [json.loads(line) for line in result.stdout.splitlines()]
        startup = next(i for i, e in enumerate(events) if e["type"] == "startup")
        connected = [
            set(e["items"]) - {"local"}
            for e in events[:startup]
            if e["type"] == "generators"
        ]
        self.assertTrue(any(len(ids) == 1 for ids in connected))
        self.assertEqual(connected[-1], {"A", "B"})
        self.assertEqual(
            {g["id"]: g["requests"] for g in summary["generators"]}, {"A": 6, "B": 6}
        )
        self.assertEqual(len(self.http.calls), 12)
        self.assertFalse(summary["degraded"])

    def test_cli_stdin_controls(self):
        proc = self.process(
            "run",
            str(self.root),
            "--test",
            "control",
            "--control",
            "--lg",
            "local",
            "--events",
        )
        events = queue.Queue()

        def receive():
            for line in proc.stdout:
                events.put(json.loads(line))

        threading.Thread(target=receive, daemon=True).start()

        def wait_event(kind):
            deadline = time.monotonic() + 12
            while True:
                e = events.get(timeout=max(0, deadline - time.monotonic()))
                self.assertNotEqual(e["type"], "error", e)
                if e["type"] == kind:
                    return e

        wait_event("stage")
        for action in ("pause", "resume", "stop"):
            print(action, file=proc.stdin, flush=True)
            self.assertEqual(wait_event("controlled")["action"], action)
        self.assertEqual(wait_event("finished")["summary"]["status"], "stopped")
        self.assertNotEqual(proc.wait(timeout=10), 0)


class Distribution(Harness):
    def setUp(self):
        super().setUp()
        self.controller = self.process("controller")
        self.events = queue.Queue()

        def receive():
            for line in self.controller.stdout:
                self.events.put(json.loads(line))

        threading.Thread(target=receive, daemon=True).start()
        self.wait("generators")

    def send(self, kind, **kwargs):
        print(
            json.dumps(dict(type=kind, **kwargs)),
            file=self.controller.stdin,
            flush=True,
        )

    def wait(self, kind, test=lambda _: True, timeout=15):
        until = time.monotonic() + timeout
        last = None
        while True:
            try:
                last = self.events.get(timeout=max(0, until - time.monotonic()))
            except queue.Empty:
                self.fail(f"timeout waiting for {kind}, last message {last}")
            if last["type"] == kind and test(last):
                return last
            if last["type"] == "error":
                self.fail(last["message"])

    def listen(self, name, extra=(), **options):
        addr = address()
        p = self.process(
            "load-generator",
            "--id",
            name,
            "--listen",
            addr,
            *extra,
            BT_LOAD_GENERATOR_TOKEN="swarm",
        )
        scheme = "wss" if "--cert" in extra else "ws"
        self.send(
            "connect", label=name, url=f"{scheme}://{addr}", token="swarm", **options
        )
        self.wait("generators", lambda v: name in v["items"])
        return p

    def start(self, test, ids=("A", "B"), assign=None):
        self.send(
            "start",
            path=str(self.root),
            test=test,
            assign=assign or {},
            targets=[
                dict(
                    id=name,
                    weight=(1.5 if i == 0 else 0.5) if len(ids) == 2 else 1,
                    location="Amsterdam",
                )
                for i, name in enumerate(ids)
            ],
        )
        return self.wait("running")

    def test_script_errors_do_not_remove_workers(self):
        step = self.root / "step.ts"
        step.write_text(step.read_text().replace('await vu.sleep("100ms")', 'throw new Error("fixture")'))
        self.listen("A")
        self.start("smoke", ["local", "A"])
        result = self.wait("finished")["summary"]
        self.assertEqual(result["status"], "failed")
        self.assertGreater(result["scriptErrors"], 0)
        self.assertFalse(result["degraded"])
        for worker in result["generators"]:
            self.assertFalse(worker["lost"])
            self.assertGreater(worker["scriptErrors"], 0)

    def test_both_directions_and_barriers(self):
        self.listen("A")
        addr = address()
        self.send("listen", label="reverse", url=addr, token="controller")
        self.wait("configured")
        self.process(
            "load-generator",
            "--id",
            "B",
            "--connect",
            "ws://" + addr,
            "--token",
            "controller",
        )
        peers = self.wait("generators", lambda v: "B" in v["items"])["items"]
        for name in ("A", "B"):
            self.assertEqual(peers[name]["ip"], "127.0.0.1")
        self.start("smoke")
        summary = self.wait("finished")["summary"]
        self.assertEqual(summary["totals"]["requests"]["count"], 12)
        self.assertTrue(all(rule["passed"] for rule in summary["thresholds"]))
        rules = {t["metric"]: t["observed"] for t in summary["thresholds"]}
        self.assertEqual(rules["droppedArrivals"], 0)
        self.assertEqual(summary["runMetadata"]["generators"], 2)
        self.assertAlmostEqual(
            rules["p95Ms"], summary["totals"]["requests"]["p95"]
        )
        self.assertEqual(
            {g["id"]: g["requests"] for g in summary["generators"]}, {"A": 9, "B": 3}
        )
        report = self.root / "report.json"
        html = self.root / "report.html"
        subprocess.run(
            [
                BT,
                "results",
                "report",
                summary["id"],
                self.root,
                "-o",
                report,
                "-o",
                html,
            ],
            check=True,
        )
        recorded = json.loads(report.read_text())["generators"]
        self.assertEqual(
            [(v["id"], v["location"], v["requests"]) for v in recorded],
            [("A", "Amsterdam", 9), ("B", "Amsterdam", 3)],
        )
        self.assertNotIn("swarm", report.read_text())
        self.start(
            "sequence", assign={"flows:1": ["B"], "setup:0": ["A"], "teardown:0": ["B"]}
        )
        for name in ("setup:0", "flows:0", "flows:1", "teardown:0"):
            self.assertEqual(self.wait("stage")["stage"], name)
        self.assertEqual(
            self.wait("finished")["summary"]["totals"]["requests"]["count"], 8
        )
        self.assertEqual(len(self.http.calls), 20)

    def test_shared_iterations(self):
        for name in "AB":
            self.listen(name)
        self.start("shared")
        result = self.wait("finished")["summary"]
        self.assertEqual(result["totals"]["requests"]["count"], 11)
        self.assertEqual(len(self.http.calls), 11)
        self.assertEqual({g["id"]: g["requests"] for g in result["generators"]}, {"A": 8, "B": 3})

    def test_threshold_warmup_leaves_out_dropped_arrivals_on_every_generator(self):
        cfg = self.root / "breaktest.config.ts"
        (self.root / "slow.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Slow"},async(vu)=>{await vu.sleep("70ms");vu.sample("ok",1)});
""")
        # Keeps every generator going past the warm-up when no arrivals are left.
        (self.root / "stay.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Stay"},async(vu)=>{await vu.sleep("2300ms")});
""")
        warm = """  %s:{duration:"%s",thresholdWarmup:"1500ms",thresholds:[{scope:"test",metric:"droppedArrivals",lte:0}],
    flows:[{flow:slow,model:"open",maxUsers:4,stages:[%s]},{flow:stay,loops:1,stages:[{users:4}]}]},
"""
        burst = '{rate:200,hold:"500ms"},{rate:0}'
        cfg.write_text(cfg.read_text().replace("import step", 'import slow from "./slow";\nimport stay from "./stay";\nimport step').replace(
            "  control:",
            warm % ("early", "3s", burst) + warm % ("late", "3s", "{rate:200}") + "  control:",
        ))
        self.listen("A")
        self.listen("B")
        for test, passed in [("early", True), ("late", False)]:
            with self.subTest(test=test):
                self.start(test)
                summary = self.wait("finished")["summary"]
                record = json.loads((self.root / "results" / summary["id"] / "run.json").read_text())
                self.assertEqual([g["id"] for g in record["generators"]], ["A", "B"])
                self.assertTrue(all(g["droppedArrivals"] > 0 for g in record["generators"]), record["generators"])
                judged = record["thresholdDroppedArrivals"]
                self.assertEqual(judged, sum(g["thresholdDroppedArrivals"] for g in record["generators"]))
                self.assertLess(judged, record["droppedArrivals"])
                rule = summary["thresholds"][0]
                self.assertEqual(rule["observed"], judged)
                self.assertEqual((rule["passed"], judged == 0), (passed, passed))

    def test_threshold_warmup_includes_teardown_on_a_separate_generator(self):
        cfg = self.root / "breaktest.config.ts"
        cfg.write_text(
            cfg.read_text().replace('import step', 'import cleanup from "./cleanup";\nimport step').replace(
                "  control:",
                """  warm:{duration:"10s",thresholdWarmup:"500ms",teardown:[cleanup],
    thresholds:[{scope:"request",name:"Cleanup",metric:"failedCount",limit:0}],
    flows:[{flow:step,loops:12,stages:[{users:1}]}]},
  control:""",
            )
        )
        (self.root / "cleanup.ts").write_text(
            (self.root / "step.ts").read_text()
            .replace('name:"Step"', 'name:"Cleanup"')
            .replace('vu.get("/")', 'vu.get("/cleanup",{name:"Cleanup"})')
        )
        self.listen("A")
        self.listen("B")
        self.start("warm", assign={"flows:0": ["A"], "teardown:0": ["B"]})
        summary = self.wait("finished")["summary"]
        self.assertEqual(summary["totals"]["requests"]["count"], 13)
        self.assertTrue(summary["thresholds"][0]["passed"])

    def test_threshold_warmup_freezes_at_global_load_end_for_teardown(self):
        (self.root / "later.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Later"},async(vu)=>{
    await vu.get("/later",{name:"Later",check:{status:201}});
});
""")
        (self.root / "delay.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Delay"},async(vu)=>{await vu.sleep("1500ms")});
""")
        cfg = self.root / "breaktest.config.ts"
        original = cfg.read_text().replace(
            "import step", 'import later from "./later";\nimport delay from "./delay";\nimport step'
        )
        self.listen("A")
        self.listen("B")
        for case in ["teardown only", "early flow", "short load"]:
            with self.subTest(case=case):
                short = case == "short load"
                entries = ["{flow:step,loops:%d}" % (1 if short else 18)]
                assign = {"flows:0": ["A"], "teardown:0": ["B"]}
                if case == "early flow":
                    entries.append('{flow:step,name:"short",loops:1}')
                    assign["flows:1"] = ["B"]
                if short:
                    assign.update({"teardown:0": ["A"], "teardown:1": ["B"]})
                cfg.write_text(original.replace("  control:", """
  warm:{duration:"10s",thresholdWarmup:"1s",teardown:[%s],
    thresholds:[{scope:"request",name:"Later",metric:"failedCount",limit:0}],
    flows:[%s]},
  control:""" % ("delay,later" if short else "later", ",".join(entries))))
                self.start("warm", assign=assign)
                summary = self.wait("finished")["summary"]
                record = json.loads((self.root / "results" / summary["id"] / "run.json").read_text())
                later = [row["count"] for row in record["thresholdBaseline"] if row["name"] == "Later"]
                self.assertEqual(later, [] if short else [1])
                rule = summary["thresholds"][0]
                self.assertFalse(rule["passed"])
                if short:
                    self.assertEqual(rule["reason"], "no matching samples")
                else:
                    self.assertEqual(rule["observed"], 1)

    def test_threshold_warmup_survives_a_release_lost_with_the_connection(self):
        cfg = self.root / "breaktest.config.ts"
        cfg.write_text(
            cfg.read_text().replace("import step", 'import cleanup from "./cleanup";\nimport step').replace(
                "  control:",
                """  warm:{duration:"10s",thresholdWarmup:"500ms",teardown:[cleanup],
    thresholds:[{scope:"request",name:"Cleanup",metric:"failedCount",limit:0}],
    flows:[{flow:step,loops:12,stages:[{users:1}]}]},
  control:""",
            )
        )
        (self.root / "cleanup.ts").write_text(
            (self.root / "step.ts").read_text()
            .replace('name:"Step"', 'name:"Cleanup"')
            .replace('vu.get("/")', 'vu.get("/cleanup",{name:"Cleanup"})')
        )
        proxy = self.server(socketserver.ThreadingTCPServer, Tunnel)
        proxy.drop, proxy.mute = threading.Event(), threading.Event()
        proxy.target, proxy.tunnels, proxy.swallowed = address(), 0, 0
        self.listen("A")
        self.process(
            "load-generator", "--id", "B", "--listen", proxy.target, BT_LOAD_GENERATOR_TOKEN="swarm"
        )
        self.send(
            "connect",
            label="B",
            url="ws://" + proxy.target,
            proxy=f"http://u:p@127.0.0.1:{proxy.server_address[1]}",
            token="swarm",
        )
        self.wait("generators", lambda v: "B" in v["items"])
        self.start("warm", assign={"flows:0": ["A"], "teardown:0": ["B"]})
        self.wait("stage", lambda e: e["stage"] == "flows")
        # B hears nothing from here on, so the release of its teardown is lost.
        proxy.mute.set()
        self.wait("stage", lambda e: e["stage"] == "teardown:0")
        until = time.monotonic() + 5
        while not proxy.swallowed and time.monotonic() < until:
            time.sleep(0.01)
        time.sleep(0.2)
        self.assertNotIn("/cleanup", self.http.calls)
        proxy.drop.set()
        self.wait("reconnecting")
        proxy.mute.clear()
        proxy.drop.clear()
        self.wait("recovered")
        summary = self.wait("finished")["summary"]
        self.assertEqual(self.http.calls.count("/cleanup"), 1)
        rule = summary["thresholds"][0]
        self.assertEqual(rule["observed"], 0, rule)
        self.assertTrue(rule["passed"])

    def test_threshold_warmup_counts_from_the_start_of_the_whole_load(self):
        # B's only flow starts after the warm-up, so all its samples count.
        (self.root / "later.ts").write_text(
            (self.root / "step.ts").read_text().replace('vu.get("/")', 'vu.get("/later",{name:"Later"})')
            .replace('name:"Step"', 'name:"Later"')
        )
        cfg = self.root / "breaktest.config.ts"
        cfg.write_text(
            cfg.read_text()
            .replace('import step', 'import later from "./later";\nimport step')
            .replace(
                "  control:",
                """  warm:{duration:"20s",order:"sequence",setup:[step],thresholdWarmup:"2s",
    thresholds:[{scope:"request",metric:"failedCount",limit:0}],
    flows:[{flow:step,loops:30,stages:[{users:1}]},{flow:later,loops:5,stages:[{users:1}]}]},
  control:""",
            )
        )
        self.listen("A")
        self.listen("B")
        self.start("warm", assign={"setup:0": ["A"], "flows:0": ["A"], "flows:1": ["B"]})
        summary = self.wait("finished")["summary"]
        self.assertEqual(summary["totals"]["requests"]["count"], 36)
        self.assertTrue(summary["thresholds"][0]["passed"])
        self.assertEqual(summary["thresholdWarmupSeconds"], 2)
        record = json.loads((self.root / "results" / summary["id"] / "run.json").read_text())
        counts = {
            row["name"]: row["count"]
            for row in record["thresholdBaseline"]
            if row["scope"] == "request" and "transaction" not in row
        }
        self.assertEqual(counts["Later"], 5)
        self.assertGreater(counts[None], 5)
        self.assertLess(counts[None], 20)

    def test_a_generator_can_connect_during_a_run_and_join_the_next(self):
        self.listen("A")
        self.send("inspect", path=str(self.root), test="control")
        self.assertEqual(self.wait("plan")["durationSeconds"], 60)
        self.start("control", ["A"])
        self.wait("stage")
        # Fails on any error event, so the running test is not disturbed.
        self.listen("B")
        # The connection of a worker still cannot be replaced or removed.
        for kind in ("connect", "remove"):
            self.send(kind, label="A", url="ws://127.0.0.1:1", token="swarm")
            message = self.events_until("error")["message"]
            self.assertIn("already running", message)
        self.send("stop")
        summary = self.wait("finished")["summary"]
        self.assertEqual([g["id"] for g in summary["generators"]], ["A"])
        self.assertFalse(summary["degraded"])
        self.start("smoke")
        summary = self.wait("finished")["summary"]
        self.assertEqual({g["id"] for g in summary["generators"]}, {"A", "B"})

    def events_until(self, kind):
        while True:
            event = self.events.get(timeout=15)
            if event["type"] == kind:
                return event

    def test_more_than_four_sources_including_local(self):
        for name in "ABCD":
            self.listen(name)
        self.start("five", ["A", "B", "C", "D", "local"])
        self.assertEqual(
            self.wait("finished")["summary"]["totals"]["requests"]["count"], 5
        )

    def test_browser_and_http(self):
        if subprocess.run(
            [BT, "browser", "status", "--no-probe"], stdout=subprocess.DEVNULL
        ).returncode:
            self.skipTest("Browser support unavailable")
        config = self.root / "breaktest.config.ts"
        config.write_text(
            'import web from "./web";\n'
            + config.read_text().replace(
                "tests:{",
                """
tests:{mixed:{duration:"30s",flows:[{flow:web,loops:1},{flow:step,loops:1}]},
""",
            )
        )
        (self.root / "web.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Browser"},async(vu)=>{const page=await vu.page();await page.goto("/browser");});
""")
        self.listen("A")
        self.send("inspect", path=str(self.root), test="mixed")
        plan = self.wait("plan")
        self.assertTrue(plan["flows"][0]["browser"])
        self.start("mixed", ["A", "local"], {"flows:0": ["A"], "flows:1": ["local"]})
        result = self.wait("finished", timeout=50)["summary"]
        self.assertEqual(result["status"], "finished")
        self.assertIn("/browser", self.http.calls)
        self.assertIn("/", self.http.calls)

    def test_auth_and_open_access(self):
        addr = address()
        self.process(
            "load-generator", "--id", "A", "--listen", addr, "--token", "secret"
        )
        self.send("connect", label="denied", url="ws://" + addr, token="wrong")
        self.wait("connectionError", lambda v: "bearer token" in v["message"].lower())
        self.send("remove", label="denied")
        addr = address()
        self.process("load-generator", "--id", "B", "--listen", addr, "--no-auth")
        self.send("connect", label="open", url="ws://" + addr)
        self.wait("generators", lambda v: "B" in v["items"] and "A" not in v["items"])

    def test_lifecycle_only_generator(self):
        # The heavier setup-only worker must not take A's only workload slot.
        config = self.root / "breaktest.config.ts"
        config.write_text(config.read_text().replace("sequence:{", "sequence:{maxUsers:1,"))
        self.listen("A")
        self.start(
            "sequence",
            ["local", "A"],
            {
                "setup:0": ["local"],
                "flows:0": ["A"],
                "flows:1": ["A"],
                "teardown:0": ["local"],
            },
        )
        # The setup/teardown worker must report its resources even though
        # only A will start workload users.
        self.wait("stage", lambda e: e["stage"] == "setup:0")
        self.wait("progress", lambda e: e["item"]["id"] == "local"
                  and e.get("tick", {}).get("resources", {}).get("generator_rss_bytes", 0) > 0)
        self.wait("stage", lambda e: e["stage"].startswith("flows:"))
        result = self.wait("finished")["summary"]
        self.assertEqual(result["totals"]["requests"]["count"], 8)

    def test_inspect_and_preview_use_unsaved_studio_buffers(self):
        config = self.root / "breaktest.config.ts"
        original = config.read_text()
        draft = original.replace("smoke:{", '"All flows":{')
        args = dict(path=str(config), test="All flows", buffers={
            str(config): draft,
            str(self.root / "step.ts"): (self.root / "step.ts").read_text().replace('"Step"', '"Draft"'),
        })
        self.send("inspect", **args)
        self.assertEqual(self.wait("plan")["flows"][0]["name"], "Draft")
        self.send("preview", **args, targets=[dict(id="local", weight=1)])
        self.assertEqual(self.wait("preview")["rows"][0]["load"], "4 users")
        self.assertEqual(config.read_text(), original)
        self.send("inspect", path=str(config), test="All flows")
        self.assertIn("was not found", self.wait("error")["message"])

    def test_preview_and_offline_selection(self):
        self.listen("A")
        args = dict(
            path=str(self.root / "breaktest.config.ts"),
            test="smoke",
            targets=[dict(id="A", weight=1.5), dict(id="local", weight=0.5)],
        )
        self.send("preview", **args)
        preview = self.wait("preview")
        self.assertEqual(
            {row["id"]: row["load"] for row in preview["rows"]},
            {"A": "3 users", "local": "1 user"},
        )
        self.send("start", **args, assign={"flows:0": ["offline"]})
        self.assertIn("flows:0", self.wait("error")["message"])
        self.assertEqual(self.http.calls, [])

    def test_busy_and_reuse(self):
        addr = address()
        self.process(
            "load-generator", "--id", "A", "--listen", addr, "--token", "token"
        )
        args = dict(label="A", url="ws://" + addr, token="token")
        self.send("connect", **args)
        self.wait("generators", lambda v: "A" in v["items"])
        self.start("control", ["A"])
        self.wait("stage")
        other = Distribution()
        self.addCleanup(other.doCleanups)
        other.setUp()
        other.send("connect", **args)
        self.assertTrue(
            other.wait("generators", lambda v: "A" in v["items"])["items"]["A"]["busy"]
        )
        other.send(
            "start",
            path=str(other.root),
            test="smoke",
            targets=[dict(id="A", weight=1)],
        )
        self.assertIn("busy", other.wait("error")["message"])
        self.send("stop")
        self.wait("finished")
        other.wait(
            "generators", lambda v: "A" in v["items"] and not v["items"]["A"]["busy"]
        )
        other.start("smoke", ["A"])
        self.assertEqual(
            other.wait("finished")["summary"]["totals"]["requests"]["count"], 12
        )

    def test_live_and_saved_resources(self):
        self.listen("A")
        # Allow several sampling intervals for OS counters to advance.
        self.send(
            "start", path=str(self.root), test="replay",
            targets=[dict(id=name, weight=1, location="Shared") for name in ("local", "A")],
        )
        for step in ("scripts", "data", "packages", "transfer"):
            self.assertEqual(self.wait("startup")["step"], step)
        self.wait("running")
        self.assertEqual({self.wait("ready")["generator"] for _ in range(2)}, {"A", "local"})
        self.wait("stage")
        live = set()
        while len(live) < 2:
            event = self.wait("progress", lambda e: e.get("tick", {}).get("resources"))
            values = event["tick"]["resources"]
            self.assertGreater(values["generator_rss_bytes"], 0)
            self.assertIn("generator_cpu_percent", values)
            self.assertIn("generator_received_bytes_per_second", values)
            if "host_cpu_percent" in values:
                self.assertAlmostEqual(values["host_cpu_percent"],
                                       values["host_user_cpu_percent"] + values["host_system_cpu_percent"])
                self.assertTrue(0 <= values["host_cpu_percent"] <= 100)
                live.add(event["item"]["id"])
        sample = self.wait("progress", lambda e: e["item"]["id"] == "A"
                           and e["item"].get("delivery") and e["item"].get("wsRxBps"))["item"]
        self.assertGreater(sample["wsTxBps"], 0)
        self.assertGreater(sample["delivery"]["limitBytes"], 0)
        self.assertGreaterEqual(sample["delivery"]["queuedBytes"], 0)
        summary = self.wait("finished")["summary"]
        dashboard = json.loads(subprocess.check_output(
            [BT, "results", "dashboard", summary["id"], self.root]
        ))
        for worker in summary["generators"]:
            delivery = worker["delivery"]
            self.assertGreaterEqual(delivery["peakQueuedBytes"], delivery["queuedBytes"])
            self.assertEqual(delivery["outstanding"], 0)
            self.assertEqual(delivery["retries"], 0)
            self.assertGreater(delivery["ackMs"], 0)
        saved = {k for t in dashboard["ticks"] for k in t["resources"]}
        for generator in live:
            for field in ("generator_rss_bytes", "generator_cpu_percent",
                          "host_cpu_percent", "host_user_cpu_percent", "host_system_cpu_percent",
                          "generator_sent_bytes_per_second", "generator_received_bytes_per_second",
                          "cpu_capacity"):
                self.assertIn(f"{generator}:{field}", saved)

    def test_local_scatter_streams_between_db_refreshes(self):
        self.check_scatter_stream("local")

    def test_external_scatter_streams_between_db_refreshes(self):
        self.listen("A")
        self.check_scatter_stream("A")

    def test_reverse_scatter_large_batch_and_parent_filter(self):
        addr = address()
        self.send("listen", label="reverse", url=addr, token="controller")
        self.wait("configured")
        self.process("load-generator", "--id", "B", "--connect", "ws://" + addr,
                     BT_LOAD_GENERATOR_TOKEN="controller")
        self.wait("generators", lambda v: "B" in v["items"])
        (self.root / "step.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Step"},async(vu)=>{
  await vu.transaction("Other", async()=>{vu.sample("Page", 9)});
  await vu.transaction("Visit", async()=>{
    for (let i=0; i<4096; i++) vu.sample("Page", 5);
  });
  await vu.sleep("200ms");
});
""")
        run = self.start("control", ["B"])["run"]
        self.wait("stage")
        self.send("scatter", run=run, series=["custom", "Page", "Visit"])
        # A full batch exceeds the 64 KiB WebSocket metadata limit.
        event = self.wait("rawPoints", lambda e: len(e["rows"][0]["points"]) >= 3000, timeout=5)
        self.assertEqual([(r["name"], r["parent"]) for r in event["rows"]], [("Page", "Visit")])
        self.send("stop")
        self.wait("finished")

    def check_scatter_stream(self, generator):
        (self.root / "step.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Step"},async(vu)=>{
  vu.sample("Selected", 5);
  vu.sample("Other", 10);
  await vu.sleep("5ms");
});
""")
        run = self.start("control", [generator])["run"]
        self.wait("stage")

        def no_stream():
            deadline = time.monotonic() + 0.3
            while time.monotonic() < deadline:
                try:
                    event = self.events.get(timeout=max(0, deadline - time.monotonic()))
                except queue.Empty:
                    break
                self.assertNotEqual(event["type"], "rawPoints")

        no_stream()
        self.send("scatter", run=run, series=["custom", "Selected", None])
        arrivals = []
        for _ in range(20):
            event = self.wait("rawPoints", timeout=4)
            arrivals.append(time.monotonic())
            self.assertEqual(event["run"], run)
            self.assertEqual([r["name"] for r in event["rows"]], ["Selected"])
            self.assertTrue(event["rows"][0]["points"])
        # Allow scheduling jitter, while catching a regression to 500 ms polling.
        self.assertLess(arrivals[-1] - arrivals[0], 2)
        self.send("scatter", run=run, series=["custom", "Other", None])
        self.wait("rawPoints", lambda e: e["rows"][0]["name"] == "Other", timeout=3)
        for _ in range(5):
            self.assertEqual([r["name"] for r in self.wait("rawPoints")["rows"]], ["Other"])
        self.send("scatter", run=run, series=None)
        self.wait("progress", lambda e: "tick" in e)
        no_stream()
        self.send("stop")
        self.wait("finished")

    def test_live_scatter_from_controller(self):
        self.listen("A")
        run = self.start("replay", ["local", "A"])["run"]
        tick = self.wait("progress", lambda e: any(
            row["kind"] == "request" for row in e.get("tick", {}).get("rows", [])
        ))["tick"]
        row = next(r for r in tick["rows"] if r["kind"] == "request")
        series = [row["kind"], row["name"], row.get("parent")]
        self.send("scatter", run=run, series=series)
        first = self.wait("scatter", lambda e: e.get("points") or e.get("message"))
        self.assertNotIn("message", first)
        self.assertEqual(first["series"], series)
        self.assertEqual(first["run"], run)
        more = self.wait("scatter", lambda e: len(e["points"]) > len(first["points"]))
        times = [point[0] for point in more["points"]]
        self.assertEqual(times, sorted(times))
        self.send("scatter", run=run, series=None)
        self.assertEqual(self.wait("finished")["summary"]["totals"]["requests"]["count"], 140)

    def test_continuous_sampling_has_no_missing_live_intervals(self):
        # The worker and reporter used to wake up once a second independently.
        # Check actual row counts on every full tick, including the first one.
        self.listen("A")
        self.start("replay", ["A"])
        live = 0
        intervals = []
        while True:
            event = self.wait("progress", lambda e: "tick" in e)
            tick = event["tick"]
            n = sum(row["count"] for row in tick["rows"] if row["kind"] == "request")
            live += n
            if tick.get("finished"):
                break
            if tick["seconds"] >= 0.5:
                intervals.append(n)
        self.assertGreaterEqual(len(intervals), 3)
        self.assertTrue(all(intervals), intervals)
        saved = self.wait("finished")["summary"]["totals"]["requests"]["count"]
        self.assertEqual(live, saved)
        self.assertEqual(saved, 140)

    def test_ten_flow_assignment_names(self):
        workloads = ['{flow:step,stages:[{users:4}]}']
        workloads.extend('{flow:step,name:"Step %d",stages:[{users:4}]}' % n for n in range(2, 11))
        cfg = self.root / "breaktest.config.ts"
        cfg.write_text(cfg.read_text().replace("{flow:step,loops:3,stages:[{users:4}]}", ",".join(workloads)))
        self.send("inspect", path=str(self.root), test="smoke")
        rows = self.wait("plan")["flows"]
        self.assertEqual([r["key"] for r in rows], [f"flows:{n}" for n in range(10)])
        self.assertEqual([r["name"] for r in rows], ["Step"] + [f"Step {n}" for n in range(2, 11)])

    def test_mixed_writer_lanes(self):
        (self.root / "step.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Step"},async(vu)=>{
  await vu.get("/"); // The smoke test has an HTTP request threshold.
  for (let i=0; i<35000; i++) vu.sample("batch", 2, {status:200});
});
""")
        widths = {"A": 4, "B": 1}
        for name, width in widths.items():
            addr = address()
            self.process("load-generator", "--id", name, "--listen", addr,
                         BT_LOAD_GENERATOR_TOKEN="swarm", BT_DB_WRITER_LANES=str(width))
            self.send("connect", label=name, url=f"ws://{addr}", token="swarm")
            peers = self.wait("generators", lambda v: name in v["items"])["items"]
            self.assertEqual(peers[name]["writerLanes"], width)
        self.start("smoke")
        summary = self.wait("finished")["summary"]
        self.assertEqual(summary["status"], "finished")
        self.assertEqual(summary["totals"]["requests"]["count"], 12 * 35001)
        self.assertEqual({g["id"]: g["requests"] for g in summary["generators"]},
                         {"A": 9, "B": 3})

    def test_reverse_retry_and_default_ip(self):
        addr = address()
        ip = "127.0.0.1"
        with tempfile.TemporaryFile(mode="w+") as log:
            proc = self.process("load-generator", "--connect", "ws://" + addr,
                                BT_LOAD_GENERATOR_TOKEN="secret", stderr=log)
            for outage in (1, 2):
                # Multiple refused connections should produce only one warning.
                time.sleep(1.6)
                self.assertIsNone(proc.poll())
                log.seek(0)
                self.assertEqual(log.read().count("Retrying automatically"), outage)
                self.send("listen", label="incoming", url=addr, token="secret")
                peers = self.wait("generators", lambda v: ip in v["items"], timeout=6)["items"]
                self.assertEqual(peers[ip]["ip"], ip)
                self.assertEqual(peers[ip]["connection"], "incoming")
                if outage == 1:
                    time.sleep(1.1)
                    self.send("remove", label="incoming")
                    self.wait("generators", lambda v: ip not in v["items"])

    def test_writer_failure_reaches_controller(self):
        # A single synchronous iteration exceeds the configured queue limit.
        # Do not rely on slow network timing to trigger the error.
        (self.root / "step.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Step"},async(vu)=>{
  for (let i=0; i<32000; i++) vu.sample("large batch", 2, {status:200});
});
""")
        addr = address()
        self.process("load-generator", "--id", "A", "--listen", addr,
                     BT_LOAD_GENERATOR_TOKEN="swarm", BT_DB_QUEUE_MB="1")
        self.send("connect", label="A", url=f"ws://{addr}", token="swarm")
        self.wait("generators", lambda v: "A" in v["items"])
        self.start("smoke", ["A"])
        message = self.wait("error")["message"]
        self.assertIn("A: BreakTest DB writer queue is full (1 MiB limit)", message)
        item = self.wait("progress", lambda e: e["item"].get("settled"))["item"]
        self.assertTrue(item["lost"])
        self.wait("state", lambda e: e["action"] == "stop")
        self.wait("state", lambda e: e["action"] == "finalize")
        summary = self.wait("finished")["summary"]
        self.assertEqual(summary["status"], "incomplete")
        self.assertIn("writer queue is full", summary["generators"][0]["failure"])

    def test_stop_allows_connected_worker_to_finish_slow_teardown(self):
        config = self.root / "breaktest.config.ts"
        config.write_text(
            'import cleanup from "./cleanup";\n'
            + config.read_text().replace("control:{", "control:{teardown:[cleanup],")
        )
        (self.root / "cleanup.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Cleanup"},async(vu)=>{
  await vu.sleep("31s");
  await vu.get("/cleaned");
});
""")
        self.listen("A")
        self.start("control", ["A"])
        self.wait("stage")
        self.wait("progress")
        self.send("stop")
        self.wait("stage", lambda e: e["stage"] == "teardown:0")
        summary = self.wait("finished", timeout=45)["summary"]
        self.assertEqual(summary["status"], "stopped")
        self.assertFalse(summary["degraded"])
        self.assertIn("/cleaned", self.http.calls)

    def test_controls(self):
        self.listen("A")
        self.start("control", ["A", "local"])
        self.wait("stage")
        self.wait("progress")
        for action in ("pause", "resume", "stop"):
            self.send(action)
            for _ in range(2):
                self.wait("controlled", lambda v: v["action"] == action)
        self.assertEqual(self.wait("finished")["summary"]["status"], "stopped")

    @unittest.skipUnless(shutil.which("openssl"), "requires openssl")
    def test_slow_package_keeps_one_connection(self):
        # Poorly compressible script data makes transfer exceed both the
        # heartbeat deadline and the old eight-second send timeout.
        step = self.root / "step.ts"
        blob = base64.b64encode(os.urandom(210000)).decode()
        step.write_text(step.read_text().replace(
            "await vu.get", f'const blob="{blob}"; if (blob.length > 1) await vu.get'
        ))
        proxy = self.server(socketserver.ThreadingTCPServer, Tunnel)
        proxy.drop = threading.Event()
        proxy.target = address()
        proxy.tunnels = proxy.transferred = 0
        proxy.rate = 40 * 1024
        self.process("load-generator", "--id", "A", "--listen", proxy.target, "--token", "token")
        self.send("connect", label="A", url="ws://" + proxy.target, token="token",
                  proxy=f"http://u:p@127.0.0.1:{proxy.server_address[1]}")
        self.wait("generators", lambda e: "A" in e["items"])
        self.start("smoke", ["A"])
        result = self.wait("finished", timeout=60)["summary"]
        self.assertEqual(result["status"], "finished")
        self.assertGreater(proxy.transferred, 8 * proxy.rate)
        self.assertEqual(proxy.tunnels, 1)

    def test_tls_proxy_reconnect(self):
        cert, key = (str(self.root / f) for f in ("server.pem", "key.pem"))
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=localhost",
                "-keyout",
                key,
                "-out",
                cert,
            ],
            check=True,
            stderr=subprocess.DEVNULL,
        )
        proxy = self.server(socketserver.ThreadingTCPServer, Tunnel)
        proxy.drop = threading.Event()
        proxy.target = address()
        proxy.tunnels = 0
        self.process(
            "load-generator",
            "--id",
            "A",
            "--listen",
            proxy.target,
            "--cert",
            cert,
            "--key",
            key,
            "--token",
            "token",
        )
        args = dict(
            label="A",
            url="wss://" + proxy.target,
            proxy=f"http://u:p@127.0.0.1:{proxy.server_address[1]}",
            token="token",
        )
        self.send("connect", **args)
        self.wait("connectionError", lambda v: "certificate" in v["message"].lower())
        self.send("connect", **args, insecure=True)
        self.wait("generators", lambda v: "A" in v["items"])
        run = self.start("replay", ["A"])["run"]
        self.wait("stage")
        tick = self.wait("progress", lambda e: e.get("tick", {}).get("rows"))["tick"]
        row = next(r for r in tick["rows"] if r["kind"] == "request")
        self.send("scatter", run=run, series=["request", row["name"], row.get("parent")])
        self.wait("rawPoints")
        proxy.drop.set()
        self.wait("reconnecting")
        proxy.drop.clear()
        self.wait("recovered")
        self.assertEqual(self.wait("rawPoints")["rows"][0]["name"], row["name"])
        summary = self.wait("finished")["summary"]
        self.assertEqual(summary["totals"]["requests"]["count"], 140)
        self.assertGreaterEqual(summary["generators"][0]["reconnects"], 1)
        self.assertGreaterEqual(proxy.tunnels, 3)
        # Reuse the TLS listener from a separate one-shot CLI controller.
        self.send("remove", label="A")
        self.wait("configured", lambda e: e["label"] == "A")
        result = subprocess.run(
            [
                BT,
                "run",
                self.root,
                "--test",
                "smoke",
                "--lg",
                proxy.target,
                "--lg-tls",
                "--lg-insecure",
                "--lg-proxy",
                args["proxy"],
                "--lg-timeout",
                "8s",
            ],
            capture_output=True,
            text=True,
            timeout=15,
            env={**os.environ, "BT_LOAD_GENERATOR_TOKEN": "token"},
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("12 requests", result.stdout)

    def test_reject_own_controller_address(self):
        addr = address()
        self.send("listen", label="incoming", url=addr, token="reverse")
        self.wait("configured")
        self.send("connect", label="self", url=f"ws://{addr}", token="wrong")
        error = self.wait("connectionError")
        self.assertEqual(error["label"], "self")
        self.assertIn("controller", error["message"])

    def test_generator_default_listens_on_all_ipv4_interfaces(self):
        console = self.root / "generator.log"
        with console.open("w") as log:
            proc = self.process(
                "load-generator",
                stderr=log,
                BT_LOAD_GENERATOR_TOKEN=os.urandom(32).hex(),
            )
        deadline = time.monotonic() + 10
        while "Listening on " not in console.read_text():
            if proc.poll() is not None or time.monotonic() > deadline:
                self.fail(console.read_text())
            time.sleep(0.05)
        self.assertIn("Listening on 0.0.0.0:", console.read_text())

    def test_default_port_fallback(self):
        # Keep the first two ports busy and verify that both listeners choose
        # the next available port without changing the saved preference.
        with contextlib.ExitStack() as stack:
            for port in range(7357, 7361):
                # Leave a real listener alone: macOS would let this fixture take
                # over its loopback connections.
                with socket.socket() as probe:
                    busy = probe.connect_ex(("127.0.0.1", port)) == 0
                if busy:
                    if port < 7359:
                        continue
                    self.skipTest(f"Port {port} is in use")
                sock = stack.enter_context(socket.socket())
                # Match Tokio on Unix so TIME_WAIT isn't mistaken for a busy listener.
                if os.name == "posix":
                    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                try:
                    sock.bind(("127.0.0.1", port))
                    sock.listen()
                except OSError as exc:
                    # An existing listener already provides the required conflict.
                    if port < 7359 and exc.errno == errno.EADDRINUSE:
                        continue
                    self.skipTest(
                        f"Port {port} unavailable for the fallback fixture: {exc}"
                    )
                if port >= 7359:
                    sock.close()
            self.send("listen", label="incoming", token="reverse")
            self.assertEqual(self.wait("configured")["listenAddress"], "127.0.0.1:7359")
            self.process(
                "load-generator",
                "--id",
                "outbound",
                "--connect",
                "ws://127.0.0.1:7359",
                BT_LOAD_GENERATOR_TOKEN="reverse",
            )
            self.wait("generators", lambda v: "outbound" in v["items"])
            console = self.root / "listener.log"
            with console.open("w") as log:
                self.process(
                    "load-generator",
                    "--id",
                    "listener",
                    stderr=log,
                    BT_LOAD_GENERATOR_TOKEN="fixed",
                )
            deadline = time.monotonic() + 10
            while "Listening on 0.0.0.0:7360" not in console.read_text():
                if time.monotonic() > deadline:
                    self.fail("Generator did not announce the next available port")
                time.sleep(0.05)
            self.send(
                "connect", label="remote", url="ws://127.0.0.1:7360", token="fixed"
            )
            peers = self.wait("generators", lambda v: "listener" in v["items"])
            self.assertEqual(
                peers["items"]["listener"]["listenAddress"], "0.0.0.0:7360"
            )
            self.assertEqual(peers["listeners"]["incoming"], "127.0.0.1:7359")
            self.send("remove", label="incoming")
            self.wait("configured", lambda v: v["label"] == "incoming")
            self.send("status")
            self.assertNotIn("incoming", self.wait("generators")["listeners"])

    def test_explicit_nondefault_port_is_fixed(self):
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            sock.listen()
            self.send(
                "listen",
                label="incoming",
                token="reverse",
                url=f"127.0.0.1:{sock.getsockname()[1]}",
            )
            self.assertEqual(self.wait("error")["type"], "error")

    def test_reverse_token_rotation(self):
        addr = address()
        self.send("listen", label="reverse", url=addr, token="first")
        self.wait("configured")
        self.process(
            "load-generator",
            "--id",
            "A",
            "--connect",
            "ws://" + addr,
            "--token",
            "first",
        )
        self.wait("generators", lambda v: "A" in v["items"])
        self.send("listen", label="reverse", url=addr, token="second")
        self.wait("generators", lambda v: "A" not in v["items"])
        self.wait("configured")
        self.process(
            "load-generator",
            "--id",
            "B",
            "--connect",
            "ws://" + addr,
            "--token",
            "second",
        )
        self.wait("generators", lambda v: "B" in v["items"] and "A" not in v["items"])

    def test_sequence_loss(self):
        cfg = self.root / "breaktest.config.ts"
        cfg.write_text(
            cfg.read_text().replace(
                "loops:1,stages:[{users:4}]", "loops:50,stages:[{users:4}]"
            )
        )
        proc = self.listen("A")
        self.start(
            "sequence",
            ["local", "A"],
            {
                "setup:0": ["local"],
                "flows:0": ["A"],
                "flows:1": ["local"],
                "teardown:0": ["local"],
            },
        )
        self.wait("stage", lambda v: v["stage"] == "flows:0")
        proc.terminate()
        self.wait("degraded", timeout=40)
        msg = self.wait("error")
        self.assertIn("lost all participants", msg["message"])
        self.assertEqual(self.wait("stage")["stage"], "teardown:0")
        self.assertTrue(self.wait("finished")["summary"]["degraded"])

    @unittest.skipIf(os.name == "nt", "SIGTERM not available")
    def test_termination_removes_package(self):
        temp = self.root / "generator-temp"
        temp.mkdir()
        addr = address()
        proc = self.process(
            "load-generator",
            "--id",
            "A",
            "--listen",
            addr,
            "--token",
            "swarm",
            TMPDIR=str(temp),
        )
        self.send("connect", label="A", url="ws://" + addr, token="swarm")
        self.wait("generators", lambda v: "A" in v["items"])
        self.start("control", ["A"])
        self.wait("stage")
        self.assertTrue(list(temp.rglob("test.btz")))
        proc.terminate()
        self.assertEqual(proc.wait(timeout=5), 0)
        self.assertFalse(list(temp.rglob("*.btz")))

    def test_loss_keeps_other_assignments(self):
        proc = self.listen("A")
        self.start("control", ["A", "local"])
        self.wait("stage")
        self.wait("progress")
        proc.terminate()
        self.wait("reconnecting")
        start = time.monotonic()
        self.wait("degraded", timeout=39)
        self.assertGreaterEqual(time.monotonic() - start, 29)
        self.send("stop")
        result = self.wait("finished")["summary"]
        self.assertTrue(result["degraded"])
        self.assertEqual(result["status"], "incomplete")
        self.assertGreater(result["totals"]["requests"]["count"], 0)


if __name__ == "__main__":
    unittest.main()
