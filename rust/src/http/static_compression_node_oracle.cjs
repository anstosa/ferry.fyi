// observe the installed compression middleware through an inert response object
const assert = require("node:assert/strict");
const { Buffer } = require("node:buffer");
const { EventEmitter } = require("node:events");
const { readFileSync } = require("node:fs");
const process = require("node:process");
const { createInterface } = require("node:readline");
const zlib = require("node:zlib");

// preserve the source ordering that bypasses compression for /index.html
const source = readFileSync("server/controllers/static/index.ts", "utf8");
const redirectPosition = source.indexOf('staticRouter.get("/index.html"');
const compressionPosition = source.indexOf("staticRouter.use(compression())");
assert.ok(redirectPosition >= 0);
assert.ok(compressionPosition > redirectPosition);

let selectedCodec;

// stand in for a codec while retaining the middleware's complete decision path
class InertCodec extends EventEmitter {
  // accept a flush request
  flush() {}

  // accept backpressure pause
  pause() {}

  // accept backpressure resume
  resume() {}

  // accept a codec input chunk
  write() {
    return true;
  }

  // finish without producing bytes
  end() {
    this.emit("end");
  }
}

// record codec construction without executing compression
function codec(name) {
  // capture construction of the selected codec
  return () => {
    selectedCodec = name;
    return new InertCodec();
  };
}

// node exposes configurable non-writable compatibility properties
Object.defineProperty(zlib, "createBrotliCompress", { value: codec("br") });
Object.defineProperty(zlib, "createGzip", { value: codec("gzip") });
Object.defineProperty(zlib, "createDeflate", { value: codec("deflate") });
const compression = require("compression")();

// retain just the ServerResponse surface used by compression and on-headers
class InertResponse extends EventEmitter {
  // initialize the inert header store
  constructor() {
    super();
    this.headersSent = false;
    this.statusCode = 200;
    this.headers = new Map();
  }

  // read a header case-insensitively
  getHeader(name) {
    return this.headers.get(name.toLowerCase())?.value;
  }

  // replace one inert header
  setHeader(name, value) {
    this.headers.set(name.toLowerCase(), { name, value });
  }

  // remove one inert header
  removeHeader(name) {
    this.headers.delete(name.toLowerCase());
  }

  // commit inert response headers
  writeHead(status) {
    this.statusCode = status;
    this.headersSent = true;
    this._header = true;
    return this;
  }

  // accept an inert body chunk
  write() {
    return true;
  }

  // finish the inert response
  end() {
    return this;
  }
}

// decode the shared absent and explicit-empty markers
function optional(value) {
  return value === "-" ? undefined : value === "~" ? "" : value;
}

// encode an observed response header for the line protocol
function field(value) {
  return value === undefined ? "-" : value === "" ? "~" : String(value);
}

// exercise one row through the real middleware and fake transport
function observe(line) {
  const fields = line.split("\t");
  assert.equal(fields.length, 11);
  const [
    id,
    route,
    method,
    contentType,
    cache,
    vary,
    length,
    encoding,
    accept,
    body,
    bodyLength,
  ] = fields;
  const response = new InertResponse();
  const initial = {
    "Content-Type": optional(contentType),
    "Cache-Control": optional(cache),
    Vary: optional(vary),
    "Content-Length": optional(length),
    "Content-Encoding": optional(encoding),
  };
  // install only fields represented by the fixture
  for (const [name, value] of Object.entries(initial)) {
    // omit absent fixture headers
    if (value !== undefined) response.setHeader(name, value);
  }
  selectedCodec = undefined;
  // emit either a buffered or streaming response
  const send = () => {
    const bytes = Buffer.alloc(Number(bodyLength), 0x61);
    // a write commits headers before a length can be inferred
    if (body === "stream") response.write(bytes);
    else response.end(bytes);
    // finish a separately written stream
    if (body === "stream") response.end();
  };
  // the redirect handler is registered before the middleware
  if (route === "redirect") send();
  else {
    assert.equal(route, "middleware");
    const headers = {};
    const acceptEncoding = optional(accept);
    // preserve the difference between a missing and empty request header
    if (acceptEncoding !== undefined)
      headers["accept-encoding"] = acceptEncoding;
    compression({ method, headers }, response, send);
  }
  return [
    id,
    selectedCodec ?? "-",
    field(response.getHeader("Vary")),
    field(response.getHeader("Content-Encoding")),
    field(response.getHeader("Content-Length")),
  ].join("\t");
}

// regenerate the exact checked-in explicit MIME overrides on demand
if (process.argv[2] === "--mime-table") {
  const database = require("mime-db");
  process.stdout.write(
    "// @generated from the installed mime-db explicit compressibility fields.\n" +
      "// checked by rust/tools/check-static-compression.py; do not edit manually.\n\n" +
      "pub(super) const COMPRESSIBLE_MIME: &[(&str, bool)] = &[\n"
  );
  // keep binary-search keys in stable lexical order
  for (const name of Object.keys(database).sort()) {
    // emit only explicit database decisions
    if (typeof database[name].compressible === "boolean") {
      process.stdout.write(
        `    (${JSON.stringify(name)}, ${database[name].compressible}),\n`
      );
    }
  }
  process.stdout.write("];\n");
} else {
  // read the fixed differential line protocol
  const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
  // stream observations without retaining the full fixture matrix
  lines.on("line", (line) => process.stdout.write(`${observe(line)}\n`));
}
