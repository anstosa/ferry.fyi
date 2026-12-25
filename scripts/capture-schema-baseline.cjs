#!/usr/bin/env node
// Capture the fixture-marked schema receipt from a disposable, freshly migrated database.
const { createHash } = require("node:crypto");
const { Client } = require("pg");

// keep these queries and the encoding identical to rust/runtime/schema_smoke.py
const queries = {
  columns:
    "SELECT table_name,column_name,ordinal_position,data_type,udt_name,is_nullable,column_default " +
    "FROM information_schema.columns WHERE table_schema='public' ORDER BY table_name,ordinal_position",
  constraints:
    "SELECT conrelid::regclass::text AS table_name,conname,contype,pg_get_constraintdef(oid,true) AS definition " +
    "FROM pg_constraint WHERE connamespace='public'::regnamespace ORDER BY table_name,conname",
  indexes:
    "SELECT tablename AS table_name,indexname,indexdef FROM pg_indexes " +
    "WHERE schemaname='public' ORDER BY tablename,indexname",
  triggers:
    "SELECT event_object_table AS table_name,trigger_name,action_timing,event_manipulation,action_statement " +
    "FROM information_schema.triggers WHERE trigger_schema='public' " +
    "ORDER BY event_object_table,trigger_name,event_manipulation",
};

// encode objects with sorted keys so the digest ignores driver field order
function canonical(value) {
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return "[" + value.map(canonical).join(",") + "]";
  const sorted = Object.keys(value).sort((a, b) => a.localeCompare(b));
  return (
    "{" +
    sorted
      .map((key) => JSON.stringify(key) + ":" + canonical(value[key]))
      .join(",") +
    "}"
  );
}

// read catalog definitions and the relation count for one fingerprint
async function collectSchema(client) {
  const payload = {};
  for (const [section, query] of Object.entries(queries)) {
    payload[section] = (await client.query(query)).rows;
  }
  const count = (
    await client.query(
      "SELECT count(*)::int AS count FROM pg_class WHERE relnamespace='public'::regnamespace"
    )
  ).rows[0].count;
  return {
    count,
    fingerprint: createHash("sha256").update(canonical(payload)).digest("hex"),
  };
}

(async () => {
  const target = new URL(process.env.DATABASE_URL ?? "");
  // refuse anything but a loopback disposable database
  if (
    !["postgres:", "postgresql:"].includes(target.protocol) ||
    target.hostname !== "127.0.0.1"
  ) {
    throw new Error("refusing a non-loopback schema capture target");
  }
  const client = new Client({ connectionString: target.href });
  await client.connect();
  try {
    const meta = (
      await client.query(
        "SELECT current_setting('server_version_num')::int AS version, " +
          '(SELECT count(*)::int FROM "SequelizeMeta") AS migrations'
      )
    ).rows[0];
    // add the historical marker only inside a transaction that is always rolled back
    await client.query("BEGIN");
    let marked;
    try {
      await client.query(
        "CREATE TABLE p1_fixture_identity (marker TEXT PRIMARY KEY)"
      );
      marked = await collectSchema(client);
    } finally {
      await client.query("ROLLBACK");
    }
    process.stdout.write(
      JSON.stringify(
        {
          algorithm:
            "sorted-public-columns-constraints-indexes-triggers-canonical-sha256",
          migrationCount: meta.migrations,
          postgresMajor: Math.floor(meta.version / 10000),
          provenance: "fresh-migrations-plus-fixture-marker",
          publicRelationCount: marked.count,
          schemaFingerprint: marked.fingerprint,
          status: "reviewed-fresh-migration-baseline",
        },
        null,
        2
      ) + "\n"
    );
  } finally {
    await client.end();
  }
})().catch((error) => {
  process.stderr.write(`${error.message}\n`);
  process.exitCode = 1;
});
