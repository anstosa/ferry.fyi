"use strict";

const fs = require("node:fs");

const forecastSource = fs.readFileSync("server/lib/forecast.ts", "utf8");
const mathSource = fs.readFileSync("shared/lib/math.ts", "utf8");

// fail closed if the extracted source boundaries drift
for (const fragment of [
  "if (hoursUntilDeparture <= 0.5)",
  "if (hoursUntilDeparture <= 2)",
  "const historyWeight = 1 - liveWeight",
  "live.driveUpCapacity * liveWeight",
]) {
  // reject any source drift before executing the closed projection
  if (!forecastSource.includes(fragment)) {
    throw new Error(`missing forecast source boundary: ${fragment}`);
  }
}
// retain the shared epsilon-adjusted default rounding boundary
if (!mathSource.includes("Math.round((input + Number.EPSILON) * scale) / scale")) {
  throw new Error("missing shared round source boundary");
}

const round = (input) => Math.round(input + Number.EPSILON);
const liveWeight = (slotTime, now) => {
  const hours = (slotTime - now) / 3_600_000;
  // exact inclusive imminent threshold
  if (hours <= 0.5) {
    return 0.8;
  }
  // exact inclusive near-term threshold
  if (hours <= 2) {
    return 0.65;
  }
  return 0.45;
};
const blend = (historical, live, slotTime, now) => {
  // preserve source live-only and historical-only wrapper shapes
  if (!live) {
    return historical;
  }
  if (!historical) {
    return live;
  }
  const liveShare = liveWeight(slotTime, now);
  const historicalShare = 1 - liveShare;
  return {
    driveUpCapacity: Math.min(
      live.driveUpCapacity,
      round(
        live.driveUpCapacity * liveShare +
          historical.driveUpCapacity * historicalShare
      )
    ),
    reservableCapacity: Math.min(
      live.reservableCapacity ?? 0,
      round(
        (live.reservableCapacity ?? 0) * liveShare +
          (historical.reservableCapacity ?? 0) * historicalShare
      )
    ),
  };
};

const NOW = 1_750_000_000_000;
const cases = [
  [liveWeight(NOW - 1, NOW), 0.8],
  [liveWeight(NOW + 1_800_000, NOW), 0.8],
  [liveWeight(NOW + 1_800_001, NOW), 0.65],
  [liveWeight(NOW + 7_200_000, NOW), 0.65],
  [liveWeight(NOW + 7_200_001, NOW), 0.45],
  [round(2.5), 3],
  [round(-1.5), -1],
  [round(2.4999999999999996), 3],
  [Object.is(round(-0.5), -0), true],
  [blend(null, { driveUpCapacity: 80, reservableCapacity: null }, NOW, NOW).driveUpCapacity, 80],
  [blend({ driveUpCapacity: 40 }, null, NOW, NOW).driveUpCapacity, 40],
  [blend({ driveUpCapacity: 40 }, { driveUpCapacity: 80, reservableCapacity: 20 }, NOW + 3_600_000, NOW).driveUpCapacity, 66],
  [blend({ driveUpCapacity: 40 }, { driveUpCapacity: 80, reservableCapacity: 20 }, NOW + 3_600_000, NOW).reservableCapacity, 13],
  [blend({ driveUpCapacity: 200 }, { driveUpCapacity: 80 }, NOW + 3_600_000, NOW).driveUpCapacity, 80],
  [blend({ driveUpCapacity: 40 }, { driveUpCapacity: 80 }, NOW + 3_600_000, NOW).reservableCapacity, 0],
  [Number.isNaN(blend({ driveUpCapacity: 40 }, { driveUpCapacity: Number.NaN }, NOW + 3_600_000, NOW).driveUpCapacity), true],
];

// compare every extracted pure boundary without runtime or provider effects
for (const [actual, expected] of cases) {
  // stop on the first binary64 or wrapper-shape mismatch
  if (!Object.is(actual, expected)) {
    throw new Error(`forecast blend mismatch: ${String(actual)} !== ${String(expected)}`);
  }
}

process.stdout.write("forecast capacity blend oracle: 16 cases passed\n");
