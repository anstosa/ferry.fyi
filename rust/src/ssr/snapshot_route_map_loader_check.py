#!/usr/bin/python3
"""Check the complete typed route-map loader without live source I/O."""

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
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
TOOLS = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
MODULE = SSR / "snapshot_route_map_loader.rs"
TESTS = SSR / "snapshot_route_map_loader_tests.rs"
FIXTURE = SSR / "snapshot_route_map_loader_node_fixture.cjs"
CHECKER = pathlib.Path(__file__)
ACTUAL_SOURCES = {
    ROOT
    / "server/ssr/documentRuntime.ts": "2b8ae25f1a6db8734116359830c6a2985042b1c50a51e305f929206360ea9354",
    ROOT
    / "server/ssr/publicSnapshot.ts": "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    ROOT
    / "shared/lib/ssrSailingDay.ts": "887c3c5db2cd3e0a2b84391c93ffad848af47bcb6a3c66975fb5849716ecdc0b",
    ROOT
    / "shared/lib/ssrRoutes.ts": "0012e42a6ed9a0bb3ce79ad9a20254496ed30e63547956497940be89e66d4e4f",
    SSR
    / "snapshot_directional_off_catalog_mate_node_fixture.cjs": "21b88f19bf58c61bd64b5d2367a084f5ef2f8c8328022a8a4d50de4dfa23781b",
}
ACCEPTED_DEPENDENCIES = {
    SSR
    / "canonical_resolver.rs": "4691bfb5d2c923abe0923fed13c73d6cfe61d4f7e90bb370bae5af247414b875",
    SSR
    / "document_render.rs": "ce4643ce9a27ccbc188499d29919661a9937f4cdaa78ca9ea33834d30920833b",
    SSR
    / "route_match.rs": "6d0bf3843eb47932ebb46e4ddd5457a8764d181033be9b34600ff7968c5df42c",
    SSR
    / "snapshot_directional_schedule_loader.rs": "fb054392d4dfba28d378b227cad4d3cf5bf5711a0a251df3123fdc822ca42f9e",
    SSR
    / "snapshot_route_map_document.rs": "edc485c2c983f8ae251b1786af0fb889487649088c2ce9533bc2fbe447375753",
    SSR
    / "snapshot_route_map_vessels.rs": "856abc0b3a20cb6c95aa230e44bf92be9823cb8c6ce12896b43295a44604f3bc",
    SSR
    / "snapshot_terminal_projection.rs": "14a8739315d5bf1d25bde880838fd1b048178b1c42eaad2b45ddb1702c3207f5",
}
CASES = """value
empty
not-found
refreshing
warming
schedule-failure
directory-failure
notices-failure
"""


# hash one executable or reviewed source in bounded chunks
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic command with a scrubbed environment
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


# refuse silently changed compilers, parsers, linters or sandbox executables
for tool, expected in TOOLS.items():
    # every executable is part of the frozen validation authority
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

# bind this loader review to the extracted TypeScript and accepted Rust slices
for source, expected in (*ACTUAL_SOURCES.items(), *ACCEPTED_DEPENDENCIES.items()):
    # accepted bytes cannot drift underneath this isolated author slice
    if digest(source) != expected:
        raise SystemExit(f"unexpected accepted source bytes: {source}")

module_text = MODULE.read_text(encoding="utf-8")
# keep query ownership, response validation and source ordering explicit
if (
    "match.query.values.date" in module_text
    or "ad_placement_binding: None" not in module_text
):
    raise SystemExit("route-map no-query or no-ad contract changed")
if not (
    module_text.index("validate_schedule(schedule, schedule_request)?;")
    < module_text.index(".read_vessel_directory()")
    and module_text.index("input.date == request.date")
    < module_text.index("ValidatedMapSchedule::Available, input.assigned_vessel_ids")
):
    raise SystemExit("assigned vessel use precedes the response echo")
if module_text.index("project_route_map_vessels") > module_text.rindex("read_notices"):
    raise SystemExit("notices no longer follow vessel-source settlement")
if not (
    module_text.index("project_terminal_source(selected.mate")
    < module_text.index("project_terminal_source(selected.terminal")
    < module_text.index("validate_current_cardinality(admitted, selected)?")
    < module_text.index(".with_cached_schedule(schedule_request,")
):
    raise SystemExit("late map cardinality no longer follows both projections")
cardinality_text = module_text.split("fn validate_current_cardinality", 1)[1].split(
    "/// Validate available response", 1
)[0]
# late redirects cross the document boundary as integrity rather than source loss
if (
    "SnapshotLoadFailure::Integrity" not in cardinality_text
    or "SnapshotLoadFailure::Unavailable" in cardinality_text
):
    raise SystemExit("late map cardinality failure class changed")
if not (
    module_text.index("let notices = services.read_notices()")
    < module_text.index("validate_final_implicit_mate_slug(admitted, mate_id)?")
    < module_text.index("let mate = require_complete_terminal(mate)?;")
    < module_text.index("let terminal = require_complete_terminal(terminal)?;")
    < module_text.index("notices.with_notices(")
    < module_text.rindex("produce_route_map_document")
):
    raise SystemExit("final map SEO no longer follows all owned sources")

environment = {
    "HOME": "/nonexistent",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
with tempfile.TemporaryDirectory(
    prefix="ferry-route-map-loader.", dir="/dev/shm"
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
    run([str(NODE), "--check", str(FIXTURE)], environment)
    # lint both roots so production and test-only paths have the same warning gate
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
    # compile the same focused test root in debug and optimized profiles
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
    oracle = temp / "oracle"
    run(
        [
            str(RUST / "rustc"),
            "--edition",
            "2024",
            "-D",
            "warnings",
            str(TESTS),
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
    # require the complete focused count in both compiler profiles
    for binary in binaries:
        result = run([*isolate, str(binary)], environment, capture=True)
        if "28 passed; 0 failed" not in result.stdout:
            raise SystemExit("route-map loader test count changed")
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
        str(FIXTURE),
        "/fixture/oracle.cjs",
        "--chdir",
        "/fixture",
        "--setenv",
        "HOME",
        "/nonexistent",
        "--setenv",
        "LC_ALL",
        "C",
        "--setenv",
        "NODE_DISABLE_COMPILE_CACHE",
        "1",
        "--setenv",
        "PUBLIC_SNAPSHOT_FILE",
        "/fixture/publicSnapshot.ts",
        "--",
        str(NODE),
        "/fixture/oracle.cjs",
    ]
    node = run(sandbox, environment, capture=True).stdout
    rust = run([*isolate, str(oracle)], environment, data=CASES, capture=True).stdout
    # retain divergent evidence only in this unique temporary directory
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
        raise SystemExit("route-map loader behavior diverged from extracted TypeScript")

print(
    "route-map loader: 8 extracted TypeScript effect cases matched; "
    "28 Rust tests passed in debug and optimized modes"
)
# report every frozen input without changing durable plan state
for source in (
    *ACTUAL_SOURCES,
    *ACCEPTED_DEPENDENCIES,
    MODULE,
    TESTS,
    FIXTURE,
    CHECKER,
):
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
