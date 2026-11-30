"use strict";

const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const ts = require("typescript");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");

const ROOT = path.resolve(__dirname, "../../..");
const FARES_SOURCE = path.join(ROOT, "server/lib/fares.ts");
const CATALOG_SOURCE = path.join(ROOT, "server/models/PersistedFareCatalog.ts");
const QUOTE_SOURCE = path.join(ROOT, "server/models/PersistedFareQuote.ts");
const RUST_SOURCE = path.join(ROOT, "rust/src/persistence/public_fare_sql.rs");

// Select exact top-level declarations from one source owner.
function extract(sourcePath, names, callNames = new Set()) {
  const text = fs.readFileSync(sourcePath, "utf8");
  const source = ts.createSourceFile(
    sourcePath,
    text,
    ts.ScriptTarget.Latest,
    true,
    sourcePath.endsWith(".ts") ? ts.ScriptKind.TS : ts.ScriptKind.JS
  );
  const selected = source.statements.filter((statement) => {
    // retain named variable, function, and class declarations.
    if (
      (ts.isFunctionDeclaration(statement) ||
        ts.isClassDeclaration(statement)) &&
      statement.name &&
      names.has(statement.name.text)
    ) {
      return true;
    }
    // retain variables when any declared identifier is requested.
    if (ts.isVariableStatement(statement)) {
      return statement.declarationList.declarations.some(
        (declaration) =>
          ts.isIdentifier(declaration.name) && names.has(declaration.name.text)
      );
    }
    // retain exact model initialization calls.
    if (
      ts.isExpressionStatement(statement) &&
      ts.isCallExpression(statement.expression)
    ) {
      return callNames.has(statement.expression.expression.getText(source));
    }
    return false;
  });
  // every requested named owner must remain present in actual source.
  const printed = selected.map((statement) =>
    ts
      .createPrinter({ newLine: ts.NewLineKind.LineFeed })
      .printNode(ts.EmitHint.Unspecified, statement, source)
  );
  for (const name of names) {
    // a missing declaration invalidates the source oracle rather than weakening it.
    if (!printed.some((value) => value.includes(name))) {
      throw new Error(`missing actual declaration ${name} in ${sourcePath}`);
    }
  }
  return printed.join("\n");
}

// Load the actual models and store methods against one inert Sequelize instance.
function loadActualOwners(sequelize) {
  const selected = [
    'const { DataTypes, Model, Op } = require("sequelize");',
    "const db = sequelize;",
    extract(
      QUOTE_SOURCE,
      new Set(["PERSISTED_FARE_QUOTE_EXACT_FIELDS", "PersistedFareQuote"]),
      new Set(["PersistedFareQuote.init"])
    ),
    extract(
      CATALOG_SOURCE,
      new Set([
        "PERSISTED_FARE_CATALOG_EXACT_FIELDS",
        "PersistedFareCatalog",
        "catalogRequestFromRow",
      ]),
      new Set(["PersistedFareCatalog.init"])
    ),
    extract(
      FARES_SOURCE,
      new Set([
        "canonicalFareSelections",
        "quoteToRow",
        "catalogMatchesRequest",
        "sequelizeFareQuoteStore",
        "sequelizeFareCatalogStore",
      ])
    ),
    "module.exports = { PersistedFareCatalog, PersistedFareQuote, sequelizeFareCatalogStore, sequelizeFareQuoteStore };",
  ].join("\n");
  const compiled = ts.transpileModule(selected, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2015,
    },
    fileName: FARES_SOURCE,
  }).outputText;
  const module = { exports: {} };
  class FixedDate extends Date {
    // Freeze only source-owned default construction for the UTC refresh date.
    constructor(value) {
      super(value === undefined ? "2026-11-25T12:34:56.000Z" : value);
    }
  }
  vm.runInNewContext(compiled, {
    DataTypes,
    Date: FixedDate,
    Model,
    Op,
    exports: module.exports,
    module,
    require,
    sequelize,
  });
  return module.exports;
}

// Construct one complete catalog result accepted by actual JSONB storage.
function catalogResult() {
  return {
    collectionDescription: null,
    fares: [],
    freshness: {
      fetchedAt: 1_795_603_000,
      policyVersion: "policy-1",
      sourceCacheFlushDate: "generation-1",
      validFrom: "2026-01-01",
      validThrough: "2026-12-31",
    },
    kind: "catalog",
    request: {
      arrivingTerminalId: "21",
      departingTerminalId: "16",
      roundTrip: false,
      tripDate: "2026-11-25",
    },
  };
}

