"use strict";

const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourceHashes = {
  "server/lib/terminalLocations.ts":
    "bf319f25b69c4854a5b54c7cbb12aaf9be381dcd8e42ba12f1e949f06cca3f94",
  "server/models/CacheableModel.ts":
    "65eb26afe697c279596c14206e7204c541809b0b1a1af5ad96faf4876e784f75",
  "server/models/Terminal.ts":
    "a6a216a920ffb460d022d0ce151a8cb71b688d4f36048c49afd04d42d4cc5219",
  "server/services/public/terminals.ts":
    "b83d761bb616f835e3aa42e893dd67e6c404879f961c230db4be832d7d4edc0d",
  "shared/data/terminals.json":
    "50cb9d00563bdfefb78e226a5b126e1408bdae09e527e64811ef9c6113ae6d36",
};

// read the shared cross-language byte fixtures
const wireCases = new Map(
  fs
    .readFileSync(
      path.join(__dirname, "wsf_terminal_public_wire_cases.tsv"),
      "utf8"
    )
    .trimEnd()
    .split("\n")
    .slice(1)
    .map((line) => line.split("\t"))
);

// verify every actual source authority before executing it
for (const [relativePath, expected] of Object.entries(sourceHashes)) {
  const actual = crypto
    .createHash("sha256")
    .update(fs.readFileSync(path.join(root, relativePath)))
    .digest("hex");
  assert.equal(actual, expected, relativePath);
}

// transpile one actual module with explicit inert dependencies
const loadTypeScript = (relativePath, dependencies) => {
  const filename = path.join(root, relativePath);
  const result = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      resolveJsonModule: true,
      target: ts.ScriptTarget.ES2022,
      useDefineForClassFields: false,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.deepEqual(result.diagnostics, []);
  const module = { exports: {} };
  // reject every unreviewed dependency
  const load = (specifier) => {
    assert.ok(Object.hasOwn(dependencies, specifier), specifier);
    return dependencies[specifier];
  };
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
};

const objectHelpers = {
  entries: Object.entries,
  isKeyOf(object, key) {
    return key in object;
  },
  isObject(value) {
    return typeof value === "object" && value !== null;
  },
  values: Object.values,
};
const { CacheableModel } = loadTypeScript("server/models/CacheableModel.ts", {
  "shared/lib/identity": { isNull: (value) => value === null },
  "shared/lib/objects": objectHelpers,
});

const terminalOverrides = JSON.parse(
  fs.readFileSync(path.join(root, "shared/data/terminals.json"), "utf8")
);
const cameraOverrides = JSON.parse(
  fs.readFileSync(path.join(root, "shared/data/cameras.json"), "utf8")
);
const bulletinContract = loadTypeScript("shared/contracts/bulletins.ts", {});
const bulletinHelpers = loadTypeScript("shared/lib/bulletins.ts", {
  "shared/contracts/bulletins": bulletinContract,
});
const aliasTerminals = {
  bbi: { abbreviation: "BBG" },
  sea: { abbreviation: "SEA" },
};
const { Bulletin } = loadTypeScript("server/models/Bulletin.ts", {
  "./CacheableModel": { CacheableModel },
  "./PersistedBulletin": { PersistedBulletin: class {} },
  "./Terminal": {
    Terminal: {
      getByAlias(alias) {
        return aliasTerminals[alias.toLowerCase()] ?? null;
      },
    },
  },
  "html-to-text": require("html-to-text"),
  luxon: require("luxon"),
  sequelize: require("sequelize"),
  "shared/contracts/bulletins": bulletinContract,
  "shared/data/terminals.json": terminalOverrides,
  "shared/lib/bulletins": bulletinHelpers,
  "shared/lib/ssrRouteMatch": {
    getPublicSsrHostProfile: () => "ferry.fyi",
    getStaticPublicSsrTerminalSlug: () => "seattle",
  },
  "~/lib/push": { sendPush() {} },
  "~/lib/pushSubscriptions": {
    async getSubscribedTerminalPushMessages() {
      throw new Error("old fixture bulletin must not resolve push recipients");
    },
  },
});
const { Camera } = loadTypeScript("server/models/Camera.ts", {
  "./CacheableModel": { CacheableModel },
  "shared/data/cameras.json": cameraOverrides,
  "shared/lib/identity": { isNull: (value) => value === null },
  "shared/lib/objects": objectHelpers,
});
const { Route } = loadTypeScript("server/models/Route.ts", {
  "./CacheableModel": { CacheableModel },
  "./Terminal": { Terminal: {} },
  "shared/lib/arrays": { without: () => [] },
  "shared/lib/identity": { isNull: (value) => value === null },
  "shared/lib/objects": objectHelpers,
  "shared/lib/terminalSorting": { compareTerminalsByName: () => 0 },
});

