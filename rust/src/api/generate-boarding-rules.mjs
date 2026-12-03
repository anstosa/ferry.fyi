#!/usr/bin/env node

import crypto from "node:crypto";
import { compileFunction } from "node:vm";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

import ts from "typescript";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const DEFAULT_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/data/boardingRules.ts"
);
const DEFAULT_ROUTES = path.join(
  REPOSITORY_ROOT,
  "shared/data/route-terminal-ids.json"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/api/generated_boarding_rules.rs"
);
const EXPECTED_EXPORTS = [
  "BOARDING_CUTOFF_SECONDS",
  "BoardingRule",
  "getBoardingRule",
  "isRecommendationDirection",
];
const MODES = ["bicycle", "drive", "transit", "walk"];

// report one grounded canonical-source error
class BoardingRuleGenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "BoardingRuleGenerationError";
  }
}

// hash exact source bytes
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// encode one trusted string as a rust literal
function rustString(value) {
  return JSON.stringify(value);
}

// load and type-check the two canonical build inputs
function loadCanonicalInputs(
  sourcePath = DEFAULT_SOURCE,
  routesPath = DEFAULT_ROUTES
) {
  const source = fs.readFileSync(sourcePath, "utf8");
  const routeBytes = fs.readFileSync(routesPath, "utf8");
  let routes;
  // reject malformed canonical JSON before TypeScript evaluation
  try {
    routes = JSON.parse(routeBytes);
  } catch (error) {
    throw new BoardingRuleGenerationError(
      `route JSON is invalid: ${error.message}`
    );
  }
  const program = ts.createProgram([sourcePath], {
    allowJs: false,
    baseUrl: REPOSITORY_ROOT,
    ignoreDeprecations: "6.0",
    module: ts.ModuleKind.CommonJS,
    moduleResolution: ts.ModuleResolutionKind.Node10,
    noEmit: true,
    paths: { shared: ["shared/*"], "shared/*": ["shared/*"] },
    resolveJsonModule: true,
    skipLibCheck: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  });
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // fail closed on a compiler-visible source change
  if (diagnostics.length) {
    throw new BoardingRuleGenerationError(
      diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")
    );
  }
  const sourceFile = program.getSourceFile(sourcePath);
  const checker = program.getTypeChecker();
  const moduleSymbol = sourceFile && checker.getSymbolAtLocation(sourceFile);
  // require the exact reviewed public surface
  if (!sourceFile || !moduleSymbol) {
    throw new BoardingRuleGenerationError(
      "boarding rules module is unavailable"
    );
  }
  const exports = checker
    .getExportsOfModule(moduleSymbol)
    .map((symbol) => symbol.name)
    .sort();
  // stop on any unclassified exported rule behavior
  if (exports.join("\n") !== [...EXPECTED_EXPORTS].sort().join("\n")) {
    throw new BoardingRuleGenerationError(
      `expected exports ${EXPECTED_EXPORTS.join(",")}; received ${exports.join(",")}`
    );
  }
  const transpiled = ts.transpileModule(source, {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      resolveJsonModule: true,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: sourcePath,
    reportDiagnostics: true,
  });
  // reject syntax diagnostics from the exact evaluated source
  if (transpiled.diagnostics?.length) {
    throw new BoardingRuleGenerationError(
      transpiled.diagnostics
        .map((diagnostic) =>
          ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n")
        )
        .join("\n")
    );
  }
  const module = { exports: {} };
  // admit only the source's reviewed type-only and JSON imports
  function load(specifier) {
    if (specifier === "shared/contracts/sailingRecommendations") return {};
    if (specifier === "shared/data/route-terminal-ids.json") return routes;
    throw new BoardingRuleGenerationError(`unreviewed import: ${specifier}`);
  }
  compileFunction(
    transpiled.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename: sourcePath }
  )(module.exports, load, module, sourcePath, path.dirname(sourcePath));
  return { module: module.exports, routeBytes, routes, source };
}

// require the canonical route JSON schema consumed by boardingRules.ts
function terminalIds(routes) {
  if (!routes || typeof routes !== "object" || Array.isArray(routes)) {
    throw new BoardingRuleGenerationError("route catalog must be an object");
  }
  const ids = new Set();
  // validate every route before executing its directional policy
  for (const [routeId, route] of Object.entries(routes)) {
    if (
      !route ||
      typeof route !== "object" ||
      Array.isArray(route) ||
      Object.keys(route).join(",") !== "terminalIds" ||
      !Array.isArray(route.terminalIds) ||
      route.terminalIds.length < 2 ||
      route.terminalIds.some(
        (terminalId) => typeof terminalId !== "string" || !terminalId
      )
    ) {
      throw new BoardingRuleGenerationError(`invalid route ${routeId}`);
    }
    // retain every catalog terminal exactly once
    for (const terminalId of route.terminalIds) ids.add(terminalId);
  }
  return [...ids];
}

