import { createHash } from "node:crypto";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";

import express from "express";
import request from "supertest";
import { describe, expect, it } from "vitest";

import { createCameraDetectionAiRouter } from "../../server/controllers/api/admin/cameraDetectionAi";
import { OpenaiCameraTrialArchive } from "../../server/lib/openaiCameraTrialArchive";

const generation = "a".repeat(32);
const runId = "b".repeat(32);
const idleId = "c".repeat(32);
const cameraId = "9166";
const startedAt = 1_700_000_100_000;
const endAtMs = startedAt + 86_400_000;
const artifactId = "d".repeat(32);
const preparedId = "e".repeat(32);
const source = Buffer.from("exact source frame");
const prepared = Buffer.from("exact prepared frame");

// bind test labels to the exact archived bytes
const digest = (bytes: Buffer) =>
  createHash("sha256").update(bytes).digest("hex");

const identity = {
  generation,
  runId,
  cameraId,
  sourceSha256: digest(source),
  preparedSha256: digest(prepared),
};

const review = {
  ...identity,
  labels: [
    { laneId: "front", humanOccupancy: "low" },
    { laneId: "back", humanOccupancy: "unreadable" },
  ],
};

const claimedTick = {
  slotMs: startedAt,
  observedAtMs: startedAt,
  claimed: true,
  completedAtMs: null,
  outcome: null,
  runId,
  selectedCameraIds: [cameraId],
  selectedTerminalIds: ["5"],
};
const reservation = {
  reservationId: "1".repeat(32),
  slotMs: startedAt,
  runId,
  reservedAtMs: startedAt,
  amountNanoUsd: 550_000_000,
  actualNanoUsd: null,
  settledAtMs: null,
};

// write only disposable private evidence
const write = (target: string, value: object | Buffer | string) =>
  writeFile(
    target,
    typeof value === "string" || Buffer.isBuffer(value)
      ? value
      : JSON.stringify(value),
    { mode: 0o600 }
  );

