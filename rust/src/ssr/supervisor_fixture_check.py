#!/usr/bin/env python3
"""Verify the renderer supervisor without launching the application."""

import hashlib
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[3]
SSR = ROOT / "rust/src/ssr"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
UNSHARE = Path("/usr/bin/unshare")
PINS = {
    UNSHARE: "41c65e55107cbbb1a1f6994784a938dd7dbbe255d1fea6b7a58ec96eabe382ef",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    Path("/home/ubuntu/n/bin/node"): (
        "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd"
    ),
}
ISOLATE = [str(UNSHARE), "--user", "--map-current-user", "--net"]
PID1 = ["--pid", "--fork", "--kill-child=SIGKILL"]
EXACT_GROUP_CASES = (
    "retires_same_group_descendant_within_shutdown",
    "detached_descendant_is_not_mistaken_for_group_retirement",
)


def check() -> None:
    """Use a separate PID namespace per case and never select host targets."""
    # refuse an unrecognized executable before compiling or executing fixtures
    for tool, expected in PINS.items():
        with tool.open("rb") as handle:
            if hashlib.file_digest(handle, "sha256").hexdigest() != expected:
                raise RuntimeError(f"unexpected fixture tool: {tool}")

    with TemporaryDirectory(dir="/dev/shm", prefix="ferry-ssr-fixture-check-") as path:
        scratch = Path(path)
        environment = {
            "HOME": path,
            "LC_ALL": "C",
            "NODE_OPTIONS": "--ferry-parent-only-invalid",
            "PATH": f"{RUST}:/usr/bin:/bin",
            "TMPDIR": path,
        }

        def run(*arguments: object, pid1: bool = True, timeout: int = 60) -> None:
            """Enforce no-network execution and a bounded namespace lifetime."""
            subprocess.run(
                [*ISOLATE, *(PID1 if pid1 else ()), *map(str, arguments)],
                check=True,
                cwd=ROOT,
                env=environment,
                timeout=timeout,
            )

        flags = ("--edition=2024", "-Dwarnings")
        kernel = SSR / "supervisor_fixture_kernel.rs"
        group = SSR / "supervisor_group_tests.rs"
        direct = SSR / "supervisor_tests.rs"
        library = scratch / "libferry_renderer_fixture_kernel.rlib"
        library_flags = (
            *flags,
            "--crate-name=ferry_renderer_fixture_kernel",
            "--crate-type=rlib",
            kernel,
        )
        run(
            RUST / "rustfmt",
            "--edition",
            "2024",
            "--config",
            "skip_children=true",
            "--check",
            SSR / "supervisor.rs",
            kernel,
            group,
        )
        run(
            RUST / "clippy-driver",
            *library_flags,
            "--emit=metadata",
            "-o",
            scratch / "kernel.rmeta",
        )
        run(RUST / "rustc", *library_flags, "-o", library)
        link = (
            "--cfg",
            "ferry_renderer_linux_fixture",
            "--extern",
            f"ferry_renderer_fixture_kernel={library}",
        )
        # compile fixed sources only; general source graphs do not link the fixture kernel
        for source in (group, direct):
            group_flag = (
                ("--cfg", "ferry_renderer_group_fixture") if source == group else ()
            )
            test_flags = (*flags, "--test", *link, *group_flag, source)
            run(
                RUST / "clippy-driver",
                *test_flags,
                "--emit=metadata",
                "-o",
                scratch / "fixture.rmeta",
            )
            # prove the fixture in both unoptimized and optimized code
            for profile in ("0", "2"):
                binary = scratch / f"{source.stem}-{profile}"
                run(RUST / "rustc", *test_flags, f"-Copt-level={profile}", "-o", binary)
                if source == direct:
                    run(binary, "--test-threads=1", timeout=20)
                    continue
                run(
                    binary,
                    "--test-threads=1",
                    "--exact",
                    "rejects_group_supervision_outside_private_pid1",
                    pid1=False,
                    timeout=5,
                )
                # tear down the namespace on exit or timeout even if an assertion fails
                for case in EXACT_GROUP_CASES:
                    run(binary, "--test-threads=1", "--exact", case, timeout=5)
        admission = scratch / "admission"
        run(
            RUST / "rustc",
            *flags,
            "--test",
            *link,
            SSR / "admission_tests.rs",
            "-o",
            admission,
        )
        run(admission, "--test-threads=1", timeout=25)


if __name__ == "__main__":
    check()
