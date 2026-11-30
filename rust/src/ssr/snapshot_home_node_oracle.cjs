// execute canonical home projection through the actual typescript loader
const assert = require("node:assert/strict");
const { createInterface } = require("node:readline");
const process = require("node:process");
const { URL } = require("node:url");

const {
  createPublicSsrSnapshotLoader,
} = require("../../../server/ssr/publicSnapshot.ts");
const {
  getPublicSsrAdPlacementBinding,
} = require("../../../shared/lib/ssrAdPlacement.ts");
const {
  createStaticPublicSsrTerminalResolver,
  matchPublicSsrRoute,
} = require("../../../shared/lib/ssrRouteMatch.ts");

const resolver = createStaticPublicSsrTerminalResolver();
const matched = matchPublicSsrRoute(new URL("https://ferry.fyi/"), resolver);
assert.equal(matched?.route.id, "home");
const placement = getPublicSsrAdPlacementBinding(matched);
assert.equal(placement?.placementKey, "home");

// construct one compact terminal input with ignored operational fields
function terminal(key, id, latitude, longitude, options = {}) {
  return [
    key,
    {
      abbreviation: options.abbreviation ?? id,
      bulletins: [{ private: "discard" }],
      id,
      info: { private: "discard" },
      location: {
        address: options.address,
        latitude,
        link: options.link,
        longitude,
      },
      name: options.name ?? id,
      routes: { private: "discard" },
      waitTimes: [{ private: "discard" }],
    },
  ];
}

// construct the selected creative in production field order
function creative(values = {}) {
  return {
    advertiserName: values.advertiserName ?? "Island Coffee",
    body: values.body ?? "Fresh coffee",
    campaignId: values.campaignId ?? "campaign",
    headline: values.headline ?? "Sail awake",
    placementKey: "home",
    targetUrl: values.targetUrl ?? "https://example.com/coffee",
  };
}

// return one typed service result scenario
function scenario(name) {
  switch (name) {
    case "empty":
      return {
        clock: 0,
        creative: null,
        entries: [],
        feature: false,
        notices: {
          announcements: [],
          maintenance: { enabled: false, message: "" },
        },
      };
    case "populated":
      return {
        clock: 1775000000000,
        creative: creative(),
        entries: [
          terminal("beta", "beta", 47.1, -122.1),
          terminal("10", "ten", 47.2, -122.2, { address: null }),
          terminal("2", "two", 47.3, -122.3, {
            abbreviation: "TWO",
            address: {
              city: "Two City",
              line1: "2 Dock",
              line2: undefined,
              state: "WA",
              zip: "98002",
            },
            link: "https://example.com/two",
            name: "Terminal Two",
          }),
          terminal("alpha", "alpha", 47.4, -122.4),
        ],
        feature: true,
        notices: {
          announcements: [
            { body: "Open", id: "notice", title: "Service update" },
          ],
          maintenance: { enabled: false, message: "" },
        },
      };
    case "property-order":
      return {
        clock: -1,
        creative: null,
        entries: [
          terminal("4294967295", "max-string", 1e20, -1e20),
          terminal("01", "leading-zero", 0.1, -0.1),
          terminal("4294967294", "max-index", 1e21, Number.MIN_VALUE),
          terminal("0", "zero", -0, 1e-7),
          terminal("00", "double-zero", 1e-6, -1e-6),
        ],
        feature: false,
        notices: {
          announcements: [],
          maintenance: { enabled: true, message: "" },
        },
      };
    case "unicode":
      return {
        clock: -62167219200000,
        creative: creative({
          advertiserName: "Café \"Ferry\"",
          body: "Line one\n雪",
          campaignId: "campaign\\unicode",
          headline: "Sail ☕",
          targetUrl: "https://example.com/é?q=雪",
        }),
        entries: [
          terminal("é", "é\n\"", 2 ** -25, -5.25e-7, {
            abbreviation: "É\\",
            address: {
              city: "Montréal",
              line1: "1 Dock\nLane",
              line2: null,
              state: null,
              zip: "H0H 0H0",
            },
            name: "雪 Ferry",
          }),
        ],
        feature: false,
        notices: {
          announcements: [
            { body: "Body\n雪", id: "id\\1", title: "Title \"one\"" },
          ],
          maintenance: { enabled: false, message: "é" },
        },
      };
    case "notice-message":
      return {
        clock: Number("8640000000000000"),
        creative: null,
        entries: [],
        feature: true,
        notices: {
          announcements: [],
          maintenance: { enabled: false, message: "Planned maintenance" },
        },
      };
    default:
      throw new Error(`unsupported scenario: ${name}`);
  }
}

// run one actual loader projection with inert service ports
async function observe(name) {
  const fixture = scenario(name);
  const calls = [];
  const services = {
    async getAdCreative() {
      throw new Error("selected ad unexpectedly reloaded");
    },
    async getContent() {
      calls.push("notices");
      return {
        announcements: fixture.notices.announcements,
        crawlerPolicy: { aiCrawlers: "disallow", disallowPaths: ["/admin"] },
        leaderboardIndexingEnabled: false,
        leaderboardSharingEnabled: false,
        maintenance: fixture.notices.maintenance,
      };
    },
    async getPublicLeaderboardsEnabled() {
      calls.push("features");
      return fixture.feature;
    },
    async getTerminals() {
      calls.push("terminals");
      return Object.fromEntries(fixture.entries);
    },
  };
  const load = createPublicSsrSnapshotLoader({ services });
  const result = await load({
    absoluteUrl: "https://ferry.fyi/",
    adServingBinding: {
      ...placement,
      creative: fixture.creative,
      fingerprint: "a".repeat(64),
    },
    contentRevision: "ignored-home-revision",
    fixedClock: new Date(fixture.clock),
    release: { publishedAt: null, version: "ignored-home-release" },
  });
  assert.equal(result.classification, "snapshot");
  assert.equal(result.snapshot.routeId, "home");
  assert.deepEqual(calls.sort(), ["features", "notices", "terminals"]);
  return JSON.stringify(result.snapshot);
}

// observe each named scenario independently
async function main() {
  const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
  for await (const name of lines) {
    process.stdout.write(`${await observe(name)}\n`);
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
