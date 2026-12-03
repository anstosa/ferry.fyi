"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const { DataTypes, Model, Op, Sequelize, Transaction } = require("sequelize");
const utils = require("sequelize/lib/utils");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const fixed = new Date("2026-11-25T12:34:56.789Z");

// read exact current source declarations without application imports
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one actual top-level declaration by exact name
function declaration(source, name) {
  const matches = source.statements.filter(
    (node) =>
      (ts.isClassDeclaration(node) && node.name?.text === name) ||
      (ts.isVariableStatement(node) &&
        node.declarationList.declarations.some(
          (item) => item.name.getText(source) === name
        ))
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText(source);
}

// transpile only reviewed actual declarations with closed inert dependencies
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
  return (
    compileFunction(result.outputText, ["exports", ...Object.keys(bindings)])(
      exports,
      ...Object.values(bindings)
    ) ?? exports
  );
}

// Initialize the actual current Sequelize model declarations with an inert instance.
function actualModel(sequelize, name) {
  const model = parse(`server/models/${name}.ts`);
  const init = model.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(model) === `${name}.init`
  );
  assert.equal(init.length, 1);
  const source = [];
  // The enrollment model uses the actual shared scope constant in its default.
  if (name === "LeaderboardAutomaticEnrollment") {
    source.push(
      declaration(
        parse("shared/contracts/leaderboards.ts"),
        "AUTOMATIC_CHECKIN_NATIVE_SCOPES"
      ),
      declaration(model, "LEADERBOARD_AUTOMATIC_NATIVE_SCOPES")
    );
  }
  return compile(
    [...source, declaration(model, name), init[0].getText(model)].join("\n"),
    {
      DataTypes,
      Model,
      db: sequelize,
    }
  )[name];
}

