"""Exercise the review entry with a clean archive and no GUI."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import sys
import unittest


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
                '[features]\ntest-support=[]\n')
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
echo AI4LD_TEST_URL > "$app/MacOS/ai4ld-desktop"
chmod +x "$app/MacOS/ai4ld-desktop"
""")
        npm.chmod(0o755)
        self.env["PATH"] = str(self.home) + ":" + self.env["PATH"]
        self.command("cargo", "generate-lockfile", "--offline")
        self.command("git", "add", ".")
        self.command("git", "-c", "user.name=Tester", "-c", "user.email=test@example.org",
                     "commit", "-qm", "fixture")
        return self.command("git", "rev-parse", "HEAD").strip()

    def test_archive_and_reuse(self):
        sha = self.fixture()
        (self.repo / "desktop/tests/get.py").write_text("raise AssertionError('dirty')")
        cmd = ["scripts/review-desktop", sha, "--case", "get"]
        first = self.command(*cmd)
        self.assertIn(sha, first)
        evidence = Path(first.split("Evidence: ")[1].splitlines()[0])
        second = self.command(*cmd, "--reuse", evidence)
        self.assertIn("REUSED background/get", second)
        reused = Path(second.split("Evidence: ")[1].splitlines()[0])
        self.assertIn("REUSED background/get", self.command(*cmd, "--reuse", reused))
        self.assertEqual(len((self.home / "builds").read_text().splitlines()), 1)
        self.assertTrue((evidence / "background/get/run.log").exists())
        self.assertIn("PASS background/get", self.command(*cmd))
        self.assertEqual(len((self.home / "builds").read_text().splitlines()), 1)

    def test_exit_zero_without_libtest_settlement(self):
        self.fixture("std::process::exit(0);")
        out = self.command("scripts/review-desktop", "--case", "get", code=3)
        self.assertIn("incomplete libtest", out)

    def test_stale_artifact_and_changed_evidence(self):
        self.fixture()
        cmd = ["scripts/review-desktop", "HEAD", "--case", "get"]
        first = self.command(*cmd)
        evidence = Path(first.split("Evidence: ")[1].splitlines()[0])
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
