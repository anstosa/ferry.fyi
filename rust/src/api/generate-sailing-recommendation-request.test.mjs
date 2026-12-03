import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { generateSailingRecommendationRequestSource } from "./generate-sailing-recommendation-request.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../.."
);
const CANONICAL_SOURCE = fs.readFileSync(
  path.join(REPOSITORY_ROOT, "shared/contracts/sailingRecommendations.ts"),
  "utf8"
);
const PINNED_RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const fixtureRoots = [];

// write one bounded compiler root in private memory
function writeFixture(source = CANONICAL_SOURCE) {
  const root = fs.mkdtempSync(
    path.join("/dev/shm", "ferry-sailing-request-contract-")
  );
  fixtureRoots.push(root);
  const sourcePath = path.join(root, "sailingRecommendations.ts");
  fs.writeFileSync(sourcePath, source);
  return { root, sourcePath };
}

// compile and execute one generated rust response parity harness
function runRustParity(fixture, generated, body) {
  const generatedPath = path.join(
    fixture.root,
    "generated_sailing_recommendation_request.rs"
  );
  const harnessPath = path.join(fixture.root, "response_parity.rs");
  const binaryPath = path.join(fixture.root, "response_parity");
  fs.writeFileSync(generatedPath, generated);
  fs.writeFileSync(
    harnessPath,
    `#![forbid(unsafe_code)]
#[path = "generated_sailing_recommendation_request.rs"]
mod generated;
use generated::*;

#[test]
fn generated_response_bytes_and_types_match() {
${body}
}
`
  );
  const compiled = spawnSync(
    PINNED_RUSTC,
    [
      "--edition",
      "2024",
      "-D",
      "warnings",
      "--test",
      harnessPath,
      "-o",
      binaryPath,
    ],
    { encoding: "utf8" }
  );
  // surface the exact compiler rejection
  if (compiled.status !== 0) {
    throw new Error(compiled.stderr || compiled.stdout);
  }
  const executed = spawnSync(binaryPath, ["--quiet"], { encoding: "utf8" });
  // surface the exact parity rejection
  if (executed.status !== 0) {
    throw new Error(executed.stderr || executed.stdout);
  }
}

