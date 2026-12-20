import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { CameraDetectionAreasConfig } from "../../shared/contracts/cameraDetection";
import data from "../../shared/data/camera-detection-areas.json";

// isolate cached schedules from database initialization
vi.mock("../../server/models/Schedule", () => ({
  Schedule: { getAll: () => ({}) },
}));

import {
  getOpenaiCameraConfiguration,
  getOpenaiCameraInferenceKey,
} from "../../server/lib/openaiCameraConfiguration";
import {
  createOpenaiCameraCropPreview,
  OpenaiCameraDiagnosticsService,
  readSavedOpenaiCameraConfig,
} from "../../server/lib/openaiCameraDiagnostics";
import {
  DiagnosticStoreError,
  OpenaiCameraDiagnosticStore,
} from "../../server/lib/openaiCameraDiagnosticStore";
import { buildOpenaiCameraDefinitions } from "../../server/lib/openaiCameraPlanning";
import { OpenaiCameraProvider } from "../../server/lib/openaiCameraProvider";
import { BackgroundRegistry } from "../../server/lib/serverLifecycle";

const png = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
  "base64"
);

// select a real camera with a simple physical-lane mapping
const fixtureConfig = (): CameraDetectionAreasConfig => {
  const config = structuredClone(data) as unknown as CameraDetectionAreasConfig;
  const cameraId = config.cameraIds.find(
    (id) => id !== "9166" && config.cameras[id].allowedAreas.length
  )!;
  config.cameraIds = [cameraId];
  config.reviewedCameraIds = [cameraId];
  config.cameras = {
    [cameraId]: {
      ...config.cameras[cameraId],
      reviewed: true,
      detectionEnabled: true,
    },
  };
  return config;
};

