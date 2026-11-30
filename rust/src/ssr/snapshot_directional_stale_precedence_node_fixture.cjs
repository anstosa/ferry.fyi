// verify stale terminal state against the original snapshot loader
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const esbuild = require("esbuild");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixedClock = new Date("2026-11-24T18:00:00Z");

// read one repository input
function read(relativePath) {
  return fs.readFileSync(path.join(root, relativePath), "utf8");
}

// compile isolated typescript
function compile(source, parameterNames, filename) {
  const result = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.deepEqual(result.diagnostics, []);
  return compileFunction(result.outputText, parameterNames, { filename });
}

// evaluate only allowlisted dependencies
function inertModule(filename, allowed = {}) {
  const module = { exports: {} };
  // block unlisted imports
  const requireAllowed = (name) => {
    assert.ok(Object.hasOwn(allowed, name), `unexpected import: ${name}`);
    return allowed[name];
  };
  // preserve esm import hoisting
  const { code } = esbuild.transformSync(read(filename), {
    format: "cjs",
    loader: "ts",
    sourcefile: filename,
    target: "es2022",
  });
  compileFunction(code, ["module", "exports", "require"], { filename })(
    module,
    module.exports,
    requireAllowed
  );
  return module.exports;
}

// extract actual loader declarations
function extractLoader() {
  const file = "server/ssr/publicSnapshot.ts";
  const ast = ts.createSourceFile(
    file,
    read(file),
    ts.ScriptTarget.ES2022,
    true
  );
  const declarations = ast.statements
    .filter(ts.isVariableStatement)
    // inspect top-level declarations only
    .flatMap((statement) => [...statement.declarationList.declarations]);
  const names = [
    "required",
    "createPublicSsrTerminalResolver",
    "catalogIdForSlug",
    "createPublicSsrSnapshotLoader",
  ];
  // resolve each declaration once
  const values = names.map((name) => {
    // compare the actual declaration name
    const found = declarations.filter(
      (item) => item.name.getText(ast) === name
    );
    assert.equal(found.length, 1, name);
    return `const ${found[0].getText(ast)};`;
  });
  const failureNames = [
    "PublicSsrTransientFailure",
    "PublicSsrIntegrityFailure",
  ];
  const failures = ast.statements
    // keep actual failure classes
    .filter(
      (statement) =>
        ts.isClassDeclaration(statement) &&
        failureNames.includes(statement.name?.text)
    )
    // drop only the export marker
    .map((statement) => statement.getText(ast).replace(/^export /, ""));
  assert.equal(failures.length, failureNames.length);
  return compile(
    [...failures, ...values, "return createPublicSsrSnapshotLoader;"].join(
      "\n"
    ),
    [
      "TERMINAL_CATALOG",
      "createStaticPublicSsrTerminalResolver",
      "matchPublicSsrRoute",
      "publicQueryCacheKey",
      "getPublicSsrHostProfile",
      "getPublicSsrAdPlacementBinding",
      "samePublicSsrAdPlacementBinding",
      "dateFor",
      "toTerminal",
      "iso",
    ],
    file
  );
}

const catalog = JSON.parse(read("shared/data/terminals.json"));
const routeIds = JSON.parse(read("shared/data/route-terminal-ids.json"));
const routes = inertModule("shared/lib/ssrRoutes.ts");
const query = inertModule("shared/lib/ssrQueryPolicy.ts", {
  luxon: require("luxon"),
});
const ads = inertModule("shared/contracts/ads.ts", {
  "../data/route-terminal-ids.json": routeIds,
});
const placements = inertModule("shared/lib/ssrAdPlacement.ts", {
  "../contracts/ads": ads,
});
const matching = inertModule("shared/lib/ssrRouteMatch.ts", {
  "../data/route-terminal-ids.json": routeIds,
  "../data/terminals.json": catalog,
  "./ssrQueryPolicy": query,
  "./ssrRoutes": routes,
});
const build = extractLoader();
const resolver = matching.createStaticPublicSsrTerminalResolver(catalog);

// resolve the canonical fixture id
function idFor(slug) {
  const item = Object.entries(catalog).find(
    // match the canonical slug
    ([, entry]) => entry.slug === slug
  );
  assert.ok(item, slug);
  return item[0];
}

const departureId = idFor("seattle");
const selectedMate = { id: idFor("bainbridge") };
const priorMate = { id: idFor("bremerton") };

