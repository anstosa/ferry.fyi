import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";

import { afterEach, describe, expect, it, vi } from "vitest";

// allow bounded compiler and filesystem scans under parallel CI load
vi.setConfig({ testTimeout: 30_000 });

const repositoryRoot = path.resolve(__dirname, "../..");
const inventoryScript = path.join(
  repositoryRoot,
  "scripts/inventory-backend-effects.mjs"
);
const temporaryDirectories: string[] = [];

// remove every bounded test copy
afterEach(() => {
  temporaryDirectories
    .splice(0)
    .forEach((directory) =>
      fs.rmSync(directory, { force: true, recursive: true })
    );
});

// copy only scanner inputs
const createInventoryRoot = (): string => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "backend-effects-"));
  temporaryDirectories.push(root);
  fs.cpSync(path.join(repositoryRoot, "server"), path.join(root, "server"), {
    recursive: true,
  });
  fs.cpSync(path.join(repositoryRoot, "shared"), path.join(root, "shared"), {
    recursive: true,
  });
  fs.cpSync(
    path.join(repositoryRoot, "tests/fixtures/backend-effects"),
    path.join(root, "tests/fixtures/backend-effects"),
    { recursive: true }
  );
  return root;
};

// run one pure static scan
const runInventory = (root: string, ...arguments_: string[]) =>
  spawnSync(
    process.execPath,
    [inventoryScript, "--root", root, ...arguments_],
    { encoding: "utf8", maxBuffer: 20_000_000 }
  );

