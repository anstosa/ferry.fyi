"use strict";

const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { readFileSync } = require("node:fs");
const http = require("node:http");
const net = require("node:net");
const process = require("node:process");
const { Duplex } = require("node:stream");
const { compileFunction } = require("node:vm");
const {
  brotliCompressSync,
  deflateSync,
  gzipSync,
  zstdCompressSync,
} = require("node:zlib");
const express = require("express");
const typeIs = require("type-is");
const ts = require("typescript");

// refuse process-level service listeners and socket connections
function noNetwork() {
  assert.fail("body policy fixture must remain in memory");
}

net.Server.prototype.listen = noNetwork;
net.Socket.prototype.connect = noNetwork;

// bind the four component parser options to the actual current definitions
function parsers() {
  const serverSource = readFileSync("/fixture/server.ts", "utf8");
  const nativeSource = readFileSync("/fixture/native.ts", "utf8");
  const shared = readFileSync("/fixture/leaderboards.ts", "utf8");
  const rawSource = readFileSync("/fixture/revenueCat.ts", "utf8");
  assert.ok(
    serverSource.includes(
      'app.use("/api/ads", express.json({ limit: "2kb" }));'
    )
  );
  assert.ok(serverSource.includes("app.use(express.json());"));
  assert.match(
    nativeSource,
    /const parseCandidate = express\.json\(\{\s*inflate: false,\s*limit: AUTOMATIC_CHECKIN_MAX_BODY_BYTES,\s*strict: true,\s*type: "application\/json",\s*\}\);/
  );
  assert.match(shared, /export const AUTOMATIC_CHECKIN_MAX_BODY_BYTES = 4096;/);
  assert.ok(
    rawSource.includes(
      'express.raw({ limit: "256kb", type: "application/json" })'
    )
  );
  return {
    native: loadNative(nativeSource, shared),
    ads: express.json({ limit: "2kb" }),
    json: express.json(),
    candidate: express.json({
      inflate: false,
      limit: 4096,
      strict: true,
      type: "application/json",
    }),
    raw: express.raw({ limit: "256kb", type: "application/json" }),
  };
}

// select exact native middleware closures without importing the parent module
function loadNative(nativeSource, sharedSource) {
  // find only one named initializer among the checked-in syntax trees
  function binding(text, name) {
    const file = ts.createSourceFile(
      "fixture.ts",
      text,
      ts.ScriptTarget.Latest,
      true
    );
    const matching = [];
    // walk metadata only; never execute a parent file or its imports
    function collect(node) {
      if (
        ts.isVariableDeclaration(node) &&
        ts.isIdentifier(node.name) &&
        node.name.text === name
      ) {
        matching.push(node.initializer);
      }
      ts.forEachChild(node, collect);
    }
    collect(file);
    assert.equal(matching.length, 1);
    assert.ok(matching[0]);
    return matching[0].getText();
  }
  // extract only the router.use closure that owns the native encoding check
  function encodingGate() {
    const file = ts.createSourceFile(
      "fixture.ts",
      nativeSource,
      ts.ScriptTarget.Latest,
      true
    );
    const matching = [];
    // ignore all other router middleware, imports and initialization
    function collect(node) {
      if (
        ts.isCallExpression(node) &&
        node.expression.getText() === "router.use" &&
        node.arguments.length === 1 &&
        ts.isArrowFunction(node.arguments[0]) &&
        node.arguments[0].getText().includes('"unsupported_encoding"')
      ) {
        matching.push(node.arguments[0]);
      }
      ts.forEachChild(node, collect);
    }
    collect(file);
    assert.equal(matching.length, 1);
    assert.ok(
      matching[0].getStart() <
        nativeSource.indexOf("const requireCandidateMediaType")
    );
    return matching[0].getText();
  }
  const names = [
    "isCandidateRequest",
    "candidateOutcomeFor",
    "sendNativeFailure",
    "requireCandidateMediaType",
    "requireCandidateContentLength",
    "nativeErrorHandler",
  ];
  const scope = [
    "AUTOMATIC_CHECKIN_MAX_BODY_BYTES",
    "AUTOMATIC_CHECKIN_OUTCOMES",
  ].map((name) => `const ${name} = ${binding(sharedSource, name)};`);
  const closures = names.map(
    (name) => `const ${name} = ${binding(nativeSource, name)};`
  );
  const { outputText } = ts.transpileModule(
    [
      ...scope,
      ...closures,
      `const requireNativeIdentity = ${encodingGate()};`,
      "return { requireNativeIdentity, requireCandidateMediaType, requireCandidateContentLength, nativeErrorHandler };",
    ].join("\n"),
    {
      compilerOptions: {
        target: ts.ScriptTarget.ES2022,
        module: ts.ModuleKind.CommonJS,
      },
    }
  );
  // record only public status and candidate outcome
  function sendCandidateFailure(response, status, outcome, generation) {
    assert.equal(generation, null);
    response.refuse("candidate", status, outcome);
  }
  // record only public status and router error code
  function sendNativeError(response, status, error, generation) {
    assert.equal(generation, null);
    response.refuse("native", status, error);
  }
  return compileFunction(outputText, [
    "sendCandidateFailure",
    "sendNativeError",
    "authenticationContexts",
  ])(sendCandidateFailure, sendNativeError, new WeakMap());
}

