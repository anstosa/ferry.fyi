#!/usr/bin/env python3
"""Verify camera document mutation parity without physical storage effects."""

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
ORACLE = API / "camera_diagnostic_document_mutation_node_fixture.cjs"
LABEL = "camera diagnostic document mutation wire"
SOURCES = (
    API / "camera_diagnostic_document_mutation.rs",
    API / "camera_diagnostic_document_mutation_wire.rs",
    API / "camera_diagnostic_document_mutation_wire_tests.rs",
)


def write_crate(path: Path) -> None:
    """Compose only the mutation owner and its existing shared dependencies."""
    path.write_text(
        "\n".join(
            (
                "#![forbid(unsafe_code)]",
                f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;',
                "pub mod ssr {",
                f'#[path = r"{SRC / "ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars;',
                "}",
                "pub mod http {",
                f'#[path = r"{HTTP / "api_policy.rs"}"] pub mod api_policy;',
                "#[allow(dead_code)]",
                f'#[path = r"{HTTP / "application_auth.rs"}"] pub mod application_auth;',
                "#[allow(dead_code)]",
                f'#[path = r"{HTTP / "application_owner.rs"}"] pub mod application_owner;',
                f'#[path = r"{HTTP / "js_safe_integer.rs"}"] pub mod js_safe_integer;',
                f'#[path = r"{HTTP / "rate_limit.rs"}"] pub mod rate_limit;',
                f'#[path = r"{HTTP / "camera_diagnostic_rate.rs"}"] pub mod camera_diagnostic_rate;',
                f'#[path = r"{HTTP / "buffered_response.rs"}"] pub mod buffered_response;',
                f'#[path = r"{HTTP / "freshness.rs"}"] pub mod freshness;',
                f'#[path = r"{HTTP / "http_entity_digest.rs"}"] pub mod http_entity_digest;',
                "}",
                "pub mod api {",
                "#[allow(dead_code)]",
                f'#[path = r"{API / "public_schedule_json.rs"}"] pub mod public_schedule_json;',
                f'#[path = r"{API / "public_read_wire.rs"}"] pub mod public_read_wire;',
                f'#[path = r"{API / "camera_diagnostic_reads.rs"}"] pub mod camera_diagnostic_reads;',
                f'#[path = r"{API / "camera_diagnostic_document_mutation.rs"}"] pub mod camera_diagnostic_document_mutation;',
                f'#[path = r"{API / "camera_diagnostic_document_mutation_wire.rs"}"] pub mod camera_diagnostic_document_mutation_wire;',
                "}",
            )
        )
        + "\n",
        encoding="utf-8",
    )


def marked_lines(output: str) -> list[str]:
    """Extract one complete ordered exact-byte protocol."""
    opener = f"{LABEL} begin\n"
    closer = f"\n{LABEL} end"
    # partial output cannot establish source parity
    if output.count(opener) != 1 or output.count(closer) != 1:
        raise RuntimeError(f"incomplete mutation protocol:\n{output}")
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
        dir="/dev/shm", prefix="ferry-camera-document-mutation-"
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
        # require all four normal source cases and deterministic observations
        if len(expected) != 4 or expected != run(sandbox, NODE, ORACLE).splitlines():
            raise RuntimeError(f"unexpected mutation source observations: {expected!r}")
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
                "api::camera_diagnostic_document_mutation_wire::tests",
                "--test-threads=1",
                "--nocapture",
            )
            count = re.search(r"test result: ok\. (\d+) passed; 0 failed", result)
            # all six application, limiter, owner, validation, and wire checks must complete
            if count is None or int(count[1]) != 6:
                raise RuntimeError(f"unexpected focused mutation tests:\n{result}")
            actual = marked_lines(result)
            if actual != expected:
                raise RuntimeError(
                    f"camera document mutation mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Camera diagnostic document mutation: four actual TypeScript observations matched Rust opt0/opt3; six focused tests/profile and strict Clippy passed"
        )


if __name__ == "__main__":
    try:
        check()
    except (RuntimeError, subprocess.CalledProcessError) as error:
        print(error)
        raise SystemExit(1) from error
