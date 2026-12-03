#!/usr/bin/python3
"""Compare exact directional schedule loader calendar bytes without live I/O."""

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
DEFERRED_FIXTURE = SSR / "snapshot_live_terminal_deferred_precedence_node_fixture.cjs"
DEFERRED_SOURCES = {
    ROOT
    / "rust/src/ssr/snapshot_live_terminal_deferred_precedence_node_fixture.cjs": "ff469e6352c20d6e0552b4b16df56ddd8a71a72c5d84df6a4e1327b38dd0d6cb",
    ROOT
    / "rust/src/ssr/snapshot_directional_schedule_loader.rs": "fb054392d4dfba28d378b227cad4d3cf5bf5711a0a251df3123fdc822ca42f9e",
    ROOT
    / "rust/src/ssr/snapshot_directional_schedule_loader_tests.rs": "a1f26f2c121744a26d317d49daf79dcd750e12d83235048a1770aee27744deee",
    ROOT
    / "rust/src/ssr/snapshot_terminal_projection.rs": "14a8739315d5bf1d25bde880838fd1b048178b1c42eaad2b45ddb1702c3207f5",
    ROOT
    / "scripts/register-esbuild.js": "61e92b4b1cd1349db354ab296bbd09ecd284087a8e65c95cd3c4ff0cc21ab2b2",
    ROOT
    / "server/tsconfig.json": "7953867a760c7e0444329b30acdfca245dc19732be958a46004a8f7204392ca2",
    ROOT
    / "server/ssr/publicSnapshot.ts": "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    ROOT
    / "shared/contracts/ads.ts": "6c8b960ce6968f683c40d61fbd32182b78124215fba16b066ff19eec67e322bf",
    ROOT
    / "shared/contracts/ssr.ts": "bcf81bf4dc6f2d134559a120a967f14ae953d53e40660ea54e58c59c12324825",
    ROOT
    / "shared/data/route-terminal-ids.json": "b95e49daaf81e7ef2d3055a5e8e2fbff08f844b105a1ae36599fe612d6b42b43",
    ROOT
    / "shared/data/terminals.json": "65777a87484c493560585930175c1484f5ebfbe5202a7584403030f197b2a8b7",
    ROOT
    / "shared/lib/seo.ts": "d2f351afc2da80252faff615edeb5f42a3da2f91a925ac6796162f190d9194cd",
    ROOT
    / "shared/lib/ssrAdPlacement.ts": "4801f2df2b3081940162d41aeaa29bebddcfb9f85de5f8a9ec2b841f3d1bfd81",
    ROOT
    / "shared/lib/ssrCachePolicy.ts": "907d7b75140c3fd3698ad2dc9c7882f3afdbd8eeb4a338011a7ce8b1fc91779b",
    ROOT
    / "shared/lib/ssrQueryPolicy.ts": "8980314909a8bbf55a65ebc4e3264fedbe33b53bd1b231b70e9da7a5053d7343",
    ROOT
    / "shared/lib/ssrRouteMatch.ts": "dd3cce8d0ecdb84d162cd1c65423c40c7b5c3817608fad0cc4281aa4b90d9a9f",
    ROOT
    / "shared/lib/ssrRoutes.ts": "0012e42a6ed9a0bb3ce79ad9a20254496ed30e63547956497940be89e66d4e4f",
    ROOT
    / "shared/lib/ssrSailingDay.ts": "887c3c5db2cd3e0a2b84391c93ffad848af47bcb6a3c66975fb5849716ecdc0b",
    ROOT
    / "shared/lib/ssrValidation.ts": "c2bd5072843a6051a135e9acb78c5e4096404f8d3c8bfd83163d6d798eb3d6c7",
    ROOT
    / "node_modules/esbuild/lib/main.js": "61ec0ba144ff93f4bf0e96ad6fab6f430ede0aa13e27ace8063ed63ba416b3cd",
    ROOT
    / "node_modules/@esbuild/linux-x64/bin/esbuild": "e1698a3d5c6c0798fee4fd3b5cc816651f460c63d390a7a26ea4beb0b1884100",
    ROOT
    / "node_modules/html-to-text/lib/html-to-text.cjs": "8f7b99b99af36cf43da3546917f7d44b12c66746afd4c7cf717226c4a821aefa",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/tsconfig-paths/lib/register.js": "db9383642060a1e3337b38f6c054e81f97a526aac4c3c1a6b1f39e5be43516fe",
    ROOT
    / "node_modules/tsconfig-paths/lib/config-loader.js": "b5989b67d233c7807ce5739f1592b1d1332c4ed021529854fc8f2c47f64207df",
    ROOT
    / "node_modules/tsconfig-paths/lib/match-path-sync.js": "cc3ec470f4f70d3dd3195fdcfd12427f437eef5766a93b0b8e7a0e0320ffec9c",
}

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
    SSR / "snapshot_camera_route_sources.rs",
    SSR / "snapshot_today_document.rs",
    SSR / "snapshot_terminal_projection.rs",
    SSR / "snapshot_directional_schedule_sources.rs",
    SSR / "snapshot_directional_schedule_document.rs",
    SSR / "pacific_projection.rs",
    SSR / "refresh_window_transitions.rs",
    SSR / "snapshot_directional_schedule_loader.rs",
    SSR / "snapshot_directional_schedule_loader_tests.rs",
    SSR / "snapshot_directional_schedule_loader_node_fixture.cjs",
    STALE_FIXTURE,
    OFF_CATALOG_FIXTURE,
)
CASES = (
    "spring-before",
    "spring-after",
    "fall-before",
    "fall-after",
    "year-zero",
    "year-max",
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

# bind the exact closed actual loader import graph used by the deferred precedence oracle
for source, expected in DEFERRED_SOURCES.items():
    if digest(source) != expected:
        raise SystemExit(f"unexpected deferred terminal source bytes: {source}")

environment = {
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
    "TZ": "America/Los_Angeles",
}
module = SSR / "snapshot_directional_schedule_loader.rs"
tests = SSR / "snapshot_directional_schedule_loader_tests.rs"
fixture = SSR / "snapshot_directional_schedule_loader_node_fixture.cjs"
checker = pathlib.Path(__file__)
module_text = module.read_text(encoding="utf-8")
tests_text = tests.read_text(encoding="utf-8")
# raw identity fences precede projections while race-only checks follow both
load_start = module_text.index("fn load_selected_direction")
load_end = module_text.index("\nfn validate_final_seo_mate", load_start)
load_text = module_text[load_start:load_end]
ordered_contract = (
    "validate_raw_selected_direction(admitted, selection_request, selected)?;",
    "project_terminal_source(selected.mate",
    "project_terminal_source(selected.terminal",
    "validate_projected_direction(",
    "services.publish_schedule_group(",
    "group.with_values(",
    "let next = project_schedule(group.next, next_request);",
    "validate_final_seo_mate(mate_identity.id)?;",
    "let current = current?;",
    "let next = next?;",
    "let mate = require_complete_terminal(mate)?;",
    "let terminal = require_complete_terminal(terminal)?;",
)
positions = [load_text.index(fragment) for fragment in ordered_contract]
# the source sequence is the parity guarantee under review
if positions != sorted(positions):
    raise SystemExit("directional schedule loader race ordering changed")
# both race classes must prove converter precedence and the two-projection barrier
for required in (
    "ChangedSingleConverterUnavailable",
    "ChangedMultipleConverterUnavailable",
    "ChangedExplicitSingleConverterUnavailable",
    "changed_store_first_converter_failure_wins_before_late_checks",
    "changed_store_projects_both_before_integrity_without_secondary_ports",
    "off_catalog_implicit_mate_fails_only_after_complete_schedule_effects",
    "off_catalog_schedule_group_failure_short_circuits_final_seo",
):
    # each test token binds one side of the canonical-store race
    if required not in tests_text:
        raise SystemExit(f"missing directional schedule race contract: {required}")
with tempfile.TemporaryDirectory(
    prefix="ferry-directional-schedule-loader.", dir="/dev/shm"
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
        if "64 passed; 0 failed" not in result.stdout:
            raise SystemExit("directional schedule loader test count changed")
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
        raise SystemExit("directional schedule loader calendar bytes diverged")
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

    # execute the real source loader with only injected public read ports and no network
    deferred_sandbox = [
        *stale_sandbox[:-3],
        "--setenv",
        "TS_NODE_PROJECT",
        str(ROOT / "server/tsconfig.json"),
        "--setenv",
        "HOME",
        "/nonexistent",
        "--",
        str(NODE),
        str(ROOT / "scripts/register-esbuild.js"),
        str(DEFERRED_FIXTURE),
    ]
    deferred = run(deferred_sandbox, environment, capture=True).stdout
    if (
        hashlib.sha256(deferred.encode()).hexdigest()
        != "37a35f3fef0d0f8cd9c0505a407e36e6753a2b33ca3a5abcf7c333e901821696"
    ):
        raise SystemExit("actual deferred-terminal precedence observations changed")
    prefix = "DEFERRED_TERMINAL_CASE "
    expected = tuple(
        line[line.index(prefix) :] for line in deferred.split("\n") if prefix in line
    )
    if len(expected) != 7:
        raise SystemExit("actual deferred-terminal source cases incomplete")
    for binary in binaries:
        result = run(
            [
                *isolate,
                str(binary),
                "defers_malformed_terminal_integrity_until_after_actual_precedence",
                "--nocapture",
                "--test-threads=1",
            ],
            environment,
            capture=True,
        ).stdout
        actual = tuple(
            line[line.index(prefix) :] for line in result.split("\n") if prefix in line
        )
        if actual != expected:
            raise SystemExit(
                f"deferred terminal precedence diverged:\n{actual}\n{expected}"
            )

print(
    f"directional schedule loader: {len(CASES)} calendar cases and 7 actual deferred-terminal cases matched; "
    "64 Rust tests passed in debug and optimized modes"
)
# record exact source evidence without mutating accepted dependencies
for source in SOURCES:
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
