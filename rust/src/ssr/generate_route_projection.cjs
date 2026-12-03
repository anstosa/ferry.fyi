"use strict";

// build-time only; production Rust consumes the generated inert projection

const { createHash } = require("node:crypto");
const { readFileSync, writeFileSync } = require("node:fs");
const process = require("node:process");

const {
  createStaticPublicSsrTerminalResolver,
} = require("../../../shared/lib/ssrRouteMatch.ts");
const {
  getLeaderboardsSeoMetadata,
  getNotFoundSeoMetadata,
  getSeoProfile,
} = require("../../../shared/lib/seo.ts");
const {
  PUBLIC_SSR_ROUTE_MANIFEST,
} = require("../../../shared/lib/ssrRoutes.ts");
const terminalCatalog = require("../../../shared/data/terminals.json");

/** Quotes one projection string after rejecting unsupported non-ASCII source data. */
const rustString = (value) => {
  // generated Rust uses JSON-compatible escapes only for the current ASCII contract
  if (!/^[\x20-\x7e]*$/u.test(value)) {
    throw new Error(`Non-ASCII route projection value: ${value}`);
  }
  return JSON.stringify(value);
};

/** Maps one canonical route kind into the Rust identity enum. */
const routeKind = (value) => {
  const variants = {
    dynamic: "Dynamic",
    "not-found": "NotFound",
    private: "Private",
    redirect: "Redirect",
    static: "Static",
  };
  const result = variants[value];
  // fail generation when the canonical contract adds an unreviewed route kind
  if (!result) {
    throw new Error(`Unsupported route kind: ${value}`);
  }
  return `RouteKind::${result}`;
};

/** Maps one optional canonical view into the Rust projection enum. */
const routeView = (value) => {
  // retain absence because static and non-terminal dynamic routes have no view
  if (value === undefined) {
    return "None";
  }
  const variants = {
    alerts: "Alerts",
    cameras: "Cameras",
    fare: "Fare",
    map: "Map",
    navigation: "Navigation",
    schedule: "Schedule",
    subscribe: "Subscribe",
    terminal: "Terminal",
  };
  const variant = variants[value];
  // fail generation when the canonical contract adds an unreviewed route view
  if (!variant) {
    throw new Error(`Unsupported route view: ${value}`);
  }
  return `Some(RouteView::${variant})`;
};

/** Maps one allowed public query name into the Rust policy enum. */
const queryName = (value) => {
  const variants = {
    date: "Date",
    fareAdults: "FareAdults",
    fareChildren: "FareChildren",
    fareDriver: "FareDriver",
    fareLength: "FareLength",
    fareMode: "FareMode",
    fareSeniors: "FareSeniors",
    fareVehicle: "FareVehicle",
  };
  const result = variants[value];
  // fail generation when the canonical contract adds an unreviewed query name
  if (!result) {
    throw new Error(`Unsupported query name: ${value}`);
  }
  return `PublicQueryName::${result}`;
};

/** Maps one canonical indexability policy into the Rust enum. */
const indexabilityPolicy = (value) => {
  const variants = {
    noindex: "Noindex",
    seo: "Seo",
    "seo-and-public-leaderboards": "SeoAndPublicLeaderboards",
  };
  const result = variants[value];
  // fail generation when the manifest adds an unreviewed indexability policy
  if (!result) {
    throw new Error(`Unsupported indexability policy: ${value}`);
  }
  return `IndexabilityPolicy::${result}`;
};

/** Maps one canonical public source into the Rust enum. */
const sourceKey = (value) => {
  const variants = {
    ad: "Ad",
    alertGuidance: "AlertGuidance",
    bulletins: "Bulletins",
    cameraFrames: "CameraFrames",
    editorial: "Editorial",
    fares: "Fares",
    features: "Features",
    leaderboard: "Leaderboard",
    leaderboardIndex: "LeaderboardIndex",
    nextSchedule: "NextSchedule",
    notices: "Notices",
    route: "Route",
    schedule: "Schedule",
    terminals: "Terminals",
    ticketGuidance: "TicketGuidance",
    vessels: "Vessels",
    wsf: "Wsf",
  };
  const result = variants[value];
  // fail generation when the source contract adds an unreviewed key
  if (!result) {
    throw new Error(`Unsupported public source key: ${value}`);
  }
  return `PublicSsrSourceKey::${result}`;
};

/** Retains only metadata fields serialized into the public snapshot. */
const metadataProjection = (metadata) => ({
  canonicalPath: metadata.canonicalPath,
  description: metadata.description,
  indexable: metadata.robots === "index,follow",
  title: metadata.title,
});