describe("backend persistence and effect inventory", () => {
  // prove checked-in reports match source
  it("keeps generated persistence and effect evidence current", () => {
    const result = runInventory(repositoryRoot, "--check", "--json");
    const effects = JSON.parse(
      fs.readFileSync(
        path.join(repositoryRoot, "docs/backend-inventory/effects.json"),
        "utf8"
      )
    );

    expect(result.status, result.stderr).toBe(0);
    expect(JSON.parse(result.stdout)).toMatchObject({
      effectSiteCount: effects.scan.classifiedSites.length,
      migrationCount: 66,
      modelFileCount: 59
    });
    expect(effects.scan.unclassified).toEqual([]);
    expect(effects.sourceReview).toMatchObject({
      changed: [],
      exclusions: [],
      missing: [],
      scope: ["server/**/*.{ts,tsx,mts,cts}", "shared/**/*.{ts,tsx,mts,cts}"],
      stale: [],
      status: "reviewed",
    });
    expect(
      effects.reviewedSourceHashes.map((entry: { path: string }) => entry.path)
    ).toEqual(
      expect.arrayContaining([
        "server/contracts/backendEffects.ts",
        "server/lib/api.ts",
        "shared/contracts/backendOperations.ts",
        "shared/lib/seo.ts",
      ])
    );
  });

  // prove repository location cannot change output
  it("is deterministic and path independent", () => {
    const first = createInventoryRoot();
    const second = createInventoryRoot();

    const firstResult = runInventory(first, "--write", "--json");
    const secondResult = runInventory(second, "--write", "--json");

    expect(firstResult.status, firstResult.stderr).toBe(0);
    expect(secondResult.status, secondResult.stderr).toBe(0);
    // compare each generated artifact byte for byte
    for (const artifact of [
      "effects.json",
      "persistence-effects.md",
      "persistence.json",
      "persistence-current.json",
      "schema-comparison.json",
    ]) {
      expect(
        fs.readFileSync(path.join(first, "docs/backend-inventory", artifact))
      ).toEqual(
        fs.readFileSync(path.join(second, "docs/backend-inventory", artifact))
      );
    }
  }, 15_000);

  // prevent treating the full historical fingerprint as a migration-only result
  it("keeps the P2 schema comparison pending and separates the harness objects", () => {
    const directory = path.join(repositoryRoot, "docs/backend-inventory");
    const inventoryBytes = fs.readFileSync(
      path.join(directory, "persistence.json")
    );
    const schema = JSON.parse(
      fs.readFileSync(path.join(directory, "schema-comparison.json"), "utf8")
    );
    const markdown = fs.readFileSync(
      path.join(directory, "persistence-effects.md"),
      "utf8"
    );
    const { observedBaseline } = JSON.parse(inventoryBytes.toString("utf8"));
    const inventoryHash = crypto
      .createHash("sha256")
      .update(inventoryBytes)
      .digest("hex");

    // keep the persistence bytes tied to the held execution profile
    expect(inventoryHash).toBe(
      "3c66ee4697b5a0c5aa6d25c17798cc9e3b568b0ab8abfa3d784fe7099b309a65"
    );
    expect(schema).toEqual({
      formatVersion: "ferry-fyi-p2-schema-comparison-v1",
      status: "runtime-validation-pending",
      runtimeAuthorized: false,
      historicalP1: {
        fullRelationCount: 207,
        fullSchemaFingerprint: observedBaseline.schemaFingerprint,
        readOnly: true,
        receipt: {
          path: "tests/fixtures/backend-effects/observed-schema.json",
          sha256:
            "550d81d171a9196eb633239dd5a21e77131e1b67041a0373fc63b652f0454abc",
        },
      },
      projection: {
        exactOnly: true,
        payloadSections: ["columns", "constraints", "indexes", "triggers"],
        removeExactlyFromP1: [
          { kind: "table", name: "public.p1_fixture_identity" },
          { kind: "index", name: "public.p1_fixture_identity_pkey" },
        ],
        requiredP1FixtureMetadata: {
          columns: ["marker"],
          constraints: ["p1_fixture_identity_pkey"],
          indexes: ["p1_fixture_identity_pkey"],
          triggers: [],
        },
      },
      freshP2: {
        expectedApplicationRelationCount: 205,
        expectedMigrationCount: 61,
        migrationInputsSha256:
          "97bedb6a51c008cad6691a6af1d84767b7f46e9fdfb06126b7dff7e54055b248",
        fixtureMetadata: "forbidden",
        postgresMajor: 16,
      },
      comparison: "exact-canonical-application-payload-equality",
      comparisonPolicy: {
        fingerprintAlgorithm:
          "sorted public columns, constraints, indexes, and non-internal triggers encoded as canonical JSON then SHA-256",
        path: ".omx/performance/backend/rust-rewrite-20261113/p2/runtime/runtime-validation-plan.json",
        jsonPointer: "/database/schema",
        stableJsonSha256:
          "45ba07fe688915b7a664be8a7aefdd5eb1e23fdf4ac4df1dadfafd05ae8f3cee",
      },
      runtimeCheckOrder: [
        "read-only-verify-full-p1-fingerprint-and-count",
        "verify-and-remove-exact-p1-fixture-metadata",
        "require-fresh-p2-count-and-no-fixture-metadata",
        "compare-exact-canonical-application-payloads",
      ],
      persistenceInventory: {
        path: "docs/backend-inventory/persistence.json",
        sha256: inventoryHash,
      },
    });
    expect(markdown).toContain("205 application relations");
    expect(markdown).toContain(
      "Do not compare a fresh schema to the full P1 fingerprint"
    );
    expect(markdown).not.toContain("compare the full schema fingerprint;");
  });

  // keep each observed extension separate from the historical receipt
  it("records the notification and mail extensions in the current persistence report", () => {
    const report = JSON.parse(
      fs.readFileSync(
        path.join(repositoryRoot, "docs/backend-inventory/persistence-current.json"),
        "utf8"
      )
    );
    expect(report.observedBaseline.migrationCount).toBe(61);
    expect(report.migrations.count).toBe(66);
    expect(report.observedNotificationExtension).toMatchObject({
      relationCount: 243,
      migrationCount: 62,
      addedTables: expect.arrayContaining([
        "NotificationInstallations",
        "NotificationRegistrationChallenges",
        "NotificationCurrentTrips"
      ])
    });
    expect(report.migrations.migrations.at(-5)).toMatchObject(
      report.observedNotificationExtension.migration
    );
    expect(report.observedNotificationExtension.retirement).toMatchObject({
      migrationCount: 63,
      relationCount: 244
    });
    expect(report.migrations.migrations.at(-4)).toMatchObject(
      report.observedNotificationExtension.retirement.migration
    );
    expect(report.observedNotificationExtension.admission).toMatchObject({
      migrationCount: 64,
      relationCount: 247,
      changes: {
        constraints: expect.arrayContaining([
          expect.objectContaining({ conname: "notification_challenge_disposition" }),
          expect.objectContaining({ definition: expect.stringContaining("'not_submitted'") })
        ]),
        indexes: expect.arrayContaining([
          expect.objectContaining({ indexname: "notification_trip_source_evidence_expiry" })
        ])
      }
    });
    expect(report.migrations.migrations.at(-3)).toMatchObject(
      report.observedNotificationExtension.admission.migration
    );
    expect(report.observedNotificationExtension.quarantine).toMatchObject({
      migrationCount: 65,
      relationCount: 247,
      schemaFingerprint: "a88cc90def3b1fc9960f1897f1a32a640fb2fa98d8a961cbf80d897964d7df10",
      column: {
        table_name: "NotificationInstallations",
        column_name: "targetRejectedAt",
        data_type: "timestamp with time zone",
        is_nullable: "YES",
        column_default: null
      }
    });
    expect(report.migrations.migrations.at(-2)).toMatchObject(
      report.observedNotificationExtension.quarantine.migration
    );
    expect(report.observedTicketEmailNoticeExtension).toMatchObject({
      migrationCount: 66,
      relationCount: 247,
      column: {
        table_name: "ticket_email_inbox",
        column_name: "notice_pending_sources",
        data_type: "ARRAY",
        udt_name: "_int8",
        is_nullable: "YES",
        column_default: null
      },
      constraint: { conname: "ticket_email_notice_sources_bound" },
      trigger: { trigger_name: "ticket_email_notice_provenance_erase" }
    });
    expect(report.migrations.migrations.at(-1)).toMatchObject(
      report.observedTicketEmailNoticeExtension.migration
    );
  });

  // require the comparison policy alongside the existing reports
  it("rejects a missing schema comparison report in check mode", () => {
    const root = createInventoryRoot();
    const write = runInventory(root, "--write");
    expect(write.status, write.stderr).toBe(0);
    const report = path.join(
      root,
      "docs/backend-inventory/schema-comparison.json"
    );
    fs.unlinkSync(report);

    const check = runInventory(root, "--check");
    expect(check.status, check.stderr).toBe(1);
    expect(check.stderr).toContain(
      "Generated artifact is stale: docs/backend-inventory/schema-comparison.json"
    );
  });

  // prove new side effects require semantic review
  it("rejects aliased provider, database, filesystem, and process sites before writing", () => {
    const root = createInventoryRoot();
    const fixtureDirectory = path.join(root, "server/inventoryMutation");
    fs.mkdirSync(fixtureDirectory, { recursive: true });
    fs.writeFileSync(
      path.join(fixtureDirectory, "unreviewed.ts"),
      `import { spawn as launch, spawnSync as launchSync } from "node:child_process";
	import { promises as promisedFilesystem } from "node:fs";
	import { open as obtainHandle, writeFile as persist } from "node:fs/promises";
	import { request as transmit } from "node:https";
	import runtimeProcess from "node:process";
	import * as filesystem from "node:fs";
	import * as httpsTransport from "node:https";
import { UserSettings } from "../models/UserSettings";
	const { renameSync: movePersisted } = filesystem;
	const { appendFileSync: appendPersisted } = require("node:fs");
	const send = fetch;
	const terminate = process.kill;

export async function runUnreviewedEffects(): Promise<void> {
	  await send("https://example.invalid/provider");
	  transmit("https://example.invalid/provider");
	  httpsTransport.request("https://example.invalid/provider");
  await UserSettings.update({});
	  await persist("/tmp/inventory-mutation", "blocked");
	  await promisedFilesystem.copyFile(
	    "/tmp/inventory-mutation",
	    "/tmp/inventory-copy"
	  );
	  const handle = await obtainHandle("/tmp/inventory-mutation", "r+");
	  await handle.writeFile("blocked");
	  await handle.close();
	  movePersisted("/tmp/inventory-mutation", "/tmp/inventory-moved");
	  appendPersisted("/tmp/inventory-moved", "blocked");
	  launch("blocked-process");
	  launchSync("blocked-process-sync");
	  terminate(process.pid, "SIGTERM");
	  process.exitCode = 1;
	  globalThis.process.exitCode = 1;
	  runtimeProcess.exit(1);
}
`
    );

    const discovery = runInventory(root, "--discover-effects");
    const result = runInventory(root, "--write");
    const discoveredDetails = JSON.parse(discovery.stdout)
      .filter(
        (site: { path: string }) =>
          site.path === "server/inventoryMutation/unreviewed.ts"
      )
      .map((site: { detail: string }) => site.detail);

    expect(discovery.status, discovery.stderr).toBe(0);
    expect(discoveredDetails).toEqual(
      expect.arrayContaining([
        "appendPersisted",
        "handle.close",
        "handle.writeFile",
        "launch",
        "launchSync",
        "movePersisted",
        "persist",
        "promisedFilesystem.copyFile",
        "send",
        "terminate",
        "transmit",
        "httpsTransport.request",
        "process.exitCode",
        "globalThis.process.exitCode",
        "runtimeProcess.exit",
      ])
    );
    expect(result.status).toBe(1);
    expect(result.stderr).toContain(
      "server/inventoryMutation/unreviewed.ts#runUnreviewedEffects#external-fetch"
    );
    expect(result.stderr).toContain(
      "server/inventoryMutation/unreviewed.ts#runUnreviewedEffects#db-write"
    );
    expect(result.stderr).toContain(
      "server/inventoryMutation/unreviewed.ts#runUnreviewedEffects#filesystem"
    );
    expect(result.stderr).toContain(
      "server/inventoryMutation/unreviewed.ts#runUnreviewedEffects#process"
    );
    expect(result.stderr).toContain(
      "server/inventoryMutation/unreviewed.ts#runUnreviewedEffects#process-termination"
    );
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // prove request lifecycle discovery distinguishes lexical receiver origins
  it("reports native request writes and closes without hiding shadowed database writes", () => {
    const root = createInventoryRoot();
    const file = "server/inventoryMutation/transportLifecycle.ts";
    fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
    fs.writeFileSync(
      path.join(root, file),
      `import { request as open } from "node:https";
type Receiver = { end(): void; destroy(): void };

export function launch(outgoing: Receiver) {
  outgoing.end();
  outgoing.destroy();
  {
    const outgoing = open("https://example.invalid");
    outgoing.end("fixture");
    outgoing.destroy();
  }
}

export function other(open: () => Receiver) {
  const outgoing = open();
  outgoing.end();
  outgoing.destroy();
}`
    );

    const discovery = runInventory(root, "--discover-effects");
    expect(discovery.status, discovery.stderr).toBe(0);
    const discovered = JSON.parse(discovery.stdout) as {
      path: string;
      kind: string;
      symbol: string;
      detail: string;
    }[];
    const sites = discovered.filter(
      (site: { path: string }) => site.path === file
    );
    expect(sites).toContainEqual(expect.objectContaining({
      kind: "external-fetch", symbol: "launch", detail: "open"
    }));
    expect(sites.filter(({ detail }) => detail.startsWith("outgoing."))
      .map(({ kind, symbol, detail }) => [kind, symbol, detail])
    ).toEqual([
        ["db-write", "launch", "outgoing.destroy"],
        ["transport-write", "launch", "outgoing.end"],
        ["transport-close", "launch", "outgoing.destroy"],
        ["db-write", "other", "outgoing.destroy"]
      ]);
    const result = runInventory(root, "--write");
    expect(result.status, result.stderr).toBe(1);
    expect(result.stderr).toContain(`${file}#launch#transport-write`);
    expect(result.stderr).toContain(`${file}#launch#transport-close`);
    expect(result.stderr).toContain(`${file}#other#db-write`);
  });

  // prove unsupported transport escapes require explicit review
  it("rejects an outbound transport that escapes its source scope", () => {
    const root = createInventoryRoot();
    const fixtureDirectory = path.join(root, "server/inventoryMutation");
    fs.mkdirSync(fixtureDirectory, { recursive: true });
    fs.writeFileSync(
      path.join(fixtureDirectory, "transportEscape.ts"),
      `export function exposeTransport(): typeof fetch {
  return fetch;
}
`
    );

    const result = runInventory(root, "--write");

    expect(result.status).toBe(1);
    expect(result.stderr).toContain(
      "server/inventoryMutation/transportEscape.ts#exposeTransport#transport-escape"
    );
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // prove effect-free server and shared sources remain review-visible
  it("rejects new effect-free backend and shared source files before writing", () => {
    const root = createInventoryRoot();
    const existingPurePath = path.join(root, "server/lib/api.ts");
    fs.appendFileSync(existingPurePath, "\n// unreviewed pure helper change\n");
    fs.writeFileSync(
      path.join(root, "server/newPureHelper.ts"),
      "export const pureBackendValue = 1;\n"
    );
    fs.writeFileSync(
      path.join(root, "shared/newPureHelper.ts"),
      "export const pureSharedValue = 1;\n"
    );

    const result = runInventory(root, "--write");

    expect(result.status).toBe(1);
    expect(result.stderr).toContain("changed:server/lib/api.ts");
    expect(result.stderr).toContain("missing:server/newPureHelper.ts");
    expect(result.stderr).toContain("missing:shared/newPureHelper.ts");
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // prove an extensionless linked directory cannot hide runtime source membership
  it("rejects an extensionless backend directory symlink", () => {
    const root = createInventoryRoot();
    const outside = path.join(root, "outside-source");
    fs.mkdirSync(outside);
    fs.writeFileSync(
      path.join(outside, "hidden.ts"),
      "export const hiddenRuntimeSource = true;\n"
    );
    fs.symlinkSync(
      path.relative(path.join(root, "server"), outside),
      path.join(root, "server/runtime-alias"),
      "dir"
    );

    const result = runInventory(root, "--write");

    expect(result.status).toBe(1);
    expect(result.stderr).toContain(
      "Unsupported backend inventory symlink: server/runtime-alias"
    );
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // prove a linked shared root cannot substitute a separately located source tree
  it("rejects a symlinked shared source root", () => {
    const root = createInventoryRoot();
    const shared = path.join(root, "shared");
    const outside = path.join(root, "shared-real");
    fs.renameSync(shared, outside);
    fs.symlinkSync(path.basename(outside), shared, "dir");

    const result = runInventory(root, "--write");

    expect(result.status).toBe(1);
    expect(result.stderr).toContain(
      "Unsupported backend inventory symlink: shared"
    );
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // prove explicit semantic authorities cannot be read through identical links
  it.each([
    "server/contracts/backendEffects.ts",
    "shared/contracts/backendOperations.ts",
  ])("rejects a linked semantic authority at %s", (relativeSource) => {
    const root = createInventoryRoot();
    const source = path.join(root, relativeSource);
    const outside = path.join(root, `${path.basename(source)}.fixture`);
    fs.renameSync(source, outside);
    fs.symlinkSync(path.relative(path.dirname(source), outside), source);

    const result = runInventory(root, "--write");

    expect(result.status).toBe(1);
    expect(result.stderr).toContain(
      `Unsupported backend inventory symlink: ${relativeSource}`
    );
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // prove a dangling extensionless link is visible even without readable bytes
  it("rejects a dangling extensionless backend link", () => {
    const root = createInventoryRoot();
    fs.symlinkSync(
      "missing-runtime-source",
      path.join(root, "server/dangling-runtime-source")
    );

    const result = runInventory(root, "--write");

    expect(result.status).toBe(1);
    expect(result.stderr).toContain(
      "Unsupported backend inventory symlink: server/dangling-runtime-source"
    );
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // prove matched and extensionless special files are rejected without opening them
  it.each(["blocked-source.ts", "blocked-source"])(
    "rejects the backend fifo %s before reading it",
    (sourceName) => {
      const root = createInventoryRoot();
      const fifo = path.join(root, "server", sourceName);
      const creation = spawnSync("/usr/bin/mkfifo", [fifo], {
        encoding: "utf8",
      });
      expect(creation.status, creation.stderr).toBe(0);

      const result = runInventory(root, "--write");

      expect(result.status).toBe(1);
      expect(result.stderr).toContain(
        `Unsupported backend inventory non-regular source: server/${sourceName}`
      );
      expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
        false
      );
    }
  );

  // prove normal writes cannot approve changed fencing predicates
  it("rejects a changed fencing predicate before updating artifacts", () => {
    const root = createInventoryRoot();
    const firstResult = runInventory(root, "--write");
    const reportPath = path.join(root, "docs/backend-inventory/effects.json");
    const firstReport = fs.readFileSync(reportPath, "utf8");
    const supporterPath = path.join(root, "server/lib/supporter.ts");
    const supporterSource = fs.readFileSync(supporterPath, "utf8");
    const reviewedHashes = JSON.parse(
      fs.readFileSync(
        path.join(
          root,
          "tests/fixtures/backend-effects/reviewed-source-hashes.json"
        ),
        "utf8"
      )
    );
    const reviewedHash = reviewedHashes.sourceHashes.find(
      (entry: { path: string }) => entry.path === "server/lib/supporter.ts"
    )?.hash;

    expect(firstResult.status, firstResult.stderr).toBe(0);
    expect(supporterSource).toContain("work.claimedGeneration !== generation");
    fs.writeFileSync(
      supporterPath,
      supporterSource.replace(
        "work.claimedGeneration !== generation",
        "work.claimedGeneration === generation"
      )
    );
    const secondResult = runInventory(root, "--write");
    const changedHash = crypto
      .createHash("sha256")
      .update(fs.readFileSync(supporterPath))
      .digest("hex");

    expect(changedHash).not.toBe(reviewedHash);
    expect(secondResult.status).toBe(1);
    expect(secondResult.stderr).toContain("changed:server/lib/supporter.ts");
    expect(fs.readFileSync(reportPath, "utf8")).toBe(firstReport);
  });

  // prove an existing symbol binding cannot absorb another sink
  it("rejects a new sink inside an already reviewed symbol", () => {
    const root = createInventoryRoot();
    const supporterPath = path.join(root, "server/lib/supporter.ts");
    const supporterSource = fs.readFileSync(supporterPath, "utf8");
    const insertion =
      "    const customer = await findLockedCustomer(subject, transaction);";

    expect(supporterSource).toContain(insertion);
    fs.writeFileSync(
      supporterPath,
      supporterSource.replace(
        insertion,
        `    await SupporterCustomer.update(
      { adsEnabled: false },
      { transaction, where: { subject } }
    );
${insertion}`
      )
    );
    const discovery = runInventory(root, "--discover-effects");
    const result = runInventory(root, "--write");
    const addedSite = JSON.parse(discovery.stdout).find(
      (site: { detail: string; symbol: string }) =>
        site.detail === "SupporterCustomer.update" &&
        site.symbol === "setSupporterAdsEnabled > transaction callback"
    );

    expect(discovery.status, discovery.stderr).toBe(0);
    expect(addedSite).toBeDefined();
    expect(result.status).toBe(1);
    expect(result.stderr).toContain("changed:server/lib/supporter.ts");
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // prevent a static write from replacing historical runtime authority
  it("refuses to publish a replacement for the accepted P1 schema receipt", () => {
    const root = createInventoryRoot();
    const receiptPath = path.join(
      root,
      "tests/fixtures/backend-effects/observed-schema.json"
    );
    const accepted = fs.readFileSync(receiptPath, "utf8");
    const replacement = accepted.replace(
      /"schemaFingerprint": "[a-f0-9]{64}"/u,
      `"schemaFingerprint": "${"0".repeat(64)}"`
    );
    expect(replacement).not.toBe(accepted);
    fs.writeFileSync(receiptPath, replacement);

    const result = runInventory(root, "--write");

    expect(result.status, result.stderr).toBe(1);
    expect(result.stderr).toContain("P1 observed schema receipt hash mismatch");
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // keep the historical schema tied to migration membership and exact bytes
  it.each(["changed", "added", "added as CommonJS", "changed notification extension", "changed quarantine migration"])(
    "refuses to publish when a migration is %s outside the accepted P1 inputs",
    (change) => {
      const root = createInventoryRoot();
      const directory = path.join(root, "server/migrations");
      // mutate only a disposable source copy without loading a migration
      if (change.startsWith("changed")) {
        const files = {
          changed: "20190627021500-create-crossing.js",
          "changed notification extension": "20261228000100-create-notification-devices-and-trips.js",
          "changed quarantine migration": "20261228000400-quarantine-rejected-notification-targets.js"
        };
        const file = files[change as keyof typeof files];
        fs.appendFileSync(
          path.join(directory, file),
          "\n// fixture source change\n"
        );
      } else {
        const extension = change === "added" ? "js" : "cjs";
        fs.writeFileSync(
          path.join(directory, `20990101000000-inventory-fixture.${extension}`),
          "module.exports = { async up() {}, async down() {} };\n"
        );
      }

      const result = runInventory(root, "--write");

      expect(result.status, result.stderr).toBe(1);
      expect(result.stderr).toContain(
        "P1 observed schema migration inputs mismatch"
      );
      expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
        false
      );
    }
  );

  // identical bytes behind a symlink do not preserve the reviewed module input
  it("refuses a non-regular candidate even when its target bytes are unchanged", () => {
    const root = createInventoryRoot();
    const candidate = path.join(
      root,
      "server/migrations/20190627021500-create-crossing.js"
    );
    const target = `${candidate}.fixture`;
    fs.renameSync(candidate, target);
    fs.symlinkSync(path.basename(target), candidate);

    const result = runInventory(root, "--write");

    expect(result.status, result.stderr).toBe(1);
    expect(result.stderr).toContain("non-regular migration");
    expect(fs.existsSync(path.join(root, "docs/backend-inventory"))).toBe(
      false
    );
  });

  // prove runtime observations remain distinct from source calls
  it("preserves the sanitized P1 schema evidence without runtime dependencies", () => {
    const observed = JSON.parse(
      fs.readFileSync(
        path.join(
          repositoryRoot,
          "tests/fixtures/backend-effects/observed-schema.json"
        ),
        "utf8"
      )
    );
    const persistence = JSON.parse(
      fs.readFileSync(
        path.join(repositoryRoot, "docs/backend-inventory/persistence.json"),
        "utf8"
      )
    );

    expect(observed).toMatchObject({
      migrationCount: 61,
      postgresMajor: 16,
      publicRelationCount: 207,
      schemaFingerprint:
        "f6662036b816ac519e5b4731bbcf139e47ef1ad896f4b26d42a1d659a84c1d69",
    });
    expect(persistence.migrations.createTableCallCount).toBe(49);
    expect(
      persistence.migrations.migrations.reduce(
        (count: number, migration: { rawSql: unknown[] }) =>
          count + migration.rawSql.length,
        0
      )
    ).toBe(37);
    expect(
      persistence.migrations.migrations.filter(
        (migration: { transactions: unknown[] }) =>
          migration.transactions.length > 0
      )
    ).toHaveLength(21);
    expect(
      persistence.migrations.migrations.reduce(
        (count: number, migration: { indexes: unknown[] }) =>
          count + migration.indexes.length,
        0
      )
    ).toBe(53);
    expect(persistence.sourceDataTypes).toEqual([
      "ARRAY",
      "BIGINT",
      "BLOB",
      "BOOLEAN",
      "DATE",
      "DATEONLY",
      "DOUBLE",
      "FLOAT",
      "INTEGER",
      "JSON",
      "JSONB",
      "SMALLINT",
      "STRING",
      "TEXT",
      "UUID",
      "UUIDV4",
    ]);
    expect(persistence.customTypes).toMatchObject({
      discovered: [],
      status: "none-found",
    });
    expect(persistence.observedBaseline.relationCount).toBe(207);
    expect(persistence.queryPlans).toEqual({
      fixtures: [],
      runtimeValidation:
        "pending root-authorized disposable PostgreSQL 16 capsule",
      status: "absent",
    });
  });
});
