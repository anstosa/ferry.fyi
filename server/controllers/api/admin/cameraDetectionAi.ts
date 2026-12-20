import {
  type Request,
  type RequestHandler,
  type Response,
  Router,
} from "express";
import { isObject } from "shared/lib/objects";

import {
  createOpenaiCameraCropPreview,
  type OpenaiCameraDiagnosticsService,
  parseOpenaiDiagnosticRunRequest,
} from "~/lib/openaiCameraDiagnostics";
import { DiagnosticStoreError } from "~/lib/openaiCameraDiagnosticStore";
import { OpenaiCameraPreparationError } from "~/lib/openaiCameraImages";
import { OpenaiCameraTrialArchive } from "~/lib/openaiCameraTrialArchive";

import {
  createCameraDetectionDebuggerRateLimiter,
  getCameraDetectionDebuggerDetectorUrl,
} from "../cameraDetectionDebugger";
import { requireTypedConfirmation } from "./confirmation";

interface AiRouterOptions {
  service?: Pick<
    OpenaiCameraDiagnosticsService,
    "status" | "start" | "reset" | "getRun" | "readArtifact"
  >;
  annotationFile?: string;
  preprocessorEndpoint?: string;
  fetchImpl?: typeof fetch;
  rateLimiter?: RequestHandler;
  trialArchive?: OpenaiCameraTrialArchive;
}

// preserve the debugger's unwrapped json protocol under the normal api middleware
const json = (response: Response, status: number, payload: unknown): void => {
  response
    .status(status)
    .type("application/json")
    .end(`${JSON.stringify(payload)}\n`);
};

// keep storage paths and provider causes out of private browser errors too
const handled =
  (
    operation: (request: Request, response: Response) => Promise<void>
  ): RequestHandler =>
  async (request, response) => {
    try {
      await operation(request, response);
    } catch (error) {
      const expected =
        error instanceof DiagnosticStoreError ||
        error instanceof OpenaiCameraPreparationError;
      const status = expected ? error.status : 503;
      const message = expected
        ? error.message
        : "Camera diagnostic operation failed";
      json(response, status, { error: message });
    }
  };

// mount this router only inside the development owner-admin composition
export const createCameraDetectionAiRouter = (
  options: AiRouterOptions = {}
): Router => {
  const router = Router();
  // defend direct test composition as well as the owner-admin parent
  router.use((_request, response, next) => {
    response.set("Cache-Control", "no-store");
    next();
  });
  router.use(
    options.rateLimiter ??
      createCameraDetectionDebuggerRateLimiter({ limit: 120 })
  );
  const trialRoot = process.env.FERRY_LOCAL_CAMERA_AI_TRIAL_DIR?.trim();
  const trial =
    options.trialArchive ??
    (trialRoot
      ? new OpenaiCameraTrialArchive(
          trialRoot,
          options.preprocessorEndpoint ||
            process.env.OPENAI_CAMERA_PREPROCESSOR_ENDPOINT?.trim() ||
            getCameraDetectionDebuggerDetectorUrl()
        )
      : undefined);
  // keep normal manual evidence out of the completed trial's route view
  const requireTrial = () => {
    // only explicitly configured native archives accept human labels
    if (!trial) {
      throw new DiagnosticStoreError(
        503,
        "Trial review storage is unavailable"
      );
    }
    return trial;
  };
  // defer private service construction until an authenticated request reaches it
  const getService = async () =>
    options.service ??
    (await (
      await import("~/lib/openaiCameraDiagnosticRuntime")
    ).getOpenaiCameraDiagnosticsService());

  router.post(
    "/crop-preview",
    handled(async (request, response) => {
      // never accept draft geometry or arbitrary upstream image urls
      if (
        !isObject(request.body) ||
        Object.keys(request.body).length !== 1 ||
        typeof request.body.cameraId !== "string"
      ) {
        json(response, 400, { error: "Expected a saved camera ID only" });
        return;
      }
      const detector = new URL(getCameraDetectionDebuggerDetectorUrl());
      detector.pathname = detector.pathname.replace(/\/detect\/?$/, "/prepare");
      const preview = await createOpenaiCameraCropPreview(
        request.body.cameraId,
        {
          annotationFile: options.annotationFile,
          endpoint:
            options.preprocessorEndpoint ??
            (process.env.OPENAI_CAMERA_PREPROCESSOR_ENDPOINT?.trim() ||
              detector.href),
          fetchImpl: options.fetchImpl,
        }
      );
      json(response, 200, preview);
    })
  );
  router.get(
    "/ai",
    handled(async (request, response) => {
      const { cursor, limit } = request.query;
      // bound pagination before touching any private filesystem state
      if (
        Object.keys(request.query).some(
          (key) => !["cursor", "limit"].includes(key)
        ) ||
        (cursor !== undefined &&
          (typeof cursor !== "string" || cursor.length > 256)) ||
        (limit !== undefined &&
          (typeof limit !== "string" ||
            !/^\d+$/.test(limit) ||
            Number(limit) < 1 ||
            Number(limit) > 50))
      ) {
        json(response, 400, { error: "Invalid diagnostic history pagination" });
        return;
      }
      json(
        response,
        200,
        await (trial ?? (await getService())).status(
          typeof cursor === "string" ? cursor : undefined,
          typeof limit === "string" ? Number(limit) : undefined
        )
      );
    })
  );
  router.post(
    "/ai/runs",
    handled(async (request, response) => {
      // an archived trial never starts paid work or borrows the manual history
      if (trial) {
        throw new DiagnosticStoreError(
          409,
          "Manual diagnostic runs are unavailable during trial review"
        );
      }
      const runRequest = parseOpenaiDiagnosticRunRequest(request.body);
      json(response, 202, await (await getService()).start(runRequest));
    })
  );
  router.get(
    "/ai/runs/:runId",
    handled(async (request, response) => {
      json(
        response,
        200,
        await (trial ?? (await getService())).getRun(
          String(request.params.runId)
        )
      );
    })
  );
  router.get(
    "/ai/runs/:runId/artifacts/:artifactId",
    handled(async (request, response) => {
      const { bytes, artifact } = await (
        trial ?? (await getService())
      ).readArtifact(
        String(request.params.runId),
        String(request.params.artifactId)
      );
      const image = ["image/png", "image/jpeg"].includes(artifact.contentType);
      response.set("X-Content-Type-Options", "nosniff");
      response.set(
        "Content-Disposition",
        image ? "inline" : 'attachment; filename="camera-evidence.txt"'
      );
      response.set("Content-Length", String(bytes.length));
      response
        .type(image ? artifact.contentType : "text/plain; charset=utf-8")
        .end(bytes);
    })
  );
  router.post(
    "/ai/reset",
    requireTypedConfirmation({
      action: "reset-camera-ai-history",
      getTarget: () => "camera-ai-history:local",
    }),
    handled(async (_request, response) => {
      // archive and sidecar evidence cannot be reset through manual controls
      if (trial) {
        throw new DiagnosticStoreError(
          409,
          "Diagnostic history reset is unavailable during trial review"
        );
      }
      json(response, 200, await (await getService()).reset());
    })
  );
  // rehydrate only human labels from the archived trial's private sidecars
  router.get(
    "/ai/trial-reviews",
    handled(async (_request, response) => {
      json(response, 200, await requireTrial().trialReviews());
    })
  );
  // persist the complete blind review before replying
  router.post(
    "/ai/trial-reviews",
    handled(async (request, response) => {
      json(response, 200, await requireTrial().saveTrialReview(request.body));
    })
  );
  return router;
};
