import { once } from "node:events";
import type { Readable, Writable } from "node:stream";

import {
  PUBLIC_SSR_RENDERER_ARTIFACT_VERSION,
  type PublicSsrRendererArtifact,
} from "shared/contracts/ssrRenderer";

import {
  assertSsrRendererBuildIdentity,
  assertSsrRendererOperationManifestVersion,
  assertSsrRendererRenderEnvelope,
  assertSsrRendererResult,
  encodeSsrRendererFrame,
  parseSsrRendererFrame,
  SSR_RENDERER_PROTOCOL_VERSION,
  type SsrRendererErrorEnvelope,
  SsrRendererFrameDecoder,
  type SsrRendererReadyEnvelope,
  type SsrRendererResultEnvelope,
} from "./protocol";

export interface SsrRendererProcessOptions {
  buildIdentity: string;
  input: Readable;
  operationManifestVersion: string;
  output: Writable;
  renderer: PublicSsrRendererArtifact;
}

/** Rejects a renderer module that does not implement the canonical artifact. */
export const assertSsrRendererArtifact = (
  value: unknown
): PublicSsrRendererArtifact => {
  // an artifact is accepted only at the exact existing contract version
  if (
    typeof value !== "object" ||
    value === null ||
    (value as { artifactVersion?: unknown }).artifactVersion !==
      PUBLIC_SSR_RENDERER_ARTIFACT_VERSION ||
    typeof (value as { renderPublicSsrDocument?: unknown })
      .renderPublicSsrDocument !== "function"
  ) {
    throw new Error("Invalid SSR renderer artifact");
  }
  return value as PublicSsrRendererArtifact;
};

/** Writes one bounded frame and observes stream backpressure. */
const writeFrame = async (output: Writable, value: unknown): Promise<void> => {
  const frame = encodeSsrRendererFrame(value);
  // pause request processing until stdout accepts more bytes
  if (!output.write(frame)) {
    await once(output, "drain");
  }
};

/** Runs the serial pure-render loop over stdin/stdout until a clean EOF. */
export const runSsrRendererProcess = async ({
  buildIdentity: inputBuildIdentity,
  input,
  operationManifestVersion: inputOperationManifestVersion,
  output,
  renderer: inputRenderer,
}: SsrRendererProcessOptions): Promise<void> => {
  assertSsrRendererBuildIdentity(inputBuildIdentity);
  assertSsrRendererOperationManifestVersion(inputOperationManifestVersion);
  const renderer = assertSsrRendererArtifact(inputRenderer);
  const decoder = new SsrRendererFrameDecoder();
  const ready: SsrRendererReadyEnvelope = {
    artifactVersion: renderer.artifactVersion,
    buildIdentity: inputBuildIdentity,
    kind: "ready",
    operationManifestVersion: inputOperationManifestVersion,
    protocolVersion: SSR_RENDERER_PROTOCOL_VERSION,
  };
  await writeFrame(output, ready);
  // preserve request order and cap concurrency at one initial implementation
  for await (const chunk of input) {
    const frames = decoder.push(
      Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)
    );
    // process every complete request before reading the next pipe chunk
    for (const frame of frames) {
      const request = assertSsrRendererRenderEnvelope(
        parseSsrRendererFrame(frame)
      );
      let response: SsrRendererErrorEnvelope | SsrRendererResultEnvelope;
      try {
        const result = assertSsrRendererResult(
          await renderer.renderPublicSsrDocument(request.input)
        );
        response = {
          correlationId: request.correlationId,
          kind: "result",
          protocolVersion: SSR_RENDERER_PROTOCOL_VERSION,
          result,
        };
      } catch {
        response = {
          code: "RENDER_FAILED",
          correlationId: request.correlationId,
          kind: "error",
          message: "SSR render failed",
          protocolVersion: SSR_RENDERER_PROTOCOL_VERSION,
        };
      }
      // transport failure is fatal because a prior write may be partial
      await writeFrame(output, response);
    }
  }
  decoder.finish();
};
