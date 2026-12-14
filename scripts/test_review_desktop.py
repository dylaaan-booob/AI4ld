"""Exercise the review entry with a clean archive and no GUI."""
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import sys
import time
import unittest


WORKTREE_GET = ("scripts/review-desktop", "--worktree", "--case", "get")


def evidence_path(output):
    return Path(output.split("Evidence: ")[1].splitlines()[0])


class DesktopReview(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.repo = self.home / "repo"
        self.repo.mkdir()
        shutil.copytree(Path(__file__).parent, self.repo / "scripts")
        self.env = dict(PATH=os.environ["PATH"], HOME=tmp.name, GIT_CONFIG_NOSYSTEM="1",
                        CARGO_HOME=os.environ.get("CARGO_HOME", str(Path.home()/".cargo")),
                        RUSTUP_HOME=os.environ.get("RUSTUP_HOME", str(Path.home()/".rustup")))
        self.command("git", "init", "-q")

    def command(self, *args, code=0):
        run = subprocess.run(args, cwd=self.repo, env=self.env, text=True,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertEqual(run.returncode, code, run.stdout)
        return run.stdout

    def fixture(self, test=""):
        # Real cargo/libtest and disposable bundle producer. Never launches an app.
        (self.repo / "Cargo.toml").write_text('[workspace]\nmembers=["core","cli"]\nresolver="2"\n')
        for name in ("core", "cli"):
            crate = self.repo / name
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text(
                f'[package]\nname="ai4ld-{name}"\nversion="0.1.0"\nedition="2021"\n'
                '[features]\ntest-support=[]\nplatform-review=[]\n')
            (crate / "src/lib.rs").touch()
        (self.repo / "cli/src/bin").mkdir()
        (self.repo / "cli/src/bin/ai4ld.rs").write_text("fn main() {}")
        (self.repo / "core/tests").mkdir()
        (self.repo / "core/tests/browser.rs").write_text(
            '#[test] #[ignore] fn native_get() {' + test + '}')
        desktop = self.repo / "desktop"
        (desktop / "tests").mkdir(parents=True)
        (desktop / "tests/browser.py").write_text("import os\nMODE = os.environ.get('AI4LD_REVIEW_MODE')\n")
        (desktop / "src-tauri").mkdir()
        (desktop / "src-tauri/Cargo.lock").touch()
        (desktop / "package-lock.json").touch()
        (desktop / "tests/get.py").write_text("""
import os, subprocess
assert os.environ["AI4LD_REVIEW_MODE"] == "background"
subprocess.run([os.environ["AI4LD_REVIEW_CALLER"], "--ignored", "--exact",
                "native_get", "--nocapture"], check=True)
print("PASS", os.environ["AI4LD_REVIEW_EVIDENCE"])
""")
        # Keep synthetic reviews independent of real desktop sessions under this user.
        getconf = self.home / "getconf"
        getconf.write_text("""#!/bin/sh
if [ "$1" = DARWIN_USER_TEMP_DIR ]; then dirname "$0"; else exec /usr/bin/getconf "$@"; fi
""")
        getconf.chmod(0o755)
        npm = self.home / "npm"
        npm.write_text("""#!/bin/sh
set -e
case "$1" in
--version) echo 12; exit;;
ci) exit;;
esac
echo "$@" >> "$(dirname "$0")/builds"
app=src-tauri/target/debug/bundle/macos/AI4ld.app/Contents
mkdir -p "$app/MacOS" "$app/Frameworks/Chromium Embedded Framework.framework"
case "$*" in
*platform-review*) marker=.ai4ld-review;;
*) marker=AI4LD_TEST_URL;;
esac
echo "$marker" > "$app/MacOS/ai4ld-desktop"
chmod +x "$app/MacOS/ai4ld-desktop"
""")
        npm.chmod(0o755)
        self.env["PATH"] = str(self.home) + ":" + self.env["PATH"]
        self.command("cargo", "generate-lockfile", "--offline")
        self.command("git", "add", ".")
        self.command("git", "-c", "user.name=Tester", "-c", "user.email=test@example.org",
                     "commit", "-qm", "fixture")
        return self.command("git", "rev-parse", "HEAD").strip()

    def test_platform_build_never_runs_samples(self):
        sha = self.fixture()
        for option in (("--case", "portal"), ("--system-keychain",), ("--worktree",), ("--foreground",)):
            self.command("scripts/review-desktop", "--platform-build", *option, code=2)
        log = self.command("scripts/review-desktop", sha, "--platform-build")
        root = evidence_path(log)
        self.assertEqual(json.loads((root / "run.json").read_text())["commit"], sha)
        self.assertTrue((root / "bin/ai4ld").is_file())
        self.assertTrue((root / "bin/AI4ld.app/Contents/MacOS/ai4ld-desktop").is_file())
        self.assertFalse((root / "background").exists())
        self.assertFalse((self.home / ".ai4ld-review").exists())

    def test_worktree_runs_current_sources_and_keeps_archive_separate(self):
        sha = self.fixture()
        test = self.repo / "core/tests/browser.rs"
        test.write_text('#[test] #[ignore] fn native_get() { println!("worktree"); }')
        first = self.command(*WORKTREE_GET)
        evidence = evidence_path(first)
        self.assertIn("worktree", (evidence / "background/get/run.log").read_text())
        self.assertEqual(json.loads((evidence / "run.json").read_text())["context"]["source"], "worktree")
        self.assertIn("Verified build", self.command(*WORKTREE_GET))
        test.write_text('#[test] #[ignore] fn native_get() { panic!("changed"); }')
        self.assertIn("FAILED background/get", self.command(*WORKTREE_GET, code=3))
        self.assertIn("PASS background/get", self.command("scripts/review-desktop", sha, "--case", "get"))
        self.command(*WORKTREE_GET, sha, code=2)

    def test_worktree_obeys_global_ignores_without_inheriting_git_paths(self):
        self.fixture()
        ignore = self.home / ".config/git/ignore"
        ignore.parent.mkdir(parents=True)
        ignore.write_text("private.txt\n")
        (self.repo / "private.txt").write_text("excluded")
        (self.repo / "input.txt").write_text("included")
        self.env.update(GIT_DIR=str(self.home / "elsewhere"), GIT_WORK_TREE=str(self.home))
        self.command(*WORKTREE_GET)
        snapshot = self.repo / "target/review-desktop/src"
        self.assertFalse((snapshot / "private.txt").exists())
        self.assertEqual((snapshot / "input.txt").read_text(), "included")

    def test_worktree_never_synchronizes_into_another_source_tree(self):
        self.fixture()
        other = self.home / "other"
        other.mkdir()
        sentinel = other / "keep"
        sentinel.touch()
        shared = self.repo / "target/review-desktop/src"
        shared.parent.mkdir(parents=True)
        shared.symlink_to(other)
        out = self.command(*WORKTREE_GET, code=3)
        self.assertIn("private target", out)
        self.assertTrue(sentinel.exists())

    def test_missing_cef_distribution_waits_but_prepared_builds_can_overlap(self):
        self.fixture()
        cache = self.home / "shared-cef"
        cache.mkdir()
        self.env.update(HOME=str(self.home / "other"), CEF_PATH=str(cache))
        (self.repo / "desktop/src-tauri/Cargo.lock").write_text(
            '[[package]]\nname = "cef-dll-sys"\nversion = "154.5.0+154.0.34"\n')
        cmd = (*WORKTREE_GET, "--lock-timeout", "0")
        with (cache / ".ai4ld-review.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.assertIn("waiting for CEF", self.command(*cmd, code=3))
            bundle = cache / "154.0.34/cef_macos_aarch64"
            bundle.mkdir(parents=True)
            (bundle / "archive.json").write_text('{"name":"cef_binary_154.0.34+test"}')
            self.assertIn("PASS background/get", self.command(*cmd))

    def test_busy_desktop_allows_build_then_times_out_before_launch(self):
        self.fixture()
        desktop_lock = self.home / "ai4ld-review-desktop.lock"
        with desktop_lock.open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            out = self.command(*WORKTREE_GET, "--lock-timeout", "1", code=3)
        self.assertIn("timed out after 1s waiting for desktop", out)
        self.assertIn(str(desktop_lock), out)
        self.assertNotIn("Running background", out)
        self.assertIn("Verified build", self.command(*WORKTREE_GET))

    def test_running_sample_keeps_its_driver_and_blocks_launch_from_another_home(self):
        self.fixture()
        sample = self.repo / "desktop/tests/get.py"
        started, release = self.home / "started", self.home / "release"
        original = sample.read_text()
        sample.write_text(f"""
import pathlib, time
pathlib.Path({str(started)!r}).touch()
for _ in range(300):
    if pathlib.Path({str(release)!r}).exists():
        break
    time.sleep(0.1)
""" + original)
        with subprocess.Popen(WORKTREE_GET, cwd=self.repo, env=self.env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as first:
            try:
                for _ in range(300):
                    if started.exists() or first.poll() is not None:
                        break
                    time.sleep(0.1)
                self.assertTrue(started.exists())
                (self.repo / "core/tests/browser.rs").write_text(
                    '#[test] #[ignore] fn native_get() { panic!("wrong driver"); }')
                sample.write_text(original)
                self.env["HOME"] = str(self.home / "other")
                second = self.command(*WORKTREE_GET, "--lock-timeout", "0", code=3)
                self.assertNotIn("Running background", second)
                self.assertIn("waiting for desktop lock", second)
            finally:
                release.touch()
                out, _ = first.communicate(timeout=30)
        self.assertEqual(first.returncode, 0, out)

    def test_concurrent_worktree_builds_share_only_complete_outputs(self):
        self.fixture()
        npm = self.home / "npm"
        npm.write_text(npm.read_text().replace("app=src-tauri", "sleep 1\napp=src-tauri"))
        with subprocess.Popen(WORKTREE_GET, cwd=self.repo, env=self.env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as first:
            second = self.command(*WORKTREE_GET)
            out, _ = first.communicate(timeout=30)
        self.assertEqual(first.returncode, 0, out)
        self.assertEqual((second + out).count("PASS background/get"), 2)
        self.assertEqual((second + out).count("Verified build"), 1)

    def test_archive_and_reuse(self):
        sha = self.fixture()
        (self.repo / "desktop/tests/get.py").write_text("raise AssertionError('dirty')")
        cmd = ["scripts/review-desktop", sha, "--case", "get"]
        first = self.command(*cmd)
        self.assertIn(sha, first)
        evidence = evidence_path(first)
        second = self.command(*cmd, "--reuse", evidence)
        self.assertIn("REUSED background/get", second)
        reused = evidence_path(second)
        self.assertIn("REUSED background/get", self.command(*cmd, "--reuse", reused))
        self.assertEqual(len((self.home / "builds").read_text().splitlines()), 1)
        self.assertTrue((evidence / "background/get/run.log").exists())
        self.assertIn("PASS background/get", self.command(*cmd))
        self.assertEqual(len((self.home / "builds").read_text().splitlines()), 1)

    def test_archive_reuse_requires_the_same_runner_environment(self):
        sha = self.fixture()
        cmd = ["scripts/review-desktop", sha, "--case", "get"]
        first = self.command(*cmd)
        evidence = evidence_path(first)
        helper = self.repo / "scripts/test_env.py"
        helper.write_text(helper.read_text() + '\nSANDBOX = ["false"]\n')
        out = self.command(*cmd, "--reuse", evidence, code=3)
        self.assertIn("incompatible build or runtime", out)
        self.assertNotIn("REUSED", out)
        current = evidence_path(out)
        old_context = json.loads((evidence / "run.json").read_text())["context"]
        context = json.loads((current / "run.json").read_text())["context"]
        self.assertEqual(context["sample_env"], old_context["runner_env"])
        self.assertNotEqual(context["sample_env"], context["runner_env"])

    def test_exit_zero_without_libtest_settlement(self):
        self.fixture("std::process::exit(0);")
        out = self.command("scripts/review-desktop", "--case", "get", code=3)
        self.assertIn("incomplete libtest", out)

    def test_rebuild_recovers_from_truncated_build_metadata(self):
        self.fixture()
        self.command(*WORKTREE_GET)
        metadata = self.repo / "target/review-desktop/build.json"
        metadata.write_text('{"identity":')
        self.assertIn(str(metadata), self.command(*WORKTREE_GET, code=3))
        self.assertIn("PASS background/get", self.command(*WORKTREE_GET, "--rebuild"))
        self.assertIn("Verified build", self.command(*WORKTREE_GET))

    def test_stale_artifact_and_changed_evidence(self):
        self.fixture()
        cmd = ["scripts/review-desktop", "HEAD", "--case", "get"]
        first = self.command(*cmd)
        evidence = evidence_path(first)
        (evidence / "background/get/run.log").unlink()
        self.assertNotIn("REUSED", self.command(*cmd, "--reuse", evidence))
        cache = self.home / "Library/Caches/AI4ld-Review/artifacts"
        (cache / "AI4ld.app/Contents/MacOS/ai4ld-desktop").write_text("ordinary")
        self.command(*cmd)
        self.assertEqual(len((self.home / "builds").read_text().splitlines()), 2)

    def test_wrong_feature(self):
        self.fixture()
        npm = self.home / "npm"
        npm.write_text(npm.read_text().replace("AI4LD_TEST_URL", "ordinary"))
        out = self.command("scripts/review-desktop", "--case", "get", code=3)
        self.assertIn("wrong desktop-test bundle", out)
        self.assertNotIn("Running background", out)
        npm.write_text(npm.read_text().replace(".ai4ld-review", "ordinary"))
        out = self.command("scripts/review-desktop", "--platform-build", code=3)
        self.assertIn("wrong platform-review bundle", out)
        self.assertFalse((evidence_path(out) / "bin").exists())

    def test_reject_pre_split_revision(self):
        self.fixture()
        (self.repo / "desktop/tests/browser.py").unlink()
        self.command("git", "-c", "user.name=Tester", "-c", "user.email=test@example.org",
                     "commit", "-aqm", "old")
        self.assertIn("predates", self.command("scripts/review-desktop", "--case", "get", code=3))

    def test_standalone_samples_stop_before_launch(self):
        samples = Path(__file__).resolve().parents[1] / "desktop/tests"
        # Import in an empty directory without executing any GUI entry point.
        shutil.copytree(samples, self.home / "samples")
        for name in ("browser", "intervention"):
            script = f"import sys; sys.path.insert(0, '../samples'); import {name}"
            out = self.command(sys.executable, "-c", script, code=1)
            self.assertIn("scripts/review-desktop", out)

    def test_system_keychain_requires_one_explicit_background_sample(self):
        for flags in ([], ["--case", "get"], ["--case", "authentication", "--all"],
                      ["--case", "authentication", "--reuse", "old"]):
            result = self.command("scripts/review-desktop", "--system-keychain", *flags, code=2)
            self.assertIn("requires --case authentication", result)

    def test_background_is_default(self):
        listing = self.command("scripts/review-desktop", "--list")
        self.assertIn("background", listing)
        self.assertIn("foreground", listing)
        self.assertIn("foreground only", self.command(
            "scripts/review-desktop", "HEAD", "--case", "intervention", code=2))
        self.assertIn("background only", self.command(
            "scripts/review-desktop", "HEAD", "--case", "portal", "--foreground", code=2))
        self.command("scripts/review-desktop", "HEAD", "--case", "missing", code=2)
        self.env["PYTHONOPTIMIZE"] = "1"
        self.assertIn("assertions", self.command("scripts/review-desktop", "HEAD", code=2))


if __name__ == "__main__":
    unittest.main()
