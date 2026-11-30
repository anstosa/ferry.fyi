"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// parse actual source bodies without importing the live provider or database
const parse = (relativePath) => {
  const filename = path.join(root, relativePath);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
};

// retain original declarations apart from module wiring
const declarations = (relativePath) => {
  const source = parse(relativePath);
  return source.statements
    .filter((statement) => !ts.isImportDeclaration(statement))
    .map((statement) => statement.getText(source).replace(/^export\s+/, ""));
};

// select an exact named helper declaration
const declaration = (relativePath, name) => {
  const source = parse(relativePath);
  const selected = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter((item) => item.name.getText(source) === name);
  assert.equal(selected.length, 1, `${relativePath}:${name}`);
  return `const ${selected[0].getText(source)};`;
};

// compile the actual source and explicit fixture authorities
const compile = (statements, returned, bindings = {}) => {
  const compiled = ts.transpileModule(
    [...statements, `return ${returned};`].join("\n"),
    {
      compilerOptions: {
        target: ts.ScriptTarget.ES2022,
        useDefineForClassFields: false,
      },
      reportDiagnostics: true,
    }
  );
  assert.deepEqual(compiled.diagnostics, []);
  return compileFunction(
    compiled.outputText,
    Object.keys(bindings)
  )(...Object.values(bindings));
};

// construct the same closed synthetic provider rows as the Rust actor tests
const terminal = (id, bulletins = []) => ({
  TerminalAbbrev: `T${id}`,
  TerminalID: id,
  TerminalName: `Terminal ${id}`,
  Bulletins: bulletins.map((title) => ({
    BulletinTitle: title,
    BulletinText: `<p>${title}</p>`,
    BulletinLastUpdated: "/Date(100000-0700)/",
  })),
  WaitTimes: [],
  Elevator: false,
  FoodService: false,
  OverheadPassengerLoading: false,
  Restroom: false,
  WaitingRoom: false,
});

