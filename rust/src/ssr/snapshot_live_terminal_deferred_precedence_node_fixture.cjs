"use strict";

const assert = require("node:assert/strict");
const htmlToText = require("html-to-text");

let activeTrace = [];
let converterFailure = null;
const actualConvert = htmlToText.convert;
// retain the installed converter except for one explicit injected dependency failure.
htmlToText.convert = (html, options) => {
  const marker = String(html).match(/fixture-([a-z-]+)/)?.[1] ?? "unknown";
  activeTrace.push(`convert:${marker}`);
  // reject only the exact case-selected converter call.
  if (marker === converterFailure) {
    throw new Error("injected converter failure");
  }
  return actualConvert(html, options);
};

const {
  PublicSsrTransientFailure,
  createPublicSsrCanonicalResolver,
  createPublicSsrSnapshotLoader,
} = require("../../../server/ssr/publicSnapshot.ts");

const fixedClock = new Date("2026-11-24T18:00:00Z");
const routeDate = "2026-11-24";
const nextRouteDate = "2026-11-25";

// build one complete actual Terminal-shaped record with observable converter fields.
function terminal(id, abbreviation, name, mateIds, label) {
  return {
    abbreviation,
    bulletins: [],
    cameras: [],
    hasElevator: false,
    hasFood: false,
    hasOverheadLoading: false,
    hasRestroom: true,
    hasWaitingRoom: true,
    id,
    info: { airport: `<p>fixture-${label}-info</p>` },
    location: {
      address: null,
      latitude: 47.9,
      link: null,
      longitude: -122.3,
    },
    mates: mateIds.map((mateId) => ({
      abbreviation: mateId === "5" ? "CLI" : "MUK",
      id: mateId,
      name: mateId === "5" ? "Clinton" : "Mukilteo",
    })),
    name,
    popularity: 0.5,
    routes: {},
    terminalUrl: null,
    vesselWatchUrl: null,
    waitTimes: [
      {
        description: `<p>fixture-${label}-wait</p>`,
        time: 1_785_000_000,
        title: `${abbreviation} wait`,
      },
    ],
  };
}

// create the exact top-level pair read independently by routeSeed.
function terminals(malformed) {
  const all = {
    5: terminal("5", "CLI", "Clinton", ["14"], "terminal"),
    14: terminal("14", "MUK", "Mukilteo", [], "mate"),
  };
  const target = all["5"];
  // each malformed mode remains representable in JavaScript until final validation.
  if (malformed === "coordinate") {
    target.location.latitude = undefined;
  } else if (malformed === "static") {
    delete target.popularity;
  } else if (malformed === "camera") {
    target.cameras = [{ id: "partial-camera" }];
  } else {
    assert.fail(`unknown malformed mode: ${malformed}`);
  }
  return all;
}

// observe one full actual loader run and its typed failure precedence.
async function observe({ malformed, failConverter = null, failSource = null }) {
  activeTrace = [];
  converterFailure = failConverter;
  const all = terminals(malformed);
  const url = new URL(`/clinton?date=${routeDate}`, "https://ferry.fyi");
  const canonical = await createPublicSsrCanonicalResolver({
    // canonical admission performs its own terminal-directory read.
    async getTerminals() {
      activeTrace.push("canonical-directory");
      return all;
    },
  })(url);
  assert.equal(canonical.classification, "eligible");
  assert.ok(canonical.adPlacementBinding);

  // reject only the selected downstream source after recording every invocation.
  const source = (name) => {
    activeTrace.push(name);
    // injected service errors are normalized by the actual loader.
    if (name === failSource) {
      throw new Error(`injected ${name} failure`);
    }
  };
  let scheduleIndex = 0;
  const services = {
    async getAdCreative() {
      assert.fail("canonical ad binding must retain the injected creative");
    },
    async getContent() {
      source("notices");
      return {
        announcements: [],
        maintenance: { enabled: false, message: "" },
      };
    },
    async getSchedule(request) {
      const name = scheduleIndex === 0 ? "schedule-current" : "schedule-next";
      scheduleIndex += 1;
      assert.equal(request.arrivingId, "14");
      assert.equal(request.departingId, "5");
      assert.equal(
        request.date,
        name === "schedule-current" ? routeDate : nextRouteDate
      );
      source(name);
      return { status: "not-found" };
    },
    async getTerminals() {
      activeTrace.push("snapshot-directory");
      return all;
    },
    async getWsfStatus() {
      source("wsf");
      return { offline: false };
    },
  };
  const load = createPublicSsrSnapshotLoader({
    monotonicClock: () => 0,
    services,
  });
  try {
    await load({
      absoluteUrl: url.toString(),
      adServingBinding: {
        ...canonical.adPlacementBinding,
        creative: null,
      },
      fixedClock,
    });
    assert.fail("malformed route source must not publish");
  } catch (error) {
    // converter failures happen during routeSeed before any branch source starts.
    if (failConverter) {
      assert.ok(error instanceof PublicSsrTransientFailure);
      assert.equal(error.source, "route");
      return { failure: "route", trace: activeTrace };
    }
    // downstream service failure wins before final snapshot validation.
    if (failSource) {
      assert.ok(error instanceof PublicSsrTransientFailure);
      assert.equal(
        error.source,
        failSource.startsWith("schedule") ? "schedule" : failSource
      );
      return { failure: error.source, trace: activeTrace };
    }
    // otherwise the exact final validator rejects the malformed route payload.
    assert.equal(error?.message, "Invalid public SSR snapshot sources: route");
    return { failure: "final-integrity", trace: activeTrace };
  }
}

// freeze malformed-shape and earlier-failure ordering as compact exact rows.
async function main() {
  const cases = [
    { name: "coordinate-final", malformed: "coordinate" },
    { name: "static-final", malformed: "static" },
    { name: "camera-final", malformed: "camera" },
    {
      name: "coordinate-mate-converter",
      malformed: "coordinate",
      failConverter: "mate-info",
    },
    {
      name: "camera-terminal-converter",
      malformed: "camera",
      failConverter: "terminal-info",
    },
    {
      name: "static-notices-failure",
      malformed: "static",
      failSource: "notices",
    },
    {
      name: "camera-schedule-failure",
      malformed: "camera",
      failSource: "schedule-current",
    },
  ];
  // retain case order for future byte comparison with Rust traces.
  for (const value of cases) {
    const result = await observe(value);
    process.stdout.write(
      `DEFERRED_TERMINAL_CASE ${value.name}\t${result.failure}\t${result.trace.join(",")}\n`
    );
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