// exercise the composition with real persistence and provider serialization
describe("isolated camera diagnostics composition", () => {
  let root: string;
  let annotationFile: string;
  let config: CameraDetectionAreasConfig;
  let store: OpenaiCameraDiagnosticStore;
  let service: OpenaiCameraDiagnosticsService | undefined;
  let background: BackgroundRegistry;

  // keep every test detached from developer storage and credentials
  beforeEach(async () => {
    root = await mkdtemp(path.join(os.tmpdir(), "ferry-ai-composition-"));
    annotationFile = path.join(root, "annotations.json");
    config = fixtureConfig();
    await writeFile(annotationFile, JSON.stringify(config));
    store = new OpenaiCameraDiagnosticStore({
      root: path.join(root, "private"),
    });
    background = new BackgroundRegistry();
    vi.stubEnv("OPENAI_CAMERA_ENABLED", "false");
    vi.stubEnv("OPENAI_CAMERA_API_KEY", "fixture-dedicated-secret");
    vi.stubEnv("OPENAI_CAMERA_MODEL", "fixture-model-never-live");
    vi.stubEnv("OPENAI_CAMERA_IMAGE_DETAIL", "auto");
    vi.stubEnv("OPENAI_CAMERA_PREPROCESSOR_ENDPOINT", "http://fixture/prepare");
  });

  // settle tasks before releasing private ownership
  afterEach(async () => {
    vi.restoreAllMocks();
    await background.stop(Date.now() + 3_000);
    await service?.close();
    await store.close();
    await rm(root, { recursive: true, force: true });
    vi.unstubAllEnvs();
  });

  // an evidence failure for one camera prevents spending on every other camera
  it("fails the whole batch closed on a single image persistence failure", async () => {
    const secondId = "fixture-camera-two";
    config.cameraIds.push(secondId);
    config.cameras[secondId] = structuredClone(
      config.cameras[config.cameraIds[0]]
    );
    await writeFile(annotationFile, JSON.stringify(config));
    const classify = vi.fn();
    vi.spyOn(store, "recordImage").mockRejectedValueOnce(
      new DiagnosticStoreError(507, "Diagnostic storage is full")
    );
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      getDepartures: () => [],
      createImageClient: () => ({ prepare: () => Promise.resolve(frame()) }),
      createProvider: () => ({ classify }),
    });
    const run = await completed((await service.start()).runId);
    expect(run.status).toBe("failed");
    expect(run.error).toBe("Diagnostic storage is full");
    expect(classify).not.toHaveBeenCalled();
    expect(store.recordImage).toHaveBeenCalledTimes(2);
  });

  // a truncated remote body retains uncertainty even with bounded error evidence
  it("retains an oversized dispatched response as outcome unknown without replay", async () => {
    const transport = vi.fn().mockResolvedValue(new Response("x".repeat(100)));
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      getDepartures: () => [],
      createImageClient: () => ({ prepare: () => Promise.resolve(frame()) }),
      createProvider: () =>
        new OpenaiCameraProvider({
          apiKey: "fixture-dedicated-secret",
          model: "fixture-model-never-live",
          maxResponseBytes: 10,
          fetchImpl: transport,
        }),
    });
    const run = await completed((await service.start()).runId);
    expect(run.status).toBe("outcome_unknown");
    expect(run.attempts[0].status).toBe("outcome_unknown");
    expect(run.attempts[0].response).toBeDefined();
    expect(transport).toHaveBeenCalledOnce();
  });

  // the service observes the real round deadline rather than claiming success
  it("reports deadline cancellation after an abort-ignoring prepare settles", async () => {
    const originalTimeout = AbortSignal.timeout;
    const deadline = new AbortController();
    vi.spyOn(AbortSignal, "timeout").mockImplementation((milliseconds) =>
      milliseconds === 270_000 ? deadline.signal : originalTimeout(milliseconds)
    );
    let release!: (value: ReturnType<typeof frame>) => void;
    const pending = new Promise<ReturnType<typeof frame>>((resolve) => {
      release = resolve;
    });
    const prepare = vi.fn().mockImplementation(() => pending);
    const classify = vi.fn();
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      getDepartures: () => [],
      createImageClient: () => ({ prepare }),
      createProvider: () => ({ classify }),
    });
    const { runId } = await service.start();
    await vi.waitFor(() => expect(prepare).toHaveBeenCalled());
    deadline.abort();
    release(frame());
    const run = await completed(runId);
    expect(run.status).toBe("cancelled");
    expect(run.error).toBe("Diagnostic round deadline exceeded");
    expect(classify).not.toHaveBeenCalled();
  });

  // build a fresh bounded source frame for each acquisition
  const frame = (cameraId = config.cameraIds[0]) => {
    const camera = config.cameras[cameraId];
    return {
      source: { bytes: png, contentType: "image/png" as const },
      frameToken: "fixture-source",
      frameUpdatedAt: Date.now(),
      image: {
        cameraId,
        imageBase64: png.toString("base64"),
        fingerprint: "a".repeat(64),
        width: 1,
        height: 1,
        sourceWidth: camera.frameSize.width,
        sourceHeight: camera.frameSize.height,
        rotationDegrees: 0,
        laneIds: camera.allowedAreas.map(({ id }) => id),
      },
    };
  };

  // return strict results without any provider network traffic
  const results = (cameraId = config.cameraIds[0]) => {
    return [
      {
        cameraId,
        visibilityProblems: false,
        lanes: config.cameras[cameraId].allowedAreas.map(({ id }) => ({
          cameraId,
          laneId: id,
          skippedDueToVisibility: false,
          occupancyState: "high",
          passing: false,
        })),
      },
    ];
  };

  // await the durable terminal marker rather than assuming the 202 finishes work
  const completed = async (runId: string) => {
    await vi.waitFor(async () => {
      expect((await service!.getRun(runId)).status).not.toBe("running");
      expect((await service!.status()).activeRunId).toBeNull();
    });
    return await service!.getRun(runId);
  };

  // manual diagnostics bypass automatic enablement and retain exact evidence
  it("persists exact submitted bytes and reuses unchanged classifications in the same slot", async () => {
    const transport = vi.fn().mockImplementation(() =>
      Promise.resolve(
        Response.json({
          status: "completed",
          error: null,
          output: [
            {
              type: "message",
              content: [
                {
                  type: "output_text",
                  text: JSON.stringify({ images: results() }),
                },
              ],
            },
          ],
        })
      )
    );
    const prepare = vi.fn().mockImplementation(() => Promise.resolve(frame()));
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      getDepartures: () => [],
      createImageClient: () => ({ prepare }),
      createProvider: () =>
        new OpenaiCameraProvider({
          apiKey: "fixture-dedicated-secret",
          model: "fixture-model-never-live",
          fetchImpl: transport,
        }),
    });
    expect(await service.status()).toMatchObject({
      configured: true,
      automaticEnabled: false,
      runs: [],
    });
    const { runId } = await service.start();
    const first = await completed(runId);
    expect(first).toMatchObject({ status: "completed" });
    expect(first.images[0].disposition).toBe("submitted");
    expect(first.attempts).toHaveLength(1);
    const persisted = await service.readArtifact(
      runId,
      first.attempts[0].request!.artifactId
    );
    expect(persisted.bytes).toEqual(transport.mock.calls[0][1].body);
    expect(persisted.bytes.toString()).not.toContain(
      "fixture-dedicated-secret"
    );
    const state = JSON.parse(first.stateJson!);
    expect(state.cameras[config.cameraIds[0]].lanes.length).toBeGreaterThan(0);
    const next = await completed((await service.start()).runId);
    expect(next.images[0].disposition).toBe("reused");
    expect(next.attempts).toHaveLength(0);
    expect(prepare).toHaveBeenCalledTimes(2);
    expect(transport).toHaveBeenCalledTimes(1);
    await service.close();
    const reopened = new OpenaiCameraDiagnosticStore({
      root: path.join(root, "private"),
    });
    await reopened.initialize();
    expect((await reopened.listRuns()).runs).toHaveLength(2);
    await reopened.close();
  });

  // keep a selected run on the production digest and reuse path
  it("runs only one selected reviewed camera and reuses its unchanged full-run image", async () => {
    const selectedId = "999999";
    config.cameraIds.push(selectedId);
    config.reviewedCameraIds.push(selectedId);
    config.cameras[selectedId] = {
      ...structuredClone(config.cameras[config.cameraIds[0]]),
      displayName: "Selected fixture camera",
      reviewed: true,
      detectionEnabled: true,
    };
    await writeFile(annotationFile, JSON.stringify(config));
    const prepare = vi
      .fn()
      .mockImplementation((definition) =>
        Promise.resolve(frame(definition.cameraId))
      );
    const classify = vi
      .fn()
      .mockImplementation((images) =>
        Promise.resolve(images.flatMap(({ cameraId }) => results(cameraId)))
      );
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      getDepartures: () => [],
      createImageClient: () => ({ prepare }),
      createProvider: () => ({ classify }),
    });

    const first = await completed((await service.start()).runId);
    expect(first.status).toBe("completed");
    expect(first.images.map((image) => image.cameraId).sort()).toEqual(
      [...config.cameraIds].sort()
    );
    expect(first.images).toHaveLength(2);
    expect(prepare).toHaveBeenCalledTimes(2);
    const firstState = JSON.parse(first.stateJson!);
    expect(firstState.cameras[selectedId].inferenceKey).toBe(
      getOpenaiCameraInferenceKey(
        "fixture-model-never-live",
        "auto",
        buildOpenaiCameraDefinitions(config)
      )
    );

    const second = await completed(
      (await service.start({ cameraId: selectedId })).runId
    );
    // ignore retained state rows that this selected run never refreshed
    const processed = second.images.filter(
      (image) => image.disposition !== "skipped"
    );
    expect(processed.map((image) => image.cameraId)).toEqual([selectedId]);
    expect(processed[0].disposition).toBe("reused");
    expect(second.attempts).toHaveLength(0);
    expect(prepare).toHaveBeenCalledTimes(3);
    expect(prepare.mock.calls[2][0].cameraId).toBe(selectedId);
    expect(classify).toHaveBeenCalledOnce();
  });

  // reject invalid saved selections before claims, preparation or provider setup
  it("rejects malformed, unknown, unreviewed and polygonless selections before spend", async () => {
    const selectedId = "999998";
    const sourceCamera = structuredClone(config.cameras[config.cameraIds[0]]);
    const unreviewedConfig: CameraDetectionAreasConfig = {
      ...structuredClone(config),
      cameraIds: [...config.cameraIds, selectedId],
      cameras: {
        ...structuredClone(config.cameras),
        [selectedId]: { ...sourceCamera, reviewed: false },
      },
    };
    const polygonlessConfig: CameraDetectionAreasConfig = {
      ...structuredClone(unreviewedConfig),
      reviewedCameraIds: [...unreviewedConfig.reviewedCameraIds, selectedId],
      cameras: {
        ...structuredClone(unreviewedConfig.cameras),
        [selectedId]: {
          ...structuredClone(unreviewedConfig.cameras[selectedId]),
          reviewed: true,
          allowedAreas: [],
        },
      },
    };
    const prepare = vi.fn();
    const imageClient = vi.fn(() => ({ prepare }));
    const provider = vi.fn(() => ({ classify: vi.fn() }));
    const beginRun = vi.spyOn(store, "beginRun");
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      createImageClient: imageClient,
      createProvider: provider,
    });

    await expect(
      service.start({ cameraId: "not-numeric" })
    ).rejects.toMatchObject({ status: 422 });
    await expect(service.start({ cameraId: "999998" })).rejects.toMatchObject({
      status: 422,
    });

    await writeFile(annotationFile, JSON.stringify(unreviewedConfig));
    await expect(service.start({ cameraId: selectedId })).rejects.toMatchObject(
      { status: 422 }
    );

    await writeFile(annotationFile, JSON.stringify(polygonlessConfig));
    await expect(service.start({ cameraId: selectedId })).rejects.toMatchObject(
      { status: 422 }
    );

    expect(beginRun).not.toHaveBeenCalled();
    expect(imageClient).not.toHaveBeenCalled();
    expect(provider).not.toHaveBeenCalled();
    expect(prepare).not.toHaveBeenCalled();
    expect((await service.status()).runs).toEqual([]);
  });

  // invalid configuration must fail before a claim or provider construction
  it("rejects missing dedicated configuration and rereads saved polygons for each run", async () => {
    const provider = vi.fn();
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      createProvider: provider,
    });
    vi.stubEnv("OPENAI_CAMERA_API_KEY", "");
    await expect(service.start()).rejects.toMatchObject({ status: 412 });
    expect(provider).not.toHaveBeenCalled();
    vi.stubEnv("OPENAI_CAMERA_API_KEY", "fixture-dedicated-secret");
    await writeFile(annotationFile, "{}");
    await expect(service.start()).rejects.toMatchObject({ status: 422 });
    expect(provider).not.toHaveBeenCalled();
    expect((await service.status()).runs).toEqual([]);
  });

  // saved review flags override cached classifications without deleting history
  it("skips unreviewed saved cameras and honors revoked review on the next run", async () => {
    const cameraId = config.cameraIds[0];
    const unreviewedId = "fixture-unreviewed-camera";
    config.cameraIds.push(unreviewedId);
    config.cameras[unreviewedId] = {
      ...structuredClone(config.cameras[cameraId]),
      reviewed: false,
    };
    await writeFile(annotationFile, JSON.stringify(config));
    const prepare = vi.fn().mockImplementation(() => Promise.resolve(frame()));
    const classify = vi
      .fn()
      .mockImplementation(() => Promise.resolve(results()));
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      getDepartures: () => [],
      createImageClient: () => ({ prepare }),
      createProvider: () => ({ classify }),
    });

    const first = await completed((await service.start()).runId);
    expect(first.status).toBe("completed");
    expect(
      prepare.mock.calls.map(([definition]) => definition.cameraId)
    ).toEqual([cameraId]);
    expect(first.images.map((image) => image.cameraId)).toEqual([cameraId]);
    const revoked = structuredClone(config);
    revoked.cameras[cameraId].reviewed = false;
    await writeFile(annotationFile, JSON.stringify(revoked));

    await expect(service.start()).rejects.toMatchObject({ status: 422 });
    expect(prepare).toHaveBeenCalledTimes(1);
    expect(classify).toHaveBeenCalledTimes(1);
    expect((await service.status()).runs).toHaveLength(1);
    expect(await service.getRun(first.runId)).toEqual(first);
  });

  // a second click cannot create parallel paid work
  it("rejects overlap and reset fences an abort-ignoring image acquisition", async () => {
    let release!: (value: ReturnType<typeof frame>) => void;
    const pending = new Promise<ReturnType<typeof frame>>((resolve) => {
      release = resolve;
    });
    const classify = vi.fn();
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      getDepartures: () => [],
      createImageClient: () => ({ prepare: () => pending }),
      createProvider: () => ({ classify }),
    });
    await service.start();
    await expect(service.start()).rejects.toMatchObject({ status: 409 });
    await service.reset();
    release(frame());
    expect(await background.stop(Date.now() + 3_000)).toBe(true);
    expect((await service.status()).runs).toEqual([]);
    expect(classify).not.toHaveBeenCalled();
  });

  // drain rejects before claims and propagates cancellation to in-flight effects
  it("tracks shutdown cancellation before acknowledging an accepted run", async () => {
    let aborted = false;
    const prepare = vi.fn().mockImplementation(
      (_definition, signal: AbortSignal) =>
        new Promise((_resolve, reject) => {
          signal.addEventListener(
            "abort",
            () => {
              aborted = true;
              reject(new Error("cancelled"));
            },
            { once: true }
          );
        })
    );
    service = new OpenaiCameraDiagnosticsService({
      store,
      background,
      annotationFile,
      getDepartures: () => [],
      createImageClient: () => ({ prepare }),
      createProvider: () => ({ classify: vi.fn() }),
    });
    const { runId } = await service.start();
    await vi.waitFor(() => expect(prepare).toHaveBeenCalled());
    expect(await background.stop(Date.now() + 3_000)).toBe(true);
    expect(aborted).toBe(true);
    expect((await service.getRun(runId)).status).toBe("cancelled");
    await expect(service.start()).rejects.toMatchObject({ status: 503 });
  });

  // crop evidence is based on saved geometry and the exact acquired frame
  it("previews disabled saved polygons through prepare without model configuration", async () => {
    const cameraId = config.cameraIds[0];
    config.cameras[cameraId].reviewed = false;
    config.cameras[cameraId].detectionEnabled = false;
    await writeFile(annotationFile, JSON.stringify(config));
    vi.stubEnv("OPENAI_CAMERA_API_KEY", "");
    const prepared = frame().image;
    const fetchImpl = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(new Uint8Array(png), {
          headers: { "content-type": "image/png" },
        })
      )
      .mockResolvedValueOnce(Response.json(prepared));
    const preview = await createOpenaiCameraCropPreview(cameraId, {
      annotationFile,
      endpoint: "http://fixture/prepare",
      fetchImpl,
    });
    expect(preview.source.imageBase64).toBe(png.toString("base64"));
    expect(preview.prepared).toMatchObject(prepared);
    expect(JSON.parse(preview.savedConfigJson).detectionEnabled).toBe(false);
    expect(fetchImpl).toHaveBeenCalledTimes(2);
    expect(fetchImpl.mock.calls[1][0]).toBe("http://fixture/prepare");
    expect(
      JSON.parse(fetchImpl.mock.calls[1][1].headers["X-Detection-Areas"])
        .allowedAreas
    ).toEqual(config.cameras[cameraId].allowedAreas);
    expect(await readFile(annotationFile, "utf8")).toBe(JSON.stringify(config));
    expect(getOpenaiCameraConfiguration().configured).toBe(false);
  });

  // reject ambiguous saved identities before acquiring a source frame
  it("rejects duplicate camera and lane identities in saved annotations", async () => {
    config.cameraIds.push(config.cameraIds[0]);
    await writeFile(annotationFile, JSON.stringify(config));
    await expect(
      readSavedOpenaiCameraConfig(annotationFile)
    ).rejects.toMatchObject({ status: 422 });
    config.cameraIds.pop();
    const camera = config.cameras[config.cameraIds[0]];
    camera.allowedAreas.push(camera.allowedAreas[0]);
    await writeFile(annotationFile, JSON.stringify(config));
    await expect(
      readSavedOpenaiCameraConfig(annotationFile)
    ).rejects.toMatchObject({ status: 422 });
  });
});
