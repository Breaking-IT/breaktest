"""Consume a Studio connect message on stdin, never persist the token."""

import json
from pathlib import Path
import signal
import subprocess
import sys
import tempfile


def timeout(*_):
    raise TimeoutError("Controller did not complete the smoke test")


def exercise(project, connection, expected):
    controller = subprocess.Popen(
        [sys.argv[1], "controller"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )

    def send(message):
        print(json.dumps(message), file=controller.stdin, flush=True)

    try:
        signal.alarm(60)
        send(connection)
        started = False
        for line in controller.stdout:
            event = json.loads(line)
            kind = event["type"]
            if kind in ("connectionError", "error"):
                message = event.get("message", "")
                print(kind, message, flush=True)
                # Pairing hands the port to systemd. The controller retries
                # while the generator starts, bounded by the alarm above.
                if (
                    kind == "connectionError"
                    and not started
                    and "connection refused" in message.lower()
                ):
                    continue
                if expected and expected in message.lower():
                    return
                raise RuntimeError("Unexpected controller failure")
            if kind == "generators" and not started:
                ids = [
                    key
                    for key, item in event["items"].items()
                    if item.get("connection") == connection["label"]
                ]
                if not ids:
                    continue
                assert not expected and len(ids) == 1
                started = True
                send(
                    dict(
                        type="start",
                        path=str(project),
                        resultsDir=str(project / "results"),
                        name="WSS",
                        test="smoke",
                        targets=[dict(id=ids[0], weight=1)],
                    )
                )
            if kind == "finished":
                result = event["summary"]
                count = result["totals"]["requests"]["count"]
                print("WSS", result["status"], count, "samples", flush=True)
                assert result["status"] == "finished" and count == 1
                return
        raise RuntimeError("Controller closed unexpectedly")
    finally:
        signal.alarm(0)
        controller.kill()
        controller.wait()


signal.signal(signal.SIGALRM, timeout)
connection = json.load(sys.stdin)
assert connection["url"].startswith("wss://")
with tempfile.TemporaryDirectory() as directory:
    project = Path(directory)
    (project / "step.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Step"}, async(vu)=>{vu.sample("WSS", 10, {status:200})});
""")
    (project / "breaktest.config.ts").write_text("""
import {defineProject} from "breaktest";
import step from "./step";
export default defineProject({
 name:"AMI",profiles:{local:{default:true,http:{baseUrl:"http://127.0.0.1"}}},
 tests:{smoke:{duration:"10s",flows:[{flow:step,loops:1,stages:[{users:1}]}]}}
});
""")
    exercise(project, {**connection, "trustedCert": ""}, "certificate")
    exercise(project, connection, None)