// remove only bounded fixture storage
test.after(() => {
  // clean every owned test directory
  for (const root of fixtureRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// prove source locations never enter generated output
test("generation is path independent", () => {
  assert.equal(
    generateSailingRecommendationRequestSource(writeFixture()),
    generateSailingRecommendationRequestSource(writeFixture())
  );
});

// prove the canonical request retains modes and discriminated origins
test("generation preserves sailing recommendation request types", () => {
  const generated = generateSailingRecommendationRequestSource(writeFixture());
  assert.match(generated, /pub enum TravelMode \{/);
  assert.match(generated, /Self::Bicycle => "bicycle",/);
  assert.match(generated, /pub enum RecommendationOrigin \{/);
  assert.match(generated, /Address \{ address: String \},/);
  assert.match(generated, /Coordinates \{ latitude: f64, longitude: f64 \},/);
  assert.match(generated, /Place \{ place_id: String \},/);
  assert.match(generated, /pub struct SailingRecommendationRequest \{/);
  assert.match(generated, /pub buffer_minutes: f64,/);
  assert.match(
    generated,
    /pub const SAILING_RECOMMENDATION_REQUEST_SOURCE_SHA256: &str/
  );
});

// prove the complete response graph retains exact nested and nullable types
test("generation preserves sailing recommendation response types", () => {
  const generated = generateSailingRecommendationRequestSource(writeFixture());
  assert.match(generated, /pub enum RecommendationFailureReason \{/);
  assert.match(
    generated,
    /Self::ProviderQuotaUnavailable => "provider-quota-unavailable",/
  );
  assert.match(generated, /pub enum SailingSkipReason \{/);
  assert.match(generated, /pub struct FillTimingCapacity \{/);
  assert.match(
    generated,
    /pub projection: Option<FillTimingCapacityProjection>,/
  );
  assert.match(generated, /pub struct RecommendedSailing \{/);
  assert.match(generated, /pub sailing_id: Option<String>,/);
  assert.match(generated, /pub struct SailingAssessment \{/);
  assert.match(generated, /pub sailing_id: String,/);
  assert.match(generated, /pub probabilities: Vec<Option<f64>>,/);
  assert.match(generated, /pub timing_probabilities: Vec<f64>,/);
  assert.match(generated, /pub struct SailingRecommendationResponse \{/);
  assert.match(generated, /pub static_duration_seconds: Option<Option<f64>>,/);
  assert.match(generated, /pub traffic_delay_seconds: Option<Option<f64>>,/);
  assert.match(
    generated,
    /pub traffic_level: Option<Option<SailingRecommendationResponseTrafficLevel>>,/
  );
  assert.match(
    generated,
    /pub travel_uncertainty: Option<Option<TravelUncertainty>>,/
  );
});

// prove compiled rust preserves float, inheritance, literal, and presence semantics
test("compiled rust preserves sailing response bytes and types", () => {
  const fixture = writeFixture();
  const generated = generateSailingRecommendationRequestSource(fixture);
  runRustParity(
    fixture,
    generated,
    `    assert_eq!(RecommendationFailureReason::ProviderTimeout.as_str().as_bytes(), b"provider-timeout");
    assert_eq!(SailingSkipReason::DriveUpFull.as_str().as_bytes(), b"drive-up-full");
    assert_eq!(FillTimingCapacityModelVersion::FillLinearV1.as_str().as_bytes(), b"fill-linear-v1");
    assert_eq!(SailingAssessmentChanceModelVersion::JointTriangularV1.as_str().as_bytes(), b"joint-triangular-v1");
    let capacity = FillTimingCapacity {
        anchor_age_seconds: Some(1.5),
        anchor_at: None,
        confidence: FillTimingCapacityConfidence::Low,
        fill_at: None,
        fill_range: Some(FillTimingCapacityFillRange { earliest: Some(2.5), latest: None }),
        model_version: FillTimingCapacityModelVersion::FillLinearV1,
        observed_spaces_at_anchor: Some(10.5),
        predicted_spaces_at_arrival: None,
        prior_kind: Some(FillTimingCapacityPriorKind::LiveOnly),
        projection: Some(FillTimingCapacityProjection {
            rate: FillTimingCapacityProjectionRate { maximum: 3.5, minimum: 1.5, most_likely: 2.5 },
            total_spaces: 100.5,
        }),
        state: FillTimingCapacityState::Available,
    };
    let recommended = RecommendedSailing {
        sailing_id: None,
        capacity: Some(capacity.clone()),
        meets_operator_advice: true,
        operator_advice_seconds: 1.25,
        operator_cutoff_seconds: 2.25,
        projected_departure_at: 3.25,
        scheduled_departure_at: 4.25,
        timing_assessment: RecommendedSailingTimingAssessment::Normal,
        vessel_name: "Salish".into(),
    };
    let chance = SailingAssessmentChance {
        basis: SailingAssessmentChanceBasis::TimingAndCapacity,
        capacity_probability: None,
        depletion_rate_range: Some(SailingAssessmentChanceDepletionRateRange { minimum: 0.1, most_likely: 0.2, maximum: 0.3 }),
        forecast_full_probability: Some(0.4),
        model_version: SailingAssessmentChanceModelVersion::JointTriangularV1,
        probabilities: vec![Some(0.5), None],
        timing_probabilities: vec![0.6, 0.7],
    };
    let assessment = SailingAssessment {
        sailing_id: "required-sailing".into(),
        capacity: Some(capacity),
        meets_operator_advice: false,
        operator_advice_seconds: 5.5,
        operator_cutoff_seconds: 6.5,
        projected_departure_at: 7.5,
        scheduled_departure_at: 8.5,
        timing_assessment: RecommendedSailingTimingAssessment::Tight,
        vessel_name: "Tokitae".into(),
        eligibility_reason: None,
        chance,
        spaces_at_arrival_range: Some(SailingAssessmentSpacesAtArrivalRange { minimum: 1.5, maximum: 2.5 }),
    };
    let outcome = RecommendationOutcome {
        reason: None,
        result: RecommendationOutcomeResult::Recommended,
        sailing: Some(recommended),
        skipped: vec![RecommendationOutcomeSkipped { departure_at: 9.5, reason: SailingSkipReason::TooLate }],
    };
    let response = SailingRecommendationResponse {
        arrival_at: None,
        attribution: SailingRecommendationResponseAttribution::GoogleMaps,
        buffer_outcome_bands: vec![BufferOutcomeBand { maximum_buffer_minutes: 15.5, minimum_buffer_minutes: 5.5, outcome: outcome.clone() }],
        capacity_watermark: Some(10.5),
        duration_seconds: None,
        mode: TravelMode::Drive,
        outcome,
        partial_match: false,
        recommendation_as_of: 11.5,
        revision: None,
        route_requested_at: 12.5,
        source: SailingRecommendationResponseSource::GoogleRoutes,
        sailing_assessments: Some(vec![assessment]),
        static_duration_seconds: Some(None),
        traffic_aware: None,
        traffic_delay_seconds: None,
        traffic_level: Some(Some(SailingRecommendationResponseTrafficLevel::Heavy)),
        travel_uncertainty: Some(None),
        valid_until: 13.5,
        warnings: vec!["warning".into()],
    };
    assert_eq!(response.static_duration_seconds, Some(None));
    assert_eq!(response.traffic_delay_seconds, None);
    assert_eq!(response.sailing_assessments.as_ref().unwrap()[0].sailing_id, "required-sailing");`
  );
});

// prove unexpected origin fields fail closed
test("generation rejects widened origin variants", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      '{ kind: "place"; placeId: string }',
      '{ kind: "place"; placeId: string; label?: string }'
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /RecommendationOrigin\.place: expected fields kind,placeId/
  );
});

// prove unexpected request fields fail closed
test("generation rejects widened request objects", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      "  origin: RecommendationOrigin;",
      "  origin: RecommendationOrigin;\n  destination?: string;"
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /SailingRecommendationRequest: expected fields/
  );
});

// prove request methods cannot impersonate typed data properties
test("generation rejects request method signatures", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      "  bufferMinutes: number;",
      "  bufferMinutes(): number;"
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /SailingRecommendationRequest: expected plain identifier property signatures/
  );
});

// prove origin methods cannot impersonate coordinate properties
test("generation rejects origin method signatures", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace("latitude: number;", "latitude(): number;")
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /RecommendationOrigin: expected plain identifier property signatures/
  );
});

// prove readonly request modifiers require explicit contract review
test("generation rejects request property modifiers", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      "  bufferMinutes: number;",
      "  readonly bufferMinutes: number;"
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /SailingRecommendationRequest: expected plain identifier property signatures/
  );
});

// prove request inheritance cannot hide additional compile-time fields
test("generation rejects inherited request fields", () => {
  const fixture = writeFixture(
    `interface HiddenRequestFields { hidden: string; }\n${CANONICAL_SOURCE.replace(
      "export interface SailingRecommendationRequest {",
      "export interface SailingRecommendationRequest extends HiddenRequestFields {"
    )}`
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /SailingRecommendationRequest: inheritance and generics are unsupported/
  );
});

// prove defaulted request generics cannot hide an ungenerated type dimension
test("generation rejects generic request interfaces", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      "export interface SailingRecommendationRequest {",
      "export interface SailingRecommendationRequest<T = never> {"
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /SailingRecommendationRequest: inheritance and generics are unsupported/
  );
});

