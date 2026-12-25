"use strict";

const assert = require("node:assert/strict");
const { Sequelize } = require("sequelize");

// exercise the actual typescript adapter only on a disposable database
async function check() {
  const dsn = process.env.FERRY_FIXTURE_DSN;
  const url = new URL(dsn);
  assert.equal(url.hostname, "127.0.0.1");
  assert.equal(url.pathname, "/fixture");
  const setup = new Sequelize(dsn, { logging: false });
  // qualify fixture identity before running additive schema setup
  try {
    const [rows] = await setup.query(
      "SELECT shobj_description(oid,'pg_database') AS marker FROM pg_database WHERE datname=current_database()"
    );
    assert.equal(rows[0].marker, "ferry-runtime-disposable-v1");
    const migrations = [
      "20260701000100-create-user-settings.js",
      "20260714000100-add-user-settings-favorite-routes.js",
      "20260724000500-create-admin-session-revocations.js",
      "20260805000200-create-user-tickets.js",
      "20261220000100-create-ticket-wallet-commands.js",
    ];
    // apply canonical owners rather than a copied SQL model
    for (const filename of migrations) {
      await require(`../../server/migrations/${filename}`).up(setup.getQueryInterface(), Sequelize);
    }
  } finally {
    await setup.close();
  }
  process.env.DATABASE_URL = dsn;
  process.env.AUTH0_SERVER_SECRET = "fixture-wallet-authorization-secret";
  process.env.NODE_ENV = "test";
  const { db } = require("../../server/lib/db.ts");
  const { mutateTicketWallet, ticketWalletErrorStatus } = require("../../server/lib/ticketWallet.ts");
  const { lockSubjectAuthorization, revokeApplicationTokens } = require("../../server/lib/admin/sessionRevocation.ts");
  const subject = "auth0|fixture-deleted-wallet";
  let commandResult;
  // serialize the real command against an account erasure
  try {
    await mutateTicketWallet(subject, { action: "add", code: "original", operationId: "fixture:before" }, 100);
    await db.transaction(async (transaction) => {
      await lockSubjectAuthorization(subject, transaction);
      await revokeApplicationTokens(subject, new Date(), transaction);
      const [[owner]] = await db.query("SELECT pg_backend_pid() AS pid", { transaction });
      // attach rejection handling before the transaction releases the waiter
      commandResult = mutateTicketWallet(subject, { action: "add", code: "late", operationId: "fixture:after" }, 100)
        .then(() => ({ accepted: true }), (error) => ({ accepted: false, status: ticketWalletErrorStatus(error) }));
      const deadline = Date.now() + 3_000;
      let blocked = false;
      // prove real advisory-lock contention without a sleep-based race
      while (!blocked && Date.now() < deadline) {
        const [[row]] = await db.query(
          "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE :owner = ANY(pg_blocking_pids(pid))) AS blocked",
          { replacements: { owner: owner.pid }, transaction }
        );
        blocked = row.blocked;
      }
      assert.equal(blocked, true, "wallet command must wait on deletion authorization");
      await db.query('DELETE FROM "UserSettings" WHERE subject=:subject', { replacements: { subject }, transaction });
    });
    assert.deepEqual(await commandResult, { accepted: false, status: 401 });
    const [[remaining]] = await db.query('SELECT count(*)::int AS count FROM "UserSettings" WHERE subject=:subject', { replacements: { subject } });
    assert.equal(remaining.count, 0);
    console.log("ticket wallet authorization: real deletion race rejects late command without recreating settings");
  } finally {
    await db.close();
  }
}

// retain a bounded failure without exposing database configuration
check().catch(() => {
  console.error("ticket wallet authorization fixture failed");
  process.exitCode = 1;
});
