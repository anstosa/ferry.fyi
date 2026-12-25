"use strict";

const assert = require("node:assert/strict");
const { Client } = require("pg");
const { Sequelize } = require("sequelize");

const migrations = [
  require("../../server/migrations/20260701000100-create-user-settings.js"),
  require("../../server/migrations/20260714000100-add-user-settings-favorite-routes.js"),
  require("../../server/migrations/20260805000200-create-user-tickets.js"),
  require("../../server/migrations/20261220000100-create-ticket-wallet-commands.js"),
];

const imported = "1100220033004400550066";
const second = "5500660077008800990011";
const subject = "auth0|fixture-wallet";

// apply the actual migrations only to the disposable marker database
async function check() {
  const dsn = process.env.FERRY_FIXTURE_DSN;
  const url = new URL(dsn);
  assert.equal(url.hostname, "127.0.0.1");
  assert.equal(url.pathname, "/fixture");
  const db = new Sequelize(dsn, { logging: false });
  try {
    const setup = await db.query(
      "SELECT shobj_description(oid, 'pg_database') AS marker FROM pg_database WHERE datname = current_database()",
      { type: Sequelize.QueryTypes.SELECT }
    );
    assert.equal(setup[0].marker, "ferry-runtime-disposable-v1");
    // install the canonical schema chain needed by the wallet
    for (const migration of migrations) {
      await migration.up(db.getQueryInterface(), Sequelize);
    }
  } finally {
    await db.close();
  }

  const first = new Client({ connectionString: dsn });
  const other = new Client({ connectionString: dsn });
  await Promise.all([first.connect(), other.connect()]);
  // run the same five-argument function as both API and email workers
  const command = async (
    client,
    id,
    action,
    codes,
    lookupId = null,
    who = subject
  ) => {
    const result = await client.query(
      "SELECT ferry_mutate_ticket_wallet($1,$2,$3,$4,$5) AS codes",
      [who, id, action, codes, lookupId]
    );
    return result.rows[0].codes;
  };
  // replace a settings row as an existing metadata writer would
  const staleUpdate = (client, metadata) =>
    client.query(
      'UPDATE "UserSettings" SET "appMetadata"=$1 WHERE subject=$2',
      [metadata, subject]
    );
  // read back final canonical values from the database
  const settings = async () =>
    (
      await first.query(
        'SELECT "appMetadata" FROM "UserSettings" WHERE subject=$1',
        [subject]
      )
    ).rows[0].appMetadata;

  try {
    assert.deepEqual(
      await command(first, "manual:first", "add", ["manual-code"]),
      ["manual-code"]
    );
    const stale = await settings();
    await first.query("BEGIN");
    assert.deepEqual(
      await command(first, "receipt:1", "import", [imported, second, imported]),
      ["manual-code", imported, second]
    );

    // a concurrent stale notification writer waits on the imported row
    const otherPid = (await other.query("SELECT pg_backend_pid() AS pid"))
      .rows[0].pid;
    const staleWrite = staleUpdate(other, { ...stale, fcmToken: "fixture" });
    const deadline = Date.now() + 2000;
    let blocked = false;
    // require real lock contention before committing rather than sleeping
    while (!blocked && Date.now() < deadline) {
      blocked = (
        await first.query(
          "SELECT pg_backend_pid() = ANY(pg_blocking_pids($1)) AS blocked",
          [otherPid]
        )
      ).rows[0].blocked;
    }
    await first.query("COMMIT");
    assert.ok(blocked, "stale writer did not wait on the wallet transaction");
    await staleWrite;
    assert.deepEqual(await settings(), {
      tickets: ["manual-code", imported, second],
      emailImportedTickets: [imported, second],
      fcmToken: "fixture",
    });

    // explicit stale legacy replacement reports conflict without mutation
    await other.query("BEGIN");
    await other.query(
      "SELECT set_config('ferry.ticket_wallet_write','legacy',true)"
    );
    await assert.rejects(staleUpdate(other, { tickets: ["manual-code"] }), {
      code: "PT409",
    });
    await other.query("ROLLBACK");

    await first.query(
      'INSERT INTO "UserTickets" (subject,"ticketId","ticketData","sourceUpdatedAt","createdAt","updatedAt") VALUES ($1,$2,\'{}\',now(),now(),now()),($3,$2,\'{}\',now(),now(),now())',
      [subject, imported, "auth0|other"]
    );
    assert.deepEqual(
      await command(first, "manual:remove", "remove", [imported], imported),
      ["manual-code", second]
    );
    assert.deepEqual(
      await command(first, "receipt:1", "import", [imported, second, imported]),
      ["manual-code", second]
    );
    assert.deepEqual(
      await command(first, "receipt:replayed", "import", [imported]),
      ["manual-code", second]
    );
    assert.deepEqual(
      (await first.query('SELECT subject FROM "UserTickets"')).rows,
      [{ subject: "auth0|other" }]
    );
    await assert.rejects(command(first, "receipt:1", "import", [imported]), {
      code: "PT409",
    });
    assert.deepEqual(await command(first, "manual:readd", "add", [imported]), [
      "manual-code",
      second,
      imported,
    ]);

    // same operation ids are independent across accounts
    assert.deepEqual(
      await command(
        first,
        "manual:remove",
        "add",
        ["other-code"],
        null,
        "auth0|other"
      ),
      ["other-code"]
    );
    // account deletion removes idempotency and tombstone data with the settings
    await first.query('DELETE FROM "UserSettings" WHERE subject=$1', [subject]);
    assert.equal(
      (
        await first.query(
          'SELECT subject FROM "TicketWalletOperations" WHERE subject=$1',
          [subject]
        )
      ).rows.length,
      0
    );
    assert.equal(
      (
        await first.query(
          'SELECT subject FROM "TicketWalletTombstones" WHERE subject=$1',
          [subject]
        )
      ).rows.length,
      0
    );
    console.log(
      "ticket wallet PostgreSQL: concurrent stale writer, idempotent import, legacy conflict, tombstones, cache scope and account cleanup passed"
    );
  } finally {
    await Promise.all([first.end(), other.end()]);
  }
}

check().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