// mirror the bounded native archive rather than reusing the Node diagnostic schema
const fixture = async (frozenWidth = 400, replay = false) => {
  const root = await mkdtemp(
    path.join(tmpdir(), "ferry-camera-trial-fixture-")
  );
  const history = path.join(root, "history");
  const runDir = path.join(history, runId);
  await mkdir(history, { mode: 0o700 });
  await mkdir(runDir, { mode: 0o700 });
  const startAtMs = startedAt;
  const manifestFile = path.join(root, "trial-manifest.json");
  const journalFile = path.join(root, "trial-journal.json");
  const indexFile = path.join(history, "index.json");
  const annotationsFile = path.join(root, "camera-detection-areas.json");
  const polygon = [
    [0.1, 0.1],
    [0.5, 0.2],
    [1, 0.4],
  ];
  const annotations = Buffer.from(
    JSON.stringify({
      schemaVersion: 2,
      coordinateSpace: "normalized-image",
      origin: "top-left",
      pointFormat: ["x", "y"],
      cameraIds: [cameraId],
      cameras: {
        [cameraId]: {
          frameSize: { width: frozenWidth, height: 200 },
          allowedAreas: replay
            ? [
                { id: "front", polygon },
                { id: "back", polygon },
              ]
            : [
                { id: "back", polygon },
                { id: "not-retained", polygon },
                { id: "front", polygon },
              ],
          excludedAreas: [{ id: "break", polygon }],
        },
      },
    })
  );
  const manifest = {
    version: 1,
    startAtMs,
    endAtMs,
    cameraIds: [cameraId],
    model: "gpt-6-luna",
    detail: "auto",
    annotationFile: "camera-detection-areas.json",
    annotationSha256: digest(annotations),
    historyLimitBytes: 480 * 1024 * 1024,
  };
  const journal = {
    version: 1,
    status: "completed",
    reservedNanoUsd: 0,
    startAtMs,
    endAtMs,
    updatedAtMs: endAtMs,
    lastSlotMs: null,
    spentNanoUsd: 0,
    haltReason: null,
    ticks: [],
    reservations: [],
  };
  await Promise.all([
    write(
      path.join(history, "ferry-camera-diagnostic-format"),
      "ferry-rust-camera-diagnostics-v1\n"
    ),
    write(manifestFile, manifest),
    write(journalFile, journal),
    write(path.join(runDir, artifactId), source),
    write(path.join(runDir, preparedId), prepared),
    write(annotationsFile, annotations),
    write(indexFile, {
      version: 1,
      generation,
      runs: [
        {
          runId,
          startedAt,
          completedAt: startedAt + 1000,
          status: "completed",
          error: null,
          attempts: [],
          stateJson: null,
          images: [
            {
              cameraId,
              disposition: "submitted",
              error: null,
              source: {
                artifactId,
                kind: "source",
                contentType: "image/jpeg",
                size: source.length,
                sha256: review.sourceSha256,
              },
              prepared: {
                artifactId: preparedId,
                kind: "prepared",
                contentType: "image/png",
                size: prepared.length,
                sha256: review.preparedSha256,
              },
              dimensions: {
                width: 1,
                height: 1,
                sourceWidth: 400,
                sourceHeight: 200,
                rotationDegrees: 0,
                laneIds: ["front", "back"],
                sections: null,
              },
            },
          ],
        },
        {
          runId: idleId,
          startedAt: startedAt + 300_000,
          completedAt: startedAt + 301_000,
          status: "completed",
          error: null,
          attempts: [],
          stateJson: null,
          images: [
            {
              cameraId,
              disposition: "skipped",
              error: null,
              source: null,
              prepared: null,
              dimensions: null,
            },
          ],
        },
      ],
    }),
  ]);
  return {
    root,
    manifest,
    manifestFile,
    journal,
    journalFile,
    annotationsFile,
    sourceFile: path.join(runDir, artifactId),
    indexFile,
    // remove only the disposable fixture
    cleanup: () => rm(root, { recursive: true, force: true }),
  };
};

