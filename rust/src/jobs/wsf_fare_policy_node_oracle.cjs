"use strict";

const fs = require("node:fs");
const process = require("node:process");
const ts = require("typescript");
const vm = require("node:vm");

const sourcePath = "shared/lib/fareCollectionPolicy.ts";
const raw = fs.readFileSync(sourcePath, "utf8");
const parsed = ts.createSourceFile(
  sourcePath,
  raw,
  ts.ScriptTarget.Latest,
  true,
  ts.ScriptKind.TS
);
const exported = new Set();

// bind the oracle to actual exported declaration names
for (const statement of parsed.statements) {
  const isExported = statement.modifiers?.some(
    (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
  );
  // only exported variable statements own this policy behavior and data
  if (isExported && ts.isVariableStatement(statement)) {
    for (const declaration of statement.declarationList.declarations) {
      // destructuring would be unsupported source drift
      if (ts.isIdentifier(declaration.name)) {
        exported.add(declaration.name.text);
      }
    }
  }
}

// reject owner drift before executing actual source
for (const name of [
  "MAX_POLICY_REVIEW_AGE_DAYS",
  "FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION",
  "FARE_POLICY_REVIEWED_AT",
  "FARE_COLLECTION_POLICY",
  "validateFareCollectionPolicy",
]) {
  if (!exported.has(name)) {
    throw new Error(`fare policy owner drifted: ${name}`);
  }
}

const transpiled = ts.transpileModule(raw, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  fileName: sourcePath,
  reportDiagnostics: true,
});

// reject syntax diagnostics before source execution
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
vm.runInNewContext(
  transpiled.outputText,
  { exports: moduleRecord.exports, module: moduleRecord },
  { filename: sourcePath }
);
const source = moduleRecord.exports;

// return the actual validation message or a stable success token
const outcome = (result) => (result.ok ? "ok" : result.errors[0]);

// execute all policy vectors in stable order
const main = () => {
  const entries = source.FARE_COLLECTION_POLICY;
  const reviewed = Date.parse(source.FARE_POLICY_REVIEWED_AT);
  const maxAge = source.MAX_POLICY_REVIEW_AGE_DAYS * 86_400_000;
  const validate = (policyEntries, departing, arriving, generation, now) =>
    source.validateFareCollectionPolicy(
      policyEntries,
      departing,
      arriving,
      generation,
      new Date(now)
    );
  const collectedCount = entries.filter((entry) => entry.fareCollected).length;
  const noFareCount = entries.filter((entry) => !entry.fareCollected).length;
  const first = entries[0];
  const last = entries.at(-1);
  const output = [
    `table\tcount=${entries.length}\tcollected=${collectedCount}\tnofare=${noFareCount}\tfirst=${first.departingTerminalId}:${first.arrivingTerminalId}\tlast=${last.departingTerminalId}:${last.arrivingTerminalId}`,
  ];

  output.push(
    `generation\treviewed=${outcome(
      validate(
        entries,
        "16",
        "21",
        source.FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION,
        reviewed
      )
    )}\tchanged=${outcome(
      validate(entries, "16", "21", "generation-2", reviewed)
    )}\tempty=${outcome(validate(entries, "16", "21", "", reviewed))}`
  );
  output.push(
    `age\tboundary=${outcome(
      validate(entries, "16", "21", "generation", reviewed + maxAge)
    )}\told=${outcome(
      validate(entries, "16", "21", "generation", reviewed + maxAge + 1)
    )}\tfuture=${outcome(
      validate(entries, "16", "21", "generation", reviewed - 1)
    )}`
  );

  const forward = validate(entries, "16", "21", "generation", reviewed).value;
  const reverse = validate(entries, "21", "16", "generation", reviewed).value;
  output.push(
    `direction\tforward=${forward.fareCollected}:${forward.policyVersion}:${forward.roundTrip}\treverse=${reverse.fareCollected}:${reverse.policyVersion}:${reverse.roundTrip}`
  );

  const duplicate = entries.find(
    (entry) =>
      entry.departingTerminalId === "16" && entry.arrivingTerminalId === "21"
  );
  output.push(
    `lookup\tmissing=${outcome(
      validate(entries, "999", "998", "generation", reviewed)
    )}\tduplicate=${outcome(
      validate([duplicate, duplicate], "16", "21", "generation", reviewed)
    )}`
  );

  const noFare = entries.find(
    (entry) =>
      entry.departingTerminalId === "21" && entry.arrivingTerminalId === "16"
  );
  const validNoFare = validate(
    [noFare],
    "21",
    "16",
    "generation",
    reviewed
  ).value;
  const malformed = { ...noFare, noFareMessage: undefined };
  output.push(
    `nofare\tmessage=${validNoFare.noFareMessage}\tsource=${validNoFare.noFareSourceUrl}\tmalformed=${outcome(
      validate([malformed], "21", "16", "generation", reviewed)
    )}`
  );
  output.push(
    `dates\taudited=${reviewed}\tleap=${Date.parse(
      "2024-02-29T00:00:00.000Z"
    )}\tinvalid=${Number.isNaN(Date.parse("not-a-date")) ? "invalid" : "valid"}`
  );
  process.stdout.write(`${output.join("\n")}\n`);
};

main();
