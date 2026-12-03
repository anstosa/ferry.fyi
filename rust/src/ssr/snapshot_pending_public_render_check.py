#!/usr/bin/python3
"""Check the unmounted pending snapshot to renderer handoff."""

from __future__ import annotations

import hashlib
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[3]
SSR = ROOT / "rust/src/ssr"
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
BWRAP = pathlib.Path("/usr/bin/bwrap")
RUFF = pathlib.Path("/home/linuxbrew/.linuxbrew/bin/ruff")
TOOLS = {
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
MODULE = SSR / "snapshot_pending_public_render.rs"
TESTS = SSR / "snapshot_pending_public_render_tests.rs"
CHECKER = pathlib.Path(__file__)
ACCEPTED_DEPENDENCIES = {
    SSR
    / "admission.rs": "e46d2d8d8508237d9a4a84f3cd327b672332c39ec0ca7bd452301336e75008f3",
    SSR
    / "document_cache_fill.rs": "706c409db7eb191afdad9408ece67d03447ae5dd6030534def1c32a149a469e4",
    SSR
    / "document_render.rs": "ce4643ce9a27ccbc188499d29919661a9937f4cdaa78ca9ea33834d30920833b",
    SSR
    / "render_request.rs": "328e882f501db33516d3a42739a580d9d726765e2c7ae03801ed16b05ebfdfef",
    SSR
    / "route_match.rs": "2e06abd8a8d4fc044332dd4862006e34112872a9ad0370637a22828c8f6f9d68",
    SSR
    / "snapshot_pending_public_dispatch.rs": "0ce1aed03a2ff1c93ea124a60fc7c26d8e79aec254d7592009dbd023c8305f59",
    SSR
    / "snapshot_pending_public_dispatch_tests.rs": "2dcacfca4ec98a236b67672804398d818e60990c570d7c1916d8b89ef0d2c666",
    SSR
    / "snapshot_pending_public_dispatch_check.py": "5488e06465713569512fdcef46e3922af6faae99eb4713f1daeb0db2a438a957",
}
SSR_MODULES = (
    "admission",
    "canonical_resolver",
    "document_admission",
    "document_cache",
    "document_cache_fill",
    "document_render",
    "pacific_projection",
    "protocol",
    "query_policy",
    "render_request",
    "route_match",
    "snapshot_camera_frames_projection",
    "snapshot_camera_frames_source",
    "snapshot_camera_route",
    "snapshot_camera_route_loader",
    "snapshot_camera_route_sources",
    "snapshot_directional_alert_documents",
    "snapshot_directional_alert_loader",
    "snapshot_directional_fare_document",
    "snapshot_directional_fare_loader",
    "snapshot_directional_fare_source",
    "snapshot_directional_schedule_document",
    "snapshot_directional_schedule_loader",
    "snapshot_directional_schedule_sources",
    "snapshot_fixed_loader",
    "snapshot_fixed_routes",
    "snapshot_generation",
    "snapshot_home",
    "snapshot_notice_reads",
    "snapshot_home_loader",
    "snapshot_identity",
    "snapshot_json",
    "snapshot_leaderboard_document",
    "snapshot_leaderboard_loader",
    "snapshot_leaderboard_sources",
    "snapshot_pending_public_dispatch",
    "snapshot_pending_public_render",
    "snapshot_route_map_document",
    "snapshot_route_map_loader",
    "snapshot_route_map_vessels",
    "snapshot_scalars",
    "snapshot_schedule_projection",
    "snapshot_terminal_details_document",
    "snapshot_terminal_details_loader",
    "snapshot_terminal_projection",
    "snapshot_today",
    "snapshot_today_document",
    "snapshot_today_loader",
    "supervisor",
)


# hash one pinned input in bounded chunks
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep installed-tool validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic local command
def run(
    command: list[str],
    environment: dict[str, str],
    *,
    capture: bool = False,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        command,
        cwd=ROOT,
        env=environment,
        text=True,
        capture_output=capture,
        check=True,
    )


# write a production-shaped crate ancestry without mounting it
def write_nested_root(path: pathlib.Path) -> None:
    lines = [
        "#![allow(dead_code)]",
        "#![allow(clippy::duplicate_mod)]",
        "#![forbid(unsafe_code)]",
        "#[allow(unused_imports)]",
        f'#[path = "{ROOT / "rust/src/contract/source_graph.rs"}"]',
        "mod contract;",
        "mod ssr {",
    ]
    # compile every direct dispatcher dependency under crate::ssr
    for module in SSR_MODULES:
        lines.extend(
            (
                f'    #[path = "{SSR / f"{module}.rs"}"]',
                f"    pub mod {module};",
            )
        )
    lines.extend(("}", "fn main() {}", ""))
    path.write_text("\n".join(lines), encoding="utf-8")


# refuse changed compiler, linter, or sandbox authority
for tool, expected in TOOLS.items():
    # every executable participates in the frozen proof
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

# bind this seam to the reviewed dispatcher and renderer boundaries
for source, expected in ACCEPTED_DEPENDENCIES.items():
    # accepted bytes cannot drift beneath this source-only handoff
    if digest(source) != expected:
        raise SystemExit(f"unexpected accepted source bytes: {source}")

module_text = MODULE.read_text(encoding="utf-8")
for required in (
    "selected_ad.as_ref().map(|binding| ExpectedPublicAd",
    "load_pending_public_snapshot(request, selected_ad, editorial, loaders)",
    "dispatch_error = Some(error)",
    "PendingPublicSnapshotDispatchError::Owner { failure, .. } => failure",
    "PendingPublicSnapshotRenderError::Dispatch(error)",
    "rendered.map_err(PendingPublicSnapshotRenderError::Render)",
):
    # retain exact serving, dispatch, and two-class render custody
    if required not in module_text:
        raise SystemExit(f"missing pending render contract: {required}")
for prohibited in ("fallback", "retry", "ProvisionalFixtureRendererSupervisor"):
    # no alternate owner or real renderer process enters this isolated seam
    if prohibited in module_text:
        raise SystemExit(f"unexpected pending render escape path: {prohibited}")

environment = {
    "HOME": "/nonexistent",
    "LC_ALL": "C",
    "PATH": "/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
with tempfile.TemporaryDirectory(
    prefix="ferry-pending-public-render.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
    run([str(RUFF), "format", "--check", "--no-cache", str(CHECKER)], environment)
    run([str(RUFF), "check", "--no-cache", str(CHECKER)], environment)
    run(
        [
            str(RUST / "rustfmt"),
            "--edition",
            "2024",
            "--check",
            str(MODULE),
            str(TESTS),
        ],
        environment,
    )
    # lint ordinary and test roots so neither path hides warnings
    for arguments, output in (((), "ordinary.rmeta"), (("--test",), "tests.rmeta")):
        run(
            [
                str(RUST / "clippy-driver"),
                "--edition",
                "2024",
                *arguments,
                "-D",
                "warnings",
                "--emit",
                "metadata",
                str(TESTS),
                "-o",
                str(temp / output),
            ],
            environment,
        )
    binaries = []
    # compile both execution profiles from the same focused test root
    for name, optimization in (("debug", []), ("optimized", ["-O"])):
        binary = temp / f"tests-{name}"
        run(
            [
                str(RUST / "rustc"),
                "--edition",
                "2024",
                "--test",
                "-D",
                "warnings",
                *optimization,
                str(TESTS),
                "-o",
                str(binary),
            ],
            environment,
        )
        binaries.append(binary)
    nested = temp / "nested.rs"
    write_nested_root(nested)
    run(
        [
            str(RUST / "rustc"),
            "--edition",
            "2024",
            "-D",
            "warnings",
            "--emit",
            "metadata",
            str(nested),
            "-o",
            str(temp / "nested.rmeta"),
        ],
        environment,
    )
    # execute each binary with only its read-only runtime tree and no network
    for binary in binaries:
        sandbox = [
            "/usr/bin/timeout",
            "20s",
            "/usr/bin/setpriv",
            "--no-new-privs",
            str(BWRAP),
            "--unshare-user",
            "--unshare-net",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--size",
            "1048576",
            "--tmpfs",
            "/",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            "--dev",
            "/dev",
            "--ro-bind",
            str(binary),
            "/fixture/tests",
            "--chdir",
            "/fixture",
            "--setenv",
            "HOME",
            "/nonexistent",
            "--setenv",
            "LC_ALL",
            "C",
            "--setenv",
            "TZ",
            "UTC",
            "--",
            "/fixture/tests",
        ]
        result = run(sandbox, environment, capture=True)
        if "24 passed; 0 failed" not in result.stdout:
            raise SystemExit("pending render test count changed")

print(
    "pending public render: dispatcher and validated renderer handoff verified; "
    "24 Rust tests passed in debug and optimized modes"
)
for source in (*ACCEPTED_DEPENDENCIES, MODULE, TESTS, CHECKER):
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
