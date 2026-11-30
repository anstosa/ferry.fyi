"""Verify the frozen Node job roster with the reviewed renderer build append excluded."""

import hashlib
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FROZEN_PACKAGE_SHA256 = (
    "920f65116db4c9327a09bdf6b24c723ae34bdb5a85b73d641601d3294f1796f0"
)
RENDERER_APPEND = (
    " && NODE_ENV=production vite build --config server/vite.renderer.config.ts"
)
WITNESS = ROOT / "tests/scripts/backend-job-eligibility.check.mjs"


def frozen_package(current: bytes) -> bytes:
    """Accept the exact frozen package or its independently built renderer append."""
    if hashlib.sha256(current).hexdigest() == FROZEN_PACKAGE_SHA256:
        return current
    suffix = RENDERER_APPEND.encode()
    if current.count(suffix) != 1:
        raise ValueError("unexpected package change in the frozen cadence input")
    projected = current.replace(suffix, b"")
    if hashlib.sha256(projected).hexdigest() != FROZEN_PACKAGE_SHA256:
        raise ValueError("the package differs beyond the reviewed renderer append")
    active = json.loads(current)["scripts"]
    original = json.loads(projected)["scripts"]
    # confirm the subtraction affects only the one approved build command
    if active != {
        **original,
        "build:server": original["build:server"] + RENDERER_APPEND,
    }:
        raise ValueError("the reviewed renderer build append was attached elsewhere")
    return projected


def check() -> None:
    """Run the existing byte-pinned witness inside read-only egress containment."""
    bwrap = shutil.which("bwrap")
    node = shutil.which("node")
    if not bwrap or not node:
        raise RuntimeError("the cadence fixture requires bubblewrap and pinned Node")
    package = ROOT / "package.json"
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-frozen-cadence-"
    ) as folder:
        projected = Path(folder) / "package.json"
        projected.write_bytes(frozen_package(package.read_bytes()))
        proof = subprocess.run(
            [
                bwrap,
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
                "--ro-bind",
                projected,
                package,
                "--chdir",
                ROOT,
                os.fspath(Path(node).resolve()),
                WITNESS,
            ],
            env={"LC_ALL": "C", "PATH": "/usr/bin:/bin"},
            capture_output=True,
            text=True,
            check=True,
            timeout=30,
        )
        result = json.loads(proof.stdout)
        assert result["no_effects"] is True
        assert (result["schedules"], result["profiles"]) == (21, 32)
        print(
            "Frozen Node cadence witness: 21 registrations and 32 inert profiles passed"
        )


if __name__ == "__main__":
    check()
