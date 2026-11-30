#!/usr/bin/env python3
"""Check the held notification recipient path against the actual TypeScript scan."""

from __future__ import annotations

import hashlib
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
PARENT_CHECK = JOBS / "wsf_notification_categories_check.py"
ORACLE = JOBS / "wsf_notification_recipients_node_oracle.cjs"
MODULES = (
    "alert_subscription_rules",
    "alert_metadata_normalization",
    "wsf_notification_recipients",
    "wsf_notification_actor_composition",
)
DIRECT_INPUTS = (
    PARENT_CHECK,
    ORACLE,
    ROOT / "shared/contracts/user.ts",
    ROOT / "shared/data/wsf-core.json",
    ROOT / "shared/lib/alertSubscriptions.ts",
    ROOT / "shared/lib/objects.ts",
    ROOT / "server/lib/alertMetadata.ts",
    ROOT / "server/lib/pushMessage.ts",
    ROOT / "server/lib/pushSubscriptions.ts",
    *(JOBS / f"{module}.rs" for module in MODULES),
    *(JOBS / f"{module}_tests.rs" for module in MODULES),
)
PINNED_HASHES: tuple[str, ...] = (
    "afa75341dde6e22d9e234a95ed32b16e6d62790efac7658590c1bd661779bbe6",
    "0ffb3dc8f3e8fbe621aaf561dac17b5e00d7a7c0ddfb5cbfd6bd0699d203df3f",
    "cc97070ee0ec110c0c178a996eadf98b29625a069d4168572aeca36d1913b45c",
    "f190f291d20b10275dc82f5164d7497889f1bc84bc4214ecbf035a3d14c904c3",
    "e86ca26ec9c3b4f05f8e935658dcf5ee92dfc90a8c463a62cb4eb9b710cd2127",
    "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    "c8279a68867946c9fce46a0d09cf30c896730d352fb24a9e221277f550328980",
    "9a663e13c1ed1faae6d7f4c5e3d632e2c089e389fc10c7c93e2c27f4c536e782",
    "dae37438d63f77378a1d5c9d5b42955c0cacf76b9d656ee341c8f68adc4db3a8",
    "31742def17ee03a8c5d8535e936c7dbd4700285448fa3feaf23ff8ae54c18161",
    "178f40fbd4cc72d0cee4f4fdfa6db81c6d57d4551dbe2f892e737be5949223fb",
    "81e921295bbf03d876bd5dd5dd41f12d56eeff0d176bfa6b78fb36b0a068e0a5",
    "faf8e6bfe6171d235c12f3eb4f5fb34a62c038de1175204cc4648ddc1f06df20",
    "27e41a8a8f34e90e1a7541861bfe873c53aab28deb04ccd6ba029ccab877a3df",
    "ef40f9df10f0362b33f9112dd76c20d1825116084e896198dc085002340f2771",
    "4615bf549d2a7caf6a530c3f3be0d56eafa21c84128ac56c9d2ea9af1e6c5aa1",
    "5e0a4c46ecf713dc0b5ddec0457c4b600f7be903c2f1e4f7b28d38011c8081cf",
)
FOCUSED_COUNTS: tuple[int, ...] = (11, 7, 7, 4)


