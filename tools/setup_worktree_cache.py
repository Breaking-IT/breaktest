"""Install BreakTest's local Cargo cache settings for this clone and its worktrees."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import NamedTemporaryFile


def git(*args):
    return subprocess.check_output(["git", *args])


# Git runs post-checkout from the worktree root, including after "git worktree add".
# Keep the hook in the common Git directory so it also works on older branches.
HOOK = """#!/bin/sh
# BreakTest worktree Cargo cache
set -eu
[ "$3" = 1 ] || exit 0
config=.cargo/config.toml
for path in .cargo .cargo/config "$config"; do
    [ ! -L "$path" ] || exit 0
done
[ ! -e .cargo/config ] && [ ! -e "$config" ] || exit 0
common=$(git rev-parse --path-format=absolute --git-common-dir)
mkdir -p .cargo
cp -n "$common/breaktest-cache/config.toml" "$config"
"""


def git_path(*args):
    return Path(os.fsdecode(git("rev-parse", "--path-format=absolute", *args)).rstrip("\n"))


def main():
    common = git_path("--git-common-dir")
    hooks = git_path("--git-path", "hooks")
    if hooks.resolve() != (common / "hooks").resolve():
        sys.exit("This clone has a custom hooks directory. Keep its existing post-checkout hook.")
    hook = hooks / "post-checkout"
    if hook.is_symlink() or (hook.exists() and hook.read_bytes() != HOOK.encode()):
        sys.exit(f"An existing hook needs to be composed with the cache setup: {hook}")

    sccache = shutil.which("sccache")
    if sccache is None:
        sys.exit("Install sccache and rerun this setup.")
    cache = common / "breaktest-cache"
    subprocess.run(
        ["cargo", "install", "--locked", "--version", "=0.1.2", "--root", cache, "cargo-autoprune"],
        check=True,
    )
    config = cache / "config.toml"
    settings = (
        "[build]\n"
        f"rustc-wrapper = {json.dumps(str(cache / 'bin/cargo-autoprune'), ensure_ascii=False)}\n"
        "incremental = false\n\n"
        "[env]\n"
        f"CARGO_AUTOPRUNE_WRAPPER = {json.dumps(sccache, ensure_ascii=False)}\n"
        'CARGO_AUTOPRUNE_MAX_SIZE = "12G"\n'
    )
    # Builds in other worktrees may read this file while the installer is rerun.
    with NamedTemporaryFile(mode="w", dir=cache, delete=False) as tmp:
        tmp.write(settings)
    os.replace(tmp.name, config)

    # This file is machine-local and can also be generated on historical branches.
    exclude = common / "info/exclude"
    exclude.parent.mkdir(exist_ok=True)
    rule = "/.cargo/config.toml"
    with exclude.open("a+") as stream:
        stream.seek(0)
        if rule not in stream.read().splitlines():
            stream.write(f"\n# Local BreakTest worktree cache configuration\n{rule}\n")

    hooks.mkdir(exist_ok=True)
    if not hook.exists():
        with hook.open("x") as stream:
            stream.write(HOOK)
    hook.chmod(0o755)
    for field in git("worktree", "list", "--porcelain", "-z").split(b"\0"):
        if field.startswith(b"worktree "):
            root = Path(os.fsdecode(field[len(b"worktree "):]))
            if (root / ".git").exists():
                subprocess.run([hook, "", "", "1"], cwd=root, check=True)
                local = root / ".cargo/config.toml"
                if not local.is_file() or local.read_bytes() != settings.encode():
                    print(f"Kept existing Cargo configuration in {root}")
    print(f"Worktree cache configured for {common}")


if __name__ == "__main__":
    main()
