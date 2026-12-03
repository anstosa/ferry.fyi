"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const ROOT = path.resolve(__dirname, "../../..");

// Select exact top-level declarations from the current TypeScript owner.
function select(relative, names) {
  const filename = path.join(ROOT, relative);
  const parsed = ts.createSourceFile(
    filename,
    readFileSync(filename, "utf8"),
    ts.ScriptTarget.Latest,
    true
  );
  const selected = parsed.statements.filter((statement) => {
    if (
      ts.isFunctionDeclaration(statement) ||
      ts.isClassDeclaration(statement)
    ) {
      return names.has(statement.name?.text);
    }
    if (!ts.isVariableStatement(statement)) return false;
    return statement.declarationList.declarations.some((declaration) =>
      names.has(declaration.name.getText(parsed))
    );
  });
  const found = new Set();
  for (const statement of selected) {
    if (statement.name?.text) found.add(statement.name.text);
    if (ts.isVariableStatement(statement)) {
      for (const declaration of statement.declarationList.declarations) {
        const name = declaration.name.getText(parsed);
        if (names.has(name)) found.add(name);
      }
    }
  }
  assert.deepEqual([...found].sort(), [...names].sort(), relative);
  return selected.map((statement) => statement.getText(parsed)).join("\n");
}

// Transpile only selected production declarations with inert dependencies.
function execute(source, dependencies, names, filename) {
  const output = ts.transpileModule(
    `${source}\nreturn { ${names.join(", ")} };`,
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      fileName: filename,
      reportDiagnostics: true,
    }
  );
  assert.equal(output.diagnostics?.length ?? 0, 0, filename);
  const runtime = { exports: {}, module: { exports: {} }, ...dependencies };
  const keys = Object.keys(runtime);
  return compileFunction(output.outputText, keys, { filename })(
    ...keys.map((key) => runtime[key])
  );
}

const identityApi = execute(
  select("shared/lib/identity.ts", new Set(["isNull"])),
  {},
  ["isNull"],
  "identity-selected.ts"
);
const mathApi = execute(
  select("shared/lib/math.ts", new Set(["round"])),
  {},
  ["round"],
  "math-selected.ts"
);

const dateSource = select(
  "server/lib/wsf/date.ts",
  new Set(["wsfDateToTimestamp"])
);
const dateApi = execute(
  dateSource,
  {
    isNull: identityApi.isNull,
    round: mathApi.round,
  },
  ["wsfDateToTimestamp"],
  "wsf-date-selected.ts"
);

// Exercise the actual date and canonical URL helpers.
function helperRows() {
  const scheduleNames = [
    "API_CACHE",
    "API_RANGE",
    "API_SCHEDULE",
    "getScheduleApi",
  ];
  const schedule = execute(
    select("server/lib/wsf/updateSchedules.ts", new Set(scheduleNames)),
    {},
    scheduleNames,
    "wsf-schedule-urls-selected.ts"
  );
  const routeNames = ["API_SCHEDULE", "getMatesApi", "getRouteApi"];
  const route = execute(
    select("server/lib/wsf/updateRoutes.ts", new Set(routeNames)),
    {},
    routeNames,
    "wsf-route-urls-selected.ts"
  );
  assert.equal(dateApi.wsfDateToTimestamp(), 0);
  assert.equal(dateApi.wsfDateToTimestamp("malformed"), 0);
  assert.equal(dateApi.wsfDateToTimestamp("/Date(1000500-0700)/"), 1001);
  return [
    ["date", 0, 0, 1001].join("\t"),
    [
      "urls",
      schedule.API_CACHE,
      schedule.API_RANGE,
      schedule.getScheduleApi("1", "2", "2026-11-24"),
      route.getMatesApi("2026-11-24"),
      route.getRouteApi("1", "2", "2026-11-24"),
    ].join("\t"),
  ];
}

