#!/usr/bin/env python3
"""Validate actual WSF model frame projection in the shared held service graph."""

from __future__ import annotations

import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
API = ROOT / "rust/src/api"
HTTP = ROOT / "rust/src/http"
CONTRACT = ROOT / "rust/src/contract"
KEY_ORDER = JOBS / "javascript_object_key_order.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
ORACLE = JOBS / "wsf_camera_frame_model_source_node_oracle.cjs"
MODULES = (
    "camera_frame_status_tracker",
    "public_camera_frame_service",
    "wsf_camera_refresh",
    "wsf_camera_model_cache",
    "wsf_camera_frame_model_source",
)
RUST_INPUTS = (
    CONTRACT / "mod.rs",
    CONTRACT / "generated.rs",
    CONTRACT / "generated_schedule.rs",
    API / "camera_frames.rs",
    HTTP / "http_date.rs",
    KEY_ORDER,
    *(JOBS / f"{module}.rs" for module in MODULES),
    *(
        JOBS / f"{module}_tests.rs"
        for module in MODULES
        if module != "wsf_camera_refresh"
    ),
)
DIRECT_INPUTS = (
    *RUST_INPUTS,
    ORACLE,
    ROOT / "server/services/public/cameras.ts",
    ROOT / "server/lib/cameraFrames.ts",
    ROOT / "server/lib/wsf/updateCameras.ts",
    ROOT / "server/models/Camera.ts",
    ROOT / "node_modules/typescript/lib/typescript.js",
    PRETTIER,
    RUST / "rustc",
    RUST / "clippy-driver",
    RUST / "rustfmt",
    NODE,
    BWRAP,
)
PINNED_HASHES: tuple[str, ...] = (
    "49f620cd378789490d9bb4e2045d852ccd93c213a35ed9ff98f7144d96398a1b",
    "ce666f64dfc8630fc74efef5b03ef8a37d47186f15438dcc601dbb30f8a7a24e",
    "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    "d8cfecf992182e3e561e4e366eb82808b545e31b8b0c84b87067b7f4b01ef1e8",
    "3ffb601bcb7992a33910cd03c3b8618a746580c0f2ad67f9196bb8795a31f401",
    "50e3dabff07ffc51c1ebb6ea6995b7f7f8c2d9d1da4b1bc0bc409b32d5dc8be4",
    "b5db343f36585766aa32e51185cccbebe4901dcbfed5c7567e3ec100beef2ecf",
    "bf93e3698ca66dff5c5f84de29dff242fe674166089bfe6370654bd5e47dc5b6",
    "dca905411892c0aae721bf8d1882cf655296af2598ff822acccdbe2fb6514dcb",
    "d9e688a220f147587ca1c333aa041e55f002f676fbf3ea758d2db6aac7f04f19",
    "fc28ccf484abf0b3dc9ab5386cd5bea82f0b909347fd983105c1fa1be91d3282",
    "9a3d92eb19187ebb5d611dd59dc31195b5bb54202bbd377751ce79b16210f47b",
    "5c683415af632aaddce846651da21800d6fe389bb74488fa0203eaee196cc71c",
    "9c7a8d22a8c0ce7d7b6cda202757694929e8bef0a4e469931408cb1858f39ce5",
    "27703adcc3e838413bfe60fbdf169e8529b7bbf85605cd93388d26da31100eb5",
    "974ba55c4ce1dce9028eb066f8331666b8b09c87dc529cfdf0bc0cc2c10053ff",
    "ea6703787d94efec14dbb3f5a97c9ff5daea63ed8f3917673e4b770c6c48eb8d",
    "219e61ef32676ef642c76dcc926e34ba48dd72f8022315a44892ea0b39a08242",
    "ad5d5161fc8750320b5a7a73aea440a47893fbabe2230925c33cc08e5621f9e4",
    "41cb64d5ece723d1c261fa71274682a094d22652c7c0610d5245fc0eba1fdba3",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
)
FOCUSED = (
    ("wsf_camera_frame_model_source::tests::", 5),
    ("public_camera_frame_service::tests::", 6),
    ("camera_frame_status_tracker::tests::", 9),
    ("wsf_camera_model_cache::tests::", 6),
    ("wsf_camera_refresh::tests::", 4),
)


