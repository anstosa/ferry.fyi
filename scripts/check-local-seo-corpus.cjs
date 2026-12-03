#!/usr/bin/env node

// check only a locally owned release, never the production origin
const assert = require("node:assert/strict");
const fs = require("node:fs");
const https = require("node:https");
const { JSDOM } = require("jsdom");
const { requireCanonicalRouteCorpus } = require("./local-seo-corpus-graph.ts");
const ROUTE_TERMINAL_IDS = require("../shared/data/route-terminal-ids.json");
const TERMINALS = require("../shared/data/terminals.json");
const {
  auditIndexableSeoDescriptions,
  SEO_INDEXABLE_PATHS,
  SEO_INDEXABLE_ROUTE_VIEWS,
} = require("../shared/lib/seo.ts");
const {
  getCanonicalRouteBasePath,
  getStaticPublicSsrTerminalSlug,
} = require("../shared/lib/ssrRouteMatch.ts");

// normalize user-visible metadata for duplicate detection
const normalized = (value) => value.trim().replace(/\s+/g, " ").toLowerCase();

const args = new Map();
// accept paired command arguments only
assert.equal((process.argv.length - 3) % 2, 0, "paired arguments required");
for (let index = 3; index < process.argv.length; index += 2) {
  args.set(process.argv[index], process.argv[index + 1]);
}
const endpoint = new URL(args.get("--base-url") ?? "https://127.0.0.1:4082");
assert.equal(endpoint.protocol, "https:", "use the local TLS listener");
assert.equal(endpoint.hostname, "127.0.0.1", "loopback only");
assert.equal(endpoint.pathname, "/", "base origin only");
const host = args.get("--host") ?? "dev.ferry.fyi";
assert.ok(
  ["dev.ferry.fyi", "ferry.fyi"].includes(host),
  "known local host profile"
);
const release = args.get("--release");
assert.ok(release, "exact local release label required");
const output = args.get("--output");
const scope = args.get("--scope") ?? "complete";
assert.ok(
  ["complete", "leaderboards", "live-safe"].includes(scope),
  "known audit scope"
);
const expectedLeaderboards = args.get("--expect-leaderboards");
assert.ok(
  ["enabled", "disabled"].includes(expectedLeaderboards),
  "explicit leaderboard indexing expectation required"
);
assert.ok(
  scope !== "leaderboards" || expectedLeaderboards === "enabled",
  "leaderboard-only audit requires enabled indexing"
);

// build expected URL ownership from checked-in data, independently of served sitemap
function expectedCorpus() {
  const expected = new Set(SEO_INDEXABLE_PATHS);
  // require the full canonical graph rather than discarding unresolved source identities
  for (const { path, terminalSlug } of requireCanonicalRouteCorpus(
    ROUTE_TERMINAL_IDS,
    TERMINALS,
    getStaticPublicSsrTerminalSlug,
    getCanonicalRouteBasePath
  )) {
    expected.add(path);
    expected.add(`/${terminalSlug}/terminal`);
    // include the complete set of indexable route views
    for (const view of SEO_INDEXABLE_ROUTE_VIEWS)
      expected.add(`${path}/${view}`);
  }
  return expected;
}

// bound every read and reject redirects for canonical paths
function read(path, accept) {
  // reject network-path references and keep every request on the loopback origin
  const target = new URL(path, endpoint);
  assert.equal(target.origin, endpoint.origin);
  // settle one bounded local transport request
  return new Promise((resolve, reject) => {
    const request = https.get(
      target,
      {
        headers: {
          Accept: accept,
          Host: host,
          "User-Agent": "Ferry FYI local corpus verification",
        },
      },
      // collect the raw response without redirecting
      (response) => {
        const chunks = [];
        let size = 0;
        // bound the stored HTML and keep the whole request within its deadline
        response.on("data", (chunk) => {
          size += chunk.length;
          // abort before exceeding the body budget
          if (size > 5_000_000) {
            request.destroy(new Error("response too large"));
            return;
          }
          chunks.push(chunk);
        });
        // settle only the complete document
        response.on("end", () => {
          clearTimeout(deadline);
          resolve({
            status: response.statusCode,
            html: Buffer.concat(chunks).toString("utf8"),
          });
        });
        // release the request timer on a response failure
        response.on("error", (error) => {
          clearTimeout(deadline);
          reject(error);
        });
      }
    );
    const deadline = setTimeout(
      () => request.destroy(new Error("request deadline")),
      15_000
    );
    // release the request timer on a transport failure
    request.on("error", (error) => {
      clearTimeout(deadline);
      reject(error);
    });
  });
}