const includedBulletin = new Bulletin({
  bodyHTML: "<p>Body</p>",
  bodyText: "Body",
  date: 0,
  terminalId: "7",
  title: "SEA/BBI - Alert - Fixture bulletin",
});
const ignoredBulletin = new Bulletin({
  bodyHTML: "<p>The ferry is running late.</p>",
  bodyText: "The ferry is running late.",
  date: 0,
  terminalId: "7",
  title: "SEA/BBI - Delay - Service update",
});
assert.equal(includedBulletin.ignoreAll, false);
assert.equal(ignoredBulletin.ignoreAll, true);
const camera = new Camera({
  carCapacity: null,
  carsToBoat: 0,
  id: "fixture-camera",
  image: { url: "https://images.test/camera.jpg", width: 640, height: 480 },
  isActive: false,
  location: { latitude: 47.6, longitude: -122.3 },
  orderFromTerminal: 0,
  owner: null,
  terminalId: "7",
  title: "Fixture camera",
});
camera.save();
const route = new Route({
  abbreviation: "sea-bi",
  averageVehicleCapacity: 270,
  crossingTime: 35,
  date: "",
  description: "Seattle / Bainbridge Island",
  id: "42",
  terminalIds: ["7", "5"],
});
route.save();
const { Terminal } = loadTypeScript("server/models/Terminal.ts", {
  "./Bulletin": {
    Bulletin,
    BulletinInput: undefined,
  },
  "./CacheableModel": { CacheableModel },
  "shared/data/terminals.json": terminalOverrides,
  "shared/lib/identity": { isNull: (value) => value === null },
  "shared/lib/objects": objectHelpers,
  "~/models/Camera": { Camera },
  "~/models/Route": { Route },
});

const fixture = {
  abbreviation: "UP",
  bulletins: [includedBulletin, ignoredBulletin],
  cameras: [camera],
  hasElevator: false,
  hasFood: false,
  hasOverheadLoading: true,
  hasRestroom: true,
  hasWaitingRoom: false,
  id: "7",
  info: {
    ada: null,
    airport: "",
    bicycle: "bike",
    construction: undefined,
    food: "food",
    lost: null,
    motorcycle: "motorcycle",
    parking: "parking",
    security: "security",
    train: "train",
    truck: "truck",
  },
  location: {
    link: "map",
    latitude: null,
    longitude: undefined,
    address: {
      line1: "line 1",
      line2: null,
      city: "Seattle",
      state: "WA",
      zip: undefined,
    },
  },
  name: "Upstream",
  terminalUrl:
    "https://wsdot.com/ferries/vesselwatch/terminaldetail.aspx?terminalid=7",
  waitTimes: [{ title: null, description: "wait", time: 0 }],
};
const terminal = new Terminal(fixture);
terminal.save();
const first = terminal.serialize();
assert.deepEqual(Object.keys(first), [
  "abbreviation",
  "bulletins",
  "cameras",
  "hasElevator",
  "hasOverheadLoading",
  "hasRestroom",
  "hasWaitingRoom",
  "hasFood",
  "id",
  "info",
  "location",
  "name",
  "waitTimes",
  "mates",
  "popularity",
  "routes",
  "vesselWatchUrl",
  "terminalUrl",
]);
assert.equal(first.name, "Seattle");
assert.equal(first.abbreviation, "SEA");
assert.equal(first.popularity, 0.363);
assert.equal(first.vesselWatchUrl, terminalOverrides[7].vesselWatchUrl);
const firstJson = JSON.stringify(first);

const staticTerminal = new Terminal({
  ...fixture,
  bulletins: [],
  cameras: [],
  id: "5",
  location: { ...fixture.location, address: { ...fixture.location.address } },
  terminalUrl:
    "https://wsdot.com/ferries/vesselwatch/terminaldetail.aspx?terminalid=5",
});
staticTerminal.save();
const staticSerialized = staticTerminal.serialize();
assert.deepEqual(Object.keys(staticSerialized.location), [
  "latitude",
  "longitude",
  "link",
  "address",
]);
assert.deepEqual(Object.keys(staticSerialized.location.address), [
  "line1",
  "line2",
  "city",
  "state",
  "zip",
]);
assert.equal(staticSerialized.location.address.line2, null);
const staticJson = JSON.stringify(staticSerialized);
staticTerminal.update({ mates: [], routes: {} });
staticTerminal.save();
terminal.update({ mates: [staticTerminal], routes: { 42: route } });
terminal.save();
const linkedJson = JSON.stringify(terminal.serialize());

