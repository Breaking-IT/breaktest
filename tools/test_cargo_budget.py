"""Exercise cargo_budget.py (report, enforce, heal) against a disposable clone and worktrees."""

import contextlib
import fcntl
import io
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cargo_budget  # noqa: E402

MIB = 1 << 20
TOOL = Path(cargo_budget.__file__).resolve()
EVICTABLE_DIRS = ("deps", "build", ".fingerprint", "incremental", "examples")


class BudgetTestCase(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.tmp = Path(directory.name).resolve()
        self.home = self.tmp / "home"
        self.home.mkdir()
        self.sccache = self.tmp / "sccache"
        self.xwin = self.tmp / "xwin"
        self.sccache.mkdir()
        self.xwin.mkdir()
        self.env = dict(
            os.environ, HOME=str(self.home), XDG_CONFIG_HOME=str(self.home / ".config"),
            GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
            GIT_AUTHOR_NAME="Test", GIT_AUTHOR_EMAIL="test@example.invalid",
            GIT_COMMITTER_NAME="Test", GIT_COMMITTER_EMAIL="test@example.invalid",
        )
        self.env = {k: v for k, v in self.env.items() if k != "CARGO_HOME"}
        patches = [
            mock.patch.dict(os.environ, {
                "HOME": str(self.home), "SCCACHE_DIR": str(self.sccache),
                "XWIN_CACHE_DIR": str(self.xwin), "CARGO_HOME": str(self.home / ".cargo"),
            }),
            mock.patch.object(cargo_budget, "GIT_ENV", self.env),
            # Listing every process with lsof is slow and depends on the host; the test that
            # needs the real thing removes this patch again.
            mock.patch.object(cargo_budget, "running_executables", return_value=set()),
        ]
        for patch in patches:
            patch.start()
            self.addCleanup(patch.stop)

        self.repo = self.tmp / "repo"
        self.repo.mkdir()
        self.common = self.repo / ".git"
        self.git("init", "-q")
        (self.repo / "src").mkdir()
        (self.repo / "src/lib.rs").write_text("pub fn one() {}\n")
        self.git("add", "src/lib.rs")
        self.git("commit", "-qm", "initial")

    def git(self, *args, cwd=None):
        return subprocess.run(["git", *args], cwd=cwd or self.repo, env=self.env, check=True,
                              capture_output=True, text=True).stdout.strip()

    def add_worktree(self, name, *git_options, parent=None):
        path = (parent or self.tmp / "wt") / name
        path.parent.mkdir(parents=True, exist_ok=True)
        self.git(*git_options, "worktree", "add", "-q", "--detach", str(path))
        return path

    def profile(self, root, rel, mb=3, files=("deps/lib.rlib",)):
        """A Cargo profile directory with `mb` MiB in each of the given files plus small siblings."""
        path = root / "target" / rel
        for name in files:
            self.blob(path / name, mb)
        for name in (".fingerprint/f/dep-lib", "build/b/out", "incremental/i/s", "examples/e"):
            self.blob(path / name, 0)
        return path

    @staticmethod
    def blob(path, mb):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"\x01" * (mb * MIB + 17))

    def age(self, root, hours):
        """Make the target tree and the worktree's Git activity look `hours` old."""
        then = time.time() - hours * 3600
        for base, dirs, files in os.walk(root / "target"):
            for name in (*dirs, *files):
                os.utime(os.path.join(base, name), (then, then), follow_symlinks=False)
        os.utime(root / "target", (then, then))
        gitdir = Path(self.git("rev-parse", "--absolute-git-dir", cwd=root))
        for name in ("index", "HEAD", "logs/HEAD"):
            if (gitdir / name).exists():
                os.utime(gitdir / name, (then, then))

    def run_tool(self, command, *extra, budget=None, min_idle="1"):
        args = ["--common", str(self.common), command, "--min-idle", min_idle]
        if budget is not None:
            args += ["--budget", budget]
        buffer = io.StringIO()
        with contextlib.redirect_stdout(buffer):
            cargo_budget.main([*args, *extra])
        return buffer.getvalue()

    @staticmethod
    def listing(root):
        return sorted(str(p.relative_to(root)) for p in root.rglob("*")
                      if "breaktest-cache" not in p.parts)

    def evictable_present(self, profile):
        return [n for n in EVICTABLE_DIRS if (profile / n).exists()]


