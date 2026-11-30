"use strict";

const fs = require("node:fs");
const process = require("node:process");
const vm = require("node:vm");
const ts = require("typescript");

const proofSource = fs.readFileSync(
  "server/services/leaderboardAutomaticTerminalProof.ts",
  "utf8"
);
const leaderboardSource = fs.readFileSync(
  "server/lib/leaderboards.ts",
  "utf8"
);

// extract one exact source span by stable adjacent markers
const between = (source, start, end, label) => {
  const startIndex = source.indexOf(start);
  const endIndex = source.indexOf(end, startIndex);
  // source drift cannot select a nearby replacement
  if (startIndex < 0 || endIndex < 0) {
    throw new Error(`missing ${label} source boundaries`);
  }
  return source.slice(startIndex, endIndex);
};

// extract a reviewed helper that ends its source file
const tailFrom = (source, start, label) => {
  const startIndex = source.indexOf(start);
  // a missing marker or changed terminator invalidates the differential
  if (startIndex < 0 || !source.trimEnd().endsWith("};")) {
    throw new Error(`missing ${label} terminal source boundary`);
  }
  return source.slice(startIndex);
};

const distanceProjection = between(
  leaderboardSource,
  "export const distanceInMeters = (",
  "export const isLocationAccurateEnough =",
  "Haversine distance"
);
const cooldownProjection = between(
  leaderboardSource,
  "export const cooldownMilliseconds =",
  "export const periodStart =",
  "terminal cooldown"
);
const eligibilityProjection = tailFrom(
  leaderboardSource,
  "export const evaluateTerminalEligibility = (",
  "terminal eligibility"
);
const proofProjection = tailFrom(
  proofSource,
  "export const AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS = 100_000;",
  "terminal candidate proof"
);

const prelude = String.raw`
const CAPTURED_AT_MS = 1_725_000_000_000;
let activeCheckin = null;
let activePresenceUpdate = null;
let activeRoutes = [20];
let activeRoutesUnavailable = false;

class AutomaticTerminalConfigError extends Error {}

const LeaderboardCheckin = {
  create: async (values) => {
    activeCheckin = values;
    return { id: 41 };
  },
};

const Route = {
  getByTerminalId: () => {
    // model only the source's caught transient route-cache failure
    if (activeRoutesUnavailable) {
      throw new Error("route cache unavailable");
    }
    return Object.fromEntries(
      activeRoutes.map((crossingTime, index) => [String(index), { crossingTime }])
    );
  },
};

const loadAutomaticTerminalConfigGeneration = async () => {
  throw new Error("default loader must not run in the oracle");
};
`;

