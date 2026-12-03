#!/usr/bin/env python3
"""compare rust canonical resolution with the actual typescript owner"""

import hashlib
import json
import pathlib
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
POLICY = "rust/src/ssr/canonical_resolver.rs"
CATALOG = "rust/src/ssr/canonical_resolver_catalog.rs"
TESTS = "rust/src/ssr/canonical_resolver_tests.rs"
ORACLE = "rust/src/ssr/canonical_resolver_oracle.rs"
NODE_ORACLE = "rust/src/ssr/canonical_resolver_node_oracle.cjs"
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
    / "shared/data/terminals.json": "65777a87484c493560585930175c1484f5ebfbe5202a7584403030f197b2a8b7",
    ROOT
    / "shared/data/route-terminal-ids.json": "b95e49daaf81e7ef2d3055a5e8e2fbff08f844b105a1ae36599fe612d6b42b43",
    ROOT
    / "shared/lib/seo.ts": "23277610f28fbae200e959146a37a9071732e7a2d7dfd989bdc351bd8f01ceaa",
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
    / "shared/contracts/ssr.ts": "bcf81bf4dc6f2d134559a120a967f14ae953d53e40660ea54e58c59c12324825",
    ROOT
    / "shared/contracts/ads.ts": "6c8b960ce6968f683c40d61fbd32182b78124215fba16b066ff19eec67e322bf",
    ROOT
    / "shared/contracts/ssrRouting.ts": "ec359ce2277bcb31d7c7b3d0b1b2271b3607d4e595bbbcaee7b48abd00250a76",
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


def fixtures():
    """return state and precedence cases for the canonical resolver"""
    cases = []

    def add(name, hostname, pathname, search="-", pure_only="no", store="-"):
        """append one tab-safe inert resolver fixture"""
        fields = (name, hostname, pathname, search, pure_only, store)
        # keep the line protocol unambiguous
        if any("\t" in field or "\n" in field for field in fields):
            raise AssertionError(f"unsafe fixture: {name}")
        cases.append("\t".join(fields))

    add("home", "ferry.fyi", "/")
    add("home-pure", "ferry.fyi", "/", pure_only="yes", store="!")
    add("today", "ferry.fyi", "/today", "?utm_source=drop")
    add("status-root", "howmanyboats.today", "/")
    add("status-today", "howmanyboats.today", "/today", "?utm_source=drop")
    add("status-about", "howmanyboats.today", "/about", "?utm_source=drop")
    add("status-private", "howmanyboats.today", "/account", "?token=drop")
    add("status-not-found", "howmanyboats.today", "/nope", "?token=drop")
    add("callback", "ferry.fyi", "/callback", "?code=secret")
    add("about", "ferry.fyi", "/about", "?utm_source=drop")
    add("manifest-redirect", "ferry.fyi", "/forecasting-explained", "?x=drop")
    add("numeric-alias", "ferry.fyi", "/5", "?date=2026-11-23", store="!")
    add("named-alias", "ferry.fyi", "/cli", "?date=2026-11-23", store="!")
    add("not-found", "ferry.fyi", "/not-a-route", "?date=2026-11-23")
    add(
        "terminal-mate-redirect",
        "ferry.fyi",
        "/seattle/bainbridge/terminal",
        store="!",
    )
    add(
        "terminal-pure-only",
        "ferry.fyi",
        "/clinton",
        "?date=2026-11-23",
        "yes",
        "!",
    )
    add("schedule-single", "ferry.fyi", "/clinton", store="5:5:14")
    add("missing-row", "ferry.fyi", "/clinton")
    add("wrong-key", "ferry.fyi", "/clinton", store="999:5:14")
    add("store-error", "ferry.fyi", "/clinton", store="!")
    add(
        "multi-redirect",
        "ferry.fyi",
        "/seattle",
        "?token=drop&date=2026-11-23",
        store="7:7:3,4",
    )
    add("multi-bad-first", "ferry.fyi", "/seattle", store="7:7:999,4")
    add(
        "multi-repeated-query",
        "ferry.fyi",
        "/seattle",
        "?date=2026-11-23&date=2026-11-24",
        store="7:7:3,4",
    )
    add(
        "explicit-schedule",
        "ferry.fyi",
        "/seattle/bainbridge",
        store="7:7:3,4",
    )
    add(
        "explicit-one-match",
        "ferry.fyi",
        "/seattle/bainbridge",
        store="7:7:3",
    )
    add(
        "explicit-one-mismatch",
        "ferry.fyi",
        "/seattle/bainbridge",
        store="7:7:4",
    )
    add(
        "explicit-selected-later",
        "ferry.fyi",
        "/seattle/bainbridge",
        store="7:7:4,3",
    )
    add(
        "explicit-missing-ad-mate",
        "ferry.fyi",
        "/seattle/bainbridge",
        store="7:7:4,999",
    )
    add("terminal-first-mate", "ferry.fyi", "/seattle/terminal", store="7:7:3,4")
    add("terminal-zero-mate", "ferry.fyi", "/clinton/terminal", store="5:5:")
    add("terminal-missing-mates", "ferry.fyi", "/clinton/terminal", store="5:5:~")
    add("terminal-opaque-mate", "ferry.fyi", "/clinton/terminal", store="5:5:999")
    add("terminal-live-id", "ferry.fyi", "/clinton/terminal", store="5:live_5:14")
    add("terminal-invalid-id", "ferry.fyi", "/clinton/terminal", store="5:bad--id:14")
    add("terminal-invalid-mate", "ferry.fyi", "/clinton/terminal", store="5:5:bad--id")
    add(
        "fare-date",
        "ferry.fyi",
        "/clinton/fare",
        "?date=2026-11-23&token=drop",
        store="5:5:14",
    )
    add("cameras", "ferry.fyi", "/clinton/cameras", store="5:5:14")
    add("map-zero", "ferry.fyi", "/clinton/map", store="5:5:")
    add("map-multi-redirect", "ferry.fyi", "/seattle/map", store="7:7:3,4")
    add(
        "explicit-map-zero",
        "ferry.fyi",
        "/seattle/bainbridge/map",
        store="7:7:",
    )
    add(
        "explicit-map-one-redirect",
        "ferry.fyi",
        "/seattle/bainbridge/map",
        store="7:7:3",
    )
    add(
        "explicit-map-missing-live-mate",
        "ferry.fyi",
        "/seattle/bainbridge/map",
        store="7:7:4,999",
    )
    add("alerts-multi-redirect", "ferry.fyi", "/seattle/alerts", store="7:7:3,4")
    add("subscribe-zero", "ferry.fyi", "/clinton/subscribe", store="5:5:")
    return cases


