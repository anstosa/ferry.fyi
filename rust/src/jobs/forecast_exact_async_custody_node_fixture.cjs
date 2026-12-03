// execute the actual async forecast completion functions over custody edge cases
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const sourcePath = path.join(root, "server/lib/forecastIsolation.ts");

// extract exact top-level declarations without loading worker or model modules
function extract(names) {
  const source = ts.createSourceFile(
    sourcePath,
    fs.readFileSync(sourcePath, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
  // retain only original top-level variable declarations
  const declarations = source.statements
    .filter(ts.isVariableStatement)
    .flatMap((statement) => [...statement.declarationList.declarations]);
  // require one exact declaration for every requested function
  return names.map((name) => {
    const matches = declarations.filter(
      (declaration) => declaration.name.getText(source) === name
    );
    assert.equal(matches.length, 1, name);
    return `const ${matches[0].getText(source)};`;
  });
}

const compiled = ts.transpileModule(
  [
    ...extract(["applyForecastSnapshots", "updateEstimatesIsolated"]),
    "return { applyForecastSnapshots, updateEstimatesIsolated };",
  ].join("\n"),
  {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
    reportDiagnostics: true,
  }
);
assert.deepEqual(compiled.diagnostics, []);

let activeWorker;
// route the extracted production branch to the active held worker promise
function runForecastWorker(schedules) {
  assert.equal(typeof activeWorker, "function");
  return activeWorker(schedules);
}

// reject any accidental non-production branch execution
function updateEstimates() {
  throw new Error("direct forecast execution is forbidden in this fixture");
}

const { updateEstimatesIsolated } = compileFunction(compiled.outputText, [
  "process",
  "runForecastWorker",
  "updateEstimates",
])({ env: { NODE_ENV: "production" } }, runForecastWorker, updateEstimates);

const omitted = Symbol("omitted");

// retain a promise until the live schedule mutation has completed
function deferred() {
  let resolvePromise;
  let rejectPromise;
  // capture settlement functions without settling the promise
  const promise = new Promise((resolve, reject) => {
    resolvePromise = resolve;
    rejectPromise = reject;
  });
  return { promise, reject: rejectPromise, resolve: resolvePromise };
}

// encode strict numeric identity with undefined and omission sharing one token
function number(value) {
  // preserve the canonical missing-value token
  if (value === undefined) return "u";
  // preserve null independently from missing values
  if (value === null) return "n";
  // preserve strict-equality-hostile NaN
  if (Number.isNaN(value)) return "nan";
  // preserve each signed zero independently
  if (Object.is(value, -0)) return "-z";
  // preserve positive zero independently
  if (Object.is(value, 0)) return "+z";
  const bytes = Buffer.alloc(8);
  bytes.writeDoubleBE(value);
  return bytes.toString("hex");
}

// create all forecast-owned values from one simple marker
function fields(marker) {
  return {
    estimate: { driveUpCapacity: marker },
    tide: { waterLevelM: marker },
    weather: { temperatureC: marker },
  };
}

// create one live slot with an unrelated sentinel
function liveSlot(time, marker) {
  return { time, unrelatedSlot: "slot-keep", ...fields(marker) };
}

// create one snapshot slot without live-only state
function snapshotSlot(time, marker) {
  return { time, ...fields(marker) };
}

// create one live schedule while retaining source revision omission
function schedule(key, revision, time, marker) {
  const value = {
    key,
    slots: [liveSlot(time, marker)],
    unrelatedSchedule: "schedule-keep",
  };
  // retain true omission for the undefined revision case
  if (revision !== omitted) value.sourceUpdatedAt = revision;
  return value;
}

// create one snapshot while retaining source revision omission
function snapshot(key, revision, slots) {
  const value = { key, slots };
  // retain true omission for the undefined revision case
  if (revision !== omitted) value.sourceUpdatedAt = revision;
  return value;
}

// encode one live schedule including unrelated state
function encodeSchedule(value) {
  // encode every slot in stable source order
  const slots = value.slots.map((entry) =>
    [
      number(entry.time),
      number(entry.estimate?.driveUpCapacity),
      number(entry.estimate?.reservableCapacity),
      number(entry.tide?.waterLevelM),
      number(entry.weather?.temperatureC),
      entry.unrelatedSlot,
    ].join(":")
  );
  return [
    value.key,
    number(value.sourceUpdatedAt),
    number(value.forecastSourceUpdatedAt),
    value.unrelatedSchedule,
    ...slots.map((entry) => `[${entry}]`),
  ].join(",");
}

// encode one complete scenario result
function encodeCase(name, status, schedules) {
  // retain input schedule order in the wire result
  return `case;${name};${status};${schedules.map(encodeSchedule).join("|")}`;
}

// prove forecast completion retains unrelated live state
function assertUnrelated(schedules) {
  // require both schedule and slot sentinels on every live object
  assert.equal(
    schedules.every(
      (scheduleValue) =>
        scheduleValue.unrelatedSchedule === "schedule-keep" &&
        scheduleValue.slots.every(
          (slotValue) => slotValue.unrelatedSlot === "slot-keep"
        )
    ),
    true
  );
}

// run one successful worker completion after mutating the original objects
async function runSuccess(name, schedules, snapshots, mutate, verify) {
  const held = deferred();
  let workerCalls = 0;
  // expose only the held promise and original object identity
  activeWorker = (receivedSchedules) => {
    workerCalls += 1;
    assert.equal(receivedSchedules, schedules);
    return held.promise;
  };
  const completion = updateEstimatesIsolated(schedules);
  assert.equal(workerCalls, 1);
  mutate();
  held.resolve(snapshots);
  await completion;
  verify();
  assertUnrelated(schedules);
  console.log(encodeCase(name, "ok", schedules));
}

// run one rejected worker completion after mutating the original objects
async function runFailure(name, schedules, mutate, verify) {
  const held = deferred();
  let workerCalls = 0;
  // expose only the held promise and original object identity
  activeWorker = (receivedSchedules) => {
    workerCalls += 1;
    assert.equal(receivedSchedules, schedules);
    return held.promise;
  };
  const completion = updateEstimatesIsolated(schedules);
  assert.equal(workerCalls, 1);
  mutate();
  const beforeFailure = schedules.map(encodeSchedule).join("|");
  held.reject(new Error("worker-failure"));
  await assert.rejects(completion, /^Error: worker-failure$/);
  assert.equal(schedules.map(encodeSchedule).join("|"), beforeFailure);
  verify();
  assertUnrelated(schedules);
  console.log(encodeCase(name, "rejected:worker-failure", schedules));
}

// exercise independent merge and stamp fences after a revision change
async function main() {
  {
    const live = schedule("m", 1.25, 100.125, 1);
    await runSuccess(
      "merge-current",
      [live],
      [snapshot("m", 2.5, [snapshotSlot(100.125, 9.5)])],
      () => {
        live.sourceUpdatedAt = 2.5;
      },
      () => {
        assert.equal(live.slots[0].estimate.driveUpCapacity, 9.5);
        assert.equal(Object.hasOwn(live, "forecastSourceUpdatedAt"), false);
      }
    );
  }
  {
    const live = schedule("cs", 1.25, 100.125, 2);
    await runSuccess(
      "changed-stale",
      [live],
      [snapshot("cs", 1.25, [snapshotSlot(100.125, 9)])],
      () => {
        live.sourceUpdatedAt = 2.5;
      },
      () => {
        assert.equal(live.slots[0].estimate.driveUpCapacity, 2);
        assert.equal(Object.hasOwn(live, "forecastSourceUpdatedAt"), false);
      }
    );
  }
  {
    const live = schedule("ss", 3.25, 100.125, 3);
    await runSuccess(
      "stamp-stale",
      [live],
      [snapshot("ss", 4.5, [snapshotSlot(100.125, 9)])],
      () => {
        live.sourceUpdatedAt = 3.25;
      },
      () => {
        assert.equal(live.slots[0].estimate.driveUpCapacity, 3);
        assert.equal(live.forecastSourceUpdatedAt, 3.25);
      }
    );
  }
  {
    const live = schedule("ns", 5.125, 100.125, 4);
    await runSuccess(
      "no-snapshot",
      [live],
      [],
      () => {
        live.sourceUpdatedAt = 5.125;
      },
      () => {
        assert.equal(live.slots[0].estimate.driveUpCapacity, 4);
        assert.equal(live.forecastSourceUpdatedAt, 5.125);
      }
    );
  }
  {
    const first = schedule("dup", 10.25, 0, 5);
    const second = schedule("dup", 20.5, -0, 6);
    await runSuccess(
      "crossed-duplicates",
      [first, second],
      [
        snapshot("dup", 20.5, [snapshotSlot(0, 8)]),
        snapshot("dup", 10.25, [snapshotSlot(-0, 7), snapshotSlot(0, 9)]),
      ],
      () => {
        first.sourceUpdatedAt = 20.5;
        second.sourceUpdatedAt = 10.25;
      },
      () => {
        assert.equal(first.slots[0].estimate.driveUpCapacity, 5);
        assert.equal(second.slots[0].estimate.driveUpCapacity, 9);
        assert.equal(Object.hasOwn(first, "forecastSourceUpdatedAt"), false);
        assert.equal(Object.hasOwn(second, "forecastSourceUpdatedAt"), false);
      }
    );
  }
  {
    const missing = schedule("u", omitted, 200.25, 6);
    const nullable = schedule("n", null, 200.25, 7);
    await runSuccess(
      "omitted-null",
      [missing, nullable],
      [
        snapshot("u", omitted, [snapshotSlot(200.25, 11)]),
        snapshot("n", omitted, [snapshotSlot(200.25, 12)]),
      ],
      () => {
        missing.sourceUpdatedAt = undefined;
        delete missing.sourceUpdatedAt;
        nullable.sourceUpdatedAt = null;
      },
      () => {
        assert.equal(missing.slots[0].estimate.driveUpCapacity, 11);
        assert.equal(nullable.slots[0].estimate.driveUpCapacity, 7);
        assert.equal(Object.hasOwn(missing, "forecastSourceUpdatedAt"), true);
        assert.equal(missing.forecastSourceUpdatedAt, undefined);
        assert.equal(nullable.forecastSourceUpdatedAt, null);
      }
    );
  }
  {
    const live = schedule("nan", NaN, NaN, 7);
    await runSuccess(
      "nan-fence",
      [live],
      [snapshot("nan", NaN, [snapshotSlot(NaN, 12)])],
      () => {
        live.sourceUpdatedAt = NaN;
      },
      () => {
        assert.equal(live.slots[0].estimate.driveUpCapacity, 7);
        assert.equal(Object.hasOwn(live, "forecastSourceUpdatedAt"), false);
      }
    );
  }
  {
    const zero = schedule("z", -0, -0, 8);
    const fraction = schedule("f", 12.125, 123.125, 8);
    const exactFields = {
      estimate: { driveUpCapacity: NaN, reservableCapacity: 13.125 },
      tide: { waterLevelM: -0 },
      weather: { temperatureC: 0 },
    };
    const fractionalFields = {
      estimate: { driveUpCapacity: 0.1, reservableCapacity: 13.125 },
      tide: { waterLevelM: -0 },
      weather: { temperatureC: 0 },
    };
    await runSuccess(
      "exact-values",
      [zero, fraction],
      [
        snapshot("z", 0, [{ time: 0, ...exactFields }]),
        snapshot("f", 12.125, [{ time: 123.125, ...fractionalFields }]),
      ],
      () => {
        zero.sourceUpdatedAt = 0;
        fraction.sourceUpdatedAt = 12.125;
      },
      () => {
        assert.equal(
          Number.isNaN(zero.slots[0].estimate.driveUpCapacity),
          true
        );
        assert.equal(zero.slots[0].estimate.reservableCapacity, 13.125);
        assert.equal(Object.is(zero.slots[0].tide.waterLevelM, -0), true);
        assert.equal(Object.is(zero.forecastSourceUpdatedAt, -0), true);
        assert.equal(fraction.slots[0].estimate.driveUpCapacity, 0.1);
        assert.equal(fraction.forecastSourceUpdatedAt, 12.125);
      }
    );
  }
  {
    const live = schedule("fail", 30.25, 200.25, 8);
    await runFailure(
      "failure",
      [live],
      () => {
        live.sourceUpdatedAt = 31.5;
      },
      () => {
        assert.equal(live.sourceUpdatedAt, 31.5);
        assert.equal(live.slots[0].estimate.driveUpCapacity, 8);
        assert.equal(live.slots[0].tide.waterLevelM, 8);
        assert.equal(live.slots[0].weather.temperatureC, 8);
        assert.equal(Object.hasOwn(live, "forecastSourceUpdatedAt"), false);
      }
    );
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
