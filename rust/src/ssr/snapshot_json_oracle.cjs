"use strict";

// test-only oracle; canonical TypeScript remains the whole-schema authority

const { readFileSync } = require("node:fs");

const {
  assertPublicSsrSnapshot,
} = require("../../../shared/lib/ssrValidation.ts");
const {
  getPublicSsrRouteDefinition,
  resolvePublicSsrIndexability,
} = require("../../../shared/lib/ssrRoutes.ts");
const {
  getLeaderboardsSeoMetadata,
  getSeoProfile,
  getTerminalLeaderboardSeoMetadata,
  getVesselLeaderboardSeoMetadata,
} = require("../../../shared/lib/seo.ts");

const renderInput = JSON.parse(
  readFileSync("rust/src/ssr/snapshot_json_fixture.json", "utf8")
);
const aboutRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/about_snapshot_json_fixture.json", "utf8")
);
const statusRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/status_snapshot_json_fixture.json", "utf8")
);
const homeRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/home_snapshot_json_fixture.json", "utf8")
);
const scheduleRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/schedule_snapshot_json_fixture.json", "utf8")
);
const routeRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/route_snapshot_json_fixture.json", "utf8")
);
const bulletinsRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/bulletins_snapshot_json_fixture.json", "utf8")
);
const cameraFramesRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/camera_frames_snapshot_json_fixture.json", "utf8")
);
const faresRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/fares_snapshot_json_fixture.json", "utf8")
);
const noFareRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/no_fare_snapshot_json_fixture.json", "utf8")
);
const vesselsRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/vessels_snapshot_json_fixture.json", "utf8")
);
const ticketGuidanceRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/ticket_guidance_snapshot_json_fixture.json", "utf8")
);
const alertGuidanceRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/alert_guidance_snapshot_json_fixture.json", "utf8")
);
const leaderboardIndexRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/leaderboard_index_snapshot_json_fixture.json", "utf8")
);
const leaderboardRenderInput = JSON.parse(
  readFileSync("rust/src/ssr/leaderboard_snapshot_json_fixture.json", "utf8")
);
const disabledLeaderboardIndexRenderInput = JSON.parse(
  readFileSync(
    "rust/src/ssr/leaderboard_index_disabled_snapshot_json_fixture.json",
    "utf8"
  )
);
const disabledLeaderboardRenderInput = JSON.parse(
  readFileSync(
    "rust/src/ssr/leaderboard_disabled_snapshot_json_fixture.json",
    "utf8"
  )
);
const vesselLeaderboardRenderInput = JSON.parse(
  readFileSync(
    "rust/src/ssr/vessel_leaderboard_snapshot_json_fixture.json",
    "utf8"
  )
);

/** Returns whether the canonical TypeScript snapshot validator accepts a value. */
const accepted = (snapshot) => {
  try {
    assertPublicSsrSnapshot(snapshot);
    return true;
  } catch {
    return false;
  }
};

/** Compares source-generated metadata fields retained in the public snapshot. */
const matchesMetadata = (snapshot, metadata) =>
  snapshot.metadata.canonicalPath === metadata.canonicalPath &&
  snapshot.metadata.description === metadata.description &&
  snapshot.metadata.title === metadata.title;

/** Applies only leaderboard policy facts proven by the canonical loader sources. */
const acceptedByLeaderboardProducer = (snapshot) => {
  const route = getPublicSsrRouteDefinition(snapshot.routeId);
  const sources = snapshot.sources;
  const features = sources.features;
  // leaderboard routes always publish one fresh feature value
  if (
    !features ||
    features.outcome !== "value" ||
    typeof features.value?.leaderboardsEnabled !== "boolean"
  ) {
    return false;
  }
  const enabled = features.value.leaderboardsEnabled;
  const target =
    route.id === "leaderboards"
      ? sources.leaderboardIndex
      : sources.leaderboard;
  // disabled global publication emits only canonical empty sources and noindex
  if (!enabled) {
    const metadata =
      route.id === "leaderboards"
        ? getLeaderboardsSeoMetadata()
        : getSeoProfile("ferry.fyi", snapshot.canonicalPath).metadata;
    return (
      sources.notices?.outcome === "empty" &&
      target?.outcome === "empty" &&
      snapshot.indexability ===
        resolvePublicSsrIndexability(route, metadata, false) &&
      matchesMetadata(snapshot, metadata)
    );
  }
  // enabled publication always resolves content notices to value or empty
  if (!["value", "empty"].includes(sources.notices?.outcome)) {
    return false;
  }
  // the index may remain empty when both public entity directories are empty
  if (route.id === "leaderboards") {
    const metadata = getLeaderboardsSeoMetadata();
    return (
      ["value", "empty"].includes(target?.outcome) &&
      matchesMetadata(snapshot, metadata) &&
      [
        resolvePublicSsrIndexability(route, metadata, true),
        resolvePublicSsrIndexability(route, metadata, false),
      ].includes(snapshot.indexability)
    );
  }
  // enabled detail routes publish one directory-resolved entity value
  if (target?.outcome !== "value") {
    return false;
  }
  const terminal = route.id === "leaderboards-terminal";
  const expectedId = terminal
    ? snapshot.routeParams.terminalId
    : snapshot.routeParams.vesselId;
  const entity = target.value.entity;
  const metadata = terminal
    ? getTerminalLeaderboardSeoMetadata({ id: expectedId, name: entity.label })
    : getVesselLeaderboardSeoMetadata({ id: expectedId, name: entity.label });
  return (
    entity.id === expectedId &&
    entity.kind === (terminal ? "terminal" : "vessel") &&
    target.value.entityId === expectedId &&
    matchesMetadata(snapshot, metadata) &&
    [
      resolvePublicSsrIndexability(route, metadata, true),
      resolvePublicSsrIndexability(route, metadata, false),
    ].includes(snapshot.indexability)
  );
};

