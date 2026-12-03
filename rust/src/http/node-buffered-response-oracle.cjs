"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const process = require("node:process");
const express = require("express");

// keep the same fixed UTC HTTP date fixtures as the file sender controls
function time(marker) {
  const values = { NOW: 0, NEXT: 1000, PREV: -1000 };
  return Object.hasOwn(values, marker)
    ? new Date(1445412480000 + values[marker]).toUTCString()
    : undefined;
}

// reproduce literal request/response metadata without canonicalizing header text
function header(value) {
  const replacements = {
    "-": undefined,
    EMPTY: "",
    "ASCII-TAG": '"3-qZk+NkcGgWq6PiVxeFDCbJzQ2J0"',
  };
  return Object.hasOwn(replacements, value) ? replacements[value] : value;
}

// run the actual Express buffered sender without the transport automatically adding headers
function run() {
  const lines = readFileSync("/fixture/buffered_response_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  const payloads = {
    ascii: Buffer.from("abc"),
    unicode: Buffer.from("Ferry ⛴️"),
    binary: Buffer.from([0, 255, 127]),
    empty: Buffer.alloc(0),
    none: undefined,
  };
  // drive the installed response and request prototypes over capture-only adapters
  for (const line of lines) {
    const [
      id,
      method,
      status,
      payload,
      generate,
      etag,
      modified,
      ifNoneMatch,
      ifModifiedSince,
      cacheControl,
      transfer,
      extra,
    ] = line.split("\t");
    assert.equal(extra, undefined);
    assert.ok(Object.hasOwn(payloads, payload));
    const app = express();
    app.set("etag", generate === "yes" ? "strong" : false);
    let digestCalls = 0;
    const referenceEtag = app.get("etag fn");
    // count only actual digest work; the stock empty tag uses a literal
    if (referenceEtag) {
      app.set("etag fn", (body, encoding) => {
        digestCalls += Number(body.length !== 0);
        return referenceEtag(body, encoding);
      });
    }
    const headers = new Map([
      ["content-type", "application/octet-stream"],
      ["etag", header(etag)],
      ["last-modified", time(modified)],
      ["transfer-encoding", transfer === "yes" ? "chunked" : undefined],
    ]);
    const request = Object.assign(Object.create(app.request), {
      method,
      headers: {
        "if-none-match": header(ifNoneMatch),
        "if-modified-since": time(ifModifiedSince),
        "cache-control": header(cacheControl),
      },
    });
    let ended = false;
    let contents;
    const response = Object.assign(Object.create(app.response), {
      req: request,
      statusCode: Number(status),
      // capture the headers written directly by the sender
      setHeader(name, value) {
        headers.set(name.toLowerCase(), value);
      },
      // preserve case-insensitive reads from the actual freshness getter
      getHeader(name) {
        return headers.get(name.toLowerCase());
      },
      // observe the exact response fields that survive finalization
      removeHeader(name) {
        headers.delete(name.toLowerCase());
      },
      // save the exact bytes selected by the sender without writing to a socket
      end(chunk, encoding) {
        assert.equal(ended, false);
        ended = true;
        contents = chunk == null ? undefined : Buffer.from(chunk, encoding);
      },
    });
    request.res = response;
    response.send(payloads[payload]);
    assert.ok(ended);
    const projection = [
      id,
      response.statusCode,
      headers.get("etag") ?? "-",
      headers.get("content-length") ?? "-",
      headers.get("content-type") ?? "-",
      headers.get("transfer-encoding") ?? "-",
      contents?.toString("hex") || "-",
      digestCalls,
    ];
    process.stdout.write(`${projection.join("\t")}\n`);
  }
}

module.exports = run;
