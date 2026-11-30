"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { createRequire } = require("node:module");
const fs = require("node:fs");
const path = require("node:path");
const process = require("node:process");
const express = require("express");
const {
  loadStaticRouterFixture,
} = require("./static_router_source_fixture.cjs");

const expressRequire = createRequire(require.resolve("express"));
const acceptsRequire = createRequire(expressRequire.resolve("accepts"));
const negotiatorRequire = createRequire(acceptsRequire.resolve("negotiator"));
const parseUrl = expressRequire("parseurl");

// bind the nested dependency actually selected by Express rather than the hoisted copy
assert.equal(acceptsRequire("negotiator/package.json").version, "1.1.0");
const mediaPackage = path.resolve(
  path.dirname(negotiatorRequire.resolve("content-type")),
  "../package.json"
);
assert.equal(
  JSON.parse(fs.readFileSync(mediaPackage, "utf8")).version,
  "2.1.0"
);

// build inert aggregate header and route conditions without running an HTTP listener
function cases() {
  const focused = [
    undefined,
    "",
    " ",
    "*/*",
    "text/*",
    "text/plain",
    "text/html",
    "TEXT/HTML",
    "application/json",
    "text/html;q=0",
    "*/*;q=0",
    "text/html, text/plain",
    "text/plain, text/html, text/plain",
    "text/html;q=.9, text/plain;q=.8",
    "text/*;q=.75, text/html;q=.2",
    "text/plain;q=0, */*",
    "*/html;q=.7",
    "text/html;q=0, text/html;q=1",
    "text/html;q=bogus",
    "text/html;q=1junk",
    "text/plain;q=0e+xyz, text/html;q= .5",
    "text/html;q=Infinity",
    "text/plain;q=-Infinity,text/html;q=Infinity",
    "text/html;q=Infinity,text/plain;q=Infinity",
    "*/*;q=-1",
    "text/plain;q=-0,text/html;q=+1.",
    "text/plain;q=0x5",
    "text/html;q=1e+",
    "text/plain;q=.0000000000000000000000001",
    "text/html;q=1e999",
    "text/html;foo=bar",
    "text/html;foo=*",
    "text/html;foo",
    "text/html;=yes",
    "text/html;foo=yes;FOO=*",
    'text/plain;foo="a,b;c";foo="*";q=1',
    'text/html;q="0.9";invalid=value',
    'text/plain;q="";q=1',
    'text/html;q="',
    'text/html;foo="a,b; c";q=1, text/plain',
    'text/html;foo="a\\"b,c"',
    "text/html;q =1",
    "text/html;Q=.5",
    "text/plain; ;q=.8",
    "text/html ;q=.7",
    "text /html;q=1",
    "text/ html",
    "text/html/else",
    "text/html;foo=\n*,text/plain",
    "text/html;foo=\u2028*,text/plain",
    "\ufefftext/html\u00a0",
    "\u0085text/html",
    "text/html;K=value;K=*",
    "text/html;ΟΣ=value;ος=*",
    "text/html;foo=value;foo=;q=.4",
    ",text/html,,text/plain,,",
    "text/html;foo=\u00a0; q=.8",
  ];
  const output = focused.flatMap((accept, index) => [
    [`get-${index}`, "GET", "/index.html", accept],
    [`head-${index}`, "HEAD", "/INDEX.HTML/?preview=1", accept],
  ]);
  // route matching is checked through the actual Express layer before formatting
  for (const [index, target] of [
    "/index.html?",
    "/index.html?x=y",
    "/Index.Html/",
    "/index.html//",
    "/%69ndex.html",
    "/asset/index.html",
    "/indexXhtml",
    "/index.html.extra",
    "/index.HTML ",
    "//index.html",
    "/index.html#preview",
    "http://fixture.invalid/index.html",
  ].entries()) {
    output.push([`path-${index}`, "GET", target, "text/html"]);
  }
  for (const method of ["POST", "OPTIONS", "PUT", "DELETE", "get", "head"]) {
    output.push([`method-${method}`, method, "/index.html", "text/plain"]);
  }
  const types = [
    "text/plain",
    "text/html",
    "*/*",
    "text/*",
    "*/html",
    "application/json",
    "TEXT/PLAIN",
    "bad",
  ];
  const params = [
    "",
    ";q=0",
    ";q=1",
    ";q=.9",
    ";q=-1",
    ";q=nan",
    ';q="1.2x"',
    ";q=+Infinity",
    ";q=1e-999",
    ";p=x;P=*",
    ';p="*"',
    ';p="x,y;z"',
  ];
  let state = 0x9abd45c7;
  // deterministic pseudo-random choices cover mixed priorities, duplicates and constraints
  const take = (array) => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return array[Math.floor((state / 2 ** 32) * array.length)];
  };
  for (let index = 0; index < 4096; index += 1) {
    const header = Array.from(
      { length: 1 + (index % 7) },
      () => `${take(types)}${take(params)}`
    ).join(", ");
    output.push([
      `matrix-${index}`,
      index % 2 === 0 ? "GET" : "HEAD",
      "/index.html",
      header,
    ]);
  }
  return output;
}

// use current Express select/redirect implementations, stubbing only the response sink
function observe(layer, [id, method, url, accept]) {
  const request = Object.assign(Object.create(express.request), {
    method,
    url,
    headers: accept === undefined ? {} : { accept },
  });
  const pathname = parseUrl(request).pathname;
  if (!layer.match(pathname) || !layer.route._handlesMethod(method)) {
    return [id, "continue"];
  }
  const headers = new Map();
  let sent;
  const response = Object.assign(Object.create(express.response), {
    req: request,
    getHeader: (key) => headers.get(key.toLowerCase()),
    setHeader: (key, value) => headers.set(key.toLowerCase(), value),
    end(chunk) {
      sent = chunk === undefined ? "-" : Buffer.from(chunk).toString("hex");
    },
  });
  layer.route.stack[0].handle(request, response);
  return [
    id,
    response.statusCode,
    ...[
      "location",
      "cache-control",
      "cdn-cache-control",
      "surrogate-control",
      "vary",
      "content-type",
      "content-length",
    ].map((key) => headers.get(key) ?? "-"),
    sent,
  ];
}

const inputs = cases();
if (process.argv[2] === "--inputs") {
  process.stdout.write(
    inputs
      .map(
        ([id, method, url, accept]) =>
          [
            id,
            method,
            parseUrl({ url }).pathname,
            accept === undefined ? "-" : Buffer.from(accept).toString("hex"),
          ].join("\t") + "\n"
      )
      .join("")
  );
} else {
  assert.equal(process.argv.length, 2);
  const { router } = loadStaticRouterFixture();
  const [layer] = router.stack;
  assert.equal(layer.route.path, "/index.html");
  assert.equal(layer.route.stack.length, 1);
  process.stdout.write(
    inputs.map((row) => `${observe(layer, row).join("\t")}\n`).join("")
  );
}
