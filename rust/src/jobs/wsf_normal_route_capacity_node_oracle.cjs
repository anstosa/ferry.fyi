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

// Exercise the actual daily capacity publication and later provider pair merge.
async function observe() {
  const wsfCore = JSON.parse(
    fs.readFileSync(path.join(root, "shared/data/wsf-core.json"), "utf8")
  );
  const { Route, updateRouteNormalCapacity, updateRoutePair } = compile(
    [
      ...declarations("shared/lib/identity.ts"),
      ...["isObject", "isKeyOf", "entries", "values"].map((name) =>
        declaration("shared/lib/objects.ts", name)
      ),
      declaration("shared/lib/arrays.ts", "without"),
      declaration("shared/lib/terminalSorting.ts", "compareTerminalsByName"),
      ...declarations("server/models/CacheableModel.ts"),
      ...declarations("server/models/Route.ts"),
      ...[
        "API_SCHEDULE",
        "getRouteApi",
        "staticRoutes",
        "getStaticRouteData",
        "updateRoutePair",
      ].map((name) => declaration("server/lib/wsf/updateRoutes.ts", name)),
      declaration(
        "server/lib/wsf/updateNormalRouteVessels.ts",
        "updateRouteNormalCapacity"
      ),
    ],
    "{Route,updateRouteNormalCapacity,updateRoutePair}",
    {
      wsfCore,
      Vessel: {
        getByIndex(id) {
          const capacity = { a: 101, b: 140, zero: 0, nonnormal: 200 }[id];
          return capacity === undefined ? null : { vehicleCapacity: capacity };
        },
      },
      toWsfDate: () => "2026-11-24",
      async wsfRequest(url) {
        assert.equal(
          url,
          "https://www.wsdot.wa.gov/ferries/api/schedule/rest/routedetails/2026-11-24/14/5"
        );
        return [
          {
            RouteID: 7,
            RouteAbbrev: "new",
            Description: "new",
            CrossingTime: 30,
          },
        ];
      },
    }
  );
  const [route] = Route.getOrCreate("7", {
    ...wsfCore.routes["7"],
    id: "7",
    abbreviation: "old",
    description: "old",
    crossingTime: 20,
    terminalIds: ["14", "5"],
  });
  assert.equal(route.normalVehicleCapacity, undefined);
  updateRouteNormalCapacity("7", [
    { isNormal: true, vesselId: "a" },
    { isNormal: true, vesselId: "b" },
    { isNormal: true, vesselId: "zero" },
    { isNormal: true, vesselId: "missing" },
    { isNormal: false, vesselId: "nonnormal" },
  ]);
  const inferred = [
    route.normalVehicleCapacity,
    route.normalVehicleMaxCapacity,
  ];
  assert.deepEqual(inferred, [120.5, 140]);
  const updated = await updateRoutePair({
    DepartingTerminalID: 14,
    ArrivingTerminalID: 5,
  });
  assert.equal(updated, route);
  const after = [
    route.normalVehicleCapacity,
    route.normalVehicleMaxCapacity,
    route.terminalIds,
    route.abbreviation,
  ];
  assert.deepEqual(after, [120.5, 140, ["14", "5"], "new"]);
  updateRouteNormalCapacity("7", []);
  await updateRoutePair({ DepartingTerminalID: 14, ArrivingTerminalID: 5 });
  assert.equal(route.normalVehicleCapacity, undefined);
  assert.equal(route.normalVehicleMaxCapacity, undefined);
  process.stdout.write(
    JSON.stringify([
      "normal-capacity-retention",
      inferred,
      after,
      [
        route.normalVehicleCapacity ?? null,
        route.normalVehicleMaxCapacity ?? null,
      ],
    ]) + "\n"
  );
}

observe().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
