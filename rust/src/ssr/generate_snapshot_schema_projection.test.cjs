"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");
const test = require("node:test");
const {
  generateSnapshotContractTypesSource,
  generateSnapshotSchemaProjectionSource,
} = require("./generate_snapshot_schema_projection.cjs");

const ROOT = path.resolve(__dirname, "../../..");
const SHARED = path.join(ROOT, "shared");
const RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const fixtureRoots = [];

// allocate one compiler-resolvable bounded fixture graph
function fixture() {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-ssr-contract-"));
  fixtureRoots.push(root);
  fs.cpSync(SHARED, path.join(root, "shared"), { recursive: true });
  return { root, sourcePath: path.join(root, "shared/contracts/ssr.ts") };
}

// replace one exact fixture fragment
function replaceFixture(file, before, after) {
  const source = fs.readFileSync(file, "utf8");
  // fixture edits must hit their intended seam
  assert.ok(source.includes(before), `missing fixture fragment: ${before}`);
  fs.writeFileSync(file, source.replace(before, after));
}

// remove only bounded fixture storage
test.after(() => {
  // clean every owned fixture graph
  for (const root of fixtureRoots) fs.rmSync(root, { force: true, recursive: true });
});

// prove all 31 roots, nested shapes, and reused owners are present
test("generates schema and DTO closure", () => {
  const schema = generateSnapshotSchemaProjectionSource();
  const types = generateSnapshotContractTypesSource();
  assert.equal((schema.match(/PublicSsrSchemaExport \{/g) ?? []).length, 32);
  assert.match(schema, /name: "PublicSsrSnapshot"/);
  assert.match(schema, /PUBLIC_SSR_SNAPSHOT_FIELD_NAMES: \[&str; 11\]/);
  assert.match(schema, /PUBLIC_SSR_SNAPSHOT_REQUIRED_MASK: u16 = 2047/);
  assert.match(schema, /PUBLIC_SSR_METADATA_REQUIRED_MASK: u16 = 15/);
  assert.match(schema, /owner: "PublicSsrSourceOutcome\.transiently-unavailable"/);
  assert.match(schema, /NullOnly/);
  assert.match(schema, /typescript_name: "Route"[\s\S]*crate::contract::Route/);
  assert.match(types, /pub struct PublicSsrPayloadMap/);
  assert.match(types, /pub enum PublicSsrSourceOutcome<T, E = PublicSsrNever, R = PublicSsrNever>/);
  assert.match(types, /pub struct PublicSsrSnapshot/);
  assert.match(types, /pub version: PublicSsrSnapshotVersion/);
  assert.match(types, /pub const VALUE: u64 = 6/);
  assert.match(types, /pub type PublicSsrRoute = crate::contract::Route/);
  assert.match(types, /pub fn has_exact_route_sources/);
  assert.match(types, /pub fn has_exact_route_binding/);
  assert.match(types, /PublicSsrSourceKey::Leaderboard => self\.leaderboard\.is_some\(\)/);
});

// prove actual DTOs compile against generated domain and routing owners
test("generated DTO closure compiles with pinned rustc", () => {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-ssr-rustc-"));
  fixtureRoots.push(root);
  const types = path.join(root, "generated_snapshot_contract.rs");
  const harness = path.join(root, "harness.rs");
  fs.writeFileSync(types, generateSnapshotContractTypesSource());
  fs.writeFileSync(harness, `
#![allow(dead_code)]
pub mod contract {
    #[path = ${JSON.stringify(path.join(ROOT, "rust/src/contract/generated_schedule.rs"))}]
    mod generated_schedule;
    pub use generated_schedule::*;
    #[path = ${JSON.stringify(path.join(ROOT, "rust/src/contract/generated_ads.rs"))}]
    pub mod generated_ads;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus { pub core_ready: Option<bool>, pub offline: bool, pub warming: Option<bool> }
}
pub mod ssr {
    pub mod document_cache {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum HostProfile { FerryFyi, HowManyBoatsToday }
    }
    pub mod route_match {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum PublicSsrSourceKey {
            Ad, Terminals, Features, Editorial, TicketGuidance, Notices, Route,
            Schedule, NextSchedule, Wsf, Bulletins, CameraFrames, Fares, Vessels,
            AlertGuidance, LeaderboardIndex, Leaderboard,
        }
        #[derive(Clone, Debug, Default, Eq, PartialEq)]
        pub struct OwnedRouteParams { pub terminal_slug: Option<String>, pub mate_slug: Option<String>, pub terminal_id: Option<String>, pub vessel_id: Option<String> }
        pub struct RouteDefinition { pub id: &'static str, pub required_sources: &'static [PublicSsrSourceKey] }
    }
    pub mod generated_snapshot_contract { include!(${JSON.stringify(types)}); }
}

#[cfg(test)]
mod tests {
    use super::ssr::{
        document_cache::HostProfile,
        generated_snapshot_contract::{
            PublicSsrFeatures, PublicSsrMetadata, PublicSsrNormalizedUrl, PublicSsrRobots,
            PublicSsrSnapshot, PublicSsrSnapshotIndexability, PublicSsrSnapshotVersion,
            PublicSsrSourceOutcome, PublicSsrSourcesFor, PublicSsrUnavailableReason,
        },
        route_match::{OwnedRouteParams, PublicSsrSourceKey, RouteDefinition},
    };

    // build one unavailable outcome without payload allocation
    fn unavailable<T>() -> PublicSsrSourceOutcome<T> {
        PublicSsrSourceOutcome::AuthoritativelyUnavailable {
            observed_at: String::new(),
            source_updated_at: None,
            reason: PublicSsrUnavailableReason::SourceUnavailable,
        }
    }

    // prove exact source sets and route identity are both enforced
    #[test]
    fn validates_exact_route_binding() {
        const REQUIRED: &[PublicSsrSourceKey] = &[
            PublicSsrSourceKey::Ad,
            PublicSsrSourceKey::Features,
        ];
        const DUPLICATE: &[PublicSsrSourceKey] = &[
            PublicSsrSourceKey::Ad,
            PublicSsrSourceKey::Ad,
        ];
        let mut sources = PublicSsrSourcesFor::default();
        sources.ad = Some(unavailable());
        sources.features = Some(unavailable::<PublicSsrFeatures>());
        let route = RouteDefinition { id: "home", required_sources: REQUIRED };
        assert!(sources.has_exact_route_sources(&route));
        assert!(!sources.has_exact_route_sources(&RouteDefinition {
            id: "home",
            required_sources: DUPLICATE,
        }));
        let snapshot = PublicSsrSnapshot {
            canonical_host: String::new(),
            canonical_path: String::new(),
            host_profile: HostProfile::FerryFyi,
            indexability: PublicSsrSnapshotIndexability::Indexable,
            metadata: PublicSsrMetadata {
                canonical_path: String::new(),
                description: String::new(),
                robots: PublicSsrRobots::IndexFollow,
                title: String::new(),
            },
            normalized_url: PublicSsrNormalizedUrl {
                path: String::new(),
                query: std::collections::BTreeMap::new(),
            },
            rendered_at: String::new(),
            route_id: "home".to_owned(),
            route_params: OwnedRouteParams::default(),
            sources,
            version: PublicSsrSnapshotVersion,
        };
        assert!(snapshot.has_exact_route_binding(&route));
        assert!(!snapshot.has_exact_route_binding(&RouteDefinition {
            id: "today",
            required_sources: REQUIRED,
        }));
    }
}
`);
  const result = spawnSync(RUSTC,
    ["--crate-name", "ssr_contract_test", "--test", "--edition", "2024",
      harness, "-o", path.join(root, "ssr_contract_test")],
    { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr || result.stdout);
  const execution = spawnSync(path.join(root, "ssr_contract_test"), [], { encoding: "utf8" });
  assert.equal(execution.status, 0, execution.stderr || execution.stdout);
});

// prove canonical runtime statements are never evaluated
test("does not execute TypeScript", () => {
  const copy = fixture();
  fs.appendFileSync(copy.sourcePath, '\nthrow new Error("must not execute");\n');
  assert.match(generateSnapshotSchemaProjectionSource(copy), /PUBLIC_SSR_SCHEMA_EXPORTS/);
});

// prove optional and nullable changes cannot bless stale DTO mappings
test("rejects optional and nullable drift", () => {
  const optionalCopy = fixture();
  const vessel = path.join(optionalCopy.root, "shared/contracts/vessels.ts");
  replaceFixture(vessel, "heading?: number;", "heading: number;");
  assert.throws(
    () => generateSnapshotSchemaProjectionSource(optionalCopy),
    /SSR snapshot schema drifted/
  );

  const nullableCopy = fixture();
  replaceFixture(nullableCopy.sourcePath, "city: string | null;", "city: string;");
  assert.throws(
    () => generateSnapshotSchemaProjectionSource(nullableCopy),
    /SSR snapshot schema drifted/
  );
});

// prove new roots and unowned route sources fail closed
test("rejects ownership drift", () => {
  const exportCopy = fixture();
  fs.appendFileSync(exportCopy.sourcePath, "\nexport type UnreviewedSsrType = string;\n");
  assert.throws(() => generateSnapshotSchemaProjectionSource(exportCopy), /SSR exports drifted/);

  const routeCopy = fixture();
  replaceFixture(routeCopy.sourcePath,
    'home: "ad" | "terminals" | "features" | "notices";',
    'home: "ad" | "terminals" | "features" | "notices" | "unowned";');
  assert.throws(
    () => generateSnapshotSchemaProjectionSource(routeCopy),
    /invalid source set|typescript compiler rejected/
  );
});
