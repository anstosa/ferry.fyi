// execute the actual canonical resolver through inert terminal-store fixtures
const assert = require("node:assert/strict");
const process = require("node:process");
const { createInterface } = require("node:readline");
const { URL } = require("node:url");

const publicSnapshot = require("../../../server/ssr/publicSnapshot.ts");
const queryPolicy = require("../../../shared/lib/ssrQueryPolicy.ts");
const createResolver = publicSnapshot.createPublicSsrCanonicalResolver;
const TransientFailure = publicSnapshot.PublicSsrTransientFailure;
assert.equal(typeof createResolver, "function");

// decode one compact keyed terminal collection
function terminals(value) {
  // an empty record settles successfully
  if (value === "-") return {};
  const result = {};
  // preserve record keys and mate order
  for (const row of value.split("|")) {
    const [key, id, mates] = row.split(":");
    assert.ok(key && id && mates !== undefined);
    result[key] = {
      id,
      ...(mates === "~"
        ? {}
        : {
            mates: mates
              ? mates.split(",").map((mateId) => ({ id: mateId }))
              : [],
          }),
    };
  }
  return result;
}

// encode an optional compact output field
function field(value) {
  return value === undefined || value === null || value === "" ? "-" : value;
}

// serialize only fields consumed by downstream admission and cache identity
function output(id, reads, result) {
  const match = result.match;
  const ad = result.adPlacementBinding;
  return [
    id,
    result.classification,
    String(reads),
    field(match?.route.id),
    field(match?.route.kind),
    field(match?.canonicalPath),
    field(match?.routePath),
    field(match?.params.terminalSlug),
    field(match?.params.mateSlug),
    match ? field(queryPolicy.publicQueryCacheKey(match.query)) : "-",
    field(result.redirectTo),
    field(ad?.placementKey),
    field(ad?.routeIdentity.arrivalTerminalId),
    field(ad?.routeIdentity.departureTerminalId),
    field(ad?.routeIdentity.canonicalPath),
    field(ad?.routeIdentity.routeId),
  ].join("\t");
}

// resolve one inert case with an observable terminal-read count
async function observe(line) {
  const [id, hostname, pathname, search, pureOnly, storeFixture] =
    line.split("\t");
  assert.ok(id && hostname && pathname && search && pureOnly && storeFixture);
  let reads = 0;
  const storeError = new Error("inert terminal store failure");
  const resolve = createResolver({
    // expose only the canonical terminal collection effect
    async getTerminals() {
      reads += 1;
      // reject only the explicit store-error fixture
      if (storeFixture === "!") throw storeError;
      return terminals(storeFixture);
    },
  });
  try {
    const result = await resolve(
      new URL(`https://${hostname}${pathname}${search === "-" ? "" : search}`),
      { pureOnly: pureOnly === "yes" }
    );
    return output(id, reads, result);
  } catch (error) {
    // retain the source's typed transient route failure
    if (error instanceof TransientFailure) {
      return `${id}\ttransient-route\t${reads}`;
    }
    // retain injected store failures distinctly
    if (error === storeError) {
      return `${id}\tstore-error\t${reads}`;
    }
    // retain the current invalid placement direction failure
    if (error?.message === "Invalid ad placement direction") {
      return `${id}\tinvalid-ad\t${reads}`;
    }
    throw error;
  }
}

const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
// preserve fixture order across asynchronous resolver calls
async function main() {
  // await each input before reading the next result
  for await (const line of lines) {
    process.stdout.write(`${await observe(line)}\n`);
  }
}

// surface an unexpected closed-fixture failure
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