// give each observation a fresh actual refresh module and actual cache model
const fixture = ({
  terminals,
  existing = [],
  pending = null,
  persistFailure = null,
  routeFailure = null,
}) => {
  const trace = [];
  let response = terminals;
  let clocks = [1_234_567, 2_345_678];
  let settlePending;
  const pendingGate = new Promise((resolve) => {
    settlePending = resolve;
  });
  const CacheableModel = compile(
    [
      declaration("shared/lib/identity.ts", "isNull"),
      declaration("shared/lib/objects.ts", "entries"),
      declaration("shared/lib/objects.ts", "isObject"),
      ...declarations("server/models/CacheableModel.ts"),
    ],
    "CacheableModel"
  );

  // retain the actual source getOrCreate/cache identity behavior under observable ports
  class Terminal extends CacheableModel {
    static cacheKey = "terminals";
    static index = "id";

    constructor(data) {
      super(data);
      trace.push(`construct:${data.id}`);
      const update = this.update;
      this.update = (next) => {
        trace.push(
          `${Object.hasOwn(next, "mates") ? "link" : "update"}:${this.id}`
        );
        update(next);
      };
    }

    static getByIndex(id) {
      trace.push(`find:${id}`);
      return super.getByIndex(id);
    }

    static getAll() {
      trace.push("cached-count");
      return super.getAll();
    }

    save() {
      trace.push(`save:${this.id}`);
      super.save();
    }
  }

  // seed only the known existing terminal model before observing refresh effects
  for (const id of existing) {
    Terminal.getOrCreate(id, { id });
  }
  trace.length = 0;

  const actual = compile(
    [
      declaration("shared/lib/identity.ts", "isNull"),
      declaration("shared/lib/math.ts", "round"),
      declaration("server/lib/wsf/date.ts", "wsfDateToTimestamp"),
      declaration("server/lib/wsf/removedTerminals.ts", "removedTerminalIds"),
      declaration("server/lib/wsf/removedTerminals.ts", "isRemovedTerminalId"),
      ...declarations("server/lib/wsf/updateTerminals.ts"),
    ],
    "{ updateTerminals, getBulletinSourceUpdatedAt }",
    {
      async wsfRequest(url) {
        if (url.endsWith("/cacheflushdate")) {
          trace.push("fetch-flush");
          return "/Date(100000-0700)/";
        }
        assert.equal(url.endsWith("/terminalverbose"), true);
        trace.push("fetch-terminals");
        return response;
      },
      purgeRemovedTerminalData() {
        trace.push("purge");
      },
      Date: {
        now() {
          const value = clocks.shift();
          assert.notEqual(value, undefined);
          trace.push(clocks.length === 1 ? "clock-seen" : "clock-publish");
          return value;
        },
      },
      getStaticPublicSsrTerminalSlug(id) {
        trace.push(`slug:${id}`);
        return `terminal-${id}`;
      },
      process: { env: { BASE_URL: "https://ferry.test" } },
      Bulletin: {
        // source model identity is verified separately; this port uses title fixture handles
        generateIndex(data) {
          return `${data.terminalId}-${data.date}-${data.title}`;
        },
        getOrUpdate(index, data) {
          assert.equal(index, `${data.terminalId}-100-${data.title}`);
          assert.equal(
            data.url,
            `https://ferry.test/terminal-${data.terminalId}/alerts`
          );
          trace.push(`bulletin-cache:${data.title}`);
          return [
            {
              id: data.title,
              async persistActive(seenAt) {
                trace.push(`persist-start:${this.id}:${seenAt}`);
                if (this.id === pending) {
                  trace.push(`persist-pending:${this.id}`);
                  await pendingGate;
                }
                if (this.id === persistFailure) {
                  trace.push(`persist-failed:${this.id}`);
                  throw new Error("synthetic persistence failure");
                }
                trace.push(`persist-complete:${this.id}`);
              },
            },
          ];
        },
        async markInactiveForTerminal(id, activeIds, seenAt) {
          trace.push(`mark:${id}:${activeIds.join(",")}:${seenAt}`);
        },
        sort(bulletins) {
          trace.push(`sort:${bulletins.map((item) => item.id).join(",")}`);
          return bulletins;
        },
      },
      Camera: {
        getByTerminalId(id) {
          trace.push(`cameras:${id}`);
          return [];
        },
        sortByTerminalDisplayOrder(cameras) {
          return cameras;
        },
      },
      Terminal,
      Route: {
        getMatesByTerminalId(id) {
          trace.push(`mates:${id}`);
          return [];
        },
        getByTerminalId(id) {
          trace.push(`routes:${id}`);
          if (id === routeFailure) {
            throw new Error("synthetic route failure");
          }
          return {};
        },
      },
      logger: { info() {} },
      formatLogBlock() {
        return "";
      },
      formatTerminalList() {
        return "";
      },
    }
  );
  return {
    actual,
    trace,
    settlePending,
    // keep source generation state across forced/unchanged observations
    reset(next) {
      response = next;
      clocks = [1_234_567, 2_345_678];
      trace.length = 0;
    },
  };
};

// execute actual source serial persistence and both terminal publication passes
const successObservation = async () => {
  const { actual, trace } = fixture({
    terminals: [
      terminal(5, ["a", "b"]),
      terminal(19, ["removed"]),
      terminal(14),
    ],
    existing: ["14"],
  });
  const result = await actual.updateTerminals();
  assert.equal(result, true);
  assert.equal(actual.getBulletinSourceUpdatedAt(), 2345.678);
  return [
    "terminal-refresh-success",
    [trace, result, actual.getBulletinSourceUpdatedAt()],
  ];
};