describe("completed camera trial archive", () => {
  // replay the exact evidence through the private sibling rather than the live camera
  it("delivers and caches only a digest-bound clean prepared display", async () => {
    const archive = await fixture(400, true);
    const imageBase64 =
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X+XcAAAAASUVORK5CYII=";
    const response = {
      sourceSha256: review.sourceSha256,
      preparedSha256: review.preparedSha256,
      imageBase64,
      width: 1,
      height: 1,
      laneContours: ["front", "back"].map((laneId) => ({
        laneId,
        contours: [
          [
            [0, 0],
            [1, 0],
            [1, 1],
            [0, 1],
          ],
        ],
      })),
    };
    const observed: Array<{
      url?: string;
      headers: Record<string, unknown>;
      bytes: Buffer;
    }> = [];
    let badDigest = false;
    const detector = createServer(async (request, reply) => {
      const chunks = [];
      // bind the captured outbound bytes to the exact retained source fixture
      for await (const chunk of request) {
        chunks.push(Buffer.from(chunk));
      }
      observed.push({
        url: request.url,
        headers: request.headers,
        bytes: Buffer.concat(chunks),
      });
      reply.setHeader("Content-Type", "application/json");
      reply.end(
        JSON.stringify({
          ...response,
          ...(badDigest && { preparedSha256: "f".repeat(64) }),
        })
      );
    });
    try {
      await new Promise<void>((resolve) =>
        detector.listen(0, "127.0.0.1", resolve)
      );
      const address = detector.address();
      if (!address || typeof address === "string") {
        throw new Error("missing isolated detector listener");
      }
      const endpoint = `http://127.0.0.1:${address.port}/prepare`;
      const reader = new OpenaiCameraTrialArchive(archive.root, endpoint);
      const app = express();
      app.use(
        "/private",
        createCameraDetectionAiRouter({ trialArchive: reader })
      );
      const { body } = await request(app)
        .get(`/private/ai/runs/${runId}`)
        .expect("Cache-Control", "no-store")
        .expect(200);
      expect(body.images[0].preparedDisplay).toEqual(response);
      expect((await reader.getRun(runId)).images[0].preparedDisplay).toEqual(
        response
      );
      expect(observed).toHaveLength(1);
      expect(observed[0]).toMatchObject({
        url: "/prepare-review",
        bytes: source,
        headers: {
          "x-camera-id": cameraId,
          "x-prepared-sha256": response.preparedSha256,
        },
      });
      expect(
        JSON.parse(observed[0].headers["x-detection-areas"] as string).frameSize
      ).toEqual({ width: 400, height: 200 });
      badDigest = true;
      const bad = (
        await new OpenaiCameraTrialArchive(archive.root, endpoint).getRun(runId)
      ).images[0];
      expect(bad).not.toHaveProperty("preparedDisplay");
      expect(bad.sourceLanePolygons).toHaveLength(2);
      expect(observed).toHaveLength(2);
    } finally {
      await new Promise<void>((resolve) => detector.close(() => resolve()));
      await archive.cleanup();
    }
  });

  // expose original image outlines only from matching frozen source coordinates
  it("projects only retained lane identities and exclusions into source pixels", async () => {
    const archive = await fixture();
    try {
      const owner = new OpenaiCameraTrialArchive(archive.root);
      const points = [
        [40, 20],
        [200, 40],
        [400, 80],
      ];
      expect((await owner.getRun(runId)).images[0]).toMatchObject({
        sourceLanePolygons: [
          { laneId: "front", points },
          { laneId: "back", points },
        ],
        sourceExcludedPolygons: [points],
      });
      expect((await owner.getRun(idleId)).images[0]).not.toHaveProperty(
        "sourceLanePolygons"
      );
      expect((await owner.status()).runs[1]).not.toHaveProperty(
        "sourceLanePolygons"
      );
    } finally {
      await archive.cleanup();
    }
  });

  // missing overlay provenance must not affect access to the retained image pair
  it("omits original image outlines when frozen hashes or source dimensions do not match", async () => {
    const archive = await fixture(399);
    try {
      const mismatch = await new OpenaiCameraTrialArchive(archive.root).getRun(
        runId
      );
      expect(mismatch.images[0]).not.toHaveProperty("sourceLanePolygons");
      expect(mismatch.images[0]).not.toHaveProperty("sourceExcludedPolygons");
      const prior = await readFile(archive.annotationsFile);
      // use a correct dimension without the manifest digest to detect an unverified fallback
      await write(
        archive.annotationsFile,
        prior.toString("utf8").replace('"width":399', '"width":400')
      );
      const corrupted = await new OpenaiCameraTrialArchive(archive.root).getRun(
        runId
      );
      expect(corrupted.images[0]).not.toHaveProperty("sourceLanePolygons");
      expect(corrupted.images[0]).not.toHaveProperty("sourceExcludedPolygons");
      expect(corrupted.images[0]).toMatchObject({ laneIds: ["front", "back"] });
    } finally {
      await archive.cleanup();
    }
  });

  // the owner-mounted route saves and retrieves labels without opening manual inference
  it("serves and persists complete trial reviews on the private API", async () => {
    const archive = await fixture();
    try {
      const app = express();
      app.use(express.json());
      app.use(
        "/private",
        createCameraDetectionAiRouter({
          trialArchive: new OpenaiCameraTrialArchive(archive.root),
        })
      );
      await request(app)
        .get("/private/ai?limit=1")
        .expect(200)
        .expect(({ body }) => {
          expect(body.runs).toMatchObject([{ runId: idleId, imageCount: 0 }]);
        });
      await request(app).post("/private/ai/runs").send({}).expect(409);
      await request(app)
        .post("/private/ai/trial-reviews")
        .send({ ...review, labels: [] })
        .expect(400);
      const { body: saved } = await request(app)
        .post("/private/ai/trial-reviews")
        .send(review)
        .expect("Cache-Control", "no-store")
        .expect(200);
      expect(saved).toMatchObject({ ...review, runStartedAt: startedAt });
      await request(app)
        .get("/private/ai/trial-reviews")
        .expect("Cache-Control", "no-store")
        .expect(200, { generation, frames: [saved], unreviewedFrames: [] });
    } finally {
      await archive.cleanup();
    }
  });

  // status selects real reviewable images and artifacts are exact retained bytes
  it("pages native history by reviewable frame count and returns exact artifacts", async () => {
    const archive = await fixture();
    try {
      const owner = new OpenaiCameraTrialArchive(archive.root);
      const page = await owner.status(undefined, 1);
      expect(page.runs).toMatchObject([{ runId: idleId, imageCount: 0 }]);
      expect(page.nextCursor).toBeTruthy();
      expect((await owner.status(page.nextCursor!)).runs).toMatchObject([
        { runId, imageCount: 1 },
      ]);
      expect(await owner.getRun(runId)).toMatchObject({
        images: [{ laneIds: ["front", "back"] }],
      });
      expect((await owner.readArtifact(runId, artifactId)).bytes).toEqual(
        source
      );
    } finally {
      await archive.cleanup();
    }
  });

  // both processes see a durable immutable winner even when submitting together
  it("atomically saves blind reviews and restores them through a new archive reader", async () => {
    const archive = await fixture();
    try {
      const first = new OpenaiCameraTrialArchive(archive.root);
      const second = new OpenaiCameraTrialArchive(archive.root);
      const before = await readFile(archive.indexFile);
      expect(await first.trialReviews()).toEqual({
        generation,
        frames: [],
        unreviewedFrames: [identity],
      });
      const [saved, replay] = await Promise.all([
        first.saveTrialReview(review),
        second.saveTrialReview({
          ...review,
          labels: [...review.labels].reverse(),
        }),
      ]);
      expect(saved).toMatchObject({ ...review, runStartedAt: startedAt });
      expect(replay).toEqual(saved);
      await expect(
        second.saveTrialReview({
          ...review,
          labels: [
            { ...review.labels[0], humanOccupancy: "full" },
            review.labels[1],
          ],
        })
      ).rejects.toHaveProperty("status", 409);
      const restarted = new OpenaiCameraTrialArchive(archive.root);
      expect(await restarted.trialReviews()).toEqual({
        generation,
        frames: [saved],
        unreviewedFrames: [],
      });
      expect(await readFile(archive.indexFile)).toEqual(before);
    } finally {
      await archive.cleanup();
    }
  });

  // neither incomplete labels nor modified image bytes can become a blind review
  it("rejects malformed, stale, or mismatched review evidence", async () => {
    const archive = await fixture();
    try {
      const owner = new OpenaiCameraTrialArchive(archive.root);
      await expect(
        owner.saveTrialReview({ ...review, reviewedAt: "browser timestamp" })
      ).rejects.toHaveProperty("status", 400);
      await expect(
        owner.saveTrialReview({
          ...review,
          labels: [review.labels[0], review.labels[0]],
        })
      ).rejects.toHaveProperty("status", 400);
      await expect(
        owner.saveTrialReview({ ...review, generation: "f".repeat(32) })
      ).rejects.toHaveProperty("status", 409);
      await expect(
        owner.saveTrialReview({ ...review, preparedSha256: "f".repeat(64) })
      ).rejects.toHaveProperty("status", 400);
      await write(archive.sourceFile, Buffer.from("tampered evidence"));
      await expect(owner.saveTrialReview(review)).rejects.toHaveProperty(
        "status",
        503
      );
      expect((await owner.trialReviews()).frames).toEqual([]);
    } finally {
      await archive.cleanup();
    }
  });

  // retain the expired evidence under every supported halt reason without spending a reservation
  it.each([
    ["operator_stop", "reserved"],
    ["deadline", "reserved"],
    ["storage_failure", "reserved"],
    ["configuration_mismatch", "reserved"],
    ["budget_exhausted", null],
    ["usage_invalid", "outcome_unknown"],
    ["provider_outcome_unknown", "outcome_unknown"],
    ["runtime_failure", "reserved"],
  ] as const)(
    "admits expired %s trials without modifying the ledger",
    async (haltReason, reservationStatus) => {
      const archive = await fixture();
      try {
        await write(archive.journalFile, {
          ...archive.journal,
          status: "halted",
          haltReason,
          ticks: [claimedTick],
          reservedNanoUsd: reservationStatus ? reservation.amountNanoUsd : 0,
          reservations: reservationStatus
            ? [{ ...reservation, status: reservationStatus }]
            : [],
        });
        const bytes = await readFile(archive.journalFile);
        const owner = new OpenaiCameraTrialArchive(archive.root);
        expect(await owner.status()).toMatchObject({
          configured: false,
          automaticEnabled: false,
          activeRunId: null,
        });
        expect((await owner.trialReviews()).unreviewedFrames).toEqual([
          identity,
        ]);
        expect(await owner.saveTrialReview(review)).toMatchObject(identity);
        expect(await readFile(archive.journalFile)).toEqual(bytes);
      } finally {
        await archive.cleanup();
      }
    }
  );

  // never admit live, contradictory or unverifiable ledger state for label publication
  it.each([
    { status: "waiting" },
    { status: "active" },
    { status: "halted", haltReason: "not-a-native-reason" },
    {
      status: "halted",
      haltReason: "operator_stop",
      reservedNanoUsd: 550_000_000,
    },
    {
      status: "halted",
      haltReason: "operator_stop",
      reservedNanoUsd: reservation.amountNanoUsd,
      ticks: [claimedTick],
      reservations: [{ ...reservation, status: ["reserved"] }],
    },
    { status: "completed", spentNanoUsd: 1 },
    { status: "completed", haltReason: "runtime_failure" },
  ])("rejects non-reviewable journal state %j", async (override) => {
    const archive = await fixture();
    try {
      await write(archive.journalFile, { ...archive.journal, ...override });
      const owner = new OpenaiCameraTrialArchive(archive.root);
      await expect(owner.status()).rejects.toHaveProperty("status", 503);
      await expect(owner.trialReviews()).rejects.toHaveProperty("status", 503);
      await expect(owner.saveTrialReview(review)).rejects.toHaveProperty(
        "status",
        503
      );
    } finally {
      await archive.cleanup();
    }
  });

  // elapsed wall time remains part of the read-only terminal fence
  it("rejects a terminal journal whose fixed trial window has not elapsed", async () => {
    const archive = await fixture();
    try {
      const startAtMs = Math.floor(Date.now() / 300_000) * 300_000;
      const window = { startAtMs, endAtMs: startAtMs + 86_400_000 };
      await write(archive.manifestFile, { ...archive.manifest, ...window });
      await write(archive.journalFile, { ...archive.journal, ...window });
      const owner = new OpenaiCameraTrialArchive(archive.root);
      await expect(owner.trialReviews()).rejects.toHaveProperty("status", 503);
    } finally {
      await archive.cleanup();
    }
  });

  // exact aliases share a ticket while changed source bytes remain independently reviewable
  it("returns unique unsaved exact pairs and removes every alias on save", async () => {
    const archive = await fixture();
    try {
      const index = JSON.parse(await readFile(archive.indexFile, "utf8"));
      const original = index.runs[0];
      const [image] = original.images;
      const aliasId = "1".repeat(32);
      const alteredId = "2".repeat(32);
      const alteredSourceHash = "3".repeat(64);
      const secondSlot = {
        startedAt: startedAt + 300_000,
        completedAt: startedAt + 301_000,
      };
      index.runs.push(
        { ...original, ...secondSlot, runId: aliasId },
        {
          ...original,
          runId: alteredId,
          images: [
            {
              ...image,
              source: { ...image.source, sha256: alteredSourceHash },
            },
          ],
        },
        {
          ...original,
          ...secondSlot,
          runId: "4".repeat(32),
          status: "interrupted",
        },
        {
          ...original,
          ...secondSlot,
          runId: "5".repeat(32),
          images: [
            {
              ...image,
              dimensions: { ...image.dimensions, width: 0 },
            },
          ],
        }
      );
      await write(archive.indexFile, index);
      const owner = new OpenaiCameraTrialArchive(archive.root);
      const distinct = {
        ...identity,
        runId: alteredId,
        sourceSha256: alteredSourceHash,
      };
      expect((await owner.trialReviews()).unreviewedFrames).toEqual([
        { ...identity, runId: aliasId },
        distinct,
      ]);
      await owner.saveTrialReview(review);
      expect((await owner.trialReviews()).unreviewedFrames).toEqual([distinct]);
    } finally {
      await archive.cleanup();
    }
  });

  // overfull legacy archives remain readable without exposing a biased partial pool
  it.each([1024, 1025])(
    "keeps history readable with %s unique pairs",
    async (count) => {
      const archive = await fixture();
      try {
        const index = JSON.parse(await readFile(archive.indexFile, "utf8"));
        const original = index.runs[0];
        const [image] = original.images;
        const cameraIds = [
          "9161",
          "9164",
          "9166",
          "9172",
          "9174",
          "9175",
          "9394",
          "9728",
        ];
        await write(archive.manifestFile, { ...archive.manifest, cameraIds });
        // create metadata only because the cap is checked before any image replay or write
        for (let offset = 1; offset < count; offset += cameraIds.length) {
          index.runs.push({
            ...original,
            runId: offset.toString(16).padStart(32, "0"),
            images: cameraIds
              .slice(0, count - offset)
              .map((cameraId, position) => ({
                ...image,
                cameraId,
                source: {
                  ...image.source,
                  sha256: (offset + position).toString(16).padStart(64, "0"),
                },
              })),
          });
        }
        await write(archive.indexFile, index);
        const owner = new OpenaiCameraTrialArchive(archive.root);
        expect((await owner.readArtifact(runId, artifactId)).bytes).toEqual(
          source
        );
        expect(await owner.status()).toMatchObject({ storageAvailable: true });
        // the writable namespace admits the complete bound or explains its unavailability
        if (count === 1024) {
          expect((await owner.trialReviews()).unreviewedFrames).toHaveLength(
            count
          );
        } else {
          await expect(owner.trialReviews()).rejects.toHaveProperty(
            "status",
            503
          );
          await expect(owner.saveTrialReview(review)).rejects.toHaveProperty(
            "status",
            503
          );
        }
      } finally {
        await archive.cleanup();
      }
    }
  );

  // use the total archive capacity, not the smaller safe budget for future history writes
  it.each([0, 1])(
    "preserves history with %s bytes of review reserve missing",
    async (missing) => {
      const archive = await fixture();
      try {
        const indexBytes = (await readFile(archive.indexFile)).length;
        await write(archive.manifestFile, {
          ...archive.manifest,
          historyLimitBytes:
            indexBytes +
            source.length +
            prepared.length +
            16 * 1024 * 1024 -
            missing,
        });
        const owner = new OpenaiCameraTrialArchive(archive.root);
        expect((await owner.readArtifact(runId, artifactId)).bytes).toEqual(
          source
        );
        // only the exact reserve boundary supports new review metadata
        if (missing === 0) {
          expect((await owner.trialReviews()).unreviewedFrames).toEqual([
            identity,
          ]);
        } else {
          await expect(owner.trialReviews()).rejects.toHaveProperty(
            "status",
            503
          );
          await expect(owner.saveTrialReview(review)).rejects.toHaveProperty(
            "status",
            503
          );
        }
      } finally {
        await archive.cleanup();
      }
    }
  );
});
