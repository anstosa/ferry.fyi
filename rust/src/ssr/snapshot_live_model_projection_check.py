#!/usr/bin/env python3
"""Verify SSR source projections against actual live WSF model publications."""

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
VESSEL_ORACLE = SSR / "snapshot_route_map_live_vessels_actual_oracle.cjs"
TERMINAL_ORACLE = SSR / "snapshot_live_terminal_projection_node_fixture.cjs"
LEADERBOARD_ORACLE = SSR / "snapshot_leaderboard_live_directories_actual_oracle.cjs"
COMPOSITION_ORACLE = SSR / "snapshot_live_service_composition_oracle.cjs"
SCHEDULE_ORACLE = SSR / "snapshot_actual_schedule_consumers_node_oracle.cjs"
SCHEDULE_PARENT = SSR / "snapshot_actual_schedule_read_check.py"
CAMERA_PARENT = ROOT / "rust/src/jobs/wsf_camera_frame_model_source_check.py"
TODAY_ORACLE = SSR / "snapshot_actual_today_node_oracle.cjs"
MODULES = (
    "snapshot_scalars",
    "snapshot_route_map_vessels",
    "snapshot_terminal_projection",
    "snapshot_route_map_live_vessels",
    "snapshot_live_terminal_projection",
)
LOADER_MODULES = (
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
    "snapshot_directional_schedule_document",
    "snapshot_directional_schedule_loader",
    "snapshot_directional_schedule_sources",
    "snapshot_generation",
    "snapshot_home",
    "snapshot_identity",
    "snapshot_json",
    "snapshot_route_map_document",
    "snapshot_route_map_loader",
    "snapshot_schedule_projection",
    "snapshot_today",
    "snapshot_today_document",
    "snapshot_leaderboard_document",
    "snapshot_leaderboard_loader",
    "snapshot_leaderboard_sources",
    "supervisor",
    "snapshot_directional_live_terminal_read",
    "snapshot_route_map_live_loader",
    "snapshot_leaderboard_live_directories",
    "snapshot_notice_reads",
    "snapshot_public_content_read",
    "snapshot_directional_alert_documents",
    "snapshot_directional_alert_loader",
    "snapshot_terminal_details_document",
    "snapshot_terminal_details_loader",
    "snapshot_live_directional_notices",
    "snapshot_home_loader",
    "snapshot_live_home_directory",
    "snapshot_actual_schedule_read",
    "snapshot_actual_directional_schedule_group",
    "snapshot_actual_route_map_schedule",
    "snapshot_live_leaderboard_services",
    "snapshot_camera_route",
    "snapshot_camera_route_loader",
    "snapshot_actual_camera_group",
    "snapshot_actual_camera_services",
    "snapshot_actual_directional_services",
    "snapshot_today_loader",
    "snapshot_actual_today",
    "snapshot_directional_fare_document",
    "snapshot_directional_fare_loader",
    "snapshot_directional_fare_source",
    "snapshot_public_fare_catalog_read",
    "snapshot_actual_fare_services",
)
LOADER_TESTS = (
    "snapshot_directional_live_terminal_read",
    "snapshot_route_map_live_loader",
    "snapshot_leaderboard_live_directories",
)
DIRECT_INPUTS = (
    PARENT,
    *(SSR / f"{module}.rs" for module in MODULES),
    *(SSR / f"{module}_tests.rs" for module in MODULES if module != "snapshot_scalars"),
    VESSEL_ORACLE,
    TERMINAL_ORACLE,
    SSR / "snapshot_terminal_projection_oracle.rs",
    ROOT / "rust/spikes/js_number_text.rs",
    ROOT / "server/ssr/publicSnapshot.ts",
    ROOT / "shared/lib/ssrValidation.ts",
    ROOT / "shared/contracts/ssr.ts",
    ROOT / "shared/contracts/cameras.ts",
    ROOT / "shared/contracts/terminals.ts",
    ROOT / "shared/contracts/vessels.ts",
    ROOT / "node_modules/typescript/lib/typescript.js",
    ROOT / "node_modules/html-to-text/package.json",
    ROOT / "node_modules/luxon/package.json",
    ROOT / "node_modules/luxon/build/node/luxon.js",
    *(SSR / f"{module}.rs" for module in LOADER_MODULES),
    *(SSR / f"{module}_tests.rs" for module in LOADER_TESTS),
    *(
        SSR / f"{module}.rs"
        for module in (
            "canonical_resolver_catalog",
            "refresh_window_transitions",
            "generated_renderer_contract",
            "route_projection",
            "snapshot_schema_projection",
        )
    ),
    ROOT / "rust/src/contract/generated_ads.rs",
    ROOT / "rust/spikes/js_number_text_tests.rs",
    LEADERBOARD_ORACLE,
    COMPOSITION_ORACLE,
    ROOT / "server/ssr/composition.ts",
    ROOT / "server/services/public/vessels.ts",
    ROOT / "server/services/public/terminals.ts",
    ROOT / "shared/lib/objects.ts",
    SSR / "snapshot_public_content_read_tests.rs",
    ROOT / "rust/src/api/public_content_read.rs",
    ROOT / "rust/src/persistence/public_content_sql.rs",
    ROOT / "rust/src/persistence/public_content_sql_tests.rs",
    ROOT / "rust/src/persistence/keyed_find_or_create.rs",
    SSR / "snapshot_live_home_directory_tests.rs",
    *(
        ROOT / f"rust/src/discovery/{name}.rs"
        for name in (
            "mod",
            "assetlinks",
            "assetlinks_contract",
            "robots",
            "robots_contract",
            "selection",
        )
    ),
    ROOT / "rust/src/http/cache.rs",
    SCHEDULE_ORACLE,
    SCHEDULE_PARENT,
    SSR / "snapshot_actual_schedule_read_tests.rs",
    SSR / "snapshot_actual_directional_schedule_group_tests.rs",
    SSR / "snapshot_actual_route_map_schedule_tests.rs",
    SSR / "snapshot_live_leaderboard_services_tests.rs",
    ROOT / "rust/src/api/leaderboards.rs",
    ROOT / "rust/src/api/public_leaderboard_read.rs",
    ROOT / "rust/spikes/js_whitespace.rs",
    SSR / "snapshot_actual_camera_group_tests.rs",
    CAMERA_PARENT,
    TODAY_ORACLE,
    SSR / "snapshot_actual_today_tests.rs",
    ROOT / "scripts/register-esbuild.js",
    ROOT / "server/tsconfig.json",
    ROOT / "rust/src/api/public_features.rs",
    ROOT / "rust/src/api/public_feature_read.rs",
    ROOT / "rust/src/persistence/public_feature_sql.rs",
    ROOT / "rust/src/persistence/public_feature_sql_tests.rs",
    SSR / "snapshot_public_fare_catalog_read_tests.rs",
    ROOT / "rust/src/api/fares.rs",
    ROOT / "rust/src/api/public_fare_task_owner.rs",
    ROOT / "rust/src/api/public_fare_catalog_service.rs",
    ROOT / "rust/src/api/public_fare_catalog_service_tests.rs",
)
PINNED_HASHES: tuple[str, ...] = (
    "af2d37e3a71e63b09f8b703d387fac09386d5977d34c4b13d42beb0a57a4c04a",
    "1b546ce84930a00289f35dd6531ac7b9ac55f81f176c995f010f3c95d8c54ae0",
    "856abc0b3a20cb6c95aa230e44bf92be9823cb8c6ce12896b43295a44604f3bc",
    "14a8739315d5bf1d25bde880838fd1b048178b1c42eaad2b45ddb1702c3207f5",
    "f31abaf10e338a70a4849e9cc57786f53d5f0d730cb7378cdeeb58e6a8109d22",
    "273fbe3994c7d702bf8fb7cdecaca9726f9bfcdbe3e8a16650534194bb32d36e",
    "3676dd465041ab430d80c5bd9c838f1aa085ac6dc9b24dec7229bf22b5554bac",
    "df01026e1eef7a7aa40cb5019bfa20d69bd89bfabed484ee3f41b697c93b2f2d",
    "baa4670bc06e6f485c7a8de8283f4e5d18748b99e7dfec08bf66f02b3d64515e",
    "c101b14037f40440801fd914e6b0267f502c5ed18185ce21cd306f1ae8e42a07",
    "2ba75aea298f9259828a604791c8abe8bd2ee4e2100b1f3e57bf92ef7ed31778",
    "20c862b067db6f0afa937304b05f6e39ad3739146a298e79f59ea820439dee3d",
    "cd3cc031d5ba232d1de0ff220b8d0a2f2926b5c36ff629d5802356837cf16ce3",
    "ac3be3e24653c35a7f8f95dd6ef2d66f785abf779097b206e8d2472160f5ccc8",
    "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    "c2bd5072843a6051a135e9acb78c5e4096404f8d3c8bfd83163d6d798eb3d6c7",
    "bcf81bf4dc6f2d134559a120a967f14ae953d53e40660ea54e58c59c12324825",
    "3254e8262ff3546a0407e1c5dd53ca890f99bdad13bd97ea3c3e82e957abbbd4",
    "f748a28f1ae76a1e838730d5b05b43df956330869c1522cc87a94e42b93cce59",
    "c9130a679a4dc58a029f373171b1a48b2bab56e37d9b8a33facae3cd4c5aeae9",
    "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    "29ed7a8fc180e25a0e31bd83a393c4a344b400a81c5d6a23e084a3d62a4dec4b",
    "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    "e46d2d8d8508237d9a4a84f3cd327b672332c39ec0ca7bd452301336e75008f3",
    "4691bfb5d2c923abe0923fed13c73d6cfe61d4f7e90bb370bae5af247414b875",
    "214ae3d94f2e5128b05a06e55faa5185d583cd78d5de1d0b6dc45737da02574d",
    "11a8a7462557392072bcb9ea48e300eaf6cb12d28867c97a883774fc0889483d",
    "706c409db7eb191afdad9408ece67d03447ae5dd6030534def1c32a149a469e4",
    "ce4643ce9a27ccbc188499d29919661a9937f4cdaa78ca9ea33834d30920833b",
    "d8597658f0b367549f8f3d536cd003d8ff65c443b7e889dc407b00faa0712e09",
    "14a782bd4cfaac45b0e6e097d4d8c5c48df412cb0e74760e23e8ff0d678e24a5",
    "67ef51920af833c79c0ff88efc356d0478cbbb4102c58c2c26d0d3f742d24beb",
    "328e882f501db33516d3a42739a580d9d726765e2c7ae03801ed16b05ebfdfef",
    "2e06abd8a8d4fc044332dd4862006e34112872a9ad0370637a22828c8f6f9d68",
    "56e01adb7e1edaeeec853bb6bb4231f47871848d4af1420e8cba0b182f403f08",
    "418347b807c6d4bffc5b222b014d29496c83bc4c42093a2bd75c7ab04a11bee6",
    "85f1e5cedd4fa799a3316d49b204d5e231377138c5fe20e1fac315749e44da35",
    "71a1cfc79e55262c07d80f37a7b2bcd78dd0af61e2d82326df00f8c70f740f0f",
    "f1a024f469494888f02bc3b4ede08878c3ad56e0f20f7ddad255cea5ac8cfd00",
    "8ef2f1f60f7a87e1d5cca1adbacc1497064cc1649bdc2e60e37d2abbeb003f69",
    "05933d2d823b26ccea811f05b6801b3cc218fdc5ddc0c318ddf56049dde421bf",
    "a6bef9660f200494cf27c68ee6642e2946c2cff2cc84b50e00bdc687b2f99704",
    "09998744926c84ed6e170d21d3cf51c7bcf65c3e291f65bcecb81eae8270c7d4",
    "08ae2cdc6333ea320eb9850e792212d30a3210f014ce69fb400b9a0bc954b8cd",
    "edc485c2c983f8ae251b1786af0fb889487649088c2ce9533bc2fbe447375753",
    "74001c9955c6a601ed2aa6392040f29a9a87af860b9ebc94d69d0c52ee3ef2f6",
    "14e483e54050d616480444bec733918568de712e34d0d9e7910bd812803d0994",
    "a90ab301af4a2655d043acc7ceee9adc4b3ccb08adebf14b008433f1f6c6e9b7",
    "c401da105c6330b287a2fbd7d457bb33165fc2d24a12bf4a12cb1306bbcd1add",
    "fe66ce07e7db9a62e942cfad9ecda5f688d439d922e36e00b5e85887d1823a19",
    "a7bd73cf663ed90e23973283e9ec3214c9bfa228b4975272edad9429f0801f49",
    "3c6516c5389c0d2fd9e16779a1658512c3843a475366e52a8919ba02e401759a",
    "835b2f911fdd3a39731159533db6945b6772a12f00801d31e306349ba82f30b1",
    "c588f21b43286da281559f490c118a7de009c1e3efa981b8f7100397699682e7",
    "d698a1384d8a5bff3a5f8dfb6276c9c75d40144d3a5b147525ed0a04fd1ad116",
    "1823a0a5a1b677b0b92a7853ab464af22ed441a76005c43b2033bde69cdf93c8",
    "d51b4848d3edc4a3098c6472bdd591557355d1d5c71ae71cff5eda6cf5e7ba48",
    "9dfbd2637ab26567f95e4071d94fb243a8fd65f02140de5bf2c54e6e328cbb12",
    "9daaf65edf33735ed18744422a26ca062454425934195856703e280780a7ab5a",
    "d3fd31355d0a2f6a30572abcefabe1194e506c842b820123ad4166124484c96b",
    "bb616cbc9de69ded2e3ebd52a3c178f6c77ae6d9f6cc7a314755abf192378048",
    "5b7f089e18f2e25067e67be0c277d5ce67900607515845c25725ef9834a1537d",
    "c63db313ad0f6d343edcb959f543037c6681a4454416c6c1668a1accbafdd38e",
    "3e9c0c4c7728ddcfb53a71d01653219b65b0efba085a6b9a62c86f4ee680fee7",
    "4511f8acc1fbe4c763f514f2e83e3e322a63e8be813f2dc9081a916c37f25511",
    "57087d2ca61208d394feb6f6288c7ba5dd397df0d779724ccabee831722a73a7",
    "602e016ccee4216d88846e058f109844ae059c821b2e7a26fe1c1c59118ce850",
    "5166f209387d5a5d3c75a587a64e79b9a8ff0eed57b7b57ae514b2594c8a6883",
    "1fe339d7ee849834342cc398ac1d2f512a595b3556d30d9e0b8f16e741efc4c1",
    "7b222b9791c5962b7492db6c9503553903b61471f334e951109dfc96119a77b8",
    "20de00e3967fa6efd75325d468e5fd2b62fe9191e69ae97659164629a3906d99",
    "24f0d27c472ed9d9be7081a036ca0feb7ff4a22254456b2beb0a4a7e4071a105",
    "63c0c5bf0a6a94d9266686d3be598f209da2676b67d8bdac5c1483ac92a926fc",
    "6f0937655b3e53f1360b81320663656b48dd7f8cc21f0a12199233bb688f6d3a",
    "f2ab80fc23089c4e7b5c13d2ddda05001934d1f52dc5f045526726a03784393a",
    "496676db8268702db647c5d8b567aad7d1d5206ae90157dc432b5af266fd1ff7",
    "a2ad3f61a303baf69a01151a793458bfdffe119d33353a78b087d54a3b136f55",
    "905ab8635c9519493d4f49b4c982ade823620ee8205e99db3f1a19e37b6d0dfb",
    "67172192e93156b939ea07d62acd4e49ca75e5ca35fb0111c2718e6b3ed1237d",
    "d99ff2f0a8945437df021e69a25c3233697547b60b92c5c22bfc107f6b517bd6",
    "ffa7d0002851741f791957d77178c8fe8ef1b8a1e5144077877e21d3d724b688",
    "a811667ea9c8a6614adcecde0a6b1aa5d86843f597b68ef58845258690a14582",
    "f6e9a11ac34776ddae5fab40658450548be1fb352a327b4ad491411c59f73098",
    "5ffab5ed0f5e2a34d8fb36d4dbecbd9dbac383371f534d0feabe88c7b41ab5e9",
    "2316425c084313c4727b5d5ac57e67f0cefcfd9d50c3b104aeaf08a6d5f3e18f",
    "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc",
    "221f0eda25e1d4d4e937f31fb616e977606f1ed9fde31ba1dbb702bcb87e4a7e",
    "3b9f8b283c63c4a4b51bbc14d62f01dd6955197804c11c11e27e2c98a06dae57",
    "a558d2f1b9ed0d340130e01fc6318769bd5d1f9de8c6c90a119a6347fe15e456",
    "88bafe3ef105963f19a9a90682e5e13a2540319b80b0682063695e52edb6c07a",
    "bbb4c0f6b04502010c36cdccdbf1040a0ec848d6c780bfdc4e3fcd97cded303d",
    "509778090f758477a7651ee82758abe2d0e99123e5178494537d924eae84517a",
    "c4002c5825b35fb6eefd8dc056ff1d7e20bf75193fd81dedad8ce4d1fcf1b141",
    "52e73477ee921e56e2ae98d144237653b7b7f998b92bfcd9fbbbb37c12d07cf7",
    "792aef37b15142e514d33bc554b065e33af86eb2728757ab2d625976271feffb",
    "b83d761bb616f835e3aa42e893dd67e6c404879f961c230db4be832d7d4edc0d",
    "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    "1b5de044ebdd582562bdc9e332a116f99f516e642f621097eed30da2c1803ee9",
    "8752309c7dbc84284d155f20c3302c804a4edff6a18184a0f10320d4c6991089",
    "b95f313e2f26be5b29aaa0bf4fcba45f1e62235b5d981178d3e3d061160e8f34",
    "c44ab789b957781977cde98f8788cad4ec3f5f534cd07128d94a395171c72e5e",
    "714f7fc7385be3f80be7088d06100f79045badaa547795f78148e6b76a9b2f13",
    "9fa6d3f7e9bd552591ef3771664808be2554b8567348352e12cdeb7941ec6b58",
    "5876faf568326b39702294f6124b5fe9344cb2e49aeea25f2c87d091dc846356",
    "2448210fc3dced600cb78a48ee13d94a633c08558f02cfaf4b12eb655a27066d",
    "cf2ae8dac1fa57711ca20921f4961a7f9f95aef64974dd15a1aaa6d339f2a32c",
    "a48217f7f40e9f519f033de212b0fe4b4a7af107776dbc27670e887e0d3adbad",
    "d6555938ce06d2e665ed18f961d227f44e775b30c5d6ff1412938b282b1de550",
    "ff5440b0d0145e0d1816a330981623775a4eb23a5505d00b9131b33f8a8299a1",
    "c93f64cfca37d00e99485e8e2397f881e88653bc3f88d39a8998d1c87971bbeb",
    "5c44eb308084ff4d12817398ba12144e89b04ec7e76e4080b6e25d256e0328d0",
    "5b81a31142fe34687a85ca63d06bf61a1c653b88bfddd56697e99034c68f9287",
    "27e3733dcad8a057095bfd50fe3d8dd9d88631f50e9f3dc0ef545874ebc4b254",
    "096b4dbc4c873ea680202cb2b6f05856f7fba710c5f90bf222e753bda12380e1",
    "c2b4f10bac1b33a1a5f5a772a221d99d0111f137b969522f170965bb28e43ff4",
    "b8bd8d72a62bfeef955d05c67fb44b2fbbcb7c198d2528dbb9363a05e74cec76",
    "2eeac0602a94fdae2243c718c45f9de0e71bcdf0d5f2e4ceb2b2e367146ba725",
    "55d1b3aa2e0aaa6478930973676034169f5d6d423d742a1a3e4e3b6611ba74d5",
    "c2c688d57b8c48bf6237279314bbadd25cd622424f439d20d923dbdabb68dd6f",
    "3b5d9bf2c41a4f62a237d354609add7329dc0134635b5d02cd55509cafbc96bb",
    "7cfa7528f5d86907a231560bc9dd380706cfd92960f3a54648e7bd9e02dae3d0",
    "3eee65976c9564047d2b3515dfe701c5ac3d369ba11d62618635dd89f0a8ee18",
    "4e9883577c99956817f09e1ab53704200910a42829e5870fb35cc8f923d42c68",
    "61e92b4b1cd1349db354ab296bbd09ecd284087a8e65c95cd3c4ff0cc21ab2b2",
    "7953867a760c7e0444329b30acdfca245dc19732be958a46004a8f7204392ca2",
    "5cd67641ac42a22f88d0f99208fc1888da17819f5ab22b96b39389fb666db7e2",
    "7937dcdfae49edb276686ab839a099f7a440794c03ecbfce401a4644d3731977",
    "8f9202e30f93eb27d3216360568ee4d02c18280e25489811d008981680f33bb5",
    "b926aa5ecaf480a030e1843c569b1b03aa0c3644467535ff3d3c4be523a1f52f",
    "af8433b28d44eb58ae553814bb1dcdb083438d8cbcf9dd2ac4a66ffac1094499",
    "e37daca24ea49f482b046bb722d121695c09da88935eba7610683766579cc834",
    "67c8260cc7cbce299932cbd511279c942c323cf97e7e04e9d667352ade953efc",
    "7c13c0a2d176cef5c08bf56ef2ce5cb46f02869a06654f74dc7f0b6397a8744c",
    "dafcd736c06f2b683e2053df7371c08292aa0b572141ec47360778099ad685ea",
)
FOCUSED = (
    ("ssr::snapshot_route_map_live_vessels::tests::", 7),
    ("ssr::snapshot_live_terminal_projection::tests::", 7),
    ("ssr::snapshot_directional_live_terminal_read::tests::", 10),
    ("ssr::snapshot_route_map_live_loader::tests::", 2),
    ("ssr::snapshot_leaderboard_live_directories::tests::", 3),
    ("ssr::snapshot_actual_directional_schedule_group::tests::", 3),
    ("ssr::snapshot_actual_route_map_schedule::tests::", 4),
    ("ssr::snapshot_live_leaderboard_services::tests::", 2),
    ("ssr::snapshot_actual_camera_group::tests::", 1),
    ("ssr::snapshot_actual_today::tests::", 7),
)
REGRESSIONS = (
    # both standalone roots also execute six shared scalar formatter regressions
    (SSR / "snapshot_route_map_vessels_tests.rs", 14),
    (SSR / "snapshot_terminal_projection_oracle.rs", 14),
)


