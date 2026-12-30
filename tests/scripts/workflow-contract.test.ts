import fs from "node:fs";
import path from "node:path";
import { runInNewContext } from "node:vm";

import { describe, expect, it } from "vitest";

import { PUBLISH_TARGETS } from "../../server/scripts/publishedAppVersion";

const workflow = (name: string) =>
  fs.readFileSync(
    path.resolve(__dirname, `../../.github/workflows/${name}`),
    "utf8"
  );

// evaluate the checked-in boolean conditions with a workflow event fixture
const selectedJobs = (
  name: string,
  event: string,
  ref: string,
  inputs: Record<string, string>
) => {
  const jobs = workflow(name)
    .split("\njobs:\n")[1]
    .split(/^ {2}([\w-]+):\n/mu);
  const selected = [];
  // evaluate each job's actual condition in the shared javascript subset
  for (let index = 1; index < jobs.length; index += 2) {
    const expression = jobs[index + 1].match(
      /^ {4}if:\s*(?:>-\s*)?\$\{\{([\s\S]*?)\}\}/mu
    )?.[1];
    const context = {
      github: { event_name: event, ref },
      inputs,
      // model the only github function used by these dispatch expressions
      startsWith: (value: string, prefix: string) => value.startsWith(prefix)
    };
    // record paths that would actually run
    if (!expression || runInNewContext(expression, context, { timeout: 100 })) {
      selected.push(jobs[index]);
    }
  }
  return selected;
};

