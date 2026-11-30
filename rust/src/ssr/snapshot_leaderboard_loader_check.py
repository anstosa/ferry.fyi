#!/usr/bin/python3
"""Verify the typed leaderboard loader and actual TypeScript source order."""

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
ACCEPTED_SOURCES = {
    ROOT
    / "server/ssr/publicSnapshot.ts": "7c6466f5c01b440a6a7721fc2a9531957ace287704b6f09f46f56ff03eb24f11",
    ROOT
    / "server/services/public/leaderboards.ts": "e39eade110adf70e68b70cd1b5ccf0809781eecf519bd84164712253b3ab4048",
    SSR
    / "snapshot_leaderboard_sources.rs": "3c6516c5389c0d2fd9e16779a1658512c3843a475366e52a8919ba02e401759a",
    SSR
    / "snapshot_leaderboard_document.rs": "fe66ce07e7db9a62e942cfad9ecda5f688d439d922e36e00b5e85887d1823a19",
}
SOURCES = (
    *ACCEPTED_SOURCES,
    ROOT / "shared/contracts/ssr.ts",
    SSR / "snapshot_json.rs",
    SSR / "snapshot_leaderboard_loader.rs",
    SSR / "snapshot_leaderboard_loader_tests.rs",
)
CASES = (
    "index-disabled",
    "index-enabled",
    "features-failure",
    "terminal-enabled",
    "terminal-missing",
    "vessel-enabled",
    "content-failure",
)
NODE_FIXTURE = r""""use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const CASES = [
  "index-disabled",
  "index-enabled",
  "features-failure",
  "terminal-enabled",
  "terminal-missing",
  "vessel-enabled",
  "content-failure",
];

// format compiler diagnostics without importing the application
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
  // inspect loader-local declarations and switch clauses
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

// locate the transient source failure class used by required and from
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
  assert.equal(clauses.length, 3, "leaderboard clauses drifted");
  return clauses.map((clause) => clause.getText(parsed)).join("\n");
}

// compile the actual held-source branch without invoking server startup
function compileProjection() {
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
  const source = `
${classDeclaration(publicAst, "PublicSsrTransientFailure")}
const PUBLIC_SSR_EMPTY_DATA = ${initializer(contractAst, "PUBLIC_SSR_EMPTY_DATA")};
const iso = ${initializer(publicAst, "iso", ts.isArrowFunction)};
const required = ${initializer(publicAst, "required", ts.isArrowFunction)};
async function project(input) {
  const match = input.match;
  const services = input.services;
  const observedAt = new Date(1775000000000).toISOString();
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
  try {
    switch (match.route.id) {
      ${leaderboardClauses(publicAst)}
    }
    return "ok";
  } catch (error) {
    if (error instanceof PublicSsrTransientFailure) {
      return "unavailable";
    }
    throw error;
  }
}
module.exports = { project };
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
  compileFunction(result.outputText, ["module", "exports"], {
    filename: "/fixture/extracted.js",
  })(moduleRecord, moduleRecord.exports);
  return moduleRecord.exports.project;
}

// construct one actual service trace and route-specific result
function scenario(name, trace) {
  const terminal = name.startsWith("terminal") || name === "content-failure";
  const vessel = name === "vessel-enabled";
  const routeId = terminal
    ? "leaderboards-terminal"
    : vessel
      ? "leaderboards-vessel"
      : "leaderboards";
  const params = terminal
    ? { terminalId: "5" }
    : vessel
      ? { vesselId: "v1" }
      : {};
  return {
    match: { params, route: { id: routeId } },
    services: {
      getContent: async () => {
        trace.push("content");
        // the actual from wrapper turns this store failure into transient state
        if (name === "content-failure") {
          throw new Error("fixture source unavailable");
        }
        return {
          announcements: [],
          leaderboardIndexingEnabled: true,
          maintenance: { enabled: false, message: "" },
        };
      },
      getLeaderboard: async ({ entityId, kind, period }) => {
        trace.push("leaderboard", `query:${kind}:${entityId}:${period}`);
        return { entityId, period, ranks: [] };
      },
      getPublicLeaderboardsEnabled: async () => {
        trace.push("features");
        // feature read failure must stop every later source
        if (name === "features-failure") {
          throw new Error("fixture feature unavailable");
        }
        return name !== "index-disabled";
      },
      getTerminals: async () => {
        trace.push("terminals");
        return name === "terminal-missing"
          ? {}
          : { 5: { id: "5", name: "Clinton" } };
      },
      getVessels: async () => {
        trace.push("vessels");
        return { v1: { id: "v1", name: "Walla Walla" } };
      },
    },
  };
}

// execute only the two closed checker modes
async function main() {
  // inputs mode gives the Rust oracle the identical case order
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  const project = compileProjection();
  // observe cases sequentially so source order remains deterministic
  for (const name of CASES) {
    const trace = [];
    const outcome = await project(scenario(name, trace));
    process.stdout.write(`${name}|${outcome}|${trace.join(",")}\n`);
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


# refuse changed tools or accepted source/document dependencies
for path, expected in {**TOOLS, **ACCEPTED_SOURCES}.items():
    if digest(path) != expected:
        raise SystemExit(f"unexpected pinned bytes: {path}")

environment = {
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
module = SSR / "snapshot_leaderboard_loader.rs"
tests = SSR / "snapshot_leaderboard_loader_tests.rs"
checker = pathlib.Path(__file__)
with tempfile.TemporaryDirectory(
    prefix="ferry-leaderboard-loader.", dir="/dev/shm"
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
    # lint both the test harness and ordinary trace oracle roots
    for arguments, output in (
        (("--test",), "tests.rmeta"),
        ((), "oracle.rmeta"),
    ):
        run(
            [
                str(RUST / "clippy-driver"),
                "--edition",
                "2024",
                *arguments,
                "-D",
                "warnings",
                "--emit",
                "metadata",
                str(tests),
                "-o",
                str(temp / output),
            ],
            environment,
        )
    binaries = []
    # compile both test profiles from identical production source bytes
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
    # execute both profiles without network access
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
    # retain divergent evidence only inside this run's unique temporary directory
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
        raise SystemExit("leaderboard loader source order diverged")

print(f"leaderboard loader source order matched: {len(CASES)} cases")
# record exact source and full-validator evidence without mutation
for source in SOURCES:
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
