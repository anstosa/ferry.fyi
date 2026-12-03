"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { createHash } = require("node:crypto");
const { SitemapStream, streamToPromise } = require("sitemap");
const ts = require("typescript");

const root = path.resolve(
  path.dirname(require.resolve("./generate-sitemap-contract.cjs")),
  "../.."
);
const source = path.join(root, "shared/lib/seo.ts");
const target = path.join(root, "rust/src/http/generated_sitemap_contract.rs");
const base = "https://ferry.fyi/";

// evaluate just the canonical pure SEO source with no runtime require route
function loadSeo(bytes) {
  const compiled = ts.transpileModule(bytes.toString("utf8"), {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.CommonJS,
    },
    fileName: source,
  }).outputText;
  const exports = {};
  Function(
    "exports",
    "require",
    compiled
  )(exports, (name) => {
    throw new Error(`unexpected SEO runtime import ${name}`);
  });
  return exports;
}

// encode one expected Unicode string in Rust source without changing its bytes
function literal(text) {
  assert.ok(text.isWellFormed());
  const escaped = [...text].map((character) => {
    if (character === '"' || character === "\\") return "\\" + character;
    const code = character.codePointAt(0);
    return code < 0x20 || code === 0x7f
      ? "\\u{" + code.toString(16) + "}"
      : character;
  });
  return '"' + escaped.join("") + '"';
}

// infer fixed text and dynamic substitutions before any runtime names are used
function template(description) {
  const text = [];
  const identifiers =
    /(__FERRY_DEPARTURE_FIXTURE__|__FERRY_ARRIVAL_FIXTURE__)/gu;
  let start = 0;
  for (const match of description.matchAll(identifiers)) {
    if (match.index > start)
      text.push(
        `Part::Text(${literal(description.slice(start, match.index))})`
      );
    text.push(
      match[0] === "__FERRY_DEPARTURE_FIXTURE__"
        ? "Part::Departure"
        : "Part::Arrival"
    );
    start = match.index + match[0].length;
  }
  if (start < description.length)
    text.push(`Part::Text(${literal(description.slice(start))})`);
  return `&[${text.join(", ")}]`;
}

// obtain the exact installed SitemapStream framing and date formatting
async function framing(lastModified) {
  const stream = new SitemapStream({ hostname: base });
  stream.end({ url: "/", lastmod: lastModified });
  const xml = (await streamToPromise(stream)).toString("utf8");
  const index = xml.indexOf("<url>");
  const match =
    /^<url><loc>https:\/\/ferry\.fyi\/<\/loc><lastmod>([^<]+)<\/lastmod><\/url><\/urlset>$/u.exec(
      xml.slice(index)
    );
  assert.ok(index > 0 && match, "installed sitemap framing changed");
  return { prefix: xml.slice(0, index), date: match[1] };
}

// serialize only source-backed known schema tables
function table(name, type, entries) {
  return `#[rustfmt::skip]\npub(super) const ${name}: &[${type}] = &[\n${entries.map((value) => `    ${value},`).join("\n")}\n];`;
}

