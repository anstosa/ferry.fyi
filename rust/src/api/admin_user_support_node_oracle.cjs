"use strict";

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");

const { DataTypes, Model, Sequelize } = require("sequelize");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const subject = "auth0|selected";
let activeOwner = true;
let identityTrace = [];

// parse one exact current TypeScript source file
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.ES2022,
    true
  );
}

// extract one exact top-level declaration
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

// transpile reviewed declarations with closed inert bindings
function compile(text, bindings, filename = "admin-user-support-oracle.ts") {
  const result = ts.transpileModule(text, {
    compilerOptions: {
      esModuleInterop: true,
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
      useDefineForClassFields: false,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const module = { exports: {} };
  // reject any dependency outside the reviewed closure
  function load(specifier) {
    if (!Object.hasOwn(bindings, specifier)) {
      throw new Error(`unreviewed admin support dependency: ${specifier}`);
    }
    return bindings[specifier];
  }
  compileFunction(
    result.outputText,
    ["exports", "require", "module", "__filename", "__dirname"],
    { filename }
  )(module.exports, load, module, filename, path.dirname(filename));
  return module.exports;
}

// load one exact TypeScript module with closed inert imports
function loadTypeScript(relative, bindings) {
  const filename = path.join(root, relative);
  return compile(fs.readFileSync(filename, "utf8"), bindings, filename);
}

// initialize one actual installed model against an inert Sequelize instance
function actualModel(sequelize, relative, name) {
  const source = parse(relative);
  const initializers = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(source) === `${name}.init`
  );
  assert.equal(initializers.length, 1, `${name}.init`);
  return compile(
    [
      'const { DataTypes, Model } = require("sequelize");',
      'const { db } = require("~/lib/db");',
      declaration(source, name),
      initializers[0].getText(source),
    ].join("\n"),
    { "~/lib/db": { db: sequelize }, sequelize: { DataTypes, Model } }
  )[name];
}

// build all four actual installed model owners used by the support lookup
function actualModels(sequelize) {
  return {
    LeaderboardCheckin: actualModel(
      sequelize,
      "server/models/LeaderboardCheckin.ts",
      "LeaderboardCheckin"
    ),
    LeaderboardProfile: actualModel(
      sequelize,
      "server/models/LeaderboardProfile.ts",
      "LeaderboardProfile"
    ),
    LeaderboardTerminalPresence: actualModel(
      sequelize,
      "server/models/LeaderboardTerminalPresence.ts",
      "LeaderboardTerminalPresence"
    ),
    UserSettings: actualModel(
      sequelize,
      "server/models/UserSettings.ts",
      "UserSettings"
    ),
  };
}

// return one complete installed settings instance with private source fields
function settingsRow(models) {
  return models.UserSettings.build(
    {
      appMetadata: {
        alertRules: [
          {
            id: "rule-1",
            unknown: { z: true, a: 2 },
          },
        ],
        alertSubscriptions: { "7:3": ["delays"] },
        fcmToken: "private-token",
        subscribedTerminals: ["7"],
        tickets: ["private-ticket-1", "private-ticket-2"],
        auth0Metadata: "must-not-project",
      },
      favoriteRouteIds: ["7-3"],
      subject,
    },
    { isNewRecord: false, raw: true }
  );
}

// return one complete installed leaderboard profile instance
function profileRow(models) {
  return models.LeaderboardProfile.build(
    {
      automaticCheckinsEnabled: true,
      displayName: "Fixture Rider",
      notificationsEnabled: false,
      optedOut: true,
      subject,
      supporterBadgePreferenceSet: true,
      supporterBadgeVisible: false,
      useFullName: true,
      verboseNotificationsEnabled: false,
    },
    { isNewRecord: false, raw: true }
  );
}

// classify one exact installed Sequelize statement
function sqlLabel(text) {
  // recognize the settings primary-key read
  if (text.includes('FROM "UserSettings"')) return "settings";
  // recognize the profile primary-key read
  if (text.includes('FROM "LeaderboardProfiles"')) return "profile";
  // recognize the presence aggregate read
  if (text.includes('FROM "LeaderboardTerminalPresences"')) return "presence";
  // recognize the terminal aggregate read
  if (text.includes("\"kind\" = 'terminal'")) return "terminal";
  // recognize the vessel aggregate read
  if (text.includes("\"kind\" = 'vessel'")) return "vessel";
  // recognize the total aggregate read
  if (text.includes('FROM "LeaderboardCheckins"')) return "total";
  throw new Error(`unrecognized installed support statement: ${text}`);
}

// select the actual installed query result for one statement
function queryResult(models, label) {
  switch (label) {
    case "settings":
      return settingsRow(models);
    case "profile":
      return profileRow(models);
    case "total":
      return { count: "20" };
    case "terminal":
      return { count: "11" };
    case "vessel":
      return { count: "9" };
    case "presence":
      return { count: "3" };
    default:
      throw new Error(`unrecognized support result label: ${label}`);
  }
}

// normalize only the exact escaped subject literal to one prepared bind
function preparedStatement(text) {
  const literal = `'${subject.replaceAll("'", "''")}'`;
  assert.equal(text.split(literal).length, 2);
  return text.replace(literal, "$1");
}

// construct the actual source service with inert identity and model owners
function actualService(models) {
  return loadTypeScript("server/lib/admin/users.ts", {
    "~/lib/accountDeletion": {
      deleteFerryUserData() {
        throw new Error("account deletion crossed support oracle");
      },
    },
    "~/lib/admin/sessionRevocation": {
      lockSubjectAuthorization() {
        throw new Error("authorization lock crossed support oracle");
      },
      revokeApplicationTokens() {
        throw new Error("application revocation crossed support oracle");
      },
    },
    "~/lib/auth0Admin": {
      async findAuth0UserByExactEmail(email) {
        identityTrace.push(`email:${email}`);
        // expose one bounded missing-directory case without any SQL
        if (email === "missing@example.com") return undefined;
        return { email: "matched@example.com", subject };
      },
      async getAuth0UserEmail(selectedSubject) {
        identityTrace.push(`subject:${selectedSubject}`);
        return "subject@example.com";
      },
      listAuth0Users() {
        throw new Error("directory list crossed support oracle");
      },
      revokeAuth0UserCredentials() {
        throw new Error("credential revocation crossed support oracle");
      },
    },
    "~/lib/db": {
      db: {
        transaction() {
          throw new Error("transaction crossed support oracle");
        },
      },
    },
    "~/models/LeaderboardCheckin": {
      LeaderboardCheckin: models.LeaderboardCheckin,
    },
    "~/models/LeaderboardProfile": {
      LeaderboardProfile: models.LeaderboardProfile,
    },
    "~/models/LeaderboardTerminalPresence": {
      LeaderboardTerminalPresence: models.LeaderboardTerminalPresence,
    },
    "~/models/UserSettings": { UserSettings: models.UserSettings },
  });
}

// wait only for the six already-started installed SQL calls
async function waitForSix(calls) {
  // bound microtask and immediate turns without sleeping or opening resources
  for (let turn = 0; turn < 20 && calls.length !== 6; turn += 1) {
    await new Promise((resolve) => setImmediate(resolve));
  }
  assert.equal(calls.length, 6, "six independently started SQL reads");
}

// observe exact source projection, installed SQL, binds, and sibling settlement
async function observeService(sequelize, models, users) {
  const calls = [];
  sequelize.query = (sql, options) => {
    const text = typeof sql === "string" ? sql : sql.query;
    const binds = (typeof sql === "string" ? options.bind : sql.bind) ?? [];
    const label = sqlLabel(text);
    let resolve;
    let reject;
    const promise = new Promise((accept, decline) => {
      resolve = accept;
      reject = decline;
    });
    calls.push({ binds, label, promise, reject, resolve, text });
    return promise;
  };
  identityTrace = [];
  let settled = false;
  const lookup = users
    .lookupFerryUserSupportProfile({ email: "selected@example.com" })
    .finally(() => {
      settled = true;
    });
  await waitForSix(calls);
  assert.equal(settled, false);
  assert.deepEqual(identityTrace, ["email:selected@example.com"]);
  // resolve every actual query only after all six have started
  for (const call of calls) {
    assert.deepEqual(call.binds, []);
    call.resolve(queryResult(models, call.label));
  }
  const result = await lookup;
  assert.deepEqual(result, {
    email: "matched@example.com",
    leaderboard: {
      checkins: { terminal: 11, total: 20, vessel: 9 },
      optedOut: true,
      profile: {
        automaticCheckinsEnabled: true,
        displayName: "Fixture Rider",
        notificationsEnabled: false,
        optedOut: true,
        useFullName: true,
        verboseNotificationsEnabled: false,
      },
      profileExists: true,
      terminalPresenceCount: 3,
    },
    settings: {
      alertRules: [{ id: "rule-1", unknown: { z: true, a: 2 } }],
      alertSubscriptions: { "7:3": ["delays"] },
      favoriteRouteIds: ["7-3"],
      hasPushToken: true,
      subscribedTerminalIds: ["7"],
      ticketCount: 2,
    },
    subject,
  });
  const serialized = JSON.stringify(result);
  // reject each private source-only value independently
  for (const privateValue of [
    "private-token",
    "private-ticket",
    "auth0Metadata",
    "supporterBadge",
  ]) {
    assert.equal(serialized.includes(privateValue), false, privateValue);
  }
  const byLabel = new Map(calls.map((call) => [call.label, call]));
  // emit statements in source promise order rather than driver scheduling order
  for (const label of [
    "settings",
    "profile",
    "total",
    "terminal",
    "vessel",
    "presence",
  ]) {
    const call = byLabel.get(label);
    assert.ok(call, label);
    process.stdout.write(
      `ADMIN_USER_SUPPORT_INSTALLED_SQL\t${label}\t${call.text}\t${JSON.stringify(
        call.binds
      )}\n`
    );
    process.stdout.write(
      `ADMIN_USER_SUPPORT_SQL\t${label}\t${preparedStatement(
        call.text
      )}\t${JSON.stringify([subject])}\n`
    );
  }
  process.stdout.write(`ADMIN_USER_SUPPORT_SOURCE\t${serialized}\n`);

  calls.length = 0;
  const failed = users.lookupFerryUserSupportProfile({
    email: "selected@example.com",
  });
  await waitForSix(calls);
  const settings = calls.find((call) => call.label === "settings");
  assert.ok(settings);
  settings.reject(new Error("settings failed"));
  await assert.rejects(failed, /settings failed/);
  const survivors = calls.filter((call) => call !== settings);
  // already-started sibling queries remain independently settleable
  for (const call of survivors) {
    call.resolve(queryResult(models, call.label));
  }
  await Promise.all(survivors.map((call) => call.promise));
  process.stdout.write(
    `ADMIN_USER_SUPPORT_SIBLINGS\t${calls.length}\t${survivors.length}\n`
  );

  calls.length = 0;
  const orderedFailure = users.lookupFerryUserSupportProfile({
    email: "selected@example.com",
  });
  await waitForSix(calls);
  const profile = calls.find((call) => call.label === "profile");
  const earlierSettings = calls.find((call) => call.label === "settings");
  assert.ok(profile);
  assert.ok(earlierSettings);
  // reject the later-listed profile first and settings second before observing
  profile.reject(new Error("profile failed first"));
  earlierSettings.reject(new Error("settings failed second"));
  const orderedSurvivors = calls.filter(
    (call) => call !== profile && call !== earlierSettings
  );
  // retain every other already-started query after both rejections
  for (const call of orderedSurvivors) {
    call.resolve(queryResult(models, call.label));
  }
  await assert.rejects(orderedFailure, /profile failed first/);
  await Promise.allSettled(calls.map((call) => call.promise));
  process.stdout.write(
    "ADMIN_USER_SUPPORT_REJECTION_ORDER\tprofile-before-settings\n"
  );
}

// prove exact validation and email-versus-subject identity selection
async function observeIdentity(users) {
  identityTrace = [];
  await assert.rejects(
    users.lookupFerryUserSupportProfile({}),
    /Provide exactly one email or subject/
  );
  await assert.rejects(
    users.lookupFerryUserSupportProfile({
      email: "one@example.com",
      subject: "auth0|one",
    }),
    /Provide exactly one email or subject/
  );
  assert.deepEqual(identityTrace, []);
  assert.equal(
    await users.lookupFerryUserSupportProfile({ email: "missing@example.com" }),
    null
  );
  assert.deepEqual(identityTrace, ["email:missing@example.com"]);
  process.stdout.write(
    "ADMIN_USER_SUPPORT_IDENTITY\tvalidation\temail-only\tsubject-only\n"
  );
}

// load the actual owner middleware with inert Auth0 identity effects
function actualAuthorization() {
  return loadTypeScript("server/controllers/api/admin/authorization.ts", {
    "~/lib/auth0Admin": {
      async getAuth0UserEmail() {
        throw new Error("owner fallback crossed support oracle");
      },
      async getAuth0UserInfo(token) {
        assert.equal(token, "validated-token");
        identityTrace.push("owner");
        return {
          email: activeOwner ? "ANSTOSA@GMAIL.COM" : "other@example.com",
          subject: "auth0|owner",
        };
      },
    },
  });
}

// extract the actual lookup controller handler without starting Express
function actualLookupHandler(users) {
  const source = parse("server/controllers/api/admin/users.ts");
  const matches = source.statements.filter(
    (node) =>
      ts.isExpressionStatement(node) &&
      ts.isCallExpression(node.expression) &&
      node.expression.expression.getText(source) === "adminUsersRouter.get" &&
      node.expression.arguments[0]?.getText(source) === '"/lookup"'
  );
  assert.equal(matches.length, 1, "lookup controller");
  const handler = matches[0].expression.arguments[1].getText(source);
  return compile(`export const handler = ${handler};`, {
    "~/lib/admin/users": users,
  }).handler;
}

// create one minimal response recorder for middleware and controller calls
function responseRecorder() {
  return {
    body: undefined,
    code: 200,
    send(body) {
      this.body = body;
      return this;
    },
    status(code) {
      this.code = code;
      return this;
    },
  };
}

// prove the actual lookup controller remains below the existing owner gate
async function observeOwnerRoute(users) {
  const authorization = actualAuthorization();
  const lookup = actualLookupHandler(users);
  const adminSource = fs.readFileSync(
    path.join(root, "server/controllers/api/admin.ts"),
    "utf8"
  );
  assert.ok(
    adminSource.indexOf("adminRouter.use(requireOwnerAdmin)") <
      adminSource.indexOf('adminRouter.use("/users", adminUsersRouter)')
  );

  activeOwner = false;
  identityTrace = [];
  authorization.clearOwnerAdminVerificationCache();
  const denied = responseRecorder();
  let admitted = false;
  await authorization.requireOwnerAdmin(
    {
      auth: {
        payload: { sub: "auth0|owner" },
        token: "validated-token",
      },
    },
    denied,
    () => {
      admitted = true;
    }
  );
  assert.equal(admitted, false);
  assert.equal(denied.code, 403);
  assert.deepEqual(denied.body, { error: "Administrator access required" });
  assert.deepEqual(identityTrace, ["owner"]);

  activeOwner = true;
  identityTrace = [];
  authorization.clearOwnerAdminVerificationCache();
  const invalid = responseRecorder();
  await authorization.requireOwnerAdmin(
    {
      auth: {
        payload: { sub: "auth0|owner" },
        token: "validated-token",
      },
    },
    invalid,
    () => {
      admitted = true;
    }
  );
  assert.equal(admitted, true);
  await lookup({ query: {} }, invalid);
  assert.equal(invalid.code, 400);
  assert.deepEqual(invalid.body, {
    error: "Provide exactly one email or subject",
  });
  assert.deepEqual(identityTrace, ["owner"]);
  process.stdout.write(
    "ADMIN_USER_SUPPORT_OWNER\t403\t400\tcomposed-before-users\n"
  );
}

// retain every loaded installed runtime file in one deterministic pin
function runtimeFiles() {
  const files = Object.keys(require.cache)
    .filter((file) => file.startsWith(`${root}/node_modules/`))
    .sort();
  const digest = createHash("sha256");
  // bind relative name and exact contents for every loaded runtime module
  for (const file of files) {
    digest.update(file.slice(root.length + 1));
    digest.update("\0");
    digest.update(createHash("sha256").update(fs.readFileSync(file)).digest());
  }
  process.stdout.write(
    `ADMIN_USER_SUPPORT_RUNTIME\t${files.length}\t${digest.digest("hex")}\n`
  );
}

// run only inert actual-source and installed-query observations
async function main() {
  const sequelize = new Sequelize("postgres://fake:fake@127.0.0.1:1/fake", {
    dialect: "postgres",
    logging: false,
  });
  const models = actualModels(sequelize);
  const users = actualService(models);
  await observeService(sequelize, models, users);
  await observeIdentity(users);
  await observeOwnerRoute(users);
  runtimeFiles();
}

main().catch((error) => {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
});
