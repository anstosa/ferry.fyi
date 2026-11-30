// execute the actual Camera.serialize implementation against source-shaped fixtures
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
const Camera = compile(
  `${classText("server/models/Camera.ts", "Camera")}\nreturn Camera;`,
  {
    CacheableModel,
    CAMERA_DATA_OVERRIDES: {},
    isKeyOf: (value, key) => Object.hasOwn(value, key),
    isNull: (value) => value === null || value === undefined,
    values: Object.values,
  }
);

const fixtures = [
  [
    "complete",
    {
      carCapacity: null,
      carsToBoat: 0,
      id: "9",
      terminalId: "7",
      location: { latitude: 47.6, longitude: -122.3 },
      title: "Camera ☃",
      image: {
        url: 'https://images.test/a"b.jpg',
        width: 640,
        height: 480,
      },
      owner: { name: "owner\nname", url: null },
      orderFromTerminal: 0,
      isActive: false,
    },
  ],
  [
    "partial",
    {
      carCapacity: null,
      id: "fyi",
      isActive: false,
      orderFromTerminal: 0,
      owner: null,
      title: "",
    },
  ],
  [
    "nonfinite",
    {
      id: "nan",
      image: { url: "image", width: Number.NaN, height: -Infinity },
      location: { latitude: Infinity, longitude: Number.NaN },
    },
  ],
];

// the provider assigns an undefined OwnerURL without inventing null
fixtures.push([
  "no-owner-url",
  { ...fixtures[0][1], owner: { name: "owner", url: undefined } },
]);

console.log("wsf camera public wire oracle begin");
// preserve fixture order while executing the actual source serializer
for (const [name, data] of fixtures) {
  console.log(`case;${name};${JSON.stringify(new Camera(data).serialize())}`);
}
console.log("wsf camera public wire oracle end");