// Exercise the actual first-combo schedule mapper and existing-record stage.
async function scheduleRows() {
  const source = select(
    "server/lib/wsf/updateSchedules.ts",
    new Set(["updateSchedulePair"])
  );
  const fixture = {
    TerminalCombos: [
      {
        Times: [
          {
            ArrivingTime: "/Date(1001499-0700)/",
            DepartingTime: "/Date(1000500-0700)/",
            LoadingRule: 1,
            VesselID: 11,
            VesselName: null,
            VesselPositionNum: null,
          },
          {
            ArrivingTime: null,
            DepartingTime: "/Date(2000000-0700)/",
            LoadingRule: 3,
            VesselID: 12,
            VesselName: "Second",
          },
        ],
      },
      { Times: [{ DepartingTime: "ignored" }] },
    ],
  };
  const trace = [];
  let stored;
  const DateTime = {
    fromSeconds(value) {
      return { valueOf: () => value };
    },
    local() {
      return { toSeconds: () => 1_500, valueOf: () => 1_500 };
    },
  };
  const api = execute(
    source,
    {
      Crossing: { findOne: async () => null },
      DateTime,
      Schedule: {
        generateKey: (...parts) => parts.join(":"),
        getOrCreate(key, data) {
          trace.push(`get:${key}`);
          return [
            {
              save() {
                trace.push("save");
              },
              update(value) {
                trace.push("update");
                stored = value;
              },
            },
            false,
          ];
        },
      },
      WSF: { LoadingRules: { BOTH: 3, PASSENGER: 1, VEHICLE: 2 } },
      getBestEffortTidalCancellations: async () => [],
      getCrossingVessel: assert.fail,
      getEstimatedScheduledArrivalTime: () => 9_999,
      getKnownVesselNames: () => new Map(),
      getScheduleApi: () => "schedule-fixture",
      getScheduleVessel: (id, name) => ({ id: String(id), name }),
      getWuid: (time) => `wuid-${time}`,
      isNull: identityApi.isNull,
      mergeTidalCancellations: (slots) => slots,
      wsfDateToTimestamp: dateApi.wsfDateToTimestamp,
      wsfRequest: async () => fixture,
    },
    ["updateSchedulePair"],
    "wsf-schedule-pair-selected.ts"
  );
  assert.equal(await api.updateSchedulePair("1", "2", "2026-11-24", null), 2);
  assert.deepEqual(trace, ["get:1:2:2026-11-24", "update", "save"]);
  assert.equal(stored.slots.length, 2);
  assert.equal(stored.slots[0].time, 1001);
  assert.equal(stored.slots[0].arrivalTime, 1001);
  assert.equal(stored.slots[0].allowsPassengers, true);
  assert.equal(stored.slots[0].allowsVehicles, false);
  assert.equal(stored.slots[0].vessel.name, null);
  assert.equal(stored.slots[0].vesselPosition, null);
  assert.equal(stored.slots[1].arrivalTime, 9_999);
  assert.equal(stored.slots[1].allowsPassengers, true);
  assert.equal(stored.slots[1].allowsVehicles, true);

  let empty = "none";
  const emptyApi = execute(
    source,
    {
      ...{
        Crossing: { findOne: assert.fail },
        DateTime,
        Schedule: {},
        WSF: { LoadingRules: { BOTH: 3, PASSENGER: 1, VEHICLE: 2 } },
        getBestEffortTidalCancellations: assert.fail,
        getCrossingVessel: assert.fail,
        getEstimatedScheduledArrivalTime: assert.fail,
        getKnownVesselNames: assert.fail,
        getScheduleApi: () => "schedule-fixture",
        getScheduleVessel: assert.fail,
        getWuid: assert.fail,
        isNull: identityApi.isNull,
        mergeTidalCancellations: assert.fail,
        wsfDateToTimestamp: dateApi.wsfDateToTimestamp,
        wsfRequest: async () => ({ TerminalCombos: [] }),
      },
    },
    ["updateSchedulePair"],
    "wsf-schedule-empty-selected.ts"
  );
  try {
    await emptyApi.updateSchedulePair("1", "2", "2026-11-24", null);
  } catch (error) {
    empty = error.constructor.name;
  }
  assert.equal(empty, "TypeError");
  return [
    [
      "schedule",
      stored.slots.length,
      stored.slots[0].time,
      stored.slots[0].arrivalTime,
      stored.slots[0].allowsPassengers,
      stored.slots[0].allowsVehicles,
      String(stored.slots[0].vessel.name),
      String(stored.slots[0].vesselPosition),
      stored.slots[1].arrivalTime,
      trace.join(","),
    ].join("\t"),
    `schedule-empty\t${empty}`,
  ];
}

// Exercise the actual first-route mapper, Number coercion, and mate merge.
async function routeRows() {
  const source = select(
    "server/lib/wsf/updateRoutes.ts",
    new Set(["updateRoutePair"])
  );
  let updated;
  const trace = [];
  const api = execute(
    source,
    {
      Route: {
        getOrCreate() {
          return [
            {
              terminalIds: ["1", "3"],
              save() {
                trace.push("save");
              },
              update(value) {
                trace.push("update");
                updated = value;
              },
            },
            false,
          ];
        },
      },
      formatRouteLegName: assert.fail,
      getRouteApi: (from, to) => `route:${from}:${to}`,
      getStaticRouteData: () => ({ staticValue: "kept" }),
      logger: { info: assert.fail },
      wsfRequest: async () => [
        {
          CrossingTime: "",
          Description: "First",
          RouteAbbrev: "FST",
          RouteID: 7,
        },
        {
          CrossingTime: "99",
          Description: "Ignored",
          RouteAbbrev: "IGN",
          RouteID: 8,
        },
      ],
    },
    ["updateRoutePair"],
    "wsf-route-pair-selected.ts"
  );
  await api.updateRoutePair({
    ArrivingTerminalID: 2,
    DepartingTerminalID: 1,
  });
  assert.deepEqual(updated.terminalIds, ["1", "3", "2"]);
  assert.equal(updated.id, "7");
  assert.equal(updated.crossingTime, 0);
  assert.deepEqual(trace, ["update", "save"]);
  return [
    [
      "route",
      updated.id,
      updated.abbreviation,
      updated.description,
      updated.crossingTime,
      updated.terminalIds.join(","),
      trace.join(","),
    ].join("\t"),
  ];
}

