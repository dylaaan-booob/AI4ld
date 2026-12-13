"""Shared isolation for workspace tests and archived CLI reviews."""

import os
import re
import subprocess
import sys
from pathlib import Path

# Cargo --offline only covers dependency resolution. The macOS sandbox applies
# to the whole process tree, including the execution runtime.
SANDBOX = ["/usr/bin/sandbox-exec", "-p", """(version 1)
    (allow default)
    (deny network-outbound (remote ip "*:*"))"""]
CARGO = ["cargo", "test", "--locked", "--offline"]


def environment(directory):
    # The caller prepares the toolchain and dependency cache before testing.
    home = Path(directory) / "home"
    home.mkdir()
    env = dict(
        HOME=str(home), TMPDIR=str(directory), PATH=os.environ["PATH"],
        CARGO_HOME=os.environ.get("CARGO_HOME", str(Path.home() / ".cargo")),
        RUSTUP_HOME=os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup")),
        GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0",
    )
    for key in ("RUSTUP_TOOLCHAIN", "RUST_BACKTRACE", "RUST_TEST_THREADS", "OPENALEX_REGISTRY"):
        if key in os.environ:
            env[key] = os.environ[key]
    return env


def run_tests(command, **options):
    """Stream the original log. Cargo can exit zero without a completed test."""
    passed = 0
    pending = 0
    with subprocess.Popen(command, stdout=subprocess.PIPE, **options) as process:
        for line in process.stdout:
            sys.stdout.buffer.write(line)
            sys.stdout.buffer.flush()
            # Match each libtest start to its result. A child can print
            # its own full run, so count only the outermost summaries.
            if re.fullmatch(rb"running [0-9]+ tests?\n", line):
                pending += 1
            summary = re.match(rb"^test result: (ok|FAILED)\. (\d+) passed;", line)
            if summary:
                pending -= 1
                if pending == 0 and summary[1] == b"ok":
                    passed += int(summary[2])
    return process.returncode, passed, pending
