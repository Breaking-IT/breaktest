"""Run a real browser flow from a separate controller over an SSH tunnel."""

import http.server
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        if self.path == "/done":
            self.server.completed.set()
        self.wfile.write(b'<h1>BreakTest</h1><a href="/done">Finish</a>')


def browser_test(ssh, client):
    token = subprocess.check_output(
        [*ssh, "sudo cat /var/lib/breaktest/token"], timeout=20, text=True
    ).strip()
    if not token:
        raise RuntimeError("Missing generator token")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    with (
        tempfile.TemporaryDirectory() as project,
        http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page) as server,
    ):
        server.completed = threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        Path(project, "step.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Browse"},async(vu)=>{
 const page = await vu.page();
 await page.goto("/");
 await page.getByRole("link",{name:"Finish"}).click();
 await page.waitForURL("**/done");
});
""")
        Path(project, "breaktest.config.ts").write_text("""
import {defineProject} from "breaktest";
import step from "./step";
export default defineProject({
 name:"Browser",profiles:{local:{default:true,http:{baseUrl:"http://127.0.0.1:18765"}}},
 tests:{smoke:{duration:"30s",flows:[{flow:step,loops:1,stages:[{users:1}]}]}}
});
""")
        tunnel = subprocess.Popen(
            [
                *ssh[:-1],
                "-o",
                "ExitOnForwardFailure=yes",
                "-L",
                f"127.0.0.1:{port}:127.0.0.1:7357",
                "-R",
                f"127.0.0.1:18765:127.0.0.1:{server.server_port}",
                "-N",
                ssh[-1],
            ]
        )
        try:
            subprocess.run(
                [
                    client.resolve(),
                    "run",
                    ".",
                    "--test",
                    "smoke",
                    "--lg-timeout",
                    "15s",
                    "--lg",
                    f"127.0.0.1:{port}",
                ],
                cwd=project,
                check=True,
                timeout=90,
                env={**os.environ, "BT_LOAD_GENERATOR_TOKEN": token},
            )
            if tunnel.poll() is not None or not server.completed.is_set():
                raise RuntimeError("Browser did not complete the flow through SSH")
            subprocess.run(
                [*ssh, "systemctl show breaktest -p MemoryPeak -p MemoryCurrent"],
                check=True,
                timeout=20,
            )
        finally:
            tunnel.terminate()
            tunnel.wait(timeout=10)