// prove all dynamic canonical path shapes before recording their text templates
async function render() {
  const bytes = fs.readFileSync(source);
  const seo = loadSeo(bytes);
  const departure = {
    id: "origin/7",
    name: "__FERRY_DEPARTURE_FIXTURE__",
    slug: "fixture-origin",
  };
  const arrival = {
    id: "5",
    name: "__FERRY_ARRIVAL_FIXTURE__",
    slug: "fixture-mate",
  };
  const fixed = seo.SEO_INDEXABLE_PATHS.map((pathname) => {
    const result = seo.getSeoMetadata(pathname);
    assert.equal(result.canonicalPath, pathname);
    assert.match(pathname, /^\/(?:[a-z0-9-]+(?:\/[a-z0-9-]+)*)?$/u);
    return `(${literal(pathname)}, ${literal(result.description)})`;
  });
  const routes = ["schedule", ...seo.SEO_INDEXABLE_ROUTE_VIEWS].map((view) => {
    const singleton = seo.getRouteSeoMetadata(
      { ...departure, mates: [arrival] },
      arrival,
      view
    );
    const multi = seo.getRouteSeoMetadata(
      { ...departure, mates: [{}, arrival] },
      arrival,
      view
    );
    const suffix = view === "schedule" ? "" : `/${view}`;
    assert.match(view, /^[a-z]+$/u);
    assert.equal(singleton.canonicalPath, `/fixture-origin${suffix}`);
    assert.equal(multi.canonicalPath, `/fixture-origin/fixture-mate${suffix}`);
    assert.equal(multi.description, singleton.description);
    return `(${literal(view)}, ${template(singleton.description)})`;
  });
  const terminal = seo.getTerminalSeoMetadata(departure);
  const terminalBoard = seo.getTerminalLeaderboardSeoMetadata(departure);
  const vessel = seo.getVesselLeaderboardSeoMetadata(departure);
  const boards = seo.getLeaderboardsSeoMetadata();
  assert.equal(terminal.canonicalPath, "/fixture-origin/terminal");
  assert.equal(
    terminalBoard.canonicalPath,
    "/leaderboards/terminals/origin%2F7"
  );
  assert.equal(vessel.canonicalPath, "/leaderboards/vessels/origin%2F7");
  assert.equal(boards.canonicalPath, "/leaderboards");
  const { prefix, date } = await framing(seo.SEO_CONTENT_LAST_MODIFIED);
  // the sitemap consumes audit success only, not target-length reporting groups
  assert.ok(
    seo.SEO_DESCRIPTION_FAILURE_LENGTH <= seo.SEO_DESCRIPTION_TARGET_MIN_LENGTH
  );
  assert.ok(
    seo.SEO_DESCRIPTION_TARGET_MIN_LENGTH <=
      seo.SEO_DESCRIPTION_TARGET_MAX_LENGTH
  );
  assert.ok(
    seo.SEO_DESCRIPTION_TARGET_MAX_LENGTH <=
      seo.SEO_DESCRIPTION_EDITORIAL_REVIEW_LENGTH
  );
  return (
    [
      "// @generated by rust/tools/generate-sitemap-contract.cjs; do not edit.",
      `// canonical SEO source sha256 ${createHash("sha256").update(bytes).digest("hex")}`,
      "use super::Part;",
      `pub(super) const XML_PREFIX: &str = ${literal(prefix)};`,
      `pub(super) const UTC_DATE: &str = ${literal(date)};`,
      `pub(super) const ORIGIN: &str = ${literal(base.slice(0, -1))};`,
      `pub(super) const MIN_ABSOLUTE: usize = ${seo.SEO_DESCRIPTION_FAILURE_LENGTH};`,
      `pub(super) const MIN_TARGET: usize = ${seo.SEO_DESCRIPTION_TARGET_MIN_LENGTH};`,
      `pub(super) const MAX_UNREVIEWED: usize = ${seo.SEO_DESCRIPTION_EDITORIAL_REVIEW_LENGTH};`,
      `#[rustfmt::skip]\npub(super) const TERMINAL: &[Part] = ${template(terminal.description)};`,
      `#[rustfmt::skip]\npub(super) const TERMINAL_BOARD: &[Part] = ${template(terminalBoard.description)};`,
      `#[rustfmt::skip]\npub(super) const VESSEL_BOARD: &[Part] = ${template(vessel.description)};`,
      `pub(super) const BOARD_DESCRIPTION: &str = ${literal(boards.description)};`,
      table("FIXED", "(&str, &str)", fixed),
      table("ROUTES", "(&str, &[Part])", routes),
      table(
        "SHORT",
        "(&str, &str)",
        Object.entries(seo.SEO_DESCRIPTION_SHORT_RATIONALES).map(
          ([key, value]) => `(${literal(key)}, ${literal(value)})`
        )
      ),
      table(
        "LONG",
        "(&str, &str)",
        Object.entries(seo.SEO_DESCRIPTION_LONG_REVIEW_NOTES).map(
          ([key, value]) => `(${literal(key)}, ${literal(value)})`
        )
      ),
    ].join("\n\n") + "\n"
  );
}

// generate with explicit write consent and check by default
async function main() {
  const mode = process.argv[2] ?? "--check";
  if (process.argv.length > 3 || !["--check", "--write"].includes(mode)) {
    throw new Error("usage: generate-sitemap-contract.cjs [--check|--write]");
  }
  const output = await render();
  if (mode === "--write") {
    const pending = `${target}.${process.pid}.tmp`;
    fs.writeFileSync(pending, output, { flag: "wx" });
    fs.renameSync(pending, target);
  } else {
    assert.equal(
      fs.readFileSync(target, "utf8"),
      output,
      "generated sitemap contract is stale"
    );
    process.stdout.write("sitemap contract is current\n");
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
