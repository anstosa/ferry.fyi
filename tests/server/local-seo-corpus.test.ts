import { execFile } from "node:child_process";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import { createServer } from "node:https";
import type { AddressInfo } from "node:net";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

import { requireCanonicalRouteCorpus } from "../../scripts/local-seo-corpus-graph";
import ROUTE_TERMINAL_IDS from "../../shared/data/route-terminal-ids.json";
import TERMINALS from "../../shared/data/terminals.json";
import {
  SEO_INDEXABLE_PATHS,
  SEO_INDEXABLE_ROUTE_VIEWS,
} from "../../shared/lib/seo";
import { getCanonicalRouteBasePath } from "../../shared/lib/ssrRouteMatch";

const certificate = resolve("tests/e2e/certs/ferry-fyi.crt");
const key = resolve("tests/e2e/certs/ferry-fyi.key");
const release = "corpus-fixture";

// independently enumerate the source graph for the synthetic sitemap
const basePaths = new Set<string>(SEO_INDEXABLE_PATHS);
for (const { terminalIds } of Object.values(ROUTE_TERMINAL_IDS)) {
  // every departure has a terminal page and every non-self pair has its tabs
  for (const id of terminalIds) {
    const terminal = (TERMINALS as Record<string, { slug: string }>)[id];
    expect(terminal).toBeDefined();
    basePaths.add(`/${terminal.slug}/terminal`);
    // retain each canonical direction from the fixture's independent graph
    for (const mate of terminalIds) {
      // omit self-pairs only
      if (mate === id) continue;
      const path = getCanonicalRouteBasePath(id, mate);
      expect(path).toBeTruthy();
      basePaths.add(path!);
      // exercise every indexable route view
      for (const view of SEO_INDEXABLE_ROUTE_VIEWS) {
        basePaths.add(`${path}/${view}`);
      }
    }
  }
}
const leaderboardPaths = [
  "/leaderboards",
  ...Object.keys(TERMINALS).map((id) => `/leaderboards/terminals/${id}`),
  "/leaderboards/vessels/99",
];

type Receipt = {
  expectedLeaderboards: "enabled" | "disabled";
  expectedBasePaths: number;
  auditedPaths: number;
  missing: string[];
  unexpected: string[];
  passed: boolean;
};

// serve only deterministic loopback responses and execute the real CLI
const audit = async (
  paths: readonly string[],
  expected: "enabled" | "disabled",
  scope: "leaderboards" | "live-safe"
) => {
  const observed: string[] = [];
  const server = createServer(
    { cert: readFileSync(certificate), key: readFileSync(key) },
    (request, response) => {
      const path = request.url ?? "/";
      observed.push(path);
      // the sitemap is supplied by the test, not by the checker
      if (path === "/sitemap.xml") {
        response.setHeader("Content-Type", "text/xml");
        response.end(
          `<urlset>${paths.map((entry) => `<url><loc>https://ferry.fyi${entry}</loc></url>`).join("")}</urlset>`
        );
        return;
      }
      // vessel inventory is deliberately independent of sitemap membership
      if (path === "/api/vessels") {
        response.setHeader("Content-Type", "application/json");
        response.end(
          JSON.stringify({ body: { 99: { id: "99", name: "Fixture vessel" } } })
        );
        return;
      }
      // reject requests outside the declared synthetic document set
      if (!paths.includes(path)) {
        response.writeHead(404).end();
        return;
      }
      const canonical = `https://ferry.fyi${path === "/" ? "" : path}`;
      const description = `Fixture ${path}. Plan a ferry visit using the schedule, terminal and service details in this public local document before beginning your trip.`;
      response.setHeader("Content-Type", "text/html");
      response.end(
        `<html><head><title>Fixture ${path}</title><link rel="canonical" href="${canonical}"><meta name="robots" content="index,follow"><meta name="description" content="${description}"><meta name="ferry-fyi-release" content="${release}"></head><body><div id="root" data-ferry-fyi-render-mode="snapshot"><h1>Fixture ${path}</h1></div><script id="ferry-fyi-public-ssr-snapshot" type="application/json">{}</script></body></html>`
      );
    }
  );
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  try {
    const port = (server.address() as AddressInfo).port;
    // preserve the actual CLI exit status and receipt on expected audit failures
    return await new Promise<{
      code: number;
      receipt: Receipt;
      observed: string[];
    }>((resolveResult, reject) => {
      execFile(
        process.execPath,
        [
          "scripts/register-esbuild.js",
          "scripts/check-local-seo-corpus.cjs",
          "--base-url",
          `https://127.0.0.1:${port}`,
          "--host",
          "ferry.fyi",
          "--release",
          release,
          "--expect-leaderboards",
          expected,
          "--scope",
          scope,
        ],
        {
          env: {
            HOME: process.env.HOME,
            PATH: process.env.PATH,
            LC_ALL: "C",
            NODE_ENV: "test",
            NODE_EXTRA_CA_CERTS: certificate,
          },
          timeout: 20_000,
        },
        (error, stdout) => {
          // transport or process failures are not successful negative cases
          if (error && typeof error.code !== "number") {
            reject(error);
            return;
          }
          try {
            resolveResult({
              code: error?.code ?? 0,
              receipt: JSON.parse(stdout),
              observed,
            });
          } catch (parseError) {
            reject(parseError);
          }
        }
      );
    });
  } finally {
    server.closeAllConnections();
    await new Promise<void>((resolveClose) =>
      server.close(() => resolveClose())
    );
  }
};

