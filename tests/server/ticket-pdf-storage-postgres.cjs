"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const console = require("node:console");
const process = require("node:process");
const { URL } = require("node:url");
const { Client } = require("pg");
const { Sequelize } = require("sequelize");

const migration = require("../../server/migrations/20261223000100-create-ticket-pdf-images.js");
const prerequisites = [
  require("../../server/migrations/20260701000100-create-user-settings.js"),
  require("../../server/migrations/20260714000100-add-user-settings-favorite-routes.js"),
  require("../../server/migrations/20261220000200-create-ticket-email.js"),
  require("../../server/migrations/20261220000300-order-ticket-email-erasure-locks.js"),
];

const syntheticPng = Buffer.from("synthetic-schema-fixture");
const digest = Buffer.alloc(32, 8);
const subject = "auth0|fixture-image-owner";
const otherSubject = "auth0|fixture-other-owner";

// seed only synthetic account and mail provenance
async function seed(client) {
  await client.query(
    `INSERT INTO "UserSettings"(subject,"appMetadata","favoriteRouteIds","createdAt","updatedAt")
     VALUES ($1,'{}','[]',now(),now()), ($2,'{}','[]',now(),now())`,
    [subject, otherSubject]
  );
  await client.query(
    "INSERT INTO ticket_email_mailboxes(key,subject) VALUES ('mail-a',$1), ('mail-b',$2)",
    [subject, otherSubject]
  );
  await client.query(
    `INSERT INTO ticket_email_inbox(sequence,mailbox,generation,semantic,raw,pdf_image_hold)
     VALUES (nextval('ticket_email_acceptance'),'mail-a',1,'sem-a',$1,true),
            (nextval('ticket_email_acceptance'),'mail-b',1,'sem-b',$1,false)`,
    [Buffer.from("synthetic")]
  );
  await client.query(
    "INSERT INTO ticket_email_deliveries(sequence) SELECT sequence FROM ticket_email_inbox"
  );
}

// return only the inserted id so the test can address child pages
async function document(client, values) {
  return (
    await client.query(
      `INSERT INTO ticket_pdf_documents
         (source,subject,mailbox,generation,inbox_sequence,source_digest,page_count,total_bytes)
       VALUES ($1,$2,$3,$4,$5,$6,1,$7) RETURNING id`,
      [...values, syntheticPng.length]
    )
  ).rows[0].id;
}

// assert existence without reading private bytes
async function count(client, table) {
  assert.ok(["ticket_pdf_documents", "ticket_pdf_pages"].includes(table));
  return (await client.query(`SELECT count(*)::integer AS n FROM ${table}`))
    .rows[0].n;
}

// exercise additive deployment and privacy cascades on marked disposable postgres
async function check() {
  const dsn = process.env.FERRY_FIXTURE_DSN;
  const url = new URL(dsn);
  assert.equal(url.hostname, "127.0.0.1");
  assert.equal(url.pathname, "/fixture");
  const db = new Sequelize(dsn, { logging: false });
  const client = new Client({ connectionString: dsn });
  try {
    const marker = await db.query(
      "SELECT shobj_description(oid,'pg_database') AS marker FROM pg_database WHERE datname=current_database()",
      { type: Sequelize.QueryTypes.SELECT }
    );
    assert.equal(marker[0].marker, "ferry-runtime-disposable-v1");
    // apply the actual migration chain for mail custody
    for (const prior of prerequisites) {
      await prior.up(db.getQueryInterface(), Sequelize);
    }
    await migration.up(db.getQueryInterface(), Sequelize);
    await client.connect();

    await seed(client);
    await assert.rejects(migration.down(db.getQueryInterface()), {
      message: "cannot remove active ticket image custody",
    });
    await assert.rejects(
      client.query(
        "UPDATE ticket_email_inbox SET raw=NULL WHERE pdf_image_hold"
      ),
      { code: "23514" }
    );
    await assert.rejects(
      document(client, ["manual", null, null, null, null, digest]),
      { code: "23514" }
    );
    await assert.rejects(
      document(client, ["manual", subject, null, null, null, null]),
      { code: "23502" }
    );
    await assert.rejects(
      document(client, ["direct", null, "mail-a", 1, null, digest]),
      { code: "23514" }
    );
    const provenance = await client.query(
      "SELECT sequence FROM ticket_email_inbox WHERE mailbox='mail-a'"
    );
    const source = provenance.rows[0].sequence;
    await assert.rejects(
      document(client, ["direct", null, "mail-b", 1, source, digest]),
      { code: "23503" }
    );

    const manual = await document(client, [
      "manual",
      subject,
      null,
      null,
      null,
      digest,
    ]);
    const attached = await document(client, [
      "direct",
      subject,
      "mail-a",
      1,
      source,
      digest,
    ]);
    await assert.rejects(
      document(client, ["forwarded", null, "mail-a", 1, source, digest]),
      { code: "23505" }
    );
    await assert.rejects(
      document(client, ["manual", subject, null, null, null, digest]),
      { code: "23505" }
    );
    const unrelated = await document(client, [
      "manual",
      otherSubject,
      null,
      null,
      null,
      digest,
    ]);
    const pending = await document(client, [
      "forwarded",
      null,
      "mail-a",
      1,
      source,
      Buffer.alloc(32, 9),
    ]);
    // verify that source-independent page constraints match the image profile
    await assert.rejects(
      client.query(
        "INSERT INTO ticket_pdf_pages(document_id,ordinal,width,height,png) VALUES ($1,1,2200,2200,$2)",
        [manual, syntheticPng]
      ),
      { code: "23514" }
    );
    // populate all ownership cases before exercising erasure
    for (const id of [manual, attached, unrelated, pending]) {
      await client.query(
        "INSERT INTO ticket_pdf_pages(document_id,ordinal,width,height,png) VALUES ($1,1,2,2,$2)",
        [id, syntheticPng]
      );
    }

    await client.query("SELECT ferry_erase_ticket_email_mailbox('mail-a')");
    assert.equal(await count(client, "ticket_pdf_documents"), 2);
    assert.equal(await count(client, "ticket_pdf_pages"), 2);
    const scrub = await client.query(
      `SELECT i.raw IS NULL AS scrubbed, i.pdf_image_hold AS held, i.import_state, d.state
       FROM ticket_email_inbox i JOIN ticket_email_deliveries d USING (sequence)
       WHERE i.mailbox='mail-a'`
    );
    assert.deepEqual(scrub.rows[0], {
      scrubbed: true,
      held: false,
      import_state: "erased",
      state: "erased",
    });

    await client.query('DELETE FROM "UserSettings" WHERE subject=$1', [
      subject,
    ]);
    assert.equal(await count(client, "ticket_pdf_documents"), 1);
    assert.equal(await count(client, "ticket_pdf_pages"), 1);
    await assert.rejects(migration.down(db.getQueryInterface()), {
      message: "cannot remove active ticket image custody",
    });

    await client.query('DELETE FROM "UserSettings" WHERE subject=$1', [
      otherSubject,
    ]);
    await migration.down(db.getQueryInterface());
    assert.equal(
      (
        await client.query(
          "SELECT to_regclass('ticket_pdf_documents') AS image"
        )
      ).rows[0].image,
      null
    );
    await client.query("SELECT ferry_erase_ticket_email_mailbox('mail-b')");
    console.log(
      "ticket image custody migration, constraints, erasure and rollback passed"
    );
  } finally {
    await client.end();
    await db.close();
  }
}

// avoid leaking database connection details in failure output
check().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
