"use strict";

/* global __dirname, __filename, process */

const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const { createHash } = require("node:crypto");
const dns = require("node:dns");
const fs = require("node:fs");
const http = require("node:http");
const https = require("node:https");
const net = require("node:net");
const path = require("node:path");
const vm = require("node:vm");

const NODE = "/home/ubuntu/n/bin/node";
const ROOT = path.resolve(__dirname, "../..");
const SERVER = path.join(ROOT, "server/server.ts");
const CAMERA = path.join(ROOT, "server/lib/openaiCameraSchedule.ts");
const SERVER_HASH =
  "2a800de0e1b1c078f731d9422f7a8d0a427a358ab0273b239350914ee5d26ff7";
const CAMERA_HASH =
  "1bbec9021298392a6da86877aa63cee665088faa9f66b0eea057b9e2d1828046";
const INVOCATION_HASH =
  "db7a47b73958e67308b0be50992e8243f7c5bf322ac43cea34693e8fb9628253";
const SORTED_HASH =
  "d55ef3895f7d88805d4d6eeab000bdc8d393cb55ec4784e6242a5e09cbe2b14e";
const ANCHOR = Date.parse("2026-01-15T04:00:00.000Z");
const CASES = ["active-equal", "web-equal", "active-forward"];

// hash one exact local input
function hash(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

// prevent external effects
function denyNetwork() {
  // reject every supported transport
  function deny() {
    throw new Error("unexpected scheduler transport");
  }
  globalThis.fetch = deny;
  dns.lookup = deny;
  net.Server.prototype.listen = deny;
  net.Socket.prototype.connect = deny;
  http.request = deny;
  http.get = deny;
  https.request = deny;
  https.get = deny;
}

// model elapsed timers separately
function installClock(initialWall) {
  const RealDate = globalThis.Date;
  const timers = new Map();
  let elapsed = 0;
  let emitted = 0;
  let nextId = 1;
  let wall = initialWall;

  class VirtualDate extends RealDate {
    // preserve explicit conversions
    constructor(...args) {
      super(...(args.length === 0 ? [wall] : args));
    }

    // expose virtual wall time
    static now() {
      return wall;
    }
  }

  globalThis.Date = VirtualDate;
  // reject unrelated timer forms
  globalThis.setInterval = function rejectInterval() {
    throw new Error("unexpected interval");
  };
  // retain each elapsed deadline
  globalThis.setTimeout = function virtualTimeout(callback, delay, ...args) {
    assert.equal(typeof callback, "function");
    assert.equal(Number.isFinite(delay), true);
    assert.equal(delay >= 0 && delay <= 2 ** 31 - 1, true);
    const handle = {
      id: nextId,
      due: elapsed + Math.max(1, Math.trunc(delay)),
      // preserve scheduler handle calls
      ref() {},
      // preserve scheduler handle calls
      unref() {},
    };
    nextId += 1;
    timers.set(handle.id, { args, callback, handle });
    return handle;
  };
  // remove one exact elapsed deadline
  globalThis.clearTimeout = function virtualClear(handle) {
    // ignore an empty clear
    if (handle) {
      timers.delete(handle.id);
    }
  };

  return {
    // expose elapsed time
    elapsed() {
      return elapsed;
    },
    // move only civil time
    jump(delta) {
      wall += delta;
    },
    // expose civil time
    now() {
      return wall;
    },
    // expose timer count
    pending() {
      return timers.size;
    },
    // deliver elapsed deadlines
    async advance(delta) {
      const end = elapsed + delta;
      // deliver in timer order
      for (;;) {
        const next = [...timers.values()].sort(
          function timerOrder(left, right) {
            return (
              left.handle.due - right.handle.due ||
              left.handle.id - right.handle.id
            );
          }
        )[0];
        // stop after the requested elapsed boundary
        if (!next || next.handle.due > end) {
          break;
        }
        wall += next.handle.due - elapsed;
        elapsed = next.handle.due;
        timers.delete(next.handle.id);
        emitted += 1;
        assert.equal(emitted <= 128, true);
        next.callback(...next.args);
        await flush();
      }
      wall += end - elapsed;
      elapsed = end;
      await flush();
    },
  };
}

// drain promise continuations
async function flush() {
  // use a fixed upper bound
  for (let index = 0; index < 16; index += 1) {
    await Promise.resolve();
  }
}

// load one constants-only module
function loadCameraMinutes(ts, source) {
  const compiled = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: CAMERA,
    reportDiagnostics: true,
  });
  assert.deepEqual(compiled.diagnostics, []);
  const exports = {};
  vm.runInNewContext(
    compiled.outputText,
    { Array, exports },
    {
      filename: CAMERA,
      timeout: 1_000,
    }
  );
  const minutes = Array.from(exports.OPENAI_CAMERA_SCHEDULE_MINUTES);
  assert.deepEqual(minutes, [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55]);
  assert.equal(exports.OPENAI_CAMERA_SLOT_MS, 300_000);
  return minutes;
}

