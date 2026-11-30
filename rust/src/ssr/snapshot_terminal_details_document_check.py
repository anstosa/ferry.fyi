#!/usr/bin/python3
"""Compare exact terminal-details document bytes without live I/O."""

from __future__ import annotations

import hashlib
import json
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[3]
SSR = ROOT / "rust/src/ssr"
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
BWRAP = pathlib.Path("/usr/bin/bwrap")
RUFF = pathlib.Path("/home/linuxbrew/.linuxbrew/bin/ruff")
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
ACTUAL_SOURCES = {
    ROOT
    / "server/ssr/publicSnapshot.ts": "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    ROOT
    / "shared/contracts/ads.ts": "6c8b960ce6968f683c40d61fbd32182b78124215fba16b066ff19eec67e322bf",
    ROOT
    / "shared/contracts/ssr.ts": "bcf81bf4dc6f2d134559a120a967f14ae953d53e40660ea54e58c59c12324825",
    ROOT
    / "shared/lib/seo.ts": "23277610f28fbae200e959146a37a9071732e7a2d7dfd989bdc351bd8f01ceaa",
    ROOT
    / "shared/lib/ssrAdPlacement.ts": "4801f2df2b3081940162d41aeaa29bebddcfb9f85de5f8a9ec2b841f3d1bfd81",
    ROOT
    / "shared/lib/ssrRoutes.ts": "0012e42a6ed9a0bb3ce79ad9a20254496ed30e63547956497940be89e66d4e4f",
}
ACCEPTED_DEPENDENCIES = {
    SSR
    / "admission.rs": "e46d2d8d8508237d9a4a84f3cd327b672332c39ec0ca7bd452301336e75008f3",
    SSR
    / "canonical_resolver.rs": "4691bfb5d2c923abe0923fed13c73d6cfe61d4f7e90bb370bae5af247414b875",
    SSR
    / "document_admission.rs": "214ae3d94f2e5128b05a06e55faa5185d583cd78d5de1d0b6dc45737da02574d",
    SSR
    / "document_render.rs": "ce4643ce9a27ccbc188499d29919661a9937f4cdaa78ca9ea33834d30920833b",
    SSR
    / "protocol.rs": "14a782bd4cfaac45b0e6e097d4d8c5c48df412cb0e74760e23e8ff0d678e24a5",
    SSR
    / "route_match.rs": "2e06abd8a8d4fc044332dd4862006e34112872a9ad0370637a22828c8f6f9d68",
    SSR
    / "snapshot_camera_route_sources.rs": "85f1e5cedd4fa799a3316d49b204d5e231377138c5fe20e1fac315749e44da35",
    SSR
    / "snapshot_home.rs": "a6bef9660f200494cf27c68ee6642e2946c2cff2cc84b50e00bdc687b2f99704",
    SSR
    / "snapshot_json.rs": "08ae2cdc6333ea320eb9850e792212d30a3210f014ce69fb400b9a0bc954b8cd",
    SSR
    / "snapshot_terminal_projection.rs": "14a8739315d5bf1d25bde880838fd1b048178b1c42eaad2b45ddb1702c3207f5",
}
MODULE = SSR / "snapshot_terminal_details_document.rs"
TESTS = SSR / "snapshot_terminal_details_document_tests.rs"
FIXTURE = SSR / "snapshot_terminal_details_document_node_fixture.cjs"
CHECKER = pathlib.Path(__file__)
CASES = (
    "clinton-empty-anonymous",
    "clinton-value-creative",
    "seattle-first-empty",
    "seattle-first-value-creative",
    "store-new-first-empty-anonymous",
    "self-first-empty-anonymous",
    "unicode-empty",
    "unicode-value-creative",
)
NESTED_MODULES = (
    "admission",
    "canonical_resolver",
    "document_admission",
    "document_cache",
    "document_render",
    "protocol",
    "query_policy",
    "render_request",
    "route_match",
    "snapshot_camera_frames_projection",
    "snapshot_camera_frames_source",
    "snapshot_camera_route_sources",
    "snapshot_home",
    "snapshot_identity",
    "snapshot_json",
    "snapshot_scalars",
    "snapshot_terminal_details_document",
    "snapshot_terminal_projection",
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


# run one deterministic command with a scrubbed local environment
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


# refuse silently changed compilers, linters, or sandbox executables
for tool, expected in TOOLS.items():
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

# bind this review to exact TypeScript and accepted Rust source bytes
for source, expected in (*ACTUAL_SOURCES.items(), *ACCEPTED_DEPENDENCIES.items()):
    if digest(source) != expected:
        raise SystemExit(f"unexpected accepted source bytes: {source}")

module_text = MODULE.read_text(encoding="utf-8")
# retain the route-only, first-mate, no-query, and exact source contracts
for required in (
    'matched.route.id != "terminal-details"',
    "let first_mate = input",
    "first_mate.id != input.mate.identity.id",
    "!matched.query.query_key().0.is_empty()",
    "push_route_source",
    "push_ad_source",
    "push_notice_source",
):
    if required not in module_text:
        raise SystemExit(f"missing terminal-details contract: {required}")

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
    prefix="ferry-terminal-details-document.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
    run([str(RUFF), "format", "--check", "--no-cache", str(CHECKER)], environment)
    run([str(RUFF), "check", "--no-cache", str(CHECKER)], environment)
    run([str(NODE), "--check", str(FIXTURE)], environment)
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
    # lint the test and ordinary byte-oracle roots independently
    for arguments, output in (("--test",), "tests.rmeta"), ((), "oracle.rmeta"):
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
    # compile both focused test profiles from identical source bytes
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
    # execute both profiles without network access
    for binary in binaries:
        result = run([*isolate, str(binary)], environment, capture=True)
        if "28 passed; 0 failed" not in result.stdout:
            raise SystemExit("terminal-details document test count changed")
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
    ]
    # expose only reviewed TypeScript inputs and the inert oracle
    for source, target in (
        (ROOT / "server/ssr/publicSnapshot.ts", "/fixture/publicSnapshot.ts"),
        (ROOT / "shared/contracts/ads.ts", "/fixture/ads.ts"),
        (ROOT / "shared/contracts/ssr.ts", "/fixture/ssr.ts"),
        (ROOT / "shared/lib/seo.ts", "/fixture/seo.ts"),
        (ROOT / "shared/lib/ssrAdPlacement.ts", "/fixture/ssrAdPlacement.ts"),
        (ROOT / "shared/lib/ssrRoutes.ts", "/fixture/ssrRoutes.ts"),
        (FIXTURE, "/fixture/oracle.cjs"),
    ):
        sandbox.extend(("--ro-bind", str(source), target))
    sandbox.extend(
        (
            "--chdir",
            "/fixture",
            "--setenv",
            "LC_ALL",
            "C",
            "--setenv",
            "NODE_DISABLE_COMPILE_CACHE",
            "1",
            "--",
            str(NODE),
            "--max-old-space-size=128",
            "/fixture/oracle.cjs",
        )
    )
    inputs = run([*sandbox, "--inputs"], environment, capture=True).stdout
    expected_inputs = "".join(f"{case}\n" for case in CASES)
    # the inert fixture and checker must share one explicit case inventory
    if inputs != expected_inputs:
        raise SystemExit("terminal-details document case inventory drifted")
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
        raise SystemExit("terminal-details document bytes diverged")
    lines = node.removesuffix("\n").split("\n")
    # parse every complete document independently of exact byte equality
    if len(lines) != len(CASES):
        raise SystemExit("terminal-details document line count drifted")
    for line in lines:
        value = json.loads(line)
        sources = value.get("sources") if isinstance(value, dict) else None
        if not isinstance(sources, dict) or list(sources) != ["route", "ad", "notices"]:
            raise SystemExit("terminal-details source structure drifted")

print(f"terminal-details document bytes matched: {len(CASES)} cases")
# record exact source evidence without mutating accepted dependencies
for source in (
    *ACTUAL_SOURCES,
    *ACCEPTED_DEPENDENCIES,
    MODULE,
    TESTS,
    FIXTURE,
    CHECKER,
):
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