// Construct one complete quote with intentionally unsorted repeated selections.
function quoteResult() {
  return {
    freshness: {
      fetchedAt: 1_795_603_100,
      policyVersion: "policy-1",
      sourceCacheFlushDate: "generation-1",
      validFrom: "2026-01-01",
      validThrough: "2026-12-31",
    },
    kind: "quote",
    request: {
      arrivingTerminalId: "21",
      departingTerminalId: "16",
      lineItems: [
        { fareLineItemId: 201, quantity: 1 },
        { fareLineItemId: 101, quantity: 1 },
        { fareLineItemId: 101, quantity: 2 },
      ],
      roundTrip: true,
      tripDate: "2026-11-25",
    },
    totals: [],
  };
}

// Normalize volatile managed timestamps while retaining every actual bind position.
function logicalBind(value) {
  // Sequelize passes JSONB payloads as JSON strings at the driver boundary.
  if (typeof value === "string" && value.startsWith('{"')) {
    return "jsonb";
  }
  // Managed timestamps are volatile but retain a distinct logical type.
  if (value instanceof Date || /^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d/.test(value)) {
    return "timestamp";
  }
  return value;
}

// Return the actual SQL text from Sequelize's query object variants.
function queryText(call) {
  return typeof call.sql === "string" ? call.sql : call.sql.query;
}

// Return the actual positional bind list from Sequelize's query object variants.
function queryBinds(call) {
  const values =
    typeof call.sql === "string" ? call.options.bind : call.sql.bind;
  return (values ?? []).map(logicalBind);
}

// Replace one reviewed Sequelize literal and reject any shape drift.
function bindLiteral(sql, literal, placeholder) {
  const parts = sql.split(literal);
  // exactly one source-owned literal may be normalized to this bind.
  if (parts.length !== 2) {
    throw new Error(`unexpected SQL literal count for ${literal}`);
  }
  return parts.join(placeholder);
}

// Normalize only reviewed read literals that Sequelize otherwise embeds in SQL.
function normalizeRead(name, sql) {
  // quote lookup retains source predicate order and intentionally omits roundTrip.
  if (name === "quote-find") {
    const canonical = `'[{"fareLineItemId":101,"quantity":3},{"fareLineItemId":201,"quantity":1}]'`;
    return [
      bindLiteral(
        bindLiteral(
          bindLiteral(bindLiteral(sql, "'21'", "$1"), canonical, "$2"),
          "'16'",
          "$3"
        ),
        "'2026-11-25'",
        "$4"
      ),
      [
        "21",
        '[{"fareLineItemId":101,"quantity":3},{"fareLineItemId":201,"quantity":1}]',
        "16",
        "2026-11-25",
      ],
    ];
  }
  // catalog lookup retains its exact route/date predicate and limit.
  if (name === "catalog-find") {
    return [
      bindLiteral(
        bindLiteral(bindLiteral(sql, "'21'", "$1"), "'16'", "$2"),
        "'2026-11-25'",
        "$3"
      ),
      ["21", "16", "2026-11-25"],
    ];
  }
  // refresh lookup binds threshold, UTC date, and limit in source predicate order.
  if (name === "catalog-refresh") {
    return [
      bindLiteral(
        bindLiteral(bindLiteral(sql, "1795600000", "$1"), "'2026-11-25'", "$2"),
        "12",
        "$3"
      ),
      [1795600000, "2026-11-25", 12],
    ];
  }
  return [sql, undefined];
}

