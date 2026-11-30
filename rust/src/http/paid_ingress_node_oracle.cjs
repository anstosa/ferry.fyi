"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const process = require("node:process");
const express = require("express");

const server = fs.readFileSync("server/server.ts", "utf8");
const api = fs.readFileSync("server/controllers/api/index.ts", "utf8");
const recommendations = fs.readFileSync(
  "server/controllers/api/sailingRecommendations.ts",
  "utf8"
);
const suggestions = fs.readFileSync(
  "server/controllers/api/addressSuggestions.ts",
  "utf8"
);

// prove the current TypeScript owners retain the composed middleware order
function ordered(source, needles) {
  let cursor = -1;
  // require every exact owner token in increasing source order
  for (const needle of needles) {
    const next = source.indexOf(needle, cursor + 1);
    assert.notEqual(next, -1, `missing source token: ${needle}`);
    assert.ok(next > cursor, `out-of-order source token: ${needle}`);
    cursor = next;
  }
}

ordered(server, [
  'app.use("/api/leaderboards/native", nativeAutomaticHandler);',
  "app.use(express.json());",
  'app.use("/api", apiHandler);',
  'app.use("/api", apiErrorHandler);',
]);
ordered(api, [
  "apiRouter.use(createApiCorsMiddleware());",
  "apiRouter.use(wrapApiResponse);",
  "apiRouter.use(denyUntrustedSensitivePreflight);",
  "apiRouter.use(denyUntrustedPaidProviderOrigin);",
  "apiRouter.use(createApiRateLimitMiddleware());",
  '"/sailing-recommendations/address-suggestions",',
  'apiRouter.use("/sailing-recommendations", sailingRecommendationRouter);',
  "apiRouter.use(apiNotFound);",
]);
ordered(recommendations, [
  "dailyLimiter,",
  "parseSailingRecommendationRequest(request.body)",
  "await recommend(input, version)",
]);
ordered(suggestions, [
  "router.use((_request, response, next) =>",
  'identifier: "address-suggestions-daily"',
  "parseAddressSuggestionInput(request.body)",
  "if (!admitCall())",
  "await autocomplete(input)",
]);

const cases = [
  ["earlier", "POST", "/early", {}],
  ["address", "POST", "/api/sailing-recommendations/address-suggestions", {}],
  ["v1", "POST", "/api/sailing-recommendations", {}],
  ["v2", "POST", "/api/sailing-recommendations/v2", {}],
  [
    "parser-error",
    "POST",
    "/api/sailing-recommendations",
    { "x-parser-error": "1" },
  ],
  [
    "origin-denied",
    "POST",
    "/api/sailing-recommendations",
    { origin: "https://other.invalid" },
  ],
  [
    "minute-limited",
    "POST",
    "/api/sailing-recommendations",
    { "x-minute-limit": "1" },
  ],
  [
    "daily-limited",
    "POST",
    "/api/sailing-recommendations",
    { "x-daily-limit": "1" },
  ],
  ["options", "OPTIONS", "/api/sailing-recommendations", {}],
  ["unmatched", "POST", "/api/sailing-recommendations/not-registered", {}],
  [
    "unmatched-head",
    "HEAD",
    "/api/sailing-recommendations/address-suggestions",
    {},
  ],
  [
    "unmatched-limited",
    "POST",
    "/api/sailing-recommendations/not-registered",
    { "x-minute-limit": "1" },
  ],
];

// terminate one fixture response without a listener or provider effect
function end(response, status) {
  response.statusCode = status;
  response.end();
}

// compose inert stages with actual Express matching semantics
function app() {
  const fixture = express();
  fixture.post("/early", (request, response) => {
    request.events.push("earlier");
    end(response, 204);
  });
  fixture.use((request, response, next) => {
    request.events.push("parser");
    if (request.headers["x-parser-error"]) {
      next(new Error("fixture parser"));
      return;
    }
    next();
  });
  const apiRouter = express.Router();
  apiRouter.use((request, response, next) => {
    request.events.push("cors");
    if (request.method === "OPTIONS") {
      end(response, 204);
      return;
    }
    next();
  });
  apiRouter.use((request, _response, next) => {
    request.events.push("wrapper");
    next();
  });
  apiRouter.use((request, response, next) => {
    request.events.push("origin");
    if (request.headers.origin === "https://other.invalid") {
      end(response, 403);
      return;
    }
    next();
  });
  apiRouter.use((request, response, next) => {
    request.events.push("minute");
    if (request.headers["x-minute-limit"]) {
      end(response, 429);
      return;
    }
    next();
  });
  const daily = (request, response, next) => {
    request.events.push("daily");
    if (request.headers["x-daily-limit"]) {
      end(response, 429);
      return;
    }
    next();
  };
  const handler = (request, response) => {
    request.events.push("handler");
    end(response, 200);
  };
  apiRouter.post(
    "/sailing-recommendations/address-suggestions",
    daily,
    handler
  );
  apiRouter.post(
    ["/sailing-recommendations", "/sailing-recommendations/v2"],
    daily,
    handler
  );
  // unregistered paid requests have already passed the shared middleware
  apiRouter.use((request, response) => {
    request.events.push("not-found");
    end(response, 404);
  });
  fixture.use("/api", apiRouter);
  fixture.use("/api", (error, request, response, next) => {
    assert.equal(typeof next, "function");
    assert.equal(error.message, "fixture parser");
    request.events.push("error");
    end(response, 400);
  });
  return fixture;
}

// run one Express request entirely in memory
function observe(fixture, row) {
  return new Promise((resolve, reject) => {
    const [id, method, url, headers] = row;
    const request = Object.assign(Object.create(express.request), {
      app: fixture,
      events: [],
      headers: { host: "ferry.fyi", ...headers },
      method,
      socket: { remoteAddress: "127.0.0.1" },
      url,
    });
    const response = Object.assign(Object.create(express.response), {
      app: fixture,
      req: request,
      end() {
        resolve(`${id}\t${this.statusCode}\t${request.events.join(",")}`);
      },
      setHeader() {},
      getHeader() {},
      removeHeader() {},
    });
    fixture.handle(request, response, reject);
  });
}

(async () => {
  const fixture = app();
  // preserve fixture order in the emitted closed protocol
  for (const row of cases) {
    process.stdout.write(`${await observe(fixture, row)}\n`);
  }
})().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