// the shared fixture must remain a canonical whole snapshot
if (!accepted(renderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected the valid 404 fixture");
}
// the static-route fixture proves one nonempty required source group
if (!accepted(aboutRenderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected the valid About fixture");
}
// the status fixture proves its host-specific profile and complete Today source set
if (!accepted(statusRenderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected the valid status-host fixture");
}
// the Home fixture exercises every selected high-traffic payload schema
if (!accepted(homeRenderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected the valid Home fixture");
}
const emptyNotices = structuredClone(homeRenderInput.snapshot);
emptyNotices.sources.notices = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "empty",
  sourceUpdatedAt: null,
  value: { announcements: [], maintenance: { enabled: false, message: "" } },
};
// canonical empty outcomes must retain their exact public empty payload
if (!accepted(emptyNotices)) {
  throw new Error("Canonical TypeScript rejected canonical empty notices");
}
const staleFeatures = structuredClone(homeRenderInput.snapshot);
staleFeatures.sources.features = {
  ...staleFeatures.sources.features,
  outcome: "stale-usable",
  sourceUpdatedAt: "2026-07-28T11:00:00.000Z",
};
// stale usable selected payloads require a real source timestamp
if (!accepted(staleFeatures)) {
  throw new Error("Canonical TypeScript rejected stale public features");
}
// the schedule fixture covers every optional slot payload and transient next schedule
if (!accepted(scheduleRenderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected the complete schedule fixture");
}
const nextScheduleValue = structuredClone(scheduleRenderInput.snapshot);
nextScheduleValue.sources.nextSchedule = structuredClone(
  nextScheduleValue.sources.schedule
);
// schedule and nextSchedule share the exact same value payload contract
if (!accepted(nextScheduleValue)) {
  throw new Error("Canonical TypeScript rejected nextSchedule value parity");
}
// the route fixture covers terminal topology and every optional public context branch
if (!accepted(routeRenderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected the complete route fixture");
}
// the alerts fixture exercises a nonempty top-level bulletin projection
if (!accepted(bulletinsRenderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected the complete bulletins fixture");
}
// the cameras fixture covers both available and unavailable public frame states
if (!accepted(cameraFramesRenderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected the complete camera frames fixture");
}
const emptyBulletins = structuredClone(bulletinsRenderInput.snapshot);
emptyBulletins.sources.bulletins = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "empty",
  sourceUpdatedAt: "2026-07-28T12:00:00.000Z",
  value: [],
};
// top-level bulletins admit only their exact canonical empty array
if (!accepted(emptyBulletins)) {
  throw new Error("Canonical TypeScript rejected canonical empty bulletins");
}
const emptyCameraFrames = structuredClone(cameraFramesRenderInput.snapshot);
emptyCameraFrames.sources.cameraFrames = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "empty",
  sourceUpdatedAt: "2026-07-28T12:00:00.000Z",
  value: { frames: {}, sourceUpdatedAt: null },
};
// camera frames admit only their exact empty map and null source timestamp
if (!accepted(emptyCameraFrames)) {
  throw new Error("Canonical TypeScript rejected canonical empty camera frames");
}
// both fare discriminators must retain their independent exact public schemas
if (!accepted(faresRenderInput.snapshot) || !accepted(noFareRenderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected a complete fares fixture");
}
const staleFares = structuredClone(faresRenderInput.snapshot);
staleFares.sources.fares.outcome = "stale-usable";
// stale fare catalogs remain usable only with their retained source observation
if (!accepted(staleFares)) {
  throw new Error("Canonical TypeScript rejected stale public fares");
}
// the vessel fixture covers required fields and every optional live projection
if (!accepted(vesselsRenderInput.snapshot)) {
  throw new Error("Canonical TypeScript rejected the complete vessels fixture");
}
const emptyVessels = structuredClone(vesselsRenderInput.snapshot);
emptyVessels.sources.vessels = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "empty",
  sourceUpdatedAt: "2026-07-28T12:00:00.000Z",
  value: [],
};
// vessel emptiness is the exact public empty array and retains nullable source time
if (!accepted(emptyVessels)) {
  throw new Error("Canonical TypeScript rejected canonical empty vessels");
}
const warmingVessels = structuredClone(vesselsRenderInput.snapshot);
warmingVessels.sources.vessels = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "transiently-unavailable",
  reason: "warming",
  sourceUpdatedAt: null,
};
const refreshingVessels = structuredClone(vesselsRenderInput.snapshot);
refreshingVessels.sources.vessels = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "transiently-unavailable",
  reason: "refreshing",
  sourceUpdatedAt: null,
};
// vessels uniquely share both transient source states with schedule families
if (!accepted(warmingVessels) || !accepted(refreshingVessels)) {
  throw new Error("Canonical TypeScript rejected transient public vessels");
}
// ticket and alert guidance fixtures close the two anonymous guidance schemas
if (
  !accepted(ticketGuidanceRenderInput.snapshot) ||
  !accepted(alertGuidanceRenderInput.snapshot)
) {
  throw new Error("Canonical TypeScript rejected a complete guidance fixture");
}
const unavailableScanner = structuredClone(ticketGuidanceRenderInput.snapshot);
unavailableScanner.sources.ticketGuidance.value.capabilities.barcodeScanner =
  "unavailable";
// scanner availability is the only two-state ticket capability rendered publicly
if (!accepted(unavailableScanner)) {
  throw new Error("Canonical TypeScript rejected unavailable scanner guidance");
}
// both nonempty leaderboard families must retain their exact public projections
if (
  !accepted(leaderboardIndexRenderInput.snapshot) ||
  !accepted(leaderboardRenderInput.snapshot)
) {
  throw new Error("Canonical TypeScript rejected a complete leaderboard fixture");
}
const emptyLeaderboardIndex = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
emptyLeaderboardIndex.sources.leaderboardIndex = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "empty",
  sourceUpdatedAt: "2026-07-28T12:00:00.000Z",
  value: { defaultPeriod: "all", entities: [] },
};
const emptyLeaderboard = structuredClone(leaderboardRenderInput.snapshot);
emptyLeaderboard.sources.leaderboard = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "empty",
  sourceUpdatedAt: "2026-07-28T12:00:00.000Z",
  value: {
    entity: { id: "", kind: "system", label: "" },
    entityId: "",
    period: "all",
    ranks: [],
  },
};
// leaderboard emptiness uses exact sentinel payloads while retaining nullable source time
if (!accepted(emptyLeaderboardIndex) || !accepted(emptyLeaderboard)) {
  throw new Error("Canonical TypeScript rejected canonical empty leaderboards");
}
// disabled publication and vessel detail fixtures cover the other loader branches
if (
  !accepted(disabledLeaderboardIndexRenderInput.snapshot) ||
  !accepted(disabledLeaderboardRenderInput.snapshot) ||
  !accepted(vesselLeaderboardRenderInput.snapshot)
) {
  throw new Error("Canonical TypeScript rejected a publication-policy fixture");
}
const noindexLeaderboardIndex = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
noindexLeaderboardIndex.indexability = "noindex";
noindexLeaderboardIndex.metadata.robots = "noindex,follow";
const noindexLeaderboard = structuredClone(leaderboardRenderInput.snapshot);
noindexLeaderboard.indexability = "noindex";
noindexLeaderboard.metadata.robots = "noindex,follow";
// the hidden public-content gate permits either indexability for enabled snapshots
if (!accepted(noindexLeaderboardIndex) || !accepted(noindexLeaderboard)) {
  throw new Error("Canonical TypeScript rejected hidden-gate noindex parity");
}
const producerAccepted = [
  leaderboardIndexRenderInput.snapshot,
  noindexLeaderboardIndex,
  emptyLeaderboardIndex,
  disabledLeaderboardIndexRenderInput.snapshot,
  leaderboardRenderInput.snapshot,
  noindexLeaderboard,
  disabledLeaderboardRenderInput.snapshot,
  vesselLeaderboardRenderInput.snapshot,
];
// every reachable publication branch must satisfy the source-derived policy
for (const snapshot of producerAccepted) {
  // structural and producer policy validation must agree for reachable output
  if (!accepted(snapshot) || !acceptedByLeaderboardProducer(snapshot)) {
    throw new Error("Leaderboard producer oracle rejected a reachable snapshot");
  }
}

const staleLeaderboardFeature = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
staleLeaderboardFeature.sources.features.outcome = "stale-usable";
staleLeaderboardFeature.sources.features.sourceUpdatedAt =
  "2026-07-28T12:00:00.000Z";
const unavailableLeaderboardIndex = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
unavailableLeaderboardIndex.sources.leaderboardIndex = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "authoritatively-unavailable",
  reason: "source-unavailable",
  sourceUpdatedAt: null,
};
const unavailableLeaderboardNotices = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
unavailableLeaderboardNotices.sources.notices = {
  observedAt: "2026-07-28T12:00:00.000Z",
  outcome: "authoritatively-unavailable",
  reason: "source-unavailable",
  sourceUpdatedAt: null,
};
const disabledLeaderboardWithData = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
disabledLeaderboardWithData.sources.features.value.leaderboardsEnabled = false;
disabledLeaderboardWithData.indexability = "noindex";
disabledLeaderboardWithData.metadata.robots = "noindex,follow";
const indexableDisabledLeaderboard = structuredClone(
  disabledLeaderboardIndexRenderInput.snapshot
);
indexableDisabledLeaderboard.indexability = "indexable";
indexableDisabledLeaderboard.metadata.robots = "index,follow";
const dynamicDisabledLeaderboard = structuredClone(
  disabledLeaderboardRenderInput.snapshot
);
dynamicDisabledLeaderboard.metadata.title =
  leaderboardRenderInput.snapshot.metadata.title;
