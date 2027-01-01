#!/usr/bin/env python3
"""Verify actual held WSF long refresh, shared provider and bulletin composition."""

from __future__ import annotations

import hashlib
import json
import os
import runpy
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
PERSISTENCE = ROOT / "rust/src/persistence"
API = ROOT / "rust/src/api"
VESSEL_WIRE_MODULE = "wsf_vessel_public_wire"
CAMERA_WIRE_MODULE = "wsf_camera_public_wire"
ROUTE_WIRE_MODULE = "wsf_route_public_wire"
TERMINAL_WIRE_MODULE = "wsf_terminal_public_wire"
TERMINAL_WIRE_ORACLE = API / "wsf_terminal_public_wire_node_oracle.cjs"
TERMINAL_WIRE_CASES = API / "wsf_terminal_public_wire_cases.tsv"
TERMINAL_DOCK_SQL_MODULE = "wsf_terminal_docks_sql"
TERMINAL_DOCK_SQL_ORACLE = PERSISTENCE / "wsf_terminal_docks_sql_node_oracle.cjs"
BULLETIN_BRIDGE_ORACLE = API / "request_refresh_node_oracle.cjs"
CHILD_WIRE_MODULES = (CAMERA_WIRE_MODULE, ROUTE_WIRE_MODULE)
CAMERA_WIRE_ORACLE = API / "wsf_camera_public_wire_node_fixture.cjs"
ROUTE_WIRE_ORACLE = API / "wsf_route_public_wire_node_fixture.cjs"
API_WIRE_MODULES = (
    "public_schedule_json",
    "public_schedule_service",
    "public_schedule_wire_slot",
    "public_schedule_wire_vessel",
    "public_schedule_wire",
    VESSEL_WIRE_MODULE,
    *CHILD_WIRE_MODULES,
    TERMINAL_WIRE_MODULE,
    "terminals",
    "bulletin_refresh",
    "request_refresh_flight",
    "wsf_bulletin_refresh_actual",
    "vessel_refresh",
    "vessels",
    "wsf_vessel_refresh_actual",
)
PARENT = JOBS / "wsf_bulletin_gateway_check.py"
TERMINAL_ORACLE = JOBS / "wsf_terminal_refresh_async_node_oracle.cjs"
CAMERA_GENERATOR = JOBS / "generate_wsf_camera_static_authority.cjs"
TERMINAL_GENERATOR = JOBS / "wsf_terminal_static_authority_generate.cjs"
ROUTE_GENERATOR = JOBS / "generate_wsf_route_static_authority.cjs"
VESSEL_GENERATOR = JOBS / "generate_wsf_vessel_static_authority.cjs"
CORRECTED_SQL_ORACLE = PERSISTENCE / "wsf_corrected_departure_sql_node_oracle.cjs"
LIFECYCLE_ORACLE = JOBS / "wsf_lifecycle_vessel_observation_node_oracle.cjs"
DIRECTORY_ORACLE = JOBS / "wsf_notification_categories_node_oracle.cjs"
ACTUAL_SHORT_TESTS = JOBS / "wsf_actual_short_model_composition_tests.rs"
FULL_SHORT_TESTS = JOBS / "wsf_notification_full_short_composition_tests.rs"
CORRECTED_SQL_MODULE = "wsf_corrected_departure_sql"
STATIC_GENERATED = (
    JOBS / "wsf_camera_static_catalog.generated.rs",
    JOBS / "wsf_terminal_static_authority_data.rs",
    JOBS / "wsf_route_static_catalog.generated.rs",
    JOBS / "wsf_vessel_static_catalog.generated.rs",
)
STATIC_GENERATORS = (
    CAMERA_GENERATOR,
    TERMINAL_GENERATOR,
    ROUTE_GENERATOR,
    VESSEL_GENERATOR,
)
NEW_JOBS = (
    "wsf_bulletin_terminal_adapter",
    "wsf_terminal_refresh_async_provider",
    "wsf_bulletin_notification_task",
    "wsf_terminal_model_cache",
    "wsf_route_model_cache",
    "wsf_camera_model_cache",
    "wsf_terminal_cache_effects",
    "wsf_camera_refresh_async",
    "wsf_vessel_metadata_async",
    "wsf_route_refresh_async",
    "wsf_admitted_bulletin_sql",
    "wsf_long_metadata_parallel",
    "wsf_long_refresh_async",
    "wsf_vessel_status_cache_effects",
    "wsf_camera_static_authority",
    "wsf_terminal_static_authority",
    "wsf_route_static_authority",
    "wsf_corrected_departure_cache_sql",
    "wsf_notification_model_directory",
)
DIRECT_INPUTS = (
    PARENT,
    TERMINAL_ORACLE,
    ROOT / "server/lib/wsf/index.ts",
    ROOT / "server/lib/wsf/updateTerminals.ts",
    ROOT / "server/lib/wsf/updateCameras.ts",
    ROOT / "server/lib/wsf/updateVessels.ts",
    ROOT / "server/lib/wsf/updateRoutes.ts",
    ROOT / "server/models/Vessel.ts",
    ROOT / "shared/data/vessels.json",
    ROOT / "server/lib/wsf/removedTerminals.ts",
    ROOT / "server/lib/wsf/date.ts",
    ROOT / "server/models/CacheableModel.ts",
    ROOT / "server/models/Terminal.ts",
    ROOT / "server/models/Route.ts",
    ROOT / "server/models/Camera.ts",
    ROOT / "shared/data/terminals.json",
    ROOT / "shared/data/cameras.json",
    ROOT / "shared/data/wsf-core.json",
    ROOT / "shared/contracts/routes.ts",
    ROOT / "server/services/public/vessels.ts",
    ROOT / "server/lib/sailingLifecycleNotifications.ts",
    LIFECYCLE_ORACLE,
    DIRECTORY_ORACLE,
    JOBS / "wsf_terminal_coordinate_presence.rs",
    JOBS / "wsf_terminal_coordinate_presence_tests.rs",
    JOBS / "wsf_vessel_model_cache.rs",
    JOBS / "wsf_vessel_model_cache_tests.rs",
    JOBS / "wsf_lifecycle_vessel_observation.rs",
    JOBS / "wsf_lifecycle_vessel_observation_tests.rs",
    JOBS / "wsf_metadata_json.rs",
    JOBS / "wsf_json_projection_tests.rs",
    API / f"{VESSEL_WIRE_MODULE}.rs",
    API / f"{VESSEL_WIRE_MODULE}_tests.rs",
    CAMERA_WIRE_ORACLE,
    ROUTE_WIRE_ORACLE,
    TERMINAL_WIRE_ORACLE,
    TERMINAL_WIRE_CASES,
    TERMINAL_DOCK_SQL_ORACLE,
    API / f"{TERMINAL_WIRE_MODULE}.rs",
    API / f"{TERMINAL_WIRE_MODULE}_tests.rs",
    API / "terminals.rs",
    API / "bulletin_refresh.rs",
    API / "bulletin_refresh_tests.rs",
    API / "request_refresh_flight.rs",
    API / "wsf_bulletin_refresh_actual.rs",
    API / "vessel_refresh.rs",
    API / "vessels.rs",
    API / "vessel_refresh_tests.rs",
    API / "wsf_vessel_refresh_actual.rs",
    ROOT / "server/controllers/api/vessels.ts",
    BULLETIN_BRIDGE_ORACLE,
    ROOT / "server/controllers/api/terminals.ts",
    ROOT / "server/services/public/bulletins.ts",
    ROOT / "node_modules/express/package.json",
    ROOT / "node_modules/express/lib/express.js",
    PERSISTENCE / f"{TERMINAL_DOCK_SQL_MODULE}.rs",
    PERSISTENCE / f"{TERMINAL_DOCK_SQL_MODULE}_tests.rs",
    ROOT / "server/lib/terminalLocations.ts",
    ROOT / "server/services/public/terminals.ts",
    ROOT / "server/models/TerminalLocationSetting.ts",
    ROOT / "shared/contracts/terminalLocations.ts",
    ROOT / "server/migrations/20261003000400-create-terminal-location-settings.js",
    *(API / f"{module}.rs" for module in CHILD_WIRE_MODULES),
    *(API / f"{module}_tests.rs" for module in CHILD_WIRE_MODULES),
    API / "public_schedule_wire_vessel.rs",
    API / "public_schedule_json.rs",
    *STATIC_GENERATED,
    *STATIC_GENERATORS,
    JOBS / "wsf_vessel_static_authority.rs",
    JOBS / "wsf_vessel_static_authority_tests.rs",
    CORRECTED_SQL_ORACLE,
    PERSISTENCE / f"{CORRECTED_SQL_MODULE}.rs",
    PERSISTENCE / f"{CORRECTED_SQL_MODULE}_tests.rs",
    ROOT / "shared/lib/arrays.ts",
    ROOT / "shared/lib/terminalSorting.ts",
    ROOT / "shared/lib/math.ts",
    ROOT / "shared/lib/identity.ts",
    ROOT / "shared/lib/objects.ts",
    JOBS / "wsf_terminal_refresh.rs",
    JOBS / "wsf_terminal_refresh_async.rs",
    JOBS / "wsf_terminal_refresh_async_tests.rs",
    JOBS / "wsf_camera_refresh.rs",
    JOBS / "wsf_vessel_metadata_refresh.rs",
    JOBS / "wsf_job_json_async_provider.rs",
    JOBS / "wsf_job_json_async_provider_tests.rs",
    JOBS / "wsf_job_json_provider_tests.rs",
    JOBS / "wsf_long_refresh.rs",
    JOBS / "wsf_capacity_provider.rs",
    JOBS / "wsf_vessel_status_provider.rs",
    JOBS / "wsf_capacity_refresh_async_tests.rs",
    JOBS / "wsf_vessel_status_async_tests.rs",
    JOBS / "wsf_short_refresh_async_effects.rs",
    JOBS / "wsf_short_refresh_async_effects_tests.rs",
    FULL_SHORT_TESTS,
    ACTUAL_SHORT_TESTS,
    *(JOBS / f"{module}.rs" for module in NEW_JOBS),
    *(JOBS / f"{module}_tests.rs" for module in NEW_JOBS),
)
PINNED_HASHES: tuple[str, ...] = (
    "78a8e4e4d2ce187dc7985d3c68952354b83ec0ca24f939a3bd7a27ba41d853d3",
    "b8f5a34d1a374fdaabae371a6467519dbbc0989992ec5e1e7da6aeed78b52f8b",
    "4e9399a4d93bdcd4f097aa29d6eadb35c9f776633dc3a76c92e19e6e8bea862f",
    "3a0a9b1b06c76dc37575ec0e7b39acb902de8c691e2de45ca723653d22cf9847",
    "ad5d5161fc8750320b5a7a73aea440a47893fbabe2230925c33cc08e5621f9e4",
    "73ef0d38c888eab1a731502d6f23f284f9582eec47ad750d4ec12de6f45c3be4",
    "85dfb1a344dbf542302eba35dccf94e20903b08de8156cc02ecfefff4996a7d1",
    "3777624733295d6ca9e75432358a773156b4a55c212b8a0874ae28ed5c9949df",
    "da97052c472a3e18699bbf6e1d44a7d4d711add14dad20d7cffcc2b97289def6",
    "4dd6d58fb4493f9a6f9a25798c0a5510661531d2ab7bbbd7595c18d95a044e4e",
    "327a6dc5c1582a6d8b3bc730a79e6ac3ea95fd219c67643f641b9ad7b3bcdca1",
    "65eb26afe697c279596c14206e7204c541809b0b1a1af5ad96faf4876e784f75",
    "a6a216a920ffb460d022d0ce151a8cb71b688d4f36048c49afd04d42d4cc5219",
    "d0f191f5d9077535489c559bf17e64ba4361afd5c688dda98911308082ba4a62",
    "41cb64d5ece723d1c261fa71274682a094d22652c7c0610d5245fc0eba1fdba3",
    "50cb9d00563bdfefb78e226a5b126e1408bdae09e527e64811ef9c6113ae6d36",
    "6047fc5330f34e0dfc82332d72257210eaee7ab933a8aac7701ac056c149541a",
    "f190f291d20b10275dc82f5164d7497889f1bc84bc4214ecbf035a3d14c904c3",
    "d15234747ff33c760994c4937f36f1537f104ccb396ecf60d3c13a1a9fa92ef7",
    "792aef37b15142e514d33bc554b065e33af86eb2728757ab2d625976271feffb",
    "ca56799195527ce5a01341f250cf11940c834b1ad82aaf1ce70c671d5feea45c",
    "7c33b0e2360187bd57682d623d5ca5384768f5fdd22dcc8100032a6d981e1c72",
    "2d3945869e55b98fad57877fa3590ee6b845439a2a9f9b7d35ae555ae90ac9a1",
    "e2b58b3b45455e3995e379e4012ce1be8e7520062e4cc9ba6e736fa68bc7face",
    "42b4cc91721e51e1f3b9d1c2f7bae9f0845548ddd101ee306b0a90af867221de",
    "e2efc8c3e7b32ce22504abcdf5746a2958dd0f027bada9fe1a9b0b04775be266",
    "16b431f9c9872d48e87faff5057a344804f96697080fbdd8db9950d4adf86ab3",
    "39be973211d0b3df236f34e9c4c77625a2893b4bee721a9281c9c4353b7d609f",
    "e635a08cee8eed7a4d6a9caff174ee4118a409a55939d064cbab3200d0370979",
    "fd4a80ea9416a5cf106f54a8a0c1c392ca79e9175fe5264a0d0da8ab6e23d52a",
    "d0ad065dc9a7d994f0afd479abf6be2f9cf855d7b925bd2ae703176aa30da5ac",
    "ebbf6ee1f7697b1b6dd190d1d8554abfc7684d7e4aac974515e5b08970448041",
    "10b0eb59fb9fe2c498ca3a3602835e91e6a6dd31410243071103c6cd0d43cf2f",
    "4edf9653c658da7e860993c0cfd2e502180d3e5f79116f2c2e83bf7a2d33e91c",
    "a1795fee79d15d607cf101ec9950297a5bad22e16269528c6c399f7058ea6c14",
    "941b11290c42b4ef0e100d38c7bd575de61b8603ec30b3c91ad781126cf0b10b",
    "3982bd86e2f17a4cdd4b14641941e4fd19204d74bfe75716fbddc41ecfd519e6",
    "73d375682b17255981b9919b19e54ce686136bc3d786f4bea7fea65dcb130db7",
    "25e0a8717a0f75f467bfb6a7013830561ef7d04ac120873d9345cff1819b4293",
    "195a2559fc70347538c192b7d2f291ec9a00f6cb1ac78f379c68e64e88ce7999",
    "0b6766fffe50e932c75385d8be5c0e10c1c4968f75267c40171c3dc32a0edbbc",
    "052c19cbf587ad801723e9e97de986928609aae0809b88ee9693a79a09c01f2c",
    "5d4a749dc42269647bd855cb006513bed932322a8b38c8c125f740aadd094b03",
    "7c18b1b0ecfa717391c6e1e3c25bf4f0fb6f22b65e2507f2b9da557df3af1dc5",
    "d2175fabc664d2b5f94c5648a02b868ce232d8b86be457b896706db3e0d41b38",
    "f49d9d28f9068bad8a14f42b655cf13630368544b3f131e378fe7f43a9e923f1",
    "70470245f3625d4885497b520b40b972d7c801e09bea9475d76dc10661d9ec26",
    "886ac37998d9cfb88102b7089a5c1d4c47c4bbd1a5dba1ecf5d8130f5bb7e803",
    "4b9619bc6fd449bd1a062e86a38c3607b6cbeb904a8b720f2a8baead9917d235",
    "2ae226d07f8de5b0df57112b32d5dea9b6c32887f2477c9cde771ff3c6880b31",
    "bf4bd593553ca504e44edb2bb62786d132ac29a5043776c58ef29350b32cce16",
    "3c1e01142dd42ec39a1dd2d339821a7948f9f486e8141e6c72ce09437d20ad8c",
    "633c946778540083d13381e63f36626331baeb8f02a07ab0b6337f4f34a10122",
    "9645053f08f43135ec21f46ae434e49e10528c9062fde7776b150f38a2335afe",
    "4f35e8273a5e78c35e778d14e4a8c80a81ca3e1fc8047dc87d2077b860404572",
    "c7595150a7cd3de7ab848eef589d0d0b3157e87d25ea59e44cdd418ef0e30ac5",
    "5659f34505dcfb45cf7ffbeafa3490ed33437da8b7af5f3d8cd282bb30e1cc59",
    "bf319f25b69c4854a5b54c7cbb12aaf9be381dcd8e42ba12f1e949f06cca3f94",
    "b83d761bb616f835e3aa42e893dd67e6c404879f961c230db4be832d7d4edc0d",
    "c76bf08a41bc856dd2e946a77e381e4524240106120eee2b7eaf7a3e94176abd",
    "62f617944d1feddd4f4e8f8d9988d153c28f7cb060e4df0b174fc7e7f4168d7c",
    "55e60b361890e068b7d4f2a61c3d9f1fbeaebf9490b261309e0493cf8ac057f9",
    "df0da79a1db5ac89612bd54d1d71f613b8da3c4d7f86e7f5b27a1e8b84d5ed73",
    "03eda1545da8be048a3c589087eb2b22533a9bc88273f1829bf13751a26bef48",
    "9713480b1ffa150c3053021d408ac5af7d4e2b0b557471f8a4f99c066e812810",
    "a25eea7b0b950107d21accee20354587da08c03dd4c402adb46d414afc427bd0",
    "eb48113234ed847c8755b1c379f19f9688d11fa49578948ed20aea7a8eebafd9",
    "f9528ccc96b3951e3536eca34dcfb294c8f4c28652480d4dc21ba82cb409e61f",
    "bb0968aab05a2a3aa3a6c472ac6962a2be57b65f7fa7d2bfccbb2a0797ae2780",
    "78b2968c3e51ff983fd2a63fcaad1e6faf4a7d3ee46ff75df7bb2678d7b70394",
    "f1a0f73201b630db144e93629c5941c26ea00faf8a869c6ad83759f1a06ca76e",
    "46aa03e10b39184ab468b5320a2f44b27aca93a449e52e014b9c40f964568903",
    "9a8cd92306e7f4178d9126bc8f1c979cca9656a49f6feae84574469d25e8bf5e",
    "256a994f44d7e2471102f11877a99bde5be6940fa94dcef2dc3b536100c0e065",
    "d045cd874e71aa6a7f1dd77a360712aa2e98f0b5745e1df4621ad7e4b7c7e8a4",
    "10e694c30aaf25c2c01e7e58a3708d38230434f853b20512dbbbb4fdfb53db24",
    "36e6c67e83bb76e719be74bece3886e64091e594f84e707bba6e3a4968f44c1b",
    "a1e86dac67deba4c829dbaad97edb44eb580a384fe8fcde22ece3a8fbec8c297",
    "5bacf953407f26279bae067e9e6075ec716958cb3c3a2cdacf9d3db1f5935ec1",
    "776875964a144009255ba37a196768c493baa94209deafc8a1c1b01586cf4b6b",
    "611e57d9394224eadb439e2c18f7116b06085480088fab0f69afa8d77bb2a45d",
    "52bbacd87821378d54eca38d7cc96abb393821702726fb3cefcb07b9b2533ffa",
    "c378ce750b2e0b49a599f257637846a0709a3135dd273b07968538129f191e6f",
    "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570",
    "f6d0feb4698695742310d790f125121884752946c37ba5a6bb7ff86c6029574b",
    "6d04f60652d641533e50b65ebcdf45f65dec556ebf85c0db4fbeea490effe36a",
    "992cfcf44dbd218618803c37663669a24cdb7b9a4d931da9222e2f8b7f164d79",
    "6b749890f4aa672486c6fdbe5583b546c0818eb0bf2f17e45e8d77916e94f9f0",
    "6df5f25cfeeb6d8b4a7db71463191272455f0ab35cc6f301e9be4a666c3f3018",
    "dca905411892c0aae721bf8d1882cf655296af2598ff822acccdbe2fb6514dcb",
    "b55c3ed8a1f40d9b90c0b1a706019a0246f159774f713ce5dc3bf593867d0ab7",
    "030b05dc8ef84aefc9f211c1b86c7ccb7518d8106981d96ae786ac3a2b3aa729",
    "7a2ec796b430422f228404aa34db50d67fef4c3cf41eba2a083ecf9dd49e950c",
    "0bae874ca068e424b399a2c44096418ee72a733c9c82fe644fe67aa83c2b4e58",
    "c9063e6f1a3b2077b96ac1b831a5e35a4ba8b8f94d1eb4834720abbba4f8ca15",
    "6d2e81d5edbc5b2d42e0e99684df24a445efa4afab2ca48f1a3665d480a9a701",
    "46086d53c657038102a529f4770866c14ab22a048ce1bb19ec94f81a1f23152c",
    "d6681b2f152acc37c5b052aa60633545f09e6cb0b261b2dbf63717f5c01514cb",
    "3a0624ee436a2af9cf3f3b48960cc350fb8ff9753c54b56950a100d85d3cd20f",
    "4d51a96f2bf640f920a99042c60c54f3fcde25f2b08502f40d9b9cccaeaf66e8",
    "04de827efca45e33c22f72901f756ccd5d134292003cb91e90263e401db03760",
    "c53809de57de56b9ca1a5009012a92a0b7d44ad5d57bded9b64b8105698d4ee4",
    "99b7b3f4a2946f3559e02483e76f2bf5eb9dded2fd22fcd3628325bd61e4eab9",
    "09a931928125980749c6925ae93bc1cdb325ce50b9bf2ef9450798ac57b6e6f4",
    "02df141ff431db8fdcefb86ca27933730effe2308315ee94b350ee834d7df5e9",
    "5f08d4a42dbcdd252f559fe3afbc8e74642e9666f3ab97ee4bfd4c881c9c87bb",
    "07092624a8a18fb3956e3a8ddbf804b5a428d9dbc93ca831a85a2ff43fe64330",
    "564cccb0bb9af51c3cebffe2c8a51cadf9d327e6e08fe6fcbf740430185b45e0",
    "d9e688a220f147587ca1c333aa041e55f002f676fbf3ea758d2db6aac7f04f19",
    "10259244841409e7b4724f91637325ed1eaefb07ffbb204f34c9cb002c3b3fde",
    "a44f91e0c74c4f70047b568184d896654adefd120c745a7fa7d8d2d362d90cae",
    "020dd2ccb32cfb90cc700bb2e8f34de331835528da6258973c091e79cc049355",
    "e2841b1db31d29e35a6a14826c944e0d68d31a5d1cf84750c9e9494532d8cca7",
    "95cab894ab7ac276c36ff84f336c3ca6ca1593a119bf0a096d8ecb7d545e6174",
    "6c9ca3e7f1945cdc6400baff5b89ca8227a5e818c760fd35c0fa8d1e9092ca2c",
    "3be383b3620f23c77509b902cf37f3a6b8cba25c908395a2fcfa92bdc29cc7f4",
    "b38c505462f556023c29d0d75d534c8edf5aa99a533a93946fe8b70f0174f7a9",
    "7af7b7037ea6c26cb492120c17e650ce029cd864f50aab795c471948228b3227",
    "62c4e1ee1406763085c68787cd7e6889a0accb9da1f8b2ab8b10de30da69668b",
    "e915d2fb78a84d0c8c3e685389165586db7581579e0db832a36a0a15565a4837",
    "8b08de830532cc6399df816e3de74ac3837cfdf3291772c99211dbc4a398fcb7",
    "957a5027cab8fede75c820ed5a1e8460e24f0c73950d1b1d334d5d7e88da7bd2",
    "9d02ed49bf2ce9754b49feea01f6f9aa7c6e4cf1b17ccadcc9380c6a347354c1",
    "7ebea3efb10e2830aabbce619a94c5aa8c1076a59126756a2112aa88cb7a44e9",
    "5ac41ebbb7cda334017765776360a0eaba0ee78eee169a09798160cb5ce67e59",
    "98440652598db9a70c25823fb8f1fb4a9931521eec1d5ea33360ce2bd5796a86",
    "1537acca566914d4030f310638d0684af53b6b7c6fa1bb2976de3fa6201395f3",
    "9c7a8d22a8c0ce7d7b6cda202757694929e8bef0a4e469931408cb1858f39ce5",
    "4e183fde3634757526a46fa7b1f6b3500158a19570189c009221db014f710650",
    "0031554e26cf3e5419cdaf2c313188c70282c7823119f1a4d5d1a0f5a2ad81ea",
    "036733046c6359e601d25446ff8081ebe13b6a85f4cc202a6f2fc3b8ce5378c8",
    "0c3981502f3955b08ef989a3964149f4ffc20b56dfaab62871b283e10924ccbb",
    "dbaf5c774b8808adc7ca712fe6d775169aac0115da45da21822be3faf64b66d2",
    "ab434bd367bb16dd47ee415a66483ff99b19c0669bc1bd6f20e031b77b3f1895",
    "abbf0e487ff9783db944942e2c5f5bdb27e8f6d0ce1abcc3eeea34edd6d9c2d4",
    "973756659c707855325c6652210577811d8c0809035bc264fbc65be45112a444",
    "bf5b8033aa860a92a992d76c3ea98da4814e092cdd12494f672b5ab13f17d2cb",
    "7cef2288c6f663a1d0c5615eda9e1e669441d621526e51bca1663f0fea39d0fe",
    "b9b5dd0b848671eeab1b562f68bfb9a87430b7c8a9550dff1c0e6fdb78777fe1",
    "e9443588b1e049f4f81154acdde95f63431646e184f72bd0bfbd98bf85819522",
    "088400daf6e3faa53e635af8db10dcaa42932702144e75a81d53bd26949bd634",
)
FOCUSED_COUNTS: tuple[tuple[str, int], ...] = (
    ("wsf_terminal_refresh::tests::", 7),
    ("wsf_terminal_refresh::async_refresh::tests::", 7),
    ("wsf_terminal_refresh_async_provider::tests::", 6),
    ("wsf_terminal_model_cache::tests::", 10),
    ("wsf_route_model_cache::tests::", 5),
    ("wsf_camera_model_cache::tests::", 6),
    ("wsf_terminal_cache_effects::tests::", 3),
    ("wsf_camera_refresh::tests::", 4),
    ("api::bulletin_refresh::tests::", 6),
    ("wsf_camera_refresh_async::tests::", 5),
    ("wsf_vessel_metadata_refresh::tests::", 8),
    ("wsf_vessel_model_cache::tests::", 7),
    ("wsf_vessel_metadata_async::tests::", 3),
    ("wsf_route_refresh_async::tests::", 8),
    ("wsf_job_json_async_provider::tests::", 3),
    ("wsf_job_json_provider_tests::", 10),
    ("wsf_admitted_bulletin_sql::tests::", 2),
    ("wsf_long_metadata_parallel::tests::", 2),
    ("wsf_long_refresh_async::tests::", 4),
    ("wsf_vessel_status_cache_effects::tests::", 6),
    ("wsf_vessel_status_async::tests::", 6),
    ("wsf_capacity_refresh_async::tests::", 7),
    ("wsf_short_refresh_async_effects::tests::", 2),
    (
        "notification_full_short_composition::admitted_full_composition_preserves_transition_state_and_manual_policy",
        1,
    ),
    (
        "notification_full_short_composition::actual_short_composition_shares_mutated_vessel_with_notifications",
        1,
    ),
    (
        "notification_full_short_composition::actual_public_vessel_refresh_reads_each_waiter_live_snapshot",
        1,
    ),
    ("wsf_camera_static_authority::tests::", 5),
    ("wsf_terminal_static_authority::tests::", 5),
    ("wsf_route_static_authority::tests::", 3),
    ("wsf_vessel_metadata_refresh::static_authority::tests::", 2),
    ("api::wsf_vessel_public_wire::tests::", 1),
    ("api::wsf_camera_public_wire::tests::", 1),
    ("api::wsf_route_public_wire::tests::", 2),
    ("api::wsf_terminal_public_wire::tests::", 2),
    ("persistence::wsf_terminal_docks_sql::tests::", 5),
    ("api::public_schedule_wire::tests::", 1),
    ("wsf_json_projection_tests::", 9),
    ("wsf_lifecycle_vessel_observation::tests::", 2),
    ("wsf_sailing_lifecycle_notifications::tests::", 9),
    ("wsf_notification_cache_source::tests::", 4),
    ("wsf_notification_actor_composition::tests::", 4),
    ("wsf_notification_model_directory::tests::", 2),
    ("wsf_metadata_json::terminal_coordinate_presence::tests::", 5),
    ("notification_short_refresh_launch::", 3),
    ("wsf_corrected_departure_cache_sql::tests::", 2),
    ("persistence::wsf_corrected_departure_sql::tests::", 6),
    ("wsf_public_schedule_cache::tests::", 4),
    ("wsf_public_schedule_cache::provider_tests::", 2),
    ("wsf_public_schedule_cache::order_tests::", 3),
    ("wsf_capacity_schedule_cache::tests::", 6),
    ("scheduled_wsf_worker_keeps_captured_null_and_missing_cancelled_estimate", 1),
    ("wsf_long_refresh::tests::", 8),
    ("wsf_capacity_provider::tests::", 7),
    ("wsf_vessel_status_provider::tests::", 8),
    ("wsf_bulletin_terminal_adapter::tests::", 5),
    ("wsf_bulletin_notification_task::tests::", 5),
    ("push_queue_submit_async::tests::", 9),
    ("wsf_notification_async_queue_gateway::tests::", 5),
    ("wsf_notification_sql_recipients_port::tests::", 1),
    ("wsf_bulletin_notifications::tests::", 6),
    ("wsf_bulletin_cache::tests::", 8),
    ("persistence::wsf_bulletin_sql::tests::", 11),
)


