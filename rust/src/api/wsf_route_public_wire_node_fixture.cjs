// execute the actual Route.serialize implementation against retained-model fixtures
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");

// parse one actual TypeScript module without activating its imports or side effects
function source(relative) {
  return ts.createSourceFile(
    relative,
    fs.readFileSync(path.join(root, relative), "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one actual class declaration by its source name
function classText(relative, name) {
  const tree = source(relative);
  const declarations = tree.statements.filter(
    (statement) =>
      ts.isClassDeclaration(statement) && statement.name?.text === name
  );
  assert.equal(declarations.length, 1, name);
  return declarations[0].getText(tree).replace(/^export /, "");
}

// extract named actual variable declarations in the requested order
function variables(relative, names) {
  const tree = source(relative);
  const declarations = tree.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  return names
    .map((name) => {
      const matches = declarations.filter(
        (declaration) => declaration.name.getText(tree) === name
      );
      assert.equal(matches.length, 1, name);
      return `const ${matches[0].getText(tree)};`;
    })
    .join("\n");
}

// transpile only selected actual source with closed fixture dependencies
function compile(text, inputs) {
  const output = ts.transpileModule(text, {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.CommonJS,
      useDefineForClassFields: false,
    },
    reportDiagnostics: true,
  });
  assert.deepEqual(output.diagnostics, []);
  return compileFunction(
    output.outputText,
    Object.keys(inputs)
  )(...Object.values(inputs));
}

const cacheFile = "server/models/CacheableModel.ts";
const CacheableModel = compile(
  `${variables(cacheFile, ["cache"])}\n${classText(
    cacheFile,
    "CacheableModel"
  )}\nreturn CacheableModel;`,
  {
    entries: Object.entries,
    isNull: (value) => value === null || value === undefined,
    isObject: (value) =>
      typeof value === "object" && value !== null && !Array.isArray(value),
  }
);
const Route = compile(
  `${classText("server/models/Route.ts", "Route")}\nreturn Route;`,
  {
    CacheableModel,
    Terminal: {},
    compareTerminalsByName: () => 0,
    isNull: (value) => value === null || value === undefined,
    values: Object.values,
    without: (values, removed) => values.filter((value) => value !== removed),
  }
);

const common = {
  abbreviation: "sea-bi",
  description: 'Seattle / Bainbridge "Island"',
  terminalIds: ["3", "7"],
};
const fixtures = [
  [
    "complete",
    {
      ...common,
      id: "5",
      date: "",
      crossingTime: 35,
      averageVehicleCapacity: 270,
      galleyHours: [
        {
          vesselPosition: 1,
          days: [1, 2, 7],
          startTime: "07:35",
          endTime: "17:10",
        },
      ],
      normalVehicleCapacity: 0,
      normalVehicleMaxCapacity: 300,
    },
  ],
  ["partial", { ...common, id: "partial", crossingTime: 0 }],
  [
    "nonfinite",
    {
      ...common,
      id: "nan",
      crossingTime: Number.NaN,
      averageVehicleCapacity: Infinity,
    },
  ],
];

console.log("wsf route public wire oracle begin");
// preserve fixture order while executing the actual source serializer
for (const [name, data] of fixtures) {
  console.log(`case;${name};${JSON.stringify(new Route(data).serialize())}`);
}
console.log("wsf route public wire oracle end");

// execute the actual public route read functions with the same current model cache
const readService = compile(
  `${variables("server/services/public/terminals.ts", ["getPublicRoute", "getPublicRoutesForTerminal"])}\nreturn { getPublicRoute, getPublicRoutesForTerminal };`,
  { Route, entries: Object.entries }
);
// insert a non-index key first so numeric Object.values ordering is observable
for (const [, data] of [fixtures[1], fixtures[0], fixtures[2]]) {
  const route = new Route(data);
  route.save();
}
console.log(
  `case;route-hit;${JSON.stringify(readService.getPublicRoute("5"))}`
);
console.log(
  `case;route-miss;${JSON.stringify(readService.getPublicRoute("missing"))}`
);
console.log(
  `case;terminal-routes;${JSON.stringify(readService.getPublicRoutesForTerminal("7"))}`
);
console.log(
  `case;terminal-empty;${JSON.stringify(readService.getPublicRoutesForTerminal("missing"))}`
);
