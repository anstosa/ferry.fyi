// exercise the installed express final handler without a server or real socket
const assert = require("node:assert/strict");
const { EventEmitter } = require("node:events");
const { createRequire } = require("node:module");

const expressRequire = createRequire(require.resolve("express"));
const finalhandler = expressRequire("finalhandler");
const { httpCachePolicy } = require("../../../server/lib/httpCachePolicy.ts");
const {
  createHttpSecurityMiddleware,
} = require("../../../server/lib/httpSecurity.ts");

assert.equal(expressRequire("./package.json").version, "5.3.0");
assert.equal(expressRequire("finalhandler/package.json").version, "2.1.1");

const headers = [
  "content-type",
  "content-length",
  "content-security-policy",
  "x-content-type-options",
  "cache-control",
  "cdn-cache-control",
  "surrogate-control",
  "strict-transport-security",
  "content-encoding",
  "content-language",
  "content-range",
];

// retain only fixed HTTP observations; no diagnostic or real connection is used
function observe(method, target, code, phase = "drained") {
  const events = [];
  const socket = Object.assign(new EventEmitter(), {
    readable: true,
    // record error ownership after headers have already been sent
    destroy() {
      events.push("destroy");
    },
  });
  const request = Object.assign(new EventEmitter(), {
    method,
    path: target,
    protocol: "https",
    httpVersionMajor: 1,
    complete: phase === "drained",
    readable: phase !== "drained",
    socket,
    // expose no forwarded transport override
    get() {
      return undefined;
    },
    // record only the installed final handler's transport decisions
    resume() {
      events.push("resume");
    },
    unpipe() {
      events.push("unpipe");
    },
  });
  const fields = new Map([
    ["content-encoding", "gzip"],
    ["content-language", "en"],
    ["content-range", "bytes 0-9/10"],
  ]);
  let body;
  const response = {
    headersSent: phase === "unowned",
    // seed the real early middleware fields before error settlement
    set(nameOrValues, value) {
      // mirror the real middleware's string and object setter forms
      if (typeof nameOrValues === "string") {
        this.setHeader(nameOrValues, value);
        return;
      }
      // emit every field owned by the earlier policy
      for (const [name, field] of Object.entries(nameOrValues)) {
        this.setHeader(name, field);
      }
    },
    // retain case-insensitive fields using installed sender operations
    setHeader(name, value) {
      fields.set(name.toLowerCase(), String(value));
    },
    removeHeader(name) {
      fields.delete(name.toLowerCase());
    },
    // measure the emitted representation rather than guessing about head
    end(value, encoding) {
      events.push("end");
      body = value === undefined ? undefined : Buffer.from(value, encoding);
    },
  };
  createHttpSecurityMiddleware({ environment: "production" })(
    request,
    response,
    () => httpCachePolicy(request, response, () => {})
  );

  const error = Object.assign(new Error("synthetic-private-parser-canary"), {
    status: code,
  });
  finalhandler(request, response, { env: "production" })(error);
  // exercise the actual wait for unread raw request data before emission
  if (phase === "pending") {
    assert.deepEqual(events, ["unpipe", "resume"]);
    request.complete = true;
    request.readable = false;
    request.emit("end");
    assert.deepEqual(events, ["unpipe", "resume", "end"]);
  } else if (phase === "unowned") {
    assert.deepEqual(events, ["destroy"]);
    return;
  } else {
    assert.deepEqual(events, ["end"]);
  }
  assert.equal(response.statusCode, code);
  assert.equal(
    fields.get("permissions-policy"),
    "camera=(self), geolocation=(self), microphone=()"
  );
  assert.equal(
    fields.get("referrer-policy"),
    "strict-origin-when-cross-origin"
  );
  assert.equal(fields.get("x-frame-options"), "DENY");
  assert.equal(fields.get("strict-transport-security"), "max-age=15552000");
  assert.ok(!body?.includes("synthetic-private-parser-canary"));
  return [
    method,
    target,
    String(response.statusCode),
    ...headers.map((header) => fields.get(header) ?? "-"),
    body?.toString("hex") ?? "-",
  ].join("\t");
}

// capture the exact fixed representation for both methods on both cache policies
for (const code of [400, 413, 415, 500]) {
  for (const [method, target] of [
    ["GET", "/fixture"],
    ["HEAD", "/fixture"],
    ["GET", "/robots.txt"],
    ["HEAD", "/robots.txt"],
  ]) {
    console.log(observe(method, target, code));
  }
}
observe("GET", "/fixture", 400, "pending");
observe("HEAD", "/fixture", 500, "unowned");