class EvictionTest(BudgetTestCase):
    def test_report_is_a_dry_run_and_enforce_removes_only_intermediates(self):
        debug = self.profile(self.repo, "debug", files=("deps/bt-abc123", "deps/libx.rlib"))
        os.link(debug / "deps/bt-abc123", debug / "bt")  # Cargo uplifts the binary as a hard link
        self.blob(debug / "bt.d", 0)
        release = self.profile(self.repo, "release")
        self.blob(release / "bundle/app.bin", 1)
        self.blob(self.repo / "target/installer/setup.exe", 1)
        self.blob(self.repo / "target/CACHEDIR.TAG", 0)
        (self.repo / "src/lib.rs").write_text("pub fn one() {}\npub fn edited() {}\n")
        self.age(self.repo, 48)
        before = self.listing(self.repo)

        text = self.run_tool("report", budget="1M")
        self.assertRegex(text, r"debug: EVICT")
        self.assertRegex(text, r"release: EVICT")
        self.assertEqual(self.listing(self.repo), before)

        text = self.run_tool("enforce", budget="1M")
        self.assertIn("Removed", text)
        for profile in (debug, release):
            self.assertEqual(self.evictable_present(profile), [])
        self.assertEqual((debug / "bt").stat().st_size, 3 * MIB + 17)  # data outlives deps' link
        self.assertTrue((debug / "bt.d").is_file())
        self.assertTrue((release / "bundle/app.bin").is_file())
        self.assertTrue((self.repo / "target/installer/setup.exe").is_file())
        self.assertTrue((self.repo / "target/CACHEDIR.TAG").is_file())
        self.assertEqual((self.repo / "src/lib.rs").read_text(), "pub fn one() {}\npub fn edited() {}\n")
        self.assertEqual(self.git("ls-files"), "src/lib.rs")

    def test_hard_linked_binary_is_not_freeable(self):
        debug = self.profile(self.repo, "debug", files=("deps/bt-abc123", "deps/libx.rlib"))
        control = self.profile(self.repo, "release", files=("deps/bt-abc123", "deps/libx.rlib"))
        os.link(debug / "deps/bt-abc123", debug / "bt")
        [tree] = [t for t in cargo_budget.worktrees(self.common.resolve()) if t.root == self.repo]
        cargo_budget.measure(tree)
        freeable = {p.name: p.freeable for p in tree.profiles}
        self.assertTrue(3 * MIB <= freeable["debug"] < 3 * MIB + (1 << 18), freeable)
        self.assertTrue(6 * MIB <= freeable["release"] < 6 * MIB + (1 << 18), freeable)
        self.assertTrue(control.is_dir())

    def test_oldest_goes_first_and_enforcement_stops_when_it_fits(self):
        oldest = self.profile(self.repo, "debug", mb=4)
        middle = self.profile(self.repo, "release", mb=4)
        newest = self.profile(self.repo, "x86_64-pc-windows-msvc/release", mb=4)
        self.age(self.repo, 100)
        for profile, hours in ((middle, 50), (newest, 10)):
            self._age_profile(profile, hours)

        text = self.run_tool("report", budget="9M")
        self.assertRegex(text, r"debug: EVICT")
        self.assertNotRegex(text, r"release: EVICT")
        self.assertEqual(len(self.evictable_present(newest)), 5)

        self.run_tool("enforce", budget="9M")
        self.assertEqual(self.evictable_present(oldest), [])
        self.assertEqual(len(self.evictable_present(middle)), 5)
        self.assertEqual(len(self.evictable_present(newest)), 5)

        self.run_tool("enforce", budget="5M")
        self.assertEqual(self.evictable_present(middle), [])
        self.assertEqual(len(self.evictable_present(newest)), 5)

    def _age_profile(self, profile, hours):
        then = time.time() - hours * 3600
        for base, dirs, files in os.walk(profile):
            for name in (*dirs, *files):
                os.utime(os.path.join(base, name), (then, then), follow_symlinks=False)
        os.utime(profile, (then, then))

    def test_budget_off_and_within_budget_remove_nothing(self):
        debug = self.profile(self.repo, "debug")
        self.age(self.repo, 48)
        before = self.listing(self.repo)
        self.assertIn("no budget", self.run_tool("report", budget="off"))
        self.run_tool("enforce", budget="off")
        self.run_tool("enforce", budget="1G")
        self.assertEqual(self.listing(self.repo), before)
        self.assertEqual(len(self.evictable_present(debug)), 5)


