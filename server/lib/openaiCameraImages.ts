import { createHash } from "node:crypto";

import type {
  OpenaiCameraPixelBounds,
  OpenaiCameraPreparedSection,
} from "shared/contracts/openaiCameraDiagnostics";

import type {
  OpenaiCameraDefinition,
  PreparedOpenaiCameraImage,
} from "./openaiCameraTypes";

export interface OpenaiCameraPreparedFrame {
  image: PreparedOpenaiCameraImage;
  frameToken: string;
  frameUpdatedAt: number | null;
  source?: {
    bytes: Buffer;
    contentType: "image/jpeg" | "image/png";
  };
}

interface ImageClientOptions {
  endpoint: string;
  fetchImpl?: typeof fetch;
  timeoutMs?: number;
}

const MAX_IMAGE_BYTES = 8 * 1024 * 1024;
const MAX_PREPARED_BYTES = 16 * 1024 * 1024;
const MAX_PREPARED_SECTIONS = 128;

// surface only generated actionable preparation errors without upstream details
export class OpenaiCameraPreparationError extends Error {
  readonly status = 422;
}

// recognize the processor's bounded source-geometry rejection without trusting arbitrary text
const frameSizeMismatch = async (
  response: Response
): Promise<string | null> => {
  try {
    const body: unknown = JSON.parse(
      (await readBoundedBody(response, 4_096)).toString("utf8")
    );
    // reject non-object and unexpected error envelopes
    if (
      !body ||
      typeof body !== "object" ||
      !("detail" in body) ||
      typeof body.detail !== "string"
    ) {
      return null;
    }
    const match =
      /^frameSize does not match decoded image dimensions \(([1-9]\d{0,4})x([1-9]\d{0,4}) expected, ([1-9]\d{0,4})x([1-9]\d{0,4}) received\)$/.exec(
        body.detail
      );
    // accept only dimensions supported by the existing preparation contract
    if (!match || match.slice(1).some((value) => Number(value) > 20_000)) {
      return null;
    }
    return `Saved camera size ${match[1]}×${match[2]} does not match the current image ${match[3]}×${match[4]}. Refresh this camera, then Save before previewing again.`;
  } catch {
    return null;
  }
};

// recognize half-open integer edges inside one raster
const isHalfOpenRectangle = (
  value: unknown,
  width: number,
  height: number
): value is OpenaiCameraPixelBounds => {
  // require ordered contained edges with positive area
  if (
    !Array.isArray(value) ||
    value.length !== 4 ||
    !value.every(Number.isSafeInteger)
  ) {
    return false;
  }
  const [left, top, right, bottom] = value;
  return (
    left >= 0 &&
    top >= 0 &&
    left < right &&
    top < bottom &&
    right <= width &&
    bottom <= height
  );
};

// test whether two half-open pixel rectangles share any pixels
const rectanglesOverlap = (
  left: OpenaiCameraPixelBounds,
  right: OpenaiCameraPixelBounds
): boolean =>
  left[0] < right[2] &&
  left[2] > right[0] &&
  left[1] < right[3] &&
  left[3] > right[1];