def digest(path: Path) -> str:
    """Hash one exact actual source or reference verifier."""
    with path.open("rb") as artifact:
        return hashlib.file_digest(artifact, "sha256").hexdigest()


def parent() -> dict[str, object]:
    """Load the accepted bulletin/gateway graph without replacing its owners."""
    return runpy.run_path(str(PARENT), run_name="terminal_actual_parent")


def verify_pins() -> None:
    """Require complete exact source evidence before importing inherited checks."""
    # incomplete pin sets cannot authorize compiler or source execution
    if len(DIRECT_INPUTS) != len(PINNED_HASHES):
        raise RuntimeError("actual terminal refresh pins are not frozen")
    # reject every direct source change before loading parent executable helpers
    for artifact, expected in zip(DIRECT_INPUTS, PINNED_HASHES, strict=True):
        if digest(artifact) != expected:
            raise RuntimeError(f"changed actual terminal refresh input: {artifact}")
    parent()["verify_pins"]()


def harness_text(scratch: Path) -> str:
    """Compose actual provider, cache, persistence and notification task owners."""
    gateway = parent()
    base = gateway["harness_text"](scratch)
    # retain the actual canonical shared modules needed by the linked job owners
    contract_path = str(ROOT / "rust/src/contract/mod.rs")
    canonical_path = str(ROOT / "rust/src/contract/source_graph.rs")
    # newer inherited graphs may already select the canonical contract root
    if base.count(canonical_path) == 1 and base.count(contract_path) == 0:
        pass
    elif base.count(contract_path) == 1 and base.count(canonical_path) == 0:
        base = base.replace(contract_path, canonical_path, 1)
    else:
        raise RuntimeError("unexpected inherited contract source root")

    # the actual public JSON route now reuses the same scalar owner as SSR
    if "pub mod ssr {" in base:
        raise RuntimeError("unexpected inherited SSR scalar namespace")
    base += f'\npub mod ssr {{ #[path = r"{ROOT / "rust/src/ssr/snapshot_scalars.rs"}"] pub mod snapshot_scalars; }}\n'

    # the actual-only test extends the accepted fixture in a volatile wrapper, not its parent graph
    original = FULL_SHORT_TESTS.read_text(encoding="utf-8")
    fixture_include = 'include!("wsf_short_refresh_async_effects_tests.rs");'
    original_path = (
        f'#[path = r"{FULL_SHORT_TESTS}"] mod notification_full_short_composition;'
    )
    sink_tests_path = scratch / "current_scheduler_job_sink_tests.rs"
    sink_tests = sink_tests_path.read_text(encoding="utf-8")
    unused_sibling_accessors = (
        """impl DirectPorts {
    /// expose effect borrows to sibling composition tests
    pub(crate) fn borrows(&self) -> &[&'static str] {
        &self.borrows
    }

    /// expose ordered leaderboard calls to sibling composition tests
    pub(crate) fn leaderboard_calls(&self) -> &[&'static str] {
        &self.leaderboard.calls
    }
}

""",
        """impl AcquisitionInputs {
    /// expose acquisition clock calls to sibling composition tests
    pub(crate) const fn acquisition_calls(&self) -> usize {
        self.acquisition_calls
    }
}

""",
        """impl LeaseDatabase {
    /// expose transaction starts to sibling composition tests
    pub(crate) const fn begin_calls(&self) -> usize {
        self.begin_calls
    }

    /// expose committed running mutations to sibling composition tests
    pub(crate) const fn mark_calls(&self) -> usize {
        self.mark_calls
    }
}

""",
    )
    # terminal composition does not mount the sibling assertions owning these accessors
    for accessor in unused_sibling_accessors:
        # reject inherited fixture drift rather than removing an approximate method body
        if sink_tests.count(accessor) != 1:
            raise RuntimeError("unexpected inherited scheduler fixture accessor")
        sink_tests = sink_tests.replace(accessor, "", 1)
    if original.count(fixture_include) != 1 or sink_tests.count(original_path) != 1:
        raise RuntimeError("unexpected full short fixture graph")
    actual_short = scratch / FULL_SHORT_TESTS.name
    actual_short.write_text(
        original.replace(
            fixture_include,
            f'include!(r"{JOBS / "wsf_short_refresh_async_effects_tests.rs"}");\n'
            f'include!(r"{ACTUAL_SHORT_TESTS}");',
            1,
        ),
        encoding="utf-8",
    )
    sink_tests_path.write_text(
        sink_tests.replace(
            original_path,
            f'#[path = r"{actual_short}"] mod notification_full_short_composition;',
            1,
        ),
        encoding="utf-8",
    )
    marker = "pub mod jobs {"
    reexports = "pub use crate::{"
    persistence_marker = "pub mod persistence {"
    api_marker = "pub mod api {"
    # the pinned inherited graph owns these root/module boundaries exactly once
    if any(
        base.count(boundary) != 1
        for boundary in (marker, reexports, persistence_marker, api_marker)
    ):
        raise RuntimeError("unexpected actual WSF module graph")
    # the inherited bulletin graph now owns the terminal alias modules
    inherited_jobs = gateway["ROUTE_ALIAS_JOBS"]
    direct_jobs = [module for module in NEW_JOBS if module not in inherited_jobs]
    modules = [
        f'#[path = r"{JOBS / f"{module}.rs"}"] pub mod {module};'
        for module in direct_jobs
    ]
    modules.append(
        f'#[path = r"{JOBS / "wsf_job_json_provider_tests.rs"}"] mod wsf_job_json_provider_tests;'
    )
    modules.append(
        f'#[path = r"{JOBS / "wsf_json_projection_tests.rs"}"] mod wsf_json_projection_tests;'
    )
    return (
        base.replace(marker, "\n".join((*modules, marker)), 1)
        .replace(reexports, f"{reexports}{', '.join(direct_jobs)}, ", 1)
        .replace(
            persistence_marker,
            "\n".join(
                (
                    persistence_marker,
                    f'#[path = r"{PERSISTENCE / f"{CORRECTED_SQL_MODULE}.rs"}"] pub mod {CORRECTED_SQL_MODULE};',
                    f'#[path = r"{PERSISTENCE / f"{TERMINAL_DOCK_SQL_MODULE}.rs"}"] pub mod {TERMINAL_DOCK_SQL_MODULE};',
                )
            ),
            1,
        )
        .replace(
            api_marker,
            "\n".join(
                (
                    api_marker,
                    *(
                        f'#[path = r"{API / f"{module}.rs"}"] pub mod {module};'
                        for module in API_WIRE_MODULES
                    ),
                )
            ),
            1,
        )
    )


