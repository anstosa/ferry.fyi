import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

import ts from "typescript";
import { describe, expect, it, vi } from "vitest";

type Task = () => Promise<void>;

// load only the reviewed registration declaration, never the entrypoint
function compileAdCleanup(): string {
  const source = readFileSync(
    new URL("../../server/server.ts", import.meta.url),
    "utf8"
  );
  const ast = ts.createSourceFile(
    "server.ts",
    source,
    ts.ScriptTarget.Latest,
    true
  );
  const declarations = ast.statements
    .filter(ts.isFunctionDeclaration)
    // select the single scheduler declaration
    .filter((node) => node.name?.text === "scheduleAdExposureCleanup");
  expect(declarations).toHaveLength(1);
  const declaration = declarations[0].getText(ast);
  // pin the exact declaration executed by this fixture
  expect(createHash("sha256").update(declaration).digest("hex")).toBe(
    "5d033bd94404ae12668dcf2b6e42ee2f17a56ad43a0c4fc58bd788c4291e6fac"
  );
  expect(declaration).toMatch(/^export function scheduleAdExposureCleanup\(/);
  const { diagnostics, outputText } = ts.transpileModule(
    declaration.slice("export ".length),
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2022,
      },
      reportDiagnostics: true,
    }
  );
  expect(diagnostics).toEqual([]);
  return outputText;
}

// supply inert scheduling, shutdown tracking, and one closed module binding
function registerAdCleanup(cleanup: () => Promise<number>) {
  const runTask = vi.fn((task: Task) => task());
  const scheduleJob = vi.fn<(spec: object, task: Task) => void>();
  const safeScheduledTask = vi.fn((_label: string, task: Task) => task);
  const require = vi.fn((specifier: string) => {
    expect(specifier).toBe("~/services/public/adTracking");
    return { cleanupExpiredAdExposures: cleanup };
  });
  runInNewContext(
    `"use strict";\n${compileAdCleanup()}\nscheduleAdExposureCleanup();`,
    {
      require,
      safeScheduledTask,
      scheduleJob,
      serverBackgroundRegistry: { runTask },
    },
    { contextCodeGeneration: { strings: false, wasm: false }, timeout: 1000 }
  );
  expect(safeScheduledTask).toHaveBeenCalledExactlyOnceWith(
    "expired ad exposure cleanup",
    expect.any(Function)
  );
  expect(scheduleJob).toHaveBeenCalledExactlyOnceWith(
    { minute: 45, second: 0 },
    expect.any(Function)
  );
  expect(runTask).not.toHaveBeenCalled();
  expect(require).not.toHaveBeenCalled();
  return { callback: scheduleJob.mock.calls[0][1], require, runTask };
}

describe("ad exposure cleanup registration", () => {
  // confirm each batch is awaited and a partial final batch stops dispatch
  it("tracks hourly cleanup and stops after the first partial batch", async () => {
    const pending = Promise.withResolvers<number>();
    const observedFirstBatch = Promise.withResolvers<void>();
    const cleanup = vi.fn<() => Promise<number>>();
    // hold the first batch until its dispatch is observed
    cleanup.mockImplementationOnce(() => {
      observedFirstBatch.resolve();
      return pending.promise;
    });
    cleanup.mockResolvedValueOnce(3);
    const fixture = registerAdCleanup(cleanup);
    const handled = fixture.callback();
    try {
      await Promise.race([
        observedFirstBatch.promise,
        handled.then(() => {
          // fail if the scheduled task never reached the first batch
          throw new Error("ad cleanup finished without dispatching");
        }),
      ]);
      expect(cleanup).toHaveBeenCalledOnce();
    } finally {
      pending.resolve(5_000);
      await handled;
    }
    expect(fixture.require).toHaveBeenCalledOnce();
    expect(fixture.runTask).toHaveBeenCalledOnce();
    expect(cleanup).toHaveBeenCalledTimes(2);
  });

  // keep a fully populated queue bounded to one cleanup window
  it("limits continuously full cleanup to twenty batches per callback", async () => {
    const cleanup = vi.fn<() => Promise<number>>().mockResolvedValue(5_000);
    const { callback } = registerAdCleanup(cleanup);
    await callback();
    expect(cleanup).toHaveBeenCalledTimes(20);
  });
});
