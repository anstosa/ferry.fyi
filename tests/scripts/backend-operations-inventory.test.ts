import { execFileSync } from "node:child_process";
import {
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, describe, expect, test } from "vitest";

import {
  buildInventory,
  discoverAsyncInitiators,
  discoverExpressRegistrations,
  discoverRouteDeclarations,
  discoverScheduledInvocations,
  discoverSemanticSourceEvidence,
  hashCanonical,
  readEffectPolicyProjection,
} from "../../scripts/inventory-backend-operations.mjs";

const repositoryRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const temporaryRoots: string[] = [];

interface CoverageRow {
  currentImplementation: { source: string };
  currentOwner: string;
  currentTsEvidence: string[];
  currentNodeCases: {
    file: string;
    titles: string[];
    sourceSha256: string;
    behavior: string;
  }[];
  differentialFixture: { status: string };
  id: string;
  plannedRustTest: { status: string };
  targetOwner: string;
  targetRustImplementationPath: string;
}

// create one disposable source root
const temporaryRoot = (): string => {
  const root = mkdtempSync(path.join(tmpdir(), "backend-operations-"));
  temporaryRoots.push(root);
  return root;
};

// copy only static inventory inputs into one disposable root
const copiedInventoryRoot = (): string => {
  const root = temporaryRoot();
  // retain the package launchers used by scoped startup inventory
  cpSync(
    path.join(repositoryRoot, "package.json"),
    path.join(root, "package.json")
  );
  // copy only the portable review for pre-test semantic rejection
  mkdirSync(path.join(root, "tests/fixtures/backend-operations"), {
    recursive: true,
  });
  cpSync(
    path.join(
      repositoryRoot,
      "tests/fixtures/backend-operations/node-case-reviews.json"
    ),
    path.join(root, "tests/fixtures/backend-operations/node-case-reviews.json")
  );
  cpSync(path.join(repositoryRoot, "server"), path.join(root, "server"), {
    recursive: true,
  });
  mkdirSync(path.join(root, "shared/contracts"), { recursive: true });
  mkdirSync(path.join(root, "shared/lib"), { recursive: true });
  // copy the shared parsers and request types used by private device operations
  cpSync(
    path.join(repositoryRoot, "shared/contracts/notifications.ts"),
    path.join(root, "shared/contracts/notifications.ts")
  );
  cpSync(
    path.join(repositoryRoot, "shared/lib/notificationContracts.ts"),
    path.join(root, "shared/lib/notificationContracts.ts")
  );
  cpSync(
    path.join(repositoryRoot, "shared/contracts/publicApiOperations.ts"),
    path.join(root, "shared/contracts/publicApiOperations.ts")
  );
  cpSync(
    path.join(repositoryRoot, "shared/lib/ssrRoutes.ts"),
    path.join(root, "shared/lib/ssrRoutes.ts")
  );
  return root;
};

// clean every disposable source root
afterEach(() => {
  // remove test-only source trees
  for (const root of temporaryRoots.splice(0)) {
    rmSync(root, { force: true, recursive: true });
  }
});

