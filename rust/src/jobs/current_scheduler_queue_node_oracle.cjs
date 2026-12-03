"use strict";

const assert = require("node:assert/strict");
const process = require("node:process");

// install deterministic timers before loading node-schedule
const installFakeClock = () => {
  const longTimeout = require("long-timeout");
  let nowMs = 0;
  let nextTimerId = 1;
  const timers = [];
  Date.now = () => nowMs;
  // retain timeout identity so cancellation stays observable
  longTimeout.setTimeout = (callback, delayMs) => {
    const timer = {
      callback,
      cancelled: false,
      dueMs: nowMs + delayMs,
      id: nextTimerId,
    };
    nextTimerId += 1;
    timers.push(timer);
    return timer;
  };
  // match long-timeout cancellation without running host timers
  longTimeout.clearTimeout = (timer) => {
    timer.cancelled = true;
  };
  // execute every timer due at one deliberately chosen clock value
  const advanceTo = (targetMs) => {
    nowMs = targetMs;
    let callbacksRun = 0;
    // drain immediate catch-up work while retaining the next future timer
    while (true) {
      const timer = timers
        .filter((candidate) => !candidate.cancelled && candidate.dueMs <= nowMs)
        .sort((left, right) => left.dueMs - right.dueMs || left.id - right.id)[0];
      // stop at the first unexpired deadline
      if (!timer) {
        break;
      }
      timer.cancelled = true;
      timer.callback();
      callbacksRun += 1;
      // fail closed on an accidental recurrence loop
      if (callbacksRun > 32) {
        throw new Error("scheduler queue oracle exceeded callback bound");
      }
    }
  };
  return { advanceTo };
};

// prove the combined current recurring queue trace
const observeSharedRecurringTrace = () => {
  const cutoffUtcMs = 1_767_225_600_000;
  const clock = installFakeClock();
  const { Job } = require("node-schedule/lib/Job");
  const {
    RecurrenceRule,
    _invocations: invocations,
    scheduleNextRecurrence,
  } = require("node-schedule/lib/Invocation");
  const callbacks = [];
  clock.advanceTo(cutoffUtcMs);
  // create one current minute cadence at the chosen second
  const recurringRule = (second) => {
    const rule = new RecurrenceRule();
    rule.second = second;
    return rule;
  };
  // register one task and capture its queue-visible successor
  const register = (name, second) => {
    let job;
    // observe after node-schedule has enqueued the successor
    job = new Job(name, (fireDate) => {
      const offsetMs = fireDate.getTime() - cutoffUtcMs;
      const ownSuccessor = invocations.find(
        (invocation) => invocation.job === job
      );
      assert.ok(ownSuccessor, `${name} successor was not queued before invoke`);
      assert.equal(
        ownSuccessor.fireDate.getTime() - cutoffUtcMs,
        offsetMs + 60_000
      );
      callbacks.push({
        name,
        nextOffsetMs: invocations[0].fireDate.getTime() - cutoffUtcMs,
        offsetMs,
      });
    });
    const invocation = scheduleNextRecurrence(recurringRule(second), job);
    assert.ok(invocation, `${name} initial invocation was not scheduled`);
    job.trackInvocation(invocation);
  };
  register("A", 0);
  register("B", 0);
  register("C", 30);
  clock.advanceTo(cutoffUtcMs + 125_000);
  assert.deepEqual(callbacks, [
    { name: "C", nextOffsetMs: 60_000, offsetMs: 30_000 },
    { name: "B", nextOffsetMs: 60_000, offsetMs: 60_000 },
    { name: "A", nextOffsetMs: 90_000, offsetMs: 60_000 },
    { name: "C", nextOffsetMs: 120_000, offsetMs: 90_000 },
    { name: "A", nextOffsetMs: 120_000, offsetMs: 120_000 },
    { name: "B", nextOffsetMs: 150_000, offsetMs: 120_000 },
  ]);
  assert.equal(invocations[0].fireDate.getTime() - cutoffUtcMs, 150_000);
  return {
    callbacks,
    cutoffUtcMs,
    nextQueuedDeadlineOffsetMs: 150_000,
  };
};

const observation = observeSharedRecurringTrace();
// emit the exact differential protocol on explicit request
if (process.argv.includes("--emit")) {
  const lines = [`BASE,${observation.cutoffUtcMs}`];
  // serialize callback order and successor-visible deadline
  for (const callback of observation.callbacks) {
    lines.push(`${callback.name},${callback.offsetMs},${callback.nextOffsetMs}`);
  }
  lines.push(`NEXT,${observation.nextQueuedDeadlineOffsetMs}`);
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(
    `current scheduler queue oracle: ${observation.callbacks.length} callbacks passed\n`
  );
}