def digest(path: Path) -> str:
    """Hash one frozen source artifact."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def parent() -> dict[str, object]:
    """Load the exact accepted notification checker helpers."""
    return runpy.run_path(str(PARENT_CHECK), run_name="recipient_parent")


def verify_pins() -> None:
    """Reject any change to the source owners or accepted dependency evidence."""
    # no partially pinned implementation can be reported as verified
    if len(PINNED_HASHES) != len(DIRECT_INPUTS):
        raise RuntimeError("notification recipient pins are not frozen")
    # recheck every direct artifact before executing any inherited helper
    for artifact, expected in zip(DIRECT_INPUTS, PINNED_HASHES, strict=True):
        if digest(artifact) != expected:
            raise RuntimeError(f"changed notification recipient input: {artifact}")
    parent()["verify_pins"]()


def harness_text() -> str:
    """Extend the accepted real category and forecast graph with held recipients."""
    base = parent()["harness_text"]()
    marker = "pub mod jobs {"
    # the exact inherited harness must expose the original module boundary
    if base.count(marker) != 1:
        raise RuntimeError("unexpected notification category harness")
    # the shared rule owner may already be included by the pinned category graph
    additions = [
        f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};'
        for module in MODULES
        if f"pub mod {module};" not in base
    ]
    return base.replace(marker, "\n".join((marker, *additions)), 1)


def check() -> None:
    """Require matching source traces and warning-denied test profiles."""
    verify_pins()
    helpers = parent()
    run = helpers["run"]
    rust = helpers["RUST"]
    node = helpers["NODE"]
    ruff = helpers["RUFF"]
    prettier = helpers["PRETTIER"]
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    run(node, "--check", ORACLE)
    run(node, prettier, "--check", ORACLE)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        *(JOBS / f"{module}.rs" for module in MODULES),
        *(JOBS / f"{module}_tests.rs" for module in MODULES),
    )
    source_trace = run(node, ORACLE)
    # source must establish all five observations deterministically
    if source_trace != run(node, ORACLE) or len(source_trace.splitlines()) != 5:
        raise RuntimeError("notification recipient source trace is not deterministic")
    recipient_trace, time_zone_trace = source_trace.rsplit("\n", 2)[:2]
    recipient_trace += "\n"
    time_zone_trace += "\n"
    if len(FOCUSED_COUNTS) != len(MODULES) or any(
        count <= 0 for count in FOCUSED_COUNTS
    ):
        raise RuntimeError("notification recipient test counts are not frozen")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-wsf-recipients-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(), encoding="utf-8")
        dependencies = helpers["capacity_graph"]()["compile_json_dependencies"](scratch)
        common = ("--edition=2024", "--test", "-Dwarnings", *dependencies, harness)
        run(
            rust / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "recipient.rmeta",
        )
        # compare actual Rust observations against fresh TypeScript output in both profiles
        for profile in ("0", "3"):
            binary = scratch / f"notification-recipients-{profile}"
            run(rust / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            # each module must run its reviewed, exact focused test count
            for module, count in zip(MODULES, FOCUSED_COUNTS, strict=True):
                result = run(binary, f"jobs::{module}::tests::", "--test-threads=1")
                if f"test result: ok. {count} passed; 0 failed" not in result:
                    raise RuntimeError(result)
            result = run(
                binary, "source_recipient_trace", "--nocapture", "--test-threads=1"
            )
            trace = (
                "\n".join(
                    line.split("TRACE ", 1)[1]
                    for line in result.splitlines()
                    if "TRACE " in line
                )
                + "\n"
            )
            if (
                "test result: ok. 1 passed; 0 failed" not in result
                or trace != recipient_trace
            ):
                raise RuntimeError(
                    f"recipient source trace mismatch:\n{result}\n{recipient_trace}"
                )
            result = run(
                binary, "source_rule_time_zone_trace", "--nocapture", "--test-threads=1"
            )
            trace = (
                "\n".join(
                    line.split("TRACE ", 1)[1]
                    for line in result.splitlines()
                    if "TRACE " in line
                )
                + "\n"
            )
            if (
                "test result: ok. 1 passed; 0 failed" not in result
                or trace != time_zone_trace
            ):
                raise RuntimeError(
                    f"rule timezone source trace mismatch:\n{result}\n{time_zone_trace}"
                )
    print(
        "WSF notification recipients: 5 exact source/Rust observations and "
        f"{sum(FOCUSED_COUNTS)} focused Rust tests passed in debug and optimized profiles"
    )


if __name__ == "__main__":
    verify_pins()
    # reuse the accepted no-network, read-only and volatile-output process boundary
    command = parent()["isolated_command"]()
    command[-1] = str(Path(__file__).resolve())
    subprocess.run(command, check=True, env=os.environ.copy())
    verify_pins()
