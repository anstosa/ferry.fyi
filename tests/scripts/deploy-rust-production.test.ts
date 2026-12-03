import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { afterEach, describe, expect, it } from "vitest";

const temporaryDirectories: string[] = [];
const release = "a".repeat(40);
const digest = "sha256:" + "b".repeat(64);
const image = "123456789012.dkr.ecr.us-west-2.amazonaws.com/fixture@" + digest;
const definition =
  "arn:aws:ecs:us-west-2:123456789012:task-definition/fixture:9";
const task = "arn:aws:ecs:us-west-2:123456789012:task/fixture/new-owner";

// remove only the fixtures created by this test file
afterEach(() => {
  temporaryDirectories
    .splice(0)
    .forEach((directory) =>
      fs.rmSync(directory, { recursive: true, force: true })
    );
});

// emulate delayed ECS observations using only local stub executables
const verificationFixture = (neverHealthy = false, phase = "verify") => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), "rust-verify-"));
  temporaryDirectories.push(directory);
  fs.writeFileSync(path.join(directory, "web-definition"), definition);
  // model a retry for the exact serving release and digest
  if (phase === "deploy") {
    fs.writeFileSync(
      path.join(directory, "recovery.json"),
      JSON.stringify({
        alreadyServing: true,
        oldTask: task,
        servingTaskDefinitionArn: definition,
        servingWebImage: image,
      })
    );
  }
  const bin = path.join(directory, "bin");
  fs.mkdirSync(bin);
  // record every poll to demonstrate the gate waits rather than accepting stale state
  fs.writeFileSync(
    path.join(bin, "aws"),
    `#!/bin/bash
set -euo pipefail
case "$1 $2" in
  "ecs describe-services")
    counter="$DEPLOY_DIR/service-count"
    n=0; if [[ -f "$counter" ]]; then n=$(cat "$counter"); fi
    n=$((n+1)); echo "$n" > "$counter"
    state=COMPLETED; if [[ "$n" == 1 && "$FIXTURE_PHASE" == verify ]]; then state=IN_PROGRESS; fi
    printf '{"failures":[],"services":[{"taskDefinition":"%s","desiredCount":1,"runningCount":1,"pendingCount":0,"deploymentConfiguration":{"maximumPercent":100,"minimumHealthyPercent":0,"deploymentCircuitBreaker":{"enable":true,"rollback":false}},"deployments":[{"rolloutState":"%s"}]}]}\\n' "$FIXTURE_DEFINITION" "$state"
    ;;
  "ecs list-tasks")
    printf '{"taskArns":["%s"]}\\n' "$FIXTURE_TASK"
    ;;
  "ecs describe-tasks")
    counter="$DEPLOY_DIR/task-count"
    n=0; if [[ -f "$counter" ]]; then n=$(cat "$counter"); fi
    n=$((n+1)); echo "$n" > "$counter"
    health=HEALTHY
    if [[ ("$n" == 1 && "$FIXTURE_PHASE" == verify) || "$FIXTURE_NEVER_HEALTHY" == true ]]; then health=UNKNOWN; fi
    printf '{"failures":[],"tasks":[{"taskDefinitionArn":"%s","lastStatus":"RUNNING","healthStatus":"%s","containers":[{"name":"web","imageDigest":"%s","healthStatus":"%s","lastStatus":"RUNNING"},{"name":"cloudflared","lastStatus":"RUNNING"}]}]}\\n' "$FIXTURE_DEFINITION" "$health" "$FIXTURE_DIGEST" "$health"
    ;;
  "logs get-log-events")
    printf '%s\\n' '{"events":[{"message":"{\\"component\\":\\"ferry_scheduler\\",\\"phase\\":\\"active\\"}"}]}'
    ;;
  *) exit 99 ;;
esac
`,
    { mode: 0o700 }
  );
  fs.writeFileSync(
    path.join(bin, "curl"),
    '#!/bin/bash\nprintf \'<meta name="ferry-fyi-release" content="%s">\\n\' "$GITHUB_SHA"\n',
    { mode: 0o700 }
  );
  fs.writeFileSync(path.join(bin, "sleep"), "#!/bin/bash\nexit 0\n", {
    mode: 0o700,
  });
  fs.writeFileSync(
    path.join(bin, "node"),
    '#!/bin/bash\ntest "$1" = scripts/smoke-public-contracts.mjs\ntest "$6" = --output\nprintf \'{"outcome":"passed"}\\n\' > "$7"\n',
    { mode: 0o700 }
  );
  const result = spawnSync(
    "bash",
    ["scripts/deploy-rust-production.sh", phase],
    {
      encoding: "utf8",
      env: {
        ...process.env,
        BASE_URL: "https://ferry.fyi",
        DEPLOY_DIR: directory,
        ECS_CLUSTER: "fixture",
        FIXTURE_DEFINITION: definition,
        FIXTURE_DIGEST: digest,
        FIXTURE_NEVER_HEALTHY: String(neverHealthy),
        FIXTURE_PHASE: phase,
        FIXTURE_TASK: task,
        GITHUB_REF: "refs/heads/production",
        GITHUB_RUN_ID: "fixture",
        GITHUB_SHA: release,
        MIGRATION_IMAGE: image,
        PATH: bin + path.delimiter + process.env.PATH,
        WEB_IMAGE: image,
        WEB_SERVICE: "fixture",
        WEB_TASK_DEFINITION_FAMILY: "fixture",
      },
    }
  );
  return { directory, result };
};

describe("Rust production verification", () => {
  // require both rollout completion and actual task health after the ECS waiter
  it("waits through eventually consistent service and task observations", () => {
    const { directory, result } = verificationFixture();
    expect(result.status, result.stderr).toBe(0);
    expect(
      fs.readFileSync(path.join(directory, "service-count"), "utf8").trim()
    ).toBe("3");
    expect(
      JSON.parse(
        fs.readFileSync(path.join(directory, "deployment-receipt.json"), "utf8")
      )
    ).toMatchObject({
      release,
      task,
      image,
      scheduler: "active",
      publicContracts: "passed",
    });
  });

  // never publish a receipt for an indefinitely unhealthy deployment
  it("fails closed after bounded retries when the new task never becomes healthy", () => {
    const { directory, result } = verificationFixture(true);
    expect(result.status).not.toBe(0);
    expect(result.stderr).toContain(
      "Timed out waiting for the intended healthy"
    );
    expect(fs.existsSync(path.join(directory, "deployment-receipt.json"))).toBe(
      false
    );
  });
  // the stub rejects every ECS mutation, proving an identical retry stays read-only
  it("skips replacement when the verified release and image are already serving", () => {
    const { result } = verificationFixture(false, "deploy");
    expect(result.status, result.stderr).toBe(0);
    expect(result.stdout).toContain("already serving; skipping replacement");
  });
});
