import { OPENAI_CAMERA_PROMPT } from "./openaiCameraPrompt";
import type {
  OpenaiCameraImageResult,
  OpenaiCameraPromptImage,
  OpenaiCameraSectionResult,
} from "./openaiCameraTypes";

const OPENAI_RESPONSES_ENDPOINT = "https://api.openai.com/v1/responses";
const DEFAULT_TIMEOUT_MS = 30_000;
const DEFAULT_MAX_OUTPUT_TOKENS = 4_000;
const MAX_IMAGES = 32;
const MAX_LANES_PER_IMAGE = 64;
const MAX_BASE64_CHARACTERS = 40_000_000;
const DEFAULT_MAX_RESPONSE_BYTES = 4 * 1024 * 1024;
const IDENTIFIER_PATTERN = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;
const OCCUPANCY_STATES = ["empty", "low", "high", "full"] as const;
const IMAGE_DETAILS = ["auto", "low", "high", "original"] as const;

type ImageDetail = "auto" | "low" | "high" | "original";

export interface OpenaiCameraProviderOptions {
  apiKey: string;
  model: string;
  fetchImpl?: typeof fetch;
  timeoutMs?: number;
  detail?: ImageDetail;
  maxOutputTokens?: number;
  maxResponseBytes?: number;
}

export interface OpenaiCameraProviderTrace {
  beforeRequest: (body: Buffer) => Promise<void>;
  onResponse: (
    evidence: string,
    httpStatus: number,
    complete?: boolean
  ) => Promise<void>;
}

interface OpenaiResponseEnvelope {
  error?: unknown;
  output?: unknown;
  status?: unknown;
}

// narrow unknown json values to ordinary records
function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

// require exactly the documented semantic properties
function hasExactKeys(value: Record<string, unknown>, keys: string[]): boolean {
  const actual = Object.keys(value).sort();
  const expected = [...keys].sort();
  return (
    actual.length === expected.length &&
    // compare each property name in canonical order
    actual.every((key, index) => key === expected[index])
  );
}

// validate identifiers before placing them in prompts or schemas
function isValidIdentifier(value: unknown): value is string {
  return typeof value === "string" && IDENTIFIER_PATTERN.test(value);
}

// accept only canonical non-empty base64 without whitespace
function isValidBase64(value: unknown): value is string {
  // reject malformed shape before decoding
  if (
    typeof value !== "string" ||
    value.length === 0 ||
    value.length % 4 !== 0 ||
    !/^[A-Za-z0-9+/]+={0,2}$/.test(value)
  ) {
    return false;
  }
  // reject non-canonical encodings
  try {
    const decoded = Buffer.from(value, "base64");
    return decoded.length > 0 && decoded.toString("base64") === value;
  } catch {
    return false;
  }
}

// fail closed on unsafe provider configuration
function validateOptions(options: OpenaiCameraProviderOptions): void {
  // require a dedicated non-empty credential and explicit model
  if (
    typeof options.apiKey !== "string" ||
    options.apiKey.length > 512 ||
    options.apiKey.trim().length === 0 ||
    /[\r\n]/.test(options.apiKey) ||
    !isValidIdentifier(options.model)
  ) {
    throw new Error("OpenAI camera provider configuration is unavailable");
  }
  const timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
  const maxOutputTokens = options.maxOutputTokens ?? DEFAULT_MAX_OUTPUT_TOKENS;
  const maxResponseBytes =
    options.maxResponseBytes ?? DEFAULT_MAX_RESPONSE_BYTES;
  // keep local resource settings finite and positive
  if (
    !Number.isSafeInteger(timeoutMs) ||
    timeoutMs <= 0 ||
    timeoutMs > 120_000 ||
    !Number.isSafeInteger(maxOutputTokens) ||
    maxOutputTokens <= 0 ||
    maxOutputTokens > 100_000 ||
    !Number.isSafeInteger(maxResponseBytes) ||
    maxResponseBytes <= 0 ||
    maxResponseBytes > DEFAULT_MAX_RESPONSE_BYTES ||
    !IMAGE_DETAILS.includes(options.detail ?? "auto")
  ) {
    throw new Error("OpenAI camera provider configuration is unavailable");
  }
}

// recognize response properties that can carry credentials
function isSecretKey(key: string): boolean {
  return /authorization|api.?key|token|password|secret/i.test(key);
}

