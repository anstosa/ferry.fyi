"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const sourcePath = path.resolve(
  __dirname,
  "../../../server/lib/leaderboards.ts"
);
const source = ts.createSourceFile(
  sourcePath,
  fs.readFileSync(sourcePath, "utf8"),
  ts.ScriptTarget.ES2022,
  true
);
const declarations = source.statements.filter(
  (node) =>
    ts.isVariableStatement(node) &&
    node.declarationList.declarations.some(
      (item) => item.name.getText(source) === "leaderboardLabel"
    )
);
assert.equal(declarations.length, 1);
const compiled = ts.transpileModule(
  `${declarations[0].getText(source)}\nreturn leaderboardLabel;`,
  {
    compilerOptions: {
      target: ts.ScriptTarget.ES2022,
      module: ts.ModuleKind.CommonJS,
    },
    reportDiagnostics: true,
  }
);
assert.equal(compiled.diagnostics?.length ?? 0, 0);
const label = compileFunction(compiled.outputText, ["exports"])({});

// retain exact Unicode cases without any live profile or database access
for (const [name, value] of [
  ["ascii", "\t  Ada\nLovelace \r"],
  ["bom", "\ufeffAda\ufeffLovelace\ufeff"],
  ["nel", "\u0085Ada\u0085Lovelace\u0085"],
  [
    "all-whitespace",
    "\u0009\u000a\u000b\u000c\u000d\u0020\u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000\ufeff",
  ],
  ["zero-width", "\u200bA\u200bB\u200b"],
  ["mongolian", "\u180eA\u180e"],
  ["mixed-unicode", "\u3000東京\u202f\u00a0🛳\u2029Ferry\ufeff"],
  ["control", "\u001cA\u001c"],
])
  process.stdout.write(
    `LEADERBOARD_LABEL\t${name}\t${Buffer.from(label(value)).toString("hex")}\n`
  );
