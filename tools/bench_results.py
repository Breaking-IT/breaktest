"""Compare two bt binaries on the same local write, seal, read and archive workload."""

import argparse
import json
from math import isfinite
from pathlib import Path
from statistics import median
import tempfile
from time import perf_counter

from check_result_compatibility import create_project, invoke, results


def trial(binary, rows):
    with tempfile.TemporaryDirectory() as tmp:
        project = Path(tmp)
        create_project(project, f"""
    for (let i = 0; i < {rows}; i++) {{
      vu.sample('Page ' + (Math.floor(i / 100) % 10), i % 100 + 1, i % 100 !== 99);
    }}
""", duration="2m")
        measurements = {}

        def timed(name, fn, *args):
            start = perf_counter()
            value = fn(binary, *args)
            measurements[name] = (perf_counter() - start) * 1000
            return value

        timed("run_ms", invoke, "run", project, "--test", "load")
        root = project / "results"
        record, = results(binary, root, "list")
        if record["status"] != "finished":
            raise ValueError(f"{binary}: run ended with {record['status']}")
        run = record["id"]
        directory = root / run
        data = directory / "data"
        marker = json.loads((data / "bundle.json").read_text())
        measurements["bundle_bytes"] = sum(
            f.stat().st_size for f in data.rglob("*") if f.is_file()
        )
        stats = timed("show_ms", results, root, "show", run)
        (directory / "studio-dashboard-v1.zst").unlink(missing_ok=True)
        dashboard = timed("dashboard_ms", results, root, "dashboard", run)
        archive = project / "saved.btresult"
        timed("export_ms", invoke, "results", "export", run, archive, "--results-dir", root)
        measurements["archive_bytes"] = archive.stat().st_size
        restored = project / "restored"
        timed("import_ms", invoke, "results", "import", archive, "--results-dir", restored)
        if results(binary, restored, "list") != [record]:
            raise ValueError(f"{binary}: catalog changed after import")
        if results(binary, restored, "show", run) != stats:
            raise ValueError(f"{binary}: statistics changed after import")

        summary = dashboard["summary"]
        expected = {f"Page {i}": (rows // 10, rows // 1000, 50, 95) for i in range(10)}
        detail = {
            r["name"]: (r["count"], r["errors"], r["avg"], r["p95"])
            for r in stats["requests"]
        }
        chart = {
            r["name"]: (r["count"], r["errors"], r["avgMs"], r["p95Ms"])
            for r in summary["rows"] if r["kind"] == "custom"
        }
        if (
            len(stats["requests"]) != 10
            or detail != expected
            or chart != expected
            or summary["errors"] != rows // 100
        ):
            raise ValueError(f"{binary}: unexpected statistics {detail} or dashboard {chart}")
        return {
            "db_version": record.get("breaktestDbVersion"),
            "format": marker["format"],
            "metrics": measurements,
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--rows", type=int, default=500_000)
    parser.add_argument("--pairs", type=int, default=6)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--max-regression-pct", type=float)
    args = parser.parse_args()
    if args.rows <= 0 or args.rows % 20_000 or args.pairs < 1:
        parser.error("use a positive multiple of 20000 rows and at least one pair")
    limit = args.max_regression_pct
    if limit is not None and (not isfinite(limit) or limit < 0):
        parser.error("regression tolerance must be a nonnegative finite percentage")
    binaries = [args.previous.resolve(), args.candidate.resolve()]
    if binaries[0].samefile(binaries[1]):
        parser.error("supply two different builds")
    samples = {"previous": [], "candidate": []}
    builds = list(zip(samples, binaries))
    for pair in range(args.pairs + 1):
        for label, binary in (builds if pair % 2 else reversed(builds)):
            sample = trial(binary, args.rows)
            if pair:  # Discard one warmup of each build.
                samples[label].append(sample)

    if args.output:
        args.output.write_text(json.dumps({"rows": args.rows, **samples}, indent=2) + "\n")
    print(f"{'metric':16} {'previous':>12} {'candidate':>12} {'change':>9}")
    regressions = []
    for key in samples["previous"][0]["metrics"]:
        old, new = (median(s["metrics"][key] for s in group) for group in samples.values())
        delta = (new / old - 1) * 100
        print(f"{key:16} {old:12.2f} {new:12.2f} {delta:+8.1f}%")
        if limit is not None and delta > limit:
            regressions.append(key)
    for label, group in samples.items():
        rate = args.rows * 1000 / median(s["metrics"]["run_ms"] for s in group)
        print(f"{label} {group[0]['format']} {rate:,.0f} samples/s including startup and seal")
    if regressions:
        raise SystemExit("Regression limit exceeded for " + ", ".join(regressions))


if __name__ == "__main__":
    main()