// add one present allowlisted counter to sanitized usage evidence
function addUsageCounter(
  source: Record<string, unknown>,
  target: Record<string, unknown>,
  key: string
): void {
  // omit counters the provider did not return
  if (!Object.prototype.hasOwnProperty.call(source, key)) {
    return;
  }
  const value = source[key];
  // preserve valid counts and redact invalid values at the exact path
  target[key] =
    typeof value === "number" && Number.isSafeInteger(value) && value >= 0
      ? value
      : "[redacted]";
}

// project only documented root usage paths before generic redaction
function projectUsageEvidence(
  value: unknown
): Record<string, unknown> | undefined {
  // require the documented root usage object
  if (!isRecord(value) || !isRecord(value.usage)) {
    return undefined;
  }
  const { usage } = value;
  const projected: Record<string, unknown> = {};
  addUsageCounter(usage, projected, "input_tokens");
  addUsageCounter(usage, projected, "output_tokens");
  addUsageCounter(usage, projected, "total_tokens");

  // retain only documented input detail counters
  if (isRecord(usage.input_tokens_details)) {
    const inputDetails: Record<string, unknown> = {};
    addUsageCounter(usage.input_tokens_details, inputDetails, "cached_tokens");
    addUsageCounter(
      usage.input_tokens_details,
      inputDetails,
      "cache_write_tokens"
    );
    // retain only documented cache write duration counters
    if (isRecord(usage.input_tokens_details.cache_write_tokens_details)) {
      const cacheWriteDetails: Record<string, unknown> = {};
      addUsageCounter(
        usage.input_tokens_details.cache_write_tokens_details,
        cacheWriteDetails,
        "ttl_30m_tokens"
      );
      addUsageCounter(
        usage.input_tokens_details.cache_write_tokens_details,
        cacheWriteDetails,
        "ttl_12h_tokens"
      );
      // omit an empty documented detail container
      if (Object.keys(cacheWriteDetails).length > 0) {
        inputDetails.cache_write_tokens_details = cacheWriteDetails;
      }
    }
    // omit an empty documented detail container
    if (Object.keys(inputDetails).length > 0) {
      projected.input_tokens_details = inputDetails;
    }
  }

  // retain only documented output detail counters
  if (isRecord(usage.output_tokens_details)) {
    const outputDetails: Record<string, unknown> = {};
    addUsageCounter(
      usage.output_tokens_details,
      outputDetails,
      "reasoning_tokens"
    );
    // omit an empty documented detail container
    if (Object.keys(outputDetails).length > 0) {
      projected.output_tokens_details = outputDetails;
    }
  }
  return projected;
}

// recursively remove secret-shaped response fields and configured key values
function sanitizeEvidenceValue(value: unknown, apiKey: string): unknown {
  // redact configured key occurrences from provider strings
  if (typeof value === "string") {
    return value.split(apiKey).join("[redacted]");
  }
  // sanitize every array member
  if (Array.isArray(value)) {
    return value.map((item) => sanitizeEvidenceValue(item, apiKey));
  }
  // retain scalar json values unchanged
  if (!isRecord(value)) {
    return value;
  }
  const sanitized: Record<string, unknown> = {};
  // omit values from credential-shaped fields
  for (const [key, child] of Object.entries(value)) {
    const sanitizedKey = key.split(apiKey).join("[redacted]");
    sanitized[sanitizedKey] = isSecretKey(key)
      ? "[redacted]"
      : sanitizeEvidenceValue(child, apiKey);
  }
  return sanitized;
}

// produce inert bounded trace evidence from the one response byte array
function sanitizeResponseEvidence(bytes: Buffer, apiKey: string): string {
  const text = bytes.toString("utf8").split(apiKey).join("[redacted]");
  try {
    const parsed: unknown = JSON.parse(text);
    const usage = projectUsageEvidence(parsed);
    const sanitized = sanitizeEvidenceValue(parsed, apiKey);
    // restore only the projected root usage object after generic redaction
    if (usage && isRecord(sanitized)) {
      sanitized.usage = usage;
    }
    return JSON.stringify(sanitized);
  } catch {
    // redact common secret assignments in malformed text
    return text.replace(
      /((?:authorization|api.?key|token|password|secret)\s*[=:]\s*)[^\s,;]+/gi,
      "$1[redacted]"
    );
  }
}

// cancel a reader without allowing cleanup failures to replace the result
function cancelReader(reader: ReadableStreamDefaultReader<Uint8Array>): void {
  reader.cancel().catch(() => undefined);
}

