// verify the actual loader's handling of a stored mate without a catalog slug
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const esbuild = require("esbuild");
const luxon = require("luxon");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedClock = new Date("2026-11-24T18:00:00Z");
const routeDate = "2026-11-24";
const nextRouteDate = "2026-11-25";
const offCatalogMateId = "store_held_new_mate";

// read one repository source
function read(file) {
  return fs.readFileSync(path.join(root, file), "utf8");
}

// evaluate one allowlisted shared module
function shared(file, allowed = {}) {
  const { code } = esbuild.transformSync(read(file), {
    format: "cjs",
    loader: "ts",
    sourcefile: file,
    target: "es2022",
  });
  const module = { exports: {} };
  // prevent unstated application imports
  const requireAllowed = (name) => {
    assert.ok(Object.hasOwn(allowed, name), `unexpected import: ${name}`);
    return allowed[name];
  };
  compileFunction(code, ["module", "exports", "require"], { filename: file })(
    module,
    module.exports,
    requireAllowed
  );
  return module.exports;
}

// extract the actual canonical resolver and snapshot loader
function extractLoader() {
  const file = "server/ssr/publicSnapshot.ts";
  const tree = ts.createSourceFile(
    file,
    read(file),
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = tree.statements
    .filter(ts.isVariableStatement)
    // retain only top-level declarations
    .flatMap((statement) => [...statement.declarationList.declarations]);
  const names = [
    "DEFAULT_ALERT_GUIDANCE",
    "required",
    "createPublicSsrTerminalResolver",
    "catalogIdForSlug",
    "createPublicSsrCanonicalResolver",
    "cameraFrames",
    "createPublicSsrSnapshotLoader",
  ];
  // resolve each actual declaration once
  const parts = names.map((name) => {
    // compare the original declaration name
    const hits = declarations.filter(
      (item) => item.name.getText(tree) === name
    );
    assert.equal(hits.length, 1, name);
    return `const ${hits[0].getText(tree)};`;
  });
  const failureNames = [
    "PublicSsrTransientFailure",
    "PublicSsrIntegrityFailure",
  ];
  const failures = tree.statements
    // retain the actual failure class behavior
    .filter(
      (statement) =>
        ts.isClassDeclaration(statement) &&
        failureNames.includes(statement.name?.text)
    )
    // drop only the class export marker
    .map((statement) => statement.getText(tree).replace(/^export /, ""));
  assert.equal(failures.length, failureNames.length);
  const source = [
    ...failures,
    ...parts,
    "return { createPublicSsrCanonicalResolver, createPublicSsrSnapshotLoader };",
  ].join("\n");
  const compiled = ts.transpileModule(source, {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
    reportDiagnostics: true,
  });
  assert.deepEqual(compiled.diagnostics, []);
  const parameters = [
    "TERMINAL_CATALOG",
    "DateTime",
    "createStaticPublicSsrTerminalResolver",
    "matchPublicSsrRoute",
    "publicQueryCacheKey",
    "getPublicSsrHostProfile",
    "getPublicSsrAdPlacementBinding",
    "samePublicSsrAdPlacementBinding",
    "dateFor",
    "toTerminal",
    "iso",
    "getRouteSeoMetadata",
  ];
  return compileFunction(compiled.outputText, parameters, { filename: file });
}

const catalog = JSON.parse(read("shared/data/terminals.json"));
const routeIds = JSON.parse(read("shared/data/route-terminal-ids.json"));
const routes = shared("shared/lib/ssrRoutes.ts");
const query = shared("shared/lib/ssrQueryPolicy.ts", { luxon });
const ads = shared("shared/contracts/ads.ts", {
  "../data/route-terminal-ids.json": routeIds,
});
const placements = shared("shared/lib/ssrAdPlacement.ts", {
  "../contracts/ads": ads,
});
const routing = shared("shared/lib/ssrRouteMatch.ts", {
  "../data/route-terminal-ids.json": routeIds,
  "../data/terminals.json": catalog,
  "./ssrQueryPolicy": query,
  "./ssrRoutes": routes,
});
const build = extractLoader();
const departure = Object.entries(catalog).find(
  // use the authoritative public departure slug
  ([, terminal]) => terminal.slug === "seattle"
);
assert.ok(departure);
assert.ok(!Object.hasOwn(catalog, offCatalogMateId));
const departureId = departure[0];

// execute the two actual owner reads around one held unknown mate
async function verify(view, heldFailure) {
  const trace = [];
  const all = {
    [departureId]: {
      id: departureId,
      mates: [{ id: offCatalogMateId }],
      cameras: [{ id: "dock-cam" }],
      bulletins: [{ id: "fixture-bulletin" }],
    },
    [offCatalogMateId]: { id: offCatalogMateId },
  };
  // hold the independently checked route day
  const dateFor = () => routeDate;
  // retain only the terminal projection ordering under test
  const project = (row, date) => {
    assert.equal(date, routeDate);
    trace.push(`project:${row.id}`);
    return row;
  };
  // hold absent source timestamps
  const sourceTimestamp = () => null;
  // reject any fabricated seo
  const failSeo = () => assert.fail("an unknown mate has no route SEO slug");
  const { createPublicSsrCanonicalResolver, createPublicSsrSnapshotLoader } =
    build(
      catalog,
      luxon.DateTime,
      routing.createStaticPublicSsrTerminalResolver,
      routing.matchPublicSsrRoute,
      query.publicQueryCacheKey,
      routing.getPublicSsrHostProfile,
      placements.getPublicSsrAdPlacementBinding,
      placements.samePublicSsrAdPlacementBinding,
      dateFor,
      project,
      sourceTimestamp,
      failSeo
    );
  const url = new URL(`/seattle${view.suffix}`, "https://ferry.fyi");
  const canonical = await createPublicSsrCanonicalResolver({
    // let the canonical owner read the same store-valid mate
    async getTerminals() {
      trace.push("canonical-directory");
      return all;
    },
  })(url);
  assert.equal(canonical.classification, "eligible");
  assert.equal(canonical.match.route.kind, "dynamic");
  assert.equal(Boolean(canonical.adPlacementBinding), view.ad);
  // keep the exact ad already selected by canonical admission
  if (view.ad) {
    assert.equal(
      canonical.adPlacementBinding.routeIdentity.arrivalTerminalId,
      offCatalogMateId
    );
  }
  // record and optionally reject one real source invocation
  const observe = (name) => {
    trace.push(name);
    // fail only at the requested held operation
    if (name === heldFailure) {
      throw new Error("held source fixture failure");
    }
  };
  const services = {
    // return the immutable second directory read
    async getTerminals() {
      trace.push("snapshot-directory");
      return all;
    },
    // reject any ad reread
    async getAdCreative() {
      trace.push("ad-reread");
      assert.fail("the injected ad must be retained");
    },
    // return one held notices payload
    async getContent() {
      observe("notices");
      return {
        announcements: [{ id: "fixture-notice" }],
        maintenance: { enabled: false, message: "" },
      };
    },
    // observe the exact unknown arrival in each schedule lookup
    async getSchedule(request) {
      assert.equal(request.arrivingId, offCatalogMateId);
      assert.equal(request.departingId, departureId);
      observe(`schedule:${request.date}`);
      return { status: "not-found" };
    },
    // provide one held status
    async getWsfStatus() {
      observe("wsf");
      return {};
    },
    // provide one held camera frame
    async getCameraFrames(ids) {
      assert.deepEqual(ids, ["dock-cam"]);
      observe("frames");
      return {
        frames: { "dock-cam": { cameraId: "dock-cam" } },
        sourceUpdatedAt: null,
      };
    },
    // observe the unknown arrival on the held policy result
    async getFareCatalog(request) {
      assert.equal(request.arrivingTerminalId, offCatalogMateId);
      assert.equal(request.departingTerminalId, departureId);
      assert.equal(request.roundTrip, false);
      assert.equal(request.tripDate, routeDate);
      observe("fare");
      return { kind: "unavailable", reason: "policy" };
    },
    // the not-found map schedule must never read vessels
    async getVessels() {
      trace.push("vessels");
      assert.fail("a not-found schedule must not read vessels");
    },
  };
  // use deterministic monotonic timing
  const monotonicClock = () => 0;
  const load = createPublicSsrSnapshotLoader({ monotonicClock, services });
  const result = load({
    absoluteUrl: url.toString(),
    fixedClock,
    ...(canonical.adPlacementBinding
      ? {
          adServingBinding: { ...canonical.adPlacementBinding, creative: null },
        }
      : {}),
  });
  const primaryFails = heldFailure === view.primary;
  await assert.rejects(result, {
    name: "PublicSsrTransientFailure",
    source: primaryFails ? view.primaryKey : heldFailure || "route",
  });
  assert.deepEqual(trace, [
    "canonical-directory",
    "snapshot-directory",
    `project:${offCatalogMateId}`,
    `project:${departureId}`,
    ...view.reads,
    ...(primaryFails && !view.parallel ? [] : ["notices"]),
  ]);
}

// verify normal effects and both earlier source-failure styles
async function main() {
  const views = [
    {
      suffix: "",
      reads: [`schedule:${routeDate}`, `schedule:${nextRouteDate}`, "wsf"],
      ad: true,
      primary: `schedule:${routeDate}`,
      primaryKey: "schedule",
      parallel: true,
    },
    {
      suffix: "/cameras",
      reads: ["frames"],
      ad: true,
      primary: "frames",
      primaryKey: "cameraFrames",
      parallel: true,
    },
    {
      suffix: "/fare",
      reads: ["fare"],
      ad: true,
      primary: "fare",
      primaryKey: "fares",
      parallel: false,
    },
    {
      suffix: "/map",
      reads: [`schedule:${routeDate}`],
      ad: false,
      primary: `schedule:${routeDate}`,
      // map attributes its schedule prerequisite to vessels
      primaryKey: "vessels",
      parallel: false,
    },
    { suffix: "/alerts", reads: [], ad: false },
    { suffix: "/subscribe", reads: [], ad: false },
  ];
  let cases = 0;
  // include every directional view but not terminal-only seo
  for (const view of views) {
    await verify(view, null);
    await verify(view, "notices");
    cases += 2;
    // exercise a primary source error where applicable
    if (view.primary) {
      await verify(view, view.primary);
      cases += 1;
    }
  }
  assert.equal(cases, 16);
  console.log(
    `actual directional off-catalog mate precedence: ${cases} cases passed`
  );
}

// signal an oracle failure
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
