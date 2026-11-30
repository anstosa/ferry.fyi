import type {
  PublicSsrRenderDocumentInput,
  PublicSsrRenderDocumentResult,
} from "shared/contracts/ssrRenderer";

export const SSR_RENDERER_PROTOCOL_VERSION = 1 as const;
export const SSR_RENDERER_MAX_FRAME_BYTES = 8 * 1024 * 1024;
export const SSR_RENDERER_MAX_CORRELATION_ID_BYTES = 128;
export const SSR_RENDERER_MAX_BUILD_IDENTITY_BYTES = 128;

export interface SsrRendererReadyEnvelope {
  artifactVersion: number;
  buildIdentity: string;
  kind: "ready";
  operationManifestVersion: string;
  protocolVersion: typeof SSR_RENDERER_PROTOCOL_VERSION;
}

export interface SsrRendererRenderEnvelope {
  correlationId: string;
  input: PublicSsrRenderDocumentInput;
  kind: "render";
  protocolVersion: typeof SSR_RENDERER_PROTOCOL_VERSION;
}

export interface SsrRendererResultEnvelope {
  correlationId: string;
  kind: "result";
  protocolVersion: typeof SSR_RENDERER_PROTOCOL_VERSION;
  result: PublicSsrRenderDocumentResult;
}

export interface SsrRendererErrorEnvelope {
  code: "RENDER_FAILED";
  correlationId: string;
  kind: "error";
  message: "SSR render failed";
  protocolVersion: typeof SSR_RENDERER_PROTOCOL_VERSION;
}

type ObjectValue = Record<string, unknown>;

/** Retains only one bounded partial frame while accepting arbitrary pipe chunks. */
export class SsrRendererFrameDecoder {
  private body: Buffer | undefined;
  private bodyLength = 0;
  private failed = false;
  private readonly header = Buffer.alloc(4);
  private headerLength = 0;

  /** Decodes every complete frame present in one pipe chunk. */
  push(input: Buffer): Buffer[] {
    // fail closed after the first protocol violation
    if (this.failed) {
      throw new Error("SSR renderer frame decoder is failed");
    }
    const frames: Buffer[] = [];
    let offset = 0;
    // consume every byte without assuming pipe chunks align to frames
    while (offset < input.length) {
      // finish the fixed-width header before allocating a body
      if (!this.body) {
        const copied = Math.min(4 - this.headerLength, input.length - offset);
        input.copy(this.header, this.headerLength, offset, offset + copied);
        this.headerLength += copied;
        offset += copied;
        // wait for the remaining header bytes
        if (this.headerLength < 4) {
          continue;
        }
        const frameLength = this.header.readUInt32BE(0);
        // zero-length JSON frames are never valid messages
        if (frameLength === 0) {
          this.failed = true;
          throw new Error("SSR renderer frame is empty");
        }
        // reject the claimed size before allocating the body
        if (frameLength > SSR_RENDERER_MAX_FRAME_BYTES) {
          this.failed = true;
          throw new Error("SSR renderer frame exceeds the byte limit");
        }
        this.body = Buffer.allocUnsafe(frameLength);
        this.bodyLength = 0;
      }
      const copied = Math.min(
        this.body.length - this.bodyLength,
        input.length - offset
      );
      input.copy(this.body, this.bodyLength, offset, offset + copied);
      this.bodyLength += copied;
      offset += copied;
      // retain the bounded body until its final bytes arrive
      if (this.bodyLength < this.body.length) {
        continue;
      }
      frames.push(this.body);
      this.body = undefined;
      this.bodyLength = 0;
      this.headerLength = 0;
    }
    return frames;
  }

  /** Rejects EOF when either a header or body is incomplete. */
  finish(): void {
    // a failed decoder cannot certify a clean boundary
    if (this.failed) {
      throw new Error("SSR renderer frame decoder is failed");
    }
    // any retained bytes mean stdin ended between frame boundaries
    if (this.headerLength !== 0 || this.body !== undefined) {
      this.failed = true;
      throw new Error("SSR renderer input ended inside a frame");
    }
  }
}

/** Encodes one JSON value behind a four-byte unsigned big-endian length. */
export const encodeSsrRendererFrame = (value: unknown): Buffer => {
  const encoded = JSON.stringify(value);
  // JSON.stringify can return undefined for unsupported top-level values
  if (encoded === undefined) {
    throw new Error("SSR renderer frame is not JSON serializable");
  }
  const body = Buffer.from(encoded, "utf8");
  // refuse empty or oversized writes before touching stdout
  if (body.length === 0 || body.length > SSR_RENDERER_MAX_FRAME_BYTES) {
    throw new Error("SSR renderer frame exceeds the byte limit");
  }
  const header = Buffer.allocUnsafe(4);
  header.writeUInt32BE(body.length, 0);
  return Buffer.concat([header, body], header.length + body.length);
};

/** Parses exactly one JSON frame without accepting invalid UTF-8 replacement. */
export const parseSsrRendererFrame = (frame: Buffer): unknown => {
  const decoded = new TextDecoder("utf-8", { fatal: true }).decode(frame);
  return JSON.parse(decoded) as unknown;
};

