#!/usr/bin/env python3
"""compare rust no-I/O snapshots with the actual typescript loader"""

import hashlib
import pathlib
import struct
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
POLICY = "rust/src/ssr/snapshot_fixed_routes.rs"
TESTS = "rust/src/ssr/snapshot_fixed_routes_tests.rs"
ORACLE = "rust/src/ssr/snapshot_fixed_routes_oracle.rs"
NODE_ORACLE = "rust/src/ssr/snapshot_fixed_routes_node_oracle.cjs"
ROUTE_GENERATOR = "rust/src/ssr/generate_route_projection.cjs"
NULL_STRING = 0xFFFFFFFF
ISOLATE = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
CLEAN_ENV = {
    "PATH": f"{RUST}:{NODE.parent}:/usr/bin:/bin",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "TS_NODE_PROJECT": "server/tsconfig.json",
}
PINNED = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    ROOT
    / "scripts/register-esbuild.js": "61e92b4b1cd1349db354ab296bbd09ecd284087a8e65c95cd3c4ff0cc21ab2b2",
    ROOT
    / "server/tsconfig.json": "7953867a760c7e0444329b30acdfca245dc19732be958a46004a8f7204392ca2",
    ROOT
    / "server/ssr/publicSnapshot.ts": "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    ROOT
    / "shared/contracts/ssr.ts": "bcf81bf4dc6f2d134559a120a967f14ae953d53e40660ea54e58c59c12324825",
    ROOT
    / "shared/contracts/ssrRouting.ts": "ec359ce2277bcb31d7c7b3d0b1b2271b3607d4e595bbbcaee7b48abd00250a76",
    ROOT
    / "shared/data/terminals.json": "65777a87484c493560585930175c1484f5ebfbe5202a7584403030f197b2a8b7",
    ROOT
    / "shared/lib/seo.ts": "23277610f28fbae200e959146a37a9071732e7a2d7dfd989bdc351bd8f01ceaa",
    ROOT
    / "shared/lib/ssrAdPlacement.ts": "4801f2df2b3081940162d41aeaa29bebddcfb9f85de5f8a9ec2b841f3d1bfd81",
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
    / "node_modules/html-to-text/lib/html-to-text.cjs": "8f7b99b99af36cf43da3546917f7d44b12c66746afd4c7cf717226c4a821aefa",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/tsconfig-paths/register.js": "fff6c32d217c6147376561b0a8afe6ae6d1389baba1de410fca0c365bc3f9686",
    ROOT
    / "node_modules/tsconfig-paths/lib/index.js": "4aecdb675769825d39657bfd6d4f76390ae3943d8db3df44fb15b5a5377cf285",
}

CASES = (
    ("not-found-ferry", b"N", b"F", 1_775_000_000_000, "", None, ""),
    ("not-found-status", b"N", b"H", -1, "ignored", None, "ignored"),
    (
        "tickets-release",
        b"T",
        b"F",
        1_775_000_000_000,
        "test-revision",
        "2026-07-28T00:00:00.000Z",
        "test",
    ),
    ("tickets-escaped", b"T", b"F", 0, 'rev\n"\\é', None, "v\t雪"),
    (
        "tickets-offset-release",
        b"T",
        b"F",
        -31_536_000_001,
        "revision",
        "1968-12-31T16:00:00-08:00",
        "release",
    ),
    ("tickets-year-zero", b"T", b"F", -62_167_219_200_000, "zero", None, "zero"),
    (
        "not-found-date-minimum",
        b"N",
        b"F",
        -8_640_000_000_000_000,
        "",
        None,
        "",
    ),
    (
        "tickets-date-maximum",
        b"T",
        b"F",
        8_640_000_000_000_000,
        "maximum",
        None,
        "maximum",
    ),
    (
        "about-editorial",
        b"A",
        b"F",
        1_775_000_000_001,
        "about-revision",
        None,
        "about-release",
    ),
    (
        "data-sources-editorial",
        b"D",
        b"F",
        1_775_000_000_002,
        "data-revision",
        "2026-07-28T00:00:00.000Z",
        "data-release",
    ),
    (
        "install-editorial",
        b"I",
        b"F",
        1_775_000_000_003,
        "install-revision",
        None,
        "install-release",
    ),
    (
        "privacy-editorial",
        b"P",
        b"F",
        1_775_000_000_004,
        "privacy-revision",
        None,
        "privacy-release",
    ),
    (
        "forecasting-editorial",
        b"F",
        b"F",
        1_775_000_000_005,
        "forecasting-revision",
        None,
        "forecasting-release",
    ),
    (
        "support-editorial",
        b"S",
        b"F",
        1_775_000_000_006,
        "support-revision",
        None,
        "support-release",
    ),
    (
        "supporter-editorial",
        b"U",
        b"F",
        1_775_000_000_007,
        "supporter-revision",
        None,
        "supporter-release",
    ),
    (
        "terms-editorial",
        b"E",
        b"F",
        1_775_000_000_008,
        "terms-revision",
        None,
        "terms-release",
    ),
)