class SkipTest(BudgetTestCase):
    def test_profile_with_a_held_cargo_lock_is_skipped(self):
        locked = self.profile(self.repo, "debug")
        free = self.profile(self.repo, "release")
        self.blob(locked / ".cargo-build-lock", 0)
        self.age(self.repo, 48)
        with open(locked / ".cargo-build-lock") as held:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.assertRegex(self.run_tool("report", budget="1M"), r"debug: keep: building now")
            self.run_tool("enforce", budget="1M")
            self.assertEqual(len(self.evictable_present(locked)), 5)
            self.assertEqual(self.evictable_present(free), [])
        self.run_tool("enforce", budget="1M")
        self.assertEqual(self.evictable_present(locked), [])

    def test_recently_used_profile_is_skipped(self):
        fresh = self.profile(self.repo, "debug")
        stale = self.profile(self.repo, "release")
        self.age(self.repo, 48)
        self._age_profile_fresh(fresh)
        text = self.run_tool("report", budget="1M")
        self.assertRegex(text, r"debug: keep: used")
        self.run_tool("enforce", budget="1M")
        self.assertEqual(len(self.evictable_present(fresh)), 5)
        self.assertEqual(self.evictable_present(stale), [])

    def _age_profile_fresh(self, profile):
        now = time.time()
        os.utime(profile / "deps", (now, now))

    def test_recent_git_activity_protects_the_whole_worktree(self):
        profile = self.profile(self.repo, "debug")
        self.age(self.repo, 48)
        now = time.time()
        os.utime(self.common / "index", (now, now))
        self.assertRegex(self.run_tool("report", budget="1M"), r"debug: keep: used")
        self.run_tool("enforce", budget="1M")
        self.assertEqual(len(self.evictable_present(profile)), 5)

    def test_cargo_keep_in_worktree_config_keeps_that_worktree(self):
        self.git("config", "extensions.worktreeConfig", "true")
        kept = self.add_worktree("kept")
        other = self.add_worktree("other")
        self.git("config", "--worktree", "breaktest.cargoKeep", "true", cwd=kept)
        profiles = {w: self.profile(w, "debug") for w in (kept, other)}
        for worktree in profiles:
            self.age(worktree, 48)
        text = self.run_tool("report", budget="1M")
        self.assertRegex(text, r"debug: keep: kept")
        self.run_tool("enforce", budget="1M")
        self.assertEqual(len(self.evictable_present(profiles[kept])), 5)
        self.assertEqual(self.evictable_present(profiles[other]), [])

    def test_profile_with_a_running_binary_is_skipped(self):
        busy = self.profile(self.repo, "debug")
        idle = self.profile(self.repo, "release")
        exe = busy / "deps/sleeper"
        shutil.copy("/bin/sleep", exe)
        if sys.platform == "darwin":  # a copied system binary is killed until it is re-signed
            subprocess.run(["codesign", "--force", "-s", "-", str(exe)], check=True, capture_output=True)
        self.age(self.repo, 48)
        # Use the real process listing for this one test.
        patcher = mock.patch.object(cargo_budget, "running_executables", _real_running_executables)
        patcher.start()
        self.addCleanup(patcher.stop)
        process = subprocess.Popen([str(exe), "60"])
        self.addCleanup(process.wait)
        self.addCleanup(process.kill)
        deadline = time.time() + 10
        while str(exe) not in cargo_budget.running_executables() and time.time() < deadline:
            time.sleep(0.1)
        self.assertIn(str(exe), cargo_budget.running_executables())

        self.assertRegex(self.run_tool("report", budget="1M"), r"debug: keep: in use by a running process \(sleeper\)")
        self.run_tool("enforce", budget="1M")
        self.assertEqual(len(self.evictable_present(busy)), 5)
        self.assertEqual(self.evictable_present(idle), [])


    def test_profile_built_after_planning_is_not_evicted(self):
        profile = self.profile(self.repo, "debug")
        self.age(self.repo, 48)
        real_plan = cargo_budget.plan

        def plan_then_build(*args):
            result = real_plan(*args)
            self._age_profile_fresh(profile)  # a build touched it after the decision
            return result

        with mock.patch.object(cargo_budget, "plan", plan_then_build):
            self.assertIn("Skipped", self.run_tool("enforce", budget="1M"))
        self.assertEqual(len(self.evictable_present(profile)), 5)

    def test_profile_that_started_running_after_planning_is_not_evicted(self):
        profile = self.profile(self.repo, "debug")
        self.age(self.repo, 48)
        calls = []

        def running():
            calls.append(1)
            return set() if len(calls) == 1 else {str(profile / "deps/x")}

        with mock.patch.object(cargo_budget, "running_executables", running):
            self.assertIn("Skipped", self.run_tool("enforce", budget="1M"))
        self.assertEqual(len(self.evictable_present(profile)), 5)

    def test_malformed_cargo_keep_fails_closed(self):
        profile = self.profile(self.repo, "debug")
        self.age(self.repo, 48)
        self.git("config", "breaktest.cargoKeep", "maybe")
        self.assertRegex(self.run_tool("report", budget="1M"), r"debug: keep: kept")
        self.run_tool("enforce", budget="1M")
        self.assertEqual(len(self.evictable_present(profile)), 5)


