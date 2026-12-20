import { createHash } from "node:crypto";
import { lookup } from "node:dns";
import {
  type IncomingMessage,
  request as httpRequest,
  type RequestOptions,
} from "node:http";
import { request as httpsRequest } from "node:https";
import { isIP } from "node:net";

import type {
  OpenaiCameraPreparedDisplay,
  OpenaiDiagnosticImage,
} from "shared/contracts/openaiCameraDiagnostics";
import { isObject } from "shared/lib/objects";

const MAX_SOURCE_BYTES = 8 * 1024 * 1024;
const MAX_RESPONSE_BYTES = 2 * 1024 * 1024;
const MAX_PNG_BYTES = 1024 * 1024;
const MAX_CACHE_BYTES = 8 * 1024 * 1024;
const MAX_CACHE_ENTRIES = 16;
const MAX_PENDING = 16;
const MAX_RING_COUNT = 512;
const MAX_POINT_COUNT = 16_384;
const MAX_DIMENSION = 20_000;
const PNG_SIGNATURE = Buffer.from("89504e470d0a1a0a", "hex");

type ReplayBinding = Pick<
  OpenaiCameraPreparedDisplay,
  "sourceSha256" | "preparedSha256" | "width" | "height"
> & {
  laneIds: string[];
};

type PreparedReplay = { display: OpenaiCameraPreparedDisplay; size: number };

// accept loopback and private service addresses, never a public detector target
const isPrivateAddress = (address: string): boolean => {
  const family = isIP(address);
  // limit verified IPv4 to loopback and the private service ranges
  if (family === 4) {
    const [first, second] = address.split(".").map(Number);
    return (
      first === 127 ||
      first === 10 ||
      (first === 172 && second >= 16 && second <= 31) ||
      (first === 192 && second === 168)
    );
  }
  return (
    family === 6 &&
    (address === "::1" || /^[fF][cCdD][\da-fA-F]{2}:/u.test(address))
  );
};

// allow only the fixed sibling of a configured preparation or detector endpoint
const reviewEndpoint = (configured?: string) => {
  // missing configuration has no replay capability
  if (!configured) {
    return undefined;
  }
  try {
    const url = new URL(configured);
    const host = url.hostname.replace(/^\[|\]$/gu, "");
    // reject public literals, credentials, queries, and arbitrary processor paths
    if (
      !["http:", "https:"].includes(url.protocol) ||
      url.username ||
      url.password ||
      url.search ||
      url.hash ||
      url.port === "0" ||
      !["/prepare", "/prepare/", "/detect", "/detect/"].includes(
        url.pathname
      ) ||
      (isIP(host) !== 0 && !isPrivateAddress(host))
    ) {
      return undefined;
    }
    url.pathname = "/prepare-review";
    return url;
  } catch {
    return undefined;
  }
};

// post only to the pinned private socket with bounded response buffering
const replay = (
  url: URL,
  bytes: Buffer,
  headers: Record<string, string>,
  signal: AbortSignal
) =>
  new Promise<Buffer>((resolve, reject) => {
    // the Node socket option keeps lookup on one explicitly pinned address
    const options: RequestOptions & { autoSelectFamily: false } = {
      method: "POST",
      agent: false,
      autoSelectFamily: false,
      signal,
      headers: { ...headers, "content-length": String(bytes.length) },
      // connect to exactly one resolved private address, not a later DNS result
      lookup(hostname, _options, callback) {
        lookup(hostname, { all: true }, (error, addresses) => {
          const approved = addresses?.find(({ address }) =>
            isPrivateAddress(address)
          );
          // no public resolution or DNS failure may receive archive bytes
          if (!approved) {
            callback(
              error ?? new Error("Camera review detector is unavailable"),
              "",
              0
            );
            return;
          }
          callback(null, approved.address, approved.family);
        });
      },
    };
    // capture the bounded reply without introducing a transport override
    const receive = (response: IncomingMessage) => {
      // consume only a successful, uncoded, bounded JSON response
      if (
        response.statusCode !== 200 ||
        !/^application\/json(?:;|$)/iu.test(
          response.headers["content-type"] ?? ""
        ) ||
        response.headers["content-encoding"] !== undefined ||
        Number(response.headers["content-length"]) > MAX_RESPONSE_BYTES
      ) {
        response.destroy();
        reject(
          new Error("Camera review detector returned an invalid response")
        );
        return;
      }
      let length = 0;
      const chunks: Buffer[] = [];
      response.on("error", reject);
      response.on("aborted", () =>
        reject(new Error("Camera review detector disconnected"))
      );
      // check the streamed size independently of the declared content length
      response.on("data", (chunk: Buffer) => {
        length += chunk.length;
        // stop before allocating more than the fixed response budget
        if (length > MAX_RESPONSE_BYTES) {
          response.destroy();
          reject(new Error("Camera review response exceeded its size limit"));
          return;
        }
        chunks.push(chunk);
      });
      response.on("end", () => resolve(Buffer.concat(chunks, length)));
    };
    const call =
      url.protocol === "https:"
        ? httpsRequest(url, options, receive)
        : httpRequest(url, options, receive);
    call.on("error", reject);
    call.end(bytes);
  });

