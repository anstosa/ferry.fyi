"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const express = require("express");

const cases = [
  ["report-at-cap", "report", "4096", "json", "2048,2048"],
  ["report-declared-over", "report", "4097", "json", "-"],
  ["ads-stream-over", "ads", "absent", "json", "2048,1"],
  ["ordinary-at-cap", "ordinary", "102400", "json", "51200,51200"],
  ["ordinary-length-mismatch", "ordinary", "100", "json", "99"],
  ["web-unselected", "web", "102401", "other", "-"],
  ["native-still-guarded", "native", "4096", "json", "4096"],
  ["revenue-still-limited", "revenue", "262144", "json", "262144"],
  ["body-free-route", "none", "absent", "other", "-"],
  ["forged-selection", "forged", "1024", "json", "1024"],
];

const serverSource = fs.readFileSync("/fixture/server.ts", "utf8");
const adReportSource = fs.readFileSync("/fixture/adReports.ts", "utf8");
const revenueCatSource = fs.readFileSync("/fixture/revenueCatWebhook.ts", "utf8");
const nativeSource = fs.readFileSync("/fixture/leaderboardAutomaticNative.ts", "utf8");
const bodyParserSource = fs.readFileSync(
  "/fixture/node_modules/body-parser/lib/utils.js",
  "utf8"
);

// prove every effect token appears in the current source order
function assertOrdered(source, needles) {
  let cursor = -1;
  // walk the exact source tokens without importing application modules
  for (const needle of needles) {
    const next = source.indexOf(needle, cursor + 1);
    assert.notEqual(next, -1, `missing source token: ${needle}`);
    assert.ok(next > cursor, `out-of-order source token: ${needle}`);
    cursor = next;
  }
}