class AutoTest(BudgetTestCase):
    def test_auto_only_reports_unless_opted_in(self):
        profile = self.profile(self.repo, "debug")
        self.age(self.repo, 48)
        text = self.run_tool("enforce", "--auto", budget="1M")
        self.assertIn("would free", text)
        self.assertEqual(len(self.evictable_present(profile)), 5)
        self.git("config", "breaktest.cargoBudgetAuto", "maybe")  # malformed means off
        self.run_tool("enforce", "--auto", budget="1M")
        self.assertEqual(len(self.evictable_present(profile)), 5)
        self.git("config", "breaktest.cargoBudgetAuto", "true")
        self.run_tool("enforce", "--auto", budget="1M")
        self.assertEqual(self.evictable_present(profile), [])

    def test_manual_enforce_still_deletes_without_opt_in(self):
        profile = self.profile(self.repo, "debug")
        self.age(self.repo, 48)
        self.run_tool("enforce", budget="1M")
        self.assertEqual(self.evictable_present(profile), [])


# Captured before any test patches the module attribute.
_real_running_executables = cargo_budget.running_executables


class HealTest(BudgetTestCase):
    MARKER = cargo_budget.MARKER.decode()

    def setUp(self):
        super().setUp()
        self.template = self.MARKER + "\n[build]\nincremental = false\n"
        cache = self.common / "breaktest-cache"
        cache.mkdir()
        (cache / "config.toml").write_text(self.template)

    def test_worktree_created_without_hooks_gets_the_generated_config(self):
        hookless = self.add_worktree("hookless", "-c", "core.hooksPath=/dev/null")
        self.assertFalse((hookless / ".cargo").exists())
        text = self.run_tool("report")
        self.assertFalse((hookless / ".cargo").exists(), "report must not write")
        self.assertIn("have no BreakTest Cargo config", text)
        self.run_tool("heal")
        self.assertEqual((hookless / ".cargo/config.toml").read_text(), self.template)
        self.assertEqual((self.repo / ".cargo/config.toml").read_text(), self.template)

    def test_enforce_also_heals(self):
        hookless = self.add_worktree("hookless", "-c", "core.hooksPath=/dev/null")
        self.run_tool("enforce", budget="off")
        self.assertEqual((hookless / ".cargo/config.toml").read_text(), self.template)

    def test_existing_and_inherited_configs_are_left_alone(self):
        own = self.add_worktree("own")
        (own / ".cargo").mkdir()
        (own / ".cargo/config.toml").write_text("[build]\njobs = 2\n")

        parent = self.tmp / "custom-parent"
        (parent / ".cargo").mkdir(parents=True)
        (parent / ".cargo/config.toml").write_text("[net]\noffline = true\n")
        inherited = self.add_worktree("child", parent=parent)

        elsewhere = self.tmp / "elsewhere"
        elsewhere.mkdir()
        linked = self.add_worktree("linked")
        (linked / ".cargo").symlink_to(elsewhere)

        self.run_tool("heal")
        self.assertEqual((own / ".cargo/config.toml").read_text(), "[build]\njobs = 2\n")
        self.assertFalse((inherited / ".cargo").exists())
        self.assertEqual((parent / ".cargo/config.toml").read_text(), "[net]\noffline = true\n")
        self.assertTrue((linked / ".cargo").is_symlink())
        self.assertEqual(list(elsewhere.iterdir()), [])

    def test_config_directory_that_is_cargo_home_is_not_inherited(self):
        parent = self.tmp / "fake-home"
        (parent / ".cargo").mkdir(parents=True)
        (parent / ".cargo/config.toml").write_text("[net]\noffline = true\n")
        child = self.add_worktree("child", parent=parent)
        with mock.patch.dict(os.environ, {"CARGO_HOME": str(parent / ".cargo")}):
            self.run_tool("heal")
        self.assertEqual((child / ".cargo/config.toml").read_text(), self.template)

    def test_unmarked_template_is_never_copied(self):
        (self.common / "breaktest-cache/config.toml").write_text("[build]\nincremental = false\n")
        hookless = self.add_worktree("hookless", "-c", "core.hooksPath=/dev/null")
        self.run_tool("heal")
        self.assertFalse((hookless / ".cargo").exists())


class CommandLineTest(BudgetTestCase):
    def test_script_runs_as_a_program(self):
        profile = self.profile(self.repo, "debug")
        self.age(self.repo, 48)
        env = dict(self.env, SCCACHE_DIR=str(self.sccache), XWIN_CACHE_DIR=str(self.xwin))
        result = subprocess.run(
            [sys.executable, str(TOOL), "--common", str(self.common), "enforce",
             "--budget", "1M", "--min-idle", "1"],
            env=env, capture_output=True, text=True, timeout=120)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Removed", result.stdout)
        self.assertEqual(self.evictable_present(profile), [])


if __name__ == "__main__":
    unittest.main()
