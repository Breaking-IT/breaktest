#!/usr/bin/env python3
"""The import scoreboard: runs `bt import-jmx` and `bt check` over a directory of JMX files
and adds up what was converted.

    cargo build --release -p bt-cli
    python3 tools/corpus.py ~/jmeter                       # print the scoreboard
    python3 tools/corpus.py ~/jmeter --out docs/corpus-scoreboard.md
    python3 tools/corpus.py ~/jmeter --failures 20         # also list files that fail, to work on

The output holds counts only: no file names, no project content, so it can be committed. The
corpus itself usually holds recorded data and credentials and stays where it is; converted
projects go to a temporary folder that is removed at the end. `--failures` prints file names to
the terminal and is not written to `--out`.
"""
import argparse, collections, concurrent.futures, datetime, json, os, pathlib, shutil, subprocess, sys, tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
SKIP = {"node_modules", ".git", "lib", "bin", "docs", "printable_docs", "licenses", "extras", "backups"}
COLUMNS = ["converted", "review", "pending", "unsupported", "ignored", "disabled"]


def find(directory):
    for folder, names, files in os.walk(directory):
        names[:] = [n for n in names if n not in SKIP]
        for name in files:
            if name.endswith(".jmx"):
                yield pathlib.Path(folder) / name


def one(bt, source, work, index):
    out = pathlib.Path(work) / str(index)
    run = subprocess.run([bt, "import-jmx", str(source), "--out", str(out), "--report"], capture_output=True, text=True)
    if run.returncode != 0:
        return {"source": str(source), "error": (run.stderr.strip().splitlines() or ["failed"])[-1][:200]}
    report = json.loads(run.stdout)
    check = subprocess.run([bt, "check", str(out), "--format", "json"], capture_output=True, text=True)
    try:
        diagnostics = json.loads(check.stdout)["diagnostics"]
    except (ValueError, KeyError):
        diagnostics = [{"severity": "error", "code": "check-crashed", "message": check.stderr.strip()[-200:]}]
    shutil.rmtree(out, ignore_errors=True)
    return {"source": str(source), "report": report, "errors": [d for d in diagnostics if d["severity"] == "error"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("directory", type=pathlib.Path)
    parser.add_argument("--bt", default=str(ROOT / "target/release/bt"))
    parser.add_argument("--out", type=pathlib.Path, help="write the scoreboard to this Markdown file")
    parser.add_argument("--failures", type=int, default=0, help="print this many file names per kind of failure")
    parser.add_argument("--limit", type=int, help="only the first N files")
    args = parser.parse_args()
    if not pathlib.Path(args.bt).exists():
        raise SystemExit(f"{args.bt} is missing; build it with: cargo build --release -p bt-cli")

    sources = sorted(find(args.directory.expanduser()))[: args.limit]
    work = tempfile.mkdtemp(prefix="bt-corpus-")
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=os.cpu_count()) as pool:
            results = list(pool.map(lambda pair: one(args.bt, pair[1], work, pair[0]), enumerate(sources)))
    finally:
        shutil.rmtree(work, ignore_errors=True)

    elements = collections.defaultdict(lambda: collections.Counter())
    element_files = collections.Counter()
    packages = {}
    functions, function_files = collections.Counter(), collections.Counter()
    error_codes, error_files = collections.Counter(), collections.Counter()
    scripts, unique_scripts = 0, set()
    failed, clean, complete, requests = [], [], [], 0
    by_code = collections.defaultdict(list)
    for result in results:
        if "error" in result:
            failed.append(result)
            continue
        report = result["report"]
        requests += report["requests"]
        for name, tally in report["elements"].items():
            element_files[name] += 1
            for column in COLUMNS:
                elements[name][column] += tally[column]
            if tally.get("package"):
                packages[name] = tally["package"]
        seen = set()
        for name, count in report["functions"].items():
            # Loop index variables carry the loop's name, which belongs to the plan's author.
            if name.startswith("__jm__"):
                name = "__jm__<loop>__idx"
            functions[name] += count
            seen.add(name)
        for name in seen:
            function_files[name] += 1
        for script in report["scripts"]:
            scripts += script["uses"]
            unique_scripts.add(script["hash"])
        codes = {e["code"] for e in result["errors"]}
        for code in codes:
            error_files[code] += 1
            by_code[code].append(result["source"])
        for error in result["errors"]:
            error_codes[error["code"]] += 1
        if not result["errors"]:
            clean.append(result)
            waiting = sum(t["pending"] + t["unsupported"] + t["review"] for t in report["elements"].values())
            if waiting == 0 and not report["functions"]:
                complete.append(result)

    total = len(results)
    imported = total - len(failed)
    pct = lambda n, of: f"{100 * n / of:.0f}%" if of else "-"
    lines = [
        "# Import scoreboard",
        "",
        f"`tools/corpus.py` on {datetime.date.today().isoformat()}: {total} JMX files, {requests} requests written.",
        "",
        "| Files | Count | Share |",
        "|---|---:|---:|",
        f"| Read and converted | {imported} | {pct(imported, total)} |",
        f"| Result passes `bt check` | {len(clean)} | {pct(len(clean), total)} |",
        f"| Nothing left to review, convert or translate | {len(complete)} | {pct(len(complete), total)} |",
        f"| Could not be read | {len(failed)} | {pct(len(failed), total)} |",
        "",
        f"Scripts to translate: {scripts} uses of {len(unique_scripts)} different scripts.",
        "",
        "## Elements",
        "",
        "Converted: written to the project. Review: written, with a note. Pending: waits for the work package named. Unsupported: outside the engine. Ignored: has no meaning in a project.",
        "",
        "| Element | Files | Converted | Review | Pending | Unsupported | Ignored | Disabled | Package |",
        "|---|---:|---:|---:|---:|---:|---:|---:|---|",
    ]
    for name in sorted(elements, key=lambda n: -element_files[n]):
        tally = elements[name]
        lines.append(f"| {name} | {element_files[name]} | " + " | ".join(str(tally[c]) for c in COLUMNS) + f" | {packages.get(name, '')} |")
    lines += ["", "## JMeter functions left in project text", "", "| Function | Files | Uses |", "|---|---:|---:|"]
    lines += [f"| `{name}` | {function_files[name]} | {count} |" for name, count in functions.most_common()]
    lines += ["", "## `bt check` errors in converted projects", "", "| Code | Files | Errors |", "|---|---:|---:|"]
    lines += [f"| `{code}` | {error_files[code]} | {count} |" for code, count in error_codes.most_common()]
    reasons = collections.Counter(result["error"].split(":")[0][:80] for result in failed)
    if reasons:
        lines += ["", "## Files that could not be read", "", "| Reason | Files |", "|---|---:|"]
        lines += [f"| {reason} | {count} |" for reason, count in reasons.most_common()]
    text = "\n".join(lines) + "\n"
    print(text)
    if args.out:
        args.out.write_text(text)
        print(f"written: {args.out}", file=sys.stderr)
    if args.failures:
        for result in failed[: args.failures]:
            print(f"UNREADABLE {result['source']}: {result['error']}", file=sys.stderr)
        for code, files in by_code.items():
            for source in files[: args.failures]:
                print(f"CHECK {code} {source}", file=sys.stderr)


if __name__ == "__main__":
    main()
