#!/usr/bin/env python3
"""Verify owner capture lifecycle parity without physical capture effects."""

from __future__ import annotations

import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
HTTP = SRC / "http"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
PRETTIER = ROOT / "node_modules/prettier/bin/prettier.cjs"
ORACLE = API / "camera_capture_mutation_node_fixture.cjs"
LABEL = "camera capture mutation wire"
SOURCES = (
    API / "camera_capture_mutation.rs",
    API / "camera_capture_mutation_wire.rs",
    API / "camera_capture_mutation_wire_tests.rs",
)


def module(directory: Path, name: str) -> str:
    """Mount one actual reviewed source file."""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def write_crate(path: Path) -> None:
    """Compose the capture route and its existing shared boundaries."""
    path.write_text(
        "#![forbid(unsafe_code)]\n"
        f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
        "pub mod ssr {\n"
        + module(SRC / "ssr", "snapshot_scalars")
        + "}\npub mod http {\n"
        # standalone production compilation excludes owner test introspection
        + "#[allow(dead_code)]\n"
        + module(HTTP, "application_owner")
        + "".join(
            module(HTTP, name)
            for name in (
                "application_auth",
                "api_policy",
                "js_safe_integer",
                "rate_limit",
                "camera_diagnostic_rate",
                "buffered_response",
                "freshness",
                "http_entity_digest",
            )
        )
        + "}\npub mod api {\n"
        # these shared writers expose additional methods used by other route owners
        + "#[allow(dead_code)]\n"
        + module(API, "public_schedule_json")
        + module(API, "public_read_wire")
        + module(API, "camera_diagnostic_reads")
        + module(API, "camera_diagnostic_document_mutation")
        + module(API, "camera_capture_validation")
        + module(API, "camera_capture_mutation")
        + module(API, "camera_capture_mutation_wire")
        + "}\n",
        encoding="utf-8",
    )


def marked_lines(output: str) -> list[str]:
    """Extract one complete ordered exact-byte protocol."""
    opener = f"{LABEL} begin\n"
    closer = f"\n{LABEL} end"
    # partial output cannot establish source parity
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(f"incomplete capture protocol:\n{output}")
    return output.split(opener, 1)[1].split(closer, 1)[0].splitlines()


def run(sandbox: list[str], *command: object) -> str:
    """Run one networkless command and retain complete failure diagnostics."""
    completed = subprocess.run(
        [*sandbox, *map(str, command)],
        cwd=ROOT,
        check=False,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    # surface the exact failing command and its complete output
    if completed.returncode:
        raise RuntimeError(f"{' '.join(map(str, command))}:\n{completed.stdout}")
    return completed.stdout


def check() -> None:
    """Compare actual TypeScript and Rust in both compiler profiles."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-camera-capture-mutation-"
    ) as temporary:
        scratch = Path(temporary)
        crate = scratch / "route.rs"
        write_crate(crate)
        sandbox = [
            "/usr/bin/bwrap",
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
            "--bind",
            temporary,
            temporary,
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "PATH=/usr/bin:/bin",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            f"TMPDIR={temporary}",
        ]
        expected = run(sandbox, NODE, ORACLE).splitlines()
        # require every lifecycle success/error pair and deterministic observations
        if len(expected) != 9 or expected != run(sandbox, NODE, ORACLE).splitlines():
            raise RuntimeError(f"unexpected capture source observations: {expected!r}")
        run(sandbox, NODE, "--check", ORACLE)
        run(sandbox, NODE, PRETTIER, "--check", ORACLE)
        for source in SOURCES:
            run(
                sandbox,
                RUST / "rustfmt",
                "--edition",
                "2024",
                "--config",
                "skip_children=true",
                "--check",
                source,
            )
        for profile in ("0", "3"):
            number = scratch / f"libjs_number_text_{profile}.rlib"
            run(
                sandbox,
                RUST / "rustc",
                "--edition=2024",
                "--crate-name=js_number_text",
                "--crate-type=rlib",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                ROOT / "rust/spikes/js_number_text.rs",
                "-o",
                number,
            )
            common = (
                "--edition=2024",
                "-Dwarnings",
                crate,
                "-L",
                f"dependency={scratch}",
                "--extern",
                f"js_number_text={number}",
            )
            # keep production and test forms warning-free under strict Clippy
            for mode in ("--crate-type=rlib", "--test"):
                run(
                    sandbox,
                    RUST / "clippy-driver",
                    *common,
                    mode,
                    "--emit=metadata",
                    "-o",
                    scratch / "route.rmeta",
                )
            binary = scratch / f"route-{profile}"
            run(
                sandbox,
                RUST / "rustc",
                *common,
                "--test",
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            result = run(
                sandbox,
                binary,
                "api::camera_capture_mutation_wire::tests",
                "--test-threads=1",
                "--nocapture",
            )
            count = re.search(r"test result: ok\. (\d+) passed; 0 failed", result)
            # all wire, ordering, owner, fallback and dual-limiter tests must complete
            if count is None or int(count[1]) != 7:
                raise RuntimeError(f"unexpected focused capture tests:\n{result}")
            actual = marked_lines(result)
            if actual != expected:
                raise RuntimeError(
                    f"camera capture mutation mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Camera capture mutation: nine actual TypeScript observations matched Rust opt0/opt3; seven focused tests/profile and strict Clippy passed"
        )


if __name__ == "__main__":
    try:
        check()
    except (RuntimeError, subprocess.CalledProcessError) as error:
        print(error)
        raise SystemExit(1) from error
