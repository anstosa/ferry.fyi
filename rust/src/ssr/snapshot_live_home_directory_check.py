#!/usr/bin/env python3
"""Verify home directory composition from retained actual WSF publications."""

from __future__ import annotations

import hashlib
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SSR = ROOT / "rust/src/ssr"
PARENT = ROOT / "rust/src/jobs/wsf_terminal_refresh_actual_check.py"
ORACLE = SSR / "snapshot_live_home_directory_actual_oracle.cjs"
COMPOSITION_ORACLE = SSR / "snapshot_live_service_composition_oracle.cjs"
SQL_ORACLE = ROOT / "rust/src/persistence/public_content_sql_node_oracle.cjs"
CONTENT_ORACLE = ROOT / "rust/src/api/public_content_read_actual_oracle.cjs"
CONTENT_TESTS = ROOT / "rust/src/api/public_content_read_tests.rs"
FEATURE_ORACLE = ROOT / "rust/src/persistence/public_feature_sql_node_oracle.cjs"
MODULES = (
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
    "snapshot_generation",
    "snapshot_home",
    "snapshot_home_loader",
    "snapshot_identity",
    "snapshot_json",
    "supervisor",
    "snapshot_live_home_directory",
)
CONTENT_MODULES = (
    "snapshot_notice_reads",
    "snapshot_public_content_read",
    "snapshot_leaderboard_sources",
    "snapshot_leaderboard_document",
    "snapshot_leaderboard_loader",
    "snapshot_scalars",
)
DIRECT_INPUTS = (
    PARENT,
    *(SSR / f"{module}.rs" for module in MODULES),
    *(
        SSR / f"{module}.rs"
        for module in (
            "canonical_resolver_catalog",
            "refresh_window_transitions",
            "generated_renderer_contract",
            "route_projection",
            "snapshot_schema_projection",
            "snapshot_scalars",
            "snapshot_live_home_directory_tests",
        )
    ),
    ROOT / "rust/src/contract/generated_ads.rs",
    ROOT / "rust/spikes/js_number_text.rs",
    ORACLE,
    ROOT / "server/lib/terminalLocations.ts",
    ROOT / "shared/lib/objects.ts",
    ROOT / "server/services/public/terminals.ts",
    ROOT / "server/ssr/publicSnapshot.ts",
    ROOT / "shared/lib/ssrValidation.ts",
    ROOT / "shared/contracts/ssr.ts",
    ROOT / "shared/contracts/terminals.ts",
    ROOT / "node_modules/typescript/lib/typescript.js",
    COMPOSITION_ORACLE,
    ROOT / "server/ssr/composition.ts",
    ROOT / "server/services/public/vessels.ts",
    ROOT / "rust/spikes/js_number_text_tests.rs",
    *(
        SSR / f"{module}.rs"
        for module in CONTENT_MODULES
        if module != "snapshot_scalars"
    ),
    SSR / "snapshot_public_content_read_tests.rs",
    ROOT / "rust/src/api/public_content_read.rs",
    CONTENT_TESTS,
    CONTENT_ORACLE,
    ROOT / "rust/src/api/public_content_read_check.bash",
    ROOT / "rust/src/persistence/public_content_sql.rs",
    ROOT / "rust/src/persistence/public_content_sql_tests.rs",
    SQL_ORACLE,
    *(
        ROOT / f"rust/src/discovery/{module}.rs"
        for module in (
            "mod",
            "assetlinks",
            "assetlinks_contract",
            "cache_contract",
            "robots",
            "robots_contract",
            "selection",
        )
    ),
    ROOT / "rust/src/http/cache.rs",
    ROOT / "server/services/public/content.ts",
    ROOT / "server/models/SiteControl.ts",
    ROOT / "server/models/Announcement.ts",
    ROOT / "server/migrations/20260724000800-create-public-content-controls.js",
    ROOT / "server/migrations/20260804000100-create-ad-placements.js",
    ROOT / "scripts/register-esbuild.js",
    *(
        ROOT / f"node_modules/sequelize/{path}"
        for path in (
            "package.json",
            "lib/model.js",
            "lib/sequelize.js",
            "lib/data-types.js",
            "lib/dialects/abstract/query-interface.js",
            "lib/dialects/abstract/query-generator.js",
            "lib/dialects/postgres/query-generator.js",
            "lib/dialects/postgres/data-types.js",
        )
    ),
    ROOT / "rust/src/api/public_features.rs",
    ROOT / "rust/src/api/public_feature_read.rs",
    ROOT / "rust/src/persistence/keyed_find_or_create.rs",
    ROOT / "rust/src/persistence/public_feature_sql.rs",
    ROOT / "rust/src/persistence/public_feature_sql_tests.rs",
    FEATURE_ORACLE,
    ROOT / "server/models/FeatureFlag.ts",
    ROOT / "server/lib/leaderboardFlags.ts",
    ROOT / "server/lib/leaderboardAutomaticPolicy.ts",
    ROOT / "server/services/public/leaderboards.ts",
    ROOT / "server/controllers/api/features.ts",
    ROOT / "server/migrations/20260724000200-create-feature-flags.js",
    ROOT / "server/migrations/20260724000400-add-feature-flag-controls.js",
    ROOT
    / "server/migrations/20260817000600-add-server-policy-generation-to-feature-flags.js",
)
PINNED_HASHES: tuple[str, ...] = (
    "af2d37e3a71e63b09f8b703d387fac09386d5977d34c4b13d42beb0a57a4c04a",
    "5df247982d06bb9b95e6f3847782a29d6d6d013714833b50f930521601b500c3",
    "4691bfb5d2c923abe0923fed13c73d6cfe61d4f7e90bb370bae5af247414b875",
    "214ae3d94f2e5128b05a06e55faa5185d583cd78d5de1d0b6dc45737da02574d",
    "11a8a7462557392072bcb9ea48e300eaf6cb12d28867c97a883774fc0889483d",
    "706c409db7eb191afdad9408ece67d03447ae5dd6030534def1c32a149a469e4",
    "ce4643ce9a27ccbc188499d29919661a9937f4cdaa78ca9ea33834d30920833b",
    "d8597658f0b367549f8f3d536cd003d8ff65c443b7e889dc407b00faa0712e09",
    "bb10d50fe11448c18e8f9046b9aad85cb222b5417a8de357537c27cf3f2b995f",
    "67ef51920af833c79c0ff88efc356d0478cbbb4102c58c2c26d0d3f742d24beb",
    "328e882f501db33516d3a42739a580d9d726765e2c7ae03801ed16b05ebfdfef",
    "6d0bf3843eb47932ebb46e4ddd5457a8764d181033be9b34600ff7968c5df42c",
    "05933d2d823b26ccea811f05b6801b3cc218fdc5ddc0c318ddf56049dde421bf",
    "a6bef9660f200494cf27c68ee6642e2946c2cff2cc84b50e00bdc687b2f99704",
    "3e9c0c4c7728ddcfb53a71d01653219b65b0efba085a6b9a62c86f4ee680fee7",
    "09998744926c84ed6e170d21d3cf51c7bcf65c3e291f65bcecb81eae8270c7d4",
    "41a669265cb0e6f0f559af19d3810ea9403e924cfdcca843ffa22670ddf842fb",
    "835b2f911fdd3a39731159533db6945b6772a12f00801d31e306349ba82f30b1",
    "4511f8acc1fbe4c763f514f2e83e3e322a63e8be813f2dc9081a916c37f25511",
    "2316425c084313c4727b5d5ac57e67f0cefcfd9d50c3b104aeaf08a6d5f3e18f",
    "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc",
    "221f0eda25e1d4d4e937f31fb616e977606f1ed9fde31ba1dbb702bcb87e4a7e",
    "3b9f8b283c63c4a4b51bbc14d62f01dd6955197804c11c11e27e2c98a06dae57",
    "a558d2f1b9ed0d340130e01fc6318769bd5d1f9de8c6c90a119a6347fe15e456",
    "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "9fa6d3f7e9bd552591ef3771664808be2554b8567348352e12cdeb7941ec6b58",
    "88bafe3ef105963f19a9a90682e5e13a2540319b80b0682063695e52edb6c07a",
    "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "34c472900bd2637c171f3ac7e65dfb2603723e73216200b83b4e7d047c10cdf8",
    "bf319f25b69c4854a5b54c7cbb12aaf9be381dcd8e42ba12f1e949f06cca3f94",
    "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    "b83d761bb616f835e3aa42e893dd67e6c404879f961c230db4be832d7d4edc0d",
    "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    "c2bd5072843a6051a135e9acb78c5e4096404f8d3c8bfd83163d6d798eb3d6c7",
    "bcf81bf4dc6f2d134559a120a967f14ae953d53e40660ea54e58c59c12324825",
    "f748a28f1ae76a1e838730d5b05b43df956330869c1522cc87a94e42b93cce59",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "c4002c5825b35fb6eefd8dc056ff1d7e20bf75193fd81dedad8ce4d1fcf1b141",
    "52e73477ee921e56e2ae98d144237653b7b7f998b92bfcd9fbbbb37c12d07cf7",
    "792aef37b15142e514d33bc554b065e33af86eb2728757ab2d625976271feffb",
    "bbb4c0f6b04502010c36cdccdbf1040a0ec848d6c780bfdc4e3fcd97cded303d",
    "d51b4848d3edc4a3098c6472bdd591557355d1d5c71ae71cff5eda6cf5e7ba48",
    "9dfbd2637ab26567f95e4071d94fb243a8fd65f02140de5bf2c54e6e328cbb12",
    "3c6516c5389c0d2fd9e16779a1658512c3843a475366e52a8919ba02e401759a",
    "fe66ce07e7db9a62e942cfad9ecda5f688d439d922e36e00b5e85887d1823a19",
    "a7bd73cf663ed90e23973283e9ec3214c9bfa228b4975272edad9429f0801f49",
    "1b5de044ebdd582562bdc9e332a116f99f516e642f621097eed30da2c1803ee9",
    "8752309c7dbc84284d155f20c3302c804a4edff6a18184a0f10320d4c6991089",
    "e6a64fa6a3c187355c76adbe101595317c1b7bc44db684433215fddddd84924d",
    "307f001c83429b8d4010a2f6d351128bc9230b543715add6a6227f0c5989964a",
    "c5b360eeaed52b3527e3ae4c89facc6e9bc5ec41c37344031895552036b1bfb4",
    "b95f313e2f26be5b29aaa0bf4fcba45f1e62235b5d981178d3e3d061160e8f34",
    "c44ab789b957781977cde98f8788cad4ec3f5f534cd07128d94a395171c72e5e",
    "0b426ab35e32dad94b216a2d9f738e8015315ee1ec4aa3579eb1c58f9882d348",
    "5876faf568326b39702294f6124b5fe9344cb2e49aeea25f2c87d091dc846356",
    "2448210fc3dced600cb78a48ee13d94a633c08558f02cfaf4b12eb655a27066d",
    "cf2ae8dac1fa57711ca20921f4961a7f9f95aef64974dd15a1aaa6d339f2a32c",
    "d9212a83a307c7570d69ca3db1423fcea96dcbd11c3422daf3add6ef7c09d192",
    "a48217f7f40e9f519f033de212b0fe4b4a7af107776dbc27670e887e0d3adbad",
    "d6555938ce06d2e665ed18f961d227f44e775b30c5d6ff1412938b282b1de550",
    "ff5440b0d0145e0d1816a330981623775a4eb23a5505d00b9131b33f8a8299a1",
    "c93f64cfca37d00e99485e8e2397f881e88653bc3f88d39a8998d1c87971bbeb",
    "f899b9f20e58592b0991a1a68ea65c60ba42a410315cf041b1f1dc133d063865",
    "88c74d172e9eff25bdc77a6edcd4493cdcf451998b4395575cc3495b1e705df1",
    "c0b040f6596e0d1c58b2f8a67b0a43a337cccbda6695b71a1ba3d15d46e0cab2",
    "e8f7590b891e75a772de249a770a0f73e3fd21064b04c44117f8d45c8b9a61cd",
    "ba574d90a20149f4b0b210cf59b29c11ebeb6f67ec92653dac98bda18eb992a0",
    "61e92b4b1cd1349db354ab296bbd09ecd284087a8e65c95cd3c4ff0cc21ab2b2",
    "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf",
    "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a",
    "83af861ca252252a04c762e90cee10728db3525bc9c7bfe7d2ec4f88a7712232",
    "1ecf104bcffc4e9b4e8579f885c5144e3191505fec88010aad6d00b1d18bcc6e",
    "5d2c29140858353094feaef3e3218337e920cafff1d986cebca917af8690728c",
    "67eb525e8a6c28cc486d0c9a63e5de90fde739e7d38a7473cef678732f11cb88",
    "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58",
    "d0a104fb9354226c7374c6abf55ea6c10f989fa8c16d448ae0e4545e4c76aefa",
    "5cd67641ac42a22f88d0f99208fc1888da17819f5ab22b96b39389fb666db7e2",
    "7937dcdfae49edb276686ab839a099f7a440794c03ecbfce401a4644d3731977",
    "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    "8f9202e30f93eb27d3216360568ee4d02c18280e25489811d008981680f33bb5",
    "b926aa5ecaf480a030e1843c569b1b03aa0c3644467535ff3d3c4be523a1f52f",
    "82108b857332e75211cdc6d43b151356d4385934156eba58de4e72dff56fcfd2",
    "e808077aafe2fca8c4f8e173a1a3b8cb6207a873498670f36f5677fc9dec78ae",
    "cccb6c73c2dfa1a956b8d4b745eb8e83e13447733298f5d5d87d91971374bf9d",
    "87cf5a82900d7d119a60cb1edbb8a17c2018c539634309904855a7c02b2333ee",
    "e39eade110adf70e68b70cd1b5ccf0809781eecf519bd84164712253b3ab4048",
    "f9a14f3e2f50088c8b8ce2383484376db5383f23ff46d7134ec080884d325e76",
    "9b047f65b8cd247f940a64232cbf61eec399d0501870be034d0e762f6db33f5a",
    "b97cdde84cf37b84e987023dd4a6520c80f7bc791521629ad11494b2cfd8b43c",
    "fc9b119353a26313bdcd57570e122ce3eda6cfbad95b1e2fc8d3ed299a3d223f",
)
PREFIX = "LIVE_HOME_DIRECTORY\t"
SQL_PREFIXES = ("CONTENT_SQL\t", "CONTENT_CREATE\t", "CONTENT_TX\t")
FEATURE_PREFIXES = ("FEATURE_SQL\t", "FEATURE_CREATE\t", "FEATURE_READ\t")
FOCUSED = (
    ("ssr::snapshot_live_home_directory::tests::", 6),
    ("persistence::public_content_sql::tests::", 5),
    ("ssr::snapshot_public_content_read::tests::", 2),
    ("persistence::public_feature_sql::tests::", 4),
)