/** Validates the fixed protocol version before any payload use. */
export function assertSsrRendererProtocolVersion(
  value: unknown
): asserts value is typeof SSR_RENDERER_PROTOCOL_VERSION {
  // only the current version is accepted; there is no compatibility fallback
  if (value !== SSR_RENDERER_PROTOCOL_VERSION) {
    throw new Error("Unsupported SSR renderer protocol version");
  }
}

/** Validates the explicit release/build identity echoed during readiness. */
export function assertSsrRendererBuildIdentity(
  value: unknown
): asserts value is string {
  // keep the identity directly comparable without JSON escaping ambiguity
  if (
    typeof value !== "string" ||
    Buffer.byteLength(value, "utf8") > SSR_RENDERER_MAX_BUILD_IDENTITY_BYTES ||
    !/^[A-Za-z0-9][A-Za-z0-9._+-]*$/.test(value)
  ) {
    throw new Error("Invalid SSR renderer build identity");
  }
}

/** Validates the canonical content-addressed operation manifest identity. */
export function assertSsrRendererOperationManifestVersion(
  value: unknown
): asserts value is string {
  // readiness carries only the versioned p2 semantic hash form
  if (typeof value !== "string" || !/^p2-[a-f0-9]{64}$/.test(value)) {
    throw new Error("Invalid SSR renderer operation manifest version");
  }
}

/** Validates a bounded printable correlation token safe for metrics and logs. */
export function assertSsrRendererCorrelationId(
  value: unknown
): asserts value is string {
  // require ASCII so character count and wire-byte count cannot diverge
  if (
    typeof value !== "string" ||
    Buffer.byteLength(value, "utf8") > SSR_RENDERER_MAX_CORRELATION_ID_BYTES ||
    !/^[A-Za-z0-9][A-Za-z0-9._:-]*$/.test(value)
  ) {
    throw new Error("Invalid SSR renderer correlation id");
  }
}

/** Narrows an untrusted JSON value to a non-array object. */
const assertObject = (value: unknown, label: string): ObjectValue => {
  // envelopes and inputs must be ordinary JSON objects
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error(`Invalid SSR renderer ${label}`);
  }
  return value as ObjectValue;
};

/** Requires an exact JSON keyset so protocol typos cannot be ignored. */
const assertExactKeys = (
  value: ObjectValue,
  expected: readonly string[],
  label: string
): void => {
  const keys = Object.keys(value).sort();
  const required = [...expected].sort();
  // reject both missing fields and unreviewed protocol extensions
  if (
    keys.length !== required.length ||
    keys.some((key, index) => key !== required[index])
  ) {
    throw new Error(`Invalid SSR renderer ${label} keys`);
  }
};

/** Validates the data-only document input before calling the renderer artifact. */
const assertRenderInput = (value: unknown): PublicSsrRenderDocumentInput => {
  const input = assertObject(value, "render input");
  assertExactKeys(
    input,
    [
      "renderedAt",
      "requestUrl",
      "seoBaseUrl",
      "seoHost",
      "seoPathname",
      "snapshot",
      "template",
    ],
    "render input"
  );
  // the clock is an exact, nonnegative JavaScript epoch millisecond
  if (!Number.isSafeInteger(input.renderedAt) || Number(input.renderedAt) < 0) {
    throw new Error("Invalid SSR renderer renderedAt");
  }
  // the remaining scalar fields must match the canonical TypeScript contract
  for (const key of [
    "requestUrl",
    "seoBaseUrl",
    "seoHost",
    "seoPathname",
    "template",
  ] as const) {
    // empty strings remain a renderer/domain concern, not a transport rewrite
    if (typeof input[key] !== "string") {
      throw new Error(`Invalid SSR renderer ${key}`);
    }
  }
  return input as unknown as PublicSsrRenderDocumentInput;
};

/** Validates one strict correlated render envelope. */
export const assertSsrRendererRenderEnvelope = (
  value: unknown
): SsrRendererRenderEnvelope => {
  const envelope = assertObject(value, "request envelope");
  assertExactKeys(
    envelope,
    ["correlationId", "input", "kind", "protocolVersion"],
    "request envelope"
  );
  assertSsrRendererProtocolVersion(envelope.protocolVersion);
  assertSsrRendererCorrelationId(envelope.correlationId);
  // this process accepts only render work after its startup-ready message
  if (envelope.kind !== "render") {
    throw new Error("Invalid SSR renderer request kind");
  }
  return {
    correlationId: envelope.correlationId,
    input: assertRenderInput(envelope.input),
    kind: "render",
    protocolVersion: SSR_RENDERER_PROTOCOL_VERSION,
  };
};

/** Validates the artifact result before serializing it to the supervisor. */
export const assertSsrRendererResult = (
  value: unknown
): PublicSsrRenderDocumentResult => {
  const result = assertObject(value, "render result");
  assertExactKeys(result, ["html", "mode"], "render result");
  // only the current snapshot document result is supported
  if (typeof result.html !== "string" || result.mode !== "snapshot") {
    throw new Error("Invalid SSR renderer render result");
  }
  return { html: result.html, mode: "snapshot" };
};
