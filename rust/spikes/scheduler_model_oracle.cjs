"use strict";

/* global __dirname, __filename, process */

const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const {
  denyNetwork,
  installClock,
  record,
} = require("./scheduler_slots_oracle.cjs");

const NODE = "/home/ubuntu/n/bin/node";
const ROOT = path.resolve(__dirname, "../..");
const RECEIPT = path.join(
  ROOT,
  ".omx/performance/backend/rust-rewrite-20261113/p3/scheduler-calendar-utc-v1.json"
);
const SERVER = path.join(ROOT, "server/server.ts");
const RECEIPT_HASH =
  "70b5626a5c9061bbeb7e37d2e1f610ab366f4deaf573ba0426f643a98d8e8ad5";
const SERVER_HASH =
  "2a800de0e1b1c078f731d9422f7a8d0a427a358ab0273b239350914ee5d26ff7";
const INVOCATION_HASH =
  "db7a47b73958e67308b0be50992e8243f7c5bf322ac43cea34693e8fb9628253";
const SORTED_HASH =
  "d55ef3895f7d88805d4d6eeab000bdc8d393cb55ec4784e6242a5e09cbe2b14e";
const SPRING = Date.parse("2026-03-08T10:00:00.000Z");
const FALL = Date.parse("2026-11-01T09:00:00.000Z");

const COMMON = ["r18", "r19", "r20", "r01", "r04", "r02", "r03", "r00"];
const ACTIVE = ["r09", "r10", "r11", "r12", "r13", "r14", "r15", "r16", "r17"];
const WEB = ["r05", "r06", "r07", "r08"];
const CASES = Object.freeze({
  "active-spring": {
    branch: "active",
    google: true,
    initial: SPRING - 300_100,
    processZone: "Pacific",
    actions: [["advance", 600_200]],
  },
  "active-fall": {
    branch: "active",
    google: true,
    initial: FALL - 300_100,
    processZone: "Pacific",
    actions: [["advance", 600_200]],
  },
  "web-fall-forward": {
    branch: "web",
    google: false,
    initial: FALL - 300_100,
    processZone: "Pacific",
    actions: [
      ["advance", 50],
      ["jump", 310_000],
      ["advance", 70],
    ],
  },
  "active-fall-fresh": {
    branch: "active",
    google: true,
    initial: FALL + 10_000,
    processZone: "Pacific",
    actions: [["advance", 50_100]],
  },
  "active-utc-pacific-midnight": {
    branch: "active",
    google: true,
    initial: Date.parse("2026-03-08T07:59:59.900Z"),
    processZone: "UTC",
    actions: [["advance", 60_200]],
  },
});

