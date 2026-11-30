#!/usr/bin/python3
"""Compare exact directional fare loader calendar bytes without live I/O."""

from __future__ import annotations

import hashlib
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[3]
SSR = ROOT / "rust/src/ssr"
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
BWRAP = pathlib.Path("/usr/bin/bwrap")
RUFF = pathlib.Path("/home/linuxbrew/.linuxbrew/bin/ruff")
STALE_FIXTURE = SSR / "snapshot_directional_stale_precedence_node_fixture.cjs"
OFF_CATALOG_FIXTURE = SSR / "snapshot_directional_off_catalog_mate_node_fixture.cjs"
TOOLS = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
STORE_SOURCES = {
    ROOT
    / "server/models/Route.ts": "d0f191f5d9077535489c559bf17e64ba4361afd5c688dda98911308082ba4a62",
    ROOT
    / "server/lib/wsf/updateTerminals.ts": "3a0a9b1b06c76dc37575ec0e7b39acb902de8c691e2de45ca723653d22cf9847",
}
SOURCES = (
    *STORE_SOURCES,
    ROOT / "server/ssr/publicSnapshot.ts",
    ROOT / "shared/contracts/ads.ts",
    ROOT / "shared/contracts/ssr.ts",
    ROOT / "shared/lib/ssrAdPlacement.ts",
    ROOT / "shared/lib/seo.ts",
    ROOT / "shared/lib/ssrCachePolicy.ts",
    ROOT / "shared/lib/ssrRoutes.ts",
    ROOT / "shared/lib/ssrSailingDay.ts",
    ROOT / "rust/src/contract/generated_schedule.rs",
    SSR / "query_policy.rs",
    SSR / "snapshot_camera_route_sources.rs",
    SSR / "snapshot_today_document.rs",
    SSR / "snapshot_terminal_projection.rs",
    SSR / "snapshot_directional_fare_source.rs",
    SSR / "snapshot_directional_fare_document.rs",
    SSR / "snapshot_directional_schedule_sources.rs",
    SSR / "snapshot_directional_schedule_document.rs",
    SSR / "snapshot_directional_schedule_loader.rs",
    SSR / "pacific_projection.rs",
    SSR / "snapshot_directional_fare_loader.rs",
    SSR / "snapshot_directional_fare_loader_tests.rs",
    SSR / "snapshot_directional_fare_loader_node_fixture.cjs",
    SSR / "snapshot_directional_fare_loader_check.py",
    STALE_FIXTURE,
    OFF_CATALOG_FIXTURE,
)
CASES = (
    "spring-before",
    "spring-after",
    "fall-before",
    "fall-after",
    "explicit-year-zero",
    "explicit-year-max",
)
NESTED_MODULES = (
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
    "snapshot_camera_route_sources",
    "snapshot_directional_fare_document",
    "snapshot_directional_fare_loader",
    "snapshot_directional_fare_source",
    "snapshot_directional_schedule_document",
    "snapshot_directional_schedule_loader",
    "snapshot_directional_schedule_sources",
    "snapshot_generation",
    "snapshot_home",
    "snapshot_notice_reads",
    "snapshot_identity",
    "snapshot_json",
    "snapshot_scalars",
    "snapshot_schedule_projection",
    "snapshot_terminal_projection",
    "snapshot_today",
    "snapshot_today_document",
    "supervisor",
)


# hash one pinned executable or source in bounded chunks
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic command with the scrubbed local environment
def run(
    command: list[str],
    environment: dict[str, str],
    *,
    data: str | None = None,
    capture: bool = False,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        command,
        cwd=ROOT,
        env=environment,
        input=data,
        text=True,
        capture_output=capture,
        check=True,
    )


# refuse silently changed compiler, linter or sandbox executables
for tool, expected in TOOLS.items():
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")
# provider route storage is the authority for rejecting raw self-pairs
for source, expected in STORE_SOURCES.items():
    # each store input is part of the raw identity authority
    if digest(source) != expected:
        raise SystemExit(f"unexpected terminal store source bytes: {source}")
# bind the shared actual loader extraction without editing its disjoint proof
if (
    digest(STALE_FIXTURE)
    != "8840b7cf1bb69ca983f1f5dd69f8347d23b281f6cb2c9899ab05b879dea2ae3c"
):
    raise SystemExit("directional stale precedence fixture changed")