// observe every finite canonical direction and travel-mode result
function observe(inputs) {
  const ids = terminalIds(inputs.routes);
  const pairs = [];
  let representative = null;
  // exhaust the bounded terminal pair domain
  for (const departureId of ids) {
    for (const arrivalId of ids) {
      const admitted = inputs.module.isRecommendationDirection(
        departureId,
        arrivalId
      );
      // retain only admitted directional pairs
      if (admitted) pairs.push([departureId, arrivalId]);
      // validate every mode against the actual exported rule function
      for (const mode of MODES) {
        const rule = inputs.module.getBoardingRule(
          departureId,
          arrivalId,
          mode
        );
        // rejected directions must not synthesize rule data
        if (!admitted) {
          if (rule !== null) {
            throw new BoardingRuleGenerationError(
              `rejected direction ${departureId}:${arrivalId}:${mode} returned a rule`
            );
          }
          continue;
        }
        if (
          !rule ||
          Object.keys(rule).sort().join(",") !==
            "advisorySeconds,cutoffSeconds,sourceUrl,verifiedAt" ||
          !Number.isFinite(rule.advisorySeconds) ||
          !Number.isFinite(rule.cutoffSeconds) ||
          typeof rule.sourceUrl !== "string" ||
          typeof rule.verifiedAt !== "string"
        ) {
          throw new BoardingRuleGenerationError(
            `invalid rule ${departureId}:${arrivalId}:${mode}`
          );
        }
        const row = { mode, ...rule };
        // require all directions to share the mode-specific published policy
        if (representative === null) {
          representative = new Map();
        }
        const previous = representative.get(mode);
        // compare later directions to the first observed rule
        if (previous && JSON.stringify(previous) !== JSON.stringify(row)) {
          throw new BoardingRuleGenerationError(
            `direction-specific rule requires an explicit generator mapping: ${departureId}:${arrivalId}:${mode}`
          );
        }
        representative.set(mode, row);
      }
    }
  }
  // require a complete rule for every canonical mode
  if (!representative || representative.size !== MODES.length) {
    throw new BoardingRuleGenerationError(
      "no complete boarding rule family found"
    );
  }
  return { pairs, rules: representative };
}

// render a deterministic dependency-free Rust authority
export function generateBoardingRulesSource(options = {}) {
  const inputs = loadCanonicalInputs(options.sourcePath, options.routesPath);
  const observed = observe(inputs);
  const modeArms = MODES.map((mode) => {
    const rule = observed.rules.get(mode);
    const variant = `${mode[0].toUpperCase()}${mode.slice(1)}`;
    return [
      `        TravelMode::${variant} => BoardingRule {`,
      `            advisory_seconds: ${rule.advisorySeconds}.0,`,
      `            cutoff_seconds: ${rule.cutoffSeconds}.0,`,
      `            source_url: ${rustString(rule.sourceUrl)},`,
      `            verified_at: ${rustString(rule.verifiedAt)},`,
      "        },",
    ].join("\n");
  });
  const pairRows = observed.pairs.map(
    ([departureId, arrivalId]) =>
      `    (${rustString(departureId)}, ${rustString(arrivalId)}),`
  );
  return [
    "// @generated by rust/src/api/generate-boarding-rules.mjs; do not edit.",
    "",
    "use super::TravelMode;",
    "",
    "pub const BOARDING_RULES_SOURCE_SHA256: &str =",
    `    ${rustString(sha256(inputs.source))};`,
    "pub const BOARDING_ROUTES_SOURCE_SHA256: &str =",
    `    ${rustString(sha256(inputs.routeBytes))};`,
    "",
    "/// one canonical operator boarding policy for an admitted direction",
    "#[derive(Clone, Copy, Debug, PartialEq)]",
    "pub struct BoardingRule {",
    "    pub advisory_seconds: f64,",
    "    pub cutoff_seconds: f64,",
    "    pub source_url: &'static str,",
    "    pub verified_at: &'static str,",
    "}",
    "",
    "const BOARDING_DIRECTION_PAIRS: &[(&str, &str)] = &[",
    ...pairRows,
    "];",
    "",
    "/// match one exact domestic directional pair from the canonical route catalog",
    "pub fn is_recommendation_direction(departure_id: &str, arrival_id: &str) -> bool {",
    "    BOARDING_DIRECTION_PAIRS.contains(&(departure_id, arrival_id))",
    "}",
    "",
    "/// return the canonical operator rule for one admitted direction and mode",
    "pub fn boarding_rule(",
    "    departure_id: &str,",
    "    arrival_id: &str,",
    "    mode: TravelMode,",
    ") -> Option<BoardingRule> {",
    "    // reject unknown, identical, and international pairs",
    "    if !is_recommendation_direction(departure_id, arrival_id) {",
    "        return None;",
    "    }",
    "    Some(match mode {",
    ...modeArms,
    "    })",
    "}",
    "",
  ].join("\n");
}

// run one explicit generated-artifact action
function main(args) {
  const mode = args[0] ?? "--check";
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode)) {
    throw new BoardingRuleGenerationError(
      "usage: generate-boarding-rules.mjs [--check|--stdout|--write]"
    );
  }
  const source = generateBoardingRulesSource();
  // emit without mutating the repository
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  // fail when the checked-in authority is stale
  if (mode === "--check") {
    if (
      !fs.existsSync(DEFAULT_OUTPUT) ||
      fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== source
    ) {
      throw new BoardingRuleGenerationError(
        "boarding rule output is stale; run generate-boarding-rules.mjs --write"
      );
    }
  } else {
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, DEFAULT_OUTPUT);
  }
  process.stdout.write(
    `Rust boarding rules ${mode === "--check" ? "are current" : "were written"}\n`
  );
}

// keep imports side-effect free for generator tests
if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`generate-boarding-rules: ${error.message}\n`);
    process.exitCode = 1;
  }
}