def digest(path: Path) -> str:
    """Hash one exact source input."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def parent() -> dict[str, object]:
    """Load the accepted actual WSF source graph."""
    return runpy.run_path(str(PARENT), run_name="home_directory_parent")


def verify_pins() -> None:
    """Reject changed or unfrozen source before compiling or running it."""
    for path, expected in zip(DIRECT_INPUTS, PINNED_HASHES, strict=True):
        if digest(path) != expected:
            raise RuntimeError(f"changed live home directory input: {path}")
    parent()["verify_pins"]()


def rows(output: str, prefixes: tuple[str, ...]) -> tuple[str, ...]:
    """Keep exact JSON bytes and declared source observation order."""
    return tuple(
        line[line.index(prefix) :]
        for line in output.split("\n")
        for prefix in prefixes
        if prefix in line
    )


def check() -> None:
    """Exercise actual home source and Rust cache composition in two profiles."""
    verify_pins()
    wsf = parent()
    short, _, categories = wsf["parent"]()["parent"]()["launch"]()["parents"]()
    run, rust, node, ruff = (short[key] for key in ("run", "RUST", "NODE", "RUFF"))
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    # bind the actual runtime service aliases and vessel wrapper to the same source authority
    for oracle in (
        ORACLE,
        COMPOSITION_ORACLE,
        SQL_ORACLE,
        CONTENT_ORACLE,
        FEATURE_ORACLE,
    ):
        run(node, "--check", oracle)
        run(node, categories["PRETTIER"], "--check", oracle)
    run("/usr/bin/env", f"REPO_ROOT={ROOT}", node, COMPOSITION_ORACLE)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        SSR / "snapshot_live_home_directory.rs",
        SSR / "snapshot_notice_reads.rs",
        SSR / "snapshot_public_content_read.rs",
        ROOT / "rust/src/persistence/public_content_sql.rs",
        ROOT / "rust/src/persistence/keyed_find_or_create.rs",
        ROOT / "rust/src/persistence/public_feature_sql.rs",
        ROOT / "rust/src/api/public_feature_read.rs",
    )
    source_env = ("/usr/bin/env", f"REPO_ROOT={ROOT}", node)
    source_cases = (
        (FOCUSED[0][0], (PREFIX,), 8, (ORACLE, "--observe")),
        (FOCUSED[1][0], SQL_PREFIXES, 11, (SQL_ORACLE,)),
        (FOCUSED[3][0], FEATURE_PREFIXES, 11, (FEATURE_ORACLE,)),
    )
    expected = {}
    # reject dropped or unstable cases before invoking the compiler
    for name, prefixes, count, args in source_cases:
        observed = rows(run(*source_env, *args), prefixes)
        if len(observed) != count or observed != rows(
            run(*source_env, *args), prefixes
        ):
            raise RuntimeError(
                f"{name}: actual source observations incomplete or unstable"
            )
        expected[name] = (prefixes, observed)
    # the standalone typed service tests assert the same source-owned semantic fields
    content = rows(run(*source_env, CONTENT_ORACLE), ("PUBLIC_CONTENT\t",))
    if len(content) != 1 or content != rows(
        run(*source_env, CONTENT_ORACLE), ("PUBLIC_CONTENT\t",)
    ):
        raise RuntimeError(
            "actual public-content semantic observation incomplete or unstable"
        )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-live-home-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        base = wsf["harness_text"](scratch)
        # link the actual held loader and its required unmounted library graph
        scalar_ssr = f'pub mod ssr {{ #[path = r"{SSR / "snapshot_scalars.rs"}"] pub mod snapshot_scalars; }}'
        if base.count(scalar_ssr) != 1 or "pub mod discovery" in base:
            raise RuntimeError("unexpected duplicate SSR module")
        for namespace, source in (
            ("api", ROOT / "rust/src/api/public_content_read.rs"),
            ("api", ROOT / "rust/src/api/public_features.rs"),
            ("api", ROOT / "rust/src/api/public_feature_read.rs"),
            ("persistence", ROOT / "rust/src/persistence/keyed_find_or_create.rs"),
            ("persistence", ROOT / "rust/src/persistence/public_content_sql.rs"),
            ("persistence", ROOT / "rust/src/persistence/public_feature_sql.rs"),
        ):
            marker = f"pub mod {namespace} {{"
            if base.count(marker) != 1:
                raise RuntimeError(f"unexpected {namespace} module graph")
            base = base.replace(
                marker, marker + f'\n#[path = r"{source}"] pub mod {source.stem};', 1
            )
        ssr = (
            "pub mod ssr {\n"
            + '#![allow(dead_code, reason = "held library graph is linked for targeted source validation only")]\n'
            + "\n".join(
                f'#[path = r"{SSR / f"{module}.rs"}"] pub mod {module};'
                for module in (*MODULES, *CONTENT_MODULES)
                if module != "snapshot_scalars"
            )
            + f'\n#[path = r"{SSR / "snapshot_scalars.rs"}"] pub mod snapshot_scalars;\n'
            + "}\n"
        )
        harness.write_text(
            base.replace(scalar_ssr, ssr, 1)
            + f'\npub mod http {{ #[path = r"{ROOT / "rust/src/http/cache.rs"}"] pub mod cache; }}\n'
            + f'\n#[path = r"{ROOT / "rust/src/discovery/mod.rs"}"] pub mod discovery;\n',
            encoding="utf-8",
        )
        common = (
            "--edition=2024",
            "--test",
            "-Dwarnings",
            *short["compile_dependencies"](scratch),
            harness,
        )
        run(
            rust / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "home.rmeta",
        )
        run(
            rust / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            CONTENT_TESTS,
            "--emit=metadata",
            "-o",
            scratch / "content.rmeta",
        )
        for profile in ("0", "3"):
            binary = scratch / f"home-{profile}"
            run(rust / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            for name, count in FOCUSED:
                output = run(binary, name, "--nocapture", "--test-threads=1")
                if f"test result: ok. {count} passed; 0 failed" not in output:
                    raise RuntimeError(output)
                if name in expected:
                    prefixes, observed = expected[name]
                    if rows(output, prefixes) != observed:
                        raise RuntimeError(
                            f"{name}: actual source mismatch\n{output}\n{observed}"
                        )
            content_binary = scratch / f"content-{profile}"
            run(
                rust / "rustc",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                CONTENT_TESTS,
                "-C",
                f"opt-level={profile}",
                "-o",
                content_binary,
            )
            output = run(content_binary, "--test-threads=1")
            if "test result: ok. 7 passed; 0 failed" not in output:
                raise RuntimeError(output)
    verify_pins()
    print(
        "Actual live SSR home/content/features: 24 tests/profile, 30 exact source rows and one semantic public-content observation"
    )


if __name__ == "__main__":
    verify_pins()
    command = parent()["parent"]()["parent"]()["launch"]()["parents"]()[2][
        "isolated_command"
    ]()
    command[-1] = str(Path(__file__).resolve())
    subprocess.run(command, check=True, env=os.environ.copy())
    verify_pins()
