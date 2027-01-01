import console from "node:console";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import process from "node:process";
import { pathToFileURL, URL } from "node:url";

const marineZone = /^PZZ13[0-5]$/u;
const landZone = /^WA[CZ]\d{3}$/u;
const sha256 = /^[a-f0-9]{64}$/u;
const maxDockAlignmentMeters = 300;
const maxLandOffsetMeters = 350;

// compare numeric terminal ids
const numericOrder = (left, right) => Number(left) - Number(right);

// derive one key for either direction
const pairKey = (left, right) => [left, right].sort(numericOrder).join(":");

// preserve numeric pair order for the canonical digest
const pairOrder = (left, right) => {
  const [from, to] = left.split(":");
  const [otherFrom, otherTo] = right.split(":");
  return numericOrder(from, otherFrom) || numericOrder(to, otherTo);
};

// derive the inputs shared with the geography generator
const canonicalGeography = (routes, terminals, overrides) => {
  const pairs = new Set();
  // include every directional mate relationship
  for (const { terminalIds } of Object.values(routes)) {
    // collect unordered pairs
    for (const [index, left] of terminalIds.entries()) {
      // pair each terminal with the remaining members
      for (const right of terminalIds.slice(index + 1)) {
        pairs.add(pairKey(left, right));
      }
    }
  }
  const orderedPairs = [...pairs].sort(pairOrder);
  const ids = [...new Set(orderedPairs.flatMap((key) => key.split(":")))].sort(
    numericOrder
  );
  const docks = Object.fromEntries(
    // apply the same location overrides as the app
    ids.map((terminal) => {
      const { longitude, latitude } =
        overrides[terminal]?.location ?? terminals[terminal].location;
      return [terminal, [longitude, latitude]];
    })
  );
  return { pairs: orderedPairs, docks };
};

// validate the regional longitude and latitude order
const isPoint = (value) =>
  Array.isArray(value) &&
  value.length === 2 &&
  value.every(Number.isFinite) &&
  value[0] > -125 &&
  value[0] < -121 &&
  value[1] > 46 &&
  value[1] < 50;

// compare a local geographic distance
const meters = ([lon, lat], [otherLon, otherLat]) =>
  111_195 *
  Math.hypot(
    (lon - otherLon) * Math.cos(((lat + otherLat) * Math.PI) / 360),
    lat - otherLat
  );

// compare distinct sets without relying on json key order
const hasExactKeys = (object, keys) =>
  Object.keys(object).length === keys.length &&
  keys.every((key) => Object.hasOwn(object, key));

// validate a sorted unique list of codes
const isCodeList = (codes, pattern) =>
  Array.isArray(codes) &&
  codes.length > 0 &&
  codes.every(
    (code, index) =>
      typeof code === "string" &&
      pattern.test(code) &&
      (index === 0 || codes[index - 1] < code)
  );

// detect missing, changed or unreviewed coverage in offline builds
export const validateNwsGeography = (
  artifact,
  routes,
  terminals,
  overrides
) => {
  const { pairs, docks } = canonicalGeography(routes, terminals, overrides);
  const ids = Object.keys(docks);
  const canonicalSha256 = createHash("sha256")
    .update(`${JSON.stringify({ pairs, docks }, null, 2)}\n`)
    .digest("hex");

  // verify the reviewed geography still refers to the current routes
  if (
    artifact.version !== 1 ||
    artifact.sources?.canonicalSha256 !== canonicalSha256
  ) {
    throw new Error(
      "NWS geography needs regeneration after canonical geography changed"
    );
  }

  // require every active domestic crossing and terminal
  if (
    !hasExactKeys(artifact.pairs, pairs) ||
    !hasExactKeys(artifact.terminals, ids)
  ) {
    throw new Error(
      "NWS geography does not cover the canonical ferry route inventory"
    );
  }

  // validate one land anchor and its typed zone memberships
  for (const [id, entry] of Object.entries(artifact.terminals)) {
    const point = entry.landPoint ?? docks[id];
    // reject coordinates remote from the ferry terminal
    if (!isPoint(point) || meters(point, docks[id]) > maxLandOffsetMeters) {
      throw new Error(`Invalid NWS land point for terminal ${id}`);
    }
    // verify both county and forecast inputs were pinned
    if (
      !isCodeList(entry.ugc, landZone) ||
      !entry.ugc.some((code) => code.startsWith("WAC")) ||
      !entry.ugc.some((code) => code.startsWith("WAZ")) ||
      !sha256.test(entry.pointLookup?.sha256)
    ) {
      throw new Error(`Incomplete NWS land coverage for terminal ${id}`);
    }
  }

  // verify reviewed source geometry for each crossing
  for (const [key, entry] of Object.entries(artifact.pairs)) {
    const [left, right] = key.split(":");
    // require a reviewed marine zone and identifiable crossing geometry
    if (
      entry.coverage !== "reviewed" ||
      !Array.isArray(entry.paths) ||
      entry.paths.length === 0 ||
      !isCodeList(entry.marineZones, marineZone) ||
      !isCodeList(entry.shapeIds, /^(gtfs:[^:]+|wsdot-gis:\d+)$/u)
    ) {
      throw new Error(`Incomplete NWS crossing coverage for ${key}`);
    }
    // verify the ordered path still reaches both selected terminals
    for (const path of entry.paths) {
      // reject paths with swapped axes or distant endpoints
      if (
        !Array.isArray(path) ||
        path.length < 2 ||
        !path.every(isPoint) ||
        meters(path[0], docks[left]) > maxDockAlignmentMeters ||
        meters(path.at(-1), docks[right]) > maxDockAlignmentMeters
      ) {
        throw new Error(`Invalid NWS crossing path for ${key}`);
      }
    }
  }
  return { terminals: ids.length, pairs: pairs.length };
};

// read one checked-in data file
const readJson = async (name) =>
  JSON.parse(
    await readFile(
      new URL(`../shared/data/${name}.json`, import.meta.url),
      "utf8"
    )
  );

// run the offline build check when invoked directly
if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  const [artifact, routes, { terminals }, overrides] = await Promise.all([
    readJson("nws-geography"),
    readJson("route-terminal-ids"),
    readJson("wsf-core"),
    readJson("terminals"),
  ]);
  const counts = validateNwsGeography(artifact, routes, terminals, overrides);
  console.log(
    `NWS geography verified for ${counts.terminals} terminals and ${counts.pairs} domestic crossing pairs`
  );
}
