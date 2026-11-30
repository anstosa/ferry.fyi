"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = process.env.REPO_ROOT;
assert.ok(root, "explicit source root required");

// parse only reviewed source files without importing any application modules
function parse(name) {
  return ts.createSourceFile(
    name,
    fs.readFileSync(`${root}/${name}`, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// require exactly one matching node in the named source
function one(rootNode, predicate, label) {
  const matches = [];
  // collect AST nodes without executing declarations
  function visit(node) {
    // reject ambiguous authority by retaining every match
    if (predicate(node)) matches.push(node);
    ts.forEachChild(node, visit);
  }
  visit(rootNode);
  assert.equal(matches.length, 1, label);
  return matches[0];
}

// retain one exact top-level source declaration
function variable(source, name) {
  return one(
    source,
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (declaration) => declaration.name.getText(source) === name
      ),
    name
  ).getText(source);
}

// enforce the actual server composition binding, not a fixture-only substitute
function property(source, initializer, name) {
  return one(
    initializer,
    (node) =>
      ts.isPropertyAssignment(node) && node.name.getText(source) === name,
    name
  ).initializer;
}

// require the named import to originate at its reviewed public service
function importBinding(source, path, name) {
  const statement = one(
    source,
    (node) =>
      ts.isImportDeclaration(node) && node.moduleSpecifier.text === path,
    path
  );
  const bindings = statement.importClause?.namedBindings;
  assert.ok(bindings && ts.isNamedImports(bindings), name);
  assert.ok(
    bindings.elements.some(
      (element) => element.name.text === name && !element.propertyName
    ),
    name
  );
}

// execute only the composed vessel data closure with deterministic inert model reads
async function main() {
  const composition = parse("server/ssr/composition.ts");
  const publicVessels = parse("server/services/public/vessels.ts");
  const objects = parse("shared/lib/objects.ts");
  importBinding(
    composition,
    "~/services/public/terminals",
    "getPublicTerminals"
  );
  importBinding(composition, "~/services/public/vessels", "getPublicVessels");
  const services = one(
    composition,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(composition) === "services" &&
      node.type?.getText(composition) === "PublicSsrSnapshotServices",
    "snapshot services"
  );
  assert.ok(ts.isObjectLiteralExpression(services.initializer));
  assert.equal(
    property(composition, services.initializer, "getTerminals").getText(
      composition
    ),
    "getPublicTerminals"
  );
  const getVessels = property(composition, services.initializer, "getVessels");
  assert.ok(ts.isArrowFunction(getVessels));
  const source = `
    ${variable(objects, "entries")}
    ${variable(publicVessels, "getPublicVessels")}
    ${variable(publicVessels, "getPublicVesselSnapshot")}
    const composed = ${getVessels.getText(composition)};
    return composed();
  `;
  const compiled = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  assert.equal(compiled.diagnostics?.length ?? 0, 0);
  const values = {};
  const models = {};
  const reads = [];
  // numeric object keys enumerate before insertion-ordered ordinary keys
  for (const id of ["B", "20", "2", "01"]) {
    values[id] = { id, name: `Name ${id}`, speed: 17 };
    models[id] = {
      statusUpdatedAt: 1775000000000,
      // retain actual service serialization and property order
      serialize: () => {
        reads.push(id);
        return values[id];
      },
    };
  }
  let readCount = 0;
  const result = await compileFunction(compiled.outputText, [
    "Vessel",
    "exports",
  ])(
    {
      // prohibit model I/O and return only the supplied in-memory collection
      getAll: async () => {
        readCount += 1;
        return models;
      },
    },
    {}
  );
  assert.equal(readCount, 1);
  assert.deepEqual(reads, ["2", "20", "B", "01"]);
  assert.deepEqual(Object.keys(result), reads);
  assert.deepEqual(result, values);
  // the actual composition spreads model values into detached public records
  for (const id of reads) assert.notEqual(result[id], values[id]);
  process.stdout.write("SSR public terminal/vessel composition verified\n");
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
