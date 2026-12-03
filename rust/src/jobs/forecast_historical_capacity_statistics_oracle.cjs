"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const forecastSource = fs.readFileSync("server/lib/forecast.ts", "utf8");
const mathSource = fs.readFileSync("shared/lib/math.ts", "utf8");
const forecastFile = ts.createSourceFile(
  "forecast.ts",
  forecastSource,
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
);
const mathFile = ts.createSourceFile(
  "math.ts",
  mathSource,
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
);

// extract one exact top-level variable declaration by name
const declarationSource = (sourceFile, name) => {
  const matches = sourceFile.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (declaration) => ts.isIdentifier(declaration.name) && declaration.name.text === name
      )
  );
  // ambiguous or missing declarations invalidate the oracle boundary
  if (matches.length !== 1) {
    throw new Error(`historical capacity declaration drifted: ${name}`);
  }
  return matches[0].getText(sourceFile).replace(/^export\s+/u, "");
};

const source = [
  declarationSource(mathFile, "constrain"),
  declarationSource(mathFile, "round"),
  declarationSource(forecastFile, "weightedMean"),
  declarationSource(forecastFile, "weightedQuantile"),
  declarationSource(forecastFile, "normalizeHistoricalSample"),
  declarationSource(forecastFile, "getWeightedShare"),
  declarationSource(forecastFile, "getRouteClass"),
  "module.exports = { weightedMean, weightedQuantile, normalizeHistoricalSample, getWeightedShare, getRouteClass };",
].join("\n");
const transpiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// reject syntax diagnostics instead of testing a partial extraction
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

const moduleRecord = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  module: moduleRecord,
  exports: moduleRecord.exports,
});
const helpers = moduleRecord.exports;

// encode exact binary64 outputs while normalizing NaN payloads
const numberToken = (value) => {
  // JavaScript does not expose a contractual NaN payload
  if (Number.isNaN(value)) {
    return "nan";
  }
  const bytes = new ArrayBuffer(8);
  const view = new DataView(bytes);
  view.setFloat64(0, value, false);
  return `x${view.getBigUint64(0, false).toString(16).padStart(16, "0")}`;
};

// build one minimal historical sample with canonical crossing fields
const historicalSample = ({
  driveUpCapacity,
  hasReservations = false,
  reservableCapacity,
  totalCapacity,
  weight,
}) => ({
  crossing: { hasReservations, totalCapacity },
  driveUpCapacity,
  reservableCapacity,
  weight,
});

// encode one complete normalized sample in field order
const normalizedToken = (sample) =>
  [
    `drive=${numberToken(sample.driveUpCapacity)}`,
    `has=${Number(sample.hasReservations)}`,
    `reserve=${numberToken(sample.reservableCapacity)}`,
    `weight=${numberToken(sample.weight)}`,
  ].join(";");

// construct normalized inputs for weighted share and route classification
const normalized = (hasReservations, weight) => ({
  driveUpCapacity: 0,
  hasReservations,
  reservableCapacity: 0,
  weight,
});