describe("backend operations inventory command", () => {
  // verify checked-in artifacts from source
  test("matches the portable golden without reading ignored OMX artifacts", () => {
    const expected = JSON.parse(
      readFileSync(
        path.join(
          repositoryRoot,
          "tests/fixtures/backend-operations/inventory.json"
        ),
        "utf8"
      )
    );
    const source = readFileSync(
      path.join(repositoryRoot, "scripts/inventory-backend-operations.mjs"),
      "utf8"
    );

    expect(buildInventory(repositoryRoot)).toEqual(expected);
    expect(source).not.toContain(".omx/");
    expect(() =>
      execFileSync(
        process.execPath,
        ["scripts/inventory-backend-operations.mjs"],
        { cwd: repositoryRoot, stdio: "pipe" }
      )
    ).not.toThrow();
  }, 20_000);

  // run the canonical boot source witness without importing the application
  test("matches primary job inventory to 32 actual boot-source profiles", () => {
    // resolve the compiler for a read-only linked dependency tree
    const typescriptRoot = realpathSync(
      path.join(repositoryRoot, "node_modules/typescript")
    );
    expect(() =>
      execFileSync(
        process.execPath,
        [
          "--permission",
          "--allow-fs-read=package.json",
          "--allow-fs-read=node_modules",
          `--allow-fs-read=${typescriptRoot}`,
          "--allow-fs-read=server",
          "--allow-fs-read=shared/contracts/backendOperations.ts",
          "--allow-fs-read=tests/scripts/backend-job-eligibility.check.mjs",
          "tests/scripts/backend-job-eligibility.check.mjs",
        ],
        {
          cwd: repositoryRoot,
          env: {
            PATH: "/usr/bin:/bin",
            LC_ALL: "C",
            NODE_DISABLE_COMPILE_CACHE: "1",
          },
          stdio: "pipe",
          timeout: 15_000,
        }
      )
    ).not.toThrow();
  }, 20_000);

  // reject telemetry wrappers that differ from the reviewed validation-only change
  test("pins the exact telemetry-off package projection", () => {
    const root = copiedInventoryRoot();
    const packagePath = path.join(root, "package.json");
    const source = readFileSync(packagePath, "utf8");
    writeFileSync(
      packagePath,
      source.replace(
        "node scripts/run-telemetry-off.mjs -- yarn test:e2e:ssr:artifacts",
        "node scripts/run-telemetry-off.mjs -- yarn test:e2e:ssr:changed"
      )
    );
    expect(() => buildInventory(root)).toThrow(
      "job eligibility evidence drift: package.json"
    );
  });

  // reject dependency changes beyond the reviewed push version
  test("pins the approved native push dependency", () => {
    const root = copiedInventoryRoot();
    const packagePath = path.join(root, "package.json");
    const source = readFileSync(packagePath, "utf8");
    const changed = source.replace(
      '"@capacitor/push-notifications": "8.1.4"',
      '"@capacitor/push-notifications": "8.1.5"'
    );
    expect(changed).not.toBe(source);
    writeFileSync(packagePath, changed);
    expect(() => buildInventory(root)).toThrow(
      "job eligibility evidence drift: package.json"
    );
  });

  // require one honest migration row for every public, http, and job operation
  test("gates the complete keyed operation coverage companion", () => {
    const inventory = buildInventory(repositoryRoot);
    const coverage = JSON.parse(
      readFileSync(
        path.join(
          repositoryRoot,
          "docs/backend-inventory/operation-coverage.json"
        ),
        "utf8"
      )
    );
    const expectedIds = new Set([
      ...inventory.publicApiEffectReferences.map(
        ({ operationId }: { operationId: string }) => operationId
      ),
      ...inventory.httpOperations.map(({ id }: { id: string }) => id),
      ...inventory.routeGuards.map(({ id }: { id: string }) => id),
      ...inventory.jobDefinitions.map(({ id }: { id: string }) => id),
    ]);

    expect(new Set(Object.keys(coverage.operations))).toEqual(expectedIds);
    expect(coverage.manifestVersion).toBe(inventory.manifestVersion);
    expect(coverage.coverageHash).toBe(hashCanonical(coverage.operations));
    expect(coverage.coverageHash).toBe(
      inventory.operationCoverageReceipt.sha256
    );
    expect(coverage.operations.getCameraFrames.inputDescriptor).toMatchObject({
      effectiveMethods: ["GET", "HEAD"],
      implicitHead: true,
    });
    expect(coverage.operations.quoteFare.inputDescriptor).toMatchObject({
      effectiveMethods: ["POST"],
      implicitHead: false,
    });
    // validate every migration row without claiming planned work exists
    for (const [operationId, row] of Object.entries(
      coverage.operations as Record<string, CoverageRow>
    )) {
      expect(row.id).toBe(operationId);
      expect(row.currentOwner).toBe("ferry-fyi-node-backend");
      expect(row.targetOwner).toBe("ferry-fyi-rust-backend");
      expect(row.currentImplementation.source).toBeTruthy();
      expect(row.currentTsEvidence.length).toBeGreaterThan(0);
      expect(row).not.toHaveProperty("currentTsTests");
      expect(row.currentNodeCases.length).toBeGreaterThan(0);
      // require literal source identity metadata without claiming execution
      for (const reference of row.currentNodeCases) {
        expect(reference.file).toMatch(/^tests\/server\//u);
        expect(reference.titles.length).toBeGreaterThan(0);
        expect(reference.sourceSha256).toMatch(/^[a-f0-9]{64}$/u);
        expect(reference.behavior.trim()).not.toBe("");
      }
      expect(row.targetRustImplementationPath).toMatch(
        /^rust\/backend\/src\/(?:http|jobs)\//u
      );
      expect(row.plannedRustTest.status).toBe("planned-not-implemented");
      expect(row.differentialFixture.status).toBe("planned-not-implemented");
      expect(JSON.stringify(row)).not.toContain("untyped Express");
      expect(JSON.stringify(row)).not.toContain("route-specific express");
    }
  });

  // fail on an unclassified route-bearing source
  test("rejects a newly discovered route source", () => {
    const root = temporaryRoot();
    mkdirSync(path.join(root, "server"), { recursive: true });
    writeFileSync(
      path.join(root, "server/newRoute.ts"),
      'import { Router } from "express"; const router = Router(); router.get("/new", handler);\n'
    );

    expect(() => discoverRouteDeclarations(root)).toThrow(
      "unclassified route source"
    );
  });

  // fail on a new operation hidden inside an already reviewed source profile
  test("rejects a new route under an existing effect profile", () => {
    const root = copiedInventoryRoot();
    const contentPath = path.join(
      root,
      "server/controllers/api/admin/content.ts"
    );
    writeFileSync(
      contentPath,
      `${readFileSync(contentPath, "utf8")}\nadminContentRouter.get("/unreviewed", (_request, response) => response.send({ ok: true }));\n`
    );

    expect(() => buildInventory(root)).toThrow("unreviewed effect operation");
  });

  // fail on a path expression without an explicit expansion
  test("rejects a newly dynamic route declaration", () => {
    const root = temporaryRoot();
    const directory = path.join(root, "server/controllers/api");
    mkdirSync(directory, { recursive: true });
    writeFileSync(
      path.join(directory, "ads.ts"),
      'import { Router } from "express"; const adsRouter = Router(); const path = getPath(); adsRouter.get(path, handler);\n'
    );

    expect(() => discoverRouteDeclarations(root)).toThrow(
      "unclassified route path"
    );
  });

  // fail on a new scheduler callback label
  test("rejects an unclassified scheduler callback", () => {
    const root = temporaryRoot();
    mkdirSync(path.join(root, "server"), { recursive: true });
    writeFileSync(
      path.join(root, "server/server.ts"),
      'function startScheduler() { scheduleJob({ second: 1 }, safeScheduledTask("new job", task)); }\n'
    );

    expect(() => discoverScheduledInvocations(root)).toThrow(
      "unclassified scheduler label: new job"
    );
  });

  // discover new deferred work across every server source
  test("discovers a newly added asynchronous initiator source", () => {
    const root = temporaryRoot();
    mkdirSync(path.join(root, "server/new"), { recursive: true });
    writeFileSync(
      path.join(root, "server/new/deferred.ts"),
      "export const defer = () => setImmediate(runWork);\n"
    );

    expect(discoverAsyncInitiators(root)).toEqual([
      {
        callee: "setImmediate",
        functionName: "defer",
        line: 1,
        source: "server/new/deferred.ts",
      },
    ]);
  });

  // discover application, alias, method, mount, chain, and extension variants
  test("discovers every supported Express registration shape", () => {
    const root = temporaryRoot();
    mkdirSync(path.join(root, "server"), { recursive: true });
    writeFileSync(
      path.join(root, "server/routes.mts"),
      [
        'import express, { Router as MakeRouter } from "express";',
        "const app = express();",
        "const router = MakeRouter();",
        "const alias = router;",
        "app.use(appMiddleware);",
        'app.get("/app", appHandler);',
        'alias.all("/all", allHandler);',
        'alias.options("/options", optionsHandler);',
        'alias.use("/mounted", childRouter);',
        'alias.route("/chain").get(getHandler).post(postHandler);',
      ].join("\n")
    );
    writeFileSync(
      path.join(root, "server/extra.cts"),
      'import { Router } from "express"; const router = Router(); router.put("/cts", handler);\n'
    );

    const registrations = discoverExpressRegistrations(root);
    expect(
      registrations.map(({ chained, method, paths, receiverKind, source }) => ({
        chained,
        method,
        paths,
        receiverKind,
        source,
      }))
    ).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          method: "GET",
          paths: ["/app"],
          receiverKind: "application",
        }),
        expect.objectContaining({
          method: "USE",
          paths: [null],
          receiverKind: "application",
        }),
        expect.objectContaining({ method: "ALL", paths: ["/all"] }),
        expect.objectContaining({ method: "OPTIONS", paths: ["/options"] }),
        expect.objectContaining({ method: "USE", paths: ["/mounted"] }),
        expect.objectContaining({
          chained: true,
          method: "GET",
          paths: ["/chain"],
        }),
        expect.objectContaining({
          chained: true,
          method: "POST",
          paths: ["/chain"],
        }),
        expect.objectContaining({
          method: "PUT",
          paths: ["/cts"],
          source: "server/extra.cts",
        }),
      ])
    );
  });

  // reject unsupported registration-like receiver shapes
  test("rejects unsupported Express registration shapes", () => {
    const root = temporaryRoot();
    mkdirSync(path.join(root, "server"), { recursive: true });
    writeFileSync(
      path.join(root, "server/routes.ts"),
      'import { Router } from "express"; const router = Router(); router[method]("/computed", handler);\n'
    );
    expect(() => discoverExpressRegistrations(root)).toThrow(
      "unsupported computed express receiver method"
    );

    writeFileSync(
      path.join(root, "server/routes.ts"),
      'import { Router } from "express"; const router = Router(); router.websocket("/socket", handler);\n'
    );
    expect(() => discoverExpressRegistrations(root)).toThrow(
      "unsupported express receiver method"
    );
  });

  // reject aliases before they can hide runtime-resolvable TypeScript sources
  test.each(["directory", "file", "dangling"])(
    "rejects a linked server %s during semantic and route discovery",
    (kind) => {
      const root = copiedInventoryRoot();
      const target = path.join(root, "outside");
      const alias = kind === "file" ? "server/alias.mts" : "server/alias";
      // prepare the exact target shape without copying other input trees
      if (kind === "directory") {
        mkdirSync(target);
        writeFileSync(
          path.join(target, "routes.ts"),
          "export const hidden = 1;"
        );
      } else if (kind === "file") {
        writeFileSync(target, "export const hidden = 1;");
      }
      symlinkSync(target, path.join(root, alias));

      const expected = `unsupported backend inventory source path: ${alias}`;
      expect(() => discoverSemanticSourceEvidence(root)).toThrow(expected);
      expect(() => discoverExpressRegistrations(root)).toThrow(expected);
    }
  );

  // reject a linked source root even when every target byte is unchanged
  test("does not follow a server root alias", () => {
    const root = copiedInventoryRoot();
    const server = path.join(root, "server");
    const realServer = path.join(root, "server-real");
    renameSync(server, realServer);
    symlinkSync(realServer, server, "dir");

    expect(() => discoverSemanticSourceEvidence(root)).toThrow(
      "unsupported backend inventory source path: server"
    );
  });

  // reject either a linked shared authority or a linked ancestor before reads
  test.each(["shared/lib", "shared/lib/ssrRoutes.ts"])(
    "does not follow shared authority path %s",
    (alias) => {
      const root = copiedInventoryRoot();
      const source = path.join(root, alias);
      const target = `${source}.fixture`;
      renameSync(source, target);
      symlinkSync(target, source, alias.endsWith(".ts") ? "file" : "dir");

      const expected = `unsupported backend inventory source path: ${alias}`;
      expect(() => buildInventory(root)).toThrow(expected);
      expect(() => discoverSemanticSourceEvidence(root)).toThrow(expected);
    }
  );

  // refuse special inputs without opening or blocking on their contents
  test.skipIf(process.platform === "win32")(
    "rejects a named pipe at a server TypeScript path",
    () => {
      const root = copiedInventoryRoot();
      execFileSync("mkfifo", [path.join(root, "server/not-readable.cts")], {
        timeout: 1_000,
      });

      expect(() => discoverSemanticSourceEvidence(root)).toThrow(
        "unsupported backend inventory source path: server/not-readable.cts"
      );
    }
  );

  // keep the explicitly excluded reverse-join ledger behind the same guard
  test("does not read a linked effect policy projection", () => {
    const root = copiedInventoryRoot();
    const ledger = path.join(root, "server/contracts/backendEffects.ts");
    renameSync(ledger, `${ledger}.fixture`);
    symlinkSync(`${ledger}.fixture`, ledger, "file");

    expect(() => readEffectPolicyProjection(root)).toThrow(
      "unsupported backend inventory source path: server/contracts/backendEffects.ts"
    );
  });

  // bind every current semantic source including mts and cts leaves
  test("hashes every supported TypeScript semantic source", () => {
    const root = temporaryRoot();
    mkdirSync(path.join(root, "server"), { recursive: true });
    mkdirSync(path.join(root, "shared/contracts"), { recursive: true });
    mkdirSync(path.join(root, "shared/lib"), { recursive: true });
    writeFileSync(path.join(root, "server/a.mts"), "export const a = 1;\n");
    writeFileSync(path.join(root, "server/b.cts"), "export const b = 2;\n");
    writeFileSync(
      path.join(root, "shared/contracts/notifications.ts"),
      "export const NOTIFICATION_MAX_BODY_BYTES = 8192;\n"
    );
    writeFileSync(
      path.join(root, "shared/contracts/publicApiOperations.ts"),
      "export const publicApiOperations = [];\n"
    );
    writeFileSync(
      path.join(root, "shared/lib/notificationContracts.ts"),
      "export const notificationParser = null;\n"
    );
    writeFileSync(
      path.join(root, "shared/lib/ssrRoutes.ts"),
      "export const PUBLIC_SSR_ROUTE_MANIFEST = [];\n"
    );

    const original = discoverSemanticSourceEvidence(root);
    writeFileSync(path.join(root, "server/a.mts"), "export const a = 3;\n");
    const mutated = discoverSemanticSourceEvidence(root);

    expect(original.map(({ path: sourcePath }) => sourcePath)).toEqual([
      "server/a.mts",
      "server/b.cts",
      "shared/contracts/notifications.ts",
      "shared/contracts/publicApiOperations.ts",
      "shared/lib/notificationContracts.ts",
      "shared/lib/ssrRoutes.ts",
    ]);
    expect(hashCanonical(original)).not.toBe(hashCanonical(mutated));
  });

  // bind effect policy while excluding only reverse operation links
  test("uses a cycle-free effect policy projection", () => {
    const root = copiedInventoryRoot();
    const effectPath = path.join(root, "server/contracts/backendEffects.ts");
    const source = readFileSync(effectPath, "utf8");
    const baseline = readEffectPolicyProjection(root);

    writeFileSync(
      effectPath,
      source.replace('"getCameraFrames",', '"reverseLinkOnly",')
    );
    expect(readEffectPolicyProjection(root).sha256).toBe(baseline.sha256);

    writeFileSync(
      effectPath,
      source.replace(
        'cancellation: "process stop drops cache"',
        'cancellation: "changed policy"'
      )
    );
    expect(readEffectPolicyProjection(root).sha256).not.toBe(baseline.sha256);
  });

  // verify real auth, cadence, environment, and effect evidence mutations
  test("rejects real semantic source mutations that invalidate reviews", () => {
    const root = copiedInventoryRoot();

    const apiPath = path.join(root, "server/controllers/api/index.ts");
    const apiSource = readFileSync(apiPath, "utf8");
    writeFileSync(
      apiPath,
      apiSource.replace(
        'apiRouter.use("/supporter", requireAuth, supporterRouter);',
        'apiRouter.use("/supporter", supporterRouter);'
      )
    );
    expect(() => buildInventory(root)).toThrow(
      "backend operation evidence changed"
    );
    writeFileSync(apiPath, apiSource);

    const serverPath = path.join(root, "server/server.ts");
    const serverSource = readFileSync(serverPath, "utf8");
    writeFileSync(
      serverPath,
      serverSource.replace(
        '{ hour: 0, minute: 5, second: 0, tz: "America/Los_Angeles" }',
        '{ hour: 0, minute: 6, second: 0, tz: "America/Los_Angeles" }'
      )
    );
    expect(
      discoverScheduledInvocations(root).find(
        ({ operationId }) => operationId === "job.fare-catalog-refresh"
      )?.cadence
    ).toContain("minute: 6");
    // reject a stale boot review after scheduler source drift
    expect(() => buildInventory(root)).toThrow(
      "job eligibility evidence drift: server/server.ts"
    );
    writeFileSync(serverPath, serverSource);

    const adminPath = path.join(root, "server/controllers/api/admin.ts");
    const adminSource = readFileSync(adminPath, "utf8");
    writeFileSync(
      adminPath,
      adminSource.replace(
        'process.env.NODE_ENV === "test"',
        'process.env.NODE_ENV === "development"'
      )
    );
    expect(
      discoverRouteDeclarations(root).find(({ path: routePath }) =>
        routePath.endsWith("/__test/confirmed-safe-action")
      )?.environment
    ).toBe("development");
    writeFileSync(adminPath, adminSource);

    const cameraPath = path.join(root, "server/lib/cameraFrames.ts");
    const cameraSource = readFileSync(cameraPath, "utf8");
    writeFileSync(
      cameraPath,
      cameraSource.replace('method: "HEAD"', 'method: "GET"')
    );
    expect(() => buildInventory(root)).toThrow(
      "effect binding evidence changed"
    );
    writeFileSync(cameraPath, cameraSource);

    const supporterPath = path.join(root, "server/lib/supporter.ts");
    const supporterSource = readFileSync(supporterPath, "utf8");
    writeFileSync(
      supporterPath,
      supporterSource.replace(
        "  const customer = await getOrCreateSupporterCustomer(subject, issuedAtSeconds);",
        "  unknownSideEffect();\n  const customer = await getOrCreateSupporterCustomer(subject, issuedAtSeconds);"
      )
    );
    expect(() => buildInventory(root)).toThrow(
      "case reviews do not match the operation evidence subject"
    );
  }, 20_000);

  // prove semantic mutations change the version input
  test("changes the content hash for a semantic mutation", () => {
    const original = { routes: [{ method: "GET", path: "/healthz" }] };
    const mutated = { routes: [{ method: "HEAD", path: "/healthz" }] };

    expect(hashCanonical(original)).not.toBe(hashCanonical(mutated));
    expect(hashCanonical(original)).toBe(
      hashCanonical({ routes: [{ path: "/healthz", method: "GET" }] })
    );
  });
});
