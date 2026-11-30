import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import path from "node:path";
import { pathToFileURL } from "node:url";

const MAX_INPUT_BYTES = 65_536;
const WARMUP = 12;
const SAMPLES = 64;

// read one bounded private fixture payload without logging its contents
async function fixtureInput() {
  const chunks = [];
  let bytes = 0;
  // refuse an oversized input as soon as it crosses the fixture boundary
  for await (const chunk of process.stdin) {
    bytes += chunk.length;
    assert.ok(bytes <= MAX_INPUT_BYTES, "renderer fixture input is too large");
    chunks.push(chunk);
  }
  const input = JSON.parse(
    new TextDecoder("utf-8", { fatal: true }).decode(Buffer.concat(chunks))
  );
  assert.ok(
    input &&
      input.renderedAt === 1_775_000_000_000 &&
      input.requestUrl === "http://ferry.fyi/about" &&
      input.seoBaseUrl === "http://ferry.fyi" &&
      input.seoHost === "ferry.fyi" &&
      input.seoPathname === "/about" &&
      input.snapshot?.canonicalPath === "/about" &&
      input.snapshot?.routeId === "about" &&
      input.snapshot?.sources?.editorial?.value?.contentRevision ===
        "fixture-revision",
    "renderer input is not the fixed public About fixture"
  );
  return input;
}

// use only the bundle staged by the checker in the read-only namespace
const [artifact, ...extra] = process.argv.slice(2);
assert.equal(extra.length, 0);
assert.match(
  artifact ?? "",
  /^\/dev\/shm\/ferry-app-renderer-[\w-]+\/built-renderer\/entry-server\.mjs$/u
);
const input = await fixtureInput();
const importStart = process.hrtime.bigint();
const renderer = await import(pathToFileURL(path.resolve(artifact)).href);
const artifactImportNs = Number(process.hrtime.bigint() - importStart);
assert.ok(
  renderer.artifactVersion === 1,
  "unexpected renderer artifact version"
);
assert.equal(typeof renderer.renderPublicSsrDocument, "function");

let htmlBytes;
let htmlSha1;
const durations = [];
// time the actual artifact call and validate its public HTML outside the sample
for (let index = 0; index < 1 + WARMUP + SAMPLES; index += 1) {
  const start = process.hrtime.bigint();
  const result = await renderer.renderPublicSsrDocument(input);
  durations.push(Number(process.hrtime.bigint() - start));
  assert.ok(result.mode === "snapshot" && typeof result.html === "string");
  const bytes = Buffer.byteLength(result.html);
  const digest = createHash("sha1").update(result.html).digest("hex");
  htmlBytes ??= bytes;
  htmlSha1 ??= digest;
  assert.ok(
    bytes === htmlBytes && digest === htmlSha1,
    "unstable fixture HTML"
  );
}

// publish time and byte parity only, never the rendered HTML or input
console.log(
  JSON.stringify({
    artifact_import_ns: artifactImportNs,
    first_render_ns: durations[0],
    render_ns: durations.slice(1 + WARMUP),
    html_bytes: htmlBytes,
    html_sha1: htmlSha1,
  })
);
