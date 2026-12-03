"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const { Buffer } = require("node:buffer");
const { createRequire } = require("node:module");
const express = require("express");
const {
  distribution,
  loadStaticRouterFixture,
} = require("./static_router_source_fixture.cjs");

const expressRequire = createRequire(require.resolve("express"));
const serve = expressRequire("serve-static");
const serveRequire = createRequire(expressRequire.resolve("serve-static"));
const parseUrl = serveRequire("parseurl");
const sender = serveRequire("send");
const senderPrototype = Object.getPrototypeOf(sender({}, "/"));
const knownDirectories = new Set([
  "",
  "assets",
  "a%2Fb",
  "a+b",
  "café",
  "emoji😀",
  "dir.name",
]);
const knownFiles = new Set([
  "asset.txt",
  "assets/file.js",
  "x#y.txt",
  "x?y.txt",
  "two words.txt",
  "two\\parts.txt",
]);
const modified = 1_750_000_000_000;

// compare inputs received by the package after the actual URL parser
function hex(value) {
  return Buffer.from(value ?? "", "utf8").toString("hex");
}

// use only the fixed virtual distribution and fully inert request classes
function cases() {
  const results = [];
  const add = (
    url,
    {
      method = "GET",
      original = url,
      range = "-",
      etag = "-",
      match = "-",
    } = {}
  ) =>
    results.push([
      `case-${results.length}`,
      method,
      url,
      original,
      range,
      etag,
      match,
    ]);
  for (const url of [
    "/",
    "/assets",
    "/assets/",
    "/assets%2f",
    "/ASSETS",
    "/asset.txt",
    "/assets//file.js",
    "/asset.txt/",
    "/asset.txt%2f",
    "/assets/file.js",
    "/assets/./file.js",
    "/assets/other/../file.js",
    "/./asset.txt",
    "/assets/../asset.txt",
    "/assets/../",
    "/assets/..",
    "/../asset.txt",
    "/assets/%2efixture",
    "/.hidden/asset.txt",
    "/assets/.x/../file.js",
    "/assets-not-there",
    "/inert-stat-fault",
    "/inert-not-directory",
    "/inert-name-too-long",
    "/%FF",
    "/%F0%9F",
    "/%00",
    "/%",
    "/%2",
    "/a%252Fb",
    "/a%2bb",
    "/a+b",
    "/caf%C3%A9",
    "/café",
    "/emoji😀",
    "/x%23y.txt",
    "/x%3Fy.txt",
    "/two%20words.txt",
    "/two%5Cparts.txt",
    "/dir.name",
    "////assets",
    "/assets?test=tag",
    "/assets#old",
  ]) {
    for (const method of ["GET", "HEAD", "POST", "head"]) add(url, { method });
  }
  add("/", { original: "/release?inert=1" });
  add("/", { original: "/release/?inert=1" });
  add("/assets", { original: "////release/assets?test=1&more='y'" });
  add("/assets", { original: "/release/assets?unicode=😀" });
  for (const suffix of [
    "",
    "?empty",
    "?",
    "?case=%",
    "?case=%A",
    "?case=%[",
    "?case=%é",
    "?case=à😀",
    "?q=%25%20&v=1",
    "?q=%2f",
    "?q='y'&a=b",
    "?v=<fixture>",
    "?q=value#fragment",
    "?v='&'=%'[]",
  ]) {
    for (const method of ["GET", "HEAD"]) {
      add(`/assets${suffix}`, { method });
    }
  }
  for (const range of [
    "bytes=0-3",
    "bytes=99999-",
    "bytes=-1024",
    "items=1-2",
  ]) {
    for (const etag of ["-", "*", '"other"']) {
      for (const match of ["-", '"other"']) {
        add("/assets/file.js", { range, etag, match });
        add("/assets/file.js", { method: "HEAD", range, etag, match });
      }
    }
  }
  // combine benign separator and name variants with exact decoded-path tracking
  for (const directory of [
    "assets",
    "/assets",
    "assets/",
    "assets/.",
    "./assets",
  ]) {
    for (const filename of [
      "file.js",
      "%66ile.js",
      "f%69le.js",
      "nope",
      "",
      "./file.js",
    ]) {
      for (const separator of ["/", "//", "%2f"]) {
        add(`/${directory}${separator}${filename}`);
      }
    }
  }
  return results;
}

