#!/usr/bin/env node
"use strict";

const crypto = require("node:crypto");
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const ts = require("typescript");
const vm = require("node:vm");

const root = path.resolve(__dirname, "../../..");
const defaultSource = path.join(root, "shared/lib/fareCollectionPolicy.ts");
const defaultOutput = path.join(
  root,
  "rust/src/jobs/wsf_fare_policy_generated.rs"
);
const rustfmt = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustfmt";
const requiredExports = [
  "MAX_POLICY_REVIEW_AGE_DAYS",
  "FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION",
  "FARE_POLICY_REVIEWED_AT",
  "FARE_POLICY_REVIEWED_BY",
  "FARE_COLLECTION_POLICY",
  "validateFareCollectionPolicy",
];
const requiredFields = [
  "arrivingTerminalId",
  "departingTerminalId",
  "fareCollected",
  "policyVersion",
  "reviewedAt",
  "reviewedBy",
  "reviewedForCacheFlushGeneration",
  "roundTrip",
  "sourceUrl",
];
const optionalFields = ["noFareMessage", "noFareSourceUrl"];

// report one stable generator failure
class FarePolicyGenerationError extends Error {
  // retain a distinct failure name for checker diagnostics
  constructor(message) {
    super(message);
    this.name = "FarePolicyGenerationError";
  }
}

// hash the exact canonical source bytes
const sha256 = (value) =>
  crypto.createHash("sha256").update(value).digest("hex");

// require a plain source object
const plainObject = (value, label) => {
  // arrays, null and primitives cannot represent a policy row
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new FarePolicyGenerationError(`${label}: expected object`);
  }
  return value;
};

// require one exact closed field set with documented optionals
const exactFields = (value, label) => {
  const actual = Object.keys(plainObject(value, label)).sort();
  const allowed = [...requiredFields, ...optionalFields].sort();
  const missing = requiredFields.filter((field) => !actual.includes(field));
  const unknown = actual.filter((field) => !allowed.includes(field));
  // reject source-shape drift before emitting Rust
  if (missing.length > 0 || unknown.length > 0) {
    throw new FarePolicyGenerationError(
      `${label}: missing [${missing.join(", ")}], unknown [${unknown.join(", ")}]`
    );
  }
};

// require one well-formed JavaScript string
const stringValue = (value, label) => {
  // retain exact string identity without coercion
  if (typeof value !== "string" || !value.isWellFormed()) {
    throw new FarePolicyGenerationError(
      `${label}: expected well-formed string`
    );
  }
  return value;
};

// require one source boolean
const booleanValue = (value, label) => {
  // fail closed on truthy nonboolean values
  if (typeof value !== "boolean") {
    throw new FarePolicyGenerationError(`${label}: expected boolean`);
  }
  return value;
};

// require one nullable source string
const nullableString = (value, label) => {
  // preserve the source's explicit null metadata
  if (value === null) {
    return null;
  }
  return stringValue(value, label);
};

// require one optional source string
const optionalString = (value, label) => {
  // preserve absence rather than inventing an empty string
  if (value === undefined) {
    return undefined;
  }
  return stringValue(value, label);
};

// escape one well-formed JavaScript string as a Rust string literal
const rustString = (value) => {
  let output = '"';
  // emit each Unicode scalar without JSON surrogate escapes
  for (const character of value) {
    const code = character.codePointAt(0);
    switch (character) {
      case '"':
        output += '\\"';
        break;
      case "\\":
        output += "\\\\";
        break;
      case "\n":
        output += "\\n";
        break;
      case "\r":
        output += "\\r";
        break;
      case "\t":
        output += "\\t";
        break;
      default:
        // escape only control scalars rejected inside ordinary Rust strings
        if (code < 0x20 || code === 0x7f) {
          output += `\\u{${code.toString(16)}}`;
        } else {
          output += character;
        }
    }
  }
  return `${output}"`;
};

// render one optional borrowed Rust string
const rustOption = (value) =>
  value === undefined || value === null ? "None" : `Some(${rustString(value)})`;

