"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const process = require("node:process");
const { compileFunction } = require("node:vm");
const { DateTime } = require("luxon");
const { DataTypes, Model, Op, Sequelize } = require("sequelize");
const ts = require("typescript");

const root = process.env.REPO_ROOT;
assert.ok(root, "explicit source root required");

// parse one reviewed TypeScript source without executing its imports
function parse(file) {
  return ts.createSourceFile(
    file,
    fs.readFileSync(`${root}/${file}`, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// select one exact top-level variable declaration
function declaration(source, name) {
  const matches = source.statements.filter(
    (node) =>
      ts.isVariableStatement(node) &&
      node.declarationList.declarations.some(
        (item) => item.name.getText(source) === name
      )
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText(source);
}

// compile only reviewed declarations with closed inert bindings
function compile(text, bindings) {
  const result = ts.transpileModule(text, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      useDefineForClassFields: false,
    },
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const exports = {};
  const run = compileFunction(result.outputText, [
    "exports",
    ...Object.keys(bindings),
  ]);
  return run(exports, ...Object.values(bindings)) ?? exports;
}

// compile the actual public service and its exact label and cap helpers
function actualPublicLeaderboard(bindings) {
  const service = parse("server/services/public/leaderboards.ts");
  const helpers = parse("server/lib/leaderboards.ts");
  return compile(
    [
      declaration(helpers, "MAX_LEADERBOARD_RANKS"),
      declaration(helpers, "limitLeaderboardRanks"),
      declaration(helpers, "leaderboardLabel"),
      declaration(service, "getPublicLeaderboard"),
      "return getPublicLeaderboard;",
    ].join("\n"),
    bindings
  );
}

// return the deterministic grouped rows shared with the Rust proof
function sourceRows() {
  return [
    ["private", "100"],
    ["badge", "90"],
    ["missing", "80"],
    ["hidden", "70"],
    ["empty", "60"],
    ["u5", "50"],
    ["u6", "40"],
    ["u7", "30"],
    ["u8", "20"],
    ["u9", "10"],
    ["u10", "9"],
    ["u11", "8"],
  ].map(([subject, score]) => ({ score, subject }));
}

// return the exact privacy and badge preference profile cases
function sourceProfiles() {
  return [
    {
      displayName: "Private",
      optedOut: true,
      subject: "private",
      supporterBadgePreferenceSet: false,
      supporterBadgeVisible: true,
    },
    {
      displayName: "  B\t Name  ",
      optedOut: false,
      subject: "badge",
      supporterBadgePreferenceSet: false,
      supporterBadgeVisible: true,
    },
    {
      displayName: "Hidden",
      optedOut: false,
      subject: "hidden",
      supporterBadgePreferenceSet: true,
      supporterBadgeVisible: false,
    },
    {
      displayName: " \n ",
      optedOut: false,
      subject: "empty",
      supporterBadgePreferenceSet: false,
      supporterBadgeVisible: true,
    },
  ];
}

// render only public rank data for the Rust comparison
function rankTrace(board) {
  return board.ranks
    .map(
      (rank) =>
        `${rank.rank}:${rank.label}:${rank.score}:${rank.supporterBadge}`
    )
    .join("|");
}

// execute one actual service branch with inert model and supporter effects
async function observeService(name, rows) {
  const trace = [];
  const profiles = sourceProfiles();
  const LeaderboardCheckin = {
    // capture the exact aggregate read position
    findAll: async (options) => {
      trace.push("checkins");
      assert.equal(options.raw, true);
      assert.deepEqual(options.group, ["subject"]);
      assert.equal(options.where.entityId, "7");
      assert.equal(options.where.kind, "terminal");
      return rows;
    },
  };
  const LeaderboardProfile = {
    // capture only the nonempty conditional profile branch
    findAll: async (options) => {
      trace.push("profiles");
      assert.equal(options.where.subject[Op.in].length, rows.length);
      return profiles;
    },
  };
  const getPublicLeaderboard = actualPublicLeaderboard({
    LeaderboardCheckin,
    LeaderboardProfile,
    Op,
    db: {
      col: (value) => ({ col: value }),
      fn: (nameValue, value) => ({ name: nameValue, value }),
      literal: (value) => ({ literal: value }),
    },
    // retain the source call while fixing its clock outside this ordering case
    periodStart: (period) => {
      trace.push("period");
      assert.equal(period, "month");
      return new Date("2026-11-01T07:00:00.000Z");
    },
    // preserve actual preference input and return one active subject
    getActiveSupporterSubjects: async (subjects) => {
      trace.push("supporters");
      assert.deepEqual(subjects, rows.length ? ["badge", "empty"] : []);
      return new Set(["badge"]);
    },
  });
  const board = await getPublicLeaderboard({
    entityId: "7",
    kind: "terminal",
    period: "month",
  });
  assert.equal(board.ranks.length, rows.length ? 10 : 0);
  process.stdout.write(
    `PUBLIC_LEADERBOARD_SOURCE\t${name}\t${trace.join(",")}\t${rankTrace(board)}\n`
  );
}

// execute exact periodStart with an explicit source clock
function observePeriods() {
  const helpers = parse("server/lib/leaderboards.ts");
  const periodStart = compile(
    [declaration(helpers, "periodStart"), "return periodStart;"].join("\n"),
    { DateTime }
  );
  const cases = [
    ["all", "all", "-9223372036854775808", new Date(Number.MIN_SAFE_INTEGER)],
    ["november-month", "month", "1795637700000", new Date(1_795_637_700_000)],
    ["november-week", "week", "1795637700000", new Date(1_795_637_700_000)],
    ["spring-month", "month", "1773045000000", new Date(1_773_045_000_000)],
    ["spring-week", "week", "1773045000000", new Date(1_773_045_000_000)],
  ];
  // preserve each exact Luxon observation in declared case order
  for (const [name, period, printedNow, now] of cases) {
    const start = periodStart(period, now);
    const value = start ? String(start.getTime()) : "none";
    process.stdout.write(
      `PUBLIC_LEADERBOARD_PERIOD\t${name}\t${printedNow}\t${value}\n`
    );
  }
}

// initialize one actual installed Sequelize model without importing the application DB
function actualModel(sequelize, name) {
  const source = parse(`server/models/${name}.ts`);
  const statements = source.statements.filter(
    (node) =>
      (ts.isClassDeclaration(node) && node.name?.text === name) ||
      (ts.isExpressionStatement(node) &&
        ts.isCallExpression(node.expression) &&
        node.expression.expression.getText(source) === `${name}.init`)
  );
  assert.equal(statements.length, 2, name);
  return compile(statements.map((node) => node.getText(source)).join("\n"), {
    DataTypes,
    Model,
    db: sequelize,
  })[name];
}

// capture actual service options and project them through installed query generation
async function observeLeaderboardSql() {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  const rowOptions = [];
  let profileOptions;
  const getPublicLeaderboard = actualPublicLeaderboard({
    LeaderboardCheckin: {
      findAll: async (options) => {
        rowOptions.push(options);
        // only the bounded period case reaches the profile query
        return options.where.occurredAt
          ? [{ score: "1", subject: "badge" }]
          : [];
      },
    },
    LeaderboardProfile: {
      findAll: async (options) => {
        profileOptions = options;
        return [];
      },
    },
    Op,
    db: sequelize,
    getActiveSupporterSubjects: async () => new Set(),
    periodStart: (period) =>
      period === "all" ? undefined : new Date("2026-11-01T07:00:00.000Z"),
  });
  await getPublicLeaderboard({
    entityId: "7",
    kind: "terminal",
    period: "all",
  });
  await getPublicLeaderboard({
    entityId: "7",
    kind: "terminal",
    period: "month",
  });
  assert.equal(rowOptions.length, 2);
  assert.ok(profileOptions);
  const LeaderboardCheckin = actualModel(sequelize, "LeaderboardCheckin");
  const LeaderboardProfile = actualModel(sequelize, "LeaderboardProfile");
  const queries = [];
  sequelize.query = async (sql) => {
    queries.push(sql);
    return [];
  };
  await LeaderboardCheckin.findAll(rowOptions[0]);
  await LeaderboardCheckin.findAll(rowOptions[1]);
  await LeaderboardProfile.findAll(profileOptions);
  assert.equal(queries.length, 3);
  process.stdout.write(
    `PUBLIC_LEADERBOARD_SOURCE_SQL\trows-all\t${queries[0]}\n`
  );
  process.stdout.write(
    `PUBLIC_LEADERBOARD_SOURCE_SQL\trows-since\t${queries[1]}\n`
  );
  process.stdout.write(
    `PUBLIC_LEADERBOARD_SOURCE_SQL\tprofiles\t${queries[2]}\n`
  );
  await sequelize.close();
}

// capture actual installed supporter model SQL from exact helper options
async function observeSupporterSql() {
  const sequelize = new Sequelize(
    "postgres://fixture:fixture@127.0.0.1:1/fixture",
    { dialect: "postgres", logging: false }
  );
  sequelize.connectionManager.getConnection = async () =>
    assert.fail("database connection forbidden");
  let authorityId;
  let customerOptions;
  let entitlementOptions;
  const helper = actualSupporter({
    FeatureFlagAllowlist: {
      findOne: async () => assert.fail("subject allowlist forbidden"),
    },
    Op,
    SUPPORTER_ENTITLEMENT_IDENTIFIER: "ferry_fyi_supporter",
    SupporterAuthorityPolicy: {
      findByPk: async (id) => {
        authorityId = id;
        return {
          authoritySet: [
            {
              environment: "production",
              providerProjectKey: "prod",
              runtimeAuthorized: true,
            },
          ],
          generation: "1",
        };
      },
    },
    SupporterCustomer: {
      findAll: async (options) => {
        customerOptions = options;
        return [
          {
            id: "00000000-0000-0000-0000-000000000002",
            subject: "badge",
          },
          {
            id: "00000000-0000-0000-0000-000000000001",
            subject: "empty",
          },
        ];
      },
    },
    SupporterEntitlement: {
      findAll: async (options) => {
        entitlementOptions = options;
        return [];
      },
    },
  });
  await helper(["badge", "empty"], new Date("2026-11-25T20:15:00.123Z"));
  assert.equal(authorityId, "supporter-runtime-v1");
  assert.ok(customerOptions && entitlementOptions);
  const SupporterAuthorityPolicy = actualModel(
    sequelize,
    "SupporterAuthorityPolicy"
  );
  const SupporterCustomer = actualModel(sequelize, "SupporterCustomer");
  const SupporterEntitlement = actualModel(sequelize, "SupporterEntitlement");
  const queries = [];
  sequelize.query = async (sql) => {
    queries.push(sql);
    return [];
  };
  await SupporterAuthorityPolicy.findByPk(authorityId);
  await SupporterCustomer.findAll(customerOptions);
  await SupporterEntitlement.findAll(entitlementOptions);
  assert.equal(queries.length, 3);
  process.stdout.write(
    `PUBLIC_LEADERBOARD_SOURCE_SQL\tauthority\t${queries[0]}\n`
  );
  process.stdout.write(
    `PUBLIC_LEADERBOARD_SOURCE_SQL\tcustomers\t${queries[1]}\n`
  );
  process.stdout.write(
    `PUBLIC_LEADERBOARD_SOURCE_SQL\tentitlements\t${queries[2]}\n`
  );
  await sequelize.close();
}

// hash every installed JavaScript runtime file loaded by the closed oracle
function observeRuntimeFiles() {
  const marker = `${root}/node_modules/`;
  const files = Object.keys(require.cache)
    .filter((file) => file.startsWith(marker))
    .sort();
  const aggregate = createHash("sha256");
  // bind each relative name and content hash into one deterministic runtime pin
  for (const file of files) {
    const relative = file.slice(root.length + 1);
    const content = createHash("sha256").update(fs.readFileSync(file)).digest();
    aggregate.update(relative);
    aggregate.update("\0");
    aggregate.update(content);
  }
  process.stdout.write(
    `PUBLIC_LEADERBOARD_RUNTIME\t${files.length}\t${aggregate.digest("hex")}\n`
  );
}

// compile the actual supporter helper closure with inert model dependencies
function actualSupporter(bindings) {
  const source = parse("server/lib/supporter.ts");
  return compile(
    [
      declaration(source, "AUTHORITY_POLICY_ID"),
      declaration(source, "SANDBOX_ALLOWLIST"),
      declaration(source, "isEnabled"),
      declaration(source, "parseAuthoritySet"),
      declaration(source, "getRuntimeAuthority"),
      declaration(source, "getActiveSupporterSubjects"),
      "return getActiveSupporterSubjects;",
    ].join("\n"),
    bindings
  );
}

// execute actual supporter empty, active, and empty-authority branches
async function observeSupporters() {
  // retain branch order across exact helper observations
  for (const [name, subjects, authoritySet, customers, entitlements] of [
    ["empty", [], [], [], []],
    [
      "active",
      ["badge", "badge", "empty"],
      [
        {
          environment: "production",
          providerProjectKey: "prod",
          runtimeAuthorized: true,
        },
        {
          environment: "sandbox",
          providerProjectKey: "sandbox",
          runtimeAuthorized: true,
        },
      ],
      [
        { id: "c2", subject: "badge" },
        { id: "c1", subject: "empty" },
      ],
      [{ customerId: "c2" }],
    ],
    [
      "no-scopes",
      ["badge"],
      [
        {
          environment: "sandbox",
          providerProjectKey: "sandbox",
          runtimeAuthorized: true,
        },
      ],
      [{ id: "c2", subject: "badge" }],
      [],
    ],
  ]) {
    const trace = [];
    const helper = actualSupporter({
      FeatureFlagAllowlist: {
        findOne: async () => assert.fail("subject allowlist forbidden"),
      },
      Op,
      SUPPORTER_ENTITLEMENT_IDENTIFIER: "ferry_fyi_supporter",
      SupporterAuthorityPolicy: {
        findByPk: async (id) => {
          trace.push("authority");
          assert.equal(id, "supporter-runtime-v1");
          return { authoritySet, generation: "1" };
        },
      },
      SupporterCustomer: {
        findAll: async (options) => {
          trace.push("customers");
          assert.deepEqual(options.where.subject[Op.in], [
            ...new Set(subjects),
          ]);
          return customers;
        },
      },
      SupporterEntitlement: {
        findAll: async (options) => {
          trace.push("entitlements");
          assert.equal(options.where.accessState, "active");
          assert.equal(
            options.where.entitlementIdentifier,
            "ferry_fyi_supporter"
          );
          return entitlements;
        },
      },
    });
    const result = await helper(subjects, new Date("2026-11-25T20:15:00Z"));
    process.stdout.write(
      `PUBLIC_LEADERBOARD_SUPPORTER\t${name}\t${trace.join(",")}\t${[...result].join(",")}\n`
    );
  }
}

// run deterministic closed observations only
async function main() {
  await observeService("populated", sourceRows());
  await observeService("empty", []);
  observePeriods();
  await observeLeaderboardSql();
  await observeSupporters();
  await observeSupporterSql();
  observeRuntimeFiles();
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