// Execute actual account deletion, policy locking and anonymization with inert transaction effects.
async function fixture({
  billingBlocked = false,
  identityFailure = false,
  cleanupDualFailure = false,
  enrollmentsPresent = true,
} = {}) {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const models = Object.fromEntries(
    [
      "FeatureFlagAllowlist",
      "LeaderboardProfile",
      "LeaderboardAutomaticEnrollment",
      "LeaderboardAutomaticCandidateReceipt",
      "LeaderboardTerminalPresence",
      "LeaderboardCheckin",
      "UserSettings",
      "UserTicket",
    ].map((name) => [name, actualModel(sequelize, name)])
  );
  const subject = "fixture-subject";
  const enrollmentId = "00000000-0000-4000-8000-000000000007";
  const deletedSubject = "deleted:00000000-0000-4000-8000-000000000009";
  const transaction = new Transaction(sequelize);
  const trace = [];
  const calls = [];
  const policy = parse("server/lib/leaderboardAutomaticPolicy.ts");
  const feature = (name) => ({
    serverPolicyGeneration: 4,
    async reload(options) {
      assert.equal(options.transaction, transaction);
      assert.equal(options.lock, transaction.LOCK.UPDATE);
      trace.push(`flag-lock:${name}`);
    },
    async update(values, options) {
      assert.equal(options.transaction, transaction);
      assert.deepEqual(values, { serverPolicyGeneration: 5 });
      trace.push("advance-generation");
    },
  });
  const FeatureFlag = {
    async findOrCreate(options) {
      assert.equal(options.transaction, transaction);
      const name = options.where.name;
      assert.deepEqual(options.defaults, {
        enabled: false,
        killSwitch: false,
        name,
        serverPolicyGeneration: 0,
      });
      trace.push(`flag-find:${name}`);
      return [feature(name)];
    },
  };
  const lockNames = [
    "LEADERBOARDS_FLAG",
    "AUTOMATIC_LEADERBOARD_CHECKINS_FLAG",
    "MAX_SAFE_POLICY_GENERATION",
    "lockFeatureFlag",
    "lockProfile",
    "isAllowlisted",
    "lockEnrollments",
    "lockReceipts",
    "lockPresences",
    "lockCheckins",
    "lockLeaderboardAutomaticPolicy",
    "policyGenerationNumber",
    "getServerPolicyGeneration",
    "advanceServerPolicyGeneration",
  ];
  const policyOwner = compile(
    lockNames.map((name) => declaration(policy, name)).join("\n"),
    { ...models, FeatureFlag, Op }
  );
  const privacy = parse("server/lib/leaderboardPrivacy.ts");
  const { anonymizeLeaderboardAccount } = compile(
    [
      declaration(
        parse("server/lib/leaderboards.ts"),
        "anonymizedLeaderboardSubject"
      ),
      declaration(privacy, "anonymizeWithLockedPolicy"),
      declaration(privacy, "anonymizeLeaderboardAccount"),
    ].join("\n"),
    {
      ...models,
      ...policyOwner,
      Op,
      randomUUID() {
        trace.push("anonymous-id");
        return deletedSubject.slice("deleted:".length);
      },
    }
  );
  const billingCustomer = { id: "00000000-0000-4000-8000-000000000010" };
  const account = parse("server/lib/accountDeletion.ts");
  const accountOwner = compile(
    [
      declaration(account, "ContinuingBillingAcknowledgementRequiredError"),
      declaration(account, "requiresContinuingBillingAcknowledgement"),
      declaration(account, "deleteFerryUserDataInTransaction"),
      declaration(account, "deleteFerryUserData"),
      declaration(account, "deleteFerryUserAccount"),
    ].join("\n"),
    {
      ...models,
      ...policyOwner,
      anonymizeLeaderboardAccount,
      Date: class extends Date {
        constructor() {
          super("2026-11-25T12:00:00.000Z");
        }
      },
      db: {
        async transaction(callback) {
          trace.push("begin");
          try {
            await callback(transaction);
            trace.push("commit");
          } catch (error) {
            trace.push("rollback");
            throw error;
          }
        },
      },
      async lockSubjectAuthorization(value, tx) {
        assert.equal(value, subject);
        assert.equal(tx, transaction);
        trace.push("subject-lock");
      },
      async revokeApplicationTokens(value, now, tx) {
        assert.equal(value, subject);
        assert.equal(now.getTime(), Date.parse("2026-11-25T12:00:00.000Z"));
        assert.equal(tx, transaction);
        trace.push("revoke");
      },
      SupporterCustomer: {
        async findOne(options) {
          assert.equal(options.transaction, transaction);
          assert.equal(options.where.subject, subject);
          trace.push("billing-customer");
          return billingCustomer;
        },
      },
      SupporterReconcileWork: {
        async findAll(options) {
          assert.equal(options.transaction, transaction);
          assert.equal(options.where.customerId, billingCustomer.id);
          trace.push("billing-work");
          return [{ state: billingBlocked ? "running" : "idle" }];
        },
      },
      SupporterSubscription: {
        async findAll(options) {
          assert.equal(options.transaction, transaction);
          assert.equal(options.where.customerId, billingCustomer.id);
          trace.push("billing-subscriptions");
          return [];
        },
      },
      async detachSupporterCustomer(value, tx) {
        assert.equal(value, subject);
        assert.equal(tx, transaction);
        trace.push("detach");
      },
      async deleteAuth0User(value) {
        assert.equal(value, subject);
        trace.push("delete-auth0");
        if (identityFailure) throw new Error("fixture identity failure");
      },
    }
  );
  let firstCleanup = null;
  let cleanupCount = 0;
  // Capture only actual installed model statements. Hold the first cleanup until all three issue.
  sequelize.query = async (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    assert.equal(options.transaction, transaction);
    calls.push({ text, binds });
    if (text.startsWith("SELECT")) {
      if (text.includes('FROM "FeatureFlagAllowlists"')) {
        trace.push(
          text.includes("'automaticLeaderboardCheckins'")
            ? "allow-automatic"
            : "allow-parent"
        );
        return null;
      }
      if (text.includes('FROM "LeaderboardProfiles"')) {
        trace.push("profile-lock");
        return null;
      }
      if (text.includes('FROM "LeaderboardAutomaticEnrollments"')) {
        trace.push("enrollment-lock");
        return enrollmentsPresent
          ? [
              models.LeaderboardAutomaticEnrollment.build(
                { enrollmentId, subject },
                { isNewRecord: false, raw: true }
              ),
            ]
          : [];
      }
      if (text.includes('FROM "LeaderboardAutomaticCandidateReceipts"')) {
        trace.push("receipt-lock");
        return [];
      }
      if (text.includes('FROM "LeaderboardTerminalPresences"')) {
        trace.push("presence-lock");
        return [];
      }
      if (text.includes('FROM "LeaderboardCheckins"')) {
        trace.push("checkin-lock");
        return [];
      }
    }
    if (text.startsWith('UPDATE "LeaderboardCheckins"')) {
      trace.push("anonymize-checkins");
      return 1;
    }
    if (text.startsWith("DELETE")) {
      const table = /^DELETE FROM "([^"]+)"/.exec(text)?.[1];
      const labels = {
        LeaderboardAutomaticCandidateReceipts: "delete-receipts",
        LeaderboardAutomaticEnrollments: "delete-enrollments",
        LeaderboardTerminalPresences: "delete-presences",
        LeaderboardProfiles: "delete-profile",
        UserSettings: "delete-settings",
        UserTickets: "delete-tickets",
        FeatureFlagAllowlists: "delete-allowlist",
      };
      const label = labels[table];
      assert.ok(label);
      trace.push(label);
      if (
        ["UserSettings", "UserTickets", "FeatureFlagAllowlists"].includes(table)
      ) {
        cleanupCount++;
        if (cleanupCount === 1) {
          await new Promise((resolve) => {
            firstCleanup = resolve;
          });
          // the earlier-listed operation rejects after the ticket query has already failed
          if (cleanupDualFailure) throw new Error("delete-settings");
        } else if (cleanupCount === 2 && cleanupDualFailure) {
          throw new Error("delete-tickets");
        } else if (cleanupCount === 3) {
          assert.equal(typeof firstCleanup, "function");
          firstCleanup();
        }
      }
      return 1;
    }
    assert.fail(`unexpected actual query: ${text}`);
  };
  return { accountOwner, subject, trace, calls };
}

