#!/usr/bin/env python3
"""Verify passive WSF schedule-to-SSR projection with its actual producer graph."""

from __future__ import annotations

import hashlib
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SSR = ROOT / "rust/src/ssr"
PARENT = ROOT / "rust/src/api/public_schedule_wire_check.py"
ORACLE = SSR / "snapshot_actual_schedule_read_node_oracle.cjs"
MODULES = (
    "snapshot_scalars",
    "snapshot_schedule_projection",
    "snapshot_actual_schedule_read",
)
DIRECT_INPUTS = (
    PARENT,
    ROOT / "rust/src/api/public_schedule_wire_pins.json",
    *(SSR / f"{module}.rs" for module in MODULES),
    SSR / "snapshot_actual_schedule_read_tests.rs",
    ORACLE,
    ROOT / "rust/spikes/js_number_text.rs",
    ROOT / "rust/spikes/js_number_text_tests.rs",
    ROOT / "server/services/public/schedules.ts",
    ROOT / "server/lib/publicScheduleProjection.ts",
    ROOT / "server/ssr/publicSnapshot.ts",
    ROOT / "server/ssr/composition.ts",
    ROOT / "shared/contracts/ssr.ts",
    ROOT / "shared/contracts/schedules.ts",
    ROOT / "node_modules/typescript/lib/typescript.js",
)
PINNED_HASHES: tuple[str, ...] = (
    "ee602f2f62b491b167feab61b6b62aaf4be57d14c5e5ae4f6314168d46866103",
    "9ce6e60b24bb591e696024950d3689133e272d0f57c2bbd064b6b8eb347126e8",
    "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "14e483e54050d616480444bec733918568de712e34d0d9e7910bd812803d0994",
    "57087d2ca61208d394feb6f6288c7ba5dd397df0d779724ccabee831722a73a7",
    "27e3733dcad8a057095bfd50fe3d8dd9d88631f50e9f3dc0ef545874ebc4b254",
    "92ebb5015cbedc14c83f76ae62d8e3a9b9f6b56b20341f797a9a14a49cd1377a",
    "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "bbb4c0f6b04502010c36cdccdbf1040a0ec848d6c780bfdc4e3fcd97cded303d",
    "28cec284a63cb2032d4c9685e794ee851744237ce50ea9b8f879183b1cefeeeb",
    "9a6e3700862de42312a2f52f45502c4b3a411bffe481545c351f0829b8079a38",
    "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    "52e73477ee921e56e2ae98d144237653b7b7f998b92bfcd9fbbbb37c12d07cf7",
    "bcf81bf4dc6f2d134559a120a967f14ae953d53e40660ea54e58c59c12324825",
    "20e299a15d0f4eba33a7ecda5afb33d2866d8619c176056f55ad8ccdde141faf",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
)
FILTER = "ssr::snapshot_actual_schedule_read::tests::"
LABEL = "actual SSR schedule oracle"


def digest(path: Path) -> str:
    """Hash one exact compiled or source-authority input."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def parent() -> dict:
    """Load the accepted actual schedule producer and wire graph."""
    return runpy.run_path(str(PARENT), run_name="actual_ssr_schedule_parent")


def verify_pins() -> None:
    """Reject changed source before importing the reviewed graph."""
    for path, expected in zip(DIRECT_INPUTS, PINNED_HASHES, strict=True):
        if digest(path) != expected:
            raise RuntimeError(f"changed actual SSR schedule input: {path}")
    upstream = parent()
    upstream["verify_pins"]()
    batch, _, _ = upstream["run_configuration"]()
    batch["verify_ancestry"]()


def check() -> None:
    """Compare the real passive result projection with the extracted TypeScript source."""
    verify_pins()
    upstream = parent()
    _, pipeline, graph = upstream["run_configuration"]()
    rust, node, run = pipeline["RUST"], pipeline["NODE"], pipeline["run"]
    ruff = "/home/linuxbrew/.linuxbrew/bin/ruff"
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    run(node, "--check", ORACLE)
    run(node, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", ORACLE)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        SSR / "snapshot_actual_schedule_read.rs",
    )
    expected = upstream["marked_lines"](run(node, ORACLE), LABEL)
    # retain every deterministic source case without synthesizing unavailable outcomes
    if len(expected) != 8 or expected != upstream["marked_lines"](
        run(node, ORACLE), LABEL
    ):
        raise RuntimeError("actual passive schedule oracle is incomplete or unstable")
    with tempfile.TemporaryDirectory(
        prefix="ferry-actual-ssr-schedule-", dir="/dev/shm"
    ) as name:
        scratch = Path(name)
        harness = scratch / "schedule.rs"
        upstream["write_crate"](harness, graph)
        base = harness.read_text(encoding="utf-8")
        scalar_ssr = (
            f'pub mod ssr {{ #[path = "{SSR / "snapshot_scalars.rs"}"] '
            "pub mod snapshot_scalars; }\n"
        )
        # replace the accepted scalar-only namespace exactly once
        if base.count(scalar_ssr) != 1:
            raise RuntimeError("unexpected accepted SSR module")
        harness.write_text(
            base.replace(
                scalar_ssr,
                "pub mod ssr {\n"
                + "\n".join(
                    f'#[path = r"{SSR / f"{module}.rs"}"] pub mod {module};'
                    for module in MODULES
                )
                + "\n}\n",
                1,
            ),
            encoding="utf-8",
        )
        for flags, name in (((), "ordinary"), (("--test",), "tests")):
            run(
                rust / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                harness,
                "-o",
                scratch / f"{name}.rmeta",
            )
        for profile in ("0", "3"):
            binary = scratch / f"schedule-{profile}"
            run(
                rust / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                harness,
                "-o",
                binary,
            )
            output = run(binary, FILTER, "--nocapture", "--test-threads=1")
            if (
                "test result: ok. 9 passed; 0 failed" not in output
                or upstream["marked_lines"](output, LABEL) != expected
            ):
                raise RuntimeError(output)
    verify_pins()
    print(
        "Actual passive SSR schedule: 9 tests/profile, 8 exact TypeScript source cases"
    )


if __name__ == "__main__":
    verify_pins()
    _, pipeline, _ = parent()["run_configuration"]()
    subprocess.run(
        [
            *pipeline["ISOLATION"],
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
    verify_pins()
