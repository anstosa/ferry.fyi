// execute the canonical no-I/O branches through the actual TypeScript loader
const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const process = require("node:process");

const {
  createPublicSsrSnapshotLoader,
} = require("../../../server/ssr/publicSnapshot.ts");

const NULL_STRING = 0xffffffff;
const ROUTES = {
  A: { pathname: "/about", routeId: "about" },
  D: { pathname: "/data-sources", routeId: "data-sources" },
  E: { pathname: "/terms", routeId: "terms" },
  F: { pathname: "/forecasting", routeId: "forecasting" },
  I: { pathname: "/install", routeId: "install" },
  N: { pathname: "/not-a-public-route", routeId: "unknown-public-path" },
  P: { pathname: "/privacy", routeId: "privacy" },
  S: { pathname: "/support", routeId: "support" },
  T: { pathname: "/tickets", routeId: "tickets" },
  U: { pathname: "/supporter", routeId: "supporter" },
};
const input = readFileSync(0);
let offset = 0;
const serviceReads = [];
const services = new Proxy(
  {},
  {
    // every supported branch must remain independent of service methods
    get(_target, property) {
      return async () => {
        serviceReads.push(String(property));
        throw new Error(`unexpected service read: ${String(property)}`);
      };
    },
  }
);
const load = createPublicSsrSnapshotLoader({ services });

// borrow one complete input span
function take(length) {
  const end = offset + length;
  assert.ok(end <= input.length, "truncated fixture payload");
  const value = input.subarray(offset, end);
  offset = end;
  return value;
}

// decode one input byte
function byte() {
  return take(1)[0];
}

// decode one unsigned big-endian input integer
function uint32() {
  return take(4).readUInt32BE(0);
}

// decode one signed big-endian fixed clock
function int64() {
  const value = take(8).readBigInt64BE(0);
  const number = Number(value);
  assert.ok(Number.isSafeInteger(number), "unsafe fixed clock");
  return number;
}

// decode one required UTF-8 fixture string
function string() {
  return take(uint32()).toString("utf8");
}

// decode one nullable UTF-8 fixture string
function nullableString() {
  const length = uint32();
  // the all-ones length is the sole null sentinel
  if (length === NULL_STRING) {
    return null;
  }
  return take(length).toString("utf8");
}

// encode one opaque output frame
function frame(payload) {
  const length = Buffer.allocUnsafe(4);
  length.writeUInt32BE(payload.length);
  return Buffer.concat([length, payload]);
}

// load one canonical branch and return only its snapshot bytes
async function snapshot(record) {
  const hostname = record.host === "F" ? "ferry.fyi" : "howmanyboats.today";
  const route = ROUTES[record.kind];
  const result = await load({
    absoluteUrl: `https://${hostname}${route.pathname}`,
    contentRevision: record.contentRevision,
    fixedClock: new Date(record.fixedClockMillis),
    release: {
      publishedAt: record.publishedAt,
      version: record.version,
    },
  });
  assert.equal(result.classification, "snapshot");
  assert.equal(result.snapshot.routeId, route.routeId);
  assert.deepEqual(result.sourceDurationsMs, {});
  return Buffer.from(JSON.stringify(result.snapshot));
}

// decode every explicit fixture before running the asynchronous loader
function records() {
  const count = uint32();
  const values = [];
  // preserve the caller's fixture order
  for (let index = 0; index < count; index += 1) {
    const kind = String.fromCharCode(byte());
    const host = String.fromCharCode(byte());
    assert.ok(Object.hasOwn(ROUTES, kind), "unsupported fixture route");
    assert.ok(host === "F" || host === "H", "unsupported fixture host");
    values.push({
      kind,
      host,
      fixedClockMillis: int64(),
      contentRevision: string(),
      publishedAt: nullableString(),
      version: string(),
    });
  }
  assert.equal(offset, input.length, "trailing fixture bytes");
  return values;
}

// serialize exact canonical results without binding a transport
async function main() {
  const output = [];
  // observe each loader result independently
  for (const record of records()) {
    output.push(frame(await snapshot(record)));
  }
  assert.deepEqual(serviceReads, []);
  process.stdout.write(Buffer.concat(output));
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
