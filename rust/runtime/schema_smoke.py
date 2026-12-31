"""Apply the actual app migrations and verify the disposable PostgreSQL 16 schema."""

import json
import runpy
import shutil
import subprocess
import sys
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
EXTENSION = "tests/fixtures/backend-effects/notification-schema-extension.json"
QUARANTINE_RECEIPT = "tests/fixtures/backend-effects/notification-target-quarantine-schema.json"
NOTICE_RECEIPT = "tests/fixtures/backend-effects/ticket-email-notice-schema-extension.json"
RETIREMENT = "20261228000200-retire-legacy-push-tokens.js"
ADMISSION = "20261228000300-fence-notification-admission.js"
QUARANTINE = "20261228000400-quarantine-rejected-notification-targets.js"
NOTICE = "20261231000100-add-ticket-email-notice-provenance.js"
SCHEMA = r"""
const fs = require("node:fs");
const { createHash } = require("node:crypto");
const { execFileSync } = require("node:child_process");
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

// verify the captured prefix and exact approved extension inputs
function migrationInputs(policy, extension, quarantineReceipt, noticeReceipt, retirement, admission, quarantine, notice) {
  const directory = "server/migrations";
  const files = fs.readdirSync(directory, { withFileTypes: true })
    .filter(({ name }) => /^(?!.*\.d\.ts$).*\.(cjs|js|cts|ts)$/u.test(name))
    .sort((left, right) => left.name < right.name ? -1 : 1);
  const inputs = files.map((file) => {
    // reject alternate paths before reading migration bytes
    if (!file.isFile()) throw new Error("migration_source_mismatch");
    const path = directory + "/" + file.name;
    return { path, sha256: createHash("sha256").update(fs.readFileSync(path)).digest("hex") };
  });
  const historical = inputs.slice(0, policy.freshP2.expectedMigrationCount);
  const digest = createHash("sha256").update(JSON.stringify(historical, null, 2) + "\n").digest("hex");
  const suffix = inputs.slice(historical.length);
  // admit only the exact reviewed extension migrations
  if (historical.at(-1)?.path !== directory + "/" + extension.historicalMigration
      || digest !== policy.freshP2.migrationInputsSha256
      || suffix.length !== 5
      || canonical(suffix[0]) !== canonical(extension.migration)
      || suffix[1]?.path !== directory + "/" + retirement
      || canonical(suffix[1]) !== canonical(extension.retirement?.migration)
      || suffix[2]?.path !== directory + "/" + admission
      || canonical(suffix[2]) !== canonical(extension.admission?.migration)
      || suffix[3]?.path !== directory + "/" + quarantine
      || (quarantineReceipt && canonical(suffix[3]) !== canonical(quarantineReceipt.migration))
      || suffix[4]?.path !== directory + "/" + notice
      || (noticeReceipt && canonical(suffix[4]) !== canonical(noticeReceipt.migration))) {
    throw new Error("migration_source_mismatch");
  }
  return {
    names: files.map(({ name }) => name),
    retirementInput: suffix[1],
    admissionInput: suffix[2],
    quarantineInput: suffix[3],
    noticeInput: suffix[4]
  };
}

// ensure catalog changes outside the notification extension are rejected
function checkExtension(fresh, current, extension) {
  const tables = new Set(extension.addedTables);
  const tableName = (row) => row.table_name.replace(/^"|"$/gu, "");
  const changedConstraint = (row) => row.table_name === extension.changedConstraint.table
    && row.conname === extension.changedConstraint.name;
  const previousConstraint = fresh.payload.constraints.find(changedConstraint);
  const currentConstraint = current.payload.constraints.find(changedConstraint);
  const projected = Object.fromEntries(Object.entries(current.payload).map(([section, rows]) => [
    section,
    rows.filter((row) => !tables.has(tableName(row)))
      .map((row) => section === "constraints" && changedConstraint(row) ? previousConstraint : row)
  ]));
  // require the prior catalog and exact observed current catalog
  if (!previousConstraint || !currentConstraint
      || canonical(previousConstraint) === canonical(currentConstraint)
      || canonical(projected) !== canonical(fresh.payload)
      || current.count !== extension.relationCount
      || current.fingerprint !== extension.schemaFingerprint) {
    throw new Error("notification_schema_extension_mismatch");
  }
}

// project out the single new active-trip index
function checkRetirement(previous, current, migration) {
  const isTripIndex = (row) => row.indexname === "notification_active_trip_source"
    && row.table_name === "NotificationCurrentTrips";
  const tripIndex = current.payload.indexes.filter(isTripIndex);
  const projected = {
    ...current.payload,
    indexes: current.payload.indexes.filter((row) => !isTripIndex(row))
  };
  // ensure the index shape and all historical table definitions
  if (tripIndex.length !== 1
      || !/USING btree \("vesselId", "departedAt", "expiresAt"\) WHERE .*state.*active/.test(tripIndex[0].indexdef)
      || current.count !== previous.count + 1
      || canonical(projected) !== canonical(previous.payload)) {
    throw new Error("notification_retirement_schema_mismatch");
  }
  return {
    migration,
    migrationCount: 63,
    relationCount: current.count,
    schemaFingerprint: current.fingerprint,
    index: tripIndex[0].indexdef
  };
}

// project only the approved admission changes from the observed catalog
function checkAdmission(previous, current, migration) {
  const tableName = (row) => row.table_name.replace(/^"|"$/gu, "");
  const newTable = "NotificationTripSourceEvidence";
  const challenge = "NotificationRegistrationChallenges";
  const intents = "NotificationDeliveryIntents";
  const previousState = previous.payload.constraints.find(
    (row) => tableName(row) === intents && row.conname === "NotificationDeliveryIntents_state_check"
  );
  const changes = Object.fromEntries(Object.entries(current.payload).map(([section, rows]) => [
    section,
    rows.filter((row) => tableName(row) === newTable
      || (section === "columns" && ((tableName(row) === challenge
        && ["confirmedInstallationId", "failure"].includes(row.column_name))
        || (tableName(row) === "NotificationDuePhases" && row.column_name === "publicUnderwayAt")))
      || (section === "constraints" && ((tableName(row) === challenge && row.conname === "notification_challenge_disposition")
        || (tableName(row) === intents && row.conname === previousState?.conname))))
  ]));
  const projected = Object.fromEntries(Object.entries(current.payload).map(([section, rows]) => [
    section,
    rows.flatMap((row) => {
      // restore the one replaced constraint at its observed position
      if (section === "constraints" && tableName(row) === intents && row.conname === previousState?.conname) return [previousState];
      return changes[section].includes(row) ? [] : [row];
    })
  ]));
  const changedState = changes.constraints.find((row) => tableName(row) === intents);
  const sourceIndex = changes.indexes.find((row) => row.indexname === "notification_trip_source_evidence_expiry");
  // require the exact delta shape before accepting or recording its fingerprint
  if (!previousState
      || changedState?.definition !== previousState.definition.replace("'unknown'::character varying", "'unknown'::character varying, 'not_submitted'::character varying")
      || changes.columns.length !== 7
      || changes.constraints.length !== 5
      || changes.indexes.length !== 2
      || !/USING btree \("expiresAt", kind, key\)/.test(sourceIndex?.indexdef ?? "")
      || changes.triggers.length !== 0
      || current.count !== previous.count + 3
      || canonical(projected) !== canonical(previous.payload)) {
    throw new Error("notification_admission_schema_mismatch");
  }
  return {
    migration,
    migrationCount: 64,
    relationCount: current.count,
    schemaFingerprint: current.fingerprint,
    changes
  };
}

// isolate the one nullable destination quarantine column from all prior schema
function checkQuarantine(previous, current, migration) {
  const isRejectedAt = (row) =>
    row.table_name === "NotificationInstallations" && row.column_name === "targetRejectedAt";
  const column = current.payload.columns.find(isRejectedAt);
  const projected = {
    ...current.payload,
    columns: current.payload.columns.filter((row) => !isRejectedAt(row))
  };
  // require the additive column and exact unchanged historical catalog
  if (column?.data_type !== "timestamp with time zone"
      || column.udt_name !== "timestamptz"
      || column.is_nullable !== "YES"
      || column.column_default !== null
      || current.count !== previous.count
      || canonical(projected) !== canonical(previous.payload)) {
    throw new Error("notification_quarantine_schema_mismatch");
  }
  return {
    migration,
    migrationCount: 65,
    relationCount: current.count,
    schemaFingerprint: current.fingerprint,
    column
  };
}

// isolate the mail column, constraint and trigger from the verified catalog
async function checkNoticeSchema(client, previous, current, migration) {
  const find = {
    columns: (row) => row.column_name === "notice_pending_sources",
    constraints: (row) => row.conname === "ticket_email_notice_sources_bound",
    triggers: (row) => row.trigger_name === "ticket_email_notice_provenance_erase"
  };
  const added = {};
  const projected = { ...current.payload };
  // retain every prior definition and capture each exact new catalog row
  for (const [section, matches] of Object.entries(find)) {
    // capture only the named addition on the inbox relation
    const isNotice = (row) => row.table_name === "ticket_email_inbox" && matches(row);
    const rows = current.payload[section].filter(isNotice);
    // fail on missing or duplicate catalog evidence
    if (rows.length !== 1) throw new Error("ticket_email_notice_schema_mismatch");
    added[section] = rows[0];
    projected[section] = current.payload[section].filter((row) => !isNotice(row));
  }
  const { columns: column, constraints: constraint, triggers: trigger } = added;
  // require a nullable bigint array, a check and a before-update trigger
  if (column.data_type !== "ARRAY" || column.udt_name !== "_int8"
      || column.is_nullable !== "YES" || column.column_default !== null
      || constraint.contype !== "c"
      || trigger.action_timing !== "BEFORE" || trigger.event_manipulation !== "UPDATE"
      || current.count !== previous.count
      || canonical(projected) !== canonical(previous.payload)) {
    throw new Error("ticket_email_notice_schema_mismatch");
  }
  // include the trigger condition and function body outside the historical projection
  const routine = (await client.query(`
    SELECT pg_get_triggerdef(oid) AS trigger_definition,
           pg_get_functiondef(tgfoid) AS trigger_function
    FROM pg_trigger
    WHERE tgrelid = 'public.ticket_email_inbox'::regclass
      AND tgname = 'ticket_email_notice_provenance_erase'
  `)).rows[0];
  return {
    migration,
    migrationCount: 66,
    relationCount: current.count,
    schemaFingerprint: current.fingerprint,
    column,
    constraint,
    trigger,
    triggerDefinition: routine.trigger_definition,
    triggerFunctionSha256: createHash("sha256").update(routine.trigger_function).digest("hex")
  };
}

// exercise the predecessor's named-column insert before and after the append
async function acceptNoticeFixtureReceipt(client, semantic) {
  const result = await client.query(`
    INSERT INTO ticket_email_inbox(sequence,mailbox,generation,semantic,raw,pending_slots,pdf_image_hold)
      VALUES (nextval('ticket_email_acceptance'), 'schema-notice-fixture', 1, $1,
              decode('4142', 'hex'), 50, true)
    RETURNING sequence
  `, [semantic]);
  return result.rows[0].sequence;
}

// qualify retained mail, predecessor writes, candidate provenance and predecessor erasure
async function checkNoticeUpgrade(client, priorSequence) {
  const nextSequence = await acceptNoticeFixtureReceipt(client, "after-upgrade:forward");
  const sequences = [priorSequence, nextSequence];
  const states = (await client.query(`
    SELECT import_state, raw=decode('4142', 'hex') AS raw_retained, pending_slots,
           pdf_image_hold, notice_pending_sources
    FROM ticket_email_inbox WHERE sequence=ANY($1::bigint[]) ORDER BY sequence
  `, [sequences])).rows;
  const accepted = { import_state: "queued", raw_retained: true, pending_slots: 50,
    pdf_image_hold: true, notice_pending_sources: null };
  // leave the incumbent's raw and reservations intact across the upgrade
  if (canonical(states) !== canonical([accepted, accepted])) {
    throw new Error("ticket_email_notice_upgrade_mismatch");
  }
  await client.query(`
    UPDATE ticket_email_inbox SET import_state='complete', pending_slots=0,
      pdf_image_hold=false, settled_at=clock_timestamp(),
      next_at=clock_timestamp()+interval '5 minutes'
    WHERE sequence=ANY($1::bigint[])
  `, [sequences]);
  const recorded = (await client.query(`
    UPDATE ticket_email_inbox SET notice_pending_sources=ARRAY[$1::bigint]
    WHERE sequence=$2 RETURNING notice_pending_sources
  `, sequences)).rows[0];
  // require the candidate's retained reference before exercising erasure
  if (canonical(recorded.notice_pending_sources) !== canonical([priorSequence])) {
    throw new Error("ticket_email_notice_upgrade_mismatch");
  }
  await client.query("SELECT ferry_erase_ticket_email_mailbox('schema-notice-fixture')");
  const erased = (await client.query(`
    SELECT count(*)::int AS count FROM ticket_email_inbox
    WHERE sequence=ANY($1::bigint[]) AND import_state='erased' AND raw IS NULL
      AND notice_pending_sources IS NULL AND pending_slots=0 AND NOT pdf_image_hold
  `, [sequences])).rows[0].count;
  // the predecessor's existing erasure function clears new provenance too
  if (erased !== sequences.length) throw new Error("ticket_email_notice_upgrade_mismatch");
}

(async () => {
  const policy = JSON.parse(fs.readFileSync("docs/backend-inventory/schema-comparison.json"));
  const [extensionPath, quarantinePath, noticePath, retirement, admission, quarantine, notice, capture] =
    process.argv.slice(1);
  const extension = JSON.parse(fs.readFileSync(extensionPath));
  // preserve older capture stages while requiring the verified predecessor for notice capture
  const quarantineReceipt = !capture || capture === "--capture-ticket-email-notice"
    ? JSON.parse(fs.readFileSync(quarantinePath)) : null;
  const noticeReceipt = capture ? null : JSON.parse(fs.readFileSync(noticePath));
  const { names: migrationNames, retirementInput, admissionInput, quarantineInput, noticeInput } =
    migrationInputs(policy, extension, quarantineReceipt, noticeReceipt, retirement, admission, quarantine, notice);
  const client = new Client({ connectionString: process.env.DATABASE_URL });
  await client.connect();
  try {
    const counts = (await client.query(
      'SELECT current_setting(\'server_version_num\')::int AS version, ' +
      "shobj_description(oid, 'pg_database') AS marker " +
      "FROM pg_database WHERE datname=current_database()"
    )).rows[0];
    // read the applied migration identities in loader order
    const listMigrations = async () => (await client.query(
      'SELECT name FROM "SequelizeMeta" ORDER BY name'
    )).rows.map(({ name }) => name);
    const historicalNames = await listMigrations();
    // require provenance and the exact applied prefix
    if (Math.floor(counts.version / 10000) !== policy.freshP2.postgresMajor
        || counts.marker !== "ferry-runtime-disposable-v1"
        || canonical(historicalNames) !== canonical(migrationNames.slice(0, policy.freshP2.expectedMigrationCount))) {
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
    // apply each exact migration through Sequelize
    const migrateTo = (file) => execFileSync(process.execPath, [
      "node_modules/sequelize-cli/lib/sequelize", "db:migrate", "--env", "development",
      "--config", "sequelize.config.json", "--migrations-path", "server/migrations", "--to", file
    ], { timeout: 25_000, stdio: "pipe" });
    migrateTo(migrationNames[historicalNames.length]);
    const devices = await collectSchema(client);
    checkExtension(fresh, devices, extension);
    // verify the exact G001 migration roster before applying retirement
    if (canonical(await listMigrations()) !== canonical(migrationNames.slice(0, historicalNames.length + 1))
        || extension.migrationCount !== historicalNames.length + 1) {
      throw new Error("notification_migration_set_mismatch");
    }
    migrateTo(retirement);
    const retired = await collectSchema(client);
    // require the frozen retirement receipt before appending admission
    if (canonical(await listMigrations()) !== canonical(migrationNames.slice(0, historicalNames.length + 2))
        || canonical(checkRetirement(devices, retired, retirementInput)) !== canonical(extension.retirement)) {
      throw new Error("notification_retirement_schema_mismatch");
    }
    migrateTo(admission);
    const admitted = await collectSchema(client);
    const admissionObserved = checkAdmission(retired, admitted, admissionInput);
    // require the exact admission roster and its immutable catalog receipt
    if (canonical(await listMigrations()) !== canonical(migrationNames.slice(0, historicalNames.length + 3))
        || canonical(admissionObserved) !== canonical(extension.admission)) {
      throw new Error("notification_admission_schema_mismatch");
    }
    // reproduce the historical observation without applying the new schema
    if (capture === "--capture-admission") {
      console.log(JSON.stringify(admissionObserved));
      return;
    }
    migrateTo(quarantine);
    // require the exact predecessor migration roster before adding provenance
    if (canonical(await listMigrations()) !== canonical(migrationNames.slice(0, historicalNames.length + 4))) {
      throw new Error("notification_migration_set_mismatch");
    }
    const quarantined = await collectSchema(client);
    const observed = checkQuarantine(admitted, quarantined, quarantineInput);
    // reproduce the quarantine observation without applying the mail migration
    if (capture === "--capture-quarantine") {
      console.log(JSON.stringify(observed));
      return;
    }
    // require exact catalog evidence from the previous capture
    if (canonical(observed) !== canonical(quarantineReceipt)) {
      throw new Error("notification_quarantine_schema_mismatch");
    }
    await client.query(`
      INSERT INTO ticket_email_mailboxes (key,address)
        VALUES ('schema-notice-fixture','SchemaNotice@example.test')
    `);
    const priorSequence = await acceptNoticeFixtureReceipt(client, "before-upgrade:forward");
    migrateTo(notice);
    const currentNames = await listMigrations();
    // admit only the full reviewed roster and additive mail schema
    if (canonical(currentNames) !== canonical(migrationNames)) {
      throw new Error("ticket_email_notice_schema_mismatch");
    }
    const current = await collectSchema(client);
    const noticeObserved = await checkNoticeSchema(client, quarantined, current, noticeInput);
    await checkNoticeUpgrade(client, priorSequence);
    // capture only the verified upgrade and exact observed catalog
    if (capture === "--capture-ticket-email-notice") {
      console.log(JSON.stringify(noticeObserved, null, 2));
      return;
    }
    // refuse stale observed mail evidence
    if (canonical(noticeObserved) !== canonical(noticeReceipt)) {
      throw new Error("ticket_email_notice_schema_mismatch");
    }
    console.log(JSON.stringify({
      postgresVersion: counts.version,
      migrations: currentNames.length,
      relations: current.count,
      schemaSha256: current.fingerprint,
      historicalMigrationCount: historicalNames.length,
      historicalRelationCount: fresh.count,
      historicalFingerprintMatch: true,
      notificationExtensionMatch: true,
      ticketEmailNoticeExtensionMatch: true,
      ticketEmailNoticeUpgrade: true
    }));
  } finally {
    await client.end();
  }
})().catch((error) => {
  // print only finite classifications, not query parameters or database configuration
  const message = error instanceof Error ? error.message : "";
  process.stderr.write(
    /^(p1_full_schema_mismatch|p2_app_relation_count_mismatch|app_schema_payload_mismatch|migration_source_mismatch|notification_migration_set_mismatch|notification_schema_extension_mismatch|notification_retirement_schema_mismatch|notification_admission_schema_mismatch|notification_quarantine_schema_mismatch|ticket_email_notice_schema_mismatch|ticket_email_notice_upgrade_mismatch|fixture migration or PostgreSQL version differs from inventory|temporary marker was not retired|unexpected application relation count: \d+)$/.test(message)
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


def migrate(dsn: str, *, until: str | None = None) -> None:
    """Run the current migration chain or its recorded historical prefix."""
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
            *(["--to", until] if until else [])
        ],
        cwd=ROOT,
        env=fixture_env(dsn),
        timeout=25,
        check=True,
    )


def check(*, capture: str | None = None) -> None:
    """Use one ephemeral real database for the direct schema comparison."""
    fixture = runpy.run_path(str(HERE / "feature_smoke.py"))
    node = shutil.which("node")
    if node is None:
        raise RuntimeError("Node is required for schema comparison")
    historical = json.loads((ROOT / EXTENSION).read_text())["historicalMigration"]

    # prepare the historical prefix before the real catalog comparison
    def prepare(dsn: str) -> None:
        migrate(dsn, until=historical)

    with fixture["database"](image_tag="postgres:16-bookworm", prepare=prepare) as (
        _,
        dsn,
    ):
        subprocess.run(
            [
                node, "-e", SCHEMA, EXTENSION, QUARANTINE_RECEIPT, NOTICE_RECEIPT,
                RETIREMENT, ADMISSION, QUARANTINE, NOTICE, *([capture] if capture else [])
            ],
            cwd=ROOT,
            env=fixture_env(dsn),
            timeout=60,
            check=True,
        )


if __name__ == "__main__":
    # admit only the known local schema capture command
    if sys.argv[1:] not in (
        [], ["--capture-admission"], ["--capture-quarantine"], ["--capture-ticket-email-notice"]
    ):
        raise SystemExit("expected a known schema capture mode or no arguments")
    check(capture=sys.argv[1] if len(sys.argv) == 2 else None)