const emptyEnabledLeaderboard = structuredClone(
  disabledLeaderboardRenderInput.snapshot
);
emptyEnabledLeaderboard.sources.features.value.leaderboardsEnabled = true;
const wrongTerminalEntityId = structuredClone(leaderboardRenderInput.snapshot);
wrongTerminalEntityId.sources.leaderboard.value.entity.id = "14";
const wrongTerminalPayloadId = structuredClone(leaderboardRenderInput.snapshot);
wrongTerminalPayloadId.sources.leaderboard.value.entityId = "14";
const wrongTerminalKind = structuredClone(leaderboardRenderInput.snapshot);
wrongTerminalKind.sources.leaderboard.value.entity.kind = "vessel";
const wrongTerminalLabel = structuredClone(leaderboardRenderInput.snapshot);
wrongTerminalLabel.sources.leaderboard.value.entity.label = "Mukilteo";
const wrongTerminalTitle = structuredClone(leaderboardRenderInput.snapshot);
wrongTerminalTitle.metadata.title = "Wrong terminal leaderboard";
const wrongTerminalDescription = structuredClone(
  leaderboardRenderInput.snapshot
);
wrongTerminalDescription.metadata.description =
  "Wrong terminal leaderboard description";
const wrongVesselKind = structuredClone(vesselLeaderboardRenderInput.snapshot);
wrongVesselKind.sources.leaderboard.value.entity.kind = "terminal";
const wrongVesselTitle = structuredClone(vesselLeaderboardRenderInput.snapshot);
wrongVesselTitle.metadata.title = "Wrong vessel leaderboard";
const producerRejected = [
  staleLeaderboardFeature,
  unavailableLeaderboardIndex,
  unavailableLeaderboardNotices,
  disabledLeaderboardWithData,
  indexableDisabledLeaderboard,
  dynamicDisabledLeaderboard,
  emptyEnabledLeaderboard,
  wrongTerminalEntityId,
  wrongTerminalPayloadId,
  wrongTerminalKind,
  wrongTerminalLabel,
  wrongTerminalTitle,
  wrongTerminalDescription,
  wrongVesselKind,
  wrongVesselTitle,
];
// source-incoherent cases remain structurally valid but unreachable from the loader
for (const snapshot of producerRejected) {
  // preserve the distinction between whole-schema and producer-policy validity
  if (!accepted(snapshot)) {
    throw new Error("Canonical TypeScript rejected a structural producer case");
  }
  // reject every combination the canonical loader cannot publish
  if (acceptedByLeaderboardProducer(snapshot)) {
    throw new Error("Leaderboard producer oracle accepted an unreachable snapshot");
  }
}