// produce one stable source digest
function hash(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

// authenticate the reviewed rule receipt and current registration source
function loadInputs() {
  const receiptBytes = fs.readFileSync(RECEIPT);
  const serverBytes = fs.readFileSync(SERVER);
  assert.equal(hash(receiptBytes), RECEIPT_HASH);
  assert.equal(hash(serverBytes), SERVER_HASH);
  const receipt = JSON.parse(receiptBytes);
  assert.equal(receipt.processZone, "UTC");
  assert.equal(receipt.rows.length, 21);
  assert.equal(receipt.sources["server/server.ts"], SERVER_HASH);
  assert.deepEqual(receipt.versions, {
    node: "v24.16.0",
    icu: "78.3",
    tzdata: "2026b",
    typescript: "6.0.3",
    nodeSchedule: "2.1.1",
    cronParser: "4.9.0",
    luxon: "3.7.2",
  });
  const source = serverBytes.toString("utf8");
  assert.equal(
    source.includes(`initializeWsfSeed();
  scheduleBoatMaintenance();
  scheduleAdExposureCleanup();
  scheduleAutomaticLeaderboardCleanup();
  scheduleSupporterMaintenance();`),
    true
  );
  assert.equal(
    source.includes(`if (shouldRunScheduler()) {
    startScheduler();
    return;
  }
  startWsfCacheRefreshJobs();`),
    true
  );
  assert.equal(
    hash(
      fs.readFileSync(
        path.join(ROOT, "node_modules/node-schedule/lib/Invocation.js")
      )
    ),
    INVOCATION_HASH
  );
  assert.equal(
    hash(
      fs.readFileSync(
        path.join(ROOT, "node_modules/sorted-array-functions/index.js")
      )
    ),
    SORTED_HASH
  );
  // assign stable identities by receipt order
  return receipt.rows.map(function identify({ owner, label, rule }, index) {
    return { id: `r${String(index).padStart(2, "0")}`, label, owner, rule };
  });
}

// prove the literal registration list still names every current rule once
function selectedIds(branch, google) {
  const common = google ? COMMON : [COMMON[0], ...COMMON.slice(3)];
  const selected = [...common, ...(branch === "active" ? ACTIVE : WEB)];
  assert.equal(new Set(selected).size, selected.length);
  return selected;
}

// register inert callbacks in the exact production call order
function register(schedule, rows, ids, clock, output) {
  // index the authenticated receipt rows
  const byId = new Map(rows.map((row) => [row.id, row]));
  const jobs = [];
  // attach only the reviewed rules selected for this process branch
  for (const id of ids) {
    const row = byId.get(id);
    assert.notEqual(row, undefined, id);
    const job = schedule.scheduleJob(
      row.rule,
      // record delivery without running application work
      function inertCallback(fireDate) {
        output.push(
          record("fire", id, fireDate.getTime(), clock.now(), clock.elapsed())
        );
      }
    );
    assert.notEqual(job, null, id);
    jobs.push(job);
    output.push(record("register", id));
  }
  return jobs;
}

// execute one composed calendar and elapsed-queue case
async function scenario(name) {
  const specification = CASES[name];
  assert.notEqual(specification, undefined);
  denyNetwork();
  const clock = installClock(specification.initial);
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.execPath, NODE);
  assert.equal(process.versions.icu, "78.3");
  assert.equal(process.versions.tz, "2026b");
  assert.equal(
    Intl.DateTimeFormat().resolvedOptions().timeZone,
    specification.processZone === "Pacific" ? "America/Los_Angeles" : "UTC"
  );
  assert.equal(require("node-schedule/package.json").version, "2.1.1");
  assert.equal(require("long-timeout/package.json").version, "0.1.1");
  assert.equal(require("cron-parser/package.json").version, "4.9.0");
  assert.equal(require("luxon/package.json").version, "3.7.2");
  assert.equal(require("sorted-array-functions/package.json").version, "1.3.0");
  const schedule = require("node-schedule");
  const rows = loadInputs();
  const ids = selectedIds(specification.branch, specification.google);
  assert.equal(ids.includes("r19"), specification.google);
  assert.equal(ids.includes("r20"), specification.google);
  const output = [
    record("case", name, specification.processZone, specification.initial, 0),
  ];
  const jobs = register(schedule, rows, ids, clock, output);
  // apply clock inputs without treating a wall jump as a timer wake
  for (const [kind, delta] of specification.actions) {
    output.push(record(kind, delta));
    // dispatch only through the elapsed-clock operation
    if (kind === "advance") {
      await clock.advance(delta);
    } else {
      assert.equal(kind, "jump");
      clock.jump(delta);
    }
  }
  // cancel every retained recurrence and require empty virtual timer state
  for (const job of jobs) {
    assert.equal(job.cancel(), true);
  }
  assert.equal(clock.pending(), 0);
  output.push(record("end", name));
  return output;
}

// run one case in a fresh process or combine all child results
function main() {
  const selected = process.argv[2];
  // keep every installed scheduler global inside one case process
  if (selected) {
    assert.equal(Object.hasOwn(CASES, selected), true);
    scenario(selected).then(
      // emit one exact successful trace
      function succeeded(lines) {
        process.stdout.write(`${lines.join("\n")}\n`);
      },
      // expose the exact assertion failure
      function failed(error) {
        process.stderr.write(`${error.stack}\n`);
        process.exitCode = 1;
      }
    );
    return;
  }
  assert.equal(process.execPath, NODE);
  const output = [record("schema", "ferry-p3-scheduler-clock-composition-v1")];
  const covered = new Set();
  // isolate the scheduler global and effective process timezone for each case
  for (const [name, specification] of Object.entries(CASES)) {
    const child = spawnSync(NODE, [__filename, name], {
      cwd: ROOT,
      encoding: "utf8",
      env: {
        HOME: "/nonexistent",
        LC_ALL: "C",
        NODE_DISABLE_COMPILE_CACHE: "1",
        PATH: "/usr/bin:/bin",
        TZ:
          specification.processZone === "Pacific"
            ? "America/Los_Angeles"
            : "UTC",
      },
      maxBuffer: 1_048_576,
      timeout: 5_000,
    });
    assert.equal(child.status, 0, child.stderr);
    assert.equal(child.signal, null);
    assert.equal(child.stderr, "");
    // prove that the complete fixture covers every reviewed schedule identity
    for (const line of child.stdout.split("\n")) {
      // retain only registration identities in the coverage set
      if (line.startsWith("register\t")) {
        covered.add(line.slice("register\t".length));
      }
    }
    output.push(child.stdout.trimEnd());
  }
  assert.deepEqual(
    [...covered].sort(),
    Array.from(
      { length: 21 },
      // enumerate every authenticated receipt identity
      (_, index) => `r${String(index).padStart(2, "0")}`
    )
  );
  process.stdout.write(`${output.join("\n")}\n`);
}

main();