// parse one document without executing client JavaScript
function inspect(html, path, titleOwners, descriptionOwners, descriptions) {
  const dom = new JSDOM(html);
  try {
    const { document } = dom.window;
    const problems = [];
    // reject fallback shells even when their HTTP status is 200
    if (
      !document.querySelector('[data-ferry-fyi-render-mode="snapshot"]') ||
      !document.getElementById("ferry-fyi-public-ssr-snapshot")
    ) {
      problems.push("not a snapshot document");
    }
    const canonical = [
      ...document.querySelectorAll('head link[rel="canonical"]'),
    ];
    const expected =
      path === "/" ? `https://${host}` : `https://${host}${path}`;
    // require exactly one absolute canonical
    if (
      canonical.length !== 1 ||
      canonical[0]?.getAttribute("href") !== expected
    ) {
      problems.push("incorrect canonical");
    }
    const robots = [...document.querySelectorAll('head meta[name="robots"]')];
    // require the sitemap's indexable policy
    if (
      robots.length !== 1 ||
      robots[0]?.getAttribute("content") !== "index,follow"
    ) {
      problems.push("incorrect indexability");
    }
    const revision = document.querySelector(
      'head meta[name="ferry-fyi-release"]'
    );
    // exclude stale artifacts
    if (revision?.getAttribute("content") !== release)
      problems.push("release mismatch");
    const title = document.querySelectorAll("head title");
    const description = document.querySelectorAll(
      'head meta[name="description"]'
    );
    const heading = document.querySelectorAll("#root h1");
    // require one visible document heading
    if (heading.length !== 1 || !heading[0]?.textContent.trim())
      problems.push("missing or duplicate H1");
    const titleText = title[0]?.textContent ?? "";
    const descriptionText = description[0]?.getAttribute("content") ?? "";
    descriptions.push({ canonicalPath: path, description: descriptionText });
    // require one nonempty title
    if (title.length !== 1 || !titleText.trim())
      problems.push("missing or duplicate title");
    // enforce the description floor before the full editorial audit
    if (description.length !== 1 || descriptionText.trim().length < 100)
      problems.push("invalid description");
    // detect missing or repeated metadata across the complete served index
    for (const [value, owners, label] of [
      [titleText, titleOwners, "title"],
      [descriptionText, descriptionOwners, "description"],
    ]) {
      const key = normalized(value);
      // report any previously seen normalized metadata
      if (key && owners.has(key))
        problems.push(`duplicate ${label} with ${owners.get(key)}`);
      // remember the owner only for nonempty metadata
      if (key) owners.set(key, path);
    }
    return problems;
  } finally {
    dom.window.close();
  }
}

