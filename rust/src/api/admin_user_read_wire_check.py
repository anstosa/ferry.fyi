#!/usr/bin/env python3
"""Compare actual owner user-read controller bytes against Rust wire adapters without I/O."""

import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SRC = ROOT / "rust/src"
API = SRC / "api"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = "/usr/bin/bwrap"


def module(directory: Path, name: str) -> str:
    """Mount an actual reviewed source file rather than a fixture implementation."""
    return f'#[path = r"{directory / (name + ".rs")}"] pub mod {name};\n'


def check() -> None:
    """Run source parity and both compiler profiles in bounded temporary storage."""
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-admin-user-wire-"
    ) as temp:
        scratch = Path(temp)
        crate = scratch / "routes.rs"
        crate.write_text(
            "#![forbid(unsafe_code)]\n"
            f'#[path = r"{SRC / "contract/source_graph.rs"}"] pub mod contract;\n'
            "pub mod ssr {\n"
            + module(SRC / "ssr", "snapshot_scalars")
            + "}\npub mod http {\n"
            + "".join(
                module(SRC / "http", name)
                for name in (
                    "application_auth",
                    "admin_typed_confirmation",
                    "application_owner",
                    "cache",
                    "buffered_response",
                    "freshness",
                    "http_entity_digest",
                )
            )
            + "}\npub mod discovery {\n"
            + "pub use crate::http::cache;\n"
            + module(SRC / "discovery", "selection")
            + module(SRC / "discovery", "robots")
            + "}\npub mod jobs {\n"
            + '#[expect(clippy::duplicate_mod, reason = "standalone owner retains canonical scalar source")]\n'
            + module(SRC / "jobs", "alert_metadata_normalization")
            + module(SRC / "jobs", "alert_subscription_rules")
            + "}\npub mod persistence {\n"
            + module(SRC / "persistence", "admin_user_support_sql")
            + "}\npub mod api {\n"
            + module(API, "admin_user_support")
            + module(API, "admin_users_list")
            + module(API, "admin_user_read_wire")
            + module(API, "admin_feature_policy")
            + module(API, "admin_feature_route_wire")
            + module(API, "admin_legacy_feature_route")
            + module(API, "public_content_read")
            + module(API, "public_feature_read")
            + module(API, "public_features")
            + module(API, "alert_metadata_wire")
            # the read adapters need only the shared JSON writer subset
            + "#[allow(dead_code)]\n"
            + module(API, "public_schedule_json")
            + module(API, "public_read_wire")
            + "}\n",
            encoding="utf-8",
        )
        sandbox = [
            BWRAP,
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
            temp,
            temp,
            "--chdir",
            str(ROOT),
            "--",
            "/usr/bin/env",
            "-i",
            "PATH=/usr/bin:/bin",
            "HOME=/nonexistent",
            "LC_ALL=C",
            "NODE_DISABLE_COMPILE_CACHE=1",
            f"TMPDIR={temp}",
        ]

        def run(*args: object) -> str:
            """Capture one isolated command, preserving its failure output."""
            return subprocess.check_output(
                [*sandbox, *map(str, args)], text=True, stderr=subprocess.STDOUT
            )

        oracle = API / "admin_user_read_wire_node_fixture.cjs"
        expected = run(NODE, oracle).splitlines()
        # ensure no missing or nondeterministic actual controller observations
        if len(expected) != 17 or expected != run(NODE, oracle).splitlines():
            raise RuntimeError("unexpected owner read source observations")
        for profile in ("0", "3"):
            libraries = ["-L", f"dependency={scratch}"]
            # compile the already-authoritative in-repo JSON view under the same profile
            for name in ("js_number_text", "js_json_text"):
                output = scratch / f"lib{name}.rlib"
                run(
                    RUST / "rustc",
                    "--edition=2024",
                    "--crate-type=rlib",
                    "-Dwarnings",
                    "-C",
                    f"opt-level={profile}",
                    *libraries,
                    ROOT / f"rust/spikes/{name}.rs",
                    "-o",
                    output,
                )
                libraries.extend(("--extern", f"{name}={output}"))
            common = ("--edition=2024", "-Dwarnings", *libraries, crate)
            for mode in ("--crate-type=rlib", "--test"):
                run(
                    RUST / "clippy-driver",
                    *common,
                    mode,
                    "--emit=metadata",
                    "-o",
                    scratch / "route.rmeta",
                )
            binary = scratch / "route"
            run(
                RUST / "rustc",
                *common,
                "--test",
                "-C",
                f"opt-level={profile}",
                "-o",
                binary,
            )
            result = run(
                binary,
                "api::admin_user_read_wire::tests::",
                "--test-threads=1",
                "--nocapture",
            )
            actual = (
                result.split("admin user wire begin\n", 1)[1]
                .split("\nadmin user wire end", 1)[0]
                .splitlines()
            )
            feature = run(
                binary,
                "api::admin_feature_route_wire::tests::",
                "--test-threads=1",
                "--nocapture",
            )
            actual.extend(
                feature.split("admin feature wire begin\n", 1)[1]
                .split("\nadmin feature wire end", 1)[0]
                .splitlines()
            )
            legacy = run(
                binary,
                "api::admin_legacy_feature_route::tests::",
                "--test-threads=1",
                "--nocapture",
            )
            actual.extend(
                legacy.split("admin legacy feature wire begin\n", 1)[1]
                .split("\nadmin legacy feature wire end", 1)[0]
                .splitlines()
            )
            # compare status, body, length, etag, headers and exact body order
            if actual != expected:
                raise RuntimeError(
                    f"admin user read wire mismatch: {actual!r} != {expected!r}"
                )
        print(
            "Admin user/feature wire: seventeen actual TypeScript observations matched Rust opt0/opt3; strict Clippy passed"
        )


if __name__ == "__main__":
    try:
        check()
    except subprocess.CalledProcessError as error:
        print(error.output)
        raise SystemExit(error.returncode) from error