const deterministicFixedOffsetIso = [
  "2026-07-28t12:00:00z",
  "2026-07-28T12+07",
  "2026-07-28T1200+0730",
  "2026-07-28T12:00:00-07:30",
  "2026-07-28T120000,123+0000",
  "2026T12Z",
  "2026-07T12Z",
  "202607T12Z",
  "2026-0728T12Z",
  "202607-28T12Z",
  "20260728T120000Z",
  "+0020260728T12Z",
  "-000001-01-01T00:00Z",
  "2026-W31-2T12:00Z",
  "2026W312T1200+00",
  "2026-W31T12Z",
  "2026-W311T12Z",
  "2026-209T12:00Z",
  "2026209T1200Z",
  "2026-07-28T24:00:00.0001Z",
  "2026-07-28T12:00+99:99",
  "+275760-09-13T00+99:99",
  "+275760-09-13T00-00:01",
  "-271821-04-20T00+00:01",
];
// prove the broadened dependency-free grammar against the actual Luxon validator
for (const value of deterministicFixedOffsetIso) {
  const snapshot = structuredClone(homeRenderInput.snapshot);
  snapshot.renderedAt = value;
  // every deterministic vector must remain accepted by canonical TypeScript
  if (!accepted(snapshot)) {
    throw new Error(`Canonical TypeScript rejected deterministic ISO: ${value}`);
  }
}
const unresolvedZoneIso = [
  "2026-07-28",
  "2026-07-28T12:00",
  "12:00Z",
  "2026-07-28T12:00[America/Los_Angeles]",
  "2026-07-28T12:00-07:00[America/Los_Angeles]",
  "2026-07-28T12:00Z[UTC]",
];
// record canonical acceptance without granting a handwritten system-zone fallback
for (const value of unresolvedZoneIso) {
  const snapshot = structuredClone(homeRenderInput.snapshot);
  snapshot.renderedAt = value;
  // the unresolved inventory must reflect current Luxon behavior on this host
  if (!accepted(snapshot)) {
    throw new Error(`Canonical TypeScript rejected unresolved ISO: ${value}`);
  }
}
const invalidFixedOffsetIso = [
  "2026-02-30T12Z",
  "2021-W53-1T12Z",
  "2026-W54-1T12Z",
  "2026-366T12Z",
  "2026-07-28T24:01Z",
  "+275760-09-14T00Z",
  "+275760-09-13T00:00:00.001Z",
  "-271821-04-19T23:59:59.999Z",
  "2026-07-28T12:00+7",
  "2026-07-28T12:00+070",
  "2026-07-28T12:00+07:0",
  "2026-07-28T12:00+07:000",
  "2026-07-28T12:30:30.1234567890123456789012345678901Z",
  "2026-07-28T12:30:30.999999999999999999999999999999Z",
  "2026-w31-2T12Z",
];
// verify the negative grammar and JavaScript Date boundary against Luxon
for (const value of invalidFixedOffsetIso) {
  const snapshot = structuredClone(homeRenderInput.snapshot);
  snapshot.renderedAt = value;
  // no canonically invalid spelling may become a Rust compatibility path
  if (accepted(snapshot)) {
    throw new Error(`Canonical TypeScript accepted invalid ISO: ${value}`);
  }
}