assertOrdered(serverSource, [
  'app.use("/api/leaderboards/native", nativeAutomaticHandler);',
  'app.use("/api/ads", express.json({ limit: "2kb" }));',
  "app.use(express.json());",
  'app.use("/api", apiHandler);',
  'app.use("/api", apiErrorHandler);',
  'app.use("/", staticHandler);',
]);
assert.match(bodyParserSource, /\? 102400 \/\/ 100kb default/u);
assert.match(adReportSource, /const json = express\.json\(\{ limit: "4kb" \}\)/u);
assert.match(adReportSource, /router\.post\("\/report-data", json, limiter,/u);
assert.match(revenueCatSource, /express\.raw\(\{ limit: "256kb", type: "application\/json" \}\)/u);
assert.match(revenueCatSource, /router\.post\("\/production", limiter, rawBody,/u);
assertOrdered(nativeSource, [
  "const router = Router({ caseSensitive: true, strict: true });",
  "// reject transport and origin confusion",
  "// reject compressed request bodies",
  "// reject query-bearing native routes",
  "const requireCandidateMediaType",
  "const requireCandidateContentLength",
  "const parseCandidate = express.json({",
  'router.post(\n    "/candidates",',
]);

// map one current ingress profile to its parser and response owner
function selected(kind) {
  switch (kind) {
    case "ads":
      return ["immediate", "ads-json", 2048, "global", "ordinary-api", "-"];
    case "ordinary":
      return ["immediate", "common-json", 102400, "global", "ordinary-api", "-"];
    case "web":
      return ["immediate", "common-json", 102400, "global", "outer-default", "-"];
    case "report":
      return ["immediate", "ad-report-json", 4096, "ad-report-route", "outer-default", "-"];
    case "native":
      return ["route-local", "native-json", 4096, "native-route", "native-route", "native-transport-origin"];
    case "revenue":
      return ["route-local", "revenuecat-raw", 262144, "revenuecat-route", "ordinary-api", "revenuecat-rate-limit"];
    case "none":
      return ["none", "-", 0, "-", "-", "-"];
    case "forged":
      return ["inconsistent", "-", 0, "-", "-", "-"];
    default:
      throw new Error(`unknown fixture kind: ${kind}`);
  }
}

// project the bounded admission and charge order without decoding bytes
function observe(fixture) {
  const [id, kind, declared, media, charges] = fixture;
  const [plan, profile, limit, parser, boundary, requirement] = selected(kind);
  const trace = ["select"];
  // guarded routes cannot admit body bytes in this handoff
  if (plan === "route-local") {
    trace.push("defer");
    return [id, plan, profile, limit, parser, boundary, requirement, "deferred", trace.join(",")];
  }
  // body-free and incoherent selections stop before parser admission
  if (plan === "none" || plan === "inconsistent") {
    trace.push(plan === "none" ? "forward" : "reject");
    return [id, plan, profile, limit, parser, boundary, requirement, plan === "none" ? "no-parser" : "inconsistent", trace.join(",")];
  }
  trace.push("admit");
  // unselected media falls through before declared-length validation
  if (media !== "json") {
    trace.push("unselected", "forward");
    return [id, plan, profile, limit, parser, boundary, requirement, "unselected", trace.join(",")];
  }
  const expected = declared === "absent" ? null : Number(declared);
  // identity declarations are rejected before allocating a budget
  if (expected !== null && expected > limit) {
    trace.push("refuse");
    return [id, plan, profile, limit, parser, boundary, requirement, "refused:payload-too-large", trace.join(",")];
  }
  let total = 0;
  // charge each decoded representation chunk before forwarding
  for (const chunk of charges === "-" ? [] : charges.split(",").map(Number)) {
    // the first overflow permanently refuses the candidate representation
    if (chunk > limit - total) {
      trace.push("refuse");
      return [id, plan, profile, limit, parser, boundary, requirement, "refused:payload-too-large", trace.join(",")];
    }
    total += chunk;
    trace.push("charge");
  }
  trace.push("finish");
  // an identity declaration must equal the complete representation size
  if (expected !== null && expected !== total) {
    trace.push("refuse");
    return [id, plan, profile, limit, parser, boundary, requirement, "refused:length-mismatch", trace.join(",")];
  }
  trace.push("forward");
  return [id, plan, profile, limit, parser, boundary, requirement, `accepted:${total}`, trace.join(",")];
}

// observe Express error-mode mount matching without parsing or socket I/O
function errorOwner(path, mount) {
  return new Promise((resolve, reject) => {
    const app = express();
    const router = express.Router();
    router.post("/fixture", (request, response, next) => {
      assert.ok(request);
      assert.ok(response);
      next(new Error("inert parser refusal"));
    });
    app.use(mount, router);
    app.use("/api", (error, request, response, next) => {
      assert.equal(error.message, "inert parser refusal");
      assert.ok(request);
      assert.equal(typeof next, "function");
      response.fixtureOwner = "ordinary-api";
      response.end();
    });
    app.use((error, request, response, next) => {
      assert.equal(error.message, "inert parser refusal");
      assert.ok(request);
      assert.equal(typeof next, "function");
      response.fixtureOwner = "outer-default";
      response.end();
    });
    const socket = { remoteAddress: "127.0.0.1" };
    const request = Object.assign(Object.create(express.request), {
      app,
      connection: socket,
      headers: { host: "ferry.fyi" },
      method: "POST",
      socket,
      url: path,
    });
    const headers = new Map();
    const response = Object.assign(Object.create(express.response), {
      app,
      req: request,
      statusCode: 200,
      // read one inert response header
      getHeader(name) {
        return headers.get(name.toLowerCase());
      },
      // store one inert response header
      setHeader(name, value) {
        headers.set(name.toLowerCase(), value);
      },
      // remove one inert response header
      removeHeader(name) {
        headers.delete(name.toLowerCase());
      },
      // resolve only the error handler that Express selected
      end() {
        resolve(this.fixtureOwner);
      },
    });
    request.res = response;
    // fail if the synthetic error escapes both installed boundaries
    app.handle(request, response, reject);
  });
}

// emit shared inputs or the source-grounded inert projection
async function main() {
  // preserve one declared matrix for both runtimes
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${cases.map((fixture) => fixture.join("\t")).join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  assert.equal(
    await errorOwner("/ad-reports/fixture", "/ad-reports"),
    "outer-default"
  );
  assert.equal(
    await errorOwner(
      "/api/supporter/revenuecat/webhook/fixture",
      "/api/supporter/revenuecat/webhook"
    ),
    "ordinary-api"
  );
  process.stdout.write(`${cases.map((fixture) => observe(fixture).join("\t")).join("\n")}\n`);
}

// surface one bounded fixture error without partial success
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
