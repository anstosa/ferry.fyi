import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";

import { describe, expect, it } from "vitest";

import {
  accountEmailVerificationCommandSchema,
  accountEmailVerificationResultSchema,
  accountEmailVerificationSchema,
} from "../../shared/contracts/accountEmailVerification";
import {
  advertisedPublicApiOperations,
  dataSourcesPublicApiOperations,
  openApiOperations,
  publicApiOperations,
} from "../../shared/contracts/publicApiOperations";
import type {
  CurrentWeatherAdvisories,
  WeatherAdvisory,
} from "../../shared/contracts/weatherAdvisories";

const repoRoot = path.resolve(__dirname, "../..");
const openapi = JSON.parse(
  readFileSync(path.join(repoRoot, "client/static/openapi.json"), "utf8")
) as {
  components: { securitySchemes: Record<string, unknown> };
  paths: Record<string, Record<string, Record<string, unknown>>>;
};
const llms = readFileSync(
  path.join(repoRoot, "client/static/llms.txt"),
  "utf8"
);
const dataSources = readFileSync(
  path.join(repoRoot, "client/views/DataSources.tsx"),
  "utf8"
);

const llmsPath = (value: string) =>
  value
    .replace("{terminalId}", ":terminalId")
    .replace("{vesselId}", ":vesselId")
    .replace("{ticketId}", ":ticketId")
    .replace("{departingId}", ":departingId")
    .replace("{arrivingId}", ":arrivingId")
    .replace("{date}", ":YYYY-MM-DD");

