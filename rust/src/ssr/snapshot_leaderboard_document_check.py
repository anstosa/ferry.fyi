#!/usr/bin/python3
"""Compare complete Rust leaderboard snapshots with extracted TypeScript logic."""

from __future__ import annotations

import hashlib
import pathlib
import subprocess
import tempfile
import textwrap

ROOT = pathlib.Path(__file__).resolve().parents[3]
SSR = ROOT / "rust/src/ssr"
RUST = pathlib.Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = pathlib.Path("/home/ubuntu/n/bin/node")
BWRAP = pathlib.Path("/usr/bin/bwrap")
RUFF = pathlib.Path("/home/linuxbrew/.linuxbrew/bin/ruff")
TOOLS = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
SOURCES = (
    ROOT / "server/ssr/publicSnapshot.ts",
    ROOT / "shared/contracts/ssr.ts",
    ROOT / "shared/lib/seo.ts",
    ROOT / "shared/lib/ssrRoutes.ts",
    SSR / "snapshot_leaderboard_sources.rs",
    SSR / "snapshot_leaderboard_document.rs",
    SSR / "snapshot_leaderboard_document_tests.rs",
)
CASES = (
    "index-disabled",
    "index-noindex",
    "index-index",
    "terminal-disabled",
    "terminal-noindex",
    "terminal-index",
    "vessel-disabled",
    "vessel-noindex",
    "vessel-index",
)
NODE_FIXTURE = r""""use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const RENDERED_AT_MILLIS = 1775000000000;
const TERMINAL_LABEL = "Clinton “雪” & Co.";
const VESSEL_LABEL = "Walla Walla's (Best)! 雪";
const CASES = [
  "index-disabled",
  "index-noindex",
  "index-index",
  "terminal-disabled",
  "terminal-noindex",
  "terminal-index",
  "vessel-disabled",
  "vessel-noindex",
  "vessel-index",
];

// format compiler diagnostics without importing either application
function diagnostics(filename, values) {
  return ts.formatDiagnosticsWithColorAndContext(values, {
    getCanonicalFileName: (value) => value,
    getCurrentDirectory: () => "/fixture",
    getNewLine: () => "\n",
  });
}

// collect every nested AST node satisfying one closed predicate
function collect(root, predicate) {
  const matches = [];
  // inspect nested loader-local declarations and switch clauses
  function visit(node) {
    // retain only nodes accepted by the caller's predicate
    if (predicate(node)) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  }
  visit(root);
  return matches;
}

// locate one exact variable initializer by name and shape
function initializer(parsed, name, predicate = () => true) {
  const matches = collect(
    parsed,
    (node) =>
      ts.isVariableDeclaration(node) &&
      node.name.getText(parsed) === name &&
      node.initializer &&
      predicate(node.initializer)
  );
  assert.equal(matches.length, 1, `${name} boundary drifted`);
  return matches[0].initializer.getText(parsed);
}

// locate the one source failure class referenced by the held branch
function classDeclaration(parsed, name) {
  const matches = collect(
    parsed,
    (node) => ts.isClassDeclaration(node) && node.name?.text === name
  );
  assert.equal(matches.length, 1, `${name} class drifted`);
  return matches[0].getText(parsed);
}

// extract only the three exact leaderboard source clauses
function leaderboardClauses(parsed) {
  const switches = collect(
    parsed,
    (node) =>
      ts.isSwitchStatement(node) &&
      node.caseBlock.clauses.some(
        (clause) =>
          ts.isCaseClause(clause) &&
          clause.expression.getText(parsed) === '"leaderboards"'
      )
  );
  assert.equal(switches.length, 1, "leaderboard source switch drifted");
  const wanted = new Set([
    '"leaderboards"',
    '"leaderboards-terminal"',
    '"leaderboards-vessel"',
  ]);
  const clauses = switches[0].caseBlock.clauses.filter(
    (clause) =>
      ts.isCaseClause(clause) && wanted.has(clause.expression.getText(parsed))
  );
  assert.equal(clauses.length, 3, "leaderboard source clauses drifted");
  return clauses.map((clause) => clause.getText(parsed)).join("\n");
}

// extract the exact leaderboard metadata and final snapshot statements
function snapshotStatements(parsed) {
  const blocks = collect(parsed, (node) => {
    // only one block owns both boundary declarations directly
    if (!ts.isBlock(node)) {
      return false;
    }
    const names = node.statements.flatMap((statement) => {
      // non-variable statements cannot own either boundary name
      if (!ts.isVariableStatement(statement)) {
        return [];
      }
      return statement.declarationList.declarations.map((declaration) =>
        declaration.name.getText(parsed)
      );
    });
    return names.includes("leaderboardSeo") && names.includes("snapshot");
  });
  assert.equal(blocks.length, 1, "leaderboard document block drifted");
  const statements = blocks[0].statements;
  const declared = (statement, name) =>
    ts.isVariableStatement(statement) &&
    statement.declarationList.declarations.some(
      (declaration) => declaration.name.getText(parsed) === name
    );
  const start = statements.findIndex((statement) =>
    declared(statement, "leaderboardSeo")
  );
  const end = statements.findIndex((statement) => declared(statement, "snapshot"));
  assert.notEqual(start, -1, "leaderboard SEO statement disappeared");
  assert.ok(end >= start, "snapshot statement moved before leaderboard SEO");
  return statements
    .slice(start, end + 1)
    .map((statement) => statement.getText(parsed))
    .join("\n");
}

// extract the three literal manifest definitions without executing the module
function leaderboardRouteDefinitions(parsed) {
  const wanted = new Set([
    "leaderboards",
    "leaderboards-terminal",
    "leaderboards-vessel",
  ]);
  const routes = collect(parsed, (node) => {
    // only direct define({...}) calls are canonical manifest entries
    if (
      !ts.isCallExpression(node) ||
      node.expression.getText(parsed) !== "define" ||
      node.arguments.length !== 1 ||
      !ts.isObjectLiteralExpression(node.arguments[0])
    ) {
      return false;
    }
    const id = node.arguments[0].properties.find(
      (property) =>
        ts.isPropertyAssignment(property) && property.name.getText(parsed) === "id"
    );
    return (
      id &&
      ts.isStringLiteral(id.initializer) &&
      wanted.has(id.initializer.text)
    );
  });
  assert.equal(routes.length, 3, "leaderboard route manifest drifted");
  return routes.map((route) => route.arguments[0].getText(parsed)).join(",\n");
}

// compile reviewed source fragments without invoking server startup
function compileDocument() {
  const publicFile = "/fixture/publicSnapshot.ts";
  const publicText = fs.readFileSync(publicFile, "utf8");
  const publicAst = ts.createSourceFile(
    publicFile,
    publicText,
    ts.ScriptTarget.ES2022,
    true
  );
  const contractFile = "/fixture/ssr.ts";
  const contractText = fs.readFileSync(contractFile, "utf8");
  const contractAst = ts.createSourceFile(
    contractFile,
    contractText,
    ts.ScriptTarget.ES2022,
    true
  );
  const seoFile = "/fixture/seo.ts";
  const seoText = fs.readFileSync(seoFile, "utf8");
  const seoAst = ts.createSourceFile(
    seoFile,
    seoText,
    ts.ScriptTarget.ES2022,
    true
  );
  const routesFile = "/fixture/ssrRoutes.ts";
  const routesText = fs.readFileSync(routesFile, "utf8");
  const routesAst = ts.createSourceFile(
    routesFile,
    routesText,
    ts.ScriptTarget.ES2022,
    true
  );
  const source = `
${classDeclaration(publicAst, "PublicSsrTransientFailure")}
const SEO_APP_NAME = ${initializer(seoAst, "SEO_APP_NAME")};
const SEO_DEFAULT_DESCRIPTION = ${initializer(seoAst, "SEO_DEFAULT_DESCRIPTION")};
const SEO_DEFAULT_TITLE = ${initializer(seoAst, "SEO_DEFAULT_TITLE")};
const SEO_HOW_MANY_BOATS_HOST = ${initializer(seoAst, "SEO_HOW_MANY_BOATS_HOST")};
const SEO_INDEXABLE_PATHS = ${initializer(seoAst, "SEO_INDEXABLE_PATHS")};
const fixedPages = ${initializer(seoAst, "fixedPages")};
const indexablePaths = ${initializer(seoAst, "indexablePaths")};
const getWebPageSchema = () => ({});
const getSeoMetadata = ${initializer(seoAst, "getSeoMetadata", ts.isArrowFunction)};
const getSeoProfile = ${initializer(seoAst, "getSeoProfile", ts.isArrowFunction)};
const getTerminalLeaderboardSeoMetadata = ${initializer(seoAst, "getTerminalLeaderboardSeoMetadata", ts.isArrowFunction)};
const getVesselLeaderboardSeoMetadata = ${initializer(seoAst, "getVesselLeaderboardSeoMetadata", ts.isArrowFunction)};
const getLeaderboardsSeoMetadata = ${initializer(seoAst, "getLeaderboardsSeoMetadata", ts.isArrowFunction)};
const resolvePublicSsrIndexability = ${initializer(routesAst, "resolvePublicSsrIndexability", ts.isArrowFunction)};
const PUBLIC_SSR_EMPTY_DATA = ${initializer(contractAst, "PUBLIC_SSR_EMPTY_DATA")};
const PUBLIC_SSR_SNAPSHOT_VERSION = ${initializer(contractAst, "PUBLIC_SSR_SNAPSHOT_VERSION")};
const ROUTES = [${leaderboardRouteDefinitions(routesAst)}];
const iso = ${initializer(publicAst, "iso", ts.isArrowFunction)};
const required = ${initializer(publicAst, "required", ts.isArrowFunction)};
const assertPublicSsrSnapshot = (value) => value;
async function project(input) {
  const match = input.match;
  const services = input.services;
  const observedAt = new Date(RENDERED_AT_MILLIS).toISOString();
  const sourceDurationsMs = {};
  const monotonicClock = () => 0;
  const from = ${initializer(publicAst, "from", ts.isArrowFunction)};
  const content = ${initializer(publicAst, "content", ts.isArrowFunction)};
  const source = ${initializer(publicAst, "source", ts.isArrowFunction)};
  const empty = ${initializer(publicAst, "empty", ts.isArrowFunction)};
  const terminals = ${initializer(publicAst, "terminals", ts.isArrowFunction)};
  const sources = {};
  let leaderboardIndexingEnabled = true;
  const notices = ${initializer(publicAst, "notices", ts.isArrowFunction)};
  const noticeSource = ${initializer(publicAst, "noticeSource", ts.isArrowFunction)};
  switch (match.route.id) {
    ${leaderboardClauses(publicAst)}
  }
  const canonicalHost = "ferry.fyi";
  const dynamicSeo = undefined;
  const resolver = undefined;
  ${snapshotStatements(publicAst)}
  return snapshot;
}
module.exports = { project, ROUTES };
`;
  const result = ts.transpileModule(source, {
    fileName: "/fixture/extracted.ts",
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  // syntax or unsupported source drift must fail the checker
  if (result.diagnostics?.length) {
    throw new Error(diagnostics("/fixture/extracted.ts", result.diagnostics));
  }
  const moduleRecord = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "RENDERED_AT_MILLIS"], {
    filename: "/fixture/extracted.js",
  })(moduleRecord, moduleRecord.exports, RENDERED_AT_MILLIS);
  return moduleRecord.exports;
}

// construct one of the nine exact feature, consent and route cases
function scenario(name, routes) {
  const family = name.split("-", 1)[0];
  const state = name.slice(family.length + 1);
  const routeId =
    family === "index"
      ? "leaderboards"
      : family === "terminal"
        ? "leaderboards-terminal"
        : "leaderboards-vessel";
  const canonicalPath =
    family === "index"
      ? "/leaderboards"
      : family === "terminal"
        ? "/leaderboards/terminals/5"
        : "/leaderboards/vessels/v1";
  const params =
    family === "terminal"
      ? { terminalId: "5" }
      : family === "vessel"
        ? { vesselId: "v1" }
        : {};
  const route = routes.find((candidate) => candidate.id === routeId);
  assert.ok(route, `missing extracted route ${routeId}`);
  const enabled = state !== "disabled";
  const terminals = {
    5: {
      id: "5",
      name: family === "terminal" ? TERMINAL_LABEL : "Clinton",
    },
  };
  const vessels = {
    v1: {
      id: "v1",
      name: family === "vessel" ? VESSEL_LABEL : "Walla Walla",
    },
  };
  return {
    match: {
      canonicalPath,
      params,
      query: { values: {} },
      route,
    },
    services: {
      getContent: async () => ({
        announcements: [],
        leaderboardIndexingEnabled: state === "index",
        maintenance: { enabled: false, message: "" },
      }),
      getLeaderboard: async () => ({
        entityId: family === "terminal" ? "5" : "v1",
        period: "all",
        ranks: [],
      }),
      getPublicLeaderboardsEnabled: async () => enabled,
      getTerminals: async () => terminals,
      getVessels: async () => vessels,
    },
  };
}

// execute only the two closed checker modes
async function main() {
  // inputs mode gives the Rust oracle the identical ordered list
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  const { project, ROUTES } = compileDocument();
  // observe cases sequentially so line order stays deterministic
  for (const name of CASES) {
    process.stdout.write(`${JSON.stringify(await project(scenario(name, ROUTES)))}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
"""


