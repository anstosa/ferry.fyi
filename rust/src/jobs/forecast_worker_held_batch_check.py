#!/usr/bin/env python3
"""Verify the detached worker batch over frozen real schedule ancestry."""

from __future__ import annotations

import hashlib
import json
import runpy
import subprocess
import tempfile
from pathlib import Path

JOBS = Path(__file__).resolve().parent
ROOT = JOBS.parents[2]
PIPELINE_CHECK = JOBS / "forecast_slot_pipeline_check.py"
BRIDGE_CHECK = JOBS / "forecast_schedule_held_slot_check.py"
COORDINATOR_CHECK = JOBS / "forecast_schedule_coordinator_check.py"
COORDINATOR_PINS = JOBS / "forecast_schedule_coordinator_pins.json"
POSTGRES_FIXTURE = JOBS / "forecast_postgres_settlement_node_fixture.cjs"
TIMING_ORACLE = JOBS / "wsf_capacity_projected_timing_oracle.cjs"
PROVIDER_ORACLE = JOBS / "wsf_schedule_provider_postgres_oracle.cjs"
PROVIDER_ORACLE_LABEL = "wsf schedule provider findOne oracle"
PROVIDER_PREPARED_LABEL = "wsf schedule provider prepared oracle"
SERVICE = ROOT / "rust/src/api/public_schedule_service.rs"
SERVICE_FIXTURE = ROOT / "rust/src/api/public_schedule_service_node_fixture.cjs"
SERVICE_LABEL = "public schedule service oracle"
COORDINATOR_PINS_SHA256 = (
    "6a84f7d4d79faa620a6bd22c07e34159c73b36618443e1078ee4cc36dbab1a56"
)
EXTRA_PINS = {
    "rust/src/jobs/wsf_schedule_provider_postgres.rs": (
        "ea5d98fcfa6597d4867ca069edf4b3ec91716cb480292c9ef97822fa9fd95c14"
    ),
    "rust/src/jobs/wsf_schedule_provider_postgres_tests.rs": (
        "ac3f4f490bd48faba813123b83ac1585c4095844b1cf5650afa6c92969ce9a36"
    ),
    "rust/src/jobs/wsf_schedule_provider_postgres_oracle.cjs": (
        "58d94bda6ec20388a78742bcd97f4575e8ef4390a6bb8548f7899ada90f24a23"
    ),
    "server/lib/db.ts": (
        "535fe249f34445ec447f4ba9e98153550b97178ff3020ebbdf7c534ef80e853b"
    ),
    "server/tsconfig.json": (
        "7953867a760c7e0444329b30acdfca245dc19732be958a46004a8f7204392ca2"
    ),
    "shared/lib/strings.ts": (
        "a32fb78ea3c89730ee8a9879878c9cbc9ae6c51ac0841dcf611d01ad635ed827"
    ),
    "yarn.lock": ("7d2d6f5d0938017045bb479ccfa91689b75ea117c209083b01fbe2a0a79ed0b1"),
    "node_modules/sequelize/package.json": (
        "7549212df1c0b263cdee3b2026961ee206b75661555c56e03f97e078a74e3bdf"
    ),
    "node_modules/sequelize/lib/model.js": (
        "2b961e66251e95cc832472bfb51b78ac3f218a2dd07ce2cbf8875f08209ccc8a"
    ),
    "node_modules/sequelize/lib/sequelize.js": (
        "83af861ca252252a04c762e90cee10728db3525bc9c7bfe7d2ec4f88a7712232"
    ),
    "node_modules/sequelize/lib/dialects/abstract/query-generator.js": (
        "67eb525e8a6c28cc486d0c9a63e5de90fde739e7d38a7473cef678732f11cb88"
    ),
    "node_modules/sequelize/lib/dialects/postgres/query-generator.js": (
        "23df316c6a6b60bb2e57c3336297b9ca3c4303f2608aa19ce510c80051cb4e58"
    ),
    "node_modules/sequelize/lib/dialects/postgres/data-types.js": (
        "d0a104fb9354226c7374c6abf55ea6c10f989fa8c16d448ae0e4545e4c76aefa"
    ),
    "node_modules/tsconfig-paths/package.json": (
        "534782c3658c87fcab9d541e8ac4d28df5d1f2b09ffa57d4f438d65c5e052421"
    ),
    "node_modules/tsconfig-paths/register.js": (
        "fff6c32d217c6147376561b0a8afe6ae6d1389baba1de410fca0c365bc3f9686"
    ),
    "node_modules/tsconfig-paths/lib/register.js": (
        "db9383642060a1e3337b38f6c054e81f97a526aac4c3c1a6b1f39e5be43516fe"
    ),
    "node_modules/tsconfig-paths/lib/config-loader.js": (
        "b5989b67d233c7807ce5739f1592b1d1332c4ed021529854fc8f2c47f64207df"
    ),
    "node_modules/tsconfig-paths/lib/match-path-sync.js": (
        "cc3ec470f4f70d3dd3195fdcfd12427f437eef5766a93b0b8e7a0e0320ffec9c"
    ),
    "rust/src/jobs/wsf_owned_schedule_crossing.rs": (
        "51918f706f1faff9a742cf826cc58560f24dab390fc4d7637a84651a7cb79f78"
    ),
    "rust/src/jobs/wsf_public_schedule_provider_tests.rs": (
        "3be6d4db7edbeecccf699ac4f9348825e3a517663b9ebea5827565914676387c"
    ),
    "rust/src/jobs/wsf_schedule_tidal_merge.rs": (
        "adb472be70fd46b494c11f4c4413f73e312d2e5cb4648f6ffc858da7baecf80b"
    ),
    "server/lib/wsf/tidalCancellations.ts": (
        "f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112"
    ),
    "server/lib/wsf/updateSchedules.ts": (
        "c25279bb19da24e5bceb540f963bd1b371aa6783b0aa64e7f84431ed535479e2"
    ),
    "server/migrations/20190627021500-create-crossing.js": (
        "f4d12451e6f75ff04e5548637ef947ef625a3eaeb3605caba47453ae8c7c1a57"
    ),
    "server/migrations/20260831000100-add-crossing-capacity-reporting-started-at.js": (
        "e4e93215ead0e1048eec1935556388b7acde291b6fe39ae7fe2f238d6fed0317"
    ),
    "rust/src/jobs/forecast_live_crossing.rs": (
        "bdd7fac3942e651d15742e57b73aae680b0eba20536aa8fbba1d1c0a559a69c4"
    ),
    "rust/src/jobs/wsf_capacity_projected_timing_oracle.cjs": (
        "a94e3e2b10e0ad660be8225574ff06aba89d49d8e8f9d5ff70d6554e16962ffd"
    ),
    "rust/src/jobs/wsf_capacity_projected_timing.rs": (
        "b87d4a6c00d4f76587f77c929ff494f967206c79625870d893b651793e6ccfe0"
    ),
    "rust/src/jobs/wsf_capacity_projected_timing_tests.rs": (
        "d166c9b5a0697b29eaf50fe2697a26734a8ae735885efad3a2a9c5adf10f5cc7"
    ),
    "rust/src/jobs/wsf_capacity_refresh.rs": (
        "ad48bfcbaf3039273d1ea31f3f015c4f373890a02cb50bd86c785776e8c62d2c"
    ),
    "rust/src/jobs/wsf_capacity_schedule_cache.rs": (
        "1b8132f51a8ab56f26300f4be83baf087c549f4b364f9ec73aca90fb86200dd2"
    ),
    "rust/src/jobs/wsf_capacity_schedule_cache_tests.rs": (
        "49c50da7eb037e7e53d69fb7afa1bbd74afd6a6d599f4968c218e4ebbec80053"
    ),
    "rust/src/jobs/wsf_capacity_transaction.rs": (
        "a69cb868e9564265081419ae78a322640d56a8d57dc1a61fe529901204ff6da1"
    ),
    "server/lib/wsf/date.ts": (
        "327a6dc5c1582a6d8b3bc730a79e6ac3ea95fd219c67643f641b9ad7b3bcdca1"
    ),
    "server/lib/wsf/updateCapacity.ts": (
        "6470594f93866f78a03bf81274bfb4e83a55348233b20ae69c02a5de330f5fe8"
    ),
    "shared/lib/identity.ts": (
        "f6d0feb4698695742310d790f125121884752946c37ba5a6bb7ff86c6029574b"
    ),
    "shared/lib/math.ts": (
        "1e08cd95628614ed2bd8734faf6acc1f60b459782d3dadc322f45b93c4413570"
    ),
    "shared/lib/projectedTiming.ts": (
        "8fe145fb643dbea2e3c5e53668949a56e0b87e0c8337077e212f5e4bd347ec2e"
    ),
    "tests/client/projected-timing.test.ts": (
        "90323cc44e7849b109aadfea5f074885201dbb06955277bfc362c6187fb1f3d4"
    ),
    "tests/server/wsf-capacity-reporting.test.ts": (
        "1f9da99f81298c3387ce5b2a5e141de67847694b5afb1e6c3505a8b3d717b2d8"
    ),
    "rust/src/jobs/ownership.rs": (
        "1a8c1e603ba5eb02749a4fae22d0c58f416305959a0e120fff6b229fa706f609"
    ),
    "rust/src/jobs/schedule.rs": (
        "6ee2f29d45eadc9ea3c0dadfecfb22301ae9ab1eb237d767f8ff58c886c9b63b"
    ),
    "rust/src/jobs/wsf_scheduled_forecast.rs": (
        "007ba058afa65f3716cc4c2dd22a43be4276efc186ed377f1c6df6299c82ad9f"
    ),
    "rust/src/jobs/wsf_scheduled_forecast_tests.rs": (
        "15ba68b8ec4da5eaff919643def2972ef72ff9fb1003683e4053ba0848b402ba"
    ),
    "rust/src/jobs/wsf_short_refresh.rs": (
        "91ae0c0977dd1d84d35e2a0d72705b8c4fc1eb2d2a74f3e1c7864346c4f9499d"
    ),
    "server/lib/admin/operations.ts": (
        "fd9386510dd2e20ed0d872d188fe2fc0ceb8808ea81bcdfb63164b15163e9590"
    ),
    "server/lib/wsf/index.ts": (
        "4e9399a4d93bdcd4f097aa29d6eadb35c9f776633dc3a76c92e19e6e8bea862f"
    ),
    "server/server.ts": (
        "2a800de0e1b1c078f731d9422f7a8d0a427a358ab0273b239350914ee5d26ff7"
    ),
    "tests/server/wsf-refresh.test.ts": (
        "237f3e5aa7d86601c8d66a5f646f0ef93053ce09b3f103ad1eabfd030bff814a"
    ),
    "rust/src/jobs/wsf_public_schedule_cache.rs": (
        "a68d42f9b2d80946a211b6e6f34a95f8704f0fa2b1ceb633c383bab131c76815"
    ),
    "rust/src/jobs/wsf_public_schedule_cache_order_tests.rs": (
        "9e89d9f7f132a076cf0c9b73f9faf10b306b8c3e117b296c248de8a607a141f4"
    ),
    "rust/src/jobs/wsf_public_schedule_record.rs": (
        "fb183c2ae0b088286319d86b15f107e4309a6dbd289ed591b8b32c8c014a4ceb"
    ),
    "rust/src/jobs/wsf_schedule_pair_refresh.rs": (
        "c2f7159e067525a555f1e82963cf5487a792b07b747009a0221027fa28b87963"
    ),
    "rust/src/api/public_schedule_service_tests.rs": (
        "c77918a9855c632afc0b50e2139614c563e7eb322569394bd6e98fe8ff6c5429"
    ),
    "server/models/Crossing.ts": (
        "990666b3cc643c3ab70c7831e68ccf75968b34b1313a97d20d3a556ae0a402d1"
    ),
    "server/models/Schedule.ts": (
        "614897613aeb9f9268ec47b862764f194b20fba763b34f145c19cdab5bfa45ac"
    ),
    "server/lib/publicScheduleProjection.ts": (
        "9a6e3700862de42312a2f52f45502c4b3a411bffe481545c351f0829b8079a38"
    ),
    "server/services/public/schedules.ts": (
        "28cec284a63cb2032d4c9685e794ee851744237ce50ea9b8f879183b1cefeeeb"
    ),
    "rust/src/api/public_schedule_service_node_fixture.cjs": (
        "1a75b2c991071ab710b6e9691e778d9a479bf125a78a70e71f3150d249dce27d"
    ),
    "rust/src/api/public_schedule_service.rs": (
        "b6218396fd03d9048c97178e47bc212b61ccae803b1ded20082cdbf464ab5ccd"
    ),
    "rust/src/jobs/public_schedule_live_refresh_tests.rs": (
        "e7138140ddf13fbae1690f9b94d6d8a16c3eb69519ce2c0ad508572359a98f03"
    ),
    "rust/src/jobs/public_schedule_live_refresh.rs": (
        "ee50d41051c8ddb5a26f6434c19434e1fa925f01aedb3f372981adcdda96f671"
    ),
    "rust/src/jobs/public_schedule_historical_read_tests.rs": (
        "3478d863aab119b141d6b31ff149367d382b0ad0cd5267cf6ae881717077c64c"
    ),
    "rust/src/jobs/public_schedule_historical_read.rs": (
        "ec1862cbcb646f18076446b98d6a91dcc08921a6c1ed74c06604ae6b5b62494d"
    ),
    "rust/src/jobs/public_schedule_historical_calendar_tests.rs": (
        "1a6cce7f4c9f581bb4beff517d2c51e1c5a1e41f83b028e66de7b547918acaed"
    ),
    "rust/src/jobs/public_schedule_historical_calendar.rs": (
        "6584ebe0697d1ab30bb1d2d5924908a97e2d53040dbf3614392c3097f9d8b5a0"
    ),
    "rust/src/jobs/forecast_public_named_zone_tests.rs": (
        "5a2897e7eb606d27e54306f8da94e82012358e6c77886f15421ad64270f5e141"
    ),
    "rust/src/jobs/forecast_public_named_zone.rs": (
        "3e49519b92fb34d100c270a3f7bee30f9612f71d29d34486491388ae2a0850d0"
    ),
    "rust/src/jobs/forecast_public_iso_syntax_tests.rs": (
        "5730fbdf07c61f8149637b7b8d9dc2164ad779f624dc8e7ad5076e9ca3c75d39"
    ),
    "rust/src/jobs/forecast_public_iso_syntax.rs": (
        "807268d52112c54db9e314b697eb3b3d7bf004e850af31fb9797d97eccff1fed"
    ),
    "rust/src/jobs/forecast_public_request_tests.rs": (
        "d1151c1e545cf6082add8364560b440a78ccca79cc4fbcbc3d0db9a225fd3fee"
    ),
    "rust/src/jobs/forecast_public_wait_tests.rs": (
        "90680e4204422d31e804478ce2554422a2b6b4bf96f56d59229f34bbd8ed693a"
    ),
    "rust/src/jobs/forecast_public_wait.rs": (
        "d32d9077a0156d83255e5102a0da8aa979574ec7a6b408fecbcd3c04c9a79841"
    ),
    "rust/src/jobs/forecast_public_readiness_tests.rs": (
        "26eeccc20050fc4f676a3f4aea0f120d479292c7c2500677cc900d15bee10567"
    ),
    "rust/src/jobs/forecast_public_readiness.rs": (
        "aa67ebd19770d3e4d83dcb8378b42e96fec6bdafab8be4db01eb4a2579b6e29d"
    ),
    "rust/src/jobs/forecast_public_request.rs": (
        "041d22e4913054e343b69cec789ab245d3728ecc1a0e424c6f9b6c6fdf706e7c"
    ),
    "rust/src/jobs/forecast_public_background_refresh.rs": (
        "7d146d8f7547a79a89f79b6e3eec432aeb41f7e7242a08313eeb0c2c27e88898"
    ),
    "rust/src/jobs/forecast_postgres_exact_admission_tests.rs": (
        "fd6def55e859e667be05a480be1f3558904e610a0469cd75a9f6bb200e140e77"
    ),
    "rust/src/jobs/forecast_postgres_exact_compute.rs": (
        "535f551c805e796afa0f9e245acf17321851e4534c08ff82a4fdc5128cf43c63"
    ),
    "rust/src/jobs/forecast_postgres_exact_admission.rs": (
        "6efed1c747ed546c37fc64512b349b6fae02f655dfd76d9e747b95ed1f05beb7"
    ),
    "rust/src/jobs/forecast_postgres_environment_query_tests.rs": (
        "5a73dcb989d222e37d8f12c1a025ecc1db2cca2e2af457dab8368117291b1a47"
    ),
    "rust/src/jobs/forecast_postgres_environment_adapter_tests.rs": (
        "01a6452eee129b8742440cd09017c04d0b818de1e94312661719e8a66187d60a"
    ),
    "rust/src/jobs/forecast_postgres_environment_adapter.rs": (
        "217d10e9f6393d66371e2e8972206c754ab9edea372ea2062419c507f432d65e"
    ),
    "rust/src/jobs/forecast_postgres_environment_rows_tests.rs": (
        "d00d473d31f1de6a35915ef7e118d0c8a4f6468c6942e58030b3623f4aaee1e7"
    ),
    "rust/src/jobs/forecast_postgres_environment_rows.rs": (
        "56300a5d1b7af7920510bcec1b6d38d1bbf140c4f05009ac44ecc66f7f516943"
    ),
    "rust/src/jobs/forecast_postgres_environment_query.rs": (
        "61091ef34fb2939b6b596c0852432b5673646a3ba55cacf6b4f9e1669bbde0eb"
    ),
    "rust/src/jobs/forecast_worker_postgres_reads.rs": (
        "536538427299f2cb38f8b79e27b7f7ad0db357905708941f9913f5ff4d624161"
    ),
    "rust/src/jobs/forecast_postgres_settlement_node_fixture.cjs": (
        "eb1ed0440ce2354c452ea1167fd4d8657ebbe673bf7ff50a03d335744fbb0f86"
    ),
    "rust/src/jobs/forecast_postgres_raw_custody.rs": (
        "22ad47624f65aeb827542c78d44d0d622a1c76c44654a29b456ab8d1491b5842"
    ),
    "rust/src/jobs/forecast_postgres_read_adapter_tests.rs": (
        "85bfe60793f10774fb586f68d5d90e88d4472001dc5b17f6d5bfaa15709b175b"
    ),
    "rust/src/jobs/forecast_postgres_read_adapter.rs": (
        "157426544126dd7fb6f02b6d757c1aeeecd587d30e674882e49877fd8415cdce"
    ),
    "rust/src/jobs/forecast_postgres_query_tests.rs": (
        "a2773a34bf8fa9d30bb2b7ce7af35adcc4ea6afca3027fadeb1023f5f39b0533"
    ),
    "rust/src/jobs/forecast_postgres_query.rs": (
        "6127f90d4962e87bd6d055c49a0e8c2d533380265a762e57011b82339034411c"
    ),
    "rust/src/jobs/forecast_postgres_optional_rows_tests.rs": (
        "8417d3f101a582e96422404038f48aebbc88ae0a31cb87dfe5b18cf1fd18f945"
    ),
    "rust/src/jobs/forecast_postgres_optional_rows.rs": (
        "b0266a8fd06230387cc155198613088be403f0e5460c0a1be0318d391e04bb62"
    ),
    "rust/src/jobs/forecast_postgres_crossing_tests.rs": (
        "06cb3ae2ffccf9cc8bbfb05b11ace215d055240608648458718843ab6d3a7539"
    ),
    "rust/src/jobs/forecast_postgres_crossing.rs": (
        "bf9d2b3589c8722621acf8b43dc81b0e9585c72689d53d60d1cfc1c44378e0b5"
    ),
    "rust/src/jobs/forecast_holiday_acquisition_tests.rs": (
        "91c85d95193aa1b05e967e2eeb467f23caedf213e7333de0ef1d8e2922ae089c"
    ),
    "rust/src/jobs/forecast_holiday_acquisition.rs": (
        "04714f5e61e05193f55f5dcdf606368f4b00bfa83ce1140881ff5150be169b1b"
    ),
    "rust/src/jobs/forecast_holiday_request_cache_tests.rs": (
        "4f01ddfc8439980cd5b73ed9e4c34cf4ce5423e2c8eac752cde5c2c3aa13057b"
    ),
    "rust/src/jobs/forecast_holiday_request_cache.rs": (
        "dc5c8fc7653beeffc043a8b96076b27af75e42b6a19b8621ef5c96e207983624"
    ),
    "rust/src/jobs/forecast_holiday_provider_response_tests.rs": (
        "1533aecd479ad2e037aa7e761f0b59f3d412802db5fe179959cc5c237caebd27"
    ),
    "rust/src/jobs/forecast_holiday_provider_response.rs": (
        "f1b4421acb6f580e7c4d5dcb28b321642012cae72f63df57c15f5b8c5c8c389e"
    ),
    "rust/src/jobs/forecast_holiday_years_tests.rs": (
        "aa11295f8e39c76139cc993171a36c221ff4414ee5cee94d24e4fe43df4366db"
    ),
    "rust/src/jobs/forecast_holiday_years.rs": (
        "e3e8379f767a26d84024c73c819bf6bc49547e1797c4e8fee5b03d1c0d18e06b"
    ),
    "rust/src/jobs/forecast_worker_holiday_reads.rs": (
        "002585d775aeba42ea2291b0311756e3230ca1bfb52bf174e92d247ed8016370"
    ),
    "rust/src/jobs/forecast_source_weight_tests.rs": (
        "709fcb6b46819fd8753f2ca03e88c8e30685c4f8fcca7983f81862869a19c8b5"
    ),
    "rust/src/jobs/forecast_source_weight.rs": (
        "9632b94846a731c36cab8ed104e4bd481f5a08e5237449415c29df18c063c320"
    ),
    "rust/src/jobs/forecast_source_profile_tests.rs": (
        "d5f53fd7a03bd054f416a8c33010646c537c62e3d30914dad0e5292f707221ed"
    ),
    "rust/src/jobs/forecast_source_profile.rs": (
        "d643f7a2620c61e7efe8d2fa6ce0c7c397c8258d19e754179a71e93ce3c1e32c"
    ),
    "rust/src/jobs/forecast_source_holiday_profile_tests.rs": (
        "9988259c773820206550dff7867913a31a3914f7eb8059fdcd9d49d4511f6f54"
    ),
    "rust/src/jobs/forecast_source_holiday_profile.rs": (
        "a7268e5aecfc391dfeee1858fdb03888e731bef97bd81080269c51cbc79d00c0"
    ),
    "rust/src/jobs/forecast_source_demand_calendar_tests.rs": (
        "806fdedb6963abf9a770823dbc383fbf1a56c5bd382432b2ad3d51a382135158"
    ),
    "rust/src/jobs/forecast_source_demand_calendar.rs": (
        "de3b855a13204d865e86c39d80e7cb67dbbfefab8a2d36a9e51277526b385f43"
    ),
    "rust/src/jobs/forecast_estimate_refresh.rs": (
        "d2dcb3c8258466885f34b27e359a76762bb86abcb890fa92dbce506204306c68"
    ),
    "rust/src/jobs/forecast_snapshot_merge.rs": (
        "055d55488c099961003e002ee6408f80fe0fc38e8b1ebf611b784043be1917ae"
    ),
    "rust/src/jobs/forecast_estimate_async_custody.rs": (
        "d0938c4191dc2a0ba936e0a99cd129afe064a5d47429f66bc1c5b4ea9837ca82"
    ),
    "rust/src/jobs/forecast_estimate_async_custody_tests.rs": (
        "13c1cf7de144beef1738e2c5e5cf17d2ce0ebab1308fdbebe1daffd410a6325a"
    ),
    "rust/src/jobs/forecast_exact_async_custody.rs": (
        "0b37a0c565b4756ad8cc5074c3e7444193cbbcb6157842bf614bfc99df0f2914"
    ),
    "rust/src/jobs/forecast_exact_async_custody_tests.rs": (
        "cbe0e7ce4dbbd2d1a7c214c5786a42cdc1fa471c8010818ed74295bf58b0f873"
    ),
    "rust/src/jobs/forecast_pacific_calendar.rs": (
        "e082d36b2dd236d4f6d85a925233b141e0dfd5a64cfe6d33917f33c19b5995a5"
    ),
    "rust/src/jobs/forecast_pacific_calendar_tests.rs": (
        "ed16ec84611049e9bf5e9a2d18c0fad6282188d4588e239f575a5bae598037b0"
    ),
    "rust/src/jobs/forecast_local_calendar.rs": (
        "bcee748606af0d5056113d7133b8bebd06d09f431995d46195e67b1bb0afd026"
    ),
    "rust/src/jobs/forecast_local_calendar_tests.rs": (
        "cd0e136c6eb225197678758d736e327fe22717740ac90203004fc415f7dec57b"
    ),
    "rust/src/jobs/forecast_schedule_environment_reads.rs": (
        "3fdaa2cd91dabebb4163fb85196e3c11136f8c02fce4b515b1d919aa2f5d0cbc"
    ),
    "rust/src/jobs/forecast_schedule_environment_reads_tests.rs": (
        "004e9b1dc6ec9e392a4ec7e40d96c914f4f6607684600b89b2a6b232f0cde87a"
    ),
    "rust/src/jobs/forecast_worker_route_reads.rs": (
        "93fe83eaa44e5bd6371c895bbcb84aa61527e63565cea07662790caf8128c0a6"
    ),
    "rust/src/jobs/forecast_worker_route_reads_tests.rs": (
        "370ab89d23cab0d0096bd879ac2bfcac923fbbe8b316c577fbb5b4ca7a645dd9"
    ),
    "rust/src/jobs/forecast_worker_reading_batch.rs": (
        "56b02303480340c85ae63bc5e61fd38f5a9d1aa420ebeee7ba0a45507b4abac8"
    ),
    "rust/src/jobs/forecast_worker_reading_batch_tests.rs": (
        "0fea1239d6f59ddc24a61d9345c5517e86846b1a593450b7d475374098628685"
    ),
    "rust/src/jobs/forecast_worker_held_batch.rs": (
        "bc1a1453c6afca2f521e05f494b7c01dc44351d63f8bf5c92556f3b10d348d9e"
    ),
    "rust/src/jobs/forecast_worker_held_batch_tests.rs": (
        "adf8b5dd5837253ec6cd239fd768e5128bc279ec3ae0203d81827cbffd1d529b"
    ),
    "rust/src/jobs/forecast_worker_held_batch_authorities_tests.rs": (
        "91b037fd758d2210ae2b6f5352e56670457ad65ffec374ac431fc0c813ec6a88"
    ),
    "rust/src/jobs/forecast_v8_pow2.rs": (
        "0493a18b361c95e8aba4a41093499f1abd3e2ab4a213bd979b697f6d8310c674"
    ),
    "rust/src/jobs/forecast_v8_pow2_tests.rs": (
        "cf4d1d5484464befa126a06c1ce44e01308a1323533ae3676819f4fc489c2c79"
    ),
    "rust/src/ssr/pacific_projection.rs": (
        "d8597658f0b367549f8f3d536cd003d8ff65c443b7e889dc407b00faa0712e09"
    ),
    "rust/src/ssr/refresh_window_transitions.rs": (
        "7958a9024503d6526abcfca4086139405da467f1b20bbc840c213fc82bd8a3bc"
    ),
}
EXTRA_MODULES = (
    "forecast_estimate_refresh",
    "forecast_snapshot_merge",
    "forecast_estimate_async_custody",
    "forecast_exact_async_custody",
    "forecast_pacific_calendar",
    "forecast_local_calendar",
    "forecast_v8_pow2",
    "forecast_worker_held_batch",
    "forecast_schedule_environment_reads",
    "forecast_worker_reading_batch",
    "forecast_worker_route_reads",
    "forecast_source_demand_calendar",
    "forecast_source_holiday_profile",
    "forecast_source_profile",
    "forecast_source_weight",
    "forecast_holiday_years",
    "forecast_holiday_provider_response",
    "forecast_holiday_request_cache",
    "forecast_holiday_acquisition",
    "forecast_worker_holiday_reads",
    "forecast_postgres_crossing",
    "forecast_postgres_optional_rows",
    "forecast_postgres_query",
    "forecast_postgres_read_adapter",
    "forecast_postgres_raw_custody",
    "forecast_worker_postgres_reads",
    "forecast_postgres_environment_adapter",
    "forecast_postgres_environment_query",
    "forecast_postgres_environment_rows",
    "forecast_postgres_exact_admission",
    "forecast_public_wait",
    "forecast_public_iso_syntax",
    "forecast_public_named_zone",
    "forecast_public_readiness",
    "forecast_public_background_refresh",
    "forecast_public_request",
    "public_schedule_historical_calendar",
    "public_schedule_historical_read",
    "public_schedule_live_refresh",
    "wsf_schedule_pair_refresh",
    "wsf_schedule_provider_postgres",
    "wsf_schedule_tidal_merge",
    "wsf_public_schedule_record",
    "wsf_owned_schedule_crossing",
    "wsf_public_schedule_cache",
    "ownership",
    "schedule",
    "wsf_short_refresh",
    "wsf_scheduled_forecast",
    "wsf_capacity_refresh",
    "wsf_capacity_transaction",
    "wsf_capacity_projected_timing",
    "wsf_capacity_schedule_cache",
)


