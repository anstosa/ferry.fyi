import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  collectSourceOrders,
  collectWireSchema,
  generateWireSchema,
} from "./generate-sailing-recommendation-wire.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const AUTHORITIES = [
  "shared/contracts/sailingRecommendations.ts",
  "shared/lib/sailingRecommendationResponse.ts",
  "server/lib/fillTiming.ts",
  "server/lib/sailingChance.ts",
  "server/lib/sailingRecommendations.ts",
  "server/services/public/sailingRecommendations.ts",
];
const SOURCES = Object.fromEntries(
  AUTHORITIES.map((relative) => [
    relative,
    fs.readFileSync(path.join(ROOT, relative), "utf8"),
  ])
);
const CONTRACT = SOURCES[AUTHORITIES[0]];

// prove interface inheritance retains replacement position and optionality
test("compiler schema preserves inherited and optional fields", () => {
  const schema = collectWireSchema(CONTRACT);
  assert.equal(schema.SailingAssessment[0].name, "sailingId");
  assert.equal(schema.SailingAssessment[0].optional, false);
  assert.equal(
    schema.SailingRecommendationResponse.find(
      (field) => field.name === "sailingAssessments"
    ).optional,
    true
  );
  assert.equal(
    schema.SailingRecommendationResponse.find(
      (field) => field.name === "trafficAware"
    ).optional,
    false
  );
});

// prove constructor parsing distinguishes declared order from insertion order
test("compiler source plan retains actual constructor orders", () => {
  const orders = collectSourceOrders(SOURCES);
  assert.deepEqual(orders.AvailableFillTimingCapacity.slice(0, 6), [
    "anchorAgeSeconds",
    "anchorAt",
    "confidence",
    "modelVersion",
    "observedSpacesAtAnchor",
    "fillAt",
  ]);
  assert.equal(orders.UnavailableFillTimingCapacity[3], "fillAt");
  assert.equal(orders.SailingAssessmentSource[2], "eligibilityReason");
  assert.deepEqual(orders.SailingDepletionRateRange, [
    "maximum",
    "minimum",
    "mostLikely",
  ]);
});

// prove optionality drift changes the generated authority
test("interface mutation changes generated output", () => {
  const mutatedContract = CONTRACT.replace(
    "  trafficAware: boolean | null;",
    "  trafficAware?: boolean | null;"
  );
  const mutated = { ...SOURCES, [AUTHORITIES[0]]: mutatedContract };
  const schema = collectWireSchema(mutatedContract);
  assert.equal(
    schema.SailingRecommendationResponse.find(
      (field) => field.name === "trafficAware"
    ).optional,
    true
  );
  assert.notEqual(
    generateWireSchema(mutatedContract, mutated),
    generateWireSchema(CONTRACT, SOURCES)
  );
});

// prove an unreviewed service key reorder fails closed
test("available response source-order drift is rejected", () => {
  const service = SOURCES[AUTHORITIES[5]].replace(
    '        arrivalAt,\n        attribution: "Google Maps",',
    '        attribution: "Google Maps",\n        arrivalAt,'
  );
  assert.notEqual(service, SOURCES[AUTHORITIES[5]]);
  assert.throws(
    () => collectSourceOrders({ ...SOURCES, [AUTHORITIES[5]]: service }),
    /available recommendation response: source constructor order changed/
  );
});

// prove an unreviewed fill spread change fails closed
test("fill constructor source-order drift is rejected", () => {
  const fill = SOURCES[AUTHORITIES[2]].replace(
    "      predictedSpacesAtArrival: 0,\n      priorKind: null,",
    "      priorKind: null,\n      predictedSpacesAtArrival: 0,"
  );
  assert.notEqual(fill, SOURCES[AUTHORITIES[2]]);
  assert.throws(
    () => collectSourceOrders({ ...SOURCES, [AUTHORITIES[2]]: fill }),
    /already-full fill capacity: source constructor order changed/
  );
});

// prove removal of a required response interface cannot silently shrink output
test("missing response interface is rejected", () => {
  const mutated = CONTRACT.replace(
    "export interface SailingRecommendationResponse {",
    "export interface RemovedSailingRecommendationResponse {"
  );
  assert.throws(
    () => collectWireSchema(mutated),
    /missing or cyclic wire interface: SailingRecommendationResponse/
  );
});
