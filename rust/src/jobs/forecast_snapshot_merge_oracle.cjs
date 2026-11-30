"use strict";

// closed dependency-free projection of the current TypeScript helper semantics
const createForecastSnapshots = (schedules) =>
  schedules.map((schedule) => ({
    key: schedule.key,
    sourceUpdatedAt: schedule.sourceUpdatedAt,
    slots: schedule.slots.map((slot) => ({
      estimate: slot.estimate,
      tide: slot.tide,
      time: slot.time,
      weather: slot.weather,
    })),
  }));

// retain JavaScript Map last-value behavior and undefined assignments exactly
const applyForecastSnapshots = (schedules, snapshots) => {
  const snapshotsByKey = new Map(
    snapshots.map((snapshot) => [snapshot.key, snapshot])
  );
  // fence every mutation when the source schedule revision changed
  schedules.forEach((schedule) => {
    const snapshot = snapshotsByKey.get(schedule.key);
    // ignore missing or stale worker schedules
    if (!snapshot || snapshot.sourceUpdatedAt !== schedule.sourceUpdatedAt) {
      return;
    }
    const slotsByTime = new Map(
      snapshot.slots.map((slot) => [slot.time, slot])
    );
    // update only sailing timestamps returned by the selected snapshot
    schedule.slots.forEach((slot) => {
      const forecast = slotsByTime.get(slot.time);
      // preserve every field on unmatched live sailings
      if (!forecast) {
        return;
      }
      slot.estimate = forecast.estimate;
      slot.tide = forecast.tide;
      slot.weather = forecast.weather;
    });
  });
};

const schedule = {
  forecastSourceUpdatedAt: 5,
  key: "route-date",
  sourceUpdatedAt: 10,
  slots: [
    { estimate: "old", other: "preserved", time: 100 },
    { estimate: "unmatched", time: 200 },
  ],
};
const stale = {
  key: "stale",
  sourceUpdatedAt: 20,
  slots: [{ estimate: "stale-current", time: 100 }],
};
const snapshots = [
  {
    key: "route-date",
    sourceUpdatedAt: 10,
    slots: [{ estimate: "superseded-schedule", time: 100 }],
  },
  {
    key: "route-date",
    sourceUpdatedAt: 10,
    slots: [
      { estimate: "superseded-time", time: 100 },
      { tide: "final-tide", time: 100 },
    ],
  },
  {
    key: "stale",
    sourceUpdatedAt: 19,
    slots: [{ estimate: "stale-worker", time: 100 }],
  },
];

const captured = createForecastSnapshots([schedule]);
applyForecastSnapshots([schedule, stale], snapshots);

// last duplicate schedule and slot win while optional values clear forecast fields
if (
  schedule.slots[0].estimate !== undefined ||
  schedule.slots[0].tide !== "final-tide" ||
  schedule.slots[0].weather !== undefined
) {
  throw new Error("last duplicate forecast projection mismatch");
}
// stale and unmatched values retain all non-forecast state
if (
  schedule.slots[0].other !== "preserved" ||
  schedule.slots[1].estimate !== "unmatched" ||
  schedule.forecastSourceUpdatedAt !== 5 ||
  stale.slots[0].estimate !== "stale-current"
) {
  throw new Error("freshness or non-forecast preservation mismatch");
}
// snapshot capture retains schedule revision and optional field values
if (
  captured[0].key !== "route-date" ||
  captured[0].sourceUpdatedAt !== 10 ||
  captured[0].slots[0].estimate !== "old"
) {
  throw new Error("snapshot capture mismatch");
}

process.stdout.write("forecast snapshot merge oracle: 3 cases passed\n");