// compare the exact unchanged, absent, and forced-empty source guards
const guardsObservation = async () => {
  const active = fixture({ terminals: [] });
  assert.equal(await active.actual.updateTerminals(), true);
  active.reset([]);
  assert.equal(await active.actual.updateTerminals(), false);
  const unchanged = active.trace.slice();
  const missing = fixture({ terminals: null });
  assert.equal(await missing.actual.updateTerminals(), false);
  active.reset([]);
  assert.equal(
    await active.actual.updateTerminals({ forceBulletins: true }),
    true
  );
  return [
    "terminal-refresh-guards",
    [unchanged, missing.trace, active.trace.slice()],
  ];
};

// retain the pending first persistence call before later effects can start
const pendingObservation = async () => {
  const { actual, trace, settlePending } = fixture({
    terminals: [terminal(5, ["a", "b"])],
    pending: "a",
  });
  const refresh = actual.updateTerminals();
  // drain the bounded synthetic promise continuations without a clock or real timer
  for (let turn = 0; turn < 32; turn += 1) {
    await Promise.resolve();
  }
  assert.equal(trace.at(-1), "persist-pending:a");
  const before = trace.slice();
  settlePending();
  assert.equal(await refresh, true);
  return [
    "terminal-refresh-pending",
    [before, actual.getBulletinSourceUpdatedAt()],
  ];
};

// stop the actual source at a persistence rejection without publishing new markers
const failureObservation = async () => {
  const { actual, trace } = fixture({
    terminals: [terminal(5), terminal(14, ["failed"])],
    persistFailure: "failed",
  });
  await assert.rejects(
    actual.updateTerminals(),
    /synthetic persistence failure/
  );
  return [
    "terminal-refresh-failure",
    [trace, actual.getBulletinSourceUpdatedAt()],
  ];
};

// retain all first-pass terminal cache effects before a later link rejection
const linkFailureObservation = async () => {
  const { actual, trace } = fixture({
    terminals: [terminal(5), terminal(14)],
    routeFailure: "14",
  });
  await assert.rejects(actual.updateTerminals(), /synthetic route failure/);
  return [
    "terminal-refresh-link-failure",
    [trace, actual.getBulletinSourceUpdatedAt()],
  ];
};

