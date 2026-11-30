"""Apply the actual app migrations and verify the disposable PostgreSQL 16 schema."""

import runpy
import shutil
import subprocess
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SCHEMA = r"""
const fs = require("node:fs");
const { createHash } = require("node:crypto");
const { Client } = require("pg");
// match the inventory's ordering and metadata projection
const queries = {
  columns: "SELECT table_name,column_name,ordinal_position,data_type,udt_name,is_nullable,column_default " +
    "FROM information_schema.columns WHERE table_schema='public' ORDER BY table_name,ordinal_position",
  constraints: "SELECT conrelid::regclass::text AS table_name,conname,contype,pg_get_constraintdef(oid,true) AS definition " +
    "FROM pg_constraint WHERE connamespace='public'::regnamespace ORDER BY table_name,conname",
  indexes: "SELECT tablename AS table_name,indexname,indexdef FROM pg_indexes " +
    "WHERE schemaname='public' ORDER BY tablename,indexname",
  triggers: "SELECT event_object_table AS table_name,trigger_name,action_timing,event_manipulation,action_statement " +
    "FROM information_schema.triggers WHERE trigger_schema='public' " +
    "ORDER BY event_object_table,trigger_name,event_manipulation",
};
// keep the historical canonical encoding without starting its runtime harness
function canonical(value) {
  if (value === null || typeof value !== "object") return JSON.stringify(value);
  if (Array.isArray(value)) return "[" + value.map(canonical).join(",") + "]";
  const sorted = Object.keys(value).sort((a, b) => a.localeCompare(b));
  return "{" + sorted.map((key) => JSON.stringify(key) + ":" + canonical(value[key])).join(",") + "}";
}
// read actual catalog definitions, not only the total relation count
async function collectSchema(client) {
  const payload = {};
  for (const [section, query] of Object.entries(queries)) {
    payload[section] = (await client.query(query)).rows;
  }
  const count = (await client.query(
    "SELECT count(*)::int AS count FROM pg_class WHERE relnamespace='public'::regnamespace"
  )).rows[0].count;
  const fingerprint = createHash("sha256").update(canonical(payload)).digest("hex");
  return { payload, count, fingerprint };
}
(async () => {
  const policy = JSON.parse(fs.readFileSync("docs/backend-inventory/schema-comparison.json"));
  const client = new Client({ connectionString: process.env.DATABASE_URL });
  await client.connect();
  try {
    const counts = (await client.query(
      'SELECT current_setting(\'server_version_num\')::int AS version, ' +
      '(SELECT count(*)::int FROM "SequelizeMeta") AS migrations'
    )).rows[0];
    if (Math.floor(counts.version / 10000) !== policy.freshP2.postgresMajor
        || counts.migrations !== policy.freshP2.expectedMigrationCount) {
      throw new Error("fixture migration or PostgreSQL version differs from inventory");
    }
    const fresh = await collectSchema(client);
    if (fresh.count !== policy.freshP2.expectedApplicationRelationCount) {
      throw new Error("unexpected application relation count: " + fresh.count);
    }
    if (Object.values(fresh.payload).some((rows) => rows.some((row) => row.table_name === "p1_fixture_identity"))) {
      throw new Error("unexpected historical marker in fresh schema");
    }
    // reconstruct only the historical marker relation inside a rolled-back transaction
    await client.query("BEGIN");
    try {
      await client.query("CREATE TABLE p1_fixture_identity (marker TEXT PRIMARY KEY)");
      const restored = await collectSchema(client);
      if (restored.fingerprint !== policy.historicalP1.fullSchemaFingerprint
          || restored.count !== policy.historicalP1.fullRelationCount) {
        throw new Error("p1_full_schema_mismatch");
      }
      const removeMarker = (rows) => rows.filter((row) => row.table_name !== "p1_fixture_identity");
      const projected = Object.fromEntries(
        Object.entries(restored.payload).map(([section, rows]) => [section, removeMarker(rows)])
      );
      if (canonical(projected) !== canonical(fresh.payload)) {
        throw new Error("app_schema_payload_mismatch");
      }
    } finally {
      await client.query("ROLLBACK");
    }
    const after = await collectSchema(client);
    if (after.fingerprint !== fresh.fingerprint || after.count !== fresh.count) {
      throw new Error("temporary marker was not retired");
    }
    console.log(JSON.stringify({
      postgresVersion: counts.version,
      migrations: counts.migrations,
      relations: fresh.count,
      schemaSha256: fresh.fingerprint,
      historicalFingerprintMatch: true,
    }));
  } finally {
    await client.end();
  }
})().catch((error) => {
  // print only finite classifications, not query parameters or database configuration
  const message = error instanceof Error ? error.message : "";
  process.stderr.write(
    /^(p1_full_schema_mismatch|p2_app_relation_count_mismatch|app_schema_payload_mismatch|fixture migration or PostgreSQL version differs from inventory|temporary marker was not retired|unexpected application relation count: \d+)$/.test(message)
      ? message + "\n" : "disposable schema comparison failed\n"
  );
  process.exitCode = 1;
});
"""


def fixture_env(dsn: str) -> dict[str, str]:
    """Never run the migration or schema collector on a non-fixture destination."""
    address = urlsplit(dsn)
    if (
        address.scheme != "postgresql"
        or address.hostname != "127.0.0.1"
        or not address.port
        or address.path != "/fixture"
        or address.query != "sslmode=disable"
    ):
        raise ValueError("not the disposable PostgreSQL fixture")
    return {"LC_ALL": "C", "DATABASE_URL": dsn, "NODE_ENV": "development"}


def migrate(dsn: str) -> None:
    """Run the existing 57 migrations directly, including SequelizeMeta."""
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required for the existing migrations")
    subprocess.run(
        [
            node,
            "node_modules/sequelize-cli/lib/sequelize",
            "db:migrate",
            "--env",
            "development",
            "--config",
            "sequelize.config.json",
            "--migrations-path",
            "server/migrations",
        ],
        cwd=ROOT,
        env=fixture_env(dsn),
        timeout=25,
        check=True,
    )


def check() -> None:
    """Use one ephemeral real database for the direct schema comparison."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required for schema comparison")
    with fixture["database"](image_tag="postgres:16-bookworm", prepare=migrate) as (
        _,
        dsn,
    ):
        subprocess.run(
            [node, "-e", SCHEMA],
            cwd=ROOT,
            env=fixture_env(dsn),
            timeout=10,
            check=True,
        )


if __name__ == "__main__":
    check()
