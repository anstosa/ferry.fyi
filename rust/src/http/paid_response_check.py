#!/usr/bin/env python3
"""verify the direct Express paid-response fixture without a listener or network"""

import difflib
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")


def check() -> None:
    """compare actual middleware output with the reviewed fixed fixture"""
    actual = subprocess.check_output(
        [
            str(BWRAP),
            "--unshare-net",
            "--unshare-pid",
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
            "--tmpfs",
            "/dev/shm",
            "--chdir",
            str(ROOT),
            "--",
            str(NODE),
            str(HERE / "paid_response_node_fixture.cjs"),
        ],
        cwd=ROOT,
        text=True,
    )
    expected = (HERE / "paid_response_cases.tsv").read_text()
    # expose an exact diff rather than accepting partial fixture output
    if actual != expected:
        raise RuntimeError(
            "".join(
                difflib.unified_diff(
                    expected.splitlines(keepends=True),
                    actual.splitlines(keepends=True),
                    fromfile="reviewed",
                    tofile="express",
                )
            )
        )
    print("Direct Express paid response oracle matched: 6 cases")


# execute only when invoked as the explicit local check
if __name__ == "__main__":
    check()