// verify one held-route race
async function verify({
  heldMate,
  mates,
  projectionFails,
  requestPath,
  redirectTo,
}) {
  const trace = [];
  const url = new URL(requestPath, "https://ferry.fyi");
  const match = matching.matchPublicSsrRoute(url, resolver);
  assert.equal(match?.route.kind, "dynamic");
  const binding =
    heldMate &&
    placements.getPublicSsrAdPlacementBinding(match, {
      arrivalTerminalId: heldMate.id,
      departureTerminalId: departureId,
    });
  // isolate the converter's failure ordering
  if (heldMate) {
    assert.equal(binding?.routeIdentity.arrivalTerminalId, heldMate.id);
  }
  // hold only the terminal converter seam
  const project = (row) => {
    trace.push(`project:${row.id}`);
    // abort only mate conversion
    if (projectionFails && row.id === selectedMate.id) {
      throw new Error("mate converter fixture");
    }
    return row;
  };
  // hold the independently validated day
  const routeDate = () => "2026-11-24";
  // hold absent source timestamps
  const noSourceTimestamp = () => null;
  // use a deterministic timer
  const clock = () => 0;
  const create = build(
    catalog,
    matching.createStaticPublicSsrTerminalResolver,
    matching.matchPublicSsrRoute,
    query.publicQueryCacheKey,
    matching.getPublicSsrHostProfile,
    placements.getPublicSsrAdPlacementBinding,
    placements.samePublicSsrAdPlacementBinding,
    routeDate,
    project,
    noSourceTimestamp
  );
  const load = create({
    monotonicClock: clock,
    services: {
      // return the second directory view
      async getTerminals() {
        trace.push("directory");
        return {
          [selectedMate.id]: selectedMate,
          [priorMate.id]: priorMate,
          [departureId]: { id: departureId, mates },
        };
      },
      // reject any notice read
      async getContent() {
        trace.push("notices");
        assert.fail("late route failure must not read notices");
      },
      // reject any ad reread
      async getAdCreative() {
        trace.push("ad-read");
        assert.fail("held ad must not be reread");
      },
    },
  });
  const result = load({
    absoluteUrl: url.toString(),
    fixedClock,
    ...(binding ? { adServingBinding: { ...binding, creative: null } } : {}),
  });
  // converter failure wins before route checks
  if (projectionFails) {
    await assert.rejects(result, {
      name: "PublicSsrTransientFailure",
      source: "route",
    });
  } else if (redirectTo) {
    // changed cardinality precedes other sources
    const loaded = await result;
    assert.equal(loaded.classification, "redirect");
    assert.equal(loaded.redirectTo, redirectTo);
  } else {
    // changed pair follows both conversions
    await assert.rejects(result, {
      name: "PublicSsrIntegrityFailure",
      message: "Public SSR ad placement binding mismatch",
    });
  }
  assert.deepEqual(trace, [
    "directory",
    `project:${selectedMate.id}`,
    ...(projectionFails ? [] : [`project:${departureId}`]),
  ]);
}

// exercise all affected route families
async function main() {
  const adSuffixes = ["/terminal", "/cameras", "/fare", ""];
  const directionalSuffixes = [
    "/cameras",
    "/fare",
    "",
    "/map",
    "/alerts",
    "/subscribe",
  ];
  let cases = 0;
  // verify stale ads for a changed mate
  for (const suffix of adSuffixes) {
    // exercise both converter outcomes
    for (const projectionFails of [false, true]) {
      await verify({
        heldMate: priorMate,
        mates: [selectedMate],
        projectionFails,
        requestPath: `/seattle${suffix}`,
      });
      cases += 1;
    }
  }
  // verify both cardinality transitions
  for (const suffix of directionalSuffixes) {
    const adBearing = adSuffixes.includes(suffix);
    // exercise both converter outcomes
    for (const projectionFails of [false, true]) {
      const base = `/seattle${suffix}`;
      const paired = `/seattle/bainbridge${suffix}`;
      await verify({
        heldMate: adBearing ? priorMate : undefined,
        mates: [selectedMate, priorMate],
        projectionFails,
        redirectTo: paired,
        requestPath: base,
      });
      await verify({
        heldMate: adBearing ? selectedMate : undefined,
        mates: [selectedMate],
        projectionFails,
        redirectTo: base,
        requestPath: paired,
      });
      cases += 2;
    }
  }
  assert.equal(cases, 32);
  console.log(
    `actual directional stale-state precedence: ${cases} cases passed`
  );
}

// fail the process on disagreement
main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
