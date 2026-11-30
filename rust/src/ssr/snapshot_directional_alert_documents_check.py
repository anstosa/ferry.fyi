#!/usr/bin/python3
"""Check exact directional alerts and subscribe documents without live I/O."""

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
MODULE = SSR / "snapshot_directional_alert_documents.rs"
TESTS = SSR / "snapshot_directional_alert_documents_tests.rs"
FIXTURE = SSR / "snapshot_directional_alert_documents_node_fixture.cjs"
CHECKER = pathlib.Path(__file__)
ACTUAL_SOURCES = {
    ROOT
    / "server/ssr/publicSnapshot.ts": "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    ROOT
    / "shared/lib/seo.ts": "23277610f28fbae200e959146a37a9071732e7a2d7dfd989bdc351bd8f01ceaa",
    ROOT
    / "shared/lib/ssrRoutes.ts": "0012e42a6ed9a0bb3ce79ad9a20254496ed30e63547956497940be89e66d4e4f",
}
ACCEPTED_DEPENDENCIES = {
    SSR
    / "canonical_resolver.rs": "4691bfb5d2c923abe0923fed13c73d6cfe61d4f7e90bb370bae5af247414b875",
    SSR
    / "document_render.rs": "ce4643ce9a27ccbc188499d29919661a9937f4cdaa78ca9ea33834d30920833b",
    SSR
    / "protocol.rs": "14a782bd4cfaac45b0e6e097d4d8c5c48df412cb0e74760e23e8ff0d678e24a5",
    SSR
    / "route_match.rs": "2e06abd8a8d4fc044332dd4862006e34112872a9ad0370637a22828c8f6f9d68",
    SSR
    / "snapshot_home.rs": "a6bef9660f200494cf27c68ee6642e2946c2cff2cc84b50e00bdc687b2f99704",
    SSR
    / "snapshot_json.rs": "08ae2cdc6333ea320eb9850e792212d30a3210f014ce69fb400b9a0bc954b8cd",
    SSR
    / "snapshot_terminal_projection.rs": "14a8739315d5bf1d25bde880838fd1b048178b1c42eaad2b45ddb1702c3207f5",
}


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


# refuse silently changed compilers, parsers, linters, or sandbox executables
for tool, expected in TOOLS.items():
    # every executable is part of the frozen validation authority
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

# bind this review to exact TypeScript and accepted Rust source bytes
for source, expected in (*ACTUAL_SOURCES.items(), *ACCEPTED_DEPENDENCIES.items()):
    # accepted bytes cannot drift underneath this isolated author slice
    if digest(source) != expected:
        raise SystemExit(f"unexpected accepted source bytes: {source}")

module_text = MODULE.read_text(encoding="utf-8")
# preserve no-query/no-ad policy and exact extracted default guidance
for required in (
    "input.plan.ad_placement_binding.is_some()",
    "!matched.query.query_key().0.is_empty()",
    "Sign in after the page loads to manage personal ferry alert rules.",
    'const ALERT_GUIDANCE_TITLE: &str = "Ferry alerts";',
):
    # every reviewed contract must remain visible in the producer boundary
    if required not in module_text:
        raise SystemExit(f"missing directional alert contract: {required}")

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
    prefix="ferry-directional-alert-documents.", dir="/dev/shm"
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
        if "25 passed; 0 failed" not in result.stdout:
            raise SystemExit("directional alert document test count changed")
    sandbox = [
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
        str(next(iter(ACTUAL_SOURCES))),
        "--setenv",
        "SEO_FILE",
        str(ROOT / "shared/lib/seo.ts"),
        "--setenv",
        "ROUTES_FILE",
        str(ROOT / "shared/lib/ssrRoutes.ts"),
        "--",
        str(NODE),
        str(FIXTURE),
    ]
    inputs = run([*sandbox, "--inputs"], environment, capture=True).stdout
    node = run([*sandbox, "--observe"], environment, capture=True).stdout
    rust = run([*isolate, str(oracle)], environment, data=inputs, capture=True).stdout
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
        raise SystemExit("directional alert document bytes diverged")

print(
    "directional alert documents: 4 exact extracted TypeScript snapshots matched; "
    "25 Rust tests passed in debug and optimized modes"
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