describe("local SEO corpus gate", () => {
  // an enabled family missing from the sitemap must produce a failing receipt
  it("rejects a completely omitted enabled leaderboard family", async () => {
    const result = await audit([...basePaths], "enabled", "leaderboards");
    expect(result.code).toBe(1);
    expect(result.receipt.passed).toBe(false);
    expect(result.receipt.missing).toEqual(leaderboardPaths);
    expect(result.observed).toContain("/api/vessels");
    expect(result.receipt.auditedPaths).toBe(0);
  }, 30_000);

  // a complete enabled inventory is audited rather than merely counted
  it("accepts the complete independently expected leaderboard inventory", async () => {
    const result = await audit(
      [...basePaths, ...leaderboardPaths],
      "enabled",
      "leaderboards"
    );
    expect(result.code).toBe(0);
    expect(result.receipt.passed).toBe(true);
    expect(result.receipt.expectedBasePaths).toBe(basePaths.size);
    expect(result.receipt.auditedPaths).toBe(leaderboardPaths.length);
    expect(result.receipt.missing).toEqual([]);
  }, 30_000);

  // disabled indexing excludes the whole family without consulting vessel inventory
  it("accepts an explicitly disabled base-only sitemap", async () => {
    const result = await audit([...basePaths], "disabled", "live-safe");
    expect(result.code).toBe(0);
    expect(result.receipt.expectedLeaderboards).toBe("disabled");
    expect(result.receipt.passed).toBe(true);
    expect(result.observed).not.toContain("/api/vessels");
    expect(result.receipt.unexpected).toEqual([]);
  }, 30_000);

  // a disabled family is unexpected even when the served sitemap advertises it
  it("rejects leaderboards when indexing is explicitly disabled", async () => {
    const result = await audit(
      [...basePaths, ...leaderboardPaths],
      "disabled",
      "live-safe"
    );
    expect(result.code).toBe(1);
    expect(result.receipt.passed).toBe(false);
    expect(result.receipt.unexpected).toEqual(leaderboardPaths);
    expect(result.observed).not.toContain("/api/vessels");
  }, 30_000);

  // malformed identities must fail the shared checker and client-suite graph oracle
  it("rejects an unknown route terminal", () => {
    expect(() =>
      requireCanonicalRouteCorpus(
        { route: { terminalIds: ["a", "missing"] } },
        { a: { slug: "a" } },
        (id) => id,
        (a, b) => `/${a}/${b}`
      )
    ).toThrow("unrepresentable route terminal: missing");
  });

  // a missing non-self canonical is a regression, not an exclusion
  it("rejects a non-self pair that resolves to no canonical", () => {
    expect(() =>
      requireCanonicalRouteCorpus(
        { route: { terminalIds: ["a", "b"] } },
        { a: { slug: "a" }, b: { slug: "b" } },
        (id) => id,
        (a, b) => (a === "a" ? null : `/${a}/${b}`)
      )
    ).toThrow("unrepresentable route direction: a to b");
  });
});