const forbidden = structuredClone(renderInput.snapshot);
forbidden.sources.terminals = { value: [{ dataValues: {} }] };
const missingSources = structuredClone(renderInput.snapshot);
delete missingSources.sources;
const wrongVersion = structuredClone(renderInput.snapshot);
wrongVersion.version = 5;
const extraMetadata = structuredClone(renderInput.snapshot);
extraMetadata.metadata.unexpected = true;
const wrongNotFoundTitle = structuredClone(renderInput.snapshot);
wrongNotFoundTitle.metadata.title = "Wrong";
const missingEditorial = structuredClone(aboutRenderInput.snapshot);
missingEditorial.sources = {};
const extraAboutSource = structuredClone(aboutRenderInput.snapshot);
extraAboutSource.sources.notices = {};
const wrongStatusTitle = structuredClone(statusRenderInput.snapshot);
wrongStatusTitle.metadata.title = "Wrong";
const missingStatusSource = structuredClone(statusRenderInput.snapshot);
delete missingStatusSource.sources.schedule;
const invalidFeature = structuredClone(homeRenderInput.snapshot);
invalidFeature.sources.features.value.leaderboardsEnabled = "true";
const invalidTerminal = structuredClone(homeRenderInput.snapshot);
invalidTerminal.sources.terminals.value[0].location.longitude = null;
const invalidNotices = structuredClone(homeRenderInput.snapshot);
invalidNotices.sources.notices.outcome = "transiently-unavailable";
const invalidAd = structuredClone(homeRenderInput.snapshot);
invalidAd.sources.ad.value.creative.user = { id: "private" };
const invalidEditorial = structuredClone(aboutRenderInput.snapshot);
invalidEditorial.sources.editorial.value.release.publishedAt = "not-an-iso-time";
const invalidWsf = structuredClone(statusRenderInput.snapshot);
invalidWsf.sources.wsf.value.offline = "false";
const invalidEmptyNotices = structuredClone(homeRenderInput.snapshot);
invalidEmptyNotices.sources.notices.outcome = "empty";
const invalidStaleFeatures = structuredClone(homeRenderInput.snapshot);
invalidStaleFeatures.sources.features.outcome = "stale-usable";
const missingSlotField = structuredClone(scheduleRenderInput.snapshot);
delete missingSlotField.sources.schedule.value.schedule.slots[0].wuid;
const invalidCancellation = structuredClone(scheduleRenderInput.snapshot);
invalidCancellation.sources.schedule.value.schedule.slots[0].cancellationReason =
  "weather";
const missingVesselField = structuredClone(scheduleRenderInput.snapshot);
delete missingVesselField.sources.schedule.value.schedule.slots[0].vessel.speed;
const invalidCrossing = structuredClone(scheduleRenderInput.snapshot);
invalidCrossing.sources.schedule.value.schedule.slots[0].crossing.departureDelta =
  "late";
const invalidEstimate = structuredClone(scheduleRenderInput.snapshot);
invalidEstimate.sources.schedule.value.schedule.slots[0].estimate.fullRisk =
  "certain";
const invalidFactor = structuredClone(scheduleRenderInput.snapshot);
invalidFactor.sources.schedule.value.schedule.slots[0].estimate.factors[0].impact =
  "unknown";
const invalidTide = structuredClone(scheduleRenderInput.snapshot);
invalidTide.sources.schedule.value.schedule.slots[0].tide.waterLevelM =
  "high";
const missingWeatherField = structuredClone(scheduleRenderInput.snapshot);
delete missingWeatherField.sources.schedule.value.schedule.slots[0].weather
  .windSpeedKmh;
const invalidTransientTime = structuredClone(scheduleRenderInput.snapshot);
invalidTransientTime.sources.nextSchedule.sourceUpdatedAt =
  "2026-07-28T12:00:00.000Z";