// Exercise every store statement without opening a socket or executing live SQL.
async function observe() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const owners = loadActualOwners(sequelize);
  const calls = [];
  sequelize.query = async (sql, options) => {
    calls.push({ options, sql });
    // Upsert expects one returned model record even though no SQL is executed.
    if (options.type === "UPSERT") {
      return [options.model.build({}, { isNewRecord: false, raw: true }), true];
    }
    // A plain select represents the source's cache-miss branch.
    if (options.plain) {
      return null;
    }
    return [];
  };
  const quote = quoteResult();
  await owners.sequelizeFareQuoteStore.findExact(quote.request);
  const invalidQuote = structuredClone(quote);
  invalidQuote.freshness.sourceCacheFlushDate = null;
  await owners.sequelizeFareQuoteStore.save(invalidQuote);
  // incomplete quote freshness must remain a no-query guard branch.
  if (calls.length !== 1) {
    throw new Error("invalid actual quote unexpectedly issued SQL");
  }
  await owners.sequelizeFareQuoteStore.save(quote);
  await owners.sequelizeFareCatalogStore.find(catalogResult().request);
  await owners.sequelizeFareCatalogStore.findRefreshCandidates(
    1_795_600_000,
    12
  );
  await owners.sequelizeFareCatalogStore.save(catalogResult());
  // The five exact public-store operations must each issue one statement.
  if (calls.length !== 5) {
    throw new Error(`unexpected public fare query count: ${calls.length}`);
  }
  const actualCatalogFind = owners.PersistedFareCatalog.findOne;
  owners.PersistedFareCatalog.findOne = async () => ({
    result: {
      ...catalogResult(),
      request: {
        ...catalogResult().request,
        departingTerminalId: "5",
      },
    },
  });
  const mismatch = await owners.sequelizeFareCatalogStore.find(
    catalogResult().request
  );
  owners.PersistedFareCatalog.findOne = actualCatalogFind;
  // decoded JSONB request identity must be rechecked after relational lookup.
  if (mismatch !== undefined) {
    throw new Error("actual catalog request recheck accepted mismatched JSONB");
  }
  const actualCatalogFindAll = owners.PersistedFareCatalog.findAll;
  owners.PersistedFareCatalog.findAll = async () => [
    {
      arrivingTerminalId: "21",
      departingTerminalId: "16",
      tripDate: "2026-11-25",
    },
    {
      arrivingTerminalId: "1",
      departingTerminalId: "5",
      tripDate: "2026-11-26",
    },
  ];
  const refresh = await owners.sequelizeFareCatalogStore.findRefreshCandidates(
    1_795_600_000,
    12
  );
  owners.PersistedFareCatalog.findAll = actualCatalogFindAll;
  // refresh mapping preserves row order and forces catalog requests one-way.
  if (
    refresh.map((value) => value.departingTerminalId).join(",") !== "16,5" ||
    refresh.some((value) => value.roundTrip)
  ) {
    throw new Error("actual refresh candidate projection drifted");
  }
  const actualQuoteFindAll = owners.PersistedFareQuote.findAll;
  owners.PersistedFareQuote.findAll = async () => [
    { quote: { marker: "newer" } },
    { quote: { marker: "older" } },
  ];
  const quotes = await owners.sequelizeFareQuoteStore.findExact(quote.request);
  owners.PersistedFareQuote.findAll = actualQuoteFindAll;
  // quote mapping preserves the database-provided source order.
  if (quotes.map((value) => value.marker).join(",") !== "newer,older") {
    throw new Error("actual quote source-order projection drifted");
  }
  return calls.map((call, index) => {
    const name = [
      "quote-find",
      "quote-upsert",
      "catalog-find",
      "catalog-refresh",
      "catalog-upsert",
    ][index];
    const [sql, normalizedBinds] = normalizeRead(name, queryText(call));
    return {
      binds: normalizedBinds ?? queryBinds(call),
      name,
      sql,
    };
  });
}

// Extract one reviewed Rust raw SQL constant without evaluating Rust code.
function rustSql(name) {
  const source = fs.readFileSync(RUST_SOURCE, "utf8");
  const expression = new RegExp(
    `pub const ${name}: &str = r#"([\\s\\S]*?)"#;`
  ).exec(source);
  // Missing constants fail closed before any observation is accepted.
  if (!expression) {
    throw new Error(`missing Rust SQL constant ${name}`);
  }
  return expression[1];
}

// Compare complete actual statements and emit bounded logical-bind evidence.
async function main() {
  const observations = await observe();
  const constants = [
    "PUBLIC_FARE_QUOTE_FIND_SQL",
    "PUBLIC_FARE_QUOTE_UPSERT_SQL",
    "PUBLIC_FARE_CATALOG_FIND_SQL",
    "PUBLIC_FARE_CATALOG_REFRESH_SQL",
    "PUBLIC_FARE_CATALOG_UPSERT_SQL",
  ];
  // compare every actual query to its positionally corresponding Rust constant.
  for (let index = 0; index < observations.length; index += 1) {
    const observation = observations[index];
    // Full SQL equality binds the Rust owner to the installed Sequelize output.
    if (observation.sql !== rustSql(constants[index])) {
      throw new Error(
        `${observation.name} SQL mismatch\nACTUAL=${observation.sql}\nRUST=${rustSql(constants[index])}`
      );
    }
    const digest = crypto
      .createHash("sha256")
      .update(observation.sql)
      .digest("hex")
      .slice(0, 16);
    console.log(
      [
        "PUBLIC_FARE_SQL",
        observation.name,
        digest,
        JSON.stringify(observation.binds),
      ].join("\t")
    );
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