// Produce exact source SQL and terminal outcomes across both authorization modes.
async function observe() {
  const originalNow = utils.now;
  utils.now = () => fixed;
  try {
    const main = await fixture();
    assert.deepEqual(
      await main.accountOwner.deleteFerryUserAccount(main.subject, false),
      { status: "complete" }
    );
    const labels = [
      "allow-parent",
      "allow-automatic",
      "profile-lock",
      "enrollment-lock",
      "receipt-lock",
      "presence-lock",
      "checkin-lock",
      "delete-receipts",
      "delete-enrollments",
      "anonymize-checkins",
      "delete-presences",
      "delete-profile",
      "delete-settings",
      "delete-tickets",
      "delete-allowlist",
    ];
    assert.equal(main.calls.length, labels.length);
    for (const [index, label] of labels.entries()) {
      process.stdout.write(
        `ACCOUNT_DELETE_SQL\t${label}\t${main.calls[index].text}\t${JSON.stringify(main.calls[index].binds)}\n`
      );
    }
    process.stdout.write(
      `ACCOUNT_DELETE_TRACE\tself\t${main.trace.join("|")}\n`
    );
    const blocked = await fixture({ billingBlocked: true });
    await assert.rejects(
      blocked.accountOwner.deleteFerryUserAccount(blocked.subject, false),
      /Continuing billing acknowledgement is required/
    );
    process.stdout.write(
      `ACCOUNT_DELETE_TRACE\tblocked\t${blocked.trace.join("|")}\n`
    );
    const acknowledged = await fixture({ billingBlocked: true });
    assert.deepEqual(
      await acknowledged.accountOwner.deleteFerryUserAccount(
        acknowledged.subject,
        true
      ),
      { status: "complete" }
    );
    process.stdout.write(
      `ACCOUNT_DELETE_TRACE\tacknowledged\t${acknowledged.trace.join("|")}\n`
    );
    const owner = await fixture({
      billingBlocked: true,
      enrollmentsPresent: false,
    });
    assert.deepEqual(
      await owner.accountOwner.deleteFerryUserData(owner.subject),
      { auth0Identity: "retained", status: "complete" }
    );
    process.stdout.write(
      `ACCOUNT_DELETE_TRACE\towner\t${owner.trace.join("|")}\n`
    );
    const dual = await fixture({ cleanupDualFailure: true });
    // actual Promise.all preserves the ticket rejection even though settings was issued first
    await assert.rejects(
      dual.accountOwner.deleteFerryUserData(dual.subject),
      (error) => error.message === "delete-tickets"
    );
    process.stdout.write("ACCOUNT_DELETE_FIRST_FAILURE\tdelete-tickets\n");
    const failure = await fixture({ identityFailure: true });
    await assert.rejects(
      failure.accountOwner.deleteFerryUserAccount(failure.subject, true),
      /fixture identity failure/
    );
    process.stdout.write(
      `ACCOUNT_DELETE_TRACE\tidentity-failure\t${failure.trace.join("|")}\n`
    );
  } finally {
    utils.now = originalNow;
  }
}
// retain every loaded installed runtime file in one deterministic authority pin
function runtimeFiles() {
  const files = Object.keys(require.cache)
    .filter((file) => file.startsWith(`${root}/node_modules/`))
    .sort();
  const digest = createHash("sha256");
  // bind both relative name and exact contents of every loaded module
  for (const file of files) {
    digest.update(file.slice(root.length + 1));
    digest.update("\0");
    digest.update(createHash("sha256").update(fs.readFileSync(file)).digest());
  }
  process.stdout.write(
    `ACCOUNT_DELETE_RUNTIME\t${files.length}\t${digest.digest("hex")}\n`
  );
}

observe()
  .then(runtimeFiles)
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