// run the same provider fixture against the actual cache model implementations
const cacheCompositionObservation = async () => {
  const { DateTime, Settings } = require("luxon");
  const { convert } = require("html-to-text");
  const terminalCatalog = JSON.parse(
    fs.readFileSync(path.join(root, "shared/data/terminals.json"), "utf8")
  );
  const cameraCatalog = JSON.parse(
    fs.readFileSync(path.join(root, "shared/data/cameras.json"), "utf8")
  );
  Settings.now = () => 1795550000000;
  const rows = [19, 14, 5].map((id) => ({
    ...terminal(id),
    TerminalName:
      id === 14
        ? "Provider Mukilteo"
        : id === 5
          ? "Provider Clinton"
          : "Removed",
    Bulletins:
      id === 14
        ? [
            {
              BulletinTitle: "Service alert",
              BulletinText: "<p>Original body</p>",
              BulletinLastUpdated: "/Date(1795550400000-0700)/",
            },
          ]
        : [],
  }));
  const clocks = [1795550420000, 1795550421000];
  const { Terminal, Route, Camera, updateTerminals } = compile(
    [
      ...declarations("shared/lib/identity.ts"),
      ...["isObject", "isKeyOf", "entries", "values"].map((name) =>
        declaration("shared/lib/objects.ts", name)
      ),
      declaration("shared/lib/arrays.ts", "without"),
      declaration("shared/lib/terminalSorting.ts", "compareTerminalsByName"),
      ...declarations("shared/contracts/bulletins.ts"),
      ...declarations("shared/lib/bulletins.ts"),
      ...["getPublicSsrHostProfile", "getStaticPublicSsrTerminalSlug"].map(
        (name) => declaration("shared/lib/ssrRouteMatch.ts", name)
      ),
      declaration("shared/lib/math.ts", "round"),
      declaration("server/lib/wsf/date.ts", "wsfDateToTimestamp"),
      ...declarations("server/models/CacheableModel.ts"),
      ...declarations("server/models/Terminal.ts"),
      ...declarations("server/models/Route.ts"),
      ...declarations("server/models/Camera.ts"),
      ...declarations("server/models/Bulletin.ts"),
      ...declarations("server/lib/wsf/removedTerminals.ts"),
      ...declarations("server/lib/wsf/updateTerminals.ts"),
    ],
    "{ Terminal, Route, Camera, updateTerminals }",
    {
      DateTime,
      convert,
      TERMINAL_CATALOG: terminalCatalog,
      TERMINAL_DATA_OVERRIDES: terminalCatalog,
      CAMERA_DATA_OVERRIDES: cameraCatalog,
      Op: { notIn: Symbol("fixture notIn") },
      PersistedBulletin: {
        async findByPk() {
          return null;
        },
        async create() {},
        async update() {},
      },
      getSubscribedTerminalPushMessages: async () => [],
      sendPush() {
        throw new Error("unexpected provider call");
      },
      async wsfRequest(url) {
        if (url.endsWith("/cacheflushdate")) return "/Date(100000-0700)/";
        assert.equal(url.endsWith("/terminalverbose"), true);
        return rows;
      },
      Date: {
        now() {
          return clocks.shift();
        },
      },
      process: { env: { BASE_URL: "https://ferry.fyi" } },
      logger: { info() {} },
      formatLogBlock: () => "",
      formatTerminalList: () => [],
    }
  );
  Route.getOrCreate("3", { id: "3", terminalIds: ["5", "14", "99"] });
  Route.getOrCreate("9", { id: "9", terminalIds: ["19", "5"] });
  Camera.getOrCreate("10", {
    id: "10",
    terminalId: "14",
    title: "Zulu",
    orderFromTerminal: 1,
  });
  Camera.getOrCreate("2", {
    id: "2",
    terminalId: "14",
    title: "Alpha",
    orderFromTerminal: 1,
  });
  assert.equal(await updateTerminals(), true);
  const muk = Terminal.getByIndex("14");
  assert.equal(Route.getByIndex("9"), null);
  assert.equal(Terminal.getByIndex("19"), null);
  return [
    "terminal-cache-composition",
    [
      Object.keys(Terminal.getAll()),
      muk.name,
      muk.cameras.map(({ id }) => id),
      muk.mates.map(({ id }) => id),
      Object.keys(muk.routes),
      Object.keys(Terminal.getAll()).length,
    ],
  ];
};

// execute the actual camera refresh and save overrides with inert provider rows
const cameraRefreshObservation = async () => {
  const configured = (id, title) => ({
    id,
    title,
    terminalId: "7",
    carCapacity: null,
    carsToBoat: null,
    image: { height: 480, width: 640, url: `https://images.test/${id}.jpg` },
    isActive: true,
    location: { latitude: 47.6, longitude: -122.3 },
    orderFromTerminal: 1,
    owner: { name: "fixture owner", url: null },
  });
  const catalog = {
    9: { title: "Reviewed title" },
    ignored: configured("not-configured", "Ignored"),
    "fyi-b": configured("fyi-b", "B"),
    fyi: configured("fyi", "Exact"),
    "fyi-a": configured("fyi-a", "A"),
  };
  const { Camera, updateCameras } = compile(
    [
      ...declarations("shared/lib/identity.ts"),
      ...["isObject", "isKeyOf", "entries", "values"].map((name) =>
        declaration("shared/lib/objects.ts", name)
      ),
      ...declarations("server/models/CacheableModel.ts"),
      ...declarations("server/models/Camera.ts"),
      ...declarations("server/lib/wsf/updateCameras.ts"),
    ],
    "{ Camera, updateCameras }",
    {
      CAMERA_DATA_OVERRIDES: catalog,
      cameras: catalog,
      async wsfRequest(url) {
        assert.equal(
          url,
          "https://www.wsdot.wa.gov/ferries/vesselwatch/Cameras.ashx"
        );
        return {
          FeedContentList: [
            {
              TerminalID: 19,
              FerryCamera: {
                CamID: 9,
                ImgHeight: 480,
                ImgWidth: 640,
                ImgURL: "https://images.test/9.jpg",
                IsActive: true,
                Lat: 47.6,
                Lon: -122.3,
                CamOwner: "fixture owner",
                OwnerURL: "https://owner.test",
                Title: "Provider title",
              },
            },
          ],
        };
      },
      logger: { info() {} },
      formatLogBlock: () => "",
      formatTerminalList: () => [],
    }
  );
  const saves = [];
  const actualSave = Camera.prototype.save;
  Camera.prototype.save = function () {
    saves.push(this.id);
    actualSave.call(this);
  };
  await updateCameras();
  const provider = Camera.getByIndex("9");
  return [
    "camera-refresh-composition",
    [Object.keys(Camera.getAll()), saves, provider.terminalId, provider.title],
  ];
};

