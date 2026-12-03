"use strict";

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const process = require("node:process");
const send = require("send");

// convert exact synthetic times into the same header representation as send
function dateHeader(marker) {
  // use a known rejected strict ISO hour for the invalid-date cases
  if (marker === "INVALID" || marker === "BAD-DATE") {
    return "2015-10-21T25:00:00Z";
  }
  const clock = 1445412480000;
  const offsets = { PREV: -1000, NOW: 0, NEXT: 1000 };
  return Object.hasOwn(offsets, marker)
    ? new Date(clock + offsets[marker]).toUTCString()
    : optional(marker);
}

// represent absent properties without modifying literal header spelling
function optional(text) {
  return text === "-" ? undefined : text === "EMPTY" ? "" : text;
}

// capture the installed sender before it opens an actual file body
function senderResult({
  length,
  method,
  accepts = true,
  etag,
  modified,
  requestHeaders,
  originalStatus = 200,
}) {
  const headers = new Map([
    ["etag", optional(etag)],
    ["last-modified", dateHeader(modified)],
    ["cache-control", "public, max-age=3600"],
    ["content-language", "en"],
    ["content-encoding", "fixture"],
  ]);
  const removed = [];
  let ended = false;
  let failure;
  let read;
  const response = {
    statusCode: originalStatus,
    // preserve the case-insensitive response header interface
    getHeader(name) {
      return headers.get(name.toLowerCase());
    },
    // capture the sender's exact header values
    setHeader(name, value) {
      headers.set(name.toLowerCase(), value);
    },
    // retain the ordered strip-set emitted by a 304 response
    removeHeader(name) {
      removed.push(name);
      headers.delete(name.toLowerCase());
    },
    // HEAD and 304 must stop without allocating a file stream
    end() {
      assert.ok(method === "HEAD" || this.statusCode === 304);
      ended = true;
    },
  };
  const request = { method, headers: requestHeaders };
  const sender = send(request, "/fixture.js", {
    acceptRanges: accepts,
    cacheControl: false,
    etag: false,
    lastModified: false,
  });
  sender.res = response;
  sender.on("error", (error) => {
    assert.ok(error.status === 412 || error.status === 416);
    // only a failed range carries content-range into the error handler
    if (error.status === 416) {
      assert.equal(
        error.headers["Content-Range"],
        response.getHeader("Content-Range")
      );
    }
    failure = error.status;
  });
  // capture the already-resolved read bounds instead of reading from disk
  sender.stream = (path, options) => {
    assert.equal(path, "/fixture.js");
    read = `${options.start}-${options.end}`;
  };
  sender.send("/fixture.js", { size: Number(length) });
  assert.equal(
    Number(Boolean(failure)) + Number(Boolean(read)) + Number(ended),
    1
  );
  assert.equal(response.getHeader("ETag"), optional(etag));
  assert.equal(response.getHeader("Last-Modified"), dateHeader(modified));
  assert.equal(response.getHeader("Cache-Control"), "public, max-age=3600");
  return [
    failure ?? response.statusCode,
    response.getHeader("Accept-Ranges") ?? "-",
    response.getHeader("Content-Range") ?? "-",
    response.getHeader("Content-Length") ?? "-",
    read ?? "-",
    removed.join(",") || "-",
  ];
}

// exercise the installed send() status and exact read window with no asset I/O
function run() {
  const cases = readFileSync("/fixture/static_range_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  // keep the representation lengths and headers fixed in the synthetic matrix
  for (const line of cases) {
    const [id, length, method, accepts, range, ifRange, etag, modified, extra] =
      line.split("\t");
    assert.equal(extra, undefined);
    const result = senderResult({
      length,
      method,
      accepts: accepts === "yes",
      etag,
      modified,
      requestHeaders: {
        range: range === "TAB" ? "\tbytes=0-2" : optional(range),
        "if-range": dateHeader(ifRange),
      },
    });
    assert.equal(result.pop(), "-");
    process.stdout.write(`${[id, ...result].join("\t")}\n`);
  }
  const conditionalCases = readFileSync(
    "/fixture/static_asset_cases.tsv",
    "utf8"
  )
    .trimEnd()
    .split("\n");
  // apply all combinations to the same installed sender, not a fresh() stand-in
  for (const line of conditionalCases) {
    const [
      id,
      status,
      method,
      etag,
      modified,
      ifMatch,
      ifUnmodifiedSince,
      ifNoneMatch,
      ifModifiedSince,
      cacheControl,
      range,
      ifRange,
      extra,
    ] = line.split("\t");
    assert.equal(extra, undefined);
    const fields = [
      id,
      ...senderResult({
        length: 20,
        method,
        etag,
        modified,
        originalStatus: Number(status),
        requestHeaders: {
          "if-match": ifMatch === "TAB-MATCH" ? '\t"slot"' : optional(ifMatch),
          "if-unmodified-since": dateHeader(ifUnmodifiedSince),
          "if-none-match": optional(ifNoneMatch),
          "if-modified-since": dateHeader(ifModifiedSince),
          "cache-control": optional(cacheControl),
          range: optional(range),
          "if-range": dateHeader(ifRange),
        },
      }),
    ];
    process.stdout.write(`${fields.join("\t")}\n`);
  }
}

module.exports = run;