// validate optional independently rotated packed-region metadata
const isPreparedSections = (
  value: unknown,
  laneIds: string[],
  sourceWidth: number,
  sourceHeight: number,
  width: number,
  height: number
): value is OpenaiCameraPreparedSection[] => {
  // preserve legacy processors that omit packed-region metadata
  if (value === undefined) {
    return true;
  }
  // bound metadata count before nested validation
  if (
    !Array.isArray(value) ||
    value.length === 0 ||
    value.length > MAX_PREPARED_SECTIONS
  ) {
    return false;
  }
  const laneOrder = new Map(laneIds.map((laneId, index) => [laneId, index]));
  const coveredLaneIds = new Set<string>();
  const packedBounds: OpenaiCameraPixelBounds[] = [];
  // validate every component against source and packed rasters
  for (const section of value) {
    if (!section || typeof section !== "object" || Array.isArray(section)) {
      return false;
    }
    const candidate = section as Record<string, unknown>;
    const sectionLaneIds = candidate.laneIds;
    // require a unique non-empty subset in original lane order
    if (
      !Array.isArray(sectionLaneIds) ||
      sectionLaneIds.length === 0 ||
      new Set(sectionLaneIds).size !== sectionLaneIds.length ||
      sectionLaneIds.some(
        (laneId) => typeof laneId !== "string" || !laneOrder.has(laneId)
      ) ||
      sectionLaneIds.some(
        (laneId, index) =>
          index > 0 &&
          laneOrder.get(laneId as string)! <=
            laneOrder.get(sectionLaneIds[index - 1] as string)!
      )
    ) {
      return false;
    }
    // require contained integer rectangles and a bounded component angle
    if (
      !isHalfOpenRectangle(candidate.sourceBounds, sourceWidth, sourceHeight) ||
      !isHalfOpenRectangle(candidate.packedBounds, width, height) ||
      typeof candidate.rotationDegrees !== "number" ||
      !Number.isFinite(candidate.rotationDegrees) ||
      candidate.rotationDegrees < -180 ||
      candidate.rotationDegrees > 180
    ) {
      return false;
    }
    // forbid packed panels from sharing output pixels
    if (
      packedBounds.some((bounds) =>
        rectanglesOverlap(
          bounds,
          candidate.packedBounds as OpenaiCameraPixelBounds
        )
      )
    ) {
      return false;
    }
    packedBounds.push(candidate.packedBounds);
    // record component coverage for the global lane contract
    for (const laneId of sectionLaneIds as string[]) {
      coveredLaneIds.add(laneId);
    }
  }
  return laneIds.every((laneId) => coveredLaneIds.has(laneId));
};