def run(*arguments, isolated=False, capture=False, data=None):
    """run one pinned command without inherited configuration"""
    command = [str(argument) for argument in arguments]
    # select the requested namespace boundary
    executed = [*ISOLATE, *command] if isolated else command
    return subprocess.run(
        executed,
        cwd=ROOT,
        env=CLEAN_ENV,
        input=data,
        stdout=subprocess.PIPE if capture else None,
        check=True,
    ).stdout


def string(value):
    """encode one required length-prefixed UTF-8 fixture string"""
    encoded = value.encode()
    return struct.pack(">I", len(encoded)) + encoded


def nullable_string(value):
    """encode one nullable length-prefixed UTF-8 fixture string"""
    # retain null independently from an empty release timestamp
    if value is None:
        return struct.pack(">I", NULL_STRING)
    return string(value)


def fixtures():
    """encode every named canonical loader input"""
    output = [struct.pack(">I", len(CASES))]
    # preserve the named comparison order in the binary fixture
    for _, kind, host, clock, revision, published_at, version in CASES:
        output.extend(
            (
                kind,
                host,
                struct.pack(">q", clock),
                string(revision),
                nullable_string(published_at),
                string(version),
            )
        )
    return b"".join(output)


def decode_frames(payload):
    """decode complete big-endian oracle result frames"""
    frames = []
    offset = 0
    # consume every complete output frame
    while offset < len(payload):
        # require a complete length prefix
        if offset + 4 > len(payload):
            raise AssertionError("truncated output frame length")
        length = int.from_bytes(payload[offset : offset + 4], "big")
        offset += 4
        # require the declared frame body
        if offset + length > len(payload):
            raise AssertionError("truncated output frame body")
        frames.append(payload[offset : offset + length])
        offset += length
    return frames


def compare(node, rust):
    """report the first divergent canonical snapshot byte"""
    node_frames = decode_frames(node)
    rust_frames = decode_frames(rust)
    # require one exact result for every named case
    if len(node_frames) != len(CASES) or len(rust_frames) != len(CASES):
        raise AssertionError("fixed snapshot result count differs")
    # compare one canonical loader result at a time
    for index, ((name, *_), expected, actual) in enumerate(
        zip(CASES, node_frames, rust_frames, strict=True)
    ):
        # report the first actionable byte window
        if expected != actual:
            difference = next(
                (
                    offset
                    for offset, (left, right) in enumerate(zip(expected, actual))
                    if left != right
                ),
                min(len(expected), len(actual)),
            )
            start = max(0, difference - 80)
            end = difference + 160
            raise AssertionError(
                f"{index}:{name} byte {difference}: "
                f"Node {expected[start:end]!r} / Rust {actual[start:end]!r}"
            )


def main():
    """compile and compare in bounded temporary storage"""
    # refuse unreviewed executable or canonical source replacement
    for path, expected in PINNED.items():
        with path.open("rb") as handle:
            # stop on any pinned input drift
            if hashlib.file_digest(handle, "sha256").hexdigest() != expected:
                raise RuntimeError(f"unrecognized dependency: {path}")
    run(NODE, "--check", NODE_ORACLE, isolated=True)
    run(
        NODE,
        "scripts/register-esbuild.js",
        ROUTE_GENERATOR,
        "--check",
        isolated=True,
    )
    run(RUST / "rustfmt", "--edition", "2024", "--check", POLICY, TESTS, ORACLE)
    fixture = fixtures()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-snapshot-fixed-routes-"
    ) as temporary:
        scratch = pathlib.Path(temporary)
        test_binary = scratch / "snapshot-fixed-routes-tests"
        test_metadata = scratch / "snapshot-fixed-routes-tests.rmeta"
        oracle_binary = scratch / "snapshot-fixed-routes-oracle"
        oracle_metadata = scratch / "snapshot-fixed-routes-oracle.rmeta"
        run(
            RUST / "rustc",
            "--edition=2024",
            "--test",
            "-D",
            "warnings",
            TESTS,
            "-o",
            test_binary,
        )
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-D",
            "warnings",
            "--emit=metadata",
            TESTS,
            "-o",
            test_metadata,
        )
        run(test_binary, isolated=True)
        run(
            RUST / "rustc",
            "--edition=2024",
            "-D",
            "warnings",
            ORACLE,
            "-o",
            oracle_binary,
        )
        run(
            RUST / "clippy-driver",
            "--edition=2024",
            "-D",
            "warnings",
            "--emit=metadata",
            ORACLE,
            "-o",
            oracle_metadata,
        )
        node = run(
            NODE,
            "scripts/register-esbuild.js",
            NODE_ORACLE,
            isolated=True,
            capture=True,
            data=fixture,
        )
        rust = run(oracle_binary, isolated=True, capture=True, data=fixture)
        compare(node, rust)
    print(
        f"fixed snapshot parity: {len(CASES)} canonical no-I/O cases; "
        "6 producer rejection and output tests"
    )


# run only as a direct validation command
if __name__ == "__main__":
    main()
