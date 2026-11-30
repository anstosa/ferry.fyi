import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import path from "node:path";
import { Readable, type Writable } from "node:stream";

import { BACKEND_OPERATIONS_MANIFEST_VERSION } from "shared/contracts/backendOperations";

import {
  assertSsrRendererBuildIdentity,
  assertSsrRendererCorrelationId,
  assertSsrRendererOperationManifestVersion,
  assertSsrRendererProtocolVersion,
  encodeSsrRendererFrame,
  parseSsrRendererFrame,
  SSR_RENDERER_MAX_FRAME_BYTES,
  SsrRendererFrameDecoder,
} from "./protocol";
import { runSsrRendererProcess } from "./rendererProcess";

const exactNode = "/home/ubuntu/n/bin/node";
const repositoryRoot = path.resolve(__dirname, "../../..");
const rendererBuildIdentity = "p8-test-build";
const template =
  '<!doctype html><html><head></head><body><div id="root">fallback</div></body></html>';
const snapshot = {
  canonicalHost: "ferry.fyi",
  canonicalPath: "/404",
  hostProfile: "ferry.fyi",
  indexability: "noindex",
  metadata: {
    canonicalPath: "/404",
    description: "The requested Ferry FYI page could not be found.",
    robots: "noindex,follow",
    title: "Page Not Found - Ferry FYI",
  },
  normalizedUrl: { path: "/404", query: {} },
  renderedAt: "2026-07-28T12:00:00.000Z",
  routeId: "unknown-public-path",
  routeParams: {},
  sources: {},
  version: 6,
};

/** Collects one child stream without decoding protocol bytes as text. */
const collect = (stream: NodeJS.ReadableStream): Promise<Buffer> =>
  new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    stream.on("data", (chunk: Buffer | string) => {
      chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk));
    });
    stream.on("end", () => resolve(Buffer.concat(chunks)));
    stream.on("error", reject);
  });

/** Runs one exact Node 24 child and returns its raw isolated stdio. */
const runChild = async (
  inputChunks: readonly Buffer[]
): Promise<{ code: number | null; stderr: Buffer; stdout: Buffer }> => {
  const child = spawn(
    exactNode,
    [
      path.join(repositoryRoot, "scripts/register-esbuild.js"),
      "ssr/renderer/testProcessEntry.ts",
      path.join(repositoryRoot, "server/ssr/renderer/testRendererArtifact.ts"),
      rendererBuildIdentity,
      BACKEND_OPERATIONS_MANIFEST_VERSION,
    ],
    {
      cwd: path.join(repositoryRoot, "server"),
      env: { NODE_ENV: "test", PATH: process.env.PATH ?? "" },
      stdio: ["pipe", "pipe", "pipe"],
    }
  );
  const stdout = collect(child.stdout);
  const stderr = collect(child.stderr);
  // force deliberately uneven pipe boundaries across header and body bytes
  for (const chunk of inputChunks) {
    child.stdin.write(chunk);
  }
  child.stdin.end();
  const code = await new Promise<number | null>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", resolve);
  });
  return { code, stderr: await stderr, stdout: await stdout };
};

/** Decodes a complete captured stdout stream into JSON envelopes. */
const decodeOutput = (output: Buffer): unknown[] => {
  const decoder = new SsrRendererFrameDecoder();
  const frames = decoder.push(output);
  decoder.finish();
  return frames.map(parseSsrRendererFrame);
};

/** Proves chunk independence, hard bounds, and strict token validation. */
const testProtocol = (): void => {
  const first = encodeSsrRendererFrame({ first: true });
  const second = encodeSsrRendererFrame({ second: true });
  const decoder = new SsrRendererFrameDecoder();
  assert.deepEqual(decoder.push(first.subarray(0, 2)), []);
  assert.deepEqual(decoder.push(first.subarray(2, 7)), []);
  const decoded = decoder.push(Buffer.concat([first.subarray(7), second]));
  decoder.finish();
  assert.deepEqual(decoded.map(parseSsrRendererFrame), [
    { first: true },
    { second: true },
  ]);

  const oversized = Buffer.alloc(4);
  oversized.writeUInt32BE(SSR_RENDERER_MAX_FRAME_BYTES + 1, 0);
  assert.throws(
    () => new SsrRendererFrameDecoder().push(oversized),
    /byte limit/
  );
  assert.throws(
    () => new SsrRendererFrameDecoder().push(Buffer.from([0, 0, 0, 0])),
    /empty/
  );
  const partial = new SsrRendererFrameDecoder();
  partial.push(Buffer.from([0, 0, 0]));
  assert.throws(() => partial.finish(), /inside a frame/);
  assert.doesNotThrow(() => assertSsrRendererProtocolVersion(1));
  assert.throws(() => assertSsrRendererProtocolVersion(2), /version/);
  assert.doesNotThrow(() =>
    assertSsrRendererBuildIdentity(rendererBuildIdentity)
  );
  assert.throws(() => assertSsrRendererBuildIdentity("bad identity"), /build/);
  assert.doesNotThrow(() =>
    assertSsrRendererOperationManifestVersion(
      BACKEND_OPERATIONS_MANIFEST_VERSION
    )
  );
  assert.throws(
    () => assertSsrRendererOperationManifestVersion("p2-not-a-hash"),
    /manifest/
  );
  assert.doesNotThrow(() => assertSsrRendererCorrelationId("render:abc-1"));
  assert.throws(() => assertSsrRendererCorrelationId("bad id"), /correlation/);
  assert.throws(
    () => assertSsrRendererCorrelationId("x".repeat(129)),
    /correlation/
  );
};

