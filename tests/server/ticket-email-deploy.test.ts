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
    const guard = workflow.match(
      /name: Validate ticket email setup publication\n\s+run: \|\n([\s\S]*?)(?=\n\s+- name:)/u
    )?.[1];
    expect(guard).toBeTruthy();
    // test values are fixtures and never provider secrets
    for (const gate of [
      "TICKET_EMAIL_SETUP_ENABLED",
      "TICKET_PDF_UPLOAD_ENABLED",
    ]) {
      for (const value of ["0", "1", "true", "", "1\n--build-arg"]) {
        const result = spawnSync("bash", ["-c", guard ?? "exit 1"], {
          encoding: "utf8",
          env: {
            PATH: "/usr/bin:/bin",
            TICKET_EMAIL_SETUP_ENABLED: "0",
            TICKET_PDF_UPLOAD_ENABLED: "0",
            [gate]: value,
          },
        });
        expect(result.status).toBe(value === "0" || value === "1" ? 0 : 1);
      }
    }
  });
});
