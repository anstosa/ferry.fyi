"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const ts = require("typescript");

const OBSERVED_MILLIS = 1_775_000_000_000;
const MAX_SECONDS = 8_640_000_000_000;
const CASES = [
  "normal",
  "empty",
  "empty-finite",
  "negative-sub-ms",
  "negative-fraction",
  "positive-fraction",
  "near-second",
  "max-date",
  "min-date",
  "above-max-date",
  "below-min-date",
  "nonfinite",
  "forbidden-key",
  "ordering-unicode",
];

// format compiler diagnostics without importing the application
function diagnostics(filename, values) {
  return ts.formatDiagnosticsWithColorAndContext(values, {
    getCanonicalFileName: (value) => value,
    getCurrentDirectory: () => "/fixture",
    getNewLine: () => "\n",
  });
}

// compile reviewed source text without executing its application module
function compileSource(filename, source, exports, parameters = {}) {
  const result = ts.transpileModule(
    `${source}\nmodule.exports = { ${exports.join(", ")} };`,
    {
      fileName: filename,
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  // reject syntax drift rather than changing the oracle surface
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
    (name) => assert.fail(`closed source imported dependency: ${name}`),
    ...Object.values(parameters)
  );
  return moduleRecord.exports;
}

// collect every AST node satisfying one exact reviewed predicate
function collect(root, predicate) {
  const matches = [];
  // visit the complete lexical tree because source helpers are loader-local
  function visit(node) {
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// locate one variable initializer by name and an exact structural predicate
function initializer(parsed, name, predicate = () => true) {
  const matches = collect(
    parsed,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(parsed) === name &&
      node.initializer &&
      predicate(node.initializer)
  );
  assert.equal(matches.length, 1, `${name} source boundary drifted`);
  return matches[0].initializer.getText(parsed);
}

// compile the exact projector, ISO converter and camera source branch
function sourceProjector() {
  const filename = "/fixture/publicSnapshot.ts";
  const text = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    text,
    ts.ScriptTarget.ES2022,
    true
  );
  const iso = initializer(parsed, "iso", ts.isArrowFunction);
  const cameraFrames = initializer(parsed, "cameraFrames", ts.isArrowFunction);
  const source = initializer(
    parsed,
    "source",
    (node) => ts.isArrowFunction(node) && node.parameters.length === 3
  );
  const empty = initializer(
    parsed,
    "empty",
    (node) => ts.isArrowFunction(node) && node.parameters.length === 1
  );
  const assignments = collect(
    parsed,
    (node) =>
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.EqualsToken &&
      node.left.getText(parsed) === "sources.cameraFrames"
  );
  assert.equal(assignments.length, 1, "camera source selection drifted");
  const selection = assignments[0].right.getText(parsed);
  const compiled = `
    const iso = ${iso};
    const cameraFrames = ${cameraFrames};
    const projectCameraFramesSource = (frames, observedAt) => {
      const source = ${source};
      const empty = ${empty};
      const framePayload = cameraFrames(frames);
      const sources = {};
      sources.cameraFrames = ${selection};
      return sources.cameraFrames;
    };
  `;
  return compileSource(filename, compiled, ["projectCameraFramesSource"], {
    DateTime,
    PUBLIC_SSR_EMPTY_DATA: {
      cameraFrames: { frames: {}, sourceUpdatedAt: null },
    },
  }).projectCameraFramesSource;
}

// compile selected validator declarations without importing their module
function validators() {
  const filename = "/fixture/ssrValidation.ts";
  const source = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    source,
    ts.ScriptTarget.ES2022,
    true
  );
  const names = [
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
  ];
  const statements = parsed.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some((declaration) =>
        names.includes(declaration.name.getText(parsed))
      )
  );
  // every reviewed validator declaration must remain unique and local
  for (const name of names) {
    const matches = statements.filter((statement) =>
      statement.declarationList.declarations.some(
        (declaration) => declaration.name.getText(parsed) === name
      )
    );
    assert.equal(matches.length, 1, `${name} validator drifted`);
  }
  const exact = statements
    .map((statement) => statement.getText(parsed))
    .join("\n");
  return compileSource(filename, exact, ["cameraFrames", "scanForbidden"], {
    PUBLIC_SSR_FORBIDDEN_KEYS: forbiddenKeys(),
  });
}

