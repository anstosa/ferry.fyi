#!/usr/bin/python3
"""Check the integrated, unmounted pending public snapshot dispatcher."""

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
MODULE = SSR / "snapshot_pending_public_dispatch.rs"
TESTS = SSR / "snapshot_pending_public_dispatch_tests.rs"
FIXTURE = SSR / "snapshot_pending_public_dispatch_node_fixture.cjs"
CHECKER = pathlib.Path(__file__)
ACTUAL_SOURCES = {
    ROOT
    / "server/ssr/publicSnapshot.ts": "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    ROOT
    / "shared/lib/ssrRoutes.ts": "0012e42a6ed9a0bb3ce79ad9a20254496ed30e63547956497940be89e66d4e4f",
}
ACCEPTED_DEPENDENCIES = {
    SSR
    / "canonical_resolver.rs": "4691bfb5d2c923abe0923fed13c73d6cfe61d4f7e90bb370bae5af247414b875",
    SSR
    / "document_cache_fill.rs": "706c409db7eb191afdad9408ece67d03447ae5dd6030534def1c32a149a469e4",
    SSR
    / "document_render.rs": "ce4643ce9a27ccbc188499d29919661a9937f4cdaa78ca9ea33834d30920833b",
    SSR
    / "route_match.rs": "6d0bf3843eb47932ebb46e4ddd5457a8764d181033be9b34600ff7968c5df42c",
    SSR
    / "snapshot_fixed_loader.rs": "524b1f400c42567eddac1e24a5f245261fa02aef0229876e0666eca1ffa112de",
    SSR
    / "snapshot_notice_reads.rs": "d51b4848d3edc4a3098c6472bdd591557355d1d5c71ae71cff5eda6cf5e7ba48",
    SSR
    / "snapshot_home_loader.rs": "3e9c0c4c7728ddcfb53a71d01653219b65b0efba085a6b9a62c86f4ee680fee7",
    SSR
    / "snapshot_today_loader.rs": "f2ab80fc23089c4e7b5c13d2ddda05001934d1f52dc5f045526726a03784393a",
    SSR
    / "snapshot_leaderboard_loader.rs": "a7bd73cf663ed90e23973283e9ec3214c9bfa228b4975272edad9429f0801f49",
    SSR
    / "snapshot_camera_route_loader.rs": "20de00e3967fa6efd75325d468e5fd2b62fe9191e69ae97659164629a3906d99",
    SSR
    / "snapshot_directional_schedule_loader.rs": "fb054392d4dfba28d378b227cad4d3cf5bf5711a0a251df3123fdc822ca42f9e",
    SSR
    / "snapshot_route_map_loader.rs": "74001c9955c6a601ed2aa6392040f29a9a87af860b9ebc94d69d0c52ee3ef2f6",
    SSR
    / "snapshot_directional_fare_loader.rs": "905ab8635c9519493d4f49b4c982ade823620ee8205e99db3f1a19e37b6d0dfb",
    SSR
    / "snapshot_directional_alert_loader.rs": "d3fd31355d0a2f6a30572abcefabe1194e506c842b820123ad4166124484c96b",
    SSR
    / "snapshot_terminal_details_document.rs": "bb616cbc9de69ded2e3ebd52a3c178f6c77ae6d9f6cc7a314755abf192378048",
    SSR
    / "snapshot_terminal_details_loader.rs": "5b7f089e18f2e25067e67be0c277d5ce67900607515845c25725ef9834a1537d",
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


# write an actual crate::ssr ancestry root without persisting a production mount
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
    # every accepted dependency is compiled below the production crate::ssr ancestry
    for module in SSR_MODULES:
        lines.extend(
            (
                f'    #[path = "{SSR / f"{module}.rs"}"]',
                f"    pub mod {module};",
            )
        )
    lines.extend(("}", "fn main() {}", ""))
    path.write_text("\n".join(lines), encoding="utf-8")


# refuse silently changed compilers, parsers, linters, or sandbox executables
for tool, expected in TOOLS.items():
    # every executable is part of the frozen validation authority
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

# bind this review to exact TypeScript and accepted Rust source bytes
for source, expected in (*ACTUAL_SOURCES.items(), *ACCEPTED_DEPENDENCIES.items()):
    # accepted bytes cannot drift underneath this integrated selector
    if digest(source) != expected:
        raise SystemExit(f"unexpected accepted source bytes: {source}")

module_text = MODULE.read_text(encoding="utf-8")
# preserve typed ownership, exact ad authority, and explicit partial coverage
for required in (
    "pub struct TypedPendingPublicSnapshotLoaders",
    "let owner = select_owner(request)?;",
    "validate_ad_binding(request, owner, selected_ad.as_ref())?;",
    "is_exact_terminal_ad_binding(matched, canonical)",
    "PendingPublicSnapshotOwner::TerminalDetails",
    "load_terminal_details_snapshot(request, selected_ad, self.terminal_details)",
    "PendingPublicSnapshotUnsupported::MateDetailsRedirect",
    "PendingPublicSnapshotUnsupported::Private",
    "PendingPublicSnapshotUnsupported::Redirect",
    "result.map_err(|failure| PendingPublicSnapshotDispatchError::Owner",
):
    # every reviewed custody boundary must remain explicit in the dispatcher
    if required not in module_text:
        raise SystemExit(f"missing pending dispatcher contract: {required}")
for prohibited in ("legacy", "fallback("):
    # no deferred or adjacent runtime may become an implicit escape path
    if prohibited in module_text:
        raise SystemExit(f"unexpected pending dispatcher escape path: {prohibited}")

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
    prefix="ferry-pending-public-dispatch.", dir="/dev/shm"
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
    # lint ordinary and test roots so the integrated source has no hidden warning path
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
    # compile the complete focused test root in debug and optimized profiles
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
    isolate = [
        "/usr/bin/timeout",
        "20s",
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
        if "23 passed; 0 failed" not in result.stdout:
            raise SystemExit("pending dispatcher test count changed")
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
        str(ROOT / "shared/lib/ssrRoutes.ts"),
        "/fixture/ssrRoutes.ts",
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
        "--",
        str(NODE),
        "/fixture/oracle.cjs",
    ]
    actual_manifest = run(sandbox, environment, capture=True).stdout
    expected_manifest = (
        '{"documentDynamic":18,"dynamic":19,"neutral":1,'
        '"privateOrRedirect":12,"requiredAd":8,"redirectOnlyDynamic":1,"static":9}\n'
    )
    # actual manifest policy must stay byte-exact with the reviewed owner matrix
    if actual_manifest != expected_manifest:
        raise SystemExit("pending dispatcher manifest projection changed")

print(
    "pending public dispatcher: 18 document dynamic, 1 redirect-only dynamic, "
    "9 static, and 1 neutral "
    "definitions verified; 23 Rust tests passed in debug and optimized modes"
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
