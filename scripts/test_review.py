"""Exercise the real entry points with a dependency-free CLI in a disposable repository."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parent


class Review(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(dir="/tmp")
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.repo = root / "repo"
        self.cli = self.repo / "crates/ai4ld-cli"
        (self.cli / "src").mkdir(parents=True)
        (self.cli / "tests").mkdir()
        shutil.copytree(SCRIPTS, self.repo / "scripts")
        (self.repo / "Cargo.toml").write_text('[workspace]\nmembers=["crates/ai4ld-cli"]\nresolver="2"\n')
        (self.cli / "Cargo.toml").write_text('[package]\nname="ai4ld-cli"\nversion="0.1.0"\nedition="2021"\n')
        (self.cli / "src/main.rs").write_text('fn main() { println!("archived"); }')
        self.env = dict(PATH=os.environ["PATH"], HOME=tmp.name, GIT_CONFIG_NOSYSTEM="1",
                        RUSTUP_HOME=os.environ.get("RUSTUP_HOME", str(Path.home()/".rustup")),
                        CARGO_HOME=os.environ.get("CARGO_HOME", str(Path.home()/".cargo")))
        self.command("git", "init", "-q")
        self.command("cargo", "generate-lockfile", "--offline")

    def command(self, *args, code=0):
        result = subprocess.run(args, cwd=self.repo, env=self.env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertEqual(result.returncode, code, result.stdout)
        return result.stdout

    def commit(self):
        self.command("git", "add", ".")
        self.command("git", "-c", "user.name=Tester", "-c", "user.email=test@example.org",
                     "commit", "-qm", "fixture")
        return self.command("git", "rev-parse", "HEAD").strip()

    def test_offline_environment(self):
        (self.cli / "tests/env.rs").write_text(r"""
#[test]
fn isolated() {
    use std::{env, net::TcpStream, os::unix::net::UnixListener};
    for name in ["AI4LD_UPDATE_REFERENCE", "AI4LD_PROMOTION_WORKER", "AI4LD_ADMISSION_WORKER",
                 "GIT_CONFIG_GLOBAL", "GIT_DIR", "XDG_CONFIG_HOME"] {
        assert!(env::var_os(name).is_none(), "{name}");
    }
    let home = env::var("HOME").unwrap();
    assert!(!std::path::Path::new(&home).join("caller").exists());
    let _listener = UnixListener::bind(format!("{home}/service.sock")).unwrap();
    let err = TcpStream::connect("127.0.0.1:1").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
}
""")
        (Path(self.env["HOME"]) / "caller").touch()
        self.env.update(AI4LD_UPDATE_REFERENCE="1", AI4LD_PROMOTION_WORKER="1",
                        AI4LD_ADMISSION_WORKER="1", GIT_CONFIG_GLOBAL="/dev/null",
                        GIT_DIR="other", XDG_CONFIG_HOME=self.env["HOME"])
        self.assertIn("test isolated ... ok", self.command("scripts/test-offline"))

    def test_archive(self):
        (self.cli / "tests/check.rs").write_text(r"""
#[test]
fn check() {
    assert!(std::env::var_os("AI4LD_PROMOTION_WORKER").is_none());
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ai4ld-cli")).output().unwrap();
    assert_eq!(output.stdout, b"archived\n");
}
""")
        sha = self.commit()
        (self.cli / "src/main.rs").write_text("compile_error!(\"dirty\");")
        self.env.update(GIT_DIR="elsewhere", AI4LD_PROMOTION_WORKER="1",
                        CARGO_TARGET_DIR=str(self.repo / "stale"))
        out = self.command("scripts/review-cli", sha, "--offline", "--case", "check")
        self.assertIn(sha, out)
        self.assertEqual(out.count("test check ... ok"), 2, out)
        self.assertFalse((self.repo / "stale").exists())

    def test_zero_selection(self):
        self.commit()
        probe = self.repo.parent / "probe.rs"
        probe.write_text("#[test] #[ignore] fn skipped() {}")
        for args in ([str(probe)], ["--offline"], ["--online"], ["--case", "unknown"]):
            with self.subTest(args=args):
                out = self.command("scripts/review-cli", "HEAD", *args, code=2)
                self.assertIn("No tests selected", out)

    def test_ignored_groups(self):
        (self.cli / "tests/run_id.rs").write_text(r"""