// locate one named declaration
function findFunction(ts, sourceFile, name) {
  let selected = null;
  // inspect top-level declarations only
  for (const statement of sourceFile.statements) {
    // retain the exact named function
    if (ts.isFunctionDeclaration(statement) && statement.name?.text === name) {
      assert.equal(selected, null);
      selected = statement;
    }
  }
  assert.notEqual(selected, null, name);
  assert.notEqual(selected.body, undefined, name);
  return selected;
}

// decode one static rule value
function literal(ts, node, constants) {
  // accept only exact numeric literals
  if (ts.isNumericLiteral(node)) {
    return Number(node.text);
  }
  // recurse over exact arrays
  if (ts.isArrayLiteralExpression(node)) {
    return node.elements.map(function arrayValue(element) {
      return literal(ts, element, constants);
    });
  }
  // resolve the one reviewed constant
  if (ts.isIdentifier(node) && Object.hasOwn(constants, node.text)) {
    return constants[node.text];
  }
  assert.fail("unsupported schedule value: " + node.getText());
}

// decode one static recurrence object
function ruleObject(ts, node, constants) {
  assert.equal(ts.isObjectLiteralExpression(node), true);
  const rule = {};
  // accept ordinary property assignments
  for (const property of node.properties) {
    assert.equal(ts.isPropertyAssignment(property), true);
    const name = property.name.getText().replace(/^["']|["']$/g, "");
    assert.equal(["hour", "minute", "second", "tz"].includes(name), true, name);
    // preserve an explicit timezone
    if (ts.isStringLiteral(property.initializer)) {
      rule[name] = property.initializer.text;
    } else {
      rule[name] = literal(ts, property.initializer, constants);
    }
  }
  return rule;
}

// extract direct schedule registrations
function registrations(ts, sourceFile, functionName, constants) {
  const declaration = findFunction(ts, sourceFile, functionName);
  const found = [];
  // inspect every expression below the function
  function visit(node) {
    // retain only direct scheduleJob calls
    if (
      ts.isCallExpression(node) &&
      ts.isIdentifier(node.expression) &&
      node.expression.text === "scheduleJob"
    ) {
      assert.equal(node.arguments.length, 2);
      const wrapper = node.arguments[1];
      assert.equal(ts.isCallExpression(wrapper), true);
      assert.equal(ts.isIdentifier(wrapper.expression), true);
      assert.equal(wrapper.expression.text, "safeScheduledTask");
      assert.equal(ts.isStringLiteral(wrapper.arguments[0]), true);
      found.push({
        label: wrapper.arguments[0].text,
        rule: ruleObject(ts, node.arguments[0], constants),
      });
      return;
    }
    ts.forEachChild(node, visit);
  }
  visit(declaration.body);
  return found;
}

// freeze exact inputs and declarations
function loadRegistrations() {
  const serverBytes = fs.readFileSync(SERVER);
  const cameraBytes = fs.readFileSync(CAMERA);
  assert.equal(hash(serverBytes), SERVER_HASH);
  assert.equal(hash(cameraBytes), CAMERA_HASH);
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
  const ts = require(path.join(ROOT, "node_modules/typescript"));
  const sourceFile = ts.createSourceFile(
    SERVER,
    serverBytes.toString("utf8"),
    ts.ScriptTarget.ESNext,
    true,
    ts.ScriptKind.TS
  );
  const constants = {
    OPENAI_CAMERA_SCHEDULE_MINUTES: loadCameraMinutes(
      ts,
      cameraBytes.toString("utf8")
    ),
  };
  const active = registrations(ts, sourceFile, "startScheduler", constants);
  const web = registrations(
    ts,
    sourceFile,
    "startWsfCacheRefreshJobs",
    constants
  );
  assert.equal(active.length, 9);
  assert.equal(web.length, 4);
  return { active, web };
}

// escape one opaque label
function checkedLabel(label) {
  assert.doesNotMatch(label, /[\t\r\n]/);
  return label;
}

// format one record
function record(kind, ...fields) {
  return [kind, ...fields].join("\t");
}

// emit independent recurrence edges
function calendarRows(job, label, horizon) {
  const invocation = job.pendingInvocations[0];
  assert.notEqual(invocation, undefined);
  const rule = invocation.recurrenceRule;
  const rows = [];
  let current = invocation.fireDate.getTime();
  let count = 0;
  // compute successors without callbacks
  while (current - ANCHOR <= horizon) {
    const successor = rule.nextInvocationDate(new Date(current));
    assert.notEqual(successor, null);
    assert.equal(successor.getTime() > current, true);
    count += 1;
    assert.equal(count <= 32, true);
    rows.push(
      record("slot", label, current - ANCHOR, successor.getTime() - ANCHOR)
    );
    current = successor.getTime();
  }
  return rows;
}

// execute one inert queue case
async function scenario(name) {
  denyNetwork();
  assert.equal(process.version, "v24.16.0");
  assert.equal(process.execPath, NODE);
  assert.equal(require("node-schedule/package.json").version, "2.1.1");
  assert.equal(require("long-timeout/package.json").version, "0.1.1");
  assert.equal(require("cron-parser/package.json").version, "4.9.0");
  assert.equal(require("sorted-array-functions/package.json").version, "1.3.0");
  const clock = installClock(ANCHOR - 100);
  const schedule = require("node-schedule");
  const all = loadRegistrations();
  const selected = name === "web-equal" ? all.web : all.active;
  const output = [record("case", name, -100, 0)];
  const jobs = [];

  // register in source order
  for (const entry of selected) {
    const label = checkedLabel(entry.label);
    const job = schedule.scheduleJob(
      entry.rule,
      function inertCallback(fireDate) {
        output.push(
          record(
            "fire",
            label,
            fireDate.getTime() - ANCHOR,
            clock.now() - ANCHOR,
            clock.elapsed()
          )
        );
      }
    );
    assert.notEqual(job, null);
    jobs.push(job);
    output.push(
      record("enqueue", label, job.nextInvocation().getTime() - ANCHOR)
    );
    output.push(...calendarRows(job, label, 1_200_000));
  }

  // cross several pending slots
  if (name === "active-forward") {
    output.push(record("advance", 50));
    await clock.advance(50);
    output.push(record("jump", 310_000));
    clock.jump(310_000);
    output.push(record("advance", 70));
    await clock.advance(70);
  } else {
    // reach only the shared initial slot
    output.push(record("advance", 104));
    await clock.advance(104);
  }

  // cancel every future recurrence
  for (const job of jobs) {
    assert.equal(job.cancel(), true);
  }
  assert.equal(clock.pending(), 0);
  output.push(record("end", name));
  return output;
}

// render all cases from fresh processes
function main() {
  const selected = process.argv[2];
  // run one isolated global scheduler
  if (selected) {
    assert.equal(CASES.includes(selected), true);
    scenario(selected).then(
      // return one deterministic record set
      function succeeded(lines) {
        process.stdout.write(lines.join("\n") + "\n");
      },
      // expose one deterministic failure
      function failed(error) {
        process.stderr.write(error.stack + "\n");
        process.exitCode = 1;
      }
    );
    return;
  }

  const output = [
    record("schema", "ferry-p3-scheduler-slots-v1"),
    record("anchor", ANCHOR),
    record("source", "server/server.ts", SERVER_HASH),
    record("source", "server/lib/openaiCameraSchedule.ts", CAMERA_HASH),
    record("source", "node-schedule/lib/Invocation.js", INVOCATION_HASH),
    record("source", "sorted-array-functions/index.js", SORTED_HASH),
  ];
  // isolate each scheduler global
  for (const name of CASES) {
    const child = spawnSync(NODE, [__filename, name], {
      cwd: ROOT,
      encoding: "utf8",
      env: {
        HOME: "/nonexistent",
        LC_ALL: "C",
        NODE_DISABLE_COMPILE_CACHE: "1",
        PATH: "/usr/bin:/bin",
        TZ: "UTC",
      },
      maxBuffer: 65_536,
      timeout: 5_000,
    });
    assert.equal(child.status, 0, child.stderr);
    assert.equal(child.signal, null);
    assert.equal(child.stderr, "");
    output.push(child.stdout.trimEnd());
  }
  process.stdout.write(output.join("\n") + "\n");
}

module.exports = Object.freeze({ denyNetwork, installClock, record });

// run the original witness only when invoked as its entry point
if (require.main === module) {
  main();
}
