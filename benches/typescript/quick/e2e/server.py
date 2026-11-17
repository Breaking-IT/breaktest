import http.server, json, sys
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self, code, body, headers={}):
        self.send_response(code)
        for k, v in headers.items(): self.send_header(k, v)
        self.send_header("content-length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_GET(self):
        if self.path == "/login": return self.reply(200, b'<input name="csrf" value="tok-123">', {"x-state": "st-9"})
        if self.path.startswith("/next"):
            ok = "state=st-9" in self.path and self.headers.get("x-csrf") == "tok-123" and self.headers.get("user-agent") == "UA/1" and self.headers.get("accept") == "text/html"
            return self.reply(200 if ok else 418, b"ok" if ok else b"bad " + self.path.encode())
        self.reply(200, b"static")
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        ok = json.loads(body) == {"csrf": "tok-123", "keep": True}
        self.reply(200 if ok else 418, b"ok" if ok else body)
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