def generated_catalog():
    """project the terminal catalog into deterministic rust tables"""
    source = json.loads((ROOT / "shared/data/terminals.json").read_text())
    by_slug = sorted(
        (entry["slug"], terminal_id) for terminal_id, entry in source.items()
    )
    by_id = sorted(
        (terminal_id, entry["slug"]) for terminal_id, entry in source.items()
    )
    lines = [
        "// @generated from shared/data/terminals.json for canonical resolution.",
        "// checked by rust/tools/check-canonical-resolver.py; do not edit manually.",
        "",
        "pub(super) const CATALOG_BY_SLUG: &[(&str, &str)] = &[",
    ]
    # render one stable slug row
    for slug, terminal_id in by_slug:
        lines.append(f'    ("{slug}", "{terminal_id}"),')
    lines.extend(["];", "", "pub(super) const CATALOG_BY_ID: &[(&str, &str)] = &["])
    # render one stable id row
    for terminal_id, slug in by_id:
        lines.append(f'    ("{terminal_id}", "{slug}"),')
    lines.extend(["];", ""])
    return "\n".join(lines)


def compare_lines(cases, node, rust):
    """report the first stateful resolver divergence"""
    node_lines = node.decode().splitlines()
    rust_lines = rust.decode().splitlines()
    # require one observation for every fixture
    if len(node_lines) != len(cases) or len(rust_lines) != len(cases):
        raise AssertionError(
            f"resolver result count differs: {len(cases)} / {len(node_lines)} / {len(rust_lines)}"
        )
    # compare each compact observation with its named input
    for index, (fixture, expected, actual) in enumerate(
        zip(cases, node_lines, rust_lines, strict=True)
    ):
        # stop on the first actionable mismatch
        if expected != actual:
            name = fixture.split("\t", 1)[0]
            raise AssertionError(f"{index}:{name}: Node {expected!r} / Rust {actual!r}")


def main():
    """compile and compare in bounded temporary storage"""
    # refuse unreviewed executable or source replacement
    for path, expected in PINNED.items():
        with path.open("rb") as handle:
            # stop on any pinned input drift
            if hashlib.file_digest(handle, "sha256").hexdigest() != expected:
                raise RuntimeError(f"unrecognized dependency: {path}")
    run(NODE, "--check", NODE_ORACLE, isolated=True)
    run(
        RUST / "rustfmt",
        "--edition",
        "2024",
        "--check",
        POLICY,
        CATALOG,
        TESTS,
        ORACLE,
    )
    cases = fixtures()
    fixture = ("\n".join(cases) + "\n").encode()
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-canonical-resolver-"
    ) as temporary:
        scratch = pathlib.Path(temporary)
        expected_catalog = scratch / "canonical_resolver_catalog.rs"
        expected_catalog.write_text(generated_catalog())
        run(RUST / "rustfmt", "--edition", "2024", expected_catalog)
        # reject hand-edited catalog projection drift
        if expected_catalog.read_bytes() != (ROOT / CATALOG).read_bytes():
            raise AssertionError("canonical resolver catalog projection differs")
        test_binary = scratch / "canonical-resolver-tests"
        test_metadata = scratch / "canonical-resolver-tests.rmeta"
        oracle_binary = scratch / "canonical-resolver-oracle"
        oracle_metadata = scratch / "canonical-resolver-oracle.rmeta"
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
        compare_lines(cases, node, rust)
    print(f"canonical resolver parity: {len(cases)} stateful and precedence cases")


# run only as a direct validation command
if __name__ == "__main__":
    main()
