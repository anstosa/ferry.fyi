import { appendFileSync, existsSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const PROTOCOL_VERSION = 1;
const ARTIFACT_VERSION = 1;
const FRAME_LIMIT = 8 * 1024 * 1024;
const argumentsAfterSeparator = process.argv.slice(2);
const separator = argumentsAfterSeparator.indexOf("--");

// require the exact production launch shape
if (separator < 0 || argumentsAfterSeparator.length - separator !== 5) {
  process.exitCode = 64;
} else {
  const [, rendererPath, buildIdentity, operationManifestVersion] =
    argumentsAfterSeparator.slice(separator + 1);
  const control = process.argv[1];
  const entered = `${control}.entered`;
  const release = `${control}.release`;
  const timeout = `${control}.timeout`;
  const started = `${control}.started`;
  const completed = `${control}.completed`;
  const renderer = await import(pathToFileURL(rendererPath).href);

  /** encode one bounded standard-protocol frame */
  const frame = (value) => {
    const body = Buffer.from(JSON.stringify(value), "utf8");
    const prefix = Buffer.allocUnsafe(4);
    prefix.writeUInt32BE(body.length);
    return Buffer.concat([prefix, body]);
  };

  /** publish one complete frame without application logging */
  const writeFrame = (value) => {
    process.stdout.write(frame(value));
  };

  /** wait for the harness-owned first-exchange release */
  const waitForRelease = async () => {
    // let the production process deadline retire this child
    if (existsSync(timeout)) {
      await new Promise((resolve) => setTimeout(resolve, 5_500));
      return;
    }
    const deadline = Date.now() + 4_000;
    // poll bounded tmpfs state without using provider or network input
    while (!existsSync(release)) {
      // fail before the production renderer request deadline
      if (Date.now() >= deadline) {
        throw new Error("fixture release deadline");
      }
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
  };

  /** render after the first-exchange barrier */
  const render = async (request) => {
    const began = performance.now();
    appendFileSync(started, `${request.correlationId}\n`);
    // expose the barrier only for the first renderer exchange
    if (!existsSync(entered)) {
      writeFileSync(entered, "entered\n");
      await waitForRelease();
    }
    let response;
    try {
      const result = await renderer.renderPublicSsrDocument(request.input);
      response = {
        correlationId: request.correlationId,
        kind: "result",
        protocolVersion: PROTOCOL_VERSION,
        result,
      };
    } catch {
      response = {
        code: "RENDER_FAILED",
        correlationId: request.correlationId,
        kind: "error",
        message: "SSR render failed",
        protocolVersion: PROTOCOL_VERSION,
      };
    }
    appendFileSync(
      completed,
      `${JSON.stringify({ correlationId: request.correlationId, elapsedMs: Math.ceil(performance.now() - began) })}\n`
    );
    writeFrame(response);
  };

  // reject a mismatched artifact before publishing readiness
  if (
    renderer.artifactVersion !== ARTIFACT_VERSION ||
    typeof renderer.renderPublicSsrDocument !== "function"
  ) {
    process.exitCode = 65;
  } else {
    writeFrame({
      artifactVersion: ARTIFACT_VERSION,
      buildIdentity,
      kind: "ready",
      operationManifestVersion,
      protocolVersion: PROTOCOL_VERSION,
    });
    let buffered = Buffer.alloc(0);
    let work = Promise.resolve();
    // preserve the shipped process's serial frame order
    for await (const chunk of process.stdin) {
      buffered = Buffer.concat([buffered, chunk]);
      // drain every complete bounded frame before retaining the tail
      while (buffered.length >= 4) {
        const size = buffered.readUInt32BE(0);
        // poison malformed framing instead of retaining attacker-sized input
        if (size === 0 || size > FRAME_LIMIT) {
          process.exitCode = 66;
          break;
        }
        // retain a partial body until the next pipe read
        if (buffered.length < size + 4) {
          break;
        }
        const request = JSON.parse(buffered.subarray(4, size + 4));
        buffered = buffered.subarray(size + 4);
        work = work.then(() => render(request));
      }
      // stop decoding after a framing failure
      if (process.exitCode) {
        break;
      }
    }
    await work;
    // a clean EOF may not retain a partial frame
    if (buffered.length !== 0) {
      process.exitCode = 67;
    }
  }
}