def digest(path: Path) -> str:
    """Hash one exact source artifact."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def parent() -> dict[str, object]:
    """Load the accepted actual WSF graph provider."""
    return runpy.run_path(str(PARENT), run_name="live_ssr_parent")


def verify_pins() -> None:
    """Fail before compiling or evaluating any changed source."""
    for artifact, expected in zip(DIRECT_INPUTS, PINNED_HASHES, strict=True):
        if digest(artifact) != expected:
            raise RuntimeError(f"changed live SSR projection input: {artifact}")
    parent()["verify_pins"]()
    runpy.run_path(str(SCHEDULE_PARENT))["verify_pins"]()
    runpy.run_path(str(CAMERA_PARENT))["verify_pins"]()


def protocol_lines(output: str, prefix: str) -> tuple[str, ...]:
    """Preserve emitted JSON bytes and exact oracle case order."""
    return tuple(
        line[line.index(prefix) :] for line in output.split("\n") if prefix in line
    )


def check() -> None:
    """Compile actual model and snapshot owners and compare real TS observations."""
    verify_pins()
    wsf = parent()
    short, _, categories = wsf["parent"]()["parent"]()["launch"]()["parents"]()
    run = short["run"]
    rust = short["RUST"]
    node = short["NODE"]
    ruff = short["RUFF"]
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    for oracle in (
        VESSEL_ORACLE,
        TERMINAL_ORACLE,
        LEADERBOARD_ORACLE,
        COMPOSITION_ORACLE,
        SCHEDULE_ORACLE,
        TODAY_ORACLE,
    ):
        run(node, "--check", oracle)
        run(node, categories["PRETTIER"], "--check", oracle)
    source_env = (
        "/usr/bin/env",
        f"REPO_ROOT={ROOT}",
        f"PUBLIC_SNAPSHOT_FILE={ROOT / 'server/ssr/publicSnapshot.ts'}",
        f"SSR_VALIDATION_FILE={ROOT / 'shared/lib/ssrValidation.ts'}",
        f"TS_NODE_PROJECT={ROOT / 'server/tsconfig.json'}",
    )
    # prove the actual production aliases and detached public vessel wrapper
    run(*source_env, node, COMPOSITION_ORACLE)
    source_cases = (
        (FOCUSED[0][0], "LIVE-SSR\t", 15, (VESSEL_ORACLE,)),
        (FOCUSED[1][0], "LIVE_TERMINAL_CASE ", 1, (TERMINAL_ORACLE, "--observe")),
        (
            FOCUSED[4][0],
            "LIVE_LEADERBOARD_DIRECTORIES\t",
            2,
            (LEADERBOARD_ORACLE, "--observe"),
        ),
        (FOCUSED[6][0], "ACTUAL_ROUTE_MAP_SCHEDULE\t", 5, (SCHEDULE_ORACLE,)),
        (
            FOCUSED[9][0],
            "ACTUAL_TODAY_CASE ",
            3,
            (
                ROOT / "scripts/register-esbuild.js",
                TODAY_ORACLE,
            ),
        ),
    )
    expected = {}
    # repeated inert source execution must retain every case and its byte order
    for name, prefix, count, args in source_cases:
        rows = protocol_lines(run(*source_env, node, *args), prefix)
        if len(rows) != count or rows != protocol_lines(
            run(*source_env, node, *args), prefix
        ):
            raise RuntimeError(f"{name}: actual source cases incomplete or unstable")
        expected[name] = (prefix, rows)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        SSR / "snapshot_route_map_live_vessels.rs",
        SSR / "snapshot_live_terminal_projection.rs",
        SSR / "snapshot_live_directional_notices.rs",
        SSR / "snapshot_actual_directional_schedule_group.rs",
        SSR / "snapshot_actual_route_map_schedule.rs",
        SSR / "snapshot_live_leaderboard_services.rs",
        SSR / "snapshot_actual_camera_group.rs",
        SSR / "snapshot_actual_camera_services.rs",
        SSR / "snapshot_actual_directional_services.rs",
        SSR / "snapshot_actual_today.rs",
        SSR / "snapshot_actual_fare_services.rs",
        *(SSR / f"{module}.rs" for module in LOADER_TESTS),
    )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-live-ssr-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        base = wsf["harness_text"](scratch)
        # compose actual modules at their real source paths, not fixture reimplementations
        scalar_ssr = f'pub mod ssr {{ #[path = r"{SSR / "snapshot_scalars.rs"}"] pub mod snapshot_scalars; }}'
        if base.count(scalar_ssr) != 1:
            raise RuntimeError("unexpected duplicate SSR module")
        marker = "pub mod api {"
        if base.count(marker) != 1 or "pub mod discovery" in base:
            raise RuntimeError("unexpected public content module graph")
        base = base.replace(
            marker,
            marker
            + "\n"
            + "\n".join(
                f'#[path = r"{ROOT / "rust/src/api" / (name + ".rs")}"] pub mod {name};'
                for name in (
                    "public_content_read",
                    "leaderboards",
                    "public_leaderboard_read",
                    "camera_frames",
                    "public_features",
                    "public_feature_read",
                    "fares",
                    "public_fare_task_owner",
                    "public_fare_catalog_service",
                )
            ),
            1,
        )
        marker = "pub mod persistence {"
        if base.count(marker) != 1:
            raise RuntimeError("unexpected content persistence module graph")
        base = base.replace(
            marker,
            marker
            + "\n"
            + "\n".join(
                f'#[path = r"{ROOT / "rust/src/persistence" / (name + ".rs")}"] pub mod {name};'
                for name in (
                    "keyed_find_or_create",
                    "public_content_sql",
                    "public_feature_sql",
                )
            ),
            1,
        )
        marker = "pub mod jobs {"
        if base.count(marker) != 1 or "pub mod http {" in base:
            raise RuntimeError("unexpected camera-frame module graph")
        base = base.replace(
            marker,
            marker
            + "\n"
            + "\n".join(
                f'#[path = r"{ROOT / "rust/src/jobs" / (name + ".rs")}"] pub mod {name};'
                for name in (
                    "camera_frame_status_tracker",
                    "javascript_object_key_order",
                    "public_camera_frame_service",
                    "wsf_camera_frame_model_source",
                )
            ),
            1,
        )
        base += (
            "\npub mod http {\n"
            + f'#[path = r"{ROOT / "rust/src/http/cache.rs"}"] pub mod cache;\n'
            + f'#[path = r"{ROOT / "rust/src/http/http_date.rs"}"] pub mod http_date;\n'
            + "}\n"
        )
        ssr = (
            "pub mod ssr {\n"
            + '#![allow(dead_code, reason = "held library graph is linked for targeted source validation only")]\n'
            + "\n".join(
                f'#[path = r"{SSR / f"{module}.rs"}"] pub mod {module};'
                for module in (*MODULES, *LOADER_MODULES)
                if module != "snapshot_scalars"
            )
            + f'\n#[path = r"{SSR / "snapshot_scalars.rs"}"] pub mod snapshot_scalars;\n'
            + "}\n"
        )
        harness.write_text(
            base.replace(scalar_ssr, ssr, 1)
            + f'\n#[path = r"{ROOT / "rust/src/discovery/mod.rs"}"] pub mod discovery;\n',
            encoding="utf-8",
        )
        dependencies = short["compile_dependencies"](scratch)
        common = ("--edition=2024", "--test", "-Dwarnings", *dependencies, harness)
        run(
            rust / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "live-ssr.rmeta",
        )
        # the prior projectors have standalone test roots rather than inline modules
        for source, _ in REGRESSIONS:
            run(
                rust / "clippy-driver",
                "--edition=2024",
                "--test",
                "-Dwarnings",
                source,
                "--emit=metadata",
                "-o",
                scratch / f"{source.stem}.rmeta",
            )
        for profile in ("0", "3"):
            binary = scratch / f"live-ssr-{profile}"
            run(rust / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            for name, count in FOCUSED:
                output = run(binary, name, "--nocapture", "--test-threads=1")
                if f"test result: ok. {count} passed; 0 failed" not in output:
                    raise RuntimeError(output)
                if name in expected:
                    prefix, rows = expected[name]
                    actual = protocol_lines(output, prefix)
                    if actual != rows:
                        raise RuntimeError(
                            f"{name}: live SSR source mismatch:\n{actual}\n{rows}"
                        )
            # retain the exact standalone regression suites in both profiles
            for source, count in REGRESSIONS:
                regression = scratch / f"{source.stem}-{profile}"
                run(
                    rust / "rustc",
                    "--edition=2024",
                    "--test",
                    "-Dwarnings",
                    source,
                    "-C",
                    f"opt-level={profile}",
                    "-o",
                    regression,
                )
                output = run(regression, "--test-threads=1")
                if f"test result: ok. {count} passed; 0 failed" not in output:
                    raise RuntimeError(output)
    verify_pins()
    print(
        f"Actual live SSR model projection and loaders: {sum(count for _, count in (*FOCUSED, *REGRESSIONS))} tests/profile, {sum(len(rows) for _, rows in expected.values())} exact source cases"
    )


if __name__ == "__main__":
    verify_pins()
    command = parent()["parent"]()["parent"]()["launch"]()["parents"]()[2][
        "isolated_command"
    ]()
    command[-1] = str(Path(__file__).resolve())
    subprocess.run(command, check=True, env=os.environ.copy())
    verify_pins()