// race one stream read against caller and timeout cancellation
function readResponseChunk(
  reader: ReadableStreamDefaultReader<Uint8Array>,
  signal: AbortSignal
): Promise<ReadableStreamReadResult<Uint8Array>> {
  // fail before allocating a listener for cancelled work
  if (signal.aborted) {
    return Promise.reject(new Error("response read cancelled"));
  }
  return new Promise((resolve, reject) => {
    // reject the pending read when the composed signal aborts
    const cancel = () => {
      reject(new Error("response read cancelled"));
    };
    signal.addEventListener("abort", cancel, { once: true });
    reader.read().then(
      // detach the listener after a successful read
      (result) => {
        signal.removeEventListener("abort", cancel);
        resolve(result);
      },
      // detach the listener after a failed read
      (error: unknown) => {
        signal.removeEventListener("abort", cancel);
        reject(error);
      }
    );
  });
}

// read one provider body with declared and streaming byte limits
async function readBoundedResponse(
  response: Response,
  limit: number,
  signal: AbortSignal
): Promise<Buffer> {
  const declared = Number(response.headers.get("content-length"));
  // reject a declared oversize before accumulating bytes
  if (Number.isFinite(declared) && declared > limit) {
    await response.body?.cancel();
    throw new Error("provider response exceeds the size limit");
  }
  // require one readable response body for every status
  if (!response.body) {
    throw new Error("provider response body is unavailable");
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0;
  // enforce the byte limit without trusting content length
  while (true) {
    const { done, value } = await readResponseChunk(reader, signal);
    // finish only after the stream closes
    if (done) {
      break;
    }
    size += value.length;
    // stop a chunked response at the first oversized chunk
    if (size > limit) {
      cancelReader(reader);
      throw new Error("provider response exceeds the size limit");
    }
    chunks.push(value);
  }
  return Buffer.concat(chunks, size);
}

// validate prompt cardinality before any paid request
function validateImages(images: OpenaiCameraPromptImage[]): void {
  // require a bounded non-empty request
  if (
    !Array.isArray(images) ||
    images.length === 0 ||
    images.length > MAX_IMAGES
  ) {
    throw new Error("OpenAI camera request is invalid");
  }
  const cameraIds = new Set<string>();
  let base64Characters = 0;
  // validate every image and its section identifiers
  for (const image of images) {
    // reject malformed or repeated cameras
    if (
      !isRecord(image) ||
      !isValidIdentifier(image.cameraId) ||
      cameraIds.has(image.cameraId) ||
      !Array.isArray(image.laneIds) ||
      image.laneIds.length === 0 ||
      image.laneIds.length > MAX_LANES_PER_IMAGE ||
      !isValidBase64(image.imageBase64)
    ) {
      throw new Error("OpenAI camera request is invalid");
    }
    cameraIds.add(image.cameraId);
    base64Characters += image.imageBase64.length;
    const laneIds = new Set<string>();
    // require every section exactly once within its image
    for (const laneId of image.laneIds) {
      // reject unknown identifier shapes and duplicates
      if (!isValidIdentifier(laneId) || laneIds.has(laneId)) {
        throw new Error("OpenAI camera request is invalid");
      }
      laneIds.add(laneId);
    }
  }
  // prevent oversized in-memory and provider payloads
  if (base64Characters > MAX_BASE64_CHARACTERS) {
    throw new Error("OpenAI camera request is invalid");
  }
}

// build one strict schema while preserving array response containers
function buildResponseSchema(images: OpenaiCameraPromptImage[]) {
  const cameraIds = images.map(
    // retain only supplied camera identifiers
    (image) => image.cameraId
  );
  const laneIds = [
    ...new Set(
      images.flatMap(
        // retain only supplied lane identifiers
        (image) => image.laneIds
      )
    ),
  ];
  return {
    type: "object",
    additionalProperties: false,
    required: ["images"],
    properties: {
      images: {
        type: "array",
        items: {
          type: "object",
          additionalProperties: false,
          required: ["cameraId", "visibilityProblems", "lanes"],
          properties: {
            cameraId: { type: "string", enum: cameraIds },
            visibilityProblems: { type: "boolean" },
            lanes: {
              type: "array",
              items: {
                type: "object",
                additionalProperties: false,
                required: [
                  "cameraId",
                  "laneId",
                  "skippedDueToVisibility",
                  "occupancyState",
                  "passing",
                ],
                properties: {
                  cameraId: { type: "string", enum: cameraIds },
                  laneId: { type: "string", enum: laneIds },
                  skippedDueToVisibility: { type: "boolean" },
                  occupancyState: {
                    type: ["string", "null"],
                    enum: [...OCCUPANCY_STATES, null],
                  },
                  passing: { type: ["boolean", "null"] },
                },
              },
            },
          },
        },
      },
    },
  };
}

// build the fixed Responses API request body
function buildRequestBody(
  model: string,
  images: OpenaiCameraPromptImage[],
  detail: ImageDetail,
  maxOutputTokens: number
) {
  const content = images.flatMap(
    // keep each identifier record adjacent to its image
    (image) => [
      {
        type: "input_text",
        text: JSON.stringify({
          cameraId: image.cameraId,
          laneIds: image.laneIds,
          laneMarkers: image.laneIds.map(
            // map one-based image markers to supplied section identifiers
            (laneId, index) => ({ marker: index + 1, laneId })
          ),
        }),
      },
      {
        type: "input_image",
        image_url: `data:image/png;base64,${image.imageBase64}`,
        detail,
      },
    ]
  );
  return {
    model,
    store: false,
    instructions: OPENAI_CAMERA_PROMPT,
    input: [{ role: "user", content }],
    max_output_tokens: maxOutputTokens,
    text: {
      format: {
        type: "json_schema",
        name: "camera_lane_classifications",
        strict: true,
        schema: buildResponseSchema(images),
      },
    },
  };
}

// collect completed output text and reject model refusals
function readOutputText(payload: OpenaiResponseEnvelope): string {
  // require a completed response with an explicit null error
  if (
    payload.status !== "completed" ||
    payload.error !== null ||
    !Array.isArray(payload.output)
  ) {
    throw new Error("OpenAI camera response is invalid");
  }
  const outputText: string[] = [];
  // traverse all response output items
  for (const item of payload.output) {
    // ignore non-message metadata items
    if (!isRecord(item) || item.type !== "message") {
      continue;
    }
    // require message content arrays
    if (!Array.isArray(item.content)) {
      throw new Error("OpenAI camera response is invalid");
    }
    // inspect every message content item
    for (const content of item.content) {
      // reject malformed content records
      if (!isRecord(content)) {
        throw new Error("OpenAI camera response is invalid");
      }
      // reject provider refusals without exposing their text
      if (content.type === "refusal") {
        throw new Error("OpenAI camera response is invalid");
      }
      // retain only typed output text
      if (content.type === "output_text") {
        // reject malformed text fragments
        if (typeof content.text !== "string" || content.text.length === 0) {
          throw new Error("OpenAI camera response is invalid");
        }
        outputText.push(content.text);
      }
    }
  }
  const text = outputText.join("");
  // reject absent output text
  if (text.length === 0) {
    throw new Error("OpenAI camera response is invalid");
  }
  return text;
}

// validate one lane result against the exact submitted identity
function validateLane(
  value: unknown,
  cameraId: string,
  expectedLaneIds: Set<string>,
  seenLaneIds: Set<string>
): OpenaiCameraSectionResult {
  // require the exact semantic lane shape and expected identifiers
  if (
    !isRecord(value) ||
    !hasExactKeys(value, [
      "cameraId",
      "laneId",
      "skippedDueToVisibility",
      "occupancyState",
      "passing",
    ]) ||
    value.cameraId !== cameraId ||
    typeof value.laneId !== "string" ||
    !expectedLaneIds.has(value.laneId) ||
    seenLaneIds.has(value.laneId) ||
    typeof value.skippedDueToVisibility !== "boolean"
  ) {
    throw new Error("OpenAI camera response is invalid");
  }
  const skipped = value.skippedDueToVisibility;
  const occupancy = value.occupancyState;
  const { passing } = value;
  // require null classifications only for skipped sections
  if (skipped) {
    // reject guessed values for obscured sections
    if (occupancy !== null || passing !== null) {
      throw new Error("OpenAI camera response is invalid");
    }
  } else {
    // require complete visible-section classifications
    if (
      typeof occupancy !== "string" ||
      !OCCUPANCY_STATES.includes(
        occupancy as (typeof OCCUPANCY_STATES)[number]
      ) ||
      typeof passing !== "boolean"
    ) {
      throw new Error("OpenAI camera response is invalid");
    }
    // empty sections cannot indicate passing traffic
    if (occupancy === "empty" && passing) {
      throw new Error("OpenAI camera response is invalid");
    }
  }
  seenLaneIds.add(value.laneId);
  return value as unknown as OpenaiCameraSectionResult;
}

// validate exact response cardinality and visibility semantics
function validateResult(
  value: unknown,
  images: OpenaiCameraPromptImage[]
): OpenaiCameraImageResult[] {
  // require the exact root shape
  if (
    !isRecord(value) ||
    !hasExactKeys(value, ["images"]) ||
    !Array.isArray(value.images) ||
    value.images.length !== images.length
  ) {
    throw new Error("OpenAI camera response is invalid");
  }
  const expected = new Map(
    images.map(
      // index submitted identities for exact-cardinality checks
      (image) => [image.cameraId, image] as const
    )
  );
  const seenCameraIds = new Set<string>();
  const results: OpenaiCameraImageResult[] = [];
  // validate each returned image exactly once
  for (const valueImage of value.images) {
    // require the exact image shape and known camera
    if (
      !isRecord(valueImage) ||
      !hasExactKeys(valueImage, ["cameraId", "visibilityProblems", "lanes"]) ||
      typeof valueImage.cameraId !== "string" ||
      seenCameraIds.has(valueImage.cameraId) ||
      typeof valueImage.visibilityProblems !== "boolean" ||
      !Array.isArray(valueImage.lanes)
    ) {
      throw new Error("OpenAI camera response is invalid");
    }
    const { cameraId } = valueImage;
    const submitted = expected.get(cameraId);
    // reject unknown cameras and incorrect section cardinality
    if (!submitted || valueImage.lanes.length !== submitted.laneIds.length) {
      throw new Error("OpenAI camera response is invalid");
    }
    const expectedLaneIds = new Set(submitted.laneIds);
    const seenLaneIds = new Set<string>();
    const lanes = valueImage.lanes.map(
      // validate every lane against its parent image
      (lane) => validateLane(lane, cameraId, expectedLaneIds, seenLaneIds)
    );
    // require every submitted lane identifier exactly once
    if (seenLaneIds.size !== expectedLaneIds.size) {
      throw new Error("OpenAI camera response is invalid");
    }
    // require image-wide visibility to stop all classification
    if (
      valueImage.visibilityProblems &&
      lanes.some(
        // detect any lane that ignored the image-wide stop
        (lane) =>
          !lane.skippedDueToVisibility ||
          lane.occupancyState !== null ||
          lane.passing !== null
      )
    ) {
      throw new Error("OpenAI camera response is invalid");
    }
    seenCameraIds.add(cameraId);
    results.push({
      cameraId,
      visibilityProblems: valueImage.visibilityProblems,
      lanes,
    });
  }
  // require every submitted camera identifier exactly once
  if (seenCameraIds.size !== expected.size) {
    throw new Error("OpenAI camera response is invalid");
  }
  return results;
}

// submit validated image batches without sharing credentials or retrying spend
export class OpenaiCameraProvider {
  private readonly apiKey: string;
  private readonly model: string;
  private readonly fetchImpl: typeof fetch;
  private readonly timeoutMs: number;
  private readonly detail: ImageDetail;
  private readonly maxOutputTokens: number;
  private readonly maxResponseBytes: number;

  // capture an explicit server-only provider configuration
  constructor(options: OpenaiCameraProviderOptions) {
    validateOptions(options);
    this.apiKey = options.apiKey;
    this.model = options.model;
    this.fetchImpl = options.fetchImpl ?? fetch;
    this.timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
    this.detail = options.detail ?? "auto";
    this.maxOutputTokens = options.maxOutputTokens ?? DEFAULT_MAX_OUTPUT_TOKENS;
    this.maxResponseBytes =
      options.maxResponseBytes ?? DEFAULT_MAX_RESPONSE_BYTES;
  }

  // submit one bounded no-retry classification request
  async classify(
    images: OpenaiCameraPromptImage[],
    signal?: AbortSignal,
    trace?: OpenaiCameraProviderTrace
  ): Promise<OpenaiCameraImageResult[]> {
    validateImages(images);
    // reject already-cancelled work before network access
    if (signal?.aborted) {
      throw new Error("OpenAI camera request was cancelled");
    }
    const abortController = new AbortController();
    let timedOut = false;
    // relay caller cancellation to the provider request
    const cancel = () => {
      abortController.abort();
    };
    signal?.addEventListener("abort", cancel, { once: true });
    const timeout = setTimeout(
      // bound provider latency without retrying
      () => {
        timedOut = true;
        abortController.abort();
      },
      this.timeoutMs
    );
    // release timeout and caller cancellation listeners
    const cleanup = () => {
      clearTimeout(timeout);
      signal?.removeEventListener("abort", cancel);
    };
    const requestBody = Buffer.from(
      JSON.stringify(
        buildRequestBody(this.model, images, this.detail, this.maxOutputTokens)
      ),
      "utf8"
    );
    // persist the exact immutable bytes before any provider dispatch
    try {
      // avoid an extra scheduling boundary for untraced scheduled calls
      if (trace) {
        await trace.beforeRequest(requestBody);
      }
    } catch {
      cleanup();
      throw new Error("OpenAI camera request failed");
    }
    // hook latency cannot bypass the configured request deadline
    if (timedOut) {
      cleanup();
      throw new Error("OpenAI camera request timed out");
    }
    // reset or cancellation after persistence still prevents dispatch
    if (signal?.aborted) {
      cleanup();
      throw new Error("OpenAI camera request was cancelled");
    }
    let response: Response;
    // isolate transport failures from provider details
    try {
      response = await this.fetchImpl(OPENAI_RESPONSES_ENDPOINT, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${this.apiKey}`,
          "Content-Type": "application/json",
        },
        body: requestBody,
        signal: abortController.signal,
      });
    } catch {
      cleanup();
      // distinguish bounded cancellation states without leaking causes
      if (timedOut) {
        throw new Error("OpenAI camera request timed out");
      }
      // preserve caller cancellation as a bounded result
      if (signal?.aborted) {
        throw new Error("OpenAI camera request was cancelled");
      }
      throw new Error("OpenAI camera request failed");
    }
    // reject abort-ignoring fetch implementations consistently
    if (timedOut) {
      cleanup();
      throw new Error("OpenAI camera request timed out");
    }
    // honor cancellation even when the injected fetch ignores aborts
    if (signal?.aborted) {
      cleanup();
      throw new Error("OpenAI camera request was cancelled");
    }
    let responseBytes: Buffer;
    // read every response status through the same bounded stream
    try {
      responseBytes = await readBoundedResponse(
        response,
        this.maxResponseBytes,
        abortController.signal
      );
    } catch {
      const evidence = JSON.stringify({ error: "response_read_failed" });
      // retain a bounded status event without raw transport details
      try {
        // persist response evidence only for traced diagnostics
        if (trace) {
          await trace.onResponse(evidence, response.status, false);
        }
      } catch {
        cleanup();
        throw new Error("OpenAI camera request failed");
      }
      cleanup();
      // distinguish a body-read timeout from an invalid response
      if (timedOut) {
        throw new Error("OpenAI camera request timed out");
      }
      // distinguish caller cancellation during body reading
      if (signal?.aborted) {
        throw new Error("OpenAI camera request was cancelled");
      }
      throw new Error("OpenAI camera response is invalid");
    }
    const evidence = sanitizeResponseEvidence(responseBytes, this.apiKey);
    // publish sanitized evidence derived from the same bounded bytes
    try {
      // persist response evidence only for traced diagnostics
      if (trace) {
        await trace.onResponse(evidence, response.status, true);
      }
    } catch {
      cleanup();
      throw new Error("OpenAI camera request failed");
    }
    cleanup();
    // reject a body read that completed after its deadline
    if (timedOut) {
      throw new Error("OpenAI camera request timed out");
    }
    // reject body data returned after caller cancellation
    if (signal?.aborted) {
      throw new Error("OpenAI camera request was cancelled");
    }
    // reject non-success only after retaining bounded sanitized evidence
    if (!response.ok) {
      throw new Error("OpenAI camera request failed");
    }
    let payload: OpenaiResponseEnvelope;
    // parse strict provider json from the same response bytes
    try {
      payload = JSON.parse(
        responseBytes.toString("utf8")
      ) as OpenaiResponseEnvelope;
    } catch {
      throw new Error("OpenAI camera response is invalid");
    }
    let parsed: unknown;
    // parse the strict model output without exposing raw output
    try {
      parsed = JSON.parse(readOutputText(payload));
    } catch (error) {
      // preserve only our bounded validation errors
      if (
        error instanceof Error &&
        error.message === "OpenAI camera response is invalid"
      ) {
        throw error;
      }
      throw new Error("OpenAI camera response is invalid");
    }
    return validateResult(parsed, images);
  }
}