# bind the shared final seo extraction without editing its disjoint proof
if (
    digest(OFF_CATALOG_FIXTURE)
    != "21b88f19bf58c61bd64b5d2367a084f5ef2f8c8328022a8a4d50de4dfa23781b"
):
    raise SystemExit("directional off-catalog mate fixture changed")

environment = {
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
    "TZ": "America/Los_Angeles",
}
module = SSR / "snapshot_directional_fare_loader.rs"
tests = SSR / "snapshot_directional_fare_loader_tests.rs"
fixture = SSR / "snapshot_directional_fare_loader_node_fixture.cjs"
checker = pathlib.Path(__file__)
module_text = module.read_text(encoding="utf-8")
tests_text = tests.read_text(encoding="utf-8")
# raw identity fences precede projections while race-only checks follow both
ordered_contract = (
    "validate_raw_selected_direction(admitted, selection, selected)?;",
    "project_terminal_source(selected.mate",
    "project_terminal_source(selected.terminal",
    "validate_projected_direction(",
    "get_public_fare_catalog(fare_request)",
    "let notices = services.read_notices().map_err(source_unavailable)?;",
    "validate_final_seo_mate(mate_identity.id)?;",
    "let mate = require_complete_terminal(mate)?;",
    "let terminal = require_complete_terminal(terminal)?;",
)
positions = [module_text.index(fragment) for fragment in ordered_contract]
# the source sequence is the parity guarantee under review
if positions != sorted(positions):
    raise SystemExit("directional fare loader race ordering changed")
# both race classes must prove converter precedence and the two-projection barrier
for required in (
    "ChangedSingleConverterUnavailable",
    "ChangedMultipleConverterUnavailable",
    "ChangedExplicitSingleConverterUnavailable",
    "changed_store_first_converter_failure_wins_before_late_checks",
    "changed_store_projects_both_before_integrity_without_secondary_ports",
    "off_catalog_implicit_mate_fails_only_after_complete_fare_effects",
    "off_catalog_fare_failure_short_circuits_notices_and_final_seo",
):
    # each test token binds one side of the canonical-store race
    if required not in tests_text:
        raise SystemExit(f"missing directional fare race contract: {required}")