// execute the real vessel metadata actor and canonical per-vessel override
const vesselMetadataObservation = async () => {
  const catalog = JSON.parse(
    fs.readFileSync(path.join(root, "shared/data/vessels.json"), "utf8")
  );
  const row = (id, name, speed) => ({
    Class: { ClassID: 2 },
    VesselID: id,
    VesselAbbrev: "VES",
    VesselName: name,
    Beam: "80",
    Length: "300",
    Status: 1,
    RegDeckSpace: 90,
    TallDeckSpace: 30,
    SpeedInKnots: speed,
    ADAInfo: "Fixture ADA",
    ADAAccessible: true,
    CarDeckRestroom: false,
    Elevator: false,
    MainCabinGalley: false,
    MainCabinRestroom: false,
    PublicWifi: false,
  });
  const steps = [
    ["cacheflushdate", "/Date(100000-0700)/"],
    ["vesselverbose", [row(74, "Chimacum", 17), row(1, "First", 15)]],
    ["cacheflushdate", "/Date(100000-0700)/"],
    ["cacheflushdate", "/Date(101000-0700)/"],
    ["vesselverbose", [row(74, "Chimacum updated", 18)]],
  ];
  const { Vessel, updateVessels, marker } = compile(
    [
      ...declarations("shared/lib/identity.ts"),
      ...["isObject", "entries", "values"].map((name) =>
        declaration("shared/lib/objects.ts", name)
      ),
      declaration("shared/lib/math.ts", "round"),
      declaration("server/lib/wsf/date.ts", "wsfDateToTimestamp"),
      ...declarations("server/models/CacheableModel.ts"),
      ...declarations("server/models/Vessel.ts"),
      ...declarations("server/lib/wsf/updateVessels.ts"),
    ],
    "{ Vessel, updateVessels, marker: () => lastFlushDate }",
    {
      VESSEL_DATA_OVERRIDES: catalog,
      WSF: { VesselStatus: { IN_SERVICE: 1, IN_MAINTENANCE: 2 } },
      async wsfRequest(url) {
        const [suffix, value] = steps.shift();
        assert.equal(url.endsWith(suffix), true);
        return value;
      },
      logger: { info() {} },
      formatLogBlock: () => "",
      formatVesselList: () => [],
      formatTerminalList: () => [],
    }
  );
  await updateVessels();
  const identity = Vessel.getByIndex("74");
  await updateVessels();
  await updateVessels();
  assert.equal(identity, Vessel.getByIndex("74"));
  assert.equal(steps.length, 0);
  return [
    "vessel-metadata-composition",
    [
      Object.keys(Vessel.getAll()),
      identity.name,
      identity.hasWiFi,
      identity.vehicleCapacity,
      marker(),
    ],
  ];
};

