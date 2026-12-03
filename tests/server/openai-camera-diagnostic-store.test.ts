import { randomUUID } from "node:crypto";
import {
  mkdir,
  mkdtemp,
  readdir,
  readFile,
  rm,
  stat,
  writeFile,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

import {
  DiagnosticStoreError,
  OpenaiCameraDiagnosticStore,
} from "../../server/lib/openaiCameraDiagnosticStore";
import type { OpenaiCameraPipelineState } from "../../server/lib/openaiCameraTypes";

const roots = new Set<string>();

// create one isolated real posix store root
const temporaryRoot = async (): Promise<string> => {
  const root = await mkdtemp(join(tmpdir(), "ferry-camera-diagnostics-"));
  roots.add(root);
  return root;
};

// create a detached reusable state fixture
const state = (reused = false): OpenaiCameraPipelineState => ({
  version: 1,
  lastStartedSlot: null,
  lastCompletedAt: 10,
  cameras: {
    camera1: {
      cameraId: "camera1",
      checkedAt: 10,
      inferredAt: 10,
      frameUpdatedAt: 10,
      frameUnchangedSince: 10,
      frameToken: "token",
      fingerprint: "fingerprint",
      inferenceKey: "model:prompt",
      lastSubmittedSlot: null,
      result: null,
      lanes: [],
      error: null,
      freshness: "fresh",
      reused,
    },
  },
  terminals: {},
});

// replace a simulated crashed owner's pid with a definitely absent pid
const markOwnerDead = async (root: string): Promise<void> => {
  const file = join(root, ".owner");
  const owner = JSON.parse(await readFile(file, "utf8")) as Record<
    string,
    unknown
  >;
  owner.pid = 2_147_483_647;
  await writeFile(file, `${JSON.stringify(owner)}\n`, { mode: 0o600 });
};

// remove only roots created by this test file
afterEach(async () => {
  // clean every isolated root
  for (const root of roots) {
    await rm(root, { recursive: true, force: true });
  }
  roots.clear();
});

describe("OpenAI camera diagnostic store", () => {
  it("persists exact evidence, history, and reusable state across restart", async () => {
    const root = await temporaryRoot();
    const first = new OpenaiCameraDiagnosticStore({ root });
    await first.initialize();
    const handle = await first.beginRun();

    const source = Buffer.from("source-bytes");
    const prepared = Buffer.from("prepared-bytes");
    await first.recordImage(handle, {
      cameraId: "camera1",
      source: { bytes: source, contentType: "image/jpeg" },
      prepared: {
        bytes: prepared,
        width: 2,
        height: 3,
        sourceWidth: 4,
        sourceHeight: 5,
        rotationDegrees: 6,
        laneIds: ["lane1"],
        sections: [
          {
            sourceBounds: [0, 0, 4, 5],
            packedBounds: [0, 0, 2, 3],
            rotationDegrees: 6,
            laneIds: ["lane1"],
          },
        ],
      },
    });
    const attemptId = await first.createAttempt(handle, ["camera1"]);
    const request = Buffer.from('{"request":true}');
    await first.beforeRequest(handle, attemptId, request);
    await first.recordResponse(handle, attemptId, '{"safe":true}', 200);
    await first.finishAttempt(handle, attemptId, '[{"cameraId":"camera1"}]');
    await first.finishRun(handle, { state: state() });

    const completed = await first.getRun(handle.runId);
    expect(completed.status).toBe("completed");
    expect(completed.images[0].disposition).toBe("submitted");
    expect(completed.images[0].sections).toEqual([
      {
        sourceBounds: [0, 0, 4, 5],
        packedBounds: [0, 0, 2, 3],
        rotationDegrees: 6,
        laneIds: ["lane1"],
      },
    ]);
    expect(completed.attempts[0].status).toBe("completed");
    const artifacts = [
      completed.images[0].source!,
      completed.images[0].prepared!,
      completed.attempts[0].request!,
      completed.attempts[0].response!,
    ];
    const expected = [source, prepared, request, Buffer.from('{"safe":true}')];
    // prove every opaque artifact resolves to exact bytes
    for (const [index, artifact] of artifacts.entries()) {
      await expect(
        first.readArtifact(handle.runId, artifact.artifactId)
      ).resolves.toMatchObject({ artifact });
      const stored = await first.readArtifact(
        handle.runId,
        artifact.artifactId
      );
      expect(stored.bytes).toEqual(expected[index]);
    }
    await first.close();

    const second = new OpenaiCameraDiagnosticStore({ root });
    await second.initialize();
    const history = await second.listRuns();
    expect(history.runs).toHaveLength(1);
    expect(history.runs[0].runId).toBe(handle.runId);
    const next = await second.beginRun();
    expect(next.state).toEqual(state());
    await second.finishRun(next, { cancelled: true });
    await second.close();
  });

  it("allows exactly one live owner and preserves its files", async () => {
    const root = await temporaryRoot();
    const owner = new OpenaiCameraDiagnosticStore({ root });
    await owner.initialize();
    const before = await readFile(join(root, ".owner"));

    const competitor = new OpenaiCameraDiagnosticStore({ root });
    await expect(competitor.initialize()).rejects.toMatchObject({
      status: 503,
    });

    expect(await readFile(join(root, ".owner"))).toEqual(before);
    await expect(owner.status()).resolves.toMatchObject({ activeRunId: null });
    await owner.close();
  });

  it("serializes competing initializers through the exclusive acquisition gate", async () => {
    const root = await temporaryRoot();
    const left = new OpenaiCameraDiagnosticStore({ root });
    const right = new OpenaiCameraDiagnosticStore({ root });

    const outcomes = await Promise.allSettled([
      left.initialize(),
      right.initialize(),
    ]);

    expect(
      outcomes.filter(({ status }) => status === "fulfilled")
    ).toHaveLength(1);
    const rejected = outcomes.find(({ status }) => status === "rejected");
    expect(rejected).toMatchObject({
      status: "rejected",
      reason: { status: 503 },
    });
    const winner = outcomes[0].status === "fulfilled" ? left : right;
    await expect(winner.status()).resolves.toMatchObject({ activeRunId: null });
    await winner.close();
  });

  it("retains the acquisition gate after a partial stale-owner replacement", async () => {
    const root = await temporaryRoot();
    const crashed = new OpenaiCameraDiagnosticStore({ root });
    await crashed.initialize();
    await markOwnerDead(root);

    const recovering = new OpenaiCameraDiagnosticStore({ root });
    const internals = recovering as unknown as {
      writeExclusiveRaw(path: string, bytes: Buffer): Promise<void>;
    };
    const writeExclusiveRaw = internals.writeExclusiveRaw.bind(recovering);
    let writeCount = 0;
    // fail replacement publication after acquiring the durable gate
    internals.writeExclusiveRaw = async (path, bytes) => {
      writeCount += 1;
      if (writeCount === 2) {
        throw new Error("injected owner publication failure");
      }
      await writeExclusiveRaw(path, bytes);
    };

    await expect(recovering.initialize()).rejects.toMatchObject({
      status: 503,
    });
    const gate = await readFile(join(root, ".owner-acquire"));
    await expect(readFile(join(root, ".owner"))).rejects.toMatchObject({
      code: "ENOENT",
    });
    expect(
      (await readdir(join(root, "quarantine"))).some((name) =>
        name.startsWith("stale-owner-")
      )
    ).toBe(true);

    const contender = new OpenaiCameraDiagnosticStore({ root });
    await expect(contender.initialize()).rejects.toMatchObject({ status: 503 });
    expect(await readFile(join(root, ".owner-acquire"))).toEqual(gate);
  });

  it("fails closed on an abandoned acquisition gate without creating an owner", async () => {
    const root = await temporaryRoot();
    await writeFile(
      join(root, ".owner-acquire"),
      `${JSON.stringify({
        schema: 1,
        gateId: randomUUID(),
        pid: 2_147_483_647,
        hostname: "abandoned",
        startedAt: 1,
      })}\n`,
      { mode: 0o600 }
    );
    const store = new OpenaiCameraDiagnosticStore({ root });

    await expect(store.initialize()).rejects.toMatchObject({ status: 503 });
    await expect(readFile(join(root, ".owner"))).rejects.toMatchObject({
      code: "ENOENT",
    });
    await expect(readFile(join(root, "control.json"))).rejects.toMatchObject({
      code: "ENOENT",
    });
  });

  it("recovers a dead dispatching owner as outcome unknown without replay", async () => {
    const root = await temporaryRoot();
    const crashed = new OpenaiCameraDiagnosticStore({ root });
    await crashed.initialize();
    const handle = await crashed.beginRun();
    const attemptId = await crashed.createAttempt(handle, ["camera1"]);
    await crashed.beforeRequest(
      handle,
      attemptId,
      Buffer.from("exact request")
    );
    await markOwnerDead(root);

    const recovered = new OpenaiCameraDiagnosticStore({ root });
    await recovered.initialize();

    const run = await recovered.getRun(handle.runId);
    expect(run.status).toBe("outcome_unknown");
    expect(run.attempts[0].status).toBe("outcome_unknown");
    expect((await recovered.status()).activeRunId).toBeNull();
    await recovered.close();
  });

  it("retains incomplete response evidence as an unknown provider outcome", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({ root });
    await store.initialize();
    const handle = await store.beginRun();
    const attemptId = await store.createAttempt(handle, ["camera1"]);
    await store.beforeRequest(handle, attemptId, Buffer.from("exact request"));
    await store.recordResponse(
      handle,
      attemptId,
      "partial response",
      200,
      false
    );
    await store.finishAttempt(
      handle,
      attemptId,
      undefined,
      "response stream failed"
    );
    await store.finishRun(handle);

    const run = await store.getRun(handle.runId);
    expect(run.status).toBe("outcome_unknown");
    expect(run.attempts[0]).toMatchObject({
      status: "outcome_unknown",
      httpStatus: 200,
      error: "response stream failed",
    });
    const response = run.attempts[0].response!;
    expect(
      (await store.readArtifact(handle.runId, response.artifactId)).bytes
    ).toEqual(Buffer.from("partial response"));
    await store.close();
  });

  it("recovers a dead pre-dispatch owner as interrupted rather than uncertain", async () => {
    const root = await temporaryRoot();
    const crashed = new OpenaiCameraDiagnosticStore({ root });
    await crashed.initialize();
    const handle = await crashed.beginRun();
    await crashed.createAttempt(handle, ["camera1"]);
    await markOwnerDead(root);

    const recovered = new OpenaiCameraDiagnosticStore({ root });
    await recovered.initialize();

    const run = await recovered.getRun(handle.runId);
    expect(run.status).toBe("interrupted");
    expect(run.attempts[0].status).toBe("failed");
    expect(run.attempts[0].request).toBeUndefined();
    await recovered.close();
  });

  it("reserves response capacity before dispatch without changing prior evidence", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({
      root,
      maxRunBytes: 512 * 1_024,
      maxBytes: 768 * 1_024,
    });
    await store.initialize();
    const handle = await store.beginRun();
    const attemptId = await store.createAttempt(handle, ["camera1"]);
    const before = await store.getRun(handle.runId);

    await expect(
      store.beforeRequest(handle, attemptId, Buffer.from("request"))
    ).rejects.toEqual(
      expect.objectContaining<Partial<DiagnosticStoreError>>({ status: 507 })
    );

    expect(await store.getRun(handle.runId)).toEqual(before);
    await store.reset();
    await store.close();
  });

  it("uses the run reservation to finalize after a near-cap image failure", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({
      root,
      maxRunBytes: 300_000,
      maxBytes: 500_000,
    });
    await store.initialize();
    const handle = await store.beginRun();
    await store.recordImage(handle, {
      cameraId: "camera1",
      source: {
        bytes: Buffer.alloc(16_000, 1),
        contentType: "image/jpeg",
      },
    });

    await expect(
      store.recordImage(handle, {
        cameraId: "camera2",
        source: {
          bytes: Buffer.alloc(64_000, 2),
          contentType: "image/jpeg",
        },
      })
    ).rejects.toMatchObject({ status: 507 });
    await store.finishRun(handle, { error: "Image persistence failed" });

    expect(await store.getRun(handle.runId)).toMatchObject({
      status: "failed",
      error: "Image persistence failed",
    });
    await store.close();
  });

  it("uses the run reservation to recover after a near-cap state failure", async () => {
    const root = await temporaryRoot();
    const crashed = new OpenaiCameraDiagnosticStore({
      root,
      maxRunBytes: 300_000,
      maxBytes: 500_000,
    });
    await crashed.initialize();
    const handle = await crashed.beginRun();
    const oversizedState = state();
    oversizedState.cameras.camera1.error = "x".repeat(50_000);

    await expect(
      crashed.saveState(handle, oversizedState)
    ).rejects.toMatchObject({ status: 507 });
    await markOwnerDead(root);

    const recovered = new OpenaiCameraDiagnosticStore({
      root,
      maxRunBytes: 300_000,
      maxBytes: 500_000,
    });
    await recovered.initialize();
    expect(await recovered.getRun(handle.runId)).toMatchObject({
      status: "interrupted",
      error: "Diagnostic run was interrupted before dispatch",
    });
    await recovered.close();
  });

  it("counts reusable state snapshots against the per-run capacity limit", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({
      root,
      maxRunBytes: 320_000,
      maxBytes: 500_000,
      getNow: () => 100,
    });
    await store.initialize();
    const handle = await store.beginRun();
    const largeState = state();
    largeState.cameras.camera1.checkedAt = 100;
    largeState.cameras.camera1.error = "x".repeat(20_000);

    await store.saveState(handle, largeState);
    await expect(store.saveState(handle, largeState)).rejects.toMatchObject({
      status: 507,
    });

    await store.reset();
    await store.close();
  });

  it("keeps untouched historical camera observations skipped", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({ root, getNow: () => 100 });
    await store.initialize();
    const handle = await store.beginRun();
    const historical = state(true);
    historical.cameras.camera2 = {
      ...historical.cameras.camera1,
      cameraId: "camera2",
      reused: false,
      error: "old failure",
    };

    await store.saveState(handle, historical);

    const run = await store.getRun(handle.runId);
    expect(run.images).toEqual([
      expect.objectContaining({
        cameraId: "camera1",
        disposition: "skipped",
        error: null,
      }),
      expect.objectContaining({
        cameraId: "camera2",
        disposition: "skipped",
        error: null,
      }),
    ]);
    await store.reset();
    await store.close();
  });

  it("returns storage status and history from one committed snapshot", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({ root });
    await store.initialize();
    const handle = await store.beginRun();

    const active = await store.snapshot();
    expect(active.activeRunId).toBe(handle.runId);
    expect(active.runs).toEqual([
      expect.objectContaining({ runId: handle.runId, status: "running" }),
    ]);

    await store.finishRun(handle);
    const completed = await store.snapshot();
    expect(completed.activeRunId).toBeNull();
    expect(completed.runs).toEqual([
      expect.objectContaining({ runId: handle.runId, status: "completed" }),
    ]);
    await store.close();
  });

  it("commits reset before cleanup and fences every late handle", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({ root });
    await store.initialize();
    const handle = await store.beginRun();
    await store.recordImage(handle, {
      cameraId: "camera1",
      source: { bytes: Buffer.from("old"), contentType: "image/jpeg" },
      error: "failed",
    });

    const reset = await store.reset();

    expect(reset.generation).not.toBe(handle.generation);
    expect(store.isCurrent(handle)).toBe(false);
    await expect(store.listRuns()).resolves.toEqual({
      runs: [],
      nextCursor: null,
    });
    await expect(
      store.recordImage(handle, {
        cameraId: "camera1",
        source: { bytes: Buffer.from("late"), contentType: "image/jpeg" },
      })
    ).rejects.toMatchObject({ status: 409 });
    const generations = await readdir(join(root, "generations"));
    expect(generations).toEqual([reset.generation]);
    await store.close();
  });

  it("orders reset against queued artifact writes without old-path resurrection", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({ root });
    await store.initialize();
    const first = await store.beginRun();
    const large = Buffer.alloc(2 * 1024 * 1024, 7);

    const writing = store.recordImage(first, {
      cameraId: "camera1",
      source: { bytes: large, contentType: "image/jpeg" },
    });
    const resetting = store.reset();
    const [, reset] = await Promise.all([writing, resetting]);

    expect(await readdir(join(root, "generations"))).toEqual([
      reset.generation,
    ]);
    const second = await store.beginRun();
    const secondReset = store.reset();
    const staleWrite = store.recordImage(second, {
      cameraId: "camera2",
      source: { bytes: Buffer.from("late"), contentType: "image/jpeg" },
    });
    await secondReset;
    await expect(staleWrite).rejects.toMatchObject({ status: 409 });
    await expect(store.listRuns()).resolves.toEqual({
      runs: [],
      nextCursor: null,
    });
    await store.close();
  });

  it("quarantines unindexed snapshots and artifacts without exposing them", async () => {
    const root = await temporaryRoot();
    const first = new OpenaiCameraDiagnosticStore({ root });
    await first.initialize();
    const handle = await first.beginRun();
    await first.finishRun(handle);
    const committedBytes = (await first.status()).storageBytes;
    const control = JSON.parse(
      await readFile(join(root, "control.json"), "utf8")
    ) as { activeGeneration: string };
    const stateOrphan = join(
      root,
      "generations",
      control.activeGeneration,
      "states",
      `${randomUUID()}.json`
    );
    const artifactOrphan = join(
      root,
      "generations",
      control.activeGeneration,
      "runs",
      handle.runId,
      "artifacts",
      randomUUID()
    );
    const generationOrphan = join(root, "generations", randomUUID());
    await first.close();
    await writeFile(stateOrphan, "orphan-state", { mode: 0o600 });
    await writeFile(artifactOrphan, "orphan-artifact", { mode: 0o600 });
    await mkdir(generationOrphan, { mode: 0o700 });

    const second = new OpenaiCameraDiagnosticStore({ root });
    await second.initialize();

    expect((await second.listRuns()).runs).toHaveLength(1);
    expect((await second.status()).storageBytes).toBe(committedBytes);
    await expect(readFile(stateOrphan)).rejects.toMatchObject({
      code: "ENOENT",
    });
    await expect(readFile(artifactOrphan)).rejects.toMatchObject({
      code: "ENOENT",
    });
    await expect(stat(generationOrphan)).rejects.toMatchObject({
      code: "ENOENT",
    });
    expect(
      (await readdir(join(root, "quarantine"))).length
    ).toBeGreaterThanOrEqual(3);
    await second.close();
  });

  it("derives failed and partial outcomes from image-only evidence", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({ root });
    await store.initialize();
    const failedHandle = await store.beginRun();
    await store.recordImage(failedHandle, {
      cameraId: "camera1",
      error: "preprocessing failed",
    });
    await store.finishRun(failedHandle, { state: state() });
    expect((await store.getRun(failedHandle.runId)).status).toBe("failed");

    const partialHandle = await store.beginRun();
    await store.recordImage(partialHandle, {
      cameraId: "camera1",
      prepared: {
        bytes: Buffer.from("prepared"),
        width: 1,
        height: 1,
        sourceWidth: 1,
        sourceHeight: 1,
        rotationDegrees: 0,
        laneIds: ["lane1"],
      },
    });
    const attempt = await store.createAttempt(partialHandle, ["camera1"]);
    await store.beforeRequest(partialHandle, attempt, Buffer.from("request"));
    await store.recordResponse(partialHandle, attempt, "response", 200);
    await store.finishAttempt(partialHandle, attempt, "[]");
    await store.recordImage(partialHandle, {
      cameraId: "camera2",
      error: "preprocessing failed",
    });
    await store.finishRun(partialHandle, { state: state() });
    expect((await store.getRun(partialHandle.runId)).status).toBe("partial");
    await store.close();
  });

  it("uses private modes and rejects symlink roots and unindexed identities", async () => {
    const root = await temporaryRoot();
    const store = new OpenaiCameraDiagnosticStore({ root });
    await store.initialize();
    const handle = await store.beginRun();
    const rootMode = (await stat(root)).mode & 0o777;
    const ownerMode = (await stat(join(root, ".owner"))).mode & 0o777;
    expect(rootMode).toBe(0o700);
    expect(ownerMode).toBe(0o600);
    await expect(store.getRun(randomUUID())).rejects.toMatchObject({
      status: 404,
    });
    await expect(
      store.readArtifact(handle.runId, randomUUID())
    ).rejects.toMatchObject({ status: 404 });
    await store.finishRun(handle, { cancelled: true });
    await store.close();

    const target = await temporaryRoot();
    const link = join(
      tmpdir(),
      `ferry-camera-diagnostics-link-${randomUUID()}`
    );
    roots.add(link);
    await rm(link, { force: true });
    await mkdir(target, { recursive: true });
    const { symlink } = await import("node:fs/promises");
    await symlink(target, link, "dir");
    await expect(
      new OpenaiCameraDiagnosticStore({ root: link }).initialize()
    ).rejects.toMatchObject({ status: 503 });
  });
});