/** Proves the executable child renders through the canonical pure SSR path. */
const testProcessRender = async (): Promise<void> => {
  const request = encodeSsrRendererFrame({
    correlationId: "render:actual-1",
    input: {
      renderedAt: 1_775_000_000_000,
      requestUrl: "https://ferry.fyi/404",
      seoBaseUrl: "https://ferry.fyi",
      seoHost: "ferry.fyi",
      seoPathname: "/404",
      snapshot,
      template,
    },
    kind: "render",
    protocolVersion: 1,
  });
  const outcome = await runChild([
    request.subarray(0, 1),
    request.subarray(1, 4),
    request.subarray(4, 19),
    request.subarray(19),
  ]);
  assert.equal(outcome.code, 0, outcome.stderr.toString("utf8"));
  assert.equal(outcome.stderr.length, 0);
  const messages = decodeOutput(outcome.stdout) as Array<
    Record<string, unknown>
  >;
  assert.deepEqual(messages[0], {
    artifactVersion: 1,
    buildIdentity: rendererBuildIdentity,
    kind: "ready",
    operationManifestVersion: BACKEND_OPERATIONS_MANIFEST_VERSION,
    protocolVersion: 1,
  });
  assert.equal(messages[1]?.kind, "result");
  assert.equal(messages[1]?.correlationId, "render:actual-1");
  const result = messages[1]?.result as { html?: unknown; mode?: unknown };
  assert.equal(result.mode, "snapshot");
  assert.equal(typeof result.html, "string");
  assert.match(String(result.html), /data-render-path="pure-node"/);
  assert.match(String(result.html), /Rendered \/404/);
  assert.match(String(result.html), /data-ferry-fyi-render-mode="snapshot"/);
  assert.match(String(result.html), /ferry-fyi-public-ssr-snapshot/);
};

/** Proves a bad version terminates without emitting a correlated response. */
const testProcessRejectsVersion = async (): Promise<void> => {
  const request = encodeSsrRendererFrame({
    correlationId: "render:bad-version",
    input: {
      renderedAt: 1,
      requestUrl: "https://ferry.fyi/404",
      seoBaseUrl: "https://ferry.fyi",
      seoHost: "ferry.fyi",
      seoPathname: "/404",
      snapshot,
      template,
    },
    kind: "render",
    protocolVersion: 2,
  });
  const outcome = await runChild([request]);
  assert.equal(outcome.code, 1);
  assert.equal(
    outcome.stderr.toString("utf8"),
    "SSR renderer process failed\n"
  );
  assert.deepEqual(decodeOutput(outcome.stdout), [
    {
      artifactVersion: 1,
      buildIdentity: rendererBuildIdentity,
      kind: "ready",
      operationManifestVersion: BACKEND_OPERATIONS_MANIFEST_VERSION,
      protocolVersion: 1,
    },
  ]);
};

/** Proves a failed response write is fatal rather than retried as an error. */
const testTransportFailureIsFatal = async (): Promise<void> => {
  const request = encodeSsrRendererFrame({
    correlationId: "render:broken-pipe",
    input: {
      renderedAt: 1,
      requestUrl: "https://ferry.fyi/404",
      seoBaseUrl: "https://ferry.fyi",
      seoHost: "ferry.fyi",
      seoPathname: "/404",
      snapshot,
      template,
    },
    kind: "render",
    protocolVersion: 1,
  });
  const writes: Buffer[] = [];
  const output = {
    /** Records ready plus one attempted result write. */
    write(chunk: Buffer): boolean {
      writes.push(chunk);
      // simulate a pipe failure during the result frame
      if (writes.length === 2) {
        throw new Error("broken renderer pipe");
      }
      return true;
    },
  } as unknown as Writable;
  await assert.rejects(
    runSsrRendererProcess({
      buildIdentity: rendererBuildIdentity,
      input: Readable.from([request]),
      operationManifestVersion: BACKEND_OPERATIONS_MANIFEST_VERSION,
      output,
      renderer: {
        artifactVersion: 1,
        renderPublicSsrDocument: () =>
          Promise.resolve({ html: "<html></html>", mode: "snapshot" }),
      },
    }),
    /broken renderer pipe/
  );
  assert.equal(writes.length, 2);
};

/** Runs the isolated assertions without a test framework or package change. */
const main = async (): Promise<void> => {
  testProtocol();
  await testTransportFailureIsFatal();
  await testProcessRender();
  await testProcessRejectsVersion();
  process.stdout.write("renderer protocol tests passed\n");
};

main().catch((error: unknown) => {
  process.stderr.write(`${error instanceof Error ? error.stack : error}\n`);
  process.exitCode = 1;
});