describe("public API operation contract", () => {
  // validate generated weather responses with the pinned schema compiler
  it("publishes the complete weather payload and meaningful error examples", () => {
    const weather = openapi.paths[
      "/api/weather-advisories/{departingId}/{arrivingId}"
    ].get as {
      responses: Record<
        string,
        {
          content: {
            "application/json": {
              schema: { properties: { body: unknown } };
              example: { body: unknown };
            };
          };
        }
      >;
    };
    const success = weather.responses["200"].content["application/json"];
    const require = createRequire(import.meta.url);
    // use the installed 2020-12 compiler for the generated 3.1 schema
    const { default: Ajv2020 } = createRequire(
      require.resolve("workbox-build")
    )("ajv/dist/2020");
    const validate = new Ajv2020({ validateFormats: false }).compile(
      success.schema.properties.body
    );
    const checkedAt = "2026-12-31T21:00:00Z";
    const validUntil = "2026-12-31T21:02:00Z";
    const advisory: WeatherAdvisory = {
      area: "Admiralty Inlet",
      certainty: "Likely",
      description: "Strong winds",
      displayUntil: validUntil,
      effectiveAt: checkedAt,
      endsAt: null,
      event: "Small Craft Advisory",
      expiresAt: validUntil,
      headline: "Small Craft Advisory for Admiralty Inlet",
      id: "fixture",
      instruction: null,
      onsetAt: null,
      relevance: { crossing: true, terminalIds: [] },
      sentAt: checkedAt,
      severity: "Moderate",
      urgency: "Expected",
      url: null,
    };
    const current: CurrentWeatherAdvisories = {
      advisories: [advisory],
      arrivingId: "17",
      checkedAt,
      departingId: "11",
      freshUntil: validUntil,
      source: "nws",
      sourceUpdatedAt: null,
      status: "current",
    };
    expect(validate(current)).toBe(true);
    expect(success.example.body).toMatchObject({ status: "unavailable" });
    expect(validate(success.example.body)).toBe(true);
    expect(
      validate({ ...(success.example.body as object), advisories: [] })
    ).toBe(false);
    // require every client-consumed field even when its value can be null
    for (const key of [
      "instruction",
      "severity",
      "urgency",
      "certainty",
      "onsetAt",
      "endsAt",
      "url",
    ] as const) {
      const incomplete: Partial<WeatherAdvisory> = { ...advisory };
      delete incomplete[key];
      expect(validate({ ...current, advisories: [incomplete] })).toBe(false);
    }
    expect(
      validate({
        ...current,
        advisories: [
          { ...advisory, relevance: { crossing: false, terminalIds: [] } },
        ],
      })
    ).toBe(false);
    expect(
      weather.responses["400"].content["application/json"].example.body
    ).toEqual({
      error: "invalid_request",
    });
    expect(
      weather.responses["404"].content["application/json"].example.body
    ).toEqual({
      error: "resource_not_found",
    });
  });

  // keep published account commands and results as strict as their handlers
  it("publishes the closed verification command and concrete private results", () => {
    const route = openapi.paths["/api/user/email-verification"];
    const post = route.post as {
      requestBody: {
        content: { "application/json": { example: unknown; schema: unknown } };
      };
    };
    expect(post.requestBody.content["application/json"]).toEqual({
      example: {},
      schema: accountEmailVerificationCommandSchema,
    });
    expect(accountEmailVerificationCommandSchema).toMatchObject({
      additionalProperties: false,
      maxProperties: 0,
      type: "object",
    });
    // each generated body preserves its canonical profile or outcome shape
    for (const [method, bodySchema, bodyExample] of [
      [
        "get",
        accountEmailVerificationSchema,
        { email: "rider@example.test", verified: false },
      ],
      ["post", accountEmailVerificationResultSchema, { status: "sent" }],
    ] as const) {
      const operation = route[method] as {
        responses: Record<
          string,
          {
            content: {
              "application/json": {
                schema: { properties: { body: unknown } };
                example: { body: unknown };
              };
            };
          }
        >;
      };
      const success = operation.responses["200"].content["application/json"];
      expect(success.schema.properties.body).toEqual(bodySchema);
      expect(success.example.body).toEqual(bodyExample);
      expect(operation.responses["403"]).toBeDefined();
      expect(operation.responses["405"]).toBeDefined();
    }
    // document destination, size and content-type rejections on resend
    expect(route.post.responses).toEqual(
      expect.objectContaining({
        "409": expect.any(Object),
        "413": expect.any(Object),
        "415": expect.any(Object),
      })
    );
  });

  it("includes every llms-advertised operation in OpenAPI", () => {
    for (const operation of advertisedPublicApiOperations) {
      expect(llms).toContain(`${operation.method} ${llmsPath(operation.path)}`);
      expect(
        openapi.paths[operation.path]?.[operation.method.toLowerCase()]
      ).toBeDefined();
    }
  });

  it("keeps OpenAPI exactly aligned with canonical inclusion flags", () => {
    const generated = Object.entries(openapi.paths)
      .flatMap(([operationPath, methods]) =>
        Object.keys(methods).map(
          (method) => `${method.toUpperCase()} ${operationPath}`
        )
      )
      .sort();
    const canonical = openApiOperations
      .map(({ method, path: operationPath }) => `${method} ${operationPath}`)
      .sort();
    expect(generated).toEqual(canonical);
    expect(openapi.components.securitySchemes.bearerAuth).toBeDefined();
  });

  it("requires auth, cache, rate, freshness, and valid envelope examples", () => {
    for (const operation of openApiOperations) {
      const generated = openapi.paths[operation.path][
        operation.method.toLowerCase()
      ] as {
        description: string;
        responses: Record<
          string,
          {
            content: {
              "application/json": { example: Record<string, unknown> };
            };
          }
        >;
        security: unknown[];
      };
      expect(generated.description).toContain(operation.cache);
      expect(generated.description).toContain(operation.rate);
      expect(generated.description).toContain(operation.freshness);
      expect(generated.security).toHaveLength(
        operation.auth === "bearer"
          ? 1
          : operation.auth === "sensitive-id"
            ? 2
            : 0
      );
      for (const response of Object.values(generated.responses)) {
        const { example } = response.content["application/json"];
        expect(example).toHaveProperty("body");
        expect(example).toHaveProperty("wsfStatus.offline", false);
      }
    }
  });

  it("keeps data-sources a qualified subset and internal refreshes private", () => {
    for (const operation of dataSourcesPublicApiOperations) {
      expect(dataSources).toContain(llmsPath(operation.path));
    }
    const internal = publicApiOperations.find(
      ({ operationId }) => operationId === "refreshVesselsInternal"
    );
    expect(internal).toMatchObject({
      advertiseInLlms: false,
      documentInDataSources: false,
      includeInOpenApi: false,
    });
  });
});
