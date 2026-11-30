import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath, URL } from "node:url";

import { generateAdContractSource } from "./generate-schedule-contract.mjs";

const repository = fileURLToPath(new URL("../../", import.meta.url));
const adSources = fs.readFileSync(
  path.join(repository, "shared/contracts/ads.ts"),
  "utf8"
);
const terminalData = fs.readFileSync(
  path.join(repository, "shared/data/route-terminal-ids.json")
);

// reproduce compiler-relative imports under a bounded private fixture
function generateFixture(t, source = adSources) {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-ad-contract-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const adPath = path.join(scratch, "contracts/ads.ts");
  fs.mkdirSync(path.dirname(adPath));
  fs.mkdirSync(path.join(scratch, "data"));
  fs.writeFileSync(adPath, source);
  fs.writeFileSync(
    path.join(scratch, "data/route-terminal-ids.json"),
    terminalData
  );
  return generateAdContractSource({ adPath });
}

test("ad generation is deterministic and independent of absolute path", (t) => {
  const left = generateFixture(t);
  const right = generateFixture(t);
  assert.equal(left, right);
  assert.equal(
    left,
    fs.readFileSync(
      path.join(repository, "rust/src/contract/generated_ads.rs"),
      "utf8"
    )
  );
});

test("ad generation retains literal tuple, nullable fields, and reviewed intersections", (t) => {
  const source = generateFixture(t);
  assert.match(
    source,
    /AD_SLOT_IDS: &\[AdSlotId\] = &\[\s+AdSlotId::Home,\s+AdSlotId::Schedule,/
  );
  assert.match(
    source,
    /pub struct AdExposure \{\s+pub creative: Option<AdCampaignCreative>,\s+pub expires_at: Option<String>,\s+pub token: Option<String>,/
  );
  const totals = source.match(
    /pub struct AdCampaignReportTotals \{([^}]+)\}/
  )?.[1];
  assert.ok(totals);
  assert.match(totals, /pub click_count: String,/);
  assert.match(totals, /pub click_through_rate: Option<String>,/);
  assert.doesNotMatch(totals, /business_date/);
  assert.match(
    source,
    /pub struct AdReportShareCreated \{\s+pub campaign_id: String,[^}]+pub url: String,/
  );
  assert.doesNotMatch(
    source,
    /pub fn (?:get_ad_placement_key|parse_ad_placement_key)|ROUTE_TERMINAL_IDS/
  );
});

test("ad discovery covers new data exports and rejects unknown nondata", (t) => {
  const newTypes = generateFixture(
    t,
    `${adSources}\nexport interface AddedAdResult { total: string; more?: string | null; }\n`
  );
  assert.match(
    newTypes,
    /pub struct AddedAdResult \{\s+pub total: String,\s+pub more: Option<Option<String>>,/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        `${adSources}\nexport const unknownAdBehavior = true;\n`
      ),
    /unclassified export unknownAdBehavior/
  );
});

test("ad tuple and omission mutations cannot silently change the mapping", (t) => {
  assert.throws(
    () =>
      generateFixture(
        t,
        adSources.replace(
          'Omit<AdDailyMetrics, "businessDate">',
          'Omit<AdDailyMetrics, "clickCount">'
        )
      ),
    /Omit must remove AdDailyMetrics\.businessDate/
  );
  assert.throws(
    () => generateFixture(t, adSources.replace("] as const;", "];")),
    /must be an as-const string tuple/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        adSources.replace('  "fare",', '  "fare",\n  "fare",')
      ),
    /duplicate Rust enum variant/
  );
});

test("ad widening and changed value kind fail closed", (t) => {
  assert.throws(
    () =>
      generateFixture(
        t,
        adSources.replace("clickCount: string;", "clickCount: unknown;")
      ),
    /unsupported UnknownKeyword/
  );
  const withoutCallable = adSources.replace(
    /export const getAdPlacementKey/,
    "const getAdPlacementKey"
  );
  assert.throws(
    () => generateFixture(t, withoutCallable),
    /reviewed value is missing/
  );
});

test("ad generation rejects type name collisions and shadowed utility types", (t) => {
  assert.throws(
    () =>
      generateFixture(
        t,
        `${adSources}\nexport interface GeneratedNames { fastType: boolean; fast_type: string; }`
      ),
    /colliding Rust field fast_type/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        `${adSources}\nexport interface ExtraChild { replaced: string; }\nexport interface Extra { child: { value: number }; }`
      ),
    /colliding Rust type ExtraChild/
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        `${adSources}\ntype Record<K, V> = { missing: number };\nexport interface GeneratedLookup { slots: Record<string, AdSlotId>; }`
      ),
    /Record must be Record<string, Value>/
  );
  // use separate mutations so both direct and imported names are exercised
  for (const reserved of ["TsNumber", "String"]) {
    assert.throws(
      () =>
        generateFixture(
          t,
          `${adSources}\nexport interface ${reserved} { test: string; }`
        ),
      new RegExp(`reserved Rust output name ${reserved}`)
    );
  }
});
