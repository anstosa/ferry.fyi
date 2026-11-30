"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const CASES = [
  "normal",
  "empty-error-unicode",
  "ordering",
  "empty",
  "nonfinite",
  "private-key",
  "proto-key",
  "negative-zero",
];

// format compiler diagnostics without importing the application
function diagnostics(filename, values) {
  return ts.formatDiagnosticsWithColorAndContext(values, {
    getCanonicalFileName: (value) => value,
    getCurrentDirectory: () => "/fixture",
    getNewLine: () => "\n",
  });
}

// compile selected local declarations without executing their source module
function compileDeclarations(filename, names, exports, parameters = {}) {
  const source = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    source,
    ts.ScriptTarget.ES2022,
    true
  );
  const selected = parsed.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some((declaration) =>
        names.includes(declaration.name.getText(parsed))
      )
  );
  // every reviewed declaration must remain unique and local
  for (const name of names) {
    const matches = selected.filter((statement) =>
      statement.declarationList.declarations.some(
        (declaration) => declaration.name.getText(parsed) === name
      )
    );
    assert.equal(matches.length, 1, `${name} boundary drifted`);
  }
  const exact = selected
    .map((statement) => statement.getText(parsed))
    .join("\n");
  const result = ts.transpileModule(
    `${exact}\nmodule.exports = { ${exports.join(", ")} };`,
    {
      fileName: filename,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // reject syntax drift instead of changing the oracle surface
  if (result.diagnostics?.length) {
    throw new Error(diagnostics(filename, result.diagnostics));
  }
  const moduleRecord = { exports: {} };
  const parameterNames = Object.keys(parameters);
  compileFunction(
    result.outputText,
    ["module", "exports", "require", ...parameterNames],
    { filename }
  )(
    moduleRecord,
    moduleRecord.exports,
    (name) => assert.fail(`closed projection imported dependency: ${name}`),
    ...Object.values(parameters)
  );
  return moduleRecord.exports;
}

// read the exact forbidden-key tuple without executing shared contract code
function forbiddenKeys() {
  const filename = "/fixture/ssr.ts";
  const source = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    source,
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = parsed.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations])
    .filter(
      (declaration) =>
        declaration.name.getText(parsed) === "PUBLIC_SSR_FORBIDDEN_KEYS"
    );
  assert.equal(declarations.length, 1, "forbidden-key boundary drifted");
  const initializer = declarations[0].initializer;
  assert(ts.isAsExpression(initializer), "forbidden keys lost as-const shape");
  assert(
    ts.isArrayLiteralExpression(initializer.expression),
    "forbidden keys lost tuple shape"
  );
  return initializer.expression.elements.map((element) => {
    assert(ts.isStringLiteral(element), "forbidden key stopped being literal");
    return element.text;
  });
}

const { cameraFrames: projectCameraFrames } = compileDeclarations(
  "/fixture/publicSnapshot.ts",
  ["cameraFrames"],
  ["cameraFrames"]
);
const PUBLIC_SSR_FORBIDDEN_KEYS = forbiddenKeys();
const { cameraFrames: validateCameraFrames, scanForbidden } =
  compileDeclarations(
    "/fixture/ssrValidation.ts",
    [
      "hasOwn",
      "object",
      "finite",
      "string",
      "nullable",
      "oneOf",
      "exact",
      "fields",
      "scanForbidden",
      "map",
      "cameraFrames",
    ],
    ["cameraFrames", "scanForbidden"],
    { PUBLIC_SSR_FORBIDDEN_KEYS }
  );

// construct one canonical private frame row
function frame(cameraId, error, frameToken, frameUpdatedAt) {
  return {
    cameraId,
    checkedAt: 1_775_000_000,
    error,
    frameToken,
    frameUpdatedAt,
    imageUrl: `https://ferry.fyi/${cameraId}.jpg`,
    isStale: false,
  };
}

// construct one source envelope from raw insertion-order entries
function fixture(name) {
  let entries = [];
  let sourceUpdatedAt = null;
  // select one closed parity case
  if (name === "normal") {
    entries = [
      ["available", frame("available", null, "token", 1_774_999_999)],
      ["unavailable", frame("unavailable", "private failure", null, null)],
    ];
    sourceUpdatedAt = 1_774_999_999;
  } else if (name === "empty-error-unicode") {
    const value = frame("cam-雪", "", "", null);
    value.imageUrl = 'https://ferry.fyi/雪"camera.jpg';
    value.isStale = true;
    entries = [["cam-雪", value]];
  } else if (name === "ordering") {
    entries = [
      "tail",
      "10",
      "2",
      "01",
      "4294967294",
      "0",
      "4294967295",
      "雪",
    ].map((key) => [key, frame(key, null, null, null)]);
    sourceUpdatedAt = 1;
  } else if (name === "nonfinite") {
    const value = frame("invalid", null, null, Number.POSITIVE_INFINITY);
    value.checkedAt = Number.NaN;
    entries = [["invalid", value]];
    sourceUpdatedAt = Number.NEGATIVE_INFINITY;
  } else if (name === "private-key") {
    entries = [["error", frame("error-key", null, null, null)]];
  } else if (name === "proto-key") {
    entries = [["__proto__", frame("proto", null, null, null)]];
  } else if (name === "negative-zero") {
    const value = frame("zero", null, "", -0);
    value.checkedAt = -0;
    entries = [["zero", value]];
    sourceUpdatedAt = -0;
  } else {
    assert.equal(name, "empty", `unknown fixture ${name}`);
  }
  return { frames: Object.fromEntries(entries), sourceUpdatedAt };
}

// encode one observation using exact runtime JSON bytes
function observe(name) {
  const projected = projectCameraFrames(fixture(name));
  const valid = validateCameraFrames(projected);
  let forbidden = false;
  // the public field validator and outer forbidden scan are distinct boundaries
  try {
    scanForbidden(projected);
  } catch {
    forbidden = true;
  }
  return [
    name,
    String(valid),
    String(forbidden),
    valid && !forbidden
      ? Buffer.from(JSON.stringify(projected), "utf8").toString("hex")
      : "rejected",
  ].join("\t");
}

// emit either the closed input list or exact observations
if (process.argv[2] === "--inputs") {
  process.stdout.write(`${CASES.join("\n")}\n`);
} else {
  assert.equal(process.argv[2], "--observe");
  process.stdout.write(`${CASES.map(observe).join("\n")}\n`);
}