#[test] #[ignore] fn repeated_concurrent_submissions() {}
mod online_module {
    #[test] #[ignore] fn offline_only() { panic!() }
}
mod nested {
    #[test] #[ignore] fn online_local_fixture() {}
    #[test] #[ignore] fn rebuilt_registry() {}
}
""")
        self.commit()
        out = self.command("scripts/review-cli", "HEAD", "--online", "--case",
                           "nested::online_local_fixture", "--registry", "--stress")
        self.assertEqual(out.count("test nested::online_local_fixture ... ok"), 2, out)
        self.assertEqual(out.count("test nested::rebuilt_registry ... ok"), 1, out)
        self.assertEqual(out.count("test repeated_concurrent_submissions ... ok"), 1, out)
        self.assertNotIn("test online_module::offline_only", out)

    def test_failure_keeps_evidence_and_runs_next_group(self):
        (self.cli / "tests/fail.rs").write_text("""
#[test] fn fails() { panic!("original failure"); }
#[test] fn later() {}
""")
        self.commit()
        out = self.command("scripts/review-cli", "HEAD", "--case", "fails", "--case", "later",
                           "--case", "unknown", code=1)
        self.assertEqual(out.count("test fails ... FAILED"), 1, out)
        self.assertIn("original failure", out)
        self.assertIn("test later ... ok", out)
        self.assertIn("unknown", out)
        self.assertIn("101", out)

    def test_preparation_failure(self):
        (self.cli / "src/main.rs").write_text('compile_error!("broken source");')
        self.commit()
        out = self.command("scripts/review-cli", "HEAD", code=3)
        self.assertIn("broken source", out)
        self.assertIn("Review error", out)
        self.assertNotIn("test result:", out)

    def test_one_completed_target_does_not_cover_an_unfinished_target(self):
        (self.cli / "tests/a.rs").write_text("#[test] fn completed() {}")
        (self.cli / "tests/b.rs").write_text("#[test] fn stopped() { std::process::exit(0); }")
        out = self.command("scripts/test-offline", "--workspace", code=3)
        self.assertIn("test completed ... ok", out)
        self.assertIn("Incomplete", out)

    def test_nested_probe_logs_are_not_outer_results(self):
        self.commit()
        probe = self.repo.parent / "probe.rs"
        for args, log in [
            ("", 'println!("child output:{}", output)'),
            ("", 'println!("child output:{}", output.trim())'),
            ("", r'println!("child output:\n{}", output.trim().lines().last().unwrap())'),
            ('.arg("--show-output")', 'println!("child output:{}", output)'),
        ]:
            for stop, code in [("", 0), ("std::process::exit(0);", 3)]:
                with self.subTest(args=args, log=log, stop=stop):
                    probe.write_text(r"""
#[test]
fn outer() {
    if std::env::var_os("INNER").is_none() {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            ARGS.env("INNER", "1").output().unwrap();
        assert!(child.status.success());
        let output = String::from_utf8(child.stdout).unwrap();
        LOG;
        STOP
    }
}
""".replace("STOP", stop).replace("LOG", log).replace("ARGS", args))
                    out = self.command("scripts/review-cli", "HEAD", str(probe), code=code)
                    self.assertIn("child output:", out)
                    self.assertIn("test result: ok. 1 passed", out)

    def test_no_completion(self):
        self.commit()
        self.command("scripts/test-offline", "--", "--exact", "unknown", code=2)
        probe = self.repo.parent / "probe.rs"
        probe.write_text("#[test] fn incomplete() { std::process::exit(0); }")
        out = self.command("scripts/review-cli", "HEAD", str(probe), code=3)
        self.assertIn("incomplete", out)

    def test_missing_stress(self):
        (self.cli / "tests/run_id.rs").write_text("#[test] fn other() {}")
        self.commit()
        out = self.command("scripts/review-cli", "HEAD", "--stress", code=2)
        self.assertIn("--stress", out)


if __name__ == "__main__":
    from test_review_desktop import DesktopReview
    from test_release import Release
    unittest.main()