def digest(path: Path) -> str:
    """Hash one exact local input without loading or executing it."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_ancestry() -> None:
    """Freeze the real coordinator graph, exact custody bridge, and compiler tools."""
    assert digest(COORDINATOR_PINS) == COORDINATOR_PINS_SHA256
    expected = json.loads(COORDINATOR_PINS.read_text(encoding="utf-8"))
    # reject drift anywhere in the real held schedule ancestry
    for name, expected_digest in (*expected.items(), *EXTRA_PINS.items()):
        path = ROOT / name
        assert digest(path) == expected_digest, f"held batch ancestry changed: {name}"


def marked_lines(output: str, label: str) -> list[str]:
    """Extract one exact oracle group without accepting duplicate executions."""
    begin = f"{label} begin\n"
    end = f"\n{label} end"
    assert output.count(begin) == output.count(end) == 1, output
    return output.split(begin, 1)[1].split(end, 1)[0].splitlines()


def normalize_wsf_provider_oracle_row(row: dict[str, object]) -> tuple[str, int]:
    """Replace actual escaped literals with their corresponding prepared parameters."""
    expected = {
        "ordinary-int4": ("'17'", "'11'", "100", 0),
        "fractional-numeric": ("'17'", "'11'", "100.5", 1),
        "above-int4": ("'17'", "'11'", "2147483648", 1),
        "below-int4": ("'17'", "'11'", "-2147483649", 1),
        "quoted-route-text": ("'17'' OR TRUE --'", "'11'", "100", 0),
    }
    name = row["name"]
    assert isinstance(name, str) and name in expected, row
    departure, arrival, departure_time, template_index = expected[name]
    assert row == {
        "name": name,
        "bind": None,
        "plain": True,
        "replacements": None,
        "sql": row["sql"],
        "type": "SELECT",
    }, row
    sql = row["sql"]
    assert isinstance(sql, str) and sql.endswith(";") and "ORDER BY" not in sql, row
    expected_predicate = (
        f' WHERE "Crossing"."departureId" = {departure}'
        f' AND "Crossing"."arrivalId" = {arrival}'
        f' AND "Crossing"."departureTime" = {departure_time} LIMIT 1;'
    )
    assert sql.endswith(expected_predicate), row
    prepared_time = "$3::int4" if template_index == 0 else "$3::text::numeric"
    prepared_predicate = (
        ' WHERE "Crossing"."departureId" = $1::text::int4'
        ' AND "Crossing"."arrivalId" = $2::text::int4'
        f' AND "Crossing"."departureTime" = {prepared_time} LIMIT 1'
    )
    return sql[: -len(expected_predicate)] + prepared_predicate, template_index


def check_wsf_schedule_provider_query(node: Path, run, binary: Path) -> None:
    """Compare prepared templates with the installed model's exact escaped SELECT shape."""
    oracle_rows = [
        json.loads(line)
        for line in marked_lines(run(node, PROVIDER_ORACLE), PROVIDER_ORACLE_LABEL)
    ]
    assert len(oracle_rows) == 5, oracle_rows
    assert [row["name"] for row in oracle_rows] == [
        "ordinary-int4",
        "fractional-numeric",
        "above-int4",
        "below-int4",
        "quoted-route-text",
    ], oracle_rows
    prepared_output = run(
        binary,
        "jobs::wsf_schedule_provider_postgres::tests::prepared_query_templates_for_oracle",
        "--test-threads=1",
        "--nocapture",
    )
    assert "test result: ok. 1 passed; 0 failed" in prepared_output, prepared_output
    prepared = marked_lines(prepared_output, PROVIDER_PREPARED_LABEL)
    assert len(prepared) == 2, prepared
    # every escaped source case must reduce to its one static prepared template
    for row in oracle_rows:
        normalized, template_index = normalize_wsf_provider_oracle_row(row)
        assert normalized == prepared[template_index], (
            normalized,
            prepared[template_index],
        )