// observe actual four-worker source ordering with individually controlled promises
const routeRefreshObservation = async () => {
  const { DateTime, Settings } = require("luxon");
  Settings.now = () => Date.parse("2026-11-24T12:00:00-08:00");
  const requests = [];
  const completed = [];
  const mates = [
    [1, 2],
    [3, 4],
    [5, 6],
    [7, 8],
    [9, 10],
    [11, 12],
  ].map(([departing, arriving]) => ({
    DepartingTerminalID: departing,
    ArrivingTerminalID: arriving,
  }));
  const gates = Array.from({ length: 6 }, (_, index) => {
    let release;
    const promise = new Promise((resolve) => {
      release = resolve;
    });
    return {
      promise,
      release: () =>
        release([
          {
            RouteID: 101 + index,
            RouteAbbrev: `R${101 + index}`,
            Description: `route ${101 + index}`,
            CrossingTime: 35,
          },
        ]),
    };
  });
  const { Route, updateRoutes } = compile(
    [
      ...declarations("shared/lib/identity.ts"),
      ...["isObject", "isKeyOf", "entries", "values"].map((name) =>
        declaration("shared/lib/objects.ts", name)
      ),
      declaration("shared/lib/arrays.ts", "without"),
      declaration("shared/lib/terminalSorting.ts", "compareTerminalsByName"),
      declaration("server/lib/wsf/date.ts", "toWsfDate"),
      ...declarations("server/models/CacheableModel.ts"),
      ...declarations("server/models/Terminal.ts"),
      ...declarations("server/models/Route.ts"),
      ...declarations("server/lib/wsf/removedTerminals.ts"),
      ...declarations("server/lib/wsf/updateRoutes.ts"),
    ],
    "{Route,updateRoutes}",
    {
      DateTime,
      TERMINAL_DATA_OVERRIDES: {},
      wsfCore: {
        routes: new Proxy(
          {},
          {
            get(_target, id) {
              completed.push(id);
              return {};
            },
          }
        ),
      },
      async wsfRequest(url) {
        requests.push(url);
        if (url.includes("/terminalsandmates/")) return mates;
        const [, departing, arriving] =
          url.match(/routedetails\/[\d-]+\/(\d+)\/(\d+)$/) || [];
        const index = mates.findIndex(
          (mate) =>
            mate.DepartingTerminalID === Number(departing) &&
            mate.ArrivingTerminalID === Number(arriving)
        );
        assert.notEqual(index, -1);
        return gates[index].promise;
      },
      logger: { info() {} },
      formatLogBlock: () => "",
      formatRouteList: () => [],
      formatRouteLegName: () => "",
    }
  );
  Route.getOrCreate("99", { id: "99", terminalIds: ["19", "5"] });
  const task = updateRoutes("2026-11-24");
  // bound fixture microtask turns rather than polling a live provider
  const observe = async (condition) => {
    for (let i = 0; i < 32; i++) {
      if (condition()) return;
      await Promise.resolve();
    }
    assert.fail("route fixture did not reach the expected source boundary");
  };
  await observe(() => requests.length === 5);
  // complete precisely the same sequence used by the held Rust worker test
  for (const [index, expectedRequests] of [
    [2, 6],
    [4, 7],
    [5, 7],
    [0, 7],
    [1, 7],
    [3, 7],
  ]) {
    const expectedCompleted = completed.length + 1;
    gates[index].release();
    await observe(
      () =>
        completed.length === expectedCompleted &&
        requests.length === expectedRequests
    );
  }
  await task;
  return [
    "route-refresh-composition",
    [
      requests,
      completed,
      Object.values(Route.getAll()).map(
        (route) => `${route.id}:${route.terminalIds.join(",")}`
      ),
      Route.getByIndex("99") === null,
    ],
  ];
};

