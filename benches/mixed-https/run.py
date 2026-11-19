#!/usr/bin/env python3
"""Five-engine mixed gzip HTTPS benchmark. See README.md for workload and methodology."""
import csv, gzip, hashlib, random, resource, shutil
import argparse, json, os, pathlib, platform, re, ssl, statistics, subprocess, threading, time, urllib.request

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
# Gatling's own launcher options, plus what Java 24+ needs for Netty.
JVM = ["-Xmx1G", "-XX:+UseG1GC", "-XX:+ParallelRefProcEnabled", "-XX:MaxInlineLevel=20", "-XX:MaxTrivialSize=12",
       "--add-opens=java.base/java.nio=ALL-UNNAMED", "--add-opens=java.base/jdk.internal.misc=ALL-UNNAMED",
       "--add-opens=java.base/java.lang=ALL-UNNAMED", "--sun-misc-unsafe-memory-access=allow",
       "--enable-native-access=ALL-UNNAMED"]


def cpu_seconds(text):
    """`ps -o time` as seconds: [[dd-]hh:]mm:ss.cc."""
    days, _, rest = text.strip().rpartition("-")
    parts = [float(p) for p in rest.split(":")]
    seconds = 0.0
    for part in parts:
        seconds = seconds * 60 + part
    return seconds + (int(days) * 86400 if days else 0)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cooldown", type=float, default=35, help="seconds between runs; use 35 for measured comparisons")
    parser.add_argument("--http-version", choices=["1.1","2"], default="1.1")
    parser.add_argument("--out", type=pathlib.Path, required=True)
    parser.add_argument("--users", type=int, default=4000)
    parser.add_argument("--seconds", type=int, default=115)
    parser.add_argument("--ramp", type=int, default=26, help="seconds over which users start (0: all at once)")
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--tools", default="bt,k6,gatling,locust,jmeter")
    parser.add_argument("--bt-binary", type=pathlib.Path, default=ROOT / "target/release/bt")
    parser.add_argument("--bt-plan",type=pathlib.Path,default=HERE/"plan.yaml",help="optional diagnostic plan; copied and hashed with results")
    parser.add_argument("--bt-workers", type=int, help="diagnostic override; default uses engine defaults")
    parser.add_argument("--gatling-classes", type=pathlib.Path)
    parser.add_argument("--gatling-classpath", type=pathlib.Path)
    parser.add_argument("--jmeter-home", type=pathlib.Path, default=ROOT.parent / "breaktest")
    parser.add_argument("--report-rate-misses",action="store_true",help="retain achieved throughput shortfalls as results, not correctness failures")
    parser.add_argument("--steady-start",type=float,default=55)
    parser.add_argument("--steady-duration",type=float,default=52)
    parser.add_argument("--asset-delay-ms",type=int,default=0,help="validation-only response delay to prove parallel overlap")
    parser.add_argument("--body-variants",type=int,default=1,help="prebuilt distinct large bodies; 1 is the original workload")
    a = parser.parse_args()
    if not 1 <= a.body_variants <= 1024: parser.error("body-variants must be 1..1024")
    a.jmeter_home = a.jmeter_home.resolve()
    a.bt_binary = a.bt_binary.resolve()
    a.bt_plan = a.bt_plan.resolve()
    if a.bt_workers is not None and a.bt_workers < 1:
        parser.error("bt-workers must be positive")
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    resource.setrlimit(resource.RLIMIT_NOFILE, (min(65536, hard), hard))
    if not 0 <= a.ramp < a.seconds or a.users < 1 or a.repeats < 1 or a.cooldown < 0:
        parser.error("require users/repeats > 0 and 0 <= ramp < seconds")
    tools = tuple(a.tools.split(","))
    if a.http_version=="2" and "locust" in tools: parser.error("Locust FastHttpUser does not support HTTP/2; omit it from --tools")
    out = a.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    jmeter_plan = HERE/"plan.jmx"
    if a.http_version=="2":
        jmeter_plan=out/"http2-plan.jmx"
        jmeter_plan.write_text((HERE/"plan.jmx").read_text().replace(">HTTP/1.1<", ">HTTP/2<"))
    ctx = ssl._create_unverified_context()
    base = "https://127.0.0.1:18443"

    def control(path):
        with urllib.request.urlopen(base + path, context=ctx, timeout=5) as r:
            return r.read()

    # Deterministic text with repeated records and varied values: not 64 KiB of one byte.
    rng = random.Random(20261115)
    body = b"token=benchmark-token-0123456789\n"
    while len(body) < 65536:
        body += ("record type=benchmark value=" + ''.join(rng.choices('abcdef0123456789', k=64)) + "\n").encode()
    body = body[:65536 - len(b'\nEND-OF-PAYLOAD')] + b'\nEND-OF-PAYLOAD'
    payload = gzip.compress(body, mtime=0)
    (out / 'payload.txt').write_bytes(body)
    (out / 'payload.gz').write_bytes(payload)
    for name,size in [('small',4096),('tiny',1024)]:
        data=body[:size]
        (out / (name+'.txt')).write_bytes(data)
        (out / (name+'.gz')).write_bytes(gzip.compress(data,mtime=0))
    variant_args=[]
    if a.body_variants > 1:
        paths=[]
        for i in range(a.body_variants):
            varied=body[:32]+f'variant={i:08x}'.encode()+body[48:]
            assert len(varied)==len(body)
            path=out/f'variant-{i:04d}.gz';path.write_bytes(gzip.compress(varied,mtime=0));paths.append(str(path))
        manifest=out/'variants.json';manifest.write_text(json.dumps(paths));variant_args=[str(manifest)]
    asset_sizes=[4,8,16,24,32,48,64,80,96,128]
    assets=[]
    for i,kib in enumerate(asset_sizes):
        data=(body*2)[:kib*1024]
        compressed=i%2==0
        path=out/f'asset-{i+1:02d}.bin';path.write_bytes(gzip.compress(data,mtime=0) if compressed else data)
        assets.append((str(path),compressed))
    manifest=out/'assets.json';manifest.write_text(json.dumps(assets))
    if not variant_args: variant_args=['-']
    variant_args.append(str(manifest))
    serverlog = open(out / "server.log", "w")
    server = subprocess.Popen([str(ROOT / "target/release/examples/mock_https"), "18443", str(out / "payload.gz"), str(out / "small.gz"), str(out / "tiny.gz"), *variant_args], stdout=serverlog, stderr=subprocess.STDOUT, env=os.environ | {"BENCH_ASSET_DELAY_MS":str(a.asset_delay_ms),"BENCH_HTTP_VERSION":a.http_version})
    env = {k: v for k, v in os.environ.items() if not k.startswith(("K6_", "BT_", "BREAKTEST_", "JAVA_OPTS", "JDK_JAVA_OPTIONS", "GOMAXPROCS"))}
    env["K6_NO_USAGE_REPORT"] = "true"
    metadata = {
        "platform": platform.platform(), "machine": platform.machine(),
        "k6": subprocess.check_output(["k6", "version"], text=True).strip(),
        "gatling": "3.14.3 (Java DSL), " + subprocess.run(["java", "-version"], capture_output=True, text=True).stderr.splitlines()[0],
        "gitHead": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
        "bodyVariants": a.body_variants, "users": a.users, "seconds": a.seconds, "rampSeconds": a.ramp, "requestsPerUserPerSecond": 1,
        "http": f"HTTPS HTTP/{a.http_version} keep-alive, up to ten parallel asset requests per user", "httpVersion":a.http_version, "payloadBytes": len(body), "gzipBytes": len(payload), "bodyRetention": "large response decoded for assertions and regex; small responses have no explicit checks",
        "mockWorkers":4,"mockAcceptThread":"dedicated",
        "cpuLimits": "none (k6 default GOMAXPROCS, JVM all processors)",
        "btPlan":str(a.bt_plan),
        "btWorkers": a.bt_workers if a.bt_workers is not None else "engine default",
        "sampling": "ps every 0.5 s: CPU time and RSS of the client process; totals and peak RSS from wait4",
        "gatlingJvm": JVM,
    }
    metadata.update(locust=subprocess.check_output(['locust','--version'],text=True).strip(),
        jmeterHome=str(a.jmeter_home),jmeterHead=subprocess.check_output(['git','rev-parse','HEAD'],cwd=a.jmeter_home,text=True).strip(),
        jmeterCoreSha256=hashlib.sha256((a.jmeter_home/"lib/ext/ApacheJMeter_core.jar").read_bytes()).hexdigest(),
        jmeterHttpSha256=hashlib.sha256((a.jmeter_home/"lib/ext/ApacheJMeter_http.jar").read_bytes()).hexdigest(),
        jmeterHeap='-Xms256m -Xmx8g',iterationSeconds=26,requestsPerIteration=26,assetSizesKiB=asset_sizes,assetGzip=[g for _,g in assets],assetDelayMs=a.asset_delay_ms,
        payloadSizes=[65536,4096,1024],gzipSizes=[len(payload),(out/'small.gz').stat().st_size,(out/'tiny.gz').stat().st_size],
        thinkMilliseconds=[250,250,2500,250,250],steadyWindow=f'{a.steady_start}–{a.steady_start+a.steady_duration}s after first observed request poll',assetPorts=[18443])
    if platform.system() == "Darwin":
        metadata["portRange"] = subprocess.check_output(["sysctl", "net.inet.ip.portrange.first", "net.inet.ip.portrange.last"], text=True).strip()
        metadata["hardware"] = subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string", "hw.ncpu", "hw.memsize"], text=True).strip().splitlines()
    metadata['gitStatus'] = subprocess.check_output(['git', 'status', '--short'], cwd=ROOT, text=True)
    metadata['power'] = subprocess.check_output(['pmset', '-g', 'batt'], text=True) if platform.system() == 'Darwin' else None
    metadata['backgroundProcesses'] = subprocess.check_output(['ps', '-axo', 'pid,pcpu,comm'], text=True)
    if a.gatling_classpath:
        shutil.copy2(a.gatling_classpath, out / 'gatling-classpath.txt')
    (out / "metadata.json").write_text(json.dumps(metadata, indent=2))
    artifacts = [a.bt_binary, ROOT / 'target/release/examples/mock_https', a.bt_plan, HERE / 'k6.js', HERE / 'src/Users.java', HERE / 'run.py', HERE/'locustfile.py', jmeter_plan, out / 'payload.gz']
    (out / 'sha256.json').write_text(json.dumps({str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in artifacts}, indent=2))
    for source in ('k6.js', 'plan.yaml', 'run.py', 'locustfile.py', 'plan.jmx', 'make_jmx.py'):
        shutil.copy2(a.bt_plan if source=='plan.yaml' else jmeter_plan if source=='plan.jmx' else HERE / source, out / ('source-' + source))
    shutil.copy2(HERE / 'src/Users.java', out / 'Users.java')
    records = []

    def command(tool, tag):
        if tool == 'locust':
            return ['locust','-f',str(HERE/'locustfile.py'),'--headless','--only-summary','--users',str(a.users),'--spawn-rate',str(a.users/max(a.ramp,.01)),'--run-time',str(a.seconds),'--stop-timeout','8'], env | {'SECONDS':str(a.seconds),'BASE_URL':base,'SUMMARY_FILE':str(out/f'{tag}-summary.json')}
        if tool == 'jmeter':
            return ['java','-Xms256m','-Xmx8g','-Djava.awt.headless=true','--enable-native-access=ALL-UNNAMED','--sun-misc-unsafe-memory-access=allow','-jar',str(a.jmeter_home/'bin/breaktest.jar'),'-n','-t',str(jmeter_plan),'-j',str(out/f'{tag}.log'),'-l',str(out/f'{tag}.jtl'),f'-Jbench.threads={a.users}',f'-Jbench.ramp={a.ramp}',f'-Jbench.seconds={a.seconds}','-Jjmeter.save.saveservice.output_format=csv','-Jjmeter.save.saveservice.print_field_names=true'],env
        if tool == "k6":
            return ["k6", "run", "--quiet", "--no-usage-report", str(HERE / "k6.js")], env | {
                "USERS": str(a.users), "SECONDS": str(a.seconds), "RAMP": f"{a.ramp}s", "BASE_URL": base,
                "SUMMARY_FILE": str(out / f"{tag}-summary.json")}
        if tool == "gatling":
            classpath = f"{a.gatling_classes.resolve()}:{a.gatling_classpath.read_text().strip()}"
            return ["java", *JVM, f"-Dusers={a.users}", f"-Dseconds={a.seconds}", f"-Dramp={a.ramp}", f"-Dbase={base}", f"-Dhttp2={str(a.http_version=="2").lower()}",
                    "-cp", classpath, "io.gatling.app.Gatling", "-s", "Users", "-rf", str(out / f"{tag}-gatling"), "-nr"], env
        plan = a.bt_plan.read_text().replace("USERS", str(a.users)).replace("RAMP", f"{a.ramp}s").replace("HARDSTOP", f"{a.seconds+8}s").replace("DEADLINE", str(int(time.time()*1000)+a.seconds*1000))
        if a.http_version=="2": plan=plan.replace("version: '1.1'", "version: '2'")
        path = out / f"{tag}.yaml"
        path.write_text(plan)
        cmd = [str(a.bt_binary), "run", str(path), "--test", "many", "--insecure", "--quiet", "--events"]
        if a.bt_workers is not None:
            cmd += ["--workers", str(a.bt_workers)]
        return cmd, env

    def run(tool, tag):
        control("/__reset")
        cmd, runenv = command(tool, tag)
        memory_before = subprocess.check_output(["vm_stat"],text=True) if platform.system()=="Darwin" else None
        samples, polls = [], [0]
        with open(out / f"{tag}.stdout", "w") as stdout, open(out / f"{tag}.stderr", "w") as stderr:
            start = time.monotonic()
            p = subprocess.Popen(cmd, stdout=stdout, stderr=stderr, env=runenv, cwd=out)
            done = threading.Event()

            def sample():
                next_poll = start + 1
                while not done.is_set():
                    now = time.monotonic()
                    processes = subprocess.run(["ps", "-o", "pid=,rss=,time=", "-p", f"{p.pid},{server.pid}"], capture_output=True, text=True).stdout.splitlines()
                    states={int(fields[0]):fields[1:] for line in processes if len(fields:=line.split())==3}
                    ps=states.get(p.pid,[])
                    mock=states.get(server.pid,[])
                    served = None
                    if now >= next_poll:
                        try:
                            served = sum(json.loads(control("/__stats"))["counts"])
                            polls[0] += 1
                        except Exception:
                            pass
                        next_poll += 1
                    if len(ps) == 2:
                        cpu = cpu_seconds(ps[1])
                        # macOS ps can observe the exiting zombie with zero RSS/time.
                        # Never interpret that reset as negative CPU consumption.
                        if int(ps[0]) > 0 and (not samples or cpu >= samples[-1]["cpuSeconds"]):
                            samples.append({"t": now - start, "rssMiB": int(ps[0]) / 1024, "cpuSeconds": cpu, "served": served,"serverCpuSeconds":cpu_seconds(mock[1]) if len(mock)==2 else None,"serverRssMiB":int(mock[0])/1024 if len(mock)==2 else None})
                    done.wait(0.5)

            sampler = threading.Thread(target=sample, daemon=True)
            sampler.start()
            _, status, usage = os.wait4(p.pid, 0)
            elapsed = time.monotonic() - start
            done.set()
            sampler.join()
            code = os.waitstatus_to_exitcode(status)
        # Preserve resource evidence even if result parsing/validation later rejects the run.
        (out / f"{tag}-samples.json").write_text(json.dumps(samples))
        (out / f"{tag}-resources.json").write_text(json.dumps({'exitCode':code,'wallSeconds':elapsed,'userCpuSeconds':usage.ru_utime,'systemCpuSeconds':usage.ru_stime,'peakRssNative':usage.ru_maxrss},indent=2))
        if code:
            raise RuntimeError(f"{tag} failed ({code}); inspect its stderr")
        stats = json.loads(control("/__stats"))
        served = sum(stats["counts"])
        if tool == "k6":
            metrics = json.loads((out / f"{tag}-summary.json").read_text())["metrics"]
            requests = metrics["http_reqs"]["values"]["count"]
            errors = metrics["http_req_failed"]["values"]["passes"]
            if metrics.get('checks', {}).get('values', {}).get('fails', 0):
                raise RuntimeError(f'{tag}: failed assertions')
            vus = metrics["vus_max"]["values"]["max"]
        elif tool == 'locust':
            data=json.loads((out/f'{tag}-summary.json').read_text())
            requests,errors,vus=data['requests'],data['errors'],data['maxUsers']
        elif tool == 'jmeter':
            rows=list(csv.DictReader((out/f'{tag}.jtl').open()))
            http=[r for r in rows if re.fullmatch(r'T[12]-(large|small4k|small1k|asset[0-9]{2})',r['label'])]
            requests,errors,vus=len(http),sum(r['success']!='true' for r in http),max(int(r['allThreads']) for r in http)
            if any(r['success']!='true' for r in rows): raise RuntimeError(f'{tag}: failed sample/assertion in JTL')
        elif tool == "gatling":
            text = (out / f"{tag}.stdout").read_text()
            total, ok, ko = re.findall(r"> Global\s+\|\s+([\d,]+)\s+\|\s+([\d,]+)\s+\|\s+([\d,]+)", text)[-1]
            requests, errors, vus = int(total.replace(",", "")), int(ko.replace(",", "")), a.users
        else:
            events = [json.loads(line) for line in (out / f"{tag}.stdout").read_text().splitlines() if line.startswith("{")]
            summary = next(e for e in reversed(events) if e.get("type") == "summary")
            requests, errors = summary["requests"], summary["errors"]
            vus = max((e.get("users", 0) for e in events if e.get("type") == "tick"), default=a.users)
        # CPU per 1-second window, as cores in use (100% = one core).
        windows = []
        for i in range(2, len(samples)):
            j = max(k for k in range(i) if samples[i]["t"] - samples[k]["t"] >= 0.95) if any(samples[i]["t"] - samples[k]["t"] >= 0.95 for k in range(i)) else None
            if j is not None:
                windows.append((samples[i]["t"], (samples[i]["cpuSeconds"] - samples[j]["cpuSeconds"]) / (samples[i]["t"] - samples[j]["t"]) * 100))
        # The load phase: from the first second the server saw requests to the last.
        served_at = []
        previous = 0
        for sample in samples:
            if sample['served'] is not None:
                if sample['served'] > previous:
                    served_at.append(sample['t'])
                previous = sample['served']
        first, last = (min(served_at), max(served_at)) if served_at else (0, elapsed)
        load_cpu = [c for t, c in windows if first <= t <= last]
        load_rss = [s["rssMiB"] for s in samples if first <= s["t"] <= last]
        cpu = usage.ru_utime + usage.ru_stime
        # A fixed post-warmup window; the 26-second ramp distributes page phases.
        # Interpolate cumulative counters at the boundaries, rather than averaging
        # only sampled busy seconds or using a partial pacing cycle.
        steady_start,steady_end=first+a.steady_start,first+a.steady_start+a.steady_duration
        def at(key,t):
            points=[v for v in samples if v.get(key) is not None]
            for left,right in zip(points,points[1:]):
                if left['t'] <= t <= right['t']:
                    weight=(t-left['t'])/(right['t']-left['t'])
                    return left[key]+weight*(right[key]-left[key])
            return None
        c0,c1=at('cpuSeconds',steady_start),at('cpuSeconds',steady_end)
        r0,r1=at('served',steady_start),at('served',steady_end)
        s0,s1=at('serverCpuSeconds',steady_start),at('serverCpuSeconds',steady_end)
        steady_cpu=(c1-c0)/a.steady_duration*100 if c0 is not None and c1 is not None else None
        steady_rps=(r1-r0)/a.steady_duration if r0 is not None and r1 is not None else None
        steady_bins=[]
        for i in range(int(a.steady_duration/5)):
            t=steady_start+i*5
            x,y=at('served',t),at('served',t+5)
            if x is not None and y is not None:steady_bins.append((y-x)/5)
        client_connections = stats["connections"] - polls[0] - 1
        record = {
            "memoryBefore":memory_before,"memoryAfter":subprocess.check_output(["vm_stat"],text=True) if platform.system()=="Darwin" else None,
            "tool": tool, "tag": tag, "requests": requests, "served": served, "errors": errors, "maxUsers": vus,
            "rps": requests / a.seconds, "steadyRps":steady_rps,"steadyRps5s":steady_bins,"steadyRpsCycles":[(at("served",steady_start+(i+1)*26)-at("served",steady_start+i*26))/26 for i in range(int(a.steady_duration/26))] if c1 is not None else [],"steadyStart":steady_start,"steadyEnd":steady_end, "routeCounts":stats["counts"][:26],"peakConcurrentAssets":stats.get("peakConcurrentAssets",0),"auditedUsers":stats.get("auditedUsers",0),"auditErrors":stats["auditErrors"], "variantRequests":stats.get("variantRequests",0), "wallSeconds": elapsed, "cpuSeconds": cpu,
            "cpuMicrosecondsPerRequest": cpu / max(requests, 1) * 1e6,
            "avgCpuPercent": cpu / elapsed * 100,
            "steadyCpuPercent": steady_cpu,
            "steadyServerCpuPercent":(s1-s0)/a.steady_duration*100 if s0 is not None and s1 is not None else None,
            "avgCpuPercentDuringLoad": statistics.mean(load_cpu) if load_cpu else None,
            "peakCpuPercent": max((c for _, c in windows), default=None),
            "avgRssMiBDuringLoad": statistics.mean(load_rss) if load_rss else None,
            "peakRssMiB": usage.ru_maxrss / (1024 ** 2 if platform.system() == "Darwin" else 1024),
            "clientConnections": client_connections, "command": cmd,
            "httpVersion":a.http_version,"h2Requests":stats.get("h2Requests",0),"h1Requests":stats.get("h1Requests",0),"dataConnections":stats.get("dataConnections",0),
        }
        (out / f"{tag}-samples.json").write_text(json.dumps(samples))
        problems = []
        if a.http_version=="2" and (stats.get("h2Requests")!=served or stats.get("h1Requests")!=0):
            problems.append("HTTP/2 protocol audit failed")
        if a.http_version=="2" and stats.get("dataConnections")!=a.users:
            problems.append(f"{stats.get("dataConnections")} data connections, expected one per VU ({a.users})")
        if a.body_variants > 1 and stats["variantRequests"] != stats["counts"][0]+stats["counts"][3]:
            problems.append("variant fixture did not serve every large response")
        if stats["auditErrors"]:
            problems.append(f"{stats['auditErrors']} server script/gzip audit errors")
        if vus != a.users:
            problems.append(f"{vus} peak users, expected {a.users}")
        if not all(stats["counts"][:26]):
            problems.append("not every route was exercised")
        if a.seconds >= a.steady_start+a.steady_duration+3 and (steady_rps is None or not .95*a.users <= steady_rps <= 1.05*a.users):
            problems.append(f"cycle RPS {steady_rps} is outside 5% of {a.users}")
        if a.seconds >= a.steady_start+a.steady_duration+3 and any(not .95*a.users<=rate<=1.05*a.users for rate in record['steadyRpsCycles']):
            problems.append(f"unstable complete-cycle throughput: {record['steadyRpsCycles']}")
        if errors:
            problems.append(f"{errors} errors")
        if served != requests:
            problems.append(f"client counted {requests}, server {served}")
        if not a.users <= client_connections <= a.users*24:
            problems.append(f"{client_connections} client connections outside expected pooled range for {a.users} users")
        if stats.get('auditedUsers') != a.users:
            problems.append("script audit did not observe every user")
        if a.asset_delay_ms and stats.get('peakConcurrentAssets',0)<10:
            problems.append("fixture did not observe ten concurrent asset requests")
        rate_warnings=[v for v in problems if v.startswith(('cycle RPS','unstable complete-cycle throughput'))]
        record['loadWarnings']=rate_warnings
        if a.report_rate_misses:problems=[v for v in problems if v not in rate_warnings]
        record["problems"] = problems
        records.append(record)
        (out / "runs.json").write_text(json.dumps(records, indent=2))
        if problems:
            raise RuntimeError(f"Invalid run {tag}: {problems}")
        shown = ("tool", "tag", "requests", "errors", "rps", "avgCpuPercentDuringLoad", "peakCpuPercent", "avgRssMiBDuringLoad", "peakRssMiB", "clientConnections", "problems")
        print(json.dumps({k: (round(record[k], 1) if isinstance(record[k], float) else record[k]) for k in shown}), flush=True)

    try:
        for _ in range(100):
            if server.poll() is not None:
                raise RuntimeError("HTTPS mock exited; check server.log")
            try:
                control("/__stats")
                break
            except Exception:
                time.sleep(0.1)
        else:
            raise RuntimeError("HTTPS mock did not become ready")
        for repetition in range(a.repeats):
            order = tools[repetition % len(tools):] + tools[:repetition % len(tools)]
            for tool in order:
                run(tool, f"run-{repetition + 1}-{tool}")
                time.sleep(a.cooldown)  # Measured runs use 35 s to release macOS TIME_WAIT ports.
        keys = ("steadyRps", "steadyCpuPercent", "requests", "errors", "rps", "cpuSeconds", "cpuMicrosecondsPerRequest", "avgCpuPercent", "avgCpuPercentDuringLoad", "peakCpuPercent", "avgRssMiBDuringLoad", "peakRssMiB")
        median = {tool: {k: (statistics.median(values) if (values := [r[k] for r in records if r["tool"] == tool and r[k] is not None]) else None) for k in keys} for tool in tools}
        (out / "summary.json").write_text(json.dumps({"metadata": metadata, "median": median}, indent=2))
        print("COMPLETE " + json.dumps(median), flush=True)
    finally:
        server.terminate()
        server.wait(timeout=10)
        serverlog.close()


if __name__ == "__main__":
    main()