def check_source_capacity_timing(node: Path) -> None:
    """Match the held Rust timing cases to actual TypeScript and Luxon observations."""
    current = {
        "time": 10000,
        "hasPassed": False,
        "vessel": {
            "id": "18",
            "isAtDock": True,
            "gpsDelay": {
                "delaySeconds": 600,
                "signals": {"scheduledDepartureTime": 10000},
            },
        },
    }
    passed = {
        "time": 10000,
        "hasPassed": True,
        "crossing": {"departureDelta": 120},
        "vessel": {
            "id": "18",
            "departedTime": 10240,
            "scheduledDepartureTime": 10000,
            "gpsDelay": {
                "delaySeconds": 180,
                "signals": {"scheduledDepartureTime": 10000},
            },
        },
    }
    cases = [
        ([passed], 0, [10300], 10240, 1),
        ([current, current], 1, [], 10360, 0),
    ]
    # compare the sub-millisecond TimeClip inputs from the held numeric regression
    for time, expected in (
        (1782072000.0009, 1782072060),
        (1782072000.0019, 1782072060.001),
    ):
        slot = {
            "time": time,
            "hasPassed": True,
            "vessel": {},
            "crossing": {"departureDelta": 60},
        }
        cases.append(([slot], 0, [], expected, 0))
    result = subprocess.run(
        [str(node), str(TIMING_ORACLE)],
        cwd=ROOT,
        input="".join(
            json.dumps({"schedule": slots, "slotIndex": index, "nowSeconds": clocks})
            + "\n"
            for slots, index, clocks, _, _ in cases
        ),
        check=True,
        text=True,
        capture_output=True,
    )
    rows = [json.loads(line) for line in result.stdout.splitlines()]
    assert len(rows) == len(cases), rows
    # compare both the original source's exact result and its explicit clock consumption
    for row, (_, _, _, seconds, observations) in zip(rows, cases, strict=True):
        assert row["departureSeconds"] == {
            "kind": "finite",
            "negativeZero": False,
            "value": seconds,
        }, row
        assert row["clockObservations"] == observations, row