// prove the actual outer long refresh admits both metadata branches before later stages
const longRefreshCompositionObservation = async () => {
  const phases = [];
  let coreReady = false;
  let warming = false;
  let resolveCamera;
  let resolveVessel;
  const camera = new Promise((resolve) => {
    resolveCamera = resolve;
  });
  const vessel = new Promise((resolve) => {
    resolveVessel = resolve;
  });
  const updateLong = compile(
    declarations("server/lib/wsf/index.ts"),
    "updateLong",
    {
      setWsfWarming(value) {
        warming = value;
      },
      setWsfCoreReady(value) {
        coreReady = value;
      },
      updateCameras() {
        phases.push("camera");
        return camera;
      },
      updateVessels() {
        phases.push("vessel");
        return vessel;
      },
      async updateRoutes() {
        phases.push("route");
      },
      async updateTerminals() {
        phases.push("terminal");
      },
      logger: { info() {} },
    }
  );
  const running = updateLong();
  assert.deepEqual(phases, ["camera", "vessel"]);
  assert.equal(warming, true);
  // a concurrent logical invocation skips while both metadata branches are held
  await updateLong();
  assert.deepEqual(phases, ["camera", "vessel"]);
  resolveVessel();
  await Promise.resolve();
  await Promise.resolve();
  assert.deepEqual(phases, ["camera", "vessel"]);
  resolveCamera();
  await running;
  return ["long-refresh-composition", [phases, coreReady, warming]];
};

