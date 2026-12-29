"""Cross-read CLI catalogs, sealed bundles and .btresult archives on disposable data."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def invoke(binary, *args, legacy_columns=False):
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith(("BT_DB_", "BREAKTEST_DB_"))
    }
    if legacy_columns:
        env["BT_DB_COMPACT_REQUEST_COLUMNS"] = "0"
    try:
        return subprocess.check_output([binary, *args], env=env, text=True, stderr=subprocess.PIPE)
    except subprocess.CalledProcessError as error:
        sys.stderr.write(error.stderr)
        raise


def results(binary, root, *args):
    return json.loads(
        invoke(binary, "--format", "json", "results", *args, "--results-dir", root)
    )


def inventory(directory):
    return {
        str(p.relative_to(directory)): hashlib.sha256(p.read_bytes()).digest()
        for p in directory.rglob("*")
        if p.is_file()
    }


def create_project(project, body, *, duration="10s"):
    (project / "flows").mkdir()
    config = project / "breaktest.config.ts"
    config.write_text("""import { defineProject } from 'breaktest';
import main from './flows/main';
export default defineProject({
  name: 'Stored results',
  profiles: { local: { http: { baseUrl: 'http://localhost' } } },
  tests: { load: { duration: '%s', profile: 'local', flows: [{ flow: main, loops: 1 }] } },
});
""" % duration)
    (project / "flows/main.ts").write_text("""import { flow } from 'breaktest';
export default flow({ name: 'main' }, async (vu) => {
  await vu.transaction('Visit', async () => {
""" + body + """
  });
});
""")


def write_run(writer, project, *, legacy_columns=False, tagged=False):
    phone = ", {tags: {device: 'phone'}}" if tagged else ""
    desktop = ", {tags: {device: 'desktop'}}" if tagged else ""
    create_project(project, f"""
    vu.sample('Page', 10{phone});
    vu.sample('Page', 20{desktop});
    vu.sample('Page', 900, false);
