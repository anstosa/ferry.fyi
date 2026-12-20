import { mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";

import express from "express";
import request from "supertest";
import { describe, expect, it, vi } from "vitest";

// keep route wiring independent from cached schedules and the database
vi.mock("../../server/models/Schedule", () => ({
  Schedule: { getAll: () => ({}) },
}));
// verify the owner boundary without calling external identity services
vi.mock("../../server/lib/auth0Admin", () => ({
  getAuth0UserInfo: () =>
    Promise.resolve({ subject: "fixture-owner", email: "anstosa@gmail.com" }),
  getAuth0UserEmail: () => Promise.resolve("anstosa@gmail.com"),
}));

import { requireOwnerAdmin } from "../../server/controllers/api/admin/authorization";
import { createCameraDetectionAiRouter } from "../../server/controllers/api/admin/cameraDetectionAi";
import { createCameraDetectionDebuggerRouter } from "../../server/controllers/api/cameraDetectionDebugger";
import { wrapApiResponse } from "../../server/lib/httpApiPolicy";
import { DiagnosticStoreError } from "../../server/lib/openaiCameraDiagnosticStore";
import savedAnnotations from "../../shared/data/camera-detection-areas.json";

// compose the same owner boundary without initializing unrelated admin domains
const setup = (
  options: Parameters<typeof createCameraDetectionAiRouter>[0] = {}
) => {
  const service = {
    status: vi.fn().mockResolvedValue({ runs: [] }),
    start: vi.fn().mockResolvedValue({ runId: "fixture-run" }),
    reset: vi.fn().mockResolvedValue({ generation: "fresh" }),
    getRun: vi.fn().mockResolvedValue({ runId: "fixture-run" }),
    readArtifact: vi.fn().mockResolvedValue({
      bytes: Buffer.from("<script>untrusted</script>"),
      artifact: { contentType: "text/plain" },
    }),
  };
  const app = express();
  app.use(express.json());
  app.use(wrapApiResponse);
  // stand in only for the already-validated jwt claims
  app.use((req, _res, next) => {
    // leave anonymous requests untrusted
    if (typeof req.headers["x-owner"] === "string") {
      req.auth = {
        payload: {
          sub:
            req.headers["x-owner"] === "yes"
              ? "fixture-owner"
              : "fixture-other",
        },
        header: { alg: "RS256" },
        token: "fixture-token",
      };
    }
    next();
  });
  app.use(
    "/private",
    (_req, res, next) => {
      res.set("Cache-Control", "no-store");
      next();
    },
    requireOwnerAdmin,
    createCameraDetectionAiRouter({ ...options, service })
  );
  app.use("/public", createCameraDetectionDebuggerRouter());
  return { app, service };
};

// prove private evidence never inherits the public debugger get surface
describe("owner-only camera diagnostic api", () => {
  // known geometry validation is an actionable client rejection rather than a generic outage
  it("preserves safe preparation mismatch errors at the private crop boundary", async () => {
    const directory = await mkdtemp(
      path.join(os.tmpdir(), "ferry-crop-mismatch-")
    );
    try {
      const annotationFile = path.join(directory, "annotations.json");
      const annotations = structuredClone(savedAnnotations);
      annotations.cameras["9172"].frameSize = { width: 400, height: 137 };
      await writeFile(annotationFile, JSON.stringify(annotations));
      const fetchImpl = vi
        .fn()
        .mockResolvedValueOnce(
          new Response(new Uint8Array([1, 2, 3]), {
            headers: { "content-type": "image/jpeg" },
          })
        )
        .mockResolvedValueOnce(
          Response.json(
            {
              detail:
                "frameSize does not match decoded image dimensions (400x137 expected, 480x352 received)",
            },
            { status: 400 }
          )
        );
      const { app } = setup({
        annotationFile,
        fetchImpl,
        preprocessorEndpoint: "http://fixture/prepare",
      });
      const response = await request(app)
        .post("/private/crop-preview")
        .set("x-owner", "yes")
        .send({ cameraId: "9172" })
        .expect(422);
      expect(response.body.error).toContain("400×137");
      expect(response.body.error).toContain("480×352");
      expect(response.body.error).toContain(
        "then Save before previewing again"
      );
      expect(fetchImpl).toHaveBeenCalledTimes(2);
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });

  // verified non-owner subjects cannot read history or start paid work
  it("rejects authenticated non-owners before any private effect", async () => {
    const { app, service } = setup();
    await request(app)
      .get("/private/ai")
      .set("x-owner", "no")
      .expect(403)
      .expect("Cache-Control", "no-store");
    await request(app)
      .post("/private/ai/runs")
      .set("x-owner", "no")
      .expect(403);
    expect(service.status).not.toHaveBeenCalled();
    expect(service.start).not.toHaveBeenCalled();
  });

  // missing authentication prevents preprocessing, inference, and reset
  it.each(["/crop-preview", "/ai/runs", "/ai/reset", "/ai/trial-reviews"])(
    "rejects anonymous mutation %s",
    async (url) => {
      const { app, service } = setup();
      await request(app)
        .post(`/private${url}`)
        .send({ cameraId: "fixture" })
        .expect(401);
      expect(service.start).not.toHaveBeenCalled();
      expect(service.reset).not.toHaveBeenCalled();
    }
  );

  // anonymous reads and mutations fail before any service effects
  it.each([
    "/ai",
    "/ai/runs/run",
    "/ai/runs/run/artifacts/image",
    "/ai/trial-reviews",
  ])("requires owner identity for %s", async (url) => {
    const { app, service } = setup();
    await request(app)
      .get(`/private${url}`)
      .expect(401)
      .expect("Cache-Control", "no-store");
    expect(service.status).not.toHaveBeenCalled();
    expect(service.getRun).not.toHaveBeenCalled();
    expect(service.readArtifact).not.toHaveBeenCalled();
    await request(app).get(`/public${url}`).expect(404);
  });

  // fail closed on the compatibility runtime instead of creating a second trial store
  it("reports native-only trial review storage unavailable without opening diagnostics", async () => {
    const { app, service } = setup();
    // both methods retain the private no-store boundary
    for (const method of ["get", "post"] as const) {
      await request(app)
        [method]("/private/ai/trial-reviews")
        .set("x-owner", "no")
        .expect(403);
      await request(app)
        [method]("/private/ai/trial-reviews")
        .set("x-owner", "yes")
        .expect(503)
        .expect("Cache-Control", "no-store")
        .expect({ error: "Trial review storage is unavailable" });
    }
    expect(service.status).not.toHaveBeenCalled();
    expect(service.start).not.toHaveBeenCalled();
    expect(service.reset).not.toHaveBeenCalled();
  });

  // api wrapping must not change the standalone debugger wire shape
  it("returns raw owner history and an accepted immediate run", async () => {
    const { app, service } = setup();
    expect(
      (
        await request(app)
          .get("/private/ai?limit=5")
          .set("x-owner", "yes")
          .expect(200)
      ).body
    ).toEqual({ runs: [] });
    expect(service.status).toHaveBeenCalledWith(undefined, 5);
    expect(
      (
        await request(app)
          .post("/private/ai/runs")
          .set("x-owner", "yes")
          .expect(202)
      ).body
    ).toEqual({ runId: "fixture-run" });
    expect(service.start).toHaveBeenCalledWith({});
    expect(
      (
        await request(app)
          .post("/private/ai/runs")
          .set("x-owner", "yes")
          .send({ cameraId: "9172" })
          .expect(202)
      ).body
    ).toEqual({ runId: "fixture-run" });
    expect(service.start).toHaveBeenLastCalledWith({ cameraId: "9172" });
  });

  // reject browser-owned inputs and malformed identities before service work
  it.each([
    { cameraId: "" },
    { cameraId: null },
    { cameraId: "camera" },
    { cameraId: "1".repeat(17) },
    { cameraId: "9172", frameId: "draft" },
    { cameraId: "9172", imageUrl: "http://localhost/private" },
    { cameraId: "9172", polygons: [] },
  ])("rejects malformed selected run payload %#", async (payload) => {
    const { app, service } = setup();
    await request(app)
      .post("/private/ai/runs")
      .set("x-owner", "yes")
      .send(payload)
      .expect(422);
    expect(service.start).not.toHaveBeenCalled();
  });

  // invalid pagination is rejected before storage access
  it.each(["limit=0", "limit=51", "limit=1.5", "cursor[]=x"])(
    "rejects malformed %s",
    async (query) => {
      const { app, service } = setup();
      await request(app)
        .get(`/private/ai?${query}`)
        .set("x-owner", "yes")
        .expect(400);
      expect(service.status).not.toHaveBeenCalled();
    }
  );

  // browser polygons and arbitrary source urls cannot cross the preview boundary
  it("accepts only the saved camera identity for crop preview", async () => {
    const { app } = setup();
    await request(app)
      .post("/private/crop-preview")
      .set("x-owner", "yes")
      .send({ cameraId: "camera", polygons: [] })
      .expect(400);
    await request(app)
      .post("/private/crop-preview")
      .set("x-owner", "yes")
      .send({ url: "http://localhost/private" })
      .expect(400);
  });

  // only an exact confirmation can discard retained evidence
  it("requires a typed reset phrase tied to local diagnostic history", async () => {
    const { app, service } = setup();
    await request(app)
      .post("/private/ai/reset")
      .set("x-owner", "yes")
      .send({})
      .expect(400);
    expect(service.reset).not.toHaveBeenCalled();
    await request(app)
      .post("/private/ai/reset")
      .set("x-owner", "yes")
      .send({
        action: "reset-camera-ai-history",
        target: "camera-ai-history:local",
        confirmation: "CONFIRM reset-camera-ai-history camera-ai-history:local",
      })
      .expect(200);
    expect(service.reset).toHaveBeenCalledOnce();
  });

  // bind raw run details to the requested run and prevent caching
  it("returns only an owner run detail and its safe missing-run error", async () => {
    const { app, service } = setup();
    await request(app)
      .get("/private/ai/runs/fixture-run")
      .set("x-owner", "no")
      .expect(403);
    expect(service.getRun).not.toHaveBeenCalled();
    await request(app)
      .get("/private/ai/runs/fixture-run")
      .set("x-owner", "yes")
      .expect(200, { runId: "fixture-run" })
      .expect("Cache-Control", "no-store");
    expect(service.getRun).toHaveBeenCalledExactlyOnceWith("fixture-run");
    service.getRun.mockRejectedValueOnce(
      new DiagnosticStoreError(404, "Run not found")
    );
    await request(app)
      .get("/private/ai/runs/unknown")
      .set("x-owner", "yes")
      .expect(404, { error: "Run not found" });
  });

  // provider text stays inert even when it contains executable-looking html
  it("serves manifest artifacts as authenticated no-store non-sniffable bytes", async () => {
    const { app } = setup();
    const response = await request(app)
      .get("/private/ai/runs/run/artifacts/evidence")
      .set("x-owner", "yes")
      .expect(200)
      .expect("Cache-Control", "no-store")
      .expect("X-Content-Type-Options", "nosniff");
    expect(response.headers["content-type"]).toMatch(/^text\/plain/);
    expect(response.headers["content-disposition"]).toContain("attachment");
    expect(response.text).toBe("<script>untrusted</script>");
  });

  // expected statuses survive while filesystem and credential details do not
  it("bounds failures without exposing unexpected exception causes", async () => {
    const { app, service } = setup();
    service.start.mockRejectedValueOnce(
      new DiagnosticStoreError(409, "A diagnostic run is already active")
    );
    await request(app)
      .post("/private/ai/runs")
      .set("x-owner", "yes")
      .expect(409);
    service.start.mockRejectedValueOnce(new Error("secret /private/path"));
    const response = await request(app)
      .post("/private/ai/runs")
      .set("x-owner", "yes")
      .expect(503);
    expect(response.body).toEqual({
      error: "Camera diagnostic operation failed",
    });
  });
});
