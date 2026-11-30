"use strict";

// local no-socket oracle for Node nextTick and sequelize-pool idle timer order

const { Pool } = require("sequelize-pool");

/** Observes Node 24 nextTick interleaving between equal-deadline timers. */
const observeEventOrder = async () => {
  const events = [];
  await new Promise((resolve) => {
    process.nextTick(() => events.push("next-a"));
    process.nextTick(() => events.push("next-b"));
    setTimeout(() => {
      events.push("timer-a");
      process.nextTick(() => events.push("next-inside"));
    }, 0);
    setTimeout(() => events.push("timer-b"), 0);
    setTimeout(resolve, 10);
  });
  return events;
};

/** Observes one-second idle arm, retained empty tick, re-arm, and stop. */
const observeIdleTimers = async () => {
  const originalClearTimeout = global.clearTimeout;
  const originalNow = Date.now;
  const originalSetTimeout = global.setTimeout;
  const timers = new Map();
  const idleDelays = [];
  const destroyed = [];
  let now = 5_000;
  let nextTimer = 1;
  Date.now = () => now;
  global.setTimeout = (callback, delay) => {
    const token = nextTimer++;
    timers.set(token, { callback, delay });
    // retain only installed idle-reap schedules in the stable trace
    if (delay === 1_000) {
      idleDelays.push(delay);
    }
    return token;
  };
  global.clearTimeout = (token) => {
    timers.delete(token);
  };
  try {
    const pool = new Pool({
      acquireTimeoutMillis: 60_000,
      create: async () => ({ _ending: false, _invalid: false, id: 1 }),
      destroy: (resource) => destroyed.push(resource.id),
      idleTimeoutMillis: 10_000,
      max: 1,
      min: 0,
      reapIntervalMillis: 1_000,
      validate: (resource) => !resource._invalid && !resource._ending,
    });
    const first = await pool.acquire();
    pool.release(first);
    const second = await pool.acquire();
    const emptyTick = [...timers.entries()].find(
      ([, timer]) => timer.delay === 1_000
    );
    // the existing tick remains armed even after checkout empties availability
    if (!emptyTick) {
      throw new Error("missing retained idle tick");
    }
    timers.delete(emptyTick[0]);
    now = 6_000;
    emptyTick[1].callback();
    const timersAfterEmptyTick = timers.size;
    pool.release(second);
    const retirementTick = [...timers.entries()].find(
      ([, timer]) => timer.delay === 1_000
    );
    // the next release re-arms after the empty tick stopped the loop
    if (!retirementTick) {
      throw new Error("missing re-armed idle tick");
    }
    timers.delete(retirementTick[0]);
    now = 16_000;
    retirementTick[1].callback();
    const timersAfterRetirement = timers.size;
    await pool.drain();
    await pool.destroyAllNow();
    return {
      destroyed,
      idleDelays,
      sameConnection: first === second,
      timersAfterEmptyTick,
      timersAfterRetirement,
    };
  } finally {
    Date.now = originalNow;
    global.setTimeout = originalSetTimeout;
    global.clearTimeout = originalClearTimeout;
  }
};

/** Emits one stable local scheduling projection. */
const main = async () => {
  const projection = {
    eventOrder: await observeEventOrder(),
    idle: await observeIdleTimers(),
  };
  process.stdout.write(`${JSON.stringify(projection)}\n`);
};

main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