// execute every supported differential case in declaration order
const buildSupportedLines = () => {
  const normalizeCases = [
    ["normal", historicalSample({ driveUpCapacity: 20, hasReservations: true, reservableCapacity: 30, totalCapacity: 100, weight: 2 }), 80],
    ["null-reserve", historicalSample({ driveUpCapacity: 20, reservableCapacity: null, totalCapacity: 100, weight: -0 }), 80],
    ["zero-denominator", historicalSample({ driveUpCapacity: -0, reservableCapacity: null, totalCapacity: 100, weight: 1 }), 80],
    ["nan-drive", historicalSample({ driveUpCapacity: Number.NaN, reservableCapacity: 5, totalCapacity: 100, weight: 1 }), 80],
    ["half-round", historicalSample({ driveUpCapacity: 5, reservableCapacity: 5, totalCapacity: 100, weight: 1 }), 95],
    ["negative-half", historicalSample({ driveUpCapacity: 0, reservableCapacity: 1, totalCapacity: 0, weight: 1 }), -0.5],
  ];
  const meanCases = [
    ["empty", []],
    ["normal", [{ value: 2, weight: 1 }, { value: 4, weight: 3 }]],
    ["order-a", [{ value: 1e16, weight: 1 }, { value: 1, weight: 1 }, { value: -1e16, weight: 1 }]],
    ["order-b", [{ value: 1e16, weight: 1 }, { value: -1e16, weight: 1 }, { value: 1, weight: 1 }]],
    ["zero-denominator", [{ value: 2, weight: 1 }, { value: 4, weight: -1 }]],
    ["nan-denominator", [{ value: 2, weight: Number.NaN }]],
    ["infinite-denominator", [{ value: 2, weight: Number.POSITIVE_INFINITY }]],
  ];
  const quantileCases = [
    ["empty", [], 0.5],
    ["median", [{ value: 3, weight: 1 }, { value: 1, weight: 1 }, { value: 2, weight: 1 }], 0.5],
    ["inclusive", [{ value: 1, weight: 1 }, { value: 2, weight: 1 }], 0.5],
    ["fallback", [{ value: 1, weight: 1 }, { value: 2, weight: 1 }], 1.5],
    ["negative-zero-first", [{ value: -0, weight: 1 }, { value: 0, weight: 1 }], 0.5],
    ["positive-zero-first", [{ value: 0, weight: 1 }, { value: -0, weight: 1 }], 0.5],
    ["nan-weight", [{ value: 1, weight: 1 }, { value: 2, weight: Number.NaN }, { value: 3, weight: 1 }], 0.5],
    ["nan-quantile", [{ value: 1, weight: 1 }, { value: 2, weight: 1 }], Number.NaN],
    ["infinite-values", [{ value: Number.POSITIVE_INFINITY, weight: 1 }, { value: 2, weight: 1 }, { value: Number.NEGATIVE_INFINITY, weight: 1 }], 0.5],
  ];
  const shareCases = [
    ["empty", []],
    ["quarter", [normalized(true, 1), normalized(false, 3)]],
    ["zero-denominator", [normalized(true, 1), normalized(false, -1)]],
    ["nan-denominator", [normalized(true, Number.NaN)]],
  ];
  const routeCases = [
    ["reservation-threshold", [normalized(true, 1), normalized(false, 3)], 0],
    ["scarce-threshold", [normalized(true, 0), normalized(false, 1)], 0.25],
    ["reservation-priority", [normalized(true, 1), normalized(false, 3)], 1],
    ["standard", [normalized(false, 1)], 0.249999999999],
    ["nan-scarce", [normalized(false, 1)], Number.NaN],
  ];
  const lines = [];
  // normalize every capacity case through the extracted source helper
  for (const [name, sample, target] of normalizeCases) {
    lines.push(`supported/normalize/${name}=${normalizedToken(helpers.normalizeHistoricalSample(sample, target))}`);
  }
  // retain mean accumulation order for every numeric case
  for (const [name, values] of meanCases) {
    lines.push(`supported/mean/${name}=${numberToken(helpers.weightedMean(values))}`);
  }
  // exercise only finite sortable values in the portable quantile domain
  for (const [name, values, quantile] of quantileCases) {
    lines.push(`supported/quantile/${name}=${numberToken(helpers.weightedQuantile(values, quantile))}`);
  }
  // use the reservation predicate shared by route classification
  for (const [name, samples] of shareCases) {
    lines.push(`supported/share/${name}=${numberToken(helpers.getWeightedShare(samples, (sample) => sample.hasReservations))}`);
  }
  // preserve inclusive thresholds and reservation priority
  for (const [name, samples, scarceShare] of routeCases) {
    lines.push(`supported/route/${name}=${helpers.getRouteClass(samples, scarceShare)}`);
  }
  return lines;
};

const supportedLines = buildSupportedLines();
const nanValueObservation = helpers.weightedQuantile(
  [{ value: 2, weight: 1 }, { value: Number.NaN, weight: 1 }, { value: 1, weight: 1 }],
  0.5
);

// pin current V8's NaN observation without declaring it a portable Rust sort domain
if (!Number.isNaN(nanValueObservation)) {
  throw new Error("NaN TypeScript quantile observation drifted");
}
const sourceOnlyLines = [
  "source-only/quantile/nan-value=nan",
];
const lines = [...supportedLines, ...sourceOnlyLines];

// reject accidental loss of any closed numeric or classification case
if (supportedLines.length !== 31 || sourceOnlyLines.length !== 1) {
  throw new Error(`historical capacity fixture count drifted: ${supportedLines.length}/${sourceOnlyLines.length}`);
}

// emit only the protocol when the differential checker requests it
if (process.argv.includes("--emit")) {
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(`forecast historical capacity oracle: ${lines.length} cases passed\n`);
}