""")
    invoke(
        writer, "run", project, "--test", "load", "--run-name", "Compatibility",
        legacy_columns=legacy_columns,
    )
    root = project / "results"
    (record,) = results(writer, root, "list")
    return root, record


# Summary fields that breaktest 0.3.0 does not show. Everything else must match exactly.
ADDED_SUMMARY_FIELDS = {"droppedArrivals", "interrupted", "runMetadata", "scenario", "scriptErrors"}


def assert_same_dashboard(written, read):
    """Allow an added field only where the other version does not know it."""
    missing = ADDED_SUMMARY_FIELDS & (written["summary"].keys() ^ read["summary"].keys())
    known = [
        {**d, "summary": {k: v for k, v in d["summary"].items() if k not in missing}}
        for d in (written, read)
    ]
    assert known[0] == known[1]


def exercise(writer, reader, project, *, legacy_columns=False, tagged=False):
    root, record = write_run(writer, project, legacy_columns=legacy_columns, tagged=tagged)
    run = record["id"]
    directory = root / run / "data"
    before = inventory(directory)
    assert "bundle.json" in before
    marker = json.loads((directory / "bundle.json").read_text())
    if tagged:
        assert record["breaktestDbVersion"]
    if legacy_columns or record.get("breaktestDbVersion") in ("0.5.1", "0.5.2", "0.5.3", "0.6.0"):
        assert marker["format"] == "breaktest-run-bundle-v2"
    elif record.get("breaktestDbVersion") == "0.5.0":
        assert marker["format"] == "breaktest-run-bundle-v4"
    expected = results(writer, root, "show", run)
    assert expected["requests"][0]["p95"] == 19.5
    assert expected["requests"][0]["errors"] == 1
    dashboard = results(writer, root, "dashboard", run)
    if tagged:
        breakdown = dashboard["summary"]["tagBreakdown"]
        assert breakdown["cardinality"] == {"device": 2}
        assert {tuple(row) for row in breakdown["sets"]} == {(None,), ("desktop",), ("phone",)}
    archive = project / "saved.btresult"
    invoke(writer, "results", "export", run, archive, "--results-dir", root)
    restored = project / "restored"
    invoke(reader, "results", "import", archive, "--results-dir", restored)
    for store in (root, restored):
        assert results(reader, store, "list") == [record]
        assert results(reader, store, "show", run) == expected
        assert_same_dashboard(dashboard, results(reader, store, "dashboard", run))
        # Reconstruct from the bundle even when both binaries accept the cache.
        (store / run / "studio-dashboard-v1.zst").unlink(missing_ok=True)
        assert_same_dashboard(dashboard, results(reader, store, "dashboard", run))
    assert inventory(directory) == before
    print(f"{writer} -> {reader} ({marker['format']}, tagged={tagged}): catalog, statistics, dashboard and archive passed")
    return record.get("breaktestDbVersion")


def check_server(cli):
    # Build the standalone server from the same locked crate as the embedded DB.
    host = next(
        line.split()[1]
        for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
        if line.startswith("host:")
    )
    metadata = json.loads(
        subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--locked",
                "--format-version",
                "1",
                "--filter-platform",
                host,
            ]
        )
    )
    (db,) = [p for p in metadata["packages"] if p["name"] == "breaktest-db"]
    manifest = Path(db["manifest_path"])
    # Standalone builds use the DB manifest as a workspace root. Two Git
    # revisions can share a package name/version and stale build artifacts.
    source = hashlib.sha256(db["id"].encode()).hexdigest()[:16]
    target = Path(metadata["target_directory"]) / "db-test-server" / source
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--manifest-path",
            manifest,
            "--target-dir",
            target,
            "--bin",
            "breaktest-db",
        ],
        check=True,
    )
    server = target / "debug/breaktest-db"
    with tempfile.TemporaryDirectory() as checkout:
        # Git dependencies already include the fixtures at the pinned revision.
        fixtures = manifest.parent / "tools"
        if not (fixtures / "roundtrip.py").is_file():
            # The published crate omits the Python fixtures. Fetch their exact source
            # revision from Cargo's packaged metadata, independently of the branch tip.
            revision = json.loads((manifest.parent / ".cargo_vcs_info.json").read_text())[
                "git"
            ]["sha1"]
            subprocess.run(["git", "init", "-q", checkout], check=True)
            subprocess.run(
                [
                    "git",
                    "fetch",
                    "--depth=1",
                    "https://github.com/Breaking-IT/breaktest-db.git",
                    revision,
                ],
                cwd=checkout,
                check=True,
            )
            subprocess.run(
                ["git", "checkout", revision, "--", "tools"], cwd=checkout, check=True
            )
            fixtures = Path(checkout) / "tools"
        sys.path.insert(0, str(fixtures))
        try:
            import roundtrip
        finally:
            sys.path.pop(0)

    with tempfile.TemporaryDirectory() as tmp:
        root, record = write_run(cli, Path(tmp))
        assert record["breaktestDbVersion"] == db["version"]
        run = record["id"]
        store = Path(tmp) / "server"
        shutil.copytree(root / run / "data", store / run)
        with roundtrip.serve(server, store) as post:
            query = f"/runs/{run}/query"
            totals = post(query, {"table": "summary_bounds"})
            assert (totals["total_requests"], totals["total_errors"]) == (3, 1), totals
            timings = post(query, {"table": "pooled_timings"})["requests"]
            assert timings["avg"] == 15 and timings["percentiles"][3] == 19.5, timings

    with tempfile.TemporaryDirectory() as tmp:
        store = Path(tmp)
        with roundtrip.serve(server, store) as post:
            roundtrip.populate(post)
            roundtrip.read(post, True)
        run = roundtrip.RUN.split("/")[-1]
        stats = results(cli, store, "show", run)["run"]["totals"]["requests"]
        assert (stats["count"], stats["avg"], stats["p95"]) == (100, 109, 1000), stats
        assert results(cli, store, "dashboard", run)["summary"]["requests"] == 100
    print(f"{cli} <-> {server}: sealed runs passed")
    return server


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit(
            "Run without Python optimization so compatibility assertions are enabled"
        )
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate")
    parser.add_argument(
        "--previous", help="previous CLI to cross-check archives and rollback"
    )
    parser.add_argument(
        "--legacy-columns", action="store_true",
        help="exercise the deprecated column setting on the rollback fixture",
    )
    parser.add_argument(
        "--server",
        action="store_true",
        help="build and cross-check the pinned DB server",
    )
    parser.add_argument(
        "--server-path-file",
        type=Path,
        help="save the tested server path for the writer test",
    )
    args = parser.parse_args()
    if not args.previous and not args.server:
        parser.error("specify --previous or --server or both")
    if args.server_path_file and not args.server:
        parser.error("--server-path-file requires --server")
    if args.legacy_columns and not args.previous:
        parser.error("--legacy-columns requires --previous")
    # Exercise the new default layout independently of rollback settings.
    with tempfile.TemporaryDirectory() as tmp:
        exercise(args.candidate, args.candidate, Path(tmp), tagged=True)
    if args.previous:
        with tempfile.TemporaryDirectory() as tmp:
            previous_db = exercise(args.previous, args.candidate, Path(tmp))
        with tempfile.TemporaryDirectory() as tmp:
            exercise(args.candidate, args.previous, Path(tmp), legacy_columns=args.legacy_columns)
        if previous_db in ("0.5.0", "0.5.1", "0.5.2", "0.5.3"):
            for writer, reader in [(args.previous, args.candidate), (args.candidate, args.previous)]:
                with tempfile.TemporaryDirectory() as tmp:
                    exercise(writer, reader, Path(tmp), tagged=True)
    if args.server:
        server = check_server(args.candidate)
        if args.server_path_file:
            args.server_path_file.write_text(str(server))