// feed the installed node HTTP and express parser through one generated duplex
function exchange(parser, native, name, mode, media, charset, representation) {
  const nativePath =
    name === "candidate"
      ? "/candidates"
      : name === "candidate-alias"
        ? "/CANDIDATES"
        : null;
  const codecs = {
    gzip: gzipSync,
    deflate: deflateSync,
    br: brotliCompressSync,
    zstd: zstdCompressSync,
  };
  const hasBody = mode !== "absent" && mode !== "gzip-no-framing";
  const coding = mode.startsWith("gzip") ? "gzip" : mode;
  const encoded = Object.hasOwn(codecs, coding);
  const wire =
    encoded && hasBody
      ? codecs[coding](
          representation,
          mode === "gzip-declared" ? { level: 0 } : undefined
        )
      : representation;
  // the declared-size cases use a single stored block with fixed framing overhead
  if (mode === "gzip-declared") {
    assert.equal(wire.length, representation.length + 23);
  }
  return new Promise((resolve, reject) => {
    let projection;
    const server = http.createServer((req, res) => {
      let parserStatus;
      const capture = {
        // retain parser status independently of the final wire envelope
        refuse(shape, status, detail) {
          projection = `${parserStatus ?? status}\t${shape}:${status}:${detail}`;
          res.end();
        },
      };
      // apply the actual router encoding and candidate guards before express json
      if (nativePath) {
        req.path = req.url;
        req.is = (expected) => typeIs(req, [expected]);
        req.get = (header) => req.headers[header];
        let proceeds = false;
        // run only the relevant source-order guards without invoking authentication
        native.requireNativeIdentity(req, capture, () => {
          native.requireCandidateMediaType(req, capture, () => {
            native.requireCandidateContentLength(req, capture, () => {
              proceeds = true;
            });
          });
        });
        // the refusing guard already terminated the response
        if (!proceeds) {
          return;
        }
      }
      parser(req, res, (error) => {
        // distinguish a matched parser from passthrough on unselected media
        if (error) {
          // native error handling branches on the unnormalized path
          if (nativePath) {
            parserStatus = error.status;
            native.nativeErrorHandler(error, req, capture);
            return;
          }
          projection = `${error.status}\trejected`;
        } else if (req.body === undefined) {
          projection = "200\tunselected";
        } else if (name === "raw") {
          assert.deepEqual(req.body, representation);
          projection = `200\t${req.body.length}`;
        } else {
          assert.equal(typeof req.body.fixture, "string");
          assert.deepEqual(
            Buffer.from(JSON.stringify(req.body)),
            representation
          );
          projection = `200\t${representation.length}`;
        }
        res.end();
      });
    });
    const socket = new Duplex({
      // all incoming bytes are generated locally below
      read() {},
      // discard response bytes; only the parser projection is retained
      write(_chunk, _encoding, done) {
        done();
      },
    });
    socket.on("error", reject);
    socket.on("finish", () => socket.destroy());
    socket.on("close", () => {
      // treat a missing result as a fixture failure
      if (projection === undefined) {
        reject(new Error("body parser did not return"));
      } else {
        resolve(projection);
      }
    });
    server.emit("connection", socket);
    const content = media === "json" ? "application/json" : "text/plain";
    const charsetValue = charset === "-" ? "" : `; charset=${charset}`;
    const chunked = hasBody && mode !== "identity" && mode !== "gzip-declared";
    const fields = [
      `POST ${nativePath ?? "/fixture"} HTTP/1.1`,
      "Host: fixture.invalid",
      "Connection: close",
      `Content-Type: ${content}${charsetValue}`,
    ];
    // missing framing is different from a present content length
    if (hasBody) {
      fields.push(
        chunked
          ? "Transfer-Encoding: chunked"
          : `Content-Length: ${wire.length}`
      );
    }
    // pair each named decoder with its own valid encoded representation
    if (encoded) {
      fields.push(`Content-Encoding: ${coding}`);
    }
    socket.push(Buffer.from(`${fields.join("\r\n")}\r\n\r\n`));
    // use only legitimate fixture framing to exercise streaming size accounting
    if (chunked) {
      socket.push(`${wire.length.toString(16)}\r\n`);
    }
    socket.push(wire);
    // finish the generated trailer-free stream
    if (chunked) {
      socket.push("\r\n0\r\n\r\n");
    }
  });
}

// compare one fixed set of synthetic body sizes and decoder outcomes
async function main() {
  const selection = parsers();
  const cases = readFileSync("/fixture/body_policy_cases.tsv", "utf8")
    .trimEnd()
    .split("\n");
  // emit every selected case or fail the full comparison
  for (const line of cases) {
    const [id, name, mode, length, media, charset, extra] = line.split("\t");
    assert.equal(extra, undefined);
    const empty = Buffer.byteLength('{"fixture":""}');
    const bytes = Number(length);
    assert.ok(Number.isSafeInteger(bytes) && bytes <= 262145);
    const noBody = mode === "absent" || mode === "gzip-no-framing";
    assert.ok(noBody ? bytes === 0 : bytes >= empty);
    const representation = noBody
      ? Buffer.alloc(0)
      : name === "raw"
        ? Buffer.alloc(bytes, 0xa5)
        : Buffer.from(JSON.stringify({ fixture: "a".repeat(bytes - empty) }));
    assert.equal(representation.length, bytes);
    const result = await exchange(
      selection[name === "candidate-alias" ? "candidate" : name],
      selection.native,
      name,
      mode,
      media,
      charset,
      representation
    );
    process.stdout.write(`${id}\t${result}\n`);
  }
}

// return a failed test rather than partial successful output
function fail(error) {
  process.stderr.write(`${error.stack}\n`);
  process.exitCode = 1;
}

main().catch(fail);