// Exercise the actual full camera feed mapper including falsey owners.
async function cameraRows() {
  const source = select(
    "server/lib/wsf/updateCameras.ts",
    new Set(["API_CAMERAS", "UNCONFIGURED_CAMERA_ORDER", "updateCameras"])
  );
  const records = [];
  const api = execute(
    source,
    {
      Camera: {
        getAll: () => ({}),
        getOrCreate(id, data) {
          records.push(data);
          return [{ save() {}, update() {} }, false];
        },
      },
      cameras: {},
      formatLogBlock: () => "done",
      formatTerminalList: () => [],
      logger: { info() {} },
      values: () => [],
      wsfRequest: async () => ({
        FeedContentList: [
          {
            FerryCamera: {
              CamID: 10,
              CamOwner: "",
              ImgHeight: 480,
              ImgURL: "https://camera.invalid/10.jpg",
              ImgWidth: 640,
              IsActive: true,
              Lat: 47.1,
              Lon: -122.2,
              OwnerURL: "https://owner.invalid",
              Title: "Queue",
            },
            TerminalID: 1,
          },
          {
            FerryCamera: {
              CamID: 11,
              CamOwner: "WSDOT",
              ImgHeight: 720,
              ImgURL: "https://camera.invalid/11.jpg",
              ImgWidth: 1280,
              IsActive: false,
              Lat: 48.1,
              Lon: -123.2,
              OwnerURL: null,
              Title: "Dock",
            },
            TerminalID: 2,
          },
        ],
      }),
    },
    ["updateCameras"],
    "wsf-camera-selected.ts"
  );
  await api.updateCameras();
  assert.equal(records.length, 2);
  assert.equal(records[0].owner, null);
  assert.deepEqual(records[1].owner, { name: "WSDOT", url: null });
  return [
    [
      "camera",
      records[0].id,
      records[0].terminalId,
      records[0].location.latitude,
      records[0].image.width,
      String(records[0].owner),
      records[1].owner.name,
      String(records[1].owner.url),
    ].join("\t"),
  ];
}

