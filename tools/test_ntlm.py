# /// script
# dependencies = ["pyspnego==0.12.0"]
# ///
"""Exercise bt's NTLMv2 HTTP handshake against an independent, socket-bound acceptor.
Run with: uv run tools/test_ntlm.py target/debug/bt
"""
import base64
import json
import os
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory

import spnego
from spnego.exceptions import SpnegoError


class Acceptor(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def setup(self):
        super().setup()
        self.context = spnego.server(protocol="ntlm")

    def log_message(self, *_):
        pass

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        auth = self.headers.get("Authorization")
        challenge = "NTLM"
        status = 401
        if self.path == "/public":
            assert not auth and not self.context.complete, "authenticated socket escaped its URL scope"
            status = 200
            event = "public"
        elif self.context.complete:
            assert not auth and body == b"test payload"
            status = 200
            event = "reuse"
        elif auth:
            token = base64.b64decode(auth.removeprefix("NTLM "), validate=True)
            try:
                reply = self.context.step(token)
            except SpnegoError:
                event = "rejected"
            else:
                if self.context.complete:
                    assert self.context.client_principal == "DEMO\\alice" and body == b"test payload"
                    status = 200
                    event = "accepted"
                else:
                    assert reply and not body
                    challenge += " " + base64.b64encode(reply).decode("ascii")
                    event = "challenge"
        else:
            event = "offer"
        self.server.events.append(event)
        self.send_response(status)
        if event == "offer" and self.server.close_offer:
            self.send_header("Connection", "close")
        if status == 401:
            self.send_header("WWW-Authenticate", challenge)
        self.send_header("Content-Length", "0")
        self.end_headers()


def validate(binary, directory, server, password, expected):
    base = f"http://127.0.0.1:{server.server_port}"
    config = {"local": {"default": True, "http": {"baseUrl": base, "auth": [{
        "url": base + "/protected", "mechanism": "ntlm", "domain": "DEMO",
        "username": "alice", "password": password,
    }]}}}
    (directory / "breaktest.config.ts").write_text(
        'import {defineProject} from "breaktest";\nimport sample from "./flows/sample";\n'
        'export default defineProject({name:"NTLM", profiles:' + json.dumps(config) +
        ', tests:{smoke:{duration:"5s",flows:[{flow:sample,loops:1}]}}});\n'
    )
    paths = ["/protected", "/protected", "/public"] if expected else ["/protected"]
    (directory / "flows/sample.ts").write_text(
        'import {flow} from "breaktest";\nexport default flow({name:"sample"}, async vu => {\n' +
        ''.join(f'await vu.post("{path}", {{body:"test payload", check: {{status:200}}}});\n'
                for path in paths) + '});\n'
    )
    server.events.clear()
    result = subprocess.run([binary, "validate", directory], capture_output=True, text=True, timeout=25)
    assert (result.returncode == 0) == expected, (result.stdout, result.stderr)
    events = ["offer", "challenge", "accepted", "reuse", "public"] if expected else ["offer", "challenge", "rejected"]
    assert server.events == events, (server.events, result.stdout, result.stderr)
    print(" -> ".join(server.events))


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        directory = Path(tmp)
        (directory / "flows").mkdir()
        users = directory / "users"
        users.write_text("DEMO:alice:sample password\n")
        os.environ["NTLM_USER_FILE"] = str(users)
        with ThreadingHTTPServer(("127.0.0.1", 0), Acceptor) as server:
            server.events = []
            server.close_offer = False
            threading.Thread(target=server.serve_forever, daemon=True).start()
            binary = Path(sys.argv[1]).resolve()
            validate(binary, directory, server, "sample password", True)
            validate(binary, directory, server, "wrong password", False)
            server.close_offer = True
            validate(binary, directory, server, "sample password", True)
            server.shutdown()