const missingTerminalField = structuredClone(routeRenderInput.snapshot);
delete missingTerminalField.sources.route.value.terminal.hasFood;
const invalidTerminalInfo = structuredClone(routeRenderInput.snapshot);
invalidTerminalInfo.sources.route.value.terminal.info.unreviewed = "private";
const invalidBulletin = structuredClone(routeRenderInput.snapshot);
invalidBulletin.sources.route.value.terminal.bulletins[0].level = "urgent";
const invalidCameraOwner = structuredClone(routeRenderInput.snapshot);
delete invalidCameraOwner.sources.route.value.terminal.cameras[0].owner.url;
const invalidCameraImage = structuredClone(routeRenderInput.snapshot);
invalidCameraImage.sources.route.value.terminal.cameras[0].image.height = null;
const invalidMateIdentity = structuredClone(routeRenderInput.snapshot);
invalidMateIdentity.sources.route.value.terminal.mates[0].slug = "mukilteo";
const invalidTopologyDate = structuredClone(routeRenderInput.snapshot);
invalidTopologyDate.sources.route.value.terminal.routes["5-14"].date =
  "2026-02-30";
const invalidGalleyDays = structuredClone(routeRenderInput.snapshot);
invalidGalleyDays.sources.route.value.terminal.routes["5-14"].galleyHours[0].days =
  ["Monday"];
const invalidTerminalIds = structuredClone(routeRenderInput.snapshot);
invalidTerminalIds.sources.route.value.terminal.routes["5-14"].terminalIds =
  [5, 14];
const invalidWaitTime = structuredClone(routeRenderInput.snapshot);
invalidWaitTime.sources.route.value.terminal.waitTimes[0].time = null;
const invalidEmptyRoute = structuredClone(routeRenderInput.snapshot);
invalidEmptyRoute.sources.route.outcome = "empty";
const missingTopLevelBulletinField = structuredClone(
  bulletinsRenderInput.snapshot
);
delete missingTopLevelBulletinField.sources.bulletins.value[0].bodyHTML;
const invalidTopLevelBulletinLevel = structuredClone(
  bulletinsRenderInput.snapshot
);
invalidTopLevelBulletinLevel.sources.bulletins.value[0].level = "urgent";
const invalidTopLevelBulletinUrl = structuredClone(
  bulletinsRenderInput.snapshot
);
invalidTopLevelBulletinUrl.sources.bulletins.value[0].url = null;
const invalidEmptyBulletins = structuredClone(bulletinsRenderInput.snapshot);
invalidEmptyBulletins.sources.bulletins.outcome = "empty";
const missingCameraFrameField = structuredClone(cameraFramesRenderInput.snapshot);
delete missingCameraFrameField.sources.cameraFrames.value.frames["camera-1"]
  .checkedAt;
const invalidCameraFrameStatus = structuredClone(cameraFramesRenderInput.snapshot);
invalidCameraFrameStatus.sources.cameraFrames.value.frames["camera-1"].status =
  "stale";
const invalidCameraFrameToken = structuredClone(cameraFramesRenderInput.snapshot);
invalidCameraFrameToken.sources.cameraFrames.value.frames["camera-1"].frameToken =
  1;
const invalidCameraFrameSourceTime = structuredClone(
  cameraFramesRenderInput.snapshot
);
invalidCameraFrameSourceTime.sources.cameraFrames.value.sourceUpdatedAt =
  "2026-07-28T12:00:00.000Z";
const privateCameraFrameError = structuredClone(cameraFramesRenderInput.snapshot);
privateCameraFrameError.sources.cameraFrames.value.frames["camera-2"].error =
  "provider detail";
const invalidEmptyCameraFrames = structuredClone(cameraFramesRenderInput.snapshot);
invalidEmptyCameraFrames.sources.cameraFrames.outcome = "empty";
const missingFareCatalogField = structuredClone(faresRenderInput.snapshot);
delete missingFareCatalogField.sources.fares.value.catalog.collectionDescription;
const invalidFareDirectionFlag = structuredClone(faresRenderInput.snapshot);
invalidFareDirectionFlag.sources.fares.value.catalog.fares[0].directionIndependent =
  "false";
const invalidFareFlushDate = structuredClone(faresRenderInput.snapshot);
invalidFareFlushDate.sources.fares.value.catalog.freshness.sourceCacheFlushDate =
  1;
const invalidFareTripDate = structuredClone(faresRenderInput.snapshot);
invalidFareTripDate.sources.fares.value.catalog.request.tripDate = "2026-02-30";
const negativeDefaultFare = structuredClone(faresRenderInput.snapshot);
negativeDefaultFare.sources.fares.value.defaultRates.passenger.oneWay.amount = -1;
const nonzeroNoFareRate = structuredClone(faresRenderInput.snapshot);
nonzeroNoFareRate.sources.fares.value.defaultRates.standardVehicle.oneWay.amount =
  1;