// Exercise terminal nested mapping, serial bulletin order, and date conversion.
async function terminalRows() {
  const names = [
    "API_CACHE",
    "API_TERMINALS",
    "API_VERBOSE",
    "VESSELWATCH_BASE",
    "lastBulletinSourceUpdatedAt",
    "lastFlushDate",
    "updateTerminals",
  ];
  const source = select("server/lib/wsf/updateTerminals.ts", new Set(names));
  const bulletinRecords = [];
  const terminalRecords = [];
  const trace = [];
  class FixtureDate {
    static now() {
      return 2_500_000;
    }
  }
  const fixture = [
    {
      AdaInfo: null,
      AddressLineOne: undefined,
      AirportInfo: null,
      AirportShuttleInfo: "shuttle",
      BikeInfo: null,
      Bulletins: [
        {
          BulletinLastUpdated: "/Date(1000500-0700)/",
          BulletinText: "one",
          BulletinTitle: "First",
        },
        {
          BulletinLastUpdated: null,
          BulletinText: "two",
          BulletinTitle: "Second",
        },
      ],
      Elevator: true,
      FoodService: false,
      OverheadPassengerLoading: true,
      ParkingInfo: null,
      ParkingShuttleInfo: "park-shuttle",
      Restroom: true,
      TerminalAbbrev: "TST",
      TerminalID: 7,
      TerminalName: "Test Terminal",
      WaitTimes: [
        {
          RouteName: "Route A",
          WaitTimeLastUpdated: "/Date(2000499-0700)/",
          WaitTimeNotes: "Wait here",
        },
      ],
      WaitingRoom: false,
    },
  ];
  const api = execute(
    source,
    {
      Bulletin: {
        generateIndex: (data) => data.title,
        getOrUpdate(index, data) {
          bulletinRecords.push(data);
          return [
            {
              id: index,
              async persistActive() {
                trace.push(`persist:${index}`);
              },
            },
          ];
        },
        async markInactiveForTerminal(_terminal, ids) {
          trace.push(`inactive:${ids.join(",")}`);
        },
        sort: (values) => values,
      },
      Camera: {
        getByTerminalId: () => [],
        sortByTerminalDisplayOrder: (values) => values,
      },
      Date: FixtureDate,
      Route: {
        getByTerminalId: () => [],
        getMatesByTerminalId: () => [],
      },
      Terminal: {
        getAll: () => ({}),
        getOrCreate(_id, data) {
          terminalRecords.push(data);
          return [
            {
              id: data.id,
              save() {},
              update() {},
            },
            false,
          ];
        },
      },
      formatLogBlock: () => "done",
      formatTerminalList: () => [],
      getStaticPublicSsrTerminalSlug: () => "test-terminal",
      isRemovedTerminalId: () => false,
      logger: { info() {} },
      process: { env: { BASE_URL: "https://ferry.example" } },
      purgeRemovedTerminalData() {},
      wsfDateToTimestamp: dateApi.wsfDateToTimestamp,
      wsfRequest: async (url) =>
        url.endsWith("/cacheflushdate") ? "/Date(3000000-0700)/" : fixture,
    },
    ["updateTerminals"],
    "wsf-terminal-selected.ts"
  );
  assert.equal(await api.updateTerminals(), true);
  assert.deepEqual(
    bulletinRecords.map((record) => record.title),
    ["First", "Second"]
  );
  assert.deepEqual(
    bulletinRecords.map((record) => record.date),
    [1001, 0]
  );
  assert.equal(terminalRecords[0].waitTimes[0].time, 2000);
  assert.equal(terminalRecords[0].hasWaitingRoom, false);
  return [
    [
      "terminal",
      bulletinRecords.map((record) => record.title).join(","),
      bulletinRecords.map((record) => record.date).join(","),
      terminalRecords[0].waitTimes[0].time,
      terminalRecords[0].hasWaitingRoom,
      terminalRecords[0].bulletins.length,
      trace.join(","),
    ].join("\t"),
  ];
}

// Exercise the actual verbose-vessel mapper and canonical local override.
async function vesselRows() {
  const names = [
    "API_CACHE",
    "API_VERBOSE",
    "API_VESSELS",
    "VESSELWATCH_BASE",
    "VESSEL_OVERRIDES",
    "lastFlushDate",
    "updateVessels",
  ];
  const source = select("server/lib/wsf/updateVessels.ts", new Set(names));
  const records = [];
  const api = execute(
    source,
    {
      VESSEL_DATA_OVERRIDES: JSON.parse(
        readFileSync(path.join(ROOT, "shared/data/vessels.json"), "utf8")
      ),
      Vessel: {
        getAll: () => ({}),
        getOrCreate(_id, data) {
          records.push(data);
          return [{ save() {}, update() {} }, false];
        },
      },
      WSF: {
        VesselStatus: { IN_MAINTENANCE: 2, IN_SERVICE: 1 },
      },
      formatLogBlock: () => "done",
      formatVesselList: () => [],
      logger: { info() {} },
      wsfDateToTimestamp: dateApi.wsfDateToTimestamp,
      wsfRequest: async (url) =>
        url.endsWith("/cacheflushdate")
          ? "/Date(3000000-0700)/"
          : [
              {
                ADAAccessible: true,
                ADAInfo: null,
                Beam: "83",
                CarDeckRestroom: false,
                Class: { ClassID: 4 },
                Elevator: true,
                Length: "460",
                MainCabinGalley: true,
                MainCabinRestroom: true,
                PublicWifi: false,
                RegDeckSpace: null,
                Status: 1,
                TallDeckSpace: 10,
                VesselAbbrev: "CHM",
                VesselID: 74,
                VesselName: "Chimacum",
              },
            ],
    },
    ["updateVessels"],
    "wsf-vessel-selected.ts"
  );
  await api.updateVessels();
  assert.equal(records[0].hasWiFi, true);
  assert.equal(records[0].vehicleCapacity, 10);
  assert.equal(records[0].inService, true);
  return [
    [
      "vessel",
      records[0].id,
      records[0].hasWiFi,
      records[0].vehicleCapacity,
      records[0].inService,
      records[0].vesselWatchUrl,
    ].join("\t"),
  ];
}

async function main() {
  const rows = [
    ...helperRows(),
    ...(await scheduleRows()),
    ...(await routeRows()),
    ...(await cameraRows()),
    ...(await terminalRows()),
    ...(await vesselRows()),
  ];
  process.stdout.write(`${rows.join("\n")}\n`);
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