// prove defaulted response literal generics cannot bypass closed enum review
test("generation rejects generic response literal aliases", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      "export type RecommendationFailureReason =",
      "export type RecommendationFailureReason<T = never> ="
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /RecommendationFailureReason: generics are unsupported/
  );
});

// prove new response fields fail until the projection explicitly reviews them
test("generation rejects widened response objects", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      "  warnings: string[];",
      "  warnings: string[];\n  providerDebug?: string;"
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /SailingRecommendationResponse: expected fields/
  );
});

// prove failure, skip, result, and version literal sets cannot widen
test("generation rejects widened response literal sets", () => {
  const mutations = [
    CANONICAL_SOURCE.replace(
      '| "schedule-unavailable";',
      '| "schedule-unavailable"\n  | "unknown-failure";'
    ),
    CANONICAL_SOURCE.replace(
      '| "capacity-unavailable";',
      '| "capacity-unavailable"\n  | "unknown-skip";'
    ),
    CANONICAL_SOURCE.replace(
      '| "schedule-unavailable";\n  sailing:',
      '| "schedule-unavailable"\n    | "unknown-result";\n  sailing:'
    ),
    CANONICAL_SOURCE.replace(
      'modelVersion: "fill-linear-v1";',
      'modelVersion: "fill-linear-v2";'
    ),
  ];
  // reject each independently reviewed closed literal family
  for (const source of mutations) {
    assert.throws(
      () => generateSailingRecommendationRequestSource(writeFixture(source)),
      /unsupported or widened literal enum/
    );
  }
});