const extraDefaultFareCategory = structuredClone(faresRenderInput.snapshot);
extraDefaultFareCategory.sources.fares.value.defaultRates.bicycle = {
  oneWay: null,
  roundTrip: null,
};
const mismatchedFareState = structuredClone(faresRenderInput.snapshot);
mismatchedFareState.sources.fares.value.state = "no-fare";
const invalidEmptyFares = structuredClone(faresRenderInput.snapshot);
invalidEmptyFares.sources.fares.outcome = "empty";
const missingNoFareUrl = structuredClone(noFareRenderInput.snapshot);
delete missingNoFareUrl.sources.fares.value.noFare.sourceUrl;
const invalidNoFareKind = structuredClone(noFareRenderInput.snapshot);
invalidNoFareKind.sources.fares.value.noFare.kind = "catalog";
const nullDefaultFareRates = structuredClone(noFareRenderInput.snapshot);
nullDefaultFareRates.sources.fares.value.defaultRates = null;
const missingPublicVesselField = structuredClone(vesselsRenderInput.snapshot);
delete missingPublicVesselField.sources.vessels.value[0].inService;
const nullVesselHeading = structuredClone(vesselsRenderInput.snapshot);
nullVesselHeading.sources.vessels.value[0].heading = null;
const missingVesselLongitude = structuredClone(vesselsRenderInput.snapshot);
delete missingVesselLongitude.sources.vessels.value[0].location.longitude;
const privateVesselError = structuredClone(vesselsRenderInput.snapshot);
privateVesselError.sources.vessels.value[0].error = "provider detail";
const invalidEmptyVessels = structuredClone(vesselsRenderInput.snapshot);
invalidEmptyVessels.sources.vessels.outcome = "empty";
const invalidTransientVesselTime = structuredClone(warmingVessels);
invalidTransientVesselTime.sources.vessels.sourceUpdatedAt =
  "2026-07-28T12:00:00.000Z";
const invalidTransientVesselReason = structuredClone(warmingVessels);
invalidTransientVesselReason.sources.vessels.reason = "unavailable";
const missingTicketCapability = structuredClone(ticketGuidanceRenderInput.snapshot);
delete missingTicketCapability.sources.ticketGuidance.value.capabilities
  .barcodeScanner;
const invalidTicketScanner = structuredClone(ticketGuidanceRenderInput.snapshot);
invalidTicketScanner.sources.ticketGuidance.value.capabilities.barcodeScanner =
  "native";
const invalidSavedTickets = structuredClone(ticketGuidanceRenderInput.snapshot);
invalidSavedTickets.sources.ticketGuidance.value.capabilities.savedTickets = true;
const extraTicketCapability = structuredClone(ticketGuidanceRenderInput.snapshot);
extraTicketCapability.sources.ticketGuidance.value.capabilities.serverRendering =
  true;
const nullTicketGuidanceBody = structuredClone(
  ticketGuidanceRenderInput.snapshot
);
nullTicketGuidanceBody.sources.ticketGuidance.value.guidance.body = null;
const invalidEmptyTicketGuidance = structuredClone(
  ticketGuidanceRenderInput.snapshot
);
invalidEmptyTicketGuidance.sources.ticketGuidance.outcome = "empty";
const missingAlertGuidanceTitle = structuredClone(
  alertGuidanceRenderInput.snapshot
);
delete missingAlertGuidanceTitle.sources.alertGuidance.value.title;
const extraAlertGuidanceField = structuredClone(alertGuidanceRenderInput.snapshot);
extraAlertGuidanceField.sources.alertGuidance.value.href = "/account";
const invalidEmptyAlertGuidance = structuredClone(
  alertGuidanceRenderInput.snapshot
);
invalidEmptyAlertGuidance.sources.alertGuidance.outcome = "empty";
const invalidLeaderboardDefaultPeriod = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
invalidLeaderboardDefaultPeriod.sources.leaderboardIndex.value.defaultPeriod =
  "day";
const missingLeaderboardEntityLabel = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
delete missingLeaderboardEntityLabel.sources.leaderboardIndex.value.entities[0]
  .label;
const invalidLeaderboardEntityKind = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
invalidLeaderboardEntityKind.sources.leaderboardIndex.value.entities[0].kind =
  "route";
const extraLeaderboardEntityField = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
extraLeaderboardEntityField.sources.leaderboardIndex.value.entities[0].slug =
  "all";
const invalidEmptyLeaderboardIndex = structuredClone(
  leaderboardIndexRenderInput.snapshot
);
invalidEmptyLeaderboardIndex.sources.leaderboardIndex.outcome = "empty";
const wrongEmptyLeaderboardIndex = structuredClone(emptyLeaderboardIndex);
wrongEmptyLeaderboardIndex.sources.leaderboardIndex.value.defaultPeriod = "week";
const missingLeaderboardEntityId = structuredClone(leaderboardRenderInput.snapshot);
delete missingLeaderboardEntityId.sources.leaderboard.value.entityId;
const invalidLeaderboardPeriod = structuredClone(leaderboardRenderInput.snapshot);
invalidLeaderboardPeriod.sources.leaderboard.value.period = "day";
const invalidLeaderboardRank = structuredClone(leaderboardRenderInput.snapshot);
invalidLeaderboardRank.sources.leaderboard.value.ranks[0].rank = "first";
const nullSupporterBadge = structuredClone(leaderboardRenderInput.snapshot);
nullSupporterBadge.sources.leaderboard.value.ranks[0].supporterBadge = null;
const extraLeaderboardRankField = structuredClone(leaderboardRenderInput.snapshot);
extraLeaderboardRankField.sources.leaderboard.value.ranks[0].avatarUrl =
  "https://example.test/avatar";