// fail closed if the real middleware tries to stat outside the virtual store
function virtualStat(fullPath, callback) {
  assert.ok(
    fullPath === distribution || fullPath.startsWith(`${distribution}/`),
    "unexpected filesystem access"
  );
  const relative = path.relative(distribution, fullPath);
  assert.equal(currentTrace.length, 0);
  currentTrace.push(relative);
  const directory = knownDirectories.has(relative);
  if (directory || knownFiles.has(relative)) {
    return callback(
      null,
      Object.assign(Object.create(fs.Stats.prototype), {
        size: 2048,
        mtime: new Date(modified),
        isDirectory: () => directory,
      })
    );
  }
  const code =
    {
      "inert-stat-fault": "EIO",
      "inert-not-directory": "ENOTDIR",
      "inert-name-too-long": "ENAMETOOLONG",
    }[relative] ?? "ENOENT";
  return callback(Object.assign(new Error("synthetic stat"), { code }));
}

let currentTrace;
const fixtures = cases();

// observe actual serve-static framing without sockets, codecs or file streams
async function observe(middleware, row) {
  currentTrace = [];
  const [id, method, url, originalUrl, range, etag, match] = row;
  const headers = new Map();
  const value = (key) => headers.get(key) ?? "-";
  const optional = (val) => (val === "-" ? undefined : val);
  const result = await new Promise((finish) => {
    const req = {
      method,
      url,
      originalUrl,
      headers: {
        range: optional(range),
        "if-none-match": optional(etag),
        "if-match": optional(match),
      },
    };
    const res = {
      statusCode: 200,
      set: express.response.set,
      setHeader: (key, val) => headers.set(key.toLowerCase(), val),
      getHeader: (key) => headers.get(key.toLowerCase()),
      getHeaderNames: () => Array.from(headers.keys()),
      removeHeader: (key) => headers.delete(key.toLowerCase()),
      // record the selected stream window before a file body could open
      observeFile(window = "-") {
        finish([
          "file",
          this.statusCode,
          value("content-type"),
          value("cache-control"),
          value("content-length"),
          value("content-range"),
          window,
        ]);
      },
      end(body) {
        if (this.statusCode === 301) {
          finish([
            "directory",
            this.statusCode,
            hex(value("location")),
            value("content-length"),
            value("content-type"),
            value("content-security-policy"),
            value("x-content-type-options"),
            method === "HEAD" ? "-" : hex(body),
          ]);
        } else {
          this.observeFile();
        }
      },
    };
    middleware(req, res, (error) => {
      if (error) {
        finish([
          "forward",
          error.status,
          error.headers?.["Content-Range"] ?? "-",
          error.code === "EIO" ? "stat" : "-",
        ]);
      } else {
        finish(["continue"]);
      }
    });
  });
  return [
    id,
    ...result,
    currentTrace.length === 0 ? "-" : hex(currentTrace[0]),
  ].join("\t");
}

// isolate the pinned package hooks for this oracle process only
async function main() {
  if (process.argv[2] === "--inputs") {
    for (const [id, method, url, original, ...rest] of fixtures) {
      const parsed = parseUrl.original({ originalUrl: original });
      process.stdout.write(
        [
          id,
          method,
          hex(parseUrl({ url }).pathname),
          hex(parsed.pathname),
          hex(parsed.search),
          hex(parsed.hash),
          ...rest,
        ].join("\t") + "\n"
      );
    }
    return;
  }
  assert.equal(process.argv.length, 2);
  const { setHeaders } = loadStaticRouterFixture();
  const middleware = serve(distribution, { index: false, setHeaders });
  const priorStat = fs.stat;
  const priorStream = senderPrototype.stream;
  fs.stat = virtualStat;
  senderPrototype.stream = function inertRead(_path, options) {
    this.res.observeFile(
      `${options.start}:${this.res.getHeader("content-length")}`
    );
  };
  try {
    for (const row of fixtures) {
      process.stdout.write(`${await observe(middleware, row)}\n`);
    }
  } finally {
    fs.stat = priorStat;
    senderPrototype.stream = priorStream;
  }
}

void main();
