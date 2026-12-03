"use strict";

// local no-socket oracle for canonical db configuration and installed pool behavior

const Module = require("node:module");
const { Pool } = require("sequelize-pool");

/** Executes db.ts with a captured Sequelize constructor and no driver activity. */
const captureDbOptions = async (nodeEnv) => {
  const originalLoad = Module._load;
  const originalDatabaseUrl = process.env.DATABASE_URL;
  const originalDebug = process.env.DEBUG;
  const originalNodeEnv = process.env.NODE_ENV;
  let captured;
  class CapturingSequelize {
    /** Captures constructor inputs without parsing or opening the database URL. */
    constructor(databaseUrl, options) {
      captured = { databaseUrl, options };
    }

    /** Replaces authenticate with a resolved no-I/O promise. */
    authenticate() {
      return Promise.resolve();
    }
  }
  // intercept only the exact dependency imported by db.ts
  Module._load = function load(request, parent, isMain) {
    // replace Sequelize while allowing every other module to resolve normally
    if (request === "sequelize") {
      return { Sequelize: CapturingSequelize };
    }
    return originalLoad.call(this, request, parent, isMain);
  };
  process.env.DATABASE_URL = "opaque-fixture-database-url";
  delete process.env.DEBUG;
  process.env.NODE_ENV = nodeEnv;
  try {
    const dbPath = require.resolve("../../../server/lib/db.ts");
    delete require.cache[dbPath];
    const loaded = require(dbPath);
    await loaded.dbInit;
  } finally {
    Module._load = originalLoad;
    // restore each ambient variable without leaving fixture state behind
    if (originalDatabaseUrl === undefined) {
      delete process.env.DATABASE_URL;
    } else {
      process.env.DATABASE_URL = originalDatabaseUrl;
    }
    // restore DEBUG independently from the database URL
    if (originalDebug === undefined) {
      delete process.env.DEBUG;
    } else {
      process.env.DEBUG = originalDebug;
    }
    // restore the original runtime environment selector last
    if (originalNodeEnv === undefined) {
      delete process.env.NODE_ENV;
    } else {
      process.env.NODE_ENV = originalNodeEnv;
    }
  }
  return captured;
};

/** Exercises installed sequelize-pool transitions with object-only fake resources. */
const observePoolTrace = async () => {
  let nextId = 1;
  const destroyed = [];
  const pool = new Pool({
    acquireTimeoutMillis: 60_000,
    create: async () => ({ _ending: false, _invalid: false, id: nextId++ }),
    destroy: (resource) => destroyed.push(resource.id),
    idleTimeoutMillis: 10_000,
    max: 15,
    min: 0,
    reapIntervalMillis: 1_000,
    validate: (resource) => !resource._invalid && !resource._ending,
  });
  const first = await pool.acquire();
  const second = await pool.acquire();
  const originalNow = Date.now;
  Date.now = () => 5_000;
  try {
    pool.release(first);
    pool.release(second);
  } finally {
    Date.now = originalNow;
  }
  const idleDeadlines = pool._availableObjects.map(
    (connection) => connection.timeout
  );
  const newest = await pool.acquire();
  newest._invalid = true;
  pool.release(newest);
  const fallback = await pool.acquire();
  pool.release(fallback);
  await pool.drain();
  await pool.destroyAllNow();
  return {
    destroyed,
    fallback: fallback.id,
    first: first.id,
    idleDeadlines,
    newest: newest.id,
    second: second.id,
  };
};

