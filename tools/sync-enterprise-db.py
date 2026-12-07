#!/usr/bin/env python3
"""Refresh the embedded production service from a BreakTest Enterprise checkout."""

import hashlib
import tempfile
import argparse
import subprocess
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("checkout", type=Path)
parser.add_argument(
    "--revision",
    help="Update from a new committed Enterprise revision without the pinned overlay",
)
parser.add_argument(
    "--check",
    action="store_true",
    help="Verify the vendored output without publishing it",
)
args = parser.parse_args()
repo = args.checkout.expanduser().resolve()
crate = Path(__file__).resolve().parents[1] / "crates/bt-local-db"
record = (crate / "SOURCE").read_text().splitlines()
revision = subprocess.check_output(
    [
        "git",
        "-C",
        repo,
        "rev-parse",
        (args.revision or record[0].split()[-1]) + "^{commit}",
    ],
    text=True,
).strip()
pinned = revision == record[0].split()[-1]
with tempfile.TemporaryDirectory(dir=crate) as staging:
    stage = Path(staging)
    prefix = "breaktest-db/service/"
    service = stage / prefix
    files = subprocess.check_output(
        [
            "git",
            "-C",
            repo,
            "ls-tree",
            "-r",
            "--name-only",
            revision,
            prefix + "src",
            prefix + "Cargo.toml",
        ],
        text=True,
    )
    for name in files.splitlines():
        target = stage / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(
            subprocess.check_output(["git", "-C", repo, "show", revision + ":" + name])
        )
    overlay = crate / "enterprise-source.patch"
    if pinned and "Enterprise source overlay" in record:
        subprocess.run(
            ["patch", "-s", "-p1", "-i", str(overlay)], cwd=stage, check=True
        )
    dest = stage / "upstream"
    # Only expose the in-process entry point. All storage and finalization code is upstream.
    hooks = {
        "main.rs": "pub use engine::{Embedded, RequestTiming};",
        "engine/mod.rs": "pub use live::{Embedded, RequestTiming};",
        "engine/live/mod.rs": "pub use service::{Embedded, RequestTiming};",
        "engine/live/service.rs": 'include!("../../../embedded.rs");',
    }
    source = service / "src"
    assert all((source / name).is_file() for name in hooks)
    digest = hashlib.sha256()
    for path in sorted(source.rglob("*")):
        rel = path.relative_to(source)
        if not path.is_file() or "experiments" in rel.parts:
            continue
        output = dest / rel
        output.parent.mkdir(parents=True, exist_ok=True)
        data = path.read_bytes()
        relative_name = rel.as_posix()
        digest.update(relative_name.encode() + b"\0" + hashlib.sha256(data).digest())
        output.write_bytes(data)
        if relative_name in hooks:
            with output.open("a") as file:
                file.write("\n" + hooks[relative_name] + "\n")
    # Cargo unifies serde_json's preserve_order feature with the script engine. Enterprise
    # hashes sorted object keys. Normalize checkpoint payloads before hashing and writing.
    subprocess.run(
        ["patch", "-s", "-p1", "-i", str(crate / "checkpoint-order.patch")],
        cwd=dest,
        check=True,
    )
    subprocess.run(
        ["patch", "-s", "-p1", "-i", str(crate / "embedded-platform.patch")],
        cwd=dest,
        check=True,
    )
    subprocess.run(
        ["patch", "-s", "-p1", "-i", str(crate / "embedded-macos-memory.patch")],
        cwd=dest,
        check=True,
    )
    manifest = (service / "Cargo.toml").read_text()
    deps = manifest.split("[dependencies]\n")[1].split("\n[")[0]
    deps = "\n".join(
        line for line in deps.splitlines() if not line.startswith("parquet =")
    )
    # Enterprise pins its standalone build. This workspace pins the resolved
    # versions in Cargo.lock, allowing compatible updates across all crates.
    deps = deps.replace('"=', '"')
    (stage / "Cargo.toml").write_text(
        """[package]
name = "bt-local-db"
version.workspace = true
edition.workspace = true
publish = false
autobins = false

[lib]
path = "upstream/main.rs"
doctest = false

[lints.rust]
dead_code = "allow"
deprecated = "allow"
unexpected_cfgs = { level = "warn", check-cfg = ['cfg(feature, values("experiments", "histogram-bench"))'] }

# Vendored code: workspace `clippy -- -D warnings` must not fail on it.
[lints.clippy]
all = "allow"

[dependencies]
"""
        + deps
        + """

[target.'cfg(windows)'.dependencies]
windows-sys = { version = "0.61", features = ["Win32_Foundation", "Win32_Storage_FileSystem", "Win32_System_Threading", "Win32_System_ProcessStatus", "Win32_System_SystemInformation", "Win32_Security"] }

"""
        + '[dev-dependencies]\nserde_json = { version = "1", features = ["preserve_order"] }\n'
    )
    marker = f"Enterprise checkout {revision}\nProduction src tree SHA-256 {digest.hexdigest()}\n"
    if pinned:
        if marker.splitlines()[1] != record[1]:
            raise SystemExit("Pinned Enterprise source digest mismatch")
        if "Enterprise source overlay" in record:
            marker += "Enterprise source overlay\n"
    generated = hashlib.sha256()
    for path in [stage / "Cargo.toml", *sorted(dest.rglob("*"))]:
        if path.is_file():
            name = path.relative_to(stage).as_posix()
            generated.update(
                name.encode() + b"\0" + hashlib.sha256(path.read_bytes()).digest()
            )
    marker += f"Vendored tree SHA-256 {generated.hexdigest()}\n"
    (stage / "SOURCE").write_text(marker)

    def equal(a, b):
        if a.is_dir() and b.is_dir():
            children = sorted(child.name for child in a.iterdir())
            return children == sorted(child.name for child in b.iterdir()) and all(
                equal(a / name, b / name) for name in children
            )
        return a.is_file() and b.is_file() and a.read_bytes() == b.read_bytes()

    outputs = [
        name
        for name in ["upstream", "Cargo.toml", "SOURCE"]
        if not equal(stage / name, crate / name)
    ]
    if args.check and outputs:
        raise SystemExit("Vendored outputs differ: " + ", ".join(outputs))
    moved = []
    try:
        for name in outputs:
            (crate / name).rename(stage / ("old-" + name))
            moved.append(name)
            (stage / name).rename(crate / name)
    except OSError:
        for name in reversed(moved):
            if (crate / name).exists():
                (crate / name).rename(stage / ("failed-" + name))
            (stage / ("old-" + name)).rename(crate / name)
        raise
