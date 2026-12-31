// @vitest-environment node
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

import { describe, expect, it } from "vitest";

const workflow = readFileSync(
  ".github/workflows/update-app-store-description.yml",
  "utf8"
);
const apple = workflow
  .split("\n  update:\n")[1]
  .split("\n  update-google-play:\n")[0];
const google = workflow.split("\n  update-google-play:\n")[1];

// evaluate the actual store conditions rather than duplicating their routing
const selected = (job: string, platform: string): boolean => {
  const condition = /^ {4}if: (.+)$/m.exec(job)?.[1];
  // fail before evaluating a missing workflow guard
  if (!condition) {
    throw new Error("Missing store metadata job condition");
  }
  return Boolean(
    runInNewContext(condition, { inputs: { platform } }, { timeout: 100 })
  );
};

// preserve both stores while keeping their credentials and side effects separate
describe("store metadata dispatch", () => {
  // select only the requested provider
  it.each([
    ["apple", true, false],
    ["google-play", false, true],
    ["unknown", false, false]
  ] as const)(
    "routes %s to its own job",
    (platform, expectsApple, expectsGoogle) => {
      expect(selected(apple, platform)).toBe(expectsApple);
      expect(selected(google, platform)).toBe(expectsGoogle);
    }
  );

  // keep existing Apple callers on the safe default
  it("defaults to Apple and resolves its operation before restoring a key", () => {
    expect(workflow).toMatch(/platform:\n(?:.*\n)*? {8}default: apple/);
    expect(apple.indexOf("Validate Apple metadata operation")).toBeLessThan(
      apple.indexOf("Restore App Store Connect key")
    );
    expect(apple).toContain("--resolve-operation");
    expect(apple).not.toContain("PLAY_SERVICE_ACCOUNT_JSON");
  });

  // preserve the explicit listing-only Play option and its publication lock
  it("keeps Play validation and release-note selection outside the Apple job", () => {
    expect(google).toContain(
      [
        "PLAY_UPDATE_RELEASE_NOTES: ",
        "$",
        "{{ inputs.update_release_notes }}"
      ].join("")
    );
    expect(google.indexOf("Validate Google Play assets")).toBeLessThan(
      google.indexOf("Install dependencies")
    );
    expect(google).toContain("group: android-internal-release");
    expect(google).not.toContain("APP_STORE_CONNECT_API_KEY_BASE64");
    expect(google).not.toContain("repair-ios-provisioning-profile");
  });

  // make automatic submission opt-in and specific to the play publisher
  it("passes the automatic review choice only to the Play metadata job", () => {
    expect(workflow).toMatch(
      /submit_for_review:\n[^\n]+\n[^\n]+\n {8}default: false\n {8}type: boolean/
    );
    const mapping = "PLAY_SUBMIT_FOR_REVIEW: $" + "{{ inputs.submit_for_review }}";
    expect(google).toContain(mapping);
    expect(workflow.split("\n  update-google-play:\n")[0]).not.toContain(mapping);
  });
});
