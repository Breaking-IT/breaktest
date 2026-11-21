"""Benchmark a release bt client against an independent local echo server.

Usage: python -m pip install websockets==17.4
       python benches/websocket/run.py target/release/bt
"""
import asyncio
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import sys
import tempfile

from websockets.asyncio.server import serve


async def peer():
    async def echo(ws):
        negotiated = ws.response.headers.get("Sec-WebSocket-Extensions", "")
        if ("permessage-deflate" in negotiated) != (ws.request.path == "/deflate"):
            await ws.close(1011, "unexpected compression negotiation")
            return
        async for message in ws:
            await ws.send(message)

    async with serve(echo, "127.0.0.1", 0) as server:
        print(server.sockets[0].getsockname()[1], flush=True)
        await asyncio.Future()


FLOW = """
import {defineProject,flow} from "breaktest";
export const echo = flow({name:"echo"}, async vu => {
    const socketId = "echo";
    await vu.wsConnect({socketId, url: URL, compression: COMPRESS});
    const payload = PAYLOAD;
    const match = MATCH;
    for (let n = 0; n < EXCHANGES; n++) {
        const r = await vu.wsSend({name:"Echo", socketId, payload, match});
        if (!r.ok || r.size !== payload.length) throw Error("incorrect echo");
    }
    await vu.wsClose({socketId});
});
export default defineProject({tests:{bench:{duration:"3m",metricsPrecision:"microseconds",
    flows:[{flow:echo,loops:1,stages:[{users:USERS}]}]}}});
"""


def measure(binary, folder, total):
    with tempfile.TemporaryFile() as output:
        with subprocess.Popen([binary, "run", folder, "--test", "bench", "--workers", "4",
                               "--format", "json"], stdout=output) as process:
            _, status, usage = os.wait4(process.pid, 0)
            process.returncode = os.waitstatus_to_exitcode(status)
            output.seek(0)
            lines = output.readlines()
            if process.returncode:
                raise RuntimeError(lines[-2:])
        summary = json.loads(lines[-1])
    row = next(r for r in summary["rows"] if r["name"] == "Echo")
    assert row["count"] == total and summary["errors"] == summary["scriptErrors"] == 0
    cpu = usage.ru_utime + usage.ru_stime
    rss_bytes = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
    return total / summary["seconds"], row["p95Ms"], cpu * 1e6 / total, rss_bytes / 2**20


def benchmark(binary, port):
    print("users bytes deflate exchanges/s p95-ms client-cpu-us/exchange peak-client-MiB", flush=True)
    with tempfile.TemporaryDirectory() as folder:
        for users, size, count in [(1, 64, 5000), (32, 64, 600), (32, 32768, 150)]:
            for compression in (False, True):
                payload = '"a".repeat(64)' if size == 64 else "Uint8Array.from({length:32768},(_,i)=>i%256)"
                matcher = "{exact: payload}" if size == 64 else "new Uint8Array([253,254,255])"
                mode = "deflate" if compression else "plain"
                config = FLOW.replace("URL", json.dumps(f"ws://127.0.0.1:{port}/{mode}"))
                config = config.replace("COMPRESS", json.dumps(compression)).replace("PAYLOAD", payload)
                config = config.replace("MATCH", matcher).replace("EXCHANGES", str(count)).replace("USERS", str(users))
                Path(folder, "breaktest.config.ts").write_text(config)
                runs = [measure(binary, folder, users * count) for _ in range(3)]
                print(users, size, compression, *(f"{median(v):.2f}" for v in zip(*runs)), flush=True)


if __name__ == "__main__":
    if sys.argv[1] == "--peer":
        asyncio.run(peer())
    else:
        with subprocess.Popen([sys.executable, __file__, "--peer"], stdout=subprocess.PIPE, text=True) as server:
            try:
                benchmark(sys.argv[1], int(server.stdout.readline()))
            finally:
                server.terminate()
