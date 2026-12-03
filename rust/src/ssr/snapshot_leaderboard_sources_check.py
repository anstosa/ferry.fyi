#!/usr/bin/python3
"""Compare isolated Rust leaderboard sources with the actual TypeScript branch."""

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
TOOLS = {
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
SOURCES = (
    ROOT / "server/ssr/publicSnapshot.ts",
    ROOT / "server/services/public/leaderboards.ts",
    ROOT / "shared/contracts/ssr.ts",
    SSR / "snapshot_leaderboard_sources.rs",
    SSR / "snapshot_home.rs",
    ROOT / "rust/src/contract/generated_schedule.rs",
)
CASES = (
    "disabled-index",
    "disabled-terminal",
    "disabled-vessel",
    "index-value",
    "index-empty",
    "terminal-value",
    "vessel-empty-ranks",
)
NODE_FIXTURE = r""""use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const OBSERVED_MILLIS = 1775000000000;
const CASES = [
  "disabled-index",
  "disabled-terminal",
  "disabled-vessel",
  "index-value",
  "index-empty",
  "terminal-value",
  "vessel-empty-ranks",
];

// format compiler diagnostics without importing the application
function diagnostics(filename, values) {
  return ts.formatDiagnosticsWithColorAndContext(values, {
    getCanonicalFileName: (value) => value,
    getCurrentDirectory: () => "/fixture",
    getNewLine: () => "\n",
  });
}

// collect every nested AST node satisfying one exact predicate
function collect(root, predicate) {
  const matches = [];
  // inspect nested loader-local declarations and switch clauses
  function visit(node) {
    // retain only nodes accepted by the caller's closed predicate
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

// locate the one public transient failure class used by the held branch
function classDeclaration(parsed, name) {
  const matches = collect(
    parsed,
    (node) => ts.isClassDeclaration(node) && node.name?.text === name
  );
  assert.equal(matches.length, 1, `${name} class drifted`);
  return matches[0].getText(parsed);
}

// extract only the three fallthrough leaderboard switch clauses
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
  assert.equal(switches.length, 1, "leaderboard switch drifted");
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

// compile reviewed source fragments without running either application module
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
  const observedAt = new Date(OBSERVED_MILLIS).toISOString();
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
  return sources;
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
  // reject syntax drift rather than widening the test fixture
  if (result.diagnostics?.length) {
    throw new Error(diagnostics("/fixture/extracted.ts", result.diagnostics));
  }
  const moduleRecord = { exports: {} };
  compileFunction(result.outputText, ["module", "exports", "OBSERVED_MILLIS"], {
    filename: "/fixture/extracted.js",
  })(moduleRecord, moduleRecord.exports, OBSERVED_MILLIS);
  return moduleRecord.exports.project;
}

// construct one exact held service set for the extracted branch
function scenario(name) {
  const routeId = name.includes("terminal")
    ? "leaderboards-terminal"
    : name.includes("vessel")
      ? "leaderboards-vessel"
      : "leaderboards";
  const match = {
    params: {
      ...(routeId === "leaderboards-terminal" ? { terminalId: "5" } : {}),
      ...(routeId === "leaderboards-vessel" ? { vesselId: "v1" } : {}),
    },
    route: { id: routeId },
  };
  const enabled = !name.startsWith("disabled-");
  const valueNotices =
    name === "index-value" || name === "terminal-value";
  const terminalValues = {};
  // insertion differs from canonical integer property enumeration intentionally
  terminalValues["17"] = { id: "terminal-17", name: "Terminal 17" };
  terminalValues["05"] = { id: "terminal-05", name: "Terminal 05" };
  terminalValues["5"] =
    routeId === "leaderboards-terminal"
      ? { id: "5", name: "Clinton" }
      : { id: "terminal-5", name: "Terminal 5" };
  const vesselValues = {};
  vesselValues["99"] = { id: "vessel-99", name: "Vessel 99" };
  vesselValues["2"] = { id: "vessel-2", name: "Vessel 2" };
  const services = {
    getContent: async () => ({
      announcements: valueNotices
        ? [
            {
              body: "Rankings updated",
              id: "leaderboard-notice",
              title: "Leaderboards",
            },
          ]
        : [],
      leaderboardIndexingEnabled: name !== "index-empty" && name !== "vessel-empty-ranks",
      maintenance: {
        enabled: valueNotices,
        message: valueNotices ? "Planned work" : "",
      },
    }),
    getLeaderboard: async () =>
      routeId === "leaderboards-terminal"
        ? {
            entityId: "5",
            period: "all",
            ranks: [
              { label: 'Ada "A"', score: 12, supporterBadge: true, rank: 1 },
              { label: "Boats 雪", score: 7.5, supporterBadge: false, rank: 2 },
            ],
          }
        : { entityId: "v1", period: "all", ranks: [] },
    getPublicLeaderboardsEnabled: async () => enabled,
    getTerminals: async () => (name === "index-empty" ? {} : terminalValues),
    getVessels: async () =>
      name === "index-empty"
        ? {}
        : routeId === "leaderboards-vessel"
          ? { v1: { id: "v1", name: "Walla Walla" } }
          : vesselValues,
  };
  return { match, services };
}

// execute only the two closed checker modes
async function main() {
  // inputs mode gives the Rust oracle the identical ordered case list
  if (process.argv[2] === "--inputs") {
    process.stdout.write(`${CASES.join("\n")}\n`);
    return;
  }
  assert.equal(process.argv[2], "--observe");
  const project = compileProjection();
  // observe cases sequentially so output order remains stable
  for (const name of CASES) {
    process.stdout.write(`${JSON.stringify(await project(scenario(name)))}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
"""


# hash one pinned tool or source in bounded chunks
def digest(path: pathlib.Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep binary validation memory bounded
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


# pin every executable before accepting local evidence
for tool, expected in TOOLS.items():
    # refuse a silently changed compiler or sandbox binary
    if digest(tool) != expected:
        raise SystemExit(f"unexpected tool bytes: {tool}")

environment = {
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}
module = SSR / "snapshot_leaderboard_sources.rs"
tests = SSR / "snapshot_leaderboard_sources_tests.rs"
with tempfile.TemporaryDirectory(
    prefix="ferry-leaderboard-sources.", dir="/dev/shm"
) as directory:
    temp = pathlib.Path(directory)
    fixture = temp / "oracle.cjs"
    fixture.write_text(textwrap.dedent(NODE_FIXTURE), encoding="utf-8")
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
    binaries = []
    # compile both test profiles from the same production source bytes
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
    rust = run(
        [*isolate, str(oracle)],
        environment,
        data=inputs,
        capture=True,
    ).stdout
    # fail on the first exact source-byte mismatch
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
        raise SystemExit("leaderboard source bytes diverged")

print(f"leaderboard source bytes matched: {len(CASES)} cases")
# record exact source evidence without mutating accepted dependencies
for source in SOURCES:
    print(f"{digest(source)}  {source.relative_to(ROOT)}")