def check() -> None:
    """Lint and run ordered all-or-nothing batch compute in both build profiles."""
    verify_ancestry()
    pipeline = runpy.run_path(str(PIPELINE_CHECK))
    bridge = runpy.run_path(str(BRIDGE_CHECK))
    coordinator = runpy.run_path(str(COORDINATOR_CHECK))
    run = pipeline["run"]
    rust = pipeline["RUST"]
    node = pipeline["NODE"]
    run("/home/linuxbrew/.linuxbrew/bin/ruff", "check", "--no-cache", __file__)
    run(
        "/home/linuxbrew/.linuxbrew/bin/ruff",
        "format",
        "--no-cache",
        "--check",
        __file__,
    )
    run(
        rust / "rustfmt",
        "--check",
        "--edition=2024",
        JOBS / "forecast_worker_held_batch.rs",
        JOBS / "forecast_worker_held_batch_tests.rs",
        JOBS / "forecast_worker_held_batch_authorities_tests.rs",
        JOBS / "forecast_worker_reading_batch.rs",
        JOBS / "forecast_worker_reading_batch_tests.rs",
        JOBS / "forecast_holiday_acquisition.rs",
        JOBS / "forecast_worker_holiday_reads.rs",
        JOBS / "forecast_postgres_read_adapter.rs",
        JOBS / "forecast_postgres_raw_custody.rs",
        JOBS / "forecast_worker_postgres_reads.rs",
        JOBS / "forecast_postgres_environment_adapter.rs",
        JOBS / "forecast_postgres_exact_admission.rs",
        JOBS / "forecast_public_background_refresh.rs",
        JOBS / "forecast_public_request.rs",
        JOBS / "public_schedule_historical_calendar.rs",
        JOBS / "public_schedule_historical_read.rs",
        JOBS / "public_schedule_live_refresh.rs",
        JOBS / "wsf_short_refresh.rs",
        JOBS / "wsf_scheduled_forecast.rs",
        JOBS / "wsf_scheduled_forecast_tests.rs",
        JOBS / "wsf_capacity_refresh.rs",
        JOBS / "wsf_capacity_transaction.rs",
        JOBS / "wsf_capacity_projected_timing.rs",
        JOBS / "wsf_capacity_schedule_cache.rs",
        JOBS / "wsf_owned_schedule_crossing.rs",
        JOBS / "wsf_public_schedule_record.rs",
        JOBS / "wsf_public_schedule_cache.rs",
        JOBS / "wsf_public_schedule_cache_order_tests.rs",
        JOBS / "wsf_schedule_tidal_merge.rs",
        JOBS / "wsf_schedule_provider_postgres.rs",
        JOBS / "wsf_schedule_provider_postgres_tests.rs",
        SERVICE,
    )
    # both service and SQL evidence use the installed original TypeScript source
    for fixture in (POSTGRES_FIXTURE, SERVICE_FIXTURE, TIMING_ORACLE, PROVIDER_ORACLE):
        run(node, "--check", fixture)
        run(
            node,
            ROOT / "node_modules/prettier/bin/prettier.cjs",
            "--check",
            fixture,
        )
    check_source_capacity_timing(node)
    expected = run(node, POSTGRES_FIXTURE).strip().splitlines()
    assert len(expected) == 6
    expected_service = marked_lines(run(node, SERVICE_FIXTURE), SERVICE_LABEL)
    assert len(expected_service) == 7
    expected_groups = (
        ("forecast postgres turn oracle", expected[:3]),
        ("forecast postgres weather oracle", expected[3:]),
    )
    modules = (
        *pipeline["MODULES"],
        *bridge["ADDED_MODULES"],
        *coordinator["MODULES"],
        *EXTRA_MODULES,
    )
    assert len(modules) == len(set(modules))
    # all compiler artifacts remain in bounded volatile memory
    with tempfile.TemporaryDirectory(
        prefix="forecast-worker-held-batch-", dir="/dev/shm"
    ) as scratch:
        crate = Path(scratch) / "batch.rs"
        binary = crate.with_suffix("")
        bridge["write_crate"](crate, pipeline["GENERATED"], modules)
        # include the real shared transition authority without changing the crate root
        with crate.open("a", encoding="utf-8") as harness:
            projection = ROOT / "rust/src/ssr/pacific_projection.rs"
            harness.write(f'\n#[path = "{projection}"] pub mod pacific_projection;\n')
            harness.write(f'#[path = "{SERVICE}"] pub mod public_schedule_service;\n')
            harness.write("pub use jobs::ownership;\n")
        # lint both production and test ancestry before executing fixtures
        for flags in ((), ("--test",)):
            run(
                rust / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                crate,
                "-o",
                binary,
            )
        # prove identical multi-schedule behavior without debug-only arithmetic
        for level in ("0", "3"):
            run(
                rust / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                crate,
                "-o",
                binary,
            )
            output = run(
                binary,
                "jobs::forecast_worker_held_batch::tests::",
                "--test-threads=1",
                "--nocapture",
            )
            assert "40 passed; 0 failed" in output, output
            # compare the original direct and nested groups independently
            for label, expected_rows in expected_groups:
                actual = marked_lines(output, label)
                assert actual == expected_rows, (actual, expected_rows)
            schedule_suite = run(
                binary,
                "public_schedule",
                "--test-threads=1",
                "--nocapture",
            )
            assert "25 passed; 0 failed" in schedule_suite, schedule_suite
            assert marked_lines(schedule_suite, SERVICE_LABEL) == expected_service, (
                schedule_suite
            )
            check_wsf_schedule_provider_query(node, run, binary)
            provider = run(
                binary,
                "jobs::wsf_schedule_provider_postgres::tests::",
                "--test-threads=1",
            )
            assert "test result: ok. 4 passed; 0 failed" in provider, provider
            # execute the scheduled path with the actual short helper and exact worker ancestry
            scheduled = run(
                binary, "jobs::wsf_scheduled_forecast::tests::", "--test-threads=1"
            )
            assert "test result: ok. 9 passed; 0 failed" in scheduled, scheduled
            short = run(binary, "jobs::wsf_short_refresh::tests::", "--test-threads=1")
            assert "test result: ok. 16 passed; 0 failed" in short, short
            report_guards = run(
                binary,
                "jobs::forecast_schedule_report_selection::tests::",
                "--test-threads=1",
            )
            assert "test result: ok. 3 passed; 0 failed" in report_guards, report_guards
            # verify the composed receipt, its transaction rules and the actual timing math
            for module, count in (
                ("wsf_capacity_refresh", 5),
                ("wsf_capacity_transaction", 4),
                ("wsf_capacity_projected_timing", 12),
                ("wsf_capacity_schedule_cache::tests", 6),
                ("wsf_capacity_schedule_cache::date_tests", 1),
            ):
                capacity = run(binary, f"jobs::{module}::", "--test-threads=1")
                assert f"test result: ok. {count} passed; 0 failed" in capacity, (
                    capacity
                )
    verify_ancestry()
    print(
        "forecast worker held batch: 40 debug and 40 optimized tests, including exact WSF public and nullable scheduled ownership; "
        "25 debug and 25 optimized detached public schedule tests, 7 actual TypeScript API/passive SSR cases; "
        "9+9 scheduled forecast and 16+16 short refresh tests; "
        "capacity cache, transaction, projected timing and refresh tests in both profiles (4 actual TS timing cases); "
        "6 actual TypeScript flat/nested PostgreSQL delivery cases and 5 actual Sequelize WSF lookup cases; "
        "actual coordinator, local/Pacific calendars, held-host V8 decay and custody, Clippy/rustfmt/Ruff passed "
        "(no live cache access during compute, worker process, provider, database, timer, credential or network)"
    )


if __name__ == "__main__":
    # enter the explicit read-only networkless runtime before loading any helper
    verify_ancestry()
    config = runpy.run_path(str(PIPELINE_CHECK))
    subprocess.run(
        [
            *config["ISOLATION"],
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy, sys; runpy.run_path(sys.argv[1])['check']()",
            __file__,
        ],
        check=True,
    )
