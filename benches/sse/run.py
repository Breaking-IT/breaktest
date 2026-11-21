"""Run with python3 benches/sse/run.py target/release/bt (macOS or Linux)."""
import asyncio
import gzip
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile


async def peer():
    async def feed(reader, writer):
        try:
            request = await reader.readuntil(b"\r\n\r\n")
            _, path, _ = request.split(b"\r\n", 1)[0].split()
            _, size, mode = path.decode().split("/")
            raw = b"".join(b"id: %d\nevent: quote\ndata: " % i + b"x" * int(size) + b"\n\n" for i in range(64))
            headers = b"Content-Type: text/event-stream\r\n"
            if mode == "gzip":
                raw = gzip.compress(raw, compresslevel=1)
                headers += b"Content-Encoding: gzip\r\n"
            writer.write(b"HTTP/1.1 200 OK\r\n" + headers + b"Content-Length: %d\r\n\r\n" % len(raw) + raw)
            await writer.drain()
        finally:
            writer.close()

    async with await asyncio.start_server(feed, "127.0.0.1", 0, backlog=128) as server:
        print(server.sockets[0].getsockname()[1], flush=True)
        await asyncio.Future()


FLOW = """
import {defineProject, flow} from "breaktest";
export const consume=flow({name:"Consume"},async vu=>{
    const socketId="feed";
    await vu.sseConnect({socketId,url:URL});
    for(let i=0;i<64;i++){
        const r=await vu.sseReceive({name:"Receive",socketId,match:{eventName:"quote"}});
        if(r.size!==SIZE || r.extracted.eventId!==String(i)) throw Error("wrong event");
    }
    await vu.sseClose({socketId});
});
export default defineProject({tests:{bench:{duration:"3m",metricsPrecision:"microseconds",
    flows:[{flow:consume,loops:LOOPS,stages:[{users:USERS}]}]}}});
"""


def measure(binary, folder, count):
    with tempfile.TemporaryFile() as output:
        with subprocess.Popen([binary, "run", folder, "--test", "bench", "--workers", "4", "--format", "json"], stdout=output) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
            output.seek(0)
            result = json.loads(output.readlines()[-1])
            assert child.returncode == 0 and result["errors"] == result["scriptErrors"] == 0, result
    rows = {r["name"]: r for r in result["rows"]}
    assert rows["Receive"]["count"] == rows["SSE Connect / quote"]["count"] == count
    rss = usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)
    return count / result["seconds"], rows["Receive"]["p95Ms"], (usage.ru_stime + usage.ru_utime) * 1e6 / count, rss / 2**20


def benchmark(binary, port):
    print("users bytes encoding events/s receive-p95-ms client-cpu-us/event peak-client-MiB", flush=True)
    with tempfile.TemporaryDirectory() as folder:
        for users, size, loops in [(1, 64, 1536), (32, 64, 192), (32, 32768, 24)]:
            for mode in ["identity", "gzip"]:
                code = FLOW.replace("URL", json.dumps(f"http://127.0.0.1:{port}/{size}/{mode}"))
                Path(folder, "breaktest.config.ts").write_text(code.replace("SIZE", str(size)).replace("LOOPS", str(loops)).replace("USERS", str(users)))
                runs = [measure(binary, folder, users * loops * 64) for _ in range(3)]
                print(users, size, mode, *(f"{statistics.median(v):.3f}" for v in zip(*runs)), flush=True)


if __name__ == "__main__":
    if sys.argv[1] == "--peer":
        asyncio.run(peer())
    else:
        with subprocess.Popen([sys.executable, __file__, "--peer"], stdout=subprocess.PIPE, text=True) as server:
            try:
                benchmark(sys.argv[1], int(server.stdout.readline()))
            finally:
                server.terminate()