// bound trusted-origin responses before decoding or retaining image bytes
const readBoundedBody = async (
  response: Response,
  limit: number
): Promise<Buffer> => {
  // reject missing and explicitly oversized bodies
  if (
    !response.body ||
    Number(response.headers.get("content-length")) > limit
  ) {
    await response.body?.cancel();
    throw new Error("Camera image response exceeds the size limit");
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  // enforce the bound even when content-length is absent
  while (true) {
    const { done, value } = await reader.read();
    // finish the bounded stream
    if (done) {
      break;
    }
    size += value.length;
    // stop an oversized chunked response
    if (size > limit) {
      await reader.cancel();
      throw new Error("Camera image response exceeds the size limit");
    }
    chunks.push(value);
  }
  return Buffer.concat(chunks);
};

// keep image preparation independent of both YOLO and model inference
export class OpenaiCameraImageClient {
  private options: ImageClientOptions;

  // retain explicit server-only preprocessor configuration
  constructor(options: ImageClientOptions) {
    const endpoint = new URL(options.endpoint);
    // allow private HTTP services but never non-http transports
    if (
      !["http:", "https:"].includes(endpoint.protocol) ||
      endpoint.username ||
      endpoint.password
    ) {
      throw new Error("Invalid camera preprocessor endpoint");
    }
    this.options = options;
  }

  // fetch and prepare one reviewed image without archiving raw bytes
  async prepare(
    definition: OpenaiCameraDefinition,
    cancellation: AbortSignal
  ): Promise<OpenaiCameraPreparedFrame> {
    const url = new URL(definition.config.imageUrl);
    // keep camera fetches within the canonical upstream origin
    if (
      url.protocol !== "https:" ||
      url.hostname !== "images.wsdot.wa.gov" ||
      url.port ||
      url.username ||
      url.password
    ) {
      throw new Error("Camera image must use the WSDOT image origin");
    }
    const fetchImpl = this.options.fetchImpl ?? fetch;
    const signal = AbortSignal.any([
      cancellation,
      AbortSignal.timeout(this.options.timeoutMs ?? 15_000),
    ]);
    const response = await fetchImpl(url.href, { redirect: "error", signal });
    // never classify a source failure as an empty lane
    if (!response.ok) {
      throw new Error(`Camera image HTTP ${response.status}`);
    }
    const raw = await readBoundedBody(response, MAX_IMAGE_BYTES);
    const contentType = (response.headers.get("content-type") ?? "image/jpeg")
      .split(";", 1)[0]
      .trim()
      .toLowerCase();
    // retain only browser-safe image types in diagnostic evidence
    if (contentType !== "image/jpeg" && contentType !== "image/png") {
      throw new Error("Camera image content type is unsupported");
    }
    const modified = Date.parse(response.headers.get("last-modified") ?? "");
    const frameToken = createHash("sha256")
      .update(response.headers.get("etag") ?? "")
      .update(response.headers.get("last-modified") ?? "")
      .update(raw)
      .digest("hex");
    const preparedResponse = await fetchImpl(this.options.endpoint, {
      method: "POST",
      redirect: "error",
      signal,
      headers: {
        "Content-Type": contentType,
        "X-Camera-Id": definition.cameraId,
        "X-Detection-Areas": JSON.stringify({
          allowedAreas: definition.config.allowedAreas,
          excludedAreas: definition.config.excludedAreas,
          frameSize: definition.config.frameSize,
        }),
      },
      body: Uint8Array.from(raw).buffer,
    });
    // reject preprocessing failures before any paid call
    if (!preparedResponse.ok) {
      // make stale geometry actionable without weakening the source-size check
      if (preparedResponse.status === 400) {
        const mismatch = await frameSizeMismatch(preparedResponse);
        // keep unrecognized processor failures private
        if (mismatch) {
          throw new OpenaiCameraPreparationError(mismatch);
        }
      }
      throw new Error(`Camera preprocessor HTTP ${preparedResponse.status}`);
    }
    const body: unknown = JSON.parse(
      (await readBoundedBody(preparedResponse, MAX_PREPARED_BYTES)).toString(
        "utf8"
      )
    );
    // require the declared processor contract
    if (!body || typeof body !== "object" || Array.isArray(body)) {
      throw new Error("Malformed camera preprocessor response");
    }
    const candidate = body as Record<string, unknown>;
    const laneIds = definition.config.allowedAreas.map((area) => area.id);
    // avoid claiming one uniform transform for independently rotated panels
    const hasInvalidPackedRotation =
      Array.isArray(candidate.sections) &&
      candidate.sections.length > 1 &&
      candidate.rotationDegrees !== 0;
    const dimensions = [
      candidate.width,
      candidate.height,
      candidate.sourceWidth,
      candidate.sourceHeight,
    ];
    // verify geometry, fingerprint, image bytes and ordered marker identities
    if (
      !dimensions.every(
        (value) =>
          typeof value === "number" &&
          Number.isSafeInteger(value) &&
          value > 0 &&
          value <= 20_000
      ) ||
      typeof candidate.rotationDegrees !== "number" ||
      !Number.isFinite(candidate.rotationDegrees) ||
      typeof candidate.fingerprint !== "string" ||
      !/^[a-f0-9]{64}$/.test(candidate.fingerprint) ||
      typeof candidate.imageBase64 !== "string" ||
      !/^[A-Za-z0-9+/]+={0,2}$/.test(candidate.imageBase64) ||
      candidate.imageBase64.length > MAX_PREPARED_BYTES ||
      !Buffer.from(candidate.imageBase64, "base64")
        .subarray(0, 8)
        .equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])) ||
      !Array.isArray(candidate.laneIds) ||
      candidate.laneIds.length !== laneIds.length ||
      new Set(candidate.laneIds).size !== laneIds.length ||
      candidate.laneIds.some(
        (id, index) => typeof id !== "string" || id !== laneIds[index]
      ) ||
      !isPreparedSections(
        candidate.sections,
        laneIds,
        candidate.sourceWidth as number,
        candidate.sourceHeight as number,
        candidate.width as number,
        candidate.height as number
      ) ||
      hasInvalidPackedRotation
    ) {
      throw new Error("Malformed camera preprocessor response");
    }
    return {
      frameToken,
      frameUpdatedAt: Number.isFinite(modified) ? modified : null,
      source: {
        bytes: Buffer.from(raw),
        contentType,
      },
      image: {
        ...(candidate as unknown as PreparedOpenaiCameraImage),
        cameraId: definition.cameraId,
      },
    };
  }
}
