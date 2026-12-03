"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

// compile the actual type-only-import manifest without loading the application
function inertManifest(filename) {
  const result = ts.transpileModule(fs.readFileSync(filename, "utf8"), {
    fileName: filename,
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  // refuse syntax drift before examining actual generated policy
  if (result.diagnostics?.length) {
    throw new Error(ts.formatDiagnostics(result.diagnostics, "/fixture", "\n"));
  }
  const record = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "require"], {
    filename,
  })(record, record.exports, (name) => assert.fail(`closed import: ${name}`));
  return record.exports.PUBLIC_SSR_ROUTE_MANIFEST;
}

const manifest = inertManifest(
  process.env.ROUTES_FILE ?? "/fixture/ssrRoutes.ts"
);
const reviewedDynamic = [
  "home",
  "today",
  "leaderboards",
  "leaderboards-terminal",
  "leaderboards-vessel",
  "terminal-schedule",
  "mate-schedule",
  "terminal-cameras",
  "mate-cameras",
  "terminal-details",
  "terminal-fares",
  "mate-fares",
  "terminal-map",
  "mate-map",
  "terminal-alerts",
  "mate-alerts",
  "terminal-subscribe",
  "mate-subscribe",
];
const redirectOnlyDynamic = ["mate-details"];
const requiredAd = [
  "home",
  "terminal-schedule",
  "mate-schedule",
  "terminal-cameras",
  "mate-cameras",
  "terminal-details",
  "terminal-fares",
  "mate-fares",
];
const dynamic = manifest.filter((route) => route.kind === "dynamic");
const actualReviewed = dynamic
  .filter((route) => !redirectOnlyDynamic.includes(route.id))
  .map((route) => route.id);
const actualRedirectOnly = dynamic
  .filter((route) => redirectOnlyDynamic.includes(route.id))
  .map((route) => route.id);
const actualAd = dynamic
  .filter(
    (route) =>
      reviewedDynamic.includes(route.id) && route.requiredSources.includes("ad")
  )
  .map((route) => route.id);
assert.deepEqual(actualReviewed, reviewedDynamic);
assert.deepEqual(actualRedirectOnly, redirectOnlyDynamic);
assert.deepEqual(actualAd, requiredAd);
const summary = {
  documentDynamic: actualReviewed.length,
  dynamic: dynamic.length,
  neutral: manifest.filter((route) => route.kind === "not-found").length,
  privateOrRedirect: manifest.filter((route) =>
    ["private", "redirect"].includes(route.kind)
  ).length,
  requiredAd: actualAd.length,
  redirectOnlyDynamic: actualRedirectOnly.length,
  static: manifest.filter((route) => route.kind === "static").length,
};
assert.deepEqual(summary, {
  documentDynamic: 18,
  dynamic: 19,
  neutral: 1,
  privateOrRedirect: 12,
  requiredAd: 8,
  redirectOnlyDynamic: 1,
  static: 9,
});
process.stdout.write(`${JSON.stringify(summary)}\n`);
