"use strict";

const assert = require("node:assert/strict");
const htmlToText = require("html-to-text");

let trace = [];
let failConverter = false;
const actualConvert = htmlToText.convert;
// preserve the installed converter except for the explicitly selected failure
htmlToText.convert = (html, options) => {
  trace.push(`convert:${html}`);
  // converter rejection must occur before either frame or notice startup
  if (failConverter) {
    throw new Error("injected converter failure");
  }
  return actualConvert(html, options);
};

const {
  PublicSsrTransientFailure,
  createPublicSsrCanonicalResolver,
  createPublicSsrSnapshotLoader,
} = require("../../../server/ssr/publicSnapshot.ts");

// build a complete source terminal with observable information work
function terminal(id, abbreviation, name, mate, label) {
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
    info: { ada: `${label}-info` },
    location: { address: null, latitude: 47.9, link: null, longitude: -122.3 },
    mates: [mate],
    name,
    popularity: 0.5,
    routes: {},
    terminalUrl: null,
    vesselWatchUrl: null,
    waitTimes: [],
  };
}

// use actual loader route selection and raw partial camera records
async function observe(name) {
  trace = [];
  failConverter = name === "converter";
  const all = {
    5: terminal(
      "5",
      "CLI",
      "Clinton",
      { id: "14", abbreviation: "MUK", name: "Mukilteo" },
      "terminal"
    ),
    14: terminal(
      "14",
      "MUK",
      "Mukilteo",
      { id: "5", abbreviation: "CLI", name: "Clinton" },
      "mate"
    ),
  };
  // both real identifiers survive malformed public camera fields
  all["5"].cameras = [{ id: "camera-b" }, { id: "camera-a" }];
  const url = new URL("/clinton/cameras", "https://ferry.fyi");
  const canonical = await createPublicSsrCanonicalResolver({
    async getTerminals() {
      return all;
    },
  })(url);
  assert.equal(canonical.classification, "eligible");
  assert.ok(canonical.adPlacementBinding);
  const services = {
    async getAdCreative() {
      assert.fail("injected creative custody must not reread ads");
    },
    async getTerminals() {
      trace.push("select:clinton:-");
      return all;
    },
    async getCameraFrames(ids) {
      assert.deepEqual(ids, ["camera-b", "camera-a"]);
      trace.push(`start-frames:${ids.join(",")}`);
      // reject only the frame source after recording its exact arguments
      if (name === "group") {
        throw new Error("injected frames failure");
      }
      return { frames: {}, sourceUpdatedAt: null };
    },
    async getContent() {
      trace.push("start-notices");
      return {
        announcements: [],
        maintenance: { enabled: false, message: "" },
      };
    },
  };
  const load = createPublicSsrSnapshotLoader({
    monotonicClock: () => 0,
    services,
  });
  let failure;
  try {
    await load({
      absoluteUrl: url.toString(),
      adServingBinding: { ...canonical.adPlacementBinding, creative: null },
      fixedClock: new Date(1_775_000_000_000),
    });
    assert.fail("partial camera terminal must not publish");
  } catch (error) {
    // route or frame dependency rejection must beat final terminal validation
    if (name === "converter" || name === "group") {
      assert.ok(error instanceof PublicSsrTransientFailure);
      assert.equal(
        error.source,
        name === "converter" ? "route" : "cameraFrames"
      );
      failure = "unavailable";
    } else {
      assert.equal(
        error?.message,
        "Invalid public SSR snapshot sources: route"
      );
      failure = "integrity";
    }
  }
  return `DEFERRED_CAMERA_CASE ${name}\t${failure}\t${trace.join(",")}`;
}

// retain the exact ordered source observations, independent of Rust test custody
async function main() {
  for (const name of ["final", "group", "converter"]) {
    process.stdout.write(`${await observe(name)}\n`);
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