// normalize generated Rust through the pinned repository formatter
const formatRust = (source) => {
  const result = spawnSync(
    process.env.RUSTFMT ?? rustfmt,
    ["--edition", "2024", "--emit", "stdout"],
    { encoding: "utf8", input: source, maxBuffer: 1024 * 1024 }
  );
  // retain formatter startup failures as generator errors
  if (result.error) {
    throw new FarePolicyGenerationError(
      `rustfmt failed: ${result.error.message}`
    );
  }
  // invalid generated syntax must never reach the reviewed artifact
  if (result.status !== 0) {
    throw new FarePolicyGenerationError(
      `rustfmt rejected fare policy: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
};

// compile and execute only the actual pure policy module
const loadPolicy = (sourcePath) => {
  const options = {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const program = ts.createProgram([sourcePath], options);
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // reject compiler-invalid canonical policy input
  if (diagnostics.length > 0) {
    throw new FarePolicyGenerationError(
      diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  // require the exact requested compiler root
  if (!sourceFile) {
    throw new FarePolicyGenerationError(
      "compiler did not load fare policy source"
    );
  }
  const checker = program.getTypeChecker();
  const moduleSymbol = checker.getSymbolAtLocation(sourceFile);
  // exports must remain compiler-visible rather than inferred from text
  if (!moduleSymbol) {
    throw new FarePolicyGenerationError("fare policy source is not a module");
  }
  const exports = new Set(
    checker.getExportsOfModule(moduleSymbol).map((symbol) => symbol.getName())
  );
  // bind generation to every canonical behavior/data export
  for (const name of requiredExports) {
    if (!exports.has(name)) {
      throw new FarePolicyGenerationError(`missing policy export: ${name}`);
    }
  }

  const raw = fs.readFileSync(sourcePath, "utf8");
  const transpiled = ts.transpileModule(raw, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: sourcePath,
    reportDiagnostics: true,
  });
  // reject any isolated transpilation diagnostic before execution
  if (transpiled.diagnostics?.length) {
    throw new FarePolicyGenerationError(
      ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
        getCanonicalFileName: (fileName) => fileName,
        getCurrentDirectory: () => root,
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
  return { policy: moduleRecord.exports, raw };
};

// validate one executed policy row without changing its values or order
const policyEntry = (value, index) => {
  const label = `FARE_COLLECTION_POLICY[${index}]`;
  exactFields(value, label);
  const reviewedAt = stringValue(value.reviewedAt, `${label}.reviewedAt`);
  const reviewedDate = new Date(reviewedAt);
  // generated rows are limited to the canonical audited toISOString form
  if (
    !Number.isFinite(reviewedDate.getTime()) ||
    reviewedDate.toISOString() !== reviewedAt
  ) {
    throw new FarePolicyGenerationError(
      `${label}.reviewedAt: expected canonical JavaScript toISOString`
    );
  }
  return {
    arrivingTerminalId: stringValue(
      value.arrivingTerminalId,
      `${label}.arrivingTerminalId`
    ),
    departingTerminalId: stringValue(
      value.departingTerminalId,
      `${label}.departingTerminalId`
    ),
    fareCollected: booleanValue(value.fareCollected, `${label}.fareCollected`),
    noFareMessage: optionalString(
      value.noFareMessage,
      `${label}.noFareMessage`
    ),
    noFareSourceUrl: optionalString(
      value.noFareSourceUrl,
      `${label}.noFareSourceUrl`
    ),
    policyVersion: stringValue(value.policyVersion, `${label}.policyVersion`),
    reviewedAt,
    reviewedBy: stringValue(value.reviewedBy, `${label}.reviewedBy`),
    reviewedForCacheFlushGeneration: nullableString(
      value.reviewedForCacheFlushGeneration,
      `${label}.reviewedForCacheFlushGeneration`
    ),
    roundTrip: booleanValue(value.roundTrip, `${label}.roundTrip`),
    sourceUrl: stringValue(value.sourceUrl, `${label}.sourceUrl`),
  };
};

// generate reviewed Rust data from the executed TypeScript policy table
const generateWsfFarePolicy = (sourcePath = defaultSource) => {
  const { policy, raw } = loadPolicy(sourcePath);
  // preserve the current source integer without numeric coercion
  if (
    !Number.isSafeInteger(policy.MAX_POLICY_REVIEW_AGE_DAYS) ||
    policy.MAX_POLICY_REVIEW_AGE_DAYS < 0
  ) {
    throw new FarePolicyGenerationError(
      "MAX_POLICY_REVIEW_AGE_DAYS: expected nonnegative safe integer"
    );
  }
  // the generated table must come from the executed exported source array
  if (!Array.isArray(policy.FARE_COLLECTION_POLICY)) {
    throw new FarePolicyGenerationError(
      "FARE_COLLECTION_POLICY: expected array"
    );
  }
  const entries = policy.FARE_COLLECTION_POLICY.map(policyEntry);
  const lines = [
    "// @generated by wsf_fare_policy_generator.cjs; do not edit.",
    "",
    "use super::WsfFarePolicyEntry;",
    "",
    `pub const WSF_FARE_POLICY_SOURCE_SHA256: &str = ${rustString(sha256(raw))};`,
    "/// Retained for generated-contract compatibility; policy does not expire by age.",
    `pub const MAX_POLICY_REVIEW_AGE_DAYS: i64 = ${policy.MAX_POLICY_REVIEW_AGE_DAYS};`,
    `pub const FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION: &str = ${rustString(
      stringValue(
        policy.FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION,
        "FARE_POLICY_REVIEWED_CACHE_FLUSH_GENERATION"
      )
    )};`,
    `pub const FARE_POLICY_REVIEWED_AT: &str = ${rustString(
      stringValue(policy.FARE_POLICY_REVIEWED_AT, "FARE_POLICY_REVIEWED_AT")
    )};`,
    `pub const FARE_POLICY_REVIEWED_BY: &str = ${rustString(
      stringValue(policy.FARE_POLICY_REVIEWED_BY, "FARE_POLICY_REVIEWED_BY")
    )};`,
    "",
    `pub const FARE_COLLECTION_POLICY: [WsfFarePolicyEntry<'static>; ${entries.length}] = [`,
  ];
  // emit every executed policy row in its actual source order
  for (const entry of entries) {
    lines.push(
      "    WsfFarePolicyEntry {",
      `        arriving_terminal_id: ${rustString(entry.arrivingTerminalId)},`,
      `        departing_terminal_id: ${rustString(entry.departingTerminalId)},`,
      `        fare_collected: ${entry.fareCollected},`,
      `        no_fare_message: ${rustOption(entry.noFareMessage)},`,
      `        no_fare_source_url: ${rustOption(entry.noFareSourceUrl)},`,
      `        policy_version: ${rustString(entry.policyVersion)},`,
      `        reviewed_at: ${rustString(entry.reviewedAt)},`,
      `        reviewed_by: ${rustString(entry.reviewedBy)},`,
      `        reviewed_for_cache_flush_generation: ${rustOption(
        entry.reviewedForCacheFlushGeneration
      )},`,
      `        round_trip: ${entry.roundTrip},`,
      `        source_url: ${rustString(entry.sourceUrl)},`,
      "    },"
    );
  }
  lines.push("];", "");
  return formatRust(lines.join("\n"));
};

// compare or write the canonical generated artifact
const main = () => {
  const args = process.argv.slice(2);
  const mode = args[0] ?? "--check";
  // reject ambiguous or unsupported mutation modes
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new FarePolicyGenerationError(
      "usage: wsf_fare_policy_generator.cjs [--check|--stdout|--write]"
    );
  }
  const generated = generateWsfFarePolicy();
  // stdout mode supports review without repository mutation
  if (mode === "--stdout") {
    process.stdout.write(generated);
    return;
  }
  // check mode never mutates the repository
  if (mode === "--check") {
    const current = fs.readFileSync(defaultOutput, "utf8");
    // stale generated data is a hard validation failure
    if (current !== generated) {
      throw new FarePolicyGenerationError(
        "wsf_fare_policy_generated.rs is stale"
      );
    }
    return;
  }
  const temporary = `${defaultOutput}.${process.pid}.tmp`;
  fs.writeFileSync(temporary, generated, { flag: "wx" });
  fs.renameSync(temporary, defaultOutput);
};

module.exports = { FarePolicyGenerationError, generateWsfFarePolicy };

// execute only when invoked as the generator command
if (require.main === module) {
  try {
    main();
  } catch (error) {
    process.stderr.write(`${error.stack ?? error}\n`);
    process.exitCode = 1;
  }
}