// admit only the same dimensions carried by both the PNG and archived prepared image
const matchesPng = (
  image: unknown,
  width: number,
  height: number
): image is string => {
  // validate bounded canonical base64 before decoding
  if (
    typeof image !== "string" ||
    image.length > Math.ceil(MAX_PNG_BYTES / 3) * 4
  ) {
    return false;
  }
  const png = Buffer.from(image, "base64");
  return (
    png.length >= 33 &&
    png.length <= MAX_PNG_BYTES &&
    png.toString("base64") === image &&
    png.subarray(0, 8).equals(PNG_SIGNATURE) &&
    png.readUInt32BE(8) === 13 &&
    png.toString("ascii", 12, 16) === "IHDR" &&
    png.readUInt32BE(16) === width &&
    png.readUInt32BE(20) === height
  );
};

// validate the exact response against the frozen retained pair and lane order
const parseReplay = (
  bytes: Buffer,
  expected: ReplayBinding
): PreparedReplay | undefined => {
  const value: unknown = JSON.parse(bytes.toString("utf8"));
  // reject unrelated processor data, partial identities, and malformed images
  if (
    !isObject(value) ||
    Object.keys(value).length !== 6 ||
    value.sourceSha256 !== expected.sourceSha256 ||
    value.preparedSha256 !== expected.preparedSha256 ||
    value.width !== expected.width ||
    value.height !== expected.height ||
    !matchesPng(value.imageBase64, expected.width, expected.height) ||
    !Array.isArray(value.laneContours) ||
    value.laneContours.length !== expected.laneIds.length
  ) {
    return undefined;
  }
  let rings = 0;
  let points = 0;
  // every marker keeps the exact stored lane order without duplicate identities
  for (const [index, lane] of value.laneContours.entries()) {
    // empty contour arrays are valid for a fully excluded visible mask
    if (
      !isObject(lane) ||
      Object.keys(lane).length !== 2 ||
      lane.laneId !== expected.laneIds[index] ||
      !Array.isArray(lane.contours)
    ) {
      return undefined;
    }
    rings += lane.contours.length;
    // cap disconnected geometry before traversing every contour
    if (rings > MAX_RING_COUNT) {
      return undefined;
    }
    // enforce valid native pixel-square bounds for every vertex
    for (const contour of lane.contours as unknown[]) {
      // reject incomplete loops and oversized vertex inventories
      if (
        !Array.isArray(contour) ||
        contour.length < 3 ||
        (points += contour.length) > MAX_POINT_COUNT
      ) {
        return undefined;
      }
      // require finite integer pixel edges inside the full packed raster
      if (
        !contour.every(
          (point: unknown) =>
            Array.isArray(point) &&
            point.length === 2 &&
            Number.isSafeInteger(point[0]) &&
            Number.isSafeInteger(point[1]) &&
            point[0] >= 0 &&
            point[0] <= expected.width &&
            point[1] >= 0 &&
            point[1] <= expected.height
        )
      ) {
        return undefined;
      }
    }
  }
  return { display: value as OpenaiCameraPreparedDisplay, size: bytes.length };
};

// retain a small memory-only archive replay window under two parallel processor requests
export class OpenaiCameraTrialPreparedDisplay {
  private readonly endpoint?: URL;
  private readonly cache = new Map<string, PreparedReplay>();
  private readonly pending = new Map<
    string,
    Promise<OpenaiCameraPreparedDisplay | undefined>
  >();

  private readonly workers: [Promise<void>, Promise<void>] = [
    Promise.resolve(),
    Promise.resolve(),
  ];

  private nextWorker = 0;
  private cacheBytes = 0;

  // establish the replay capability once from server configuration
  constructor(configured?: string) {
    this.endpoint = reviewEndpoint(configured);
  }