/** Selects metadata whose snapshot construction is independent of loaded data. */
const fixedFerryMetadata = (route) => {
  // the not-found branch uses its dedicated neutral metadata owner
  if (route.kind === "not-found") {
    return metadataProjection(getNotFoundSeoMetadata());
  }
  // the index route has fixed copy even though indexing depends on feature state
  if (route.id === "leaderboards") {
    return metadataProjection(getLeaderboardsSeoMetadata());
  }
  // home, Today, and static editorial routes use the host/path SEO profile directly
  if (route.id === "home" || route.id === "today" || route.kind === "static") {
    return metadataProjection(getSeoProfile("ferry.fyi", route.path).metadata);
  }
  return undefined;
};

/** Selects the only fixed snapshots actually admitted on the status host. */
const fixedStatusMetadata = (route) => {
  // neutral not-found metadata is shared across both hosts
  if (route.kind === "not-found") {
    return metadataProjection(getNotFoundSeoMetadata());
  }
  // the status host exposes Today's snapshot at its root
  if (route.id === "today") {
    return metadataProjection(getSeoProfile("howmanyboats.today", "/").metadata);
  }
  return undefined;
};

/** Emits one optional fixed metadata projection as Rust source. */
const rustMetadata = (metadata) =>
  metadata === undefined
    ? "None"
    : `Some(FixedMetadata { canonical_path: ${rustString(metadata.canonicalPath)}, description: ${rustString(metadata.description)}, indexable: ${metadata.indexable}, title: ${rustString(metadata.title)} })`;

const resolver = createStaticPublicSsrTerminalResolver();
const aliasInputs = new Set();
// enumerate every input key installed by the canonical static terminal resolver
for (const [id, entry] of Object.entries(terminalCatalog)) {
  aliasInputs.add(id);
  aliasInputs.add(entry.slug);
  // preserve every configured legacy alias
  for (const alias of entry.aliases) {
    aliasInputs.add(alias);
  }
}
// resolve every installed input through the canonical TypeScript adapter
const aliases = [...aliasInputs]
  .sort()
  .map((input) => {
    const resolved = resolver.resolveSlug(input);
    // every key installed from the catalog must resolve through the canonical adapter
    if (!resolved) {
      throw new Error(`Unresolved generated terminal alias: ${input}`);
    }
    return { input, ...resolved };
  });

const routes = PUBLIC_SSR_ROUTE_MANIFEST.map((route) => ({
  ...route,
  ferryMetadata: fixedFerryMetadata(route),
  statusMetadata: fixedStatusMetadata(route),
}));
const projection = { aliases, routes };
const digest = createHash("sha256")
  .update(JSON.stringify(projection))
  .digest("hex");
const lines = [
  "// @generated by generate_route_projection.cjs from canonical TypeScript sources",
  `// projection sha256: ${digest}`,
  "",
  "pub const ROUTES: &[RouteDefinition] = &[",
];
// emit manifest entries in their canonical stable-match order
for (const route of routes) {
  const allowed = route.allowedQuery.map(queryName).join(", ");
  const requiredSources = route.requiredSources.map(sourceKey).join(", ");
  const redirect =
    route.redirectTo === undefined
      ? "None"
      : `Some(${rustString(route.redirectTo)})`;
  lines.push(
    "    RouteDefinition {",
    `        allowed_query: &[${allowed}],`,
    `        ferry_metadata: ${rustMetadata(route.ferryMetadata)},`,
    `        id: ${rustString(route.id)},`,
    `        indexability_policy: ${indexabilityPolicy(route.indexabilityPolicy)},`,
    `        kind: ${routeKind(route.kind)},`,
    `        path: ${rustString(route.path)},`,
    `        redirect_to: ${redirect},`,
    `        required_sources: &[${requiredSources}],`,
    `        status_metadata: ${rustMetadata(route.statusMetadata)},`,
    `        view: ${routeView(route.view)},`,
    "    },"
  );
}
lines.push("];", "", "pub const TERMINAL_ALIASES: &[TerminalAlias] = &[");
// emit the resolved alias map rather than reimplementing terminal relationship rules in Rust
for (const alias of aliases) {
  const mates = (alias.mateSlugs ?? []).map(rustString).join(", ");
  lines.push(
    "    TerminalAlias {",
    `        input: ${rustString(alias.input)},`,
    `        slug: ${rustString(alias.slug)},`,
    `        mate_slugs: &[${mates}],`,
    "    },"
  );
}
lines.push("];", "");
const outputPath = "rust/src/ssr/route_projection.rs";
const output = lines.join("\n");
const cliArgs = process.argv.slice(3);
// accept only the mutating generator mode or one explicit nonmutating check
if (cliArgs.length > 1 || (cliArgs.length === 1 && cliArgs[0] !== "--check")) {
  throw new Error("Usage: generate_route_projection.cjs [--check]");
}
// compare exact generated bytes without touching the projection in check mode
if (cliArgs[0] === "--check") {
  const current = readFileSync(outputPath, "utf8");
  // fail closed when the checked-in projection differs by even one byte
  if (current !== output) {
    throw new Error("Rust SSR route projection is stale");
  }
  process.stdout.write("Rust SSR route projection is current\n");
} else {
  writeFileSync(outputPath, output);
}