// execute the actual metadata actor and Vessel.serialize on partial live model states
const vesselPublicWireObservation = async () => {
  const catalog = JSON.parse(
    fs.readFileSync(path.join(root, "shared/data/vessels.json"), "utf8")
  );
  const firstRow = {
    VesselID: 74,
    VesselName: "Fixture\n☃",
    VesselAbbrev: "FX",
    ADAAccessible: true,
    ADAInfo: "",
    Beam: "42 ft",
    CarDeckRestroom: false,
    Class: { ClassID: 1 },
    Elevator: true,
    Horsepower: null,
    Length: "",
    MainCabinGalley: false,
    MainCabinRestroom: true,
    PublicWifi: false,
    RegDeckSpace: null,
    SpeedInKnots: null,
    Status: 1,
    TallDeckClearance: 0,
    Tonnage: null,
    YearBuilt: 1972,
    YearRebuilt: null,
  };
  const nextRow = {
    ...firstRow,
    VesselName: "Next",
    ADAInfo: null,
    MaxPassengerCount: 0,
    RegDeckSpace: 0,
    TallDeckSpace: 0,
    YearRebuilt: 0,
  };
  // absent source properties overwrite earlier model values with undefined
  delete nextRow.Horsepower;
  delete nextRow.SpeedInKnots;
  const steps = [
    ["cacheflushdate", "/Date(100000-0700)/"],
    ["vesselverbose", [firstRow]],
    ["cacheflushdate", "/Date(101000-0700)/"],
    ["vesselverbose", [nextRow]],
    ["cacheflushdate", "/Date(102000-0700)/"],
    [
      "vesselverbose",
      [{ ...firstRow, VesselID: 1, VesselName: "Other", PublicWifi: true }],
    ],
  ];
  let coreReady = false;
  const { Vessel, updateVessels, getPublicVesselSnapshot, getPublicVessel } =
    compile(
      [
        ...declarations("shared/lib/identity.ts"),
        ...["isObject", "entries", "values"].map((name) =>
          declaration("shared/lib/objects.ts", name)
        ),
        declaration("shared/lib/math.ts", "round"),
        declaration("server/lib/wsf/date.ts", "wsfDateToTimestamp"),
        ...declarations("server/models/CacheableModel.ts"),
        ...declarations("server/models/Vessel.ts"),
        ...declarations("server/lib/wsf/updateVessels.ts"),
        ...declarations("server/services/public/vessels.ts"),
      ],
      "{ Vessel, updateVessels, getPublicVesselSnapshot, getPublicVessel }",
      {
        getWsfStatus: () => ({ coreReady }),
        VESSEL_DATA_OVERRIDES: catalog,
        WSF: { VesselStatus: { IN_SERVICE: 1, IN_MAINTENANCE: 2 } },
        async wsfRequest(url) {
          const [suffix, value] = steps.shift();
          assert.equal(url.endsWith(suffix), true);
          return value;
        },
        logger: { info() {} },
        formatLogBlock: () => "",
        formatVesselList: () => [],
        formatTerminalList: () => [],
      }
    );
  await updateVessels();
  const vessel = Vessel.getByIndex("74");
  const first = JSON.stringify(vessel.serialize());
  const fleetInitial = JSON.stringify(await getPublicVesselSnapshot());
  const available = await getPublicVessel("74");
  const warming = await getPublicVessel("missing");
  assert.equal(JSON.stringify(available.vessel), first);
  coreReady = true;
  const notFound = await getPublicVessel("missing");
  // apply the exact fields written by the short status mapper to the actual same object
  const statusPatch = {
    arrivingTerminalId: null,
    departingTerminalId: 0,
    departedTime: null,
    departureDelta: -0,
    scheduledDepartureTime: 0,
    gpsDelay: {
      confidence: "high",
      delaySeconds: -0,
      explanation: "fixture",
      signals: {
        dockDelaySeconds: null,
        etaDelaySeconds: 0,
        progress: 0.25,
        scheduledArrivalTime: 100,
        scheduledDepartureTime: 0,
      },
      source: "gps",
    },
    dockedTime: null,
    estimatedArrivalTime: 0,
    heading: NaN,
    info: { ada: "", crossing: null },
    isAtDock: false,
    location: { latitude: 47.6, longitude: -122.3 },
    mmsi: null,
    speed: 0,
    statusUpdatedAt: 123,
  };
  vessel.update(statusPatch);
  vessel.save();
  const status = JSON.stringify(vessel.serialize());
  await updateVessels();
  assert.equal(vessel, Vessel.getByIndex("74"));
  const next = JSON.stringify(vessel.serialize());
  await updateVessels();
  const fleetAfterAdd = JSON.stringify(await getPublicVesselSnapshot());
  const other = Vessel.getByIndex("1");
  other.update({ ...statusPatch, statusUpdatedAt: 0 });
  other.save();
  const fleetZero = JSON.stringify(await getPublicVesselSnapshot());
  assert.equal(steps.length, 0);
  return [
    ["vessel-public-wire", [first, status, next]],
    [
      "vessel-fleet-wire",
      [
        fleetInitial,
        fleetAfterAdd,
        fleetZero,
        available.status,
        warming.status,
        notFound.status,
      ],
    ],
  ];
};

// emit deterministic source-only observations
const main = async () => {
  if (process.argv[2] === "--vessel-wire") {
    for (const observation of await vesselPublicWireObservation()) {
      console.log(JSON.stringify(observation));
    }
    return;
  }
  if (process.argv[2] === "--long-orchestration") {
    console.log(JSON.stringify(await longRefreshCompositionObservation()));
    return;
  }
  if (process.argv[2] === "--long-metadata") {
    console.log(JSON.stringify(await cameraRefreshObservation()));
    console.log(JSON.stringify(await vesselMetadataObservation()));
    console.log(JSON.stringify(await routeRefreshObservation()));
    return;
  }
  if (process.argv[2] === "--cache-models") {
    console.log(JSON.stringify(await cacheCompositionObservation()));
    return;
  }
  console.log(JSON.stringify(await successObservation()));
  console.log(JSON.stringify(await guardsObservation()));
  console.log(JSON.stringify(await pendingObservation()));
  console.log(JSON.stringify(await failureObservation()));
  console.log(JSON.stringify(await linkFailureObservation()));
};

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