const invalidEmptyLeaderboard = structuredClone(leaderboardRenderInput.snapshot);
invalidEmptyLeaderboard.sources.leaderboard.outcome = "empty";
const wrongEmptyLeaderboard = structuredClone(emptyLeaderboard);
wrongEmptyLeaderboard.sources.leaderboard.value.entity.kind = "terminal";
const reorderedEmptyNotices = structuredClone(emptyNotices);
reorderedEmptyNotices.sources.notices.value = {
  maintenance: { enabled: false, message: "" },
  announcements: [],
};
const reorderedEmptyMaintenance = structuredClone(emptyNotices);
reorderedEmptyMaintenance.sources.notices.value.maintenance = {
  message: "",
  enabled: false,
};
const reorderedEmptyCameraFrames = structuredClone(emptyCameraFrames);
reorderedEmptyCameraFrames.sources.cameraFrames.value = {
  sourceUpdatedAt: null,
  frames: {},
};
const reorderedEmptyLeaderboardIndex = structuredClone(emptyLeaderboardIndex);
reorderedEmptyLeaderboardIndex.sources.leaderboardIndex.value = {
  entities: [],
  defaultPeriod: "all",
};
const reorderedEmptyLeaderboardEntity = structuredClone(emptyLeaderboard);
reorderedEmptyLeaderboardEntity.sources.leaderboard.value.entity = {
  kind: "system",
  id: "",
  label: "",
};
const reorderedEmptyLeaderboard = structuredClone(emptyLeaderboard);
reorderedEmptyLeaderboard.sources.leaderboard.value = {
  entityId: "",
  entity: { id: "", kind: "system", label: "" },
  period: "all",
  ranks: [],
};

const rejected = [
  forbidden,
  missingSources,
  wrongVersion,
  extraMetadata,
  wrongNotFoundTitle,
  missingEditorial,
  extraAboutSource,
  wrongStatusTitle,
  missingStatusSource,
  invalidFeature,
  invalidTerminal,
  invalidNotices,
  invalidAd,
  invalidEditorial,
  invalidWsf,
  invalidEmptyNotices,
  invalidStaleFeatures,
  missingSlotField,
  invalidCancellation,
  missingPublicVesselField,
  invalidCrossing,
  invalidEstimate,
  invalidFactor,
  invalidTide,
  missingWeatherField,
  invalidTransientTime,
  missingTerminalField,
  invalidTerminalInfo,
  invalidBulletin,
  invalidCameraOwner,
  invalidCameraImage,
  invalidMateIdentity,
  invalidTopologyDate,
  invalidGalleyDays,
  invalidTerminalIds,
  invalidWaitTime,
  invalidEmptyRoute,
  missingTopLevelBulletinField,
  invalidTopLevelBulletinLevel,
  invalidTopLevelBulletinUrl,
  invalidEmptyBulletins,
  missingCameraFrameField,
  invalidCameraFrameStatus,
  invalidCameraFrameToken,
  invalidCameraFrameSourceTime,
  privateCameraFrameError,
  invalidEmptyCameraFrames,
  missingFareCatalogField,
  invalidFareDirectionFlag,
  invalidFareFlushDate,
  invalidFareTripDate,
  negativeDefaultFare,
  nonzeroNoFareRate,
  extraDefaultFareCategory,
  mismatchedFareState,
  invalidEmptyFares,
  missingNoFareUrl,
  invalidNoFareKind,
  nullDefaultFareRates,
  missingVesselField,
  nullVesselHeading,
  missingVesselLongitude,
  privateVesselError,
  invalidEmptyVessels,
  invalidTransientVesselTime,
  invalidTransientVesselReason,
  missingTicketCapability,
  invalidTicketScanner,
  invalidSavedTickets,
  extraTicketCapability,
  nullTicketGuidanceBody,
  invalidEmptyTicketGuidance,
  missingAlertGuidanceTitle,
  extraAlertGuidanceField,
  invalidEmptyAlertGuidance,
  invalidLeaderboardDefaultPeriod,
  missingLeaderboardEntityLabel,
  invalidLeaderboardEntityKind,
  extraLeaderboardEntityField,
  invalidEmptyLeaderboardIndex,
  wrongEmptyLeaderboardIndex,
  missingLeaderboardEntityId,
  invalidLeaderboardPeriod,
  invalidLeaderboardRank,
  nullSupporterBadge,
  extraLeaderboardRankField,
  invalidEmptyLeaderboard,
  wrongEmptyLeaderboard,
  reorderedEmptyNotices,
  reorderedEmptyMaintenance,
  reorderedEmptyCameraFrames,
  reorderedEmptyLeaderboardIndex,
  reorderedEmptyLeaderboardEntity,
  reorderedEmptyLeaderboard,
];
// require all source-grounding mutations to fail the canonical validator
for (const snapshot of rejected) {
  // any accepted mutation would invalidate the Rust boundary's source grounding
  if (accepted(snapshot)) {
    throw new Error("Canonical TypeScript accepted an invalid oracle case");
  }
}

process.stdout.write(
  `Canonical TypeScript snapshot oracle accepted 32 fixtures and rejected ${rejected.length}; leaderboard producer policy rejected ${producerRejected.length}; deterministic ISO accepted ${deterministicFixedOffsetIso.length}, unresolved zones ${unresolvedZoneIso.length}, invalid ISO rejected ${invalidFixedOffsetIso.length}\n`
);