// read the exact forbidden tuple without executing shared contract code
function forbiddenKeys() {
  const filename = "/fixture/ssr.ts";
  const source = fs.readFileSync(filename, "utf8");
  const parsed = ts.createSourceFile(
    filename,
    source,
    ts.ScriptTarget.ES2022,
    true
  );
  const matches = collect(
    parsed,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(parsed) === "PUBLIC_SSR_FORBIDDEN_KEYS"
  );
  assert.equal(matches.length, 1, "forbidden-key boundary drifted");
  const initializer = matches[0].initializer;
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

const projectSource = sourceProjector();
const { cameraFrames: validateCameraFrames, scanForbidden } = validators();
const observedAt = new Date(OBSERVED_MILLIS).toISOString();

// construct one canonical private frame row
function frame(cameraId, error = null) {
  return {
    cameraId,
    checkedAt: 1_775_000_000,
    error,
    frameToken: null,
    frameUpdatedAt: null,
    imageUrl: `https://ferry.fyi/${cameraId}.jpg`,
    isStale: false,
  };
}

// construct one closed source-envelope fixture
function fixture(name) {
  let frames = {};
  let sourceUpdatedAt = null;
  // select the source timestamp and map shape under test
  if (name === "normal") {
    frames = {
      available: frame("available"),
      unavailable: frame("unavailable", "private failure"),
    };
    sourceUpdatedAt = 1_774_999_999;
  } else if (name === "empty-finite") {
    sourceUpdatedAt = 1.2345;
  } else if (name === "negative-sub-ms") {
    sourceUpdatedAt = -0.0009;
  } else if (name === "negative-fraction") {
    sourceUpdatedAt = -0.0019;
  } else if (name === "positive-fraction") {
    sourceUpdatedAt = 0.0019;
  } else if (name === "near-second") {
    sourceUpdatedAt = 0.99999;
  } else if (name === "max-date") {
    sourceUpdatedAt = MAX_SECONDS;
  } else if (name === "min-date") {
    sourceUpdatedAt = -MAX_SECONDS;
  } else if (name === "above-max-date") {
    sourceUpdatedAt = MAX_SECONDS + 1;
  } else if (name === "below-min-date") {
    sourceUpdatedAt = -MAX_SECONDS - 1;
  } else if (name === "nonfinite") {
    sourceUpdatedAt = Number.POSITIVE_INFINITY;
  } else if (name === "forbidden-key") {
    frames = { error: frame("public-id") };
  } else if (name === "ordering-unicode") {
    frames = Object.fromEntries(
      ["tail", "10", "2", "雪"].map((key) => [key, frame(key)])
    );
  } else {
    assert.equal(name, "empty", `unknown fixture ${name}`);
  }
  return { frames, sourceUpdatedAt };
}

// observe exact source bytes after current payload and privacy admission
function observe(name) {
  const source = projectSource(fixture(name), observedAt);
  const valid = validateCameraFrames(source.value);
  let forbidden = false;
  // retain the existing outer forbidden scan as the privacy authority
  try {
    scanForbidden(source);
  } catch {
    forbidden = true;
  }
  const payload =
    valid && !forbidden
      ? Buffer.from(JSON.stringify(source), "utf8").toString("hex")
      : "rejected";
  return `${name}\t${payload}`;
}

// emit either the closed input list or exact observations
if (process.argv[2] === "--inputs") {
  process.stdout.write(`${CASES.join("\n")}\n`);
} else {
  assert.equal(process.argv[2], "--observe");
  process.stdout.write(`${CASES.map(observe).join("\n")}\n`);
}
