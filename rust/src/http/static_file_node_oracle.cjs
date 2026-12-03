"use strict";

const assert = require("node:assert/strict");
const { createRequire } = require("node:module");
const path = require("node:path");
const process = require("node:process");
const {
  distribution,
  loadStaticRouterFixture,
} = require("./static_router_source_fixture.cjs");

const { response: expressResponse } = require("express");
const expressRequire = createRequire(require.resolve("express"));
const serveStatic = expressRequire("serve-static");
const serveRequire = createRequire(expressRequire.resolve("serve-static"));
const send = serveRequire("send");
const senderRequire = createRequire(serveRequire.resolve("send"));
const { types: extensions } = senderRequire("mime-types");

// emit varied metadata from the actual sender, including uncommon MIME types
function fixtures() {
  const seconds = Date.UTC(2025, 7, 22, 17, 15, 39);
  const first = [
    ["worker", "assets/service-worker.js", "GET", 20, seconds + 432],
    ["html", "assets/deep/index.html", "HEAD", 20, seconds],
    ["uppercase-html", "Assets/fixture.HTML", "GET", 20, seconds],
    ["svg", "assets/map.SVG", "GET", 20, seconds],
    ["kelvin-extension", "asset.pKpass", "HEAD", 20, seconds],
    ["odd-extension", "io.CſS", "HEAD", 20, seconds],
    ["leading-dot", ".svg", "GET", 20, seconds],
    ["empty-extension", "asset.txt.", "GET", 20, seconds],
    ["default-file", "logo.svg", "GET", 20, seconds],
    ["post-fallthrough", "logo.svg", "POST", 20, seconds],
    ["empty-file", "empty.txt", "GET", 0, 0],
    [
      "range",
      "assets/entry.js",
      "GET",
      20,
      seconds,
      "-",
      "-",
      "-",
      "-",
      "bytes=3-6",
    ],
    [
      "head-range",
      "assets/entry.js",
      "HEAD",
      20,
      seconds,
      "-",
      "-",
      "-",
      "-",
      "bytes=1-2",
    ],
    [
      "range-bad",
      "assets/entry.js",
      "GET",
      20,
      seconds,
      "-",
      "-",
      "-",
      "-",
      "bytes=50-",
    ],
    ["failed-precondition", "assets/entry.js", "GET", 20, seconds, '"other"'],
    [
      "fresh",
      "assets/entry.js",
      "GET",
      20,
      seconds + 999,
      "-",
      "-",
      "-",
      seconds,
    ],
    ["unmodified", "assets/entry.js", "GET", 20, seconds + 999, "-", seconds],
    ["modified", "assets/entry.js", "GET", 20, seconds, "-", seconds - 1_000],
    [
      "old-parse-refusal",
      "robots.txt",
      "GET",
      20,
      -62_198_755_200_001,
      "-",
      seconds,
    ],
    [
      "old-year-shift",
      "robots.txt",
      "GET",
      20,
      -62_167_219_200_000,
      "-",
      "-",
      "-",
      946684800000,
    ],
    [
      "range-when-stale",
      "openapi.json",
      "GET",
      20,
      seconds,
      "-",
      "-",
      "-",
      "-",
      "bytes=3-6",
      '"stale"',
    ],
    ["negative-epoch", "index.css", "HEAD", 20, -1],
    ["min-date", "index.css", "HEAD", 20, -8_640_000_000_000_000],
    ["max-date", "index.css", "HEAD", 20, 8_640_000_000_000_000],
    ["large-file", "big.bin", "HEAD", Number.MAX_SAFE_INTEGER, 0],
  ];
  const tag = `W/"14-${seconds.toString(16)}"`;
  first.push(
    ["etag-fresh", "assets/entry.js", "HEAD", 20, seconds, "-", "-", tag],
    [
      "etag-range",
      "assets/entry.js",
      "GET",
      20,
      seconds,
      "-",
      "-",
      "-",
      "-",
      "bytes=4-9",
      tag,
    ],
    [
      "range-date",
      "assets/entry.js",
      "GET",
      20,
      seconds + 999,
      "-",
      "-",
      "-",
      "-",
      "bytes=4-9",
      seconds,
    ],
    [
      "range-date-stale",
      "assets/entry.js",
      "GET",
      20,
      seconds,
      "-",
      "-",
      "-",
      "-",
      "bytes=4-9",
      seconds - 1000,
    ],
    [
      "no-cache",
      "service-worker.js",
      "GET",
      20,
      seconds,
      "-",
      "-",
      tag,
      "-",
      "-",
      "-",
      "max-age=0, no-cache",
    ],
    [
      "precondition-beats-fresh",
      "asset.css",
      "HEAD",
      20,
      seconds,
      '"other"',
      "-",
      tag,
      seconds,
    ]
  );
  // compare the complete installed extension map, not a handpicked MIME catalog
  for (const ext of Object.keys(extensions).sort()) {
    first.push([`mime-${ext}`, `asset.${ext}`, "HEAD", 10, seconds]);
  }
  // sample emitted dates and their downstream parsing across the Node Date range
  for (let offset = 0; offset < 1024; offset += 1) {
    const number = offset * 16_650_879_765_391 - 8_640_000_000_000_000;
    first.push(
      [`date-${offset}`, "inert.txt", "HEAD", 10, number],
      [
        `date-conditional-${offset}`,
        "inert.txt",
        "HEAD",
        10,
        number,
        "-",
        "-",
        "-",
        seconds,
      ]
    );
  }
  return first.map((row) =>
    Array.from({ length: 12 }, (_, index) => row[index] ?? "-")
  );
}

