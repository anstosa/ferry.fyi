import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const workflow = readFileSync(".github/workflows/deploy-aws.yml", "utf8");

// verify the actual publication guard without deploying an image
describe("ticket email setup publication", () => {
  // ensure normal releases can publish only the explicit nonsecret build switches
  it.each(["TICKET_EMAIL_SETUP_ENABLED", "TICKET_PDF_UPLOAD_ENABLED"])(
    "defaults %s off and forwards it into the image",
    (gate) => {
      expect(workflow).toContain(`${gate}: \${{ vars.${gate} || '0' }}`);
      expect(workflow).toContain(`--build-arg ${gate}="\${${gate}}"`);
    }
  );

  // execute the checked-in shell guard rather than a duplicate validator
  it("rejects invalid publication values before provider setup", () => {
    expect(workflow).toContain(
      "run: bash scripts/validate-ticket-publication.sh"
    );
    // test values are fixtures and never provider secrets
    for (const gate of [
      "TICKET_EMAIL_SETUP_ENABLED",
      "TICKET_PDF_UPLOAD_ENABLED"
    ]) {
      for (const value of ["0", "1", "true", "", undefined, "1\n--build-arg"]) {
        const result = spawnSync(
          "bash",
          ["scripts/validate-ticket-publication.sh"],
          {
            encoding: "utf8",
            env: {
              PATH: "/usr/bin:/bin",
              TICKET_EMAIL_SETUP_ENABLED: "0",
              TICKET_PDF_UPLOAD_ENABLED: "0",
              [gate]: value
            }
          }
        );
        expect(result.status).toBe(value === "0" || value === "1" ? 0 : 1);
      }
    }
  });
});

// keep every customer bundle aligned with the qualified web publication gates
describe("native ticket publication", () => {
  // reject an omitted flag in any independently built customer bundle
  it.each(["publish-ota.yml", "publish-android.yml", "publish-ios.yml"])(
    "forwards and validates ticket flags in %s before building",
    (filename) => {
      const nativeWorkflow = readFileSync(
        `.github/workflows/${filename}`,
        "utf8"
      );
      // require both explicit fail-closed values in the build job
      for (const gate of [
        "TICKET_EMAIL_SETUP_ENABLED",
        "TICKET_PDF_UPLOAD_ENABLED"
      ]) {
        expect(nativeWorkflow).toContain(
          `${gate}: \${{ vars.${gate} || '0' }}`
        );
      }
      const guardIndex = nativeWorkflow.indexOf(
        "bash scripts/validate-ticket-publication.sh"
      );
      expect(guardIndex).toBeGreaterThan(-1);
      expect(guardIndex).toBeLessThan(nativeWorkflow.indexOf("yarn build:"));
    }
  );
});