describe("CI workflow contract", () => {
  // retain the lock-order proof while isolating simulator scheduling latency
  it("stress-runs the native lock regression without replacing the full iOS gates", () => {
    const checks = workflow("check.yml");
    const targeted = checks.indexOf(
      "name: Stress lock-order regression on the simulator"
    );
    const full = checks.indexOf("name: Run Ferry FYI Tests on the simulator");
    expect(targeted).toBeGreaterThan(0);
    expect(full).toBeGreaterThan(targeted);
    const stress = checks.slice(targeted, full);
    expect(stress).toContain("-test-iterations 20");
    expect(stress).toContain(
      "-only-testing:Ferry FYI Tests/AutomaticSecureRuntimeCoordinatorTests/testCandidateStopCannotInvertBackgroundAndMainLocks"
    );
    expect(stress).toContain("steps.simulator.outputs.udid");
    expect(checks).toContain(
      "AutomaticSecureRuntimeCoordinatorLockOrder.xcresult"
    );
    expect(checks).toContain("FerryFYITests.xcresult");
    expect(checks).toContain("FerryFYIAutomaticN1Tests.xcresult");
    expect(checks).toContain("PrivacyInfo.xcprivacy");
    expect(checks).not.toContain("workflow_dispatch:");
    const source = fs.readFileSync(
      path.resolve(
        __dirname,
        "../../ios/App/AppTests/LeaderboardAutomaticSecureRuntimeTests.swift"
      ),
      "utf8"
    );
    const test = source
      .split("func testCandidateStopCannotInvertBackgroundAndMainLocks() {")[1]
      .split("// hold callbacks")[0];
    expect(test).toContain("DispatchQueue.global(qos: .userInitiated).async");
    expect(test).toContain("DispatchQueue.main.sync");
    expect(test).toContain(
      "XCTAssertFalse(self.coordinator.isCurrent(oldGeneration))"
    );
    expect(test).toContain("workerStarted.fulfill()");
    expect(test).toContain("wait(for: [workerStarted], timeout: 5)");
    expect(test).toContain("wait(for: [mainReached, completed], timeout: 5)");
    expect(test).not.toMatch(/XCTSkip|sleep\(/);
  });

  // ensure new source revisions cannot silently reuse the package's OTA version
  it("publishes an explicit source-versioned OTA bundle from complete history", () => {
    const publish = workflow("publish-ota.yml");

    expect(publish).toContain("fetch-depth: 0");
    expect(publish).toContain("scripts/prepareOtaRelease.ts version");
    expect(publish).toContain(
      ['--bundle "', "$", '{OTA_RELEASE_VERSION}"'].join("")
    );
    expect(publish).toContain("scripts/prepareOtaRelease.ts index");
    expect(publish).toContain(".bundle == $expected");
  });

  // resolve native publication history without granting mutation authority
  it("uses successful native publications as the OTA prefix source", () => {
    const publish = workflow("publish-ota.yml");
    const deploy = workflow("deploy-aws.yml");
    const apps = workflow("publish-apps.yml");

    expect(publish).toContain("actions: read");
    expect(deploy).toContain("actions: read");
    expect(publish).toContain(
      ["GH_TOKEN: ", "$", "{{ github.token }}"].join("")
    );
    expect(apps).toContain("run-name: Publish apps");
    expect(apps).toContain("inputs.version_name");
    expect(publish).not.toContain("contents: write");
  });

  // keep read credentials away from third-party bundle packaging
  it("removes GitHub credentials before invoking Capgo", () => {
    const publish = workflow("publish-ota.yml");
    const resolveVersion = publish.indexOf(
      "scripts/prepareOtaRelease.ts version"
    );
    const removeToken = publish.indexOf("unset GH_TOKEN");
    const packageBundle = publish.indexOf("npx @capgo/cli bundle zip");

    expect(resolveVersion).toBeGreaterThan(-1);
    expect(removeToken).toBeGreaterThan(resolveVersion);
    expect(packageBundle).toBeGreaterThan(removeToken);
  });

  // bind runtime publication targets to their exact workflow jobs and steps
  it("keeps native publication protocol names aligned with workflows", () => {
    const apps = workflow("publish-apps.yml");
    // verify every runtime target against its parent and reusable workflow
    for (const target of Object.values(PUBLISH_TARGETS)) {
      const [parentJobId, reusableJobName, ...extraParts] =
        target.job.split(" / ");
      expect(extraParts).toEqual([]);
      expect(apps).toMatch(new RegExp(`^  ${parentJobId}:`, "mu"));
      expect(apps).toContain(`uses: ./.github/workflows/${parentJobId}.yml`);
      const reusable = workflow(`${parentJobId}.yml`);
      expect(reusable).toContain(`    name: ${reusableJobName}\n`);
      expect(reusable).toContain(`      - name: ${target.step}\n`);
    }
  });

  // drive the actual parent and reusable job conditions for every release path
  it.each([
    [
      "workflow_dispatch",
      "refs/heads/production",
      "ios",
      "",
      "",
      ["publish-ios"],
      ["publish"]
    ],
    [
      "workflow_dispatch",
      "refs/heads/production",
      "android",
      "",
      "",
      ["publish-android"],
      []
    ],
    [
      "workflow_dispatch",
      "refs/heads/production",
      "both",
      "",
      "",
      ["publish-android", "publish-ios"],
      ["publish"]
    ],
    ["push", "refs/tags/ios-v3.8", "", "", "", ["publish-ios"], ["publish"]],
    ["push", "refs/tags/android-v3.8", "", "", "", ["publish-android"], []],
    [
      "workflow_dispatch",
      "refs/heads/release/ios-3.8-testflight",
      "ios",
      "52810867331",
      "263641819",
      ["publish-ios"],
      ["recover"]
    ],
    [
      "workflow_dispatch",
      "refs/heads/production",
      "ios",
      "52810867331",
      "",
      ["reject-invalid-recovery"],
      []
    ],
    [
      "workflow_dispatch",
      "refs/heads/production",
      "ios",
      "",
      "263641819",
      ["reject-invalid-recovery"],
      []
    ],
    [
      "workflow_dispatch",
      "refs/heads/production",
      "android",
      "52810867331",
      "263641819",
      ["reject-invalid-recovery"],
      []
    ],
    [
      "workflow_dispatch",
      "refs/heads/production",
      "both",
      "52810867331",
      "263641819",
      ["reject-invalid-recovery"],
      []
    ]
  ] as const)(
    "routes %s %s platform=%s recovery run=%s build=%s",
    (
      event,
      ref,
      platform,
      recovery_run_id,
      recovery_build_number,
      expectedParent,
      expectedIos
    ) => {
      const inputs = {
        platform,
        version_name: "3.8",
        recovery_run_id,
        recovery_build_number
      };
      const parent = selectedJobs("publish-apps.yml", event, ref, inputs);
      expect(parent).toEqual(expectedParent);
      const ios = parent.includes("publish-ios")
        ? selectedJobs("publish-ios.yml", event, ref, inputs)
        : [];
      expect(ios).toEqual(expectedIos);
    }
  );

  // retain the recovery attempt only after validating both providers
  it("records the recovery attempt before uploading and after verification", () => {
    const recovery = workflow("publish-ios.yml").split("\n  recover:\n")[1];
    const offsets = [
      "Verify source run and identify signed artifact",
      "Download verified source artifact",
      "Verify recovered IPA identity and signature",
      "Check for an existing Apple build or upload",
      "Retain recovery attempt before upload",
      "Publish to TestFlight"
    ].map((step) => recovery.indexOf(`- name: ${step}`));
    expect(offsets[0]).toBeGreaterThanOrEqual(0);
    expect(
      offsets.every(
        (offset, index) => index === 0 || offset > offsets[index - 1]
      )
    ).toBe(true);
  });

  // preserve channel state when a restricted S3 read fails
  it("requires a provisioned OTA index instead of treating failed reads as empty", () => {
    const publish = workflow("publish-ota.yml");

    expect(publish).toMatch(
      /if ! aws s3api get-object[^\n]+; then[\s\S]*?exit 1\n\s+fi/
    );
    expect(publish).not.toContain("NoSuchKey");
    expect(publish).not.toContain(`'{"releases":[]}' > releases.json`);
  });

  // reject config changes disguised as retries of one source version
  it("verifies ZIP contents before retaining metadata for a changed-checksum retry", () => {
    const publish = workflow("publish-ota.yml");

    expect(publish).toContain("python3 scripts/compare-ota-bundles.py");
    expect(publish).toContain("sha256sum --check --status");
    expect(
      publish.indexOf("python3 scripts/compare-ota-bundles.py")
    ).toBeLessThan(publish.indexOf('export BUNDLE_CHECKSUM="'));
  });

  it("avoids duplicate branch pushes while cancelling superseded checks", () => {
    const checks = workflow("check.yml");
    expect(checks).toMatch(/pull_request:/);
    expect(checks).toMatch(/push:\n\s+branches:\n\s+- production/);
    expect(checks).toMatch(/cancel-in-progress: true/);
    expect(checks).not.toMatch(/push:\s*(?:\{\}|\n\s*$)/m);
  });

  it("runs browser checks against the exact production artifact", () => {
    const checks = workflow("check.yml");
    expect(checks).toContain("needs: build");
    expect(checks).toContain(
      ["name: production-build-", "$", "{{ github.sha }}"].join("")
    );
    expect(checks).toContain("sha256sum --check dist/artifact-files.sha256");
    expect(checks).toContain('SENTRY_AUTH_TOKEN: ""');
    expect(checks).toMatch(
      /^\s*- run: node scripts\/run-telemetry-off\.mjs -- yarn build$/m
    );
    expect(checks).toMatch(
      /^\s*- run: node scripts\/run-telemetry-off\.mjs -- yarn build:e2e:ssr$/m
    );
    expect(checks).toContain(
      "node scripts/run-telemetry-off.mjs -- yarn playwright test"
    );
    expect(checks).toContain("@webmaster-remediation");
  });

  // keep the canonical local SSR validation entry point telemetry-disabled
  it("wraps the complete SSR validation chain", () => {
    const { scripts } = JSON.parse(
      fs.readFileSync(path.resolve(__dirname, "../../package.json"), "utf8")
    );
    expect(scripts["test:e2e:ssr"]).toBe(
      "node scripts/run-telemetry-off.mjs -- yarn test:e2e:ssr:artifacts"
    );
    expect(scripts["test:e2e:ssr:artifacts"]).toContain(
      "yarn build && yarn build:e2e:ssr && playwright test"
    );
    expect(scripts["test:e2e:accessibility"]).toContain(
      "node scripts/run-telemetry-off.mjs --"
    );
  });

  it("has no silent quarantine escape hatch", () => {
    const checks = workflow("check.yml");
    expect(checks).not.toContain("continue-on-error:");
    expect(checks).not.toContain("quarantine:");
  });

  // lock native setup and scan coverage
  it("uses the fixed Android setup without weakening CodeQL", () => {
    const checks = workflow("check.yml");
    const codeql = workflow("codeql.yml");
    const codeqlConfig = fs.readFileSync(
      path.resolve(__dirname, "../../.github/codeql/codeql-config.yml"),
      "utf8"
    );
    const publishAndroid = workflow("publish-android.yml");
    const setupAndroidReferences = [checks, codeql, publishAndroid].flatMap(
      // collect every Android setup action reference
      (contents) =>
        contents.match(/android-actions\/setup-android@[^\s]+/g) ?? []
    );

    expect(setupAndroidReferences).toEqual(
      Array(4).fill("android-actions/setup-android@v4.0.2")
    );
    expect(codeql).toContain("language: actions\n            build-mode: none");
    expect(codeql).toContain(
      "language: javascript-typescript\n            build-mode: none"
    );
    expect(codeql).toContain("language: python\n            build-mode: none");
    expect(codeql).toContain(
      "language: java-kotlin\n            build-mode: manual"
    );
    expect(codeql).toContain("language: swift\n            build-mode: manual");
    expect(codeql).toContain(
      ["category: /language:", "$", "{{ matrix.language }}"].join("")
    );
    expect(codeqlConfig.match(/\n\s+- exclude:/g)).toHaveLength(8);
  });

  // prevent incompatible native Sentry resolution
  it("keeps the Sentry bridge on its compatible native and browser SDKs", () => {
    const manifest = JSON.parse(
      fs.readFileSync(path.resolve(__dirname, "../../package.json"), "utf8")
    );
    const sentryPackage = fs.readFileSync(
      path.resolve(
        __dirname,
        "../../node_modules/@sentry/capacitor/Package.swift"
      ),
      "utf8"
    );

    expect(manifest.dependencies["@sentry/capacitor"]).toBe("4.4.0");
    expect(manifest.dependencies["@sentry/react"]).toBe("10.69.0");
    expect(sentryPackage).toContain(
      '.package(url: "https://github.com/getsentry/sentry-cocoa", exact: "9.28.0")'
    );
  });

  // preserve the exact Node oracle used by the frozen job cadence witness
  it("pins the Node version for both production validation and native qualification", () => {
    expect(fs.readFileSync(".nvmrc", "utf8").trim()).toBe("24.16.0");
    expect(workflow("deploy-aws.yml")).toContain("node-version-file: .nvmrc");
    expect(workflow("rust-candidate.yml")).toContain(
      "node-version-file: .nvmrc"
    );
  });

  // enforce the native Rust deployment and its serial verification gates
  it("captures recovery evidence before migrations and smokes the deployed revision", () => {
    const deploy = workflow("deploy-aws.yml");
    const rollout = fs.readFileSync(
      "scripts/deploy-rust-production.sh",
      "utf8"
    );
    expect(
      deploy.indexOf("Capture compatibility recovery evidence")
    ).toBeLessThan(deploy.indexOf("Run database migrations"));
    expect(deploy.indexOf("Run database migrations")).toBeLessThan(
      deploy.indexOf("Deploy web service")
    );
    expect(deploy.indexOf("Deploy web service")).toBeLessThan(
      deploy.indexOf("Verify deployed release and public contracts")
    );
    expect(deploy).toContain("needs: deploy-rust");
    expect(deploy).toContain("needs: [validate, native-verification]");
    expect(deploy).toContain("--target rust-runtime");
    expect(deploy).toContain("--target migration");
    expect(deploy).not.toContain(":latest");
    expect(rollout).toContain("smoke-public-contracts.mjs");
    expect(rollout.indexOf("--desired-count 0")).toBeLessThan(
      rollout.indexOf('--task-definition "$web_definition" --desired-count 1')
    );
    expect(rollout).toContain(".exitCode == 0");
    expect(rollout).toContain('test "$served" = "$GITHUB_SHA"');
    expect(rollout).toContain('test "$active" = true');
    expect(rollout).toContain(
      "server/migrations migration-runtime detector-runtime"
    );
  });

  // keep evidence immutable and addressable across attempts of the same release
  it("uses distinct deployment evidence names for each run attempt", () => {
    const deploy = workflow("deploy-aws.yml");
    const templates = ["deployment-recovery", "deployed-public-contracts"].map(
      (prefix) => deploy.match(new RegExp(`^\\s+name: (${prefix}-.*)$`, "m"))?.[1]
    );
    // substitute the two github values that control evidence naming
    const names = (attempt: string) => templates.map((template) =>
      template?.replace("${{ github.sha }}", "same-release").replace("${{ github.run_attempt }}", attempt)
    );
    expect(names("1")).toEqual(["deployment-recovery-same-release-1", "deployed-public-contracts-same-release-1"]);
    expect(names("2")).toEqual(["deployment-recovery-same-release-2", "deployed-public-contracts-same-release-2"]);
  });

  // keep test billing out of production
  it("rejects RevenueCat sandbox web keys during production deploys", () => {
    const deploy = workflow("deploy-aws.yml");
    expect(deploy).toContain("rcb_sb_*|'')");
    expect(deploy).toContain("rcb_*)");
    expect(deploy).toContain(
      "REVENUECAT_WEB_PUBLIC_API_KEY must be a production RevenueCat Billing key"
    );
  });

  // keep app store version creation explicit
  it("defaults App Store metadata updates to existing versions", () => {
    const update = workflow("update-app-store-description.yml");
    expect(update).toMatch(
      /create_version_if_missing:[\s\S]*?default: false[\s\S]*?type: boolean/
    );
  });
});
