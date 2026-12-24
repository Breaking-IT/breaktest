"""Exercise the running generator against a local HTTP fixture."""

import http.server
import os
from pathlib import Path
import subprocess
import tempfile
import threading


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.calls += 1
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"ok")


with (
    tempfile.TemporaryDirectory() as project,
    http.server.HTTPServer(("127.0.0.1", 0), Handler) as server,
):
    server.calls = 0
    threading.Thread(target=server.serve_forever, daemon=True).start()
    Path(project, "step.ts").write_text("""
import {flow} from "breaktest";
export default flow({name:"Step"}, async(vu)=>{await vu.get("/")});
""")
    Path(project, "breaktest.config.ts").write_text(
        """
import {defineProject} from "breaktest";
import step from "./step";
export default defineProject({
 name:"AMI",profiles:{local:{default:true,http:{baseUrl:"http://127.0.0.1:%s"}}},
 tests:{smoke:{duration:"10s",thresholds:[{scope:"request",metric:"failedCount",limit:0}],
 flows:[{flow:step,loops:1,stages:[{users:1}]}]}}
});
"""
        % server.server_port
    )
    for token, valid in [
        ("invalid", False),
        (os.environ["BT_LOAD_GENERATOR_TOKEN"], True),
    ]:
        result = subprocess.run(
            [
                "bt",
                "run",
                ".",
                "--test",
                "smoke",
                "--lg-timeout",
                "4s",
                "--lg",
                "127.0.0.1:7357",
            ],
            cwd=project,
            timeout=40,
            env={**os.environ, "BT_LOAD_GENERATOR_TOKEN": token},
        )
        if (result.returncode == 0) != valid or server.calls != int(valid):
            raise SystemExit("Unexpected authentication or request count")