const { applyTerminalDocks } = loadTypeScript(
  "server/lib/terminalLocations.ts",
  {
    "shared/contracts/terminalLocations": {
      isTerminalPoint: (value) => Boolean(value),
    },
    "shared/data/terminals.json": terminalOverrides,
  }
);
let coreReady = false;
let dockFailure = false;
let dockCalls = 0;
const warnings = [];
const service = loadTypeScript("server/services/public/terminals.ts", {
  "shared/lib/objects": objectHelpers,
  "~/lib/logger": { warn: (message) => warnings.push(message) },
  "~/lib/terminalLocations": {
    applyTerminalDocks,
    terminalLocationService: {
      // return one dock or reject through the actual fallback
      async getDocks() {
        dockCalls += 1;
        if (dockFailure) {
          throw new Error("private dock failure");
        }
        return {
          5: { latitude: 47.98, longitude: -122.35 },
          7: { latitude: 47.62, longitude: -122.32 },
        };
      },
    },
  },
  "~/lib/wsf/api": { getWsfStatus: () => ({ coreReady }) },
  "~/models/Route": { Route },
  "~/models/Terminal": { Terminal },
});

// observe actual detail precedence, dock overlay and miss readiness
const main = async () => {
  const available = await service.getPublicTerminal("7");
  assert.equal(available.status, "available");
  assert.equal(dockCalls, 1);
  assert.equal(available.terminal.location.latitude, 47.62);
  assert.equal(available.terminal.location.longitude, -122.32);
  const dockedJson = JSON.stringify(available.terminal);
  const directoryJson = JSON.stringify(await service.getPublicTerminals());
  assert.equal(dockCalls, 2);
  assert.equal(firstJson, wireCases.get("provider-unlinked"));
  assert.equal(linkedJson, wireCases.get("provider-linked"));
  assert.equal(dockedJson, wireCases.get("provider-docked"));
  assert.equal(staticJson, wireCases.get("static-unlinked"));
  assert.equal(directoryJson, wireCases.get("directory-docked"));
  const warming = await service.getPublicTerminal("missing");
  assert.equal(warming.status, "warming");
  assert.equal(dockCalls, 2);
  coreReady = true;
  const notFound = await service.getPublicTerminal("missing");
  assert.equal(notFound.status, "not-found");
  assert.equal(dockCalls, 2);
  dockFailure = true;
  const fallback = await service.getPublicTerminal("7");
  assert.equal(fallback.status, "available");
  assert.equal(dockCalls, 3);
  assert.equal(fallback.terminal.location.latitude, null);
  assert.equal(fallback.terminal.location.longitude, undefined);
  assert.deepEqual(warnings, [
    "Terminal dock overrides unavailable; using WSF locations",
  ]);
  staticTerminal.purge();
  const replacementTerminal = new Terminal({
    ...fixture,
    bulletins: [],
    cameras: [],
    id: "5",
    info: { ...fixture.info, airport: "replacement" },
    location: { ...fixture.location, address: { ...fixture.location.address } },
    terminalUrl:
      "https://wsdot.com/ferries/vesselwatch/terminaldetail.aspx?terminalid=5",
  });
  replacementTerminal.save();
  staticTerminal.update({
    info: { ...staticTerminal.info, airport: "old-live" },
  });
  assert.equal(Terminal.getByIndex("5"), replacementTerminal);
  assert.equal(terminal.mates[0], staticTerminal);
  const retainedMateJson = JSON.stringify(terminal.serialize());
  assert.equal(retainedMateJson, wireCases.get("purged-mate-retained"));
  console.log(
    `TRACE ${JSON.stringify([
      "terminal-public-wire",
      [
        firstJson,
        linkedJson,
        dockedJson,
        staticJson,
        directoryJson,
        retainedMateJson,
      ],
    ])}`
  );
  console.log(
    `TRACE ${JSON.stringify([
      "terminal-public-read",
      [available.status, warming.status, notFound.status, fallback.status],
    ])}`
  );
};

main().catch((error) => {
  process.nextTick(() => {
    throw error;
  });
});