def digest(path: Path) -> str:
    """Hash one frozen compiled source or executable."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject source or tool drift before and after each isolated comparison."""
    for artifact, expected in zip(DIRECT_INPUTS, PINNED_HASHES, strict=True):
        # no unreviewed source changes enter the held comparison
        if digest(artifact) != expected:
            raise RuntimeError(f"changed actual camera frame input: {artifact}")


def run(*command: object) -> str:
    """Run one command with a cleared environment and bounded volatile outputs."""
    result = subprocess.run(
        [str(part) for part in command],
        cwd=ROOT,
        env={
            "HOME": "/nonexistent",
            "LC_ALL": "C",
            "NODE_DISABLE_COMPILE_CACHE": "1",
            "NODE_ENV": "test",
            "PATH": "/usr/bin:/bin",
            "PYTHONDONTWRITEBYTECODE": "1",
            "TMPDIR": "/dev/shm",
            "TZ": "UTC",
        },
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        check=False,
    )
    # never accept a partially executed compiler or oracle
    if result.returncode != 0:
        raise RuntimeError(result.stdout)
    return result.stdout


def trace(output: str) -> tuple[str, ...]:
    """Retain actual source trace lines without normalizing their values."""
    return tuple(
        line.split("TRACE ", 1)[1] for line in output.split("\n") if "TRACE " in line
    )


def check() -> None:
    """Compile all real owners and compare the actual model lookup trace."""
    verify_pins()
    run(NODE, "--check", ORACLE)
    run(NODE, PRETTIER, "--check", ORACLE)
    expected = trace(run(NODE, ORACLE))
    if len(expected) != 1 or expected != trace(run(NODE, ORACLE)):
        raise RuntimeError("actual model source oracle changed or was incomplete")
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--check",
        *(JOBS / f"{module}.rs" for module in MODULES),
    )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-model-"
    ) as temporary:
        scratch = Path(temporary)
        harness = scratch / "harness.rs"
        harness.write_text(
            f'#[path = r"{CONTRACT / "mod.rs"}"] pub mod contract;\n'
            f'pub mod api {{ #[path = r"{API / "camera_frames.rs"}"] pub mod camera_frames; }}\n'
            f'pub mod http {{ #[path = r"{HTTP / "http_date.rs"}"] pub mod http_date; }}\n'
            f'#[path = r"{KEY_ORDER}"] pub mod javascript_object_key_order;\n'
            + "\n".join(
                f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};'
                for module in MODULES
            )
            + f"\npub mod jobs {{ pub use crate::{{{','.join(MODULES)}}}; }}\n",
            encoding="utf-8",
        )
        common = ("--edition=2024", "--test", "-Dwarnings", harness)
        run(
            RUST / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "camera.rmeta",
        )
        # both profiles must execute the same focused source composition
        for opt in ("0", "3"):
            binary = scratch / f"camera-{opt}"
            run(RUST / "rustc", *common, "-C", f"opt-level={opt}", "-o", binary)
            observed = ()
            for name, count in FOCUSED:
                output = run(binary, name, "--nocapture", "--test-threads=1")
                if f"test result: ok. {count} passed; 0 failed" not in output:
                    raise RuntimeError(output)
                observed += trace(output)
            if observed != expected:
                raise RuntimeError(f"actual camera frame source mismatch: {observed}")
    verify_pins()
    print(
        f"WSF camera frame model source: {sum(count for _, count in FOCUSED)} tests/profile, 1 actual source trace"
    )


if __name__ == "__main__":
    verify_pins()
    if os.environ.get("FERRY_CAMERA_MODEL_ISOLATED") == "1":
        check()
    else:
        # disable network and persistent writes; compiler output lives only in tmpfs
        subprocess.run(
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
                "/usr/bin/env",
                "-i",
                "HOME=/nonexistent",
                "FERRY_CAMERA_MODEL_ISOLATED=1",
                "PATH=/usr/bin:/bin",
                "PYTHONDONTWRITEBYTECODE=1",
                "/usr/bin/python3",
                "-I",
                __file__,
            ],
            check=True,
        )