# hash one pinned executable or source in bounded chunks
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


# run one deterministic command with the scrubbed local environment
def run(
    command: list[str],
    environment: dict[str, str],
    *,
    data: str | None = None,
    capture: bool = False,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        command,
        cwd=ROOT,
        env=environment,
        input=data,
        text=True,
        capture_output=capture,
        check=True,
    )


# refuse silently changed compiler, linter or sandbox executables
for tool, expected in TOOLS.items():
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

environment = {
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
module = SSR / "snapshot_leaderboard_document.rs"
tests = SSR / "snapshot_leaderboard_document_tests.rs"
checker = pathlib.Path(__file__)
with tempfile.TemporaryDirectory(
    prefix="ferry-leaderboard-document.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
    fixture = temp / "oracle.cjs"
    fixture.write_text(textwrap.dedent(NODE_FIXTURE), encoding="utf-8")
    run([str(RUFF), "format", "--check", "--no-cache", str(checker)], environment)
    run([str(RUFF), "check", "--no-cache", str(checker)], environment)
    run(
        [
            str(RUST / "rustfmt"),
            "--edition",
            "2024",
            "--check",
            str(module),
            str(tests),
        ],
        environment,
    )
    run(
        [
            str(RUST / "clippy-driver"),
            "--edition",
            "2024",
            "--test",
            "-D",
            "warnings",
            "--emit",
            "metadata",
            str(tests),
            "-o",
            str(temp / "tests.rmeta"),
        ],
        environment,
    )
    run(
        [
            str(RUST / "clippy-driver"),
            "--edition",
            "2024",
            "-D",
            "warnings",
            "--emit",
            "metadata",
            str(tests),
            "-o",
            str(temp / "oracle.rmeta"),
        ],
        environment,
    )
    binaries = []
    # compile both test profiles against identical production bytes
    for name, optimization in (("debug", []), ("optimized", ["-O"])):
        binary = temp / f"tests-{name}"
        run(
            [
                str(RUST / "rustc"),
                "--edition",
                "2024",
                "--test",
                "-D",
                "warnings",
                *optimization,
                str(tests),
                "-o",
                str(binary),
            ],
            environment,
        )
        binaries.append(binary)
    oracle = temp / "oracle"
    run(
        [
            str(RUST / "rustc"),
            "--edition",
            "2024",
            "-D",
            "warnings",
            str(tests),
            "-o",
            str(oracle),
        ],
        environment,
    )
    isolate = [
        "/usr/bin/timeout",
        "15s",
        "/usr/bin/setpriv",
        "--no-new-privs",
        "/usr/bin/unshare",
        "--user",
        "--map-current-user",
        "--net",
        "--pid",
        "--fork",
    ]
    # execute both Rust profiles without network access
    for binary in binaries:
        run([*isolate, str(binary)], environment)
    sandbox = [
        "/usr/bin/timeout",
        "20s",
        "/usr/bin/setpriv",
        "--no-new-privs",
        str(BWRAP),
        "--unshare-user",
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--size",
        "1048576",
        "--tmpfs",
        "/",
        "--ro-bind",
        "/usr",
        "/usr",
        "--symlink",
        "usr/lib",
        "/lib",
        "--symlink",
        "usr/lib64",
        "/lib64",
        "--dev",
        "/dev",
        "--ro-bind",
        str(NODE),
        str(NODE),
        "--ro-bind",
        str(ROOT / "node_modules"),
        "/fixture/node_modules",
        "--ro-bind",
        str(ROOT / "server/ssr/publicSnapshot.ts"),
        "/fixture/publicSnapshot.ts",
        "--ro-bind",
        str(ROOT / "shared/contracts/ssr.ts"),
        "/fixture/ssr.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/seo.ts"),
        "/fixture/seo.ts",
        "--ro-bind",
        str(ROOT / "shared/lib/ssrRoutes.ts"),
        "/fixture/ssrRoutes.ts",
        "--ro-bind",
        str(fixture),
        "/fixture/oracle.cjs",
        "--chdir",
        "/fixture",
        "--setenv",
        "LC_ALL",
        "C",
        "--setenv",
        "TZ",
        "UTC",
        "--setenv",
        "NODE_DISABLE_COMPILE_CACHE",
        "1",
        "--",
        str(NODE),
        "--max-old-space-size=128",
        "/fixture/oracle.cjs",
    ]
    inputs = run([*sandbox, "--inputs"], environment, capture=True).stdout
    node = run([*sandbox, "--observe"], environment, capture=True).stdout
    rust = run([*isolate, str(oracle)], environment, data=inputs, capture=True).stdout
    # preserve exact divergent bytes only inside this run's temporary directory
    if node != rust:
        (temp / "node.txt").write_text(node, encoding="utf-8")
        (temp / "rust.txt").write_text(rust, encoding="utf-8")
        subprocess.run(
            [
                "/usr/bin/diff",
                "-u",
                "--label",
                "node",
                "--label",
                "rust",
                str(temp / "node.txt"),
                str(temp / "rust.txt"),
            ],
            check=False,
        )
        raise SystemExit("leaderboard document bytes diverged")

print(f"leaderboard document bytes matched: {len(CASES)} cases")
# record exact source evidence without mutating accepted dependencies
for source in SOURCES:
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