// display exact selected response headers and the actual sender's read window
function observe(
  setHeaders,
  [
    id,
    relative,
    method,
    size,
    time,
    match,
    unmodified,
    noneMatch,
    modified,
    range,
    ifRange,
    cacheControl,
  ]
) {
  if (method !== "GET" && method !== "HEAD") {
    let continued = false;
    serveStatic(distribution)({ method }, {}, () => {
      continued = true;
    });
    assert.ok(continued);
    return [id, "continue"];
  }
  const headers = new Map();
  let read;
  let forwarded;
  const response = {
    statusCode: 200,
    set: expressResponse.set,
    getHeader: (key) => headers.get(key.toLowerCase()),
    setHeader: (key, value) => headers.set(key.toLowerCase(), value),
    removeHeader: (key) => headers.delete(key.toLowerCase()),
    end: () => {},
  };
  const optional = (value) => (value === "-" ? undefined : value);
  const asDate = (value) =>
    value === "-" ? undefined : new Date(value).toUTCString();
  const request = {
    method,
    headers: {
      "if-match": optional(match),
      "if-unmodified-since": asDate(unmodified),
      "if-none-match": optional(noneMatch),
      "if-modified-since": asDate(modified),
      range: optional(range),
      "if-range":
        typeof ifRange === "number" ? asDate(ifRange) : optional(ifRange),
      "cache-control": optional(cacheControl),
    },
  };
  const pathname = path.resolve(distribution, relative);
  const stream = send(request, pathname);
  stream.res = response;
  stream.on("headers", setHeaders);
  stream.on("error", (error) => {
    forwarded = [error.status, error.headers?.["Content-Range"] ?? "-"];
  });
  // don't open or retain fixture files: hold the actual computed read plan
  stream.stream = (_path, options) => {
    read = `${options.start}:${headers.get("content-length")}`;
  };
  stream.send(pathname, {
    size,
    mtime: new Date(time),
    ctime: new Date(time),
    ino: 1,
  });
  if (forwarded) return [id, "forward", ...forwarded];
  return [
    id,
    response.statusCode,
    ...[
      "etag",
      "last-modified",
      "accept-ranges",
      "cache-control",
      "cdn-cache-control",
      "surrogate-control",
      "vary",
      "content-type",
      "content-length",
      "content-range",
    ].map((key) => headers.get(key) ?? "-"),
    read ?? "-",
  ];
}

const inputs = fixtures();
if (process.argv[2] === "--inputs") {
  process.stdout.write(inputs.map((row) => `${row.join("\t")}\n`).join(""));
} else {
  assert.equal(process.argv.length, 2);
  const { setHeaders } = loadStaticRouterFixture();
  process.stdout.write(
    inputs.map((row) => `${observe(setHeaders, row).join("\t")}\n`).join("")
  );
}