  // resolve one frozen pair, sharing requests and never writing clean bytes to disk
  get(
    image: OpenaiDiagnosticImage,
    camera: unknown,
    readSource: () => Promise<Buffer>,
    signal: AbortSignal
  ):
    | Promise<OpenaiCameraPreparedDisplay | undefined>
    | OpenaiCameraPreparedDisplay
    | undefined {
    const { endpoint } = this;
    const {
      source,
      prepared,
      width,
      height,
      laneIds,
      sourceWidth,
      sourceHeight,
    } = image;
    // only complete, matching archive frames can replay the frozen processor recipe
    if (
      !endpoint ||
      !source ||
      !prepared ||
      source.size > MAX_SOURCE_BYTES ||
      !["image/jpeg", "image/png"].includes(source.contentType) ||
      typeof width !== "number" ||
      !Number.isSafeInteger(width) ||
      width <= 0 ||
      width > MAX_DIMENSION ||
      typeof height !== "number" ||
      !Number.isSafeInteger(height) ||
      height <= 0 ||
      height > MAX_DIMENSION ||
      !laneIds?.length ||
      laneIds.length > 64 ||
      !isObject(camera) ||
      !isObject(camera.frameSize) ||
      sourceWidth !== camera.frameSize.width ||
      sourceHeight !== camera.frameSize.height ||
      !Array.isArray(camera.allowedAreas) ||
      camera.allowedAreas.length !== laneIds.length ||
      !camera.allowedAreas.every(
        (area: unknown, index: number) =>
          isObject(area) && area.id === laneIds[index]
      ) ||
      !Array.isArray(camera.excludedAreas)
    ) {
      return undefined;
    }
    const key = JSON.stringify([
      image.cameraId,
      source.sha256,
      prepared.sha256,
    ]);
    const cached = this.cache.get(key);
    // touch the cached result without reloading any retained frame bytes
    if (cached) {
      this.cache.delete(key);
      this.cache.set(key, cached);
      return cached.display;
    }
    const existing = this.pending.get(key);
    // coalesce overlapping owner requests for the same evidence
    if (existing) {
      return existing;
    }
    // bound both active and waiting replay jobs
    if (signal.aborted || this.pending.size >= MAX_PENDING) {
      return undefined;
    }
    const frozenHeader = JSON.stringify({
      allowedAreas: camera.allowedAreas,
      excludedAreas: camera.excludedAreas,
      frameSize: camera.frameSize,
    }).replace(
      /[\u007f-\uffff]/gu,
      (character) =>
        `\\u${character.charCodeAt(0).toString(16).padStart(4, "0")}`
    );
    // reserve room for the transport's remaining bounded headers
    if (Buffer.byteLength(frozenHeader) > 60 * 1024) {
      return undefined;
    }
    const worker = this.nextWorker++ % this.workers.length;
    const requested = this.workers[worker]
      .then(async () => {
        // the whole run shares a deadline so queued requests cannot multiply latency
        if (signal.aborted) {
          return undefined;
        }
        const bytes = await readSource();
        // only digest-matched retained bytes can cross this local service boundary
        if (
          bytes.length !== source.size ||
          createHash("sha256").update(bytes).digest("hex") !== source.sha256
        ) {
          return undefined;
        }
        const response = await replay(
          endpoint,
          bytes,
          {
            "content-type": source.contentType,
            "x-camera-id": image.cameraId,
            "x-detection-areas": frozenHeader,
            "x-prepared-sha256": prepared.sha256,
          },
          signal
        );
        const result = parseReplay(response, {
          sourceSha256: source.sha256,
          preparedSha256: prepared.sha256,
          width,
          height,
          laneIds,
        });
        // keep only verified responses in the bounded shared cache
        if (result) {
          this.remember(key, result);
        }
        return result?.display;
      })
      .catch(() => undefined)
      .finally(() => this.pending.delete(key));
    this.pending.set(key, requested);
    this.workers[worker] = requested.then(() => undefined);
    return requested;
  }

  // bound cached JSON bytes as well as the number of replayable pairs
  private remember(key: string, result: PreparedReplay) {
    this.cache.set(key, result);
    this.cacheBytes += result.size;
    // discard the least recently used replay until both budgets are satisfied
    while (
      this.cache.size > MAX_CACHE_ENTRIES ||
      this.cacheBytes > MAX_CACHE_BYTES
    ) {
      const oldest = this.cache.keys().next().value as string;
      this.cacheBytes -= this.cache.get(oldest)!.size;
      this.cache.delete(oldest);
    }
  }
}