def wire_case_lines(output: str) -> tuple[str, ...]:
    """Retain each full serialized source representation, including key order."""
    return tuple(line for line in output.split("\n") if line.startswith("case;"))


def check() -> None:
    """Compare actual source ordering and prove warning-denied held composition."""
    verify_pins()
    bulletin = parent()
    runtime = bulletin["parent"]()
    launch = runtime["launch"]()
    short, _, categories = launch["parents"]()
    run = short["run"]
    rust = short["RUST"]
    node = short["NODE"]
    ruff = short["RUFF"]
    trace_map = bulletin["trace_map"]
    run(ruff, "check", "--no-cache", __file__)
    run(ruff, "format", "--no-cache", "--check", __file__)
    run(node, "--check", TERMINAL_ORACLE)
    run(node, categories["PRETTIER"], "--check", TERMINAL_ORACLE)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        JOBS / "wsf_terminal_refresh.rs",
        JOBS / "wsf_terminal_refresh_async.rs",
        JOBS / "wsf_terminal_refresh_async_tests.rs",
        JOBS / "wsf_camera_refresh.rs",
        JOBS / "wsf_vessel_metadata_refresh.rs",
        JOBS / "wsf_job_json_async_provider.rs",
        JOBS / "wsf_job_json_provider_tests.rs",
        JOBS / "wsf_capacity_provider.rs",
        JOBS / "wsf_vessel_status_provider.rs",
        JOBS / "wsf_capacity_refresh_async_tests.rs",
        JOBS / "wsf_vessel_status_async_tests.rs",
        JOBS / "wsf_short_refresh_async_effects.rs",
        JOBS / "wsf_short_refresh_async_effects_tests.rs",
        FULL_SHORT_TESTS,
        ACTUAL_SHORT_TESTS,
        *(JOBS / f"{module}.rs" for module in NEW_JOBS),
        *(JOBS / f"{module}_tests.rs" for module in NEW_JOBS),
    )
    # prove all generated held authorities come from exact canonical source bytes
    for generator in STATIC_GENERATORS:
        run(node, "--check", generator)
        run(node, categories["PRETTIER"], "--check", generator)
        run(node, generator, "--check")
    run(node, TERMINAL_GENERATOR, "--self-test")
    run(node, ROUTE_GENERATOR, "--self-test")
    for oracle in (
        CAMERA_WIRE_ORACLE,
        ROUTE_WIRE_ORACLE,
        TERMINAL_WIRE_ORACLE,
        TERMINAL_DOCK_SQL_ORACLE,
        BULLETIN_BRIDGE_ORACLE,
    ):
        run(node, "--check", oracle)
        run(node, categories["PRETTIER"], "--check", oracle)
    run(node, "--check", LIFECYCLE_ORACLE)
    run(node, categories["PRETTIER"], "--check", LIFECYCLE_ORACLE)
    run(node, "--check", CORRECTED_SQL_ORACLE)
    run(node, categories["PRETTIER"], "--check", CORRECTED_SQL_ORACLE)
    run(
        rust / "rustfmt",
        "--edition=2024",
        "--check",
        *STATIC_GENERATED,
        API / f"{VESSEL_WIRE_MODULE}.rs",
        API / f"{VESSEL_WIRE_MODULE}_tests.rs",
        *(API / f"{module}.rs" for module in CHILD_WIRE_MODULES),
        *(API / f"{module}_tests.rs" for module in CHILD_WIRE_MODULES),
        API / f"{TERMINAL_WIRE_MODULE}.rs",
        API / f"{TERMINAL_WIRE_MODULE}_tests.rs",
        API / "bulletin_refresh.rs",
        API / "wsf_bulletin_refresh_actual.rs",
        API / "vessel_refresh.rs",
        API / "wsf_vessel_refresh_actual.rs",
        PERSISTENCE / f"{TERMINAL_DOCK_SQL_MODULE}.rs",
        PERSISTENCE / f"{TERMINAL_DOCK_SQL_MODULE}_tests.rs",
        API / "public_schedule_wire_vessel.rs",
        JOBS / "wsf_vessel_static_authority.rs",
        JOBS / "wsf_vessel_static_authority_tests.rs",
        PERSISTENCE / f"{CORRECTED_SQL_MODULE}.rs",
        PERSISTENCE / f"{CORRECTED_SQL_MODULE}_tests.rs",
    )
    static_terminal_source = run(node, TERMINAL_GENERATOR, "--trace")
    static_route_source = run(node, ROUTE_GENERATOR, "--emit-oracle")
    camera_catalog_source = run(node, CAMERA_GENERATOR, "--emit-oracle")
    vessel_catalog_source = run(node, VESSEL_GENERATOR, "--emit-oracle")
    corrected_sql_source = run(node, CORRECTED_SQL_ORACLE)
    # these sources include provenance, not a fabricated Rust-side trace
    if (
        json.loads(camera_catalog_source)["sourceHash"]
        != digest(ROOT / "shared/data/cameras.json")
        or json.loads(vessel_catalog_source)["sourceHash"]
        != digest(ROOT / "shared/data/vessels.json")
        or len(trace_map(corrected_sql_source, "TRACE ")) != 1
    ):
        raise RuntimeError(
            "generated catalog or corrected SQL source evidence incomplete"
        )
    terminal_source = run(node, TERMINAL_ORACLE)
    cache_source = run(node, TERMINAL_ORACLE, "--cache-models")
    metadata_source = run(node, TERMINAL_ORACLE, "--long-metadata")
    orchestration_source = run(node, TERMINAL_ORACLE, "--long-orchestration")
    vessel_wire_source = run(node, TERMINAL_ORACLE, "--vessel-wire")
    lifecycle_source = run(node, LIFECYCLE_ORACLE)
    directory_source = run(node, DIRECTORY_ORACLE, "--terminal-directory-slug")
    camera_wire_source = run(node, CAMERA_WIRE_ORACLE)
    route_wire_source = run(node, ROUTE_WIRE_ORACLE)
    terminal_wire_source = run(node, TERMINAL_WIRE_ORACLE)
    dock_sql_source = run(node, TERMINAL_DOCK_SQL_ORACLE)
    bulletin_bridge_source = run(
        node, BULLETIN_BRIDGE_ORACLE, "--actual-bulletin-bridge"
    )
    vessel_bridge_source = run(node, BULLETIN_BRIDGE_ORACLE, "--actual-vessel-bridge")
    post_find_source = run(node, bulletin["MODEL_ORACLE"], "--post-find")
    sql_source = run(node, bulletin["SQL_ORACLE"])
    # source observations must remain stable across independent isolated runs
    if (
        static_terminal_source != run(node, TERMINAL_GENERATOR, "--trace")
        or static_route_source != run(node, ROUTE_GENERATOR, "--emit-oracle")
        or camera_catalog_source != run(node, CAMERA_GENERATOR, "--emit-oracle")
        or vessel_catalog_source != run(node, VESSEL_GENERATOR, "--emit-oracle")
        or corrected_sql_source != run(node, CORRECTED_SQL_ORACLE)
        or terminal_source != run(node, TERMINAL_ORACLE)
        or cache_source != run(node, TERMINAL_ORACLE, "--cache-models")
        or metadata_source != run(node, TERMINAL_ORACLE, "--long-metadata")
        or orchestration_source != run(node, TERMINAL_ORACLE, "--long-orchestration")
        or vessel_wire_source != run(node, TERMINAL_ORACLE, "--vessel-wire")
        or lifecycle_source != run(node, LIFECYCLE_ORACLE)
        or directory_source != run(node, DIRECTORY_ORACLE, "--terminal-directory-slug")
        or camera_wire_source != run(node, CAMERA_WIRE_ORACLE)
        or route_wire_source != run(node, ROUTE_WIRE_ORACLE)
        or terminal_wire_source != run(node, TERMINAL_WIRE_ORACLE)
        or dock_sql_source != run(node, TERMINAL_DOCK_SQL_ORACLE)
        or bulletin_bridge_source
        != run(node, BULLETIN_BRIDGE_ORACLE, "--actual-bulletin-bridge")
        or vessel_bridge_source
        != run(node, BULLETIN_BRIDGE_ORACLE, "--actual-vessel-bridge")
        or post_find_source != run(node, bulletin["MODEL_ORACLE"], "--post-find")
        or sql_source != run(node, bulletin["SQL_ORACLE"])
    ):
        raise RuntimeError("actual terminal source observations are not deterministic")
    static_terminal_expected = trace_map(static_terminal_source)
    static_route_expected = trace_map(static_route_source)
    terminal_expected = trace_map(terminal_source)
    cache_expected = trace_map(cache_source)
    metadata_expected = trace_map(metadata_source)
    orchestration_expected = trace_map(orchestration_source)
    vessel_wire_expected = trace_map(vessel_wire_source)
    lifecycle_expected = trace_map(lifecycle_source)
    directory_expected = trace_map(directory_source)
    terminal_wire_expected = trace_map(terminal_wire_source, "TRACE ")
    dock_sql_expected = trace_map(dock_sql_source, "TRACE ")
    bulletin_bridge_expected = trace_map(bulletin_bridge_source, "TRACE ")
    vessel_bridge_expected = trace_map(vessel_bridge_source, "TRACE ")
    child_wire_expected = {
        "api::wsf_camera_public_wire::tests::": wire_case_lines(camera_wire_source),
        "api::wsf_route_public_wire::tests::": wire_case_lines(route_wire_source),
    }
    post_find_expected = trace_map(post_find_source)
    sql_expected = trace_map(sql_source, "TRACE ")
    if (
        len(static_terminal_expected) != 1
        or len(static_route_expected) != 1
        or len(terminal_expected) != 5
        or len(cache_expected) != 1
        or len(metadata_expected) != 3
        or len(orchestration_expected) != 1
        or len(vessel_wire_expected) != 2
        or len(lifecycle_expected) != 1
        or len(directory_expected) != 1
        or len(terminal_wire_expected) != 2
        or len(dock_sql_expected) != 1
        or len(bulletin_bridge_expected) != 1
        or len(vessel_bridge_expected) != 1
        or tuple(map(len, child_wire_expected.values())) != (4, 7)
        or len(post_find_expected) != 1
        or len(sql_expected) != 1
    ):
        raise RuntimeError("actual terminal source observations are incomplete")
    # every new and affected test owner must execute its exact reviewed count
    if not FOCUSED_COUNTS or any(count <= 0 for _, count in FOCUSED_COUNTS):
        raise RuntimeError("actual terminal refresh test counts are not frozen")
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-terminal-actual-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "harness.rs"
        harness.write_text(harness_text(scratch), encoding="utf-8")
        dependencies = short["compile_dependencies"](scratch)
        common = ("--edition=2024", "--test", "-Dwarnings", *dependencies, harness)
        run(
            rust / "clippy-driver",
            *common,
            "--emit=metadata",
            "-o",
            scratch / "terminal.rmeta",
        )
        route_common = (
            "--edition=2024",
            "--test",
            "-Dwarnings",
            API / "vessel_refresh_tests.rs",
        )
        run(
            rust / "clippy-driver",
            *route_common,
            "--emit=metadata",
            "-o",
            scratch / "vessel-route.rmeta",
        )
        # exercise the same actual source and async custody in both build profiles
        for profile in ("0", "3"):
            route_binary = scratch / f"vessel-route-{profile}"
            run(
                rust / "rustc",
                *route_common,
                "-C",
                f"opt-level={profile}",
                "-o",
                route_binary,
            )
            route_result = run(route_binary, "--test-threads=1")
            # retain regression evidence for the changed generic public refresh gate
            if "test result: ok. 4 passed; 0 failed" not in route_result:
                raise RuntimeError(route_result)
            binary = scratch / f"terminal-actual-{profile}"
            run(rust / "rustc", *common, "-C", f"opt-level={profile}", "-o", binary)
            observed = {}
            failures = []
            # finish all suites in the current binary so one failing test cannot hide another
            for name, count in FOCUSED_COUNTS:
                try:
                    result = run(binary, name, "--nocapture", "--test-threads=1")
                except RuntimeError as failure:
                    failures.append(f"{name}: {failure}")
                    continue
                if f"test result: ok. {count} passed; 0 failed" not in result:
                    failures.append(f"{name}: {result}")
                    continue
                # the exact child wire bytes include source JSON key order
                if name in child_wire_expected:
                    actual = wire_case_lines(result)
                    if actual != child_wire_expected[name]:
                        failures.append(f"{name}: source wire mismatch: {actual}")
                        continue
                traces = trace_map(result, "TRACE ")
                if observed.keys() & traces.keys():
                    raise RuntimeError("duplicate terminal refresh trace across suites")
                observed.update(traces)
            # every focused suite must pass before parity or the next profile is considered
            if failures:
                raise RuntimeError("\n".join(failures))
            # the real full short composition must execute its own transition trace
            if "notification-full-short" not in observed:
                raise RuntimeError(
                    "actual notification short composition trace missing"
                )
            # compare actual terminal ordering, post-find model data and retained SQL shape
            for expected in (
                static_terminal_expected,
                static_route_expected,
                terminal_expected,
                cache_expected,
                metadata_expected,
                orchestration_expected,
                vessel_wire_expected,
                lifecycle_expected,
                directory_expected,
                terminal_wire_expected,
                dock_sql_expected,
                bulletin_bridge_expected,
                vessel_bridge_expected,
                post_find_expected,
                sql_expected,
            ):
                actual = {label: observed.get(label) for label in expected}
                if any(
                    actual[label] is None
                    or json.loads(actual[label]) != json.loads(expected[label])
                    for label in expected
                ):
                    raise RuntimeError(
                        f"actual terminal source mismatch:\n{actual}\n{expected}"
                    )
    print(
        f"WSF actual shared refresh: {len(static_terminal_expected) + len(static_route_expected) + len(terminal_expected) + len(cache_expected) + len(metadata_expected) + len(orchestration_expected) + len(vessel_wire_expected) + len(lifecycle_expected) + len(directory_expected) + len(terminal_wire_expected) + len(dock_sql_expected) + len(bulletin_bridge_expected) + len(vessel_bridge_expected) + len(post_find_expected) + len(sql_expected) + sum(map(len, child_wire_expected.values()))} source observations and "
        f"{sum(count for _, count in FOCUSED_COUNTS)} focused Rust tests plus 4 existing vessel route regressions passed in debug and optimized profiles"
    )


if __name__ == "__main__":
    verify_pins()
    # keep all compiler products volatile and all provider/DB work synthetic
    command = parent()["parent"]()["launch"]()["parents"]()[2]["isolated_command"]()
    command[-1] = str(Path(__file__).resolve())
    subprocess.run(command, check=True, env=os.environ.copy())
    verify_pins()
