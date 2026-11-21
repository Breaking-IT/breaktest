// Hold every HTTP/1.1 response until all 6 sockets per VU coexist.
import https from "node:https";
import fs from "node:fs";

const [cert, key, expected, origins = "1", mode] = process.argv.slice(2);
const tls = { cert: fs.readFileSync(cert), key: fs.readFileSync(key) };
const pending = new Map();
function handle(req, res) {
  if (req.url === "/start") { res.end("ok"); return; }
  pending.set(req.socket, res);
  res.on("close", () => pending.delete(req.socket));
  if (pending.size === Number(expected)) {
    const release = () => {
      if (pending.size !== Number(expected)) process.exit(1);
      for (const response of pending.values()) response.end("ok");
    };
    if (mode === "profile") {
      console.log(JSON.stringify({ waiting: pending.size }));
      process.stdin.once("data", release);
    } else {
      setTimeout(release, 1000);
    }
  }
}
const urls = [];
for (let i = 0; i < Number(origins); i++) {
  const server = https.createServer(tls, handle);
  const host = Number(expected) > 54000 && i % 2 ? "::1" : "127.0.0.1";
  await new Promise(resolve => server.listen(0, host, resolve));
  urls.push(`https://${host === "::1" ? "[::1]" : host}:${server.address().port}`);
}
console.log(JSON.stringify(urls));