/** Observes FIFO release dispatch and exact Deferred timeout ownership. */
const observePendingTrace = async () => {
  const originalSetTimeout = global.setTimeout;
  const originalClearTimeout = global.clearTimeout;
  const scheduled = new Map();
  const acquireDelays = [];
  let nextTimer = 1;
  // replace timers only inside this object-only pool observation
  global.setTimeout = (callback, delay) => {
    const token = nextTimer++;
    scheduled.set(token, { callback, delay });
    // retain only acquire deadlines in the stable trace
    if (delay === 60_000) {
      acquireDelays.push(delay);
    }
    return token;
  };
  global.clearTimeout = (token) => {
    scheduled.delete(token);
  };
  try {
    const pool = new Pool({
      acquireTimeoutMillis: 60_000,
      create: async () => ({ _ending: false, _invalid: false, id: 1 }),
      destroy: () => undefined,
      idleTimeoutMillis: 10_000,
      max: 1,
      min: 0,
      reapIntervalMillis: 1_000,
      validate: (resource) => !resource._invalid && !resource._ending,
    });
    const first = await pool.acquire();
    const secondPromise = pool.acquire();
    const thirdPromise = pool.acquire();
    const waitingBeforeRelease = pool.waiting;
    pool.release(first);
    const second = await secondPromise;
    const waitingAfterRelease = pool.waiting;
    const thirdOutcome = thirdPromise.then(
      () => "resolved",
      (error) => error.constructor.name
    );
    const timeout = [...scheduled.entries()].find(
      ([, timer]) => timer.delay === 60_000
    );
    // fire the one remaining acquire timer as the external scheduler would
    if (!timeout) {
      throw new Error("missing pending acquire timeout");
    }
    scheduled.delete(timeout[0]);
    timeout[1].callback();
    const expiredAs = await thirdOutcome;
    const waitingAfterExpiry = pool.waiting;
    pool.release(second);
    await pool.drain();
    await pool.destroyAllNow();
    return {
      acquireDelays,
      expiredAs,
      sameConnection: first === second,
      waitingAfterExpiry,
      waitingAfterRelease,
      waitingBeforeRelease,
    };
  } finally {
    global.setTimeout = originalSetTimeout;
    global.clearTimeout = originalClearTimeout;
  }
};

/** Observes create failure rejecting the oldest waiter before redispatch. */
const observeCreateFailureTrace = async () => {
  let createCalls = 0;
  const pool = new Pool({
    acquireTimeoutMillis: 60_000,
    create: async () => {
      createCalls += 1;
      // the first factory attempt fails before the second waiter is dispatched
      if (createCalls === 1) {
        throw new Error("first-create-failed");
      }
      return { _ending: false, _invalid: false, id: 2 };
    },
    destroy: () => undefined,
    idleTimeoutMillis: 10_000,
    max: 1,
    min: 0,
    reapIntervalMillis: 1_000,
    validate: (resource) => !resource._invalid && !resource._ending,
  });
  const first = pool.acquire().then(
    () => "resolved",
    (error) => error.message
  );
  const second = pool.acquire();
  const firstOutcome = await first;
  const secondResource = await second;
  pool.release(secondResource);
  await pool.drain();
  await pool.destroyAllNow();
  return {
    createCalls,
    firstOutcome,
    secondResource: secondResource.id,
  };
};

/** Emits one stable source-and-package projection for the Rust differential. */
const main = async () => {
  const development = await captureDbOptions("development");
  const production = await captureDbOptions("production");
  const { Sequelize } = require("sequelize");
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/ferry",
    development.options
  );
  const manager = sequelize.connectionManager;
  const pool = manager.pool;
  const trace = await observePoolTrace();
  const pendingTrace = await observePendingTrace();
  const createFailureTrace = await observeCreateFailureTrace();
  // represent the installed pool's Infinity default as JSON null
  const maxUses = Number.isFinite(pool.maxUsesPerResource)
    ? pool.maxUsesPerResource
    : null;
  const projection = {
    config: {
      acquire: manager.config.pool.acquire,
      evict: manager.config.pool.evict,
      idle: manager.config.pool.idle,
      max: pool.maxSize,
      maxUses,
      min: pool.minSize,
    },
    createFailureTrace,
    pendingTrace,
    postgresValidation: [
      manager._validate({ _ending: false, _invalid: false }),
      manager._validate({ _ending: false, _invalid: true }),
      manager._validate({ _ending: true, _invalid: false }),
    ],
    source: {
      developmentSsl: development.options.dialectOptions.ssl,
      dialect: development.options.dialect,
      logging: development.options.logging,
      max: development.options.pool.max,
      productionSsl: production.options.dialectOptions.ssl,
      protocol: development.options.protocol,
    },
    trace,
    versions: {
      sequelize: require("sequelize/package.json").version,
      sequelizePool: require("sequelize-pool/package.json").version,
    },
  };
  process.stdout.write(`${JSON.stringify(projection)}\n`);
};

main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
