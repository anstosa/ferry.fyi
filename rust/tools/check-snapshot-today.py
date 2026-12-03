#!/usr/bin/env python3
"""compare rust Today orchestration with the actual typescript loader"""

import hashlib
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
POLICY = "rust/src/ssr/snapshot_today.rs"
TESTS = "rust/src/ssr/snapshot_today_tests.rs"
DOCUMENT = "rust/src/ssr/snapshot_today_document.rs"
LOADER = "rust/src/ssr/snapshot_today_loader.rs"
LOADER_FIXTURE = "rust/src/ssr/snapshot_today_loader_fixture.rs"
ORACLE = "rust/src/ssr/snapshot_today_oracle.rs"
NODE_ORACLE = "rust/src/ssr/snapshot_today_node_oracle.cjs"
ROUTE_GENERATOR = "rust/src/ssr/generate_route_projection.cjs"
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
    "TZ": "America/Los_Angeles",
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
    / "shared/lib/seo.ts": "d2f351afc2da80252faff615edeb5f42a3da2f91a925ac6796162f190d9194cd",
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
    ROOT
    / "rust/src/ssr/refresh_window_transitions.rs": "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc",
    ROOT
    / "rust/spikes/js_number_text.rs": "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    ROOT
    / "rust/src/ssr/snapshot_scalars.rs": "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
}
CASES = (
    "status-available-first-eligible",
    "ferry-transient-priority",
    "spring-before-boundary",
    "spring-at-boundary",
    "freshness-outer-edge",
)


def run(*arguments, isolated=False, capture=False, data=None):
    """run one pinned command without inherited configuration"""
    command = [str(argument) for argument in arguments]
    executed = [*ISOLATE, *command] if isolated else command
    return subprocess.run(
        executed,
        cwd=ROOT,
        env=CLEAN_ENV,
        input=data,
        stdout=subprocess.PIPE if capture else None,
        check=True,
    ).stdout


def compare(node, rust, kind):
    """report the first divergent orchestration projection byte"""
    node_lines = node.splitlines()
    rust_lines = rust.splitlines()
    # require one exact result for every named case
    if len(node_lines) != len(CASES) or len(rust_lines) != len(CASES):
        raise AssertionError(f"Today {kind} result count differs")
    # compare one canonical loader result at a time
    for index, (name, expected, actual) in enumerate(
        zip(CASES, node_lines, rust_lines, strict=True)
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
                f"{kind}:{index}:{name} byte {difference}: "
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
    run(
        RUST / "rustfmt",
        "--edition",
        "2024",
        "--config",
        "skip_children=true",
        "--check",
        POLICY,
        TESTS,
        DOCUMENT,
        LOADER,
        LOADER_FIXTURE,
        ORACLE,
    )
    fixtures = "".join(f"{case}\n" for case in CASES).encode()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-snapshot-today-"
    ) as temporary:
        scratch = pathlib.Path(temporary)
        test_binary = scratch / "snapshot-today-tests"
        test_metadata = scratch / "snapshot-today-tests.rmeta"
        oracle_binary = scratch / "snapshot-today-oracle"
        oracle_metadata = scratch / "snapshot-today-oracle.rmeta"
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
            data=fixtures,
        )
        rust = run(oracle_binary, isolated=True, capture=True, data=fixtures)
        compare(node, rust, "orchestration")
        node_document = run(
            NODE,
            "scripts/register-esbuild.js",
            NODE_ORACLE,
            "--document",
            isolated=True,
            capture=True,
            data=fixtures,
        )
        rust_document = run(
            oracle_binary,
            "--document",
            isolated=True,
            capture=True,
            data=fixtures,
        )
        compare(node_document, rust_document, "document")
    print(
        f"Today orchestration parity: {len(CASES)} canonical loader cases; "
        "5 direct plan and outcome tests"
    )
    print(f"Today complete snapshot bytes matched: {len(CASES)} actual loader cases")


# run only as a direct validation command
if __name__ == "__main__":
    main()