// prove optional-nullable response fields retain two distinct option layers
test("generation rejects collapsed optional nullable response fields", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      "staticDurationSeconds?: number | null;",
      "staticDurationSeconds?: number;"
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /SailingRecommendationResponse\.staticDurationSeconds: expected rust Option<Option<f64>>/
  );
});

// prove nullable chance array elements cannot collapse to plain floats
test("generation rejects collapsed chance probability elements", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace(
      "probabilities: (number | null)[];",
      "probabilities: number[];"
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /SailingAssessmentChance\.probabilities: expected rust Vec<Option<f64>>/
  );
});

// prove assessment inheritance and the required sailing id override stay exact
test("generation rejects changed sailing assessment inheritance", () => {
  const missingBase = writeFixture(
    CANONICAL_SOURCE.replace(
      "export interface SailingAssessment extends RecommendedSailing {",
      "export interface SailingAssessment {"
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(missingBase),
    /SailingAssessment: expected exact inheritance from RecommendedSailing/
  );
  const optionalOverride = writeFixture(
    CANONICAL_SOURCE.replace(
      "export interface SailingAssessment extends RecommendedSailing {\n  sailingId: string;",
      "export interface SailingAssessment extends RecommendedSailing {\n  sailingId?: string;"
    )
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(optionalOverride),
    /SailingAssessment\.sailingId: unsupported inherited override/
  );
});

// prove new direct exports require explicit complete-graph classification
test("generation rejects unclassified sailing recommendation exports", () => {
  const fixture = writeFixture(
    `${CANONICAL_SOURCE}\nexport interface SailingDebugData { value: string; }\n`
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /sailing recommendation contract exports: expected fields/
  );
});

// prove compiler errors stop generation before schema traversal
test("generation rejects compiler-invalid source", () => {
  const fixture = writeFixture(
    CANONICAL_SOURCE.replace("bufferMinutes: number", "bufferMinutes: Missing")
  );
  assert.throws(
    () => generateSailingRecommendationRequestSource(fixture),
    /typescript compiler rejected recommendation contract/
  );
});

// prove source-only changes retain explicit provenance
test("source provenance changes independently of schema", () => {
  const original = generateSailingRecommendationRequestSource(writeFixture());
  const mutated = generateSailingRecommendationRequestSource(
    writeFixture(`${CANONICAL_SOURCE}\n// provenance mutation\n`)
  );
  assert.notEqual(mutated, original);
  assert.match(
    mutated,
    /pub const SAILING_RECOMMENDATION_REQUEST_SOURCE_SHA256: &str/
  );
});