const fixtures = String.raw`
const terminalCandidate = () => ({
  accuracyMillimeters: 20_000,
  candidateId: "AAAAAAAAAAAAAAAAAAAAAA",
  capturedAtMs: CAPTURED_AT_MS,
  configGeneration: 7,
  kind: "terminal",
  latitudeE7: 473_000_000,
  longitudeE7: -1_225_000_000,
  schemaVersion: 1,
  terminalId: "7",
});

const vesselCandidate = () => ({
  accuracyMillimeters: 20_000,
  candidateId: "AAAAAAAAAAAAAAAAAAAAAA",
  capturedAtMs: CAPTURED_AT_MS,
  kind: "vessel",
  latitudeE7: 473_000_000,
  longitudeE7: -1_225_000_000,
  sailingId: "sailing",
  schemaVersion: 1,
  vesselId: "vessel",
});

const terminalRegion = () => ({
  configGeneration: 7,
  latitudeE7: 473_000_000,
  longitudeE7: -1_225_000_000,
  radiusMillimeters: 304_800,
  terminalId: "7",
});

const presence = () => ({
  exitedAt: null,
  lastCreditedAt: null,
  lastObservedAt: null,
  terminalId: "7",
  update: async function (changes) {
    activePresenceUpdate = changes;
    Object.assign(this, changes);
  },
});

const fixtureToken = async (label, kind) => {
  let candidate = terminalCandidate();
  let regions = [terminalRegion()];
  const presences = [presence()];
  let maxLocationAccuracyMillimeters = 100_000;
  let configKind = "loaded";
  let configGeneration = 7;
  let activatedAtMs = CAPTURED_AT_MS;
  activeCheckin = null;
  activePresenceUpdate = null;
  activeRoutes = [20];
  activeRoutesUnavailable = false;

  switch (kind) {
    case "vessel": candidate = vesselCandidate(); break;
    case "accuracy-over": candidate.accuracyMillimeters = 100_001; break;
    case "config-invalid": configKind = "invalid"; break;
    case "config-retryable": configKind = "retryable"; break;
    case "config-mismatch": configGeneration = 8; break;
    case "config-future": activatedAtMs += 1; break;
    case "missing-region": regions = []; break;
    case "region-mismatch": regions[0].configGeneration = 8; break;
    case "inside": break;
    case "accuracy-boundary":
      candidate.accuracyMillimeters = 304_800;
      maxLocationAccuracyMillimeters = 400_000;
      break;
    case "uncertain": candidate.longitudeE7 = -1_224_960_000; break;
    case "outside": candidate.longitudeE7 = -1_224_000_000; break;
    case "missing-presence": presences.length = 0; break;
    case "chronology-older":
      presences[0].lastObservedAt = new Date(CAPTURED_AT_MS + 1);
      break;
    case "equal-outside":
      candidate.longitudeE7 = -1_224_000_000;
      presences[0].exitedAt = new Date(CAPTURED_AT_MS);
      presences[0].lastObservedAt = new Date(CAPTURED_AT_MS);
      break;
    case "equal-entry":
      presences[0].exitedAt = new Date(CAPTURED_AT_MS);
      presences[0].lastCreditedAt = new Date(CAPTURED_AT_MS - 60 * 60_000);
      presences[0].lastObservedAt = new Date(CAPTURED_AT_MS);
      break;
    case "no-exit":
      presences[0].lastCreditedAt = new Date(CAPTURED_AT_MS - 60 * 60_000);
      presences[0].lastObservedAt = presences[0].lastCreditedAt;
      break;
    case "cooldown-before":
      presences[0].exitedAt = new Date(CAPTURED_AT_MS - 1_000);
      presences[0].lastCreditedAt = new Date(CAPTURED_AT_MS - 40 * 60_000 + 1);
      presences[0].lastObservedAt = presences[0].exitedAt;
      break;
    case "cooldown-boundary":
      presences[0].exitedAt = new Date(CAPTURED_AT_MS - 1_000);
      presences[0].lastCreditedAt = new Date(CAPTURED_AT_MS - 40 * 60_000);
      presences[0].lastObservedAt = presences[0].exitedAt;
      break;
    case "routes-unavailable": activeRoutesUnavailable = true; break;
    case "routes-invalid":
      activeRoutes = [Number.NaN, Number.POSITIVE_INFINITY, 0, -1];
      break;
    case "huge-route":
      presences[0].exitedAt = new Date(CAPTURED_AT_MS - 1_000);
      presences[0].lastCreditedAt = new Date(CAPTURED_AT_MS - 100_000);
      presences[0].lastObservedAt = presences[0].exitedAt;
      activeRoutes = [1e308];
      break;
    default: throw new Error("unknown fixture");
  }

  const config = {
    activatedAt: new Date(activatedAtMs),
    configGeneration,
    regions,
  };
  const loadConfig = async () => {
    // fixed immutable validation errors become final rejections
    if (configKind === "invalid") {
      throw new AutomaticTerminalConfigError("fixed invalid config");
    }
    // every other loader failure remains retryable
    if (configKind === "retryable") {
      throw new Error("transient config store failure");
    }
    return config;
  };
  const evaluator = createLeaderboardAutomaticTerminalProofEvaluator({
    loadConfig,
    maxLocationAccuracyMillimeters,
  });
  const result = await evaluator({
    candidate,
    enrollment: { subject: "synthetic-subject" },
    policy: { presences, transaction: { id: "synthetic" } },
  });
  let effect = "none";
  // a created check-in identifies the committed entry effect
  if (activeCheckin) {
    effect = "entry:" + activeCheckin.entityId + ":" + activeCheckin.occurredAt.getTime();
  // an exit timestamp identifies the committed outside effect
  } else if (activePresenceUpdate?.exitedAt instanceof Date) {
    effect = "exit:" + candidate.terminalId + ":" + activePresenceUpdate.exitedAt.getTime();
  }
  return label + "|" + result.disposition + "|" + result.outcome + "|effect=" + effect;
};

const oracleCases = [
  ["vessel-disabled", "vessel"],
  ["accuracy-over", "accuracy-over"],
  ["config-invalid", "config-invalid"],
  ["config-retryable", "config-retryable"],
  ["config-generation-mismatch", "config-mismatch"],
  ["config-activation-future", "config-future"],
  ["missing-region", "missing-region"],
  ["region-generation-mismatch", "region-mismatch"],
  ["inside-center", "inside"],
  ["inside-accuracy-boundary", "accuracy-boundary"],
  ["spatial-uncertain", "uncertain"],
  ["spatial-outside", "outside"],
  ["missing-presence", "missing-presence"],
  ["chronology-older", "chronology-older"],
  ["equal-outside", "equal-outside"],
  ["equal-exit-entry", "equal-entry"],
  ["reentry-without-exit", "no-exit"],
  ["cooldown-before", "cooldown-before"],
  ["cooldown-boundary", "cooldown-boundary"],
  ["routes-unavailable", "routes-unavailable"],
  ["routes-invalid", "routes-invalid"],
  ["route-invalid-date", "huge-route"],
];

module.exports.emitProtocol = async () => {
  const observations = [];
  // shared synthetic seams must be reset and observed one fixture at a time
  for (const [label, kind] of oracleCases) {
    observations.push(await fixtureToken(label, kind));
  }
  return observations.join("\n");
};
`;

const source = `${distanceProjection}
${cooldownProjection}
${eligibilityProjection}
${prelude}
${proofProjection}
${fixtures}`;
const transpiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  reportDiagnostics: true,
});

// syntactic diagnostics indicate source extraction drift
if (transpiled.diagnostics?.length) {
  throw new Error(
    ts.formatDiagnosticsWithColorAndContext(transpiled.diagnostics, {
      getCanonicalFileName: (fileName) => fileName,
      getCurrentDirectory: () => process.cwd(),
      getNewLine: () => "\n",
    })
  );
}

const moduleObject = { exports: {} };
vm.runInNewContext(transpiled.outputText, {
  Date,
  Error,
  Math,
  module: moduleObject,
  exports: moduleObject.exports,
  Number,
  Object,
  Promise,
});

// execute only the exact-source closed fixture protocol
moduleObject.exports.emitProtocol().then((protocol) => {
  process.stdout.write(`${protocol}\n`);
});
