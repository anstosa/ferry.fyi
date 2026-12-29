#!/usr/bin/env python3
"""Compare current WSF source, recipient, launch, and provider traces.

The historical scalar-token checks keep their original paths and pins.
"""

import argparse
import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
GRAPH = JOBS.parent / "supporter_source_library_check.py"
ORACLE = JOBS / "wsf_notification_current_node_oracle.cjs"
LAUNCH = ROOT / "rust/runtime/launch.py"
PROVIDER_CASE = "push_runtime::account_provider_payloads_use_visible_envelopes"
CASES = (
    "wsf_notification_recipients::tests::source_recipient_trace",
    "wsf_bulletin_notifications::tests::source_bulletin_notification_trace",
    "wsf_short_refresh::tests::async_notifying_refresh_preserves_order_and_guard_custody",
    "wsf_short_refresh::tests::async_notification_failure_is_sequential_and_finalized",
    "wsf_short_refresh::tests::non_notifying_invocations_never_load_notification_modules",
)
SOURCE_LABELS = {
    "verified-recipients",
    "reverse-direction",
    "legacy-only-settings",
    "provider-payloads",
    "short-refresh-order",
    "bulletin-candidates",
}
MODULES = (
    "ownership", "schedule", "alert_subscription_rules", "alert_metadata_normalization",
    "push_queue_submit", "wsf_notification_dispatch", "wsf_notification_recipients",
    "wsf_bulletin_notifications", "wsf_short_refresh"
)


def isolated(*command: object, binary: Path | None = None) -> str:
    """Run a source replay or fixture with no listener or write access to the workspace."""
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
        "--chdir",
        str(ROOT),
    ]
    # mount the selected executable after the synthetic dev mount
    if binary:
        sandbox.extend(("--ro-bind", str(binary), "/tmp/fixture", "/tmp/fixture"))
    result = subprocess.run(
        [*sandbox, *(str(part) for part in command)],
        env={"HOME": "/nonexistent", "LC_ALL": "C", "PATH": "/usr/bin:/bin"},
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    # preserve source and assertion diagnostics
    if result.returncode:
        raise RuntimeError(result.stdout + result.stderr)
    return result.stdout


def parse_rows(output: str, prefix: str = "") -> dict:
    """Read uniquely labelled observations from source or a Rust test."""
    rows = {}
    # reject duplicate output rather than overriding a row
    for line in output.splitlines():
        # ignore test harness status lines
        if prefix and prefix not in line:
            continue
        key, value = json.loads(line.split(prefix, 1)[1] if prefix else line)
        # reject a check that reuses the same label with conflicting data
        if key in rows:
            raise RuntimeError(f"duplicate WSF observation {key}")
        rows[key] = value
    return rows


def rust_case(binary: Path, case: str, prefix: str = "CURRENT ") -> dict:
    """Run one specific passing test and return its actual fixture data."""
    output = isolated("--exact", case, "--nocapture", "--test-threads=1", binary=binary)
    # prevent a zero-case run from satisfying the differential
    if "test result: ok. 1 passed; 0 failed; 0 ignored;" not in output:
        raise RuntimeError(output)
    return parse_rows(output, prefix)


def compare(app_binary: Path, runtime_binary: Path, expected: dict) -> None:
    """Compare all current fields including provider visibility and platform expiration."""
    actual = {}
    # keep each source case tied to its compiled Rust owner
    for case in CASES:
        full_case = "jobs::" + case
        rows = rust_case(app_binary, full_case)
        # prevent an unrelated focused case from silently disappearing
        if not rows or actual.keys() & rows.keys():
            raise RuntimeError(f"incomplete observations from {full_case}")
        actual.update(rows)
    actual["short-refresh-order"] = [
        actual.pop("short-success"),
        actual.pop("short-capture-error"),
        actual.pop("short-manual"),
    ]
    actual.update(rust_case(runtime_binary, PROVIDER_CASE, "TRACE "))
    # keep all transport payload fields and compare parsed JSON object order independently
    if actual != expected:
        raise RuntimeError(
            f"current WSF source and Rust differ\nNode: {expected}\nRust: {actual}"
        )


def source_crate(path: Path) -> None:
    """Compose only the actual Rust owners directly exercised by the source comparison."""
    contract = JOBS.parent / "contract"
    path.write_text("\n".join((
        "#![forbid(unsafe_code)]",
        "pub mod contract {",
        f'#[path = r"{contract / "generated_schedule.rs"}"] pub mod generated_schedule;',
        f'#[path = r"{contract / "generated_alert_subscriptions.rs"}"] pub mod generated_alert_subscriptions;',
        "pub use generated_schedule::Level;",
        "}",
        "pub mod jobs {",
        *(f'#[path = r"{JOBS / (module + ".rs")}"] pub mod {module};' for module in MODULES),
        "}",
        "pub use jobs::ownership;",
        ""
    )))


def check(runtime_debug: Path | None, runtime_optimized: Path | None) -> None:
    """Build current application tests and compare the linked runtime in both profiles."""
    graph = runpy.run_path(str(GRAPH))
    source = isolated(graph["NODE"], ORACLE)
    expected = parse_rows(source)
    # require the complete and deterministic current source roster
    if expected.keys() != SOURCE_LABELS or source != isolated(graph["NODE"], ORACLE):
        raise RuntimeError("incomplete or nondeterministic current WSF source")
    launch = runpy.run_path(str(LAUNCH))
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-current-wsf-"
    ) as directory:
        scratch = Path(directory)
        crate = scratch / "harness.rs"
        source_crate(crate)
        # exercise the pure source graph and linked runtime in both profiles
        for profile, supplied in (("0", runtime_debug), ("3", runtime_optimized)):
            app_binary = scratch / f"source-tests-{profile}"
            graph["run"](
                graph["RUST"] / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                "-C",
                f"opt-level={profile}",
                crate,
                "-o",
                app_binary,
            )
            # reuse explicitly supplied test artifacts from an existing qualified build
            if supplied:
                runtime_binary = supplied.resolve(strict=True)
            else:
                runtime_scratch = scratch / f"runtime-{profile}"
                runtime_scratch.mkdir()
                runtime_binary = launch["build"](
                    runtime_scratch, tests=True, optimized=profile == "3"
                )
            compare(app_binary, runtime_binary, expected)
            with runtime_binary.open("rb") as artifact:
                digest = hashlib.file_digest(artifact, "sha256").hexdigest()
            print(
                f"Current WSF opt-level={profile}: six source/Rust rows matched; runtime test SHA-256 {digest}",
                flush=True,
            )


def main() -> None:
    """Run the complete current recipient and launch differential."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--runtime-debug",
        type=Path,
        help="reuse a current debug runtime test executable",
    )
    parser.add_argument(
        "--runtime-optimized",
        type=Path,
        help="reuse a current optimized runtime test executable",
    )
    args = parser.parse_args()
    check(args.runtime_debug, args.runtime_optimized)


if __name__ == "__main__":
    main()