// require the same whole corpus and the current revision, one request at a time
async function main() {
  const sitemap = await read("/sitemap.xml", "text/xml");
  assert.equal(sitemap.status, 200);
  const sitemapDom = new JSDOM(sitemap.html, { contentType: "text/xml" });
  const paths = [...sitemapDom.window.document.querySelectorAll("loc")].map(
    // accept canonical public hosts with no query or fragment
    (entry) => {
      const url = new URL(entry.textContent);
      assert.ok(["ferry.fyi", "dev.ferry.fyi"].includes(url.hostname));
      assert.equal(url.search, "");
      assert.equal(url.hash, "");
      return url.pathname;
    }
  );
  sitemapDom.window.close();
  const expected = expectedCorpus();
  const expectedBasePaths = expected.size;
  const actual = new Set(paths);
  assert.equal(actual.size, paths.length, "unique sitemap paths");
  // use the independent expectation rather than inferring indexing from the sitemap
  if (expectedLeaderboards === "enabled") {
    const vessels = await read("/api/vessels", "application/json");
    assert.equal(vessels.status, 200);
    const payload = JSON.parse(vessels.html).body;
    assert.ok(
      payload && typeof payload === "object" && !Array.isArray(payload)
    );
    expected.add("/leaderboards");
    // include each terminal's leaderboard
    for (const id of Object.keys(TERMINALS)) {
      expected.add(`/leaderboards/terminals/${encodeURIComponent(id)}`);
    }
    // include each vessel reported by the local source
    for (const id of Object.keys(payload)) {
      expected.add(`/leaderboards/vessels/${encodeURIComponent(id)}`);
    }
  }
  const missing = [...expected].filter((path) => !actual.has(path));
  const unexpected = paths.filter((path) => !expected.has(path));
  const titleOwners = new Map();
  const descriptionOwners = new Map();
  const descriptions = [];
  const failures = [];
  // avoid bulk fare and frame-provider reads outside the isolated fixture
  const excluded = paths.filter((path) => {
    // audit the additional live vessel inventory alone when requested
    if (scope === "leaderboards") return !path.startsWith("/leaderboards");
    // validate other live-source families without an external fare or frame burst
    if (scope === "live-safe")
      return path.endsWith("/fare") || path.endsWith("/cameras");
    return false;
  });
  const excludedSet = new Set(excluded);
  const requested = paths.filter((path) => !excludedSet.has(path));
  // never report a successful leaderboard-only audit with no audited pages
  if (scope === "leaderboards" && requested.length === 0) {
    failures.push({
      path: "sitemap",
      problems: ["no leaderboard paths to audit"],
    });
  }
  // avoid a burst against the runtime or its source owners
  for (const path of requested) {
    try {
      const response = await read(path, "text/html");
      const problems =
        response.status === 200
          ? inspect(
              response.html,
              path,
              titleOwners,
              descriptionOwners,
              descriptions
            )
          : [`HTTP ${response.status}`];
      // retain only failed checks
      if (problems.length) failures.push({ path, problems });
    } catch (error) {
      // retain only safe bounded error categories in the receipt
      const reason = ["request deadline", "response too large"].includes(
        error.message
      )
        ? error.message
        : (error.code ?? error.name);
      failures.push({ path, problems: [reason] });
    }
  }
  let descriptionAudit = null;
  // apply the shared length and editorial policy only to the complete corpus
  if (descriptions.length === paths.length) {
    try {
      const audit = auditIndexableSeoDescriptions(descriptions);
      descriptionAudit = {
        reviewedLong: audit.reviewedLongUrls.length,
        shortWithRationale: audit.shortRationaleUrls.length,
        targetLength: audit.targetUrls.length,
      };
    } catch (error) {
      failures.push({ path: "sitemap", problems: [error.message] });
    }
  }
  const receipt = {
    release,
    scope,
    expectedLeaderboards,
    expectedBasePaths,
    servedPaths: paths.length,
    auditedPaths: requested.length,
    excluded,
    missing,
    unexpected,
    failures,
    descriptionAudit,
    passed: !missing.length && !unexpected.length && !failures.length,
  };
  // optionally retain a private local receipt
  if (output)
    fs.writeFileSync(output, JSON.stringify(receipt, null, 2) + "\n", {
      mode: 0o600,
    });
  console.log(JSON.stringify(receipt, null, 2));
  // make every corpus failure visible to the calling gate
  if (!receipt.passed) process.exitCode = 1;
}
// surface an early bounded verification error
main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