with tempfile.TemporaryDirectory(
    prefix="ferry-directional-fare-loader.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
    run([str(RUFF), "format", "--check", "--no-cache", str(checker)], environment)
    run([str(RUFF), "check", "--no-cache", str(checker)], environment)
    run([str(NODE), "--check", str(fixture)], environment)
    run(
        [
            str(RUST / "rustfmt"),
            "--edition",
            "2024",
            "--check",
            str(module),
            str(tests),
        ],
        environment,
    )
    nested = temp / "production_root.rs"
    nested_lines = [
        "#![allow(dead_code, unused_imports)]",
        "#![forbid(unsafe_code)]",
        f'#[path = "{ROOT / "rust/src/contract/source_graph.rs"}"] mod contract;',
        "mod ssr {",
    ]
    # mount the same files under their production crate::ssr ancestry
    for name in NESTED_MODULES:
        nested_lines.append(f'#[path = "{SSR / f"{name}.rs"}"] mod {name};')
    nested_lines.extend(("}", "fn main() {}"))
    nested.write_text("\n".join(nested_lines) + "\n", encoding="utf-8")
    run(
        [
            str(RUST / "rustc"),
            "--edition",
            "2024",
            "-D",
            "warnings",
            str(nested),
            "-o",
            str(temp / "production-root"),
        ],
        environment,
    )
    # lint both the test and ordinary byte-oracle roots
    for arguments, output in (
        (("--test",), "tests.rmeta"),
        ((), "oracle.rmeta"),
    ):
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
                str(tests),
                "-o",
                str(temp / output),
            ],
            environment,
        )
    binaries = []
    # compile both test profiles from identical production source bytes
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
                str(tests),
                "-o",
                str(binary),
            ],
            environment,
        )
        binaries.append(binary)
    oracle = temp / "oracle"
    run(
        [
            str(RUST / "rustc"),
            "--edition",
            "2024",
            "-D",
            "warnings",
            str(tests),
            "-o",
            str(oracle),
        ],
        environment,
    )
    isolate = [
        "/usr/bin/timeout",
        "15s",
        "/usr/bin/setpriv",
        "--no-new-privs",
        "/usr/bin/unshare",
        "--user",
        "--map-current-user",
        "--net",
        "--pid",
        "--fork",
    ]
    # execute both profiles without network access and require the focused count
    for binary in binaries:
        result = run([*isolate, str(binary)], environment, capture=True)
        # both compiler profiles must execute the full focused inventory
        if "33 passed; 0 failed" not in result.stdout:
            raise SystemExit("directional fare loader test count changed")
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
        str(NODE),
        str(NODE),
        "--ro-bind",
        str(ROOT / "node_modules"),
        "/fixture/node_modules",
        "--ro-bind",
        str(ROOT / "server/ssr/publicSnapshot.ts"),
        "/fixture/publicSnapshot.ts",
        "--ro-bind",
        str(ROOT / "shared/contracts/ads.ts"),
        "/fixture/ads.ts",
        "--ro-bind",
        str(ROOT / "shared/contracts/ssr.ts"),
        "/fixture/ssr.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/ssrAdPlacement.ts"),
        "/fixture/ssrAdPlacement.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/seo.ts"),
        "/fixture/seo.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/ssrCachePolicy.ts"),
        "/fixture/ssrCachePolicy.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/ssrRoutes.ts"),
        "/fixture/ssrRoutes.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/ssrSailingDay.ts"),
        "/fixture/ssrSailingDay.ts",
        "--ro-bind",
        str(fixture),
        "/fixture/oracle.cjs",
        "--chdir",
        "/fixture",
        "--setenv",
        "LC_ALL",
        "C",
        "--setenv",
        "TZ",
        "America/Los_Angeles",
        "--setenv",
        "NODE_DISABLE_COMPILE_CACHE",
        "1",
        "--",
        str(NODE),
        "--max-old-space-size=128",
        "/fixture/oracle.cjs",
    ]
    inputs = run([*sandbox, "--inputs"], environment, capture=True).stdout
    expected_inputs = "".join(f"{case}\n" for case in CASES)
    # the inert fixture and checker must share one explicit case inventory
    if inputs != expected_inputs:
        raise SystemExit("directional fare loader case inventory drifted")
    node = run([*sandbox, "--observe"], environment, capture=True).stdout
    rust = run([*isolate, str(oracle)], environment, data=inputs, capture=True).stdout
    # retain divergent evidence only inside this unique temporary directory
    if node != rust:
        (temp / "node.txt").write_text(node, encoding="utf-8")
        (temp / "rust.txt").write_text(rust, encoding="utf-8")
        subprocess.run(
            [
                "/usr/bin/diff",
                "-u",
                "--label",
                "node",
                "--label",
                "rust",
                str(temp / "node.txt"),
                str(temp / "rust.txt"),
            ],
            check=False,
        )
        raise SystemExit("directional fare loader calendar bytes diverged")
    stale_sandbox = [
        "/usr/bin/timeout",
        "20s",
        "/usr/bin/setpriv",
        "--no-new-privs",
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
        "/dev/shm",
        "--tmpfs",
        "/tmp",
        "--chdir",
        str(ROOT),
        "--setenv",
        "NODE_DISABLE_COMPILE_CACHE",
        "1",
        "--",
        str(NODE),
        str(STALE_FIXTURE),
    ]
    stale = run(stale_sandbox, environment, capture=True).stdout
    # the actual TypeScript loader owns the race precedence under repair
    if stale != "actual directional stale-state precedence: 32 cases passed\n":
        raise SystemExit("actual directional stale-state precedence changed")
    off_catalog_sandbox = [*stale_sandbox[:-1], str(OFF_CATALOG_FIXTURE)]
    off_catalog = run(off_catalog_sandbox, environment, capture=True).stdout
    # the actual loader owns the final seo ordering after completed source effects
    if (
        off_catalog
        != "actual directional off-catalog mate precedence: 16 cases passed\n"
    ):
        raise SystemExit("actual directional off-catalog mate precedence changed")

print(
    f"directional fare loader: {len(CASES)} calendar cases matched; "
    "33 Rust tests passed in debug and optimized modes"
)
# record exact source evidence without mutating accepted dependencies
for source in SOURCES:
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
