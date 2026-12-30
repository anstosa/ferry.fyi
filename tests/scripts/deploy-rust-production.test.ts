import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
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
const verificationFixture = (neverHealthy = false) => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), "rust-verify-"));
  temporaryDirectories.push(directory);
  fs.writeFileSync(path.join(directory, "web-definition"), definition);
  // qualify the local verification inputs without granting retry authority
  const taskSpec = '{"containerDefinitions":[]}\n';
  const network = "{}\n";
  const taskHash = createHash("sha256").update(taskSpec).digest("hex");
  fs.writeFileSync(path.join(directory, "web-task.json"), taskSpec);
  fs.writeFileSync(path.join(directory, "migration-task.json"), taskSpec);
  fs.writeFileSync(path.join(directory, "network.json"), network);
  fs.writeFileSync(path.join(directory, "recovery.json"), JSON.stringify({
    deploymentRun: "github-fixture-1",
    release,
    previousRelease: "d".repeat(40),
    alreadyServing: false,
    targetWebImage: image,
    targetMigrationImage: image,
    servingWebImage: image,
    oldTask: task,
    servingTaskDefinitionArn: definition,
    serviceArn: task.replace("task/", "service/"),
    preparedTaskSpecs: {
      web: taskHash,
      migration: taskHash,
      network: createHash("sha256").update(network).digest("hex")
    }
  }));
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
    state=COMPLETED; if [[ "$n" == 1 ]]; then state=IN_PROGRESS; fi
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
    if [[ ("$n" == 1) || "$FIXTURE_NEVER_HEALTHY" == true ]]; then health=UNKNOWN; fi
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
    ["scripts/deploy-rust-production.sh", "verify"],
    {
      encoding: "utf8",
      env: {
        ...process.env,
        BASH_ENV: "/dev/null",
        BASE_URL: "https://ferry.fyi",
        DEPLOY_DIR: directory,
        ECS_CLUSTER: "fixture",
        FIXTURE_DEFINITION: definition,
        FIXTURE_DIGEST: digest,
        FIXTURE_NEVER_HEALTHY: String(neverHealthy),
        FIXTURE_TASK: task,
        GITHUB_REF: "refs/heads/production",
        GITHUB_REPOSITORY: "fixture/repo",
        GITHUB_RUN_ID: "fixture",
        GITHUB_RUN_ATTEMPT: "1",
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
});

// model both release boundaries with local ecs responses and a shared trace
const rolloutFixture = (options: {
  oldExit?: number
  migrationExit?: number
  changedOwner?: boolean
  wrongMigrationImage?: boolean
  wrongMigrationCommand?: boolean
  wrongMigrationDatabase?: boolean
  wrongMigrationEnvironment?: "value" | "duplicate"
  wrongWebConfig?: boolean
  activationFailure?: "update" | "waiter" | "smoke"
  attempt?: string
  previousAttempt?: string
  rebuiltImage?: boolean
  changedNetwork?: boolean
  schedulerLost?: boolean
} = {}) => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), "rust-rollout-"));
  temporaryDirectories.push(directory);
  const bin = path.join(directory, "bin");
  fs.mkdirSync(bin);
  const sharedStatePath = options.previousAttempt && path.join(options.previousAttempt, "state.json");
  const alreadyServing = Boolean(sharedStatePath && JSON.parse(fs.readFileSync(sharedStatePath, "utf8")).definition === definition);
  const oldDigest = alreadyServing ? digest : "sha256:" + "c".repeat(64);
  const oldImage = image.replace(digest, oldDigest);
  const oldDefinition = alreadyServing ? definition : definition.replace(":9", ":8");
  const migrationDefinition = definition.replace("fixture:9", "fixture-migration:3");
  const oldTask = alreadyServing ? task : task.replace("new-owner", "old-owner");
  const migrationTask = task.replace("new-owner", "schema");
  const previousRelease = alreadyServing ? release : "d".repeat(40);
  const requestedImage = options.rebuiltImage ? image.replace(digest, "sha256:" + "e".repeat(64)) : image;
  const serviceArn = task.replace("task/fixture/new-owner", "service/fixture/fixture");
  // write distinct provider inputs without inheriting any production configuration
  const write = (file: string, value: unknown) =>
    fs.writeFileSync(path.join(directory, file), JSON.stringify(value));
  const deploymentRun = "github-fixture-" + (options.attempt ?? "1");
  const liveNetwork = { awsvpcConfiguration: { subnets: [options.changedNetwork ? "changed" : "fixture"] } };
  const appSecret = "arn:aws:secretsmanager:us-west-2:123456789012:secret:fixture";
  const sharedSecrets = [
    "FIREBASE_PROJECT_ID", "FIREBASE_SERVICE_ACCOUNT", "REVENUECAT_PROJECT_ID",
    "REVENUECAT_PRODUCTION_WEBHOOK_AUTHORIZATION", "REVENUECAT_PRODUCTION_WEBHOOK_HMAC_SECRET",
    "REVENUECAT_SANDBOX_WEBHOOK_AUTHORIZATION", "REVENUECAT_SANDBOX_WEBHOOK_HMAC_SECRET",
    "REVENUECAT_V2_SECRET_API_KEY", "SUPPORTER_ACTION_HMAC_SECRET",
    "SUPPORTER_ANDROID_CHECKOUT_ENABLED", "SUPPORTER_IOS_CHECKOUT_ENABLED", "SUPPORTER_WEB_CHECKOUT_ENABLED"
  ];
  const oldSpec = {
    family: "fixture",
    cpu: "256",
    memory: "512",
    executionRoleArn: "arn:aws:iam::123456789012:role/execution-fixture",
    taskRoleArn: "arn:aws:iam::123456789012:role/application-fixture",
    networkMode: "awsvpc",
    requiresCompatibilities: ["FARGATE"],
    runtimePlatform: { cpuArchitecture: "ARM64", operatingSystemFamily: "LINUX" },
    containerDefinitions: [
      {
        name: "web",
        image: oldImage,
        essential: true,
        command: ["/app/bin/ferry-server", "--serve-production-environment-scheduler"],
        environment: [
          { name: "FERRY_RUST_SCHEDULER_LANE", value: "covered-jobs-v9" },
          { name: "FERRY_RUST_SCHEDULER_QUARANTINE", value: "acknowledged" },
          { name: "PROCESS_ROLE", value: "web" },
          { name: "RUN_SCHEDULER", value: "false" }
        ],
        healthCheck: {
          command: ["CMD", "/app/bin/ferry-server", "--probe-ready", "127.0.0.1:4040"],
          interval: 10,
          retries: 6,
          startPeriod: 60,
          timeout: 5
        },
        secrets: [
          ...sharedSecrets.map((name) => ({ name, valueFrom: appSecret + ":" + name + "::" })),
          { name: "DATABASE_URL", valueFrom: appSecret + ":DATABASE_URL::" }
        ],
        logConfiguration: { logDriver: "awslogs" }
      },
      {
        name: "cloudflared",
        image: "example.test/cloudflared",
        essential: true,
        dependsOn: [{ containerName: "web", condition: "HEALTHY" }]
      }
    ]
  };
  write("fixture.json", {
    oldTask,
    oldDefinition,
    oldDigest,
    definition,
    task,
    image,
    digest,
    serviceArn,
    liveNetwork,
    oldSpec,
    migrationTask,
    migrationDefinition,
    deploymentRun
  });
  // later attempts share ecs state through separate deployment directories
  if (sharedStatePath) {
    fs.symlinkSync(sharedStatePath, path.join(directory, "state.json"));
  } else {
    write("state.json", { count: 1, definition: oldDefinition });
  }
  // keep live service and exact task observations separately variable
  fs.writeFileSync(path.join(bin, "aws"), `#!${process.execPath}
const fs = require("node:fs");
const path = require("node:path");
const dir = process.env.DEPLOY_DIR;
const read = (file) => JSON.parse(fs.readFileSync(path.join(dir, file), "utf8"));
const fixture = read("fixture.json");
const state = read("state.json");
const args = process.argv.slice(2);
const get = (flag) => args[args.indexOf(flag) + 1];
const trace = (line) => fs.appendFileSync(path.join(dir, "trace"), line + "\\n");
const print = (value) => process.stdout.write(JSON.stringify(value));
// model the service switching its task only after submission
const currentTask = state.definition === fixture.definition ? fixture.task : fixture.oldTask;
let id;
switch (args[1]) {
  case "describe-services":
    trace("service:" + state.count);
    print({failures: [], services: [{
      serviceArn: fixture.serviceArn, status: "ACTIVE", taskDefinition: state.definition,
      schedulingStrategy: "REPLICA", launchType: "FARGATE",
      desiredCount: state.count, runningCount: state.count, pendingCount: 0,
      networkConfiguration: fixture.liveNetwork,
      deployments: [{
        status: "PRIMARY", desiredCount: state.count, runningCount: state.count, pendingCount: 0,
        taskDefinition: state.definition, rolloutState: "COMPLETED"
      }],
      deploymentConfiguration: {
        maximumPercent: 100, minimumHealthyPercent: 0,
        deploymentCircuitBreaker: {enable: true, rollback: false}
      }
    }]});
    break;
  case "list-tasks":
    trace("tasks:" + state.count);
    print({taskArns: state.count ? [fixture.changedOwner ? currentTask + "-changed" : currentTask] : []});
    break;
  case "describe-tasks":
    id = get("--tasks");
    if (id === fixture.migrationTask) {
      trace("migration:describe");
      print({failures: [], tasks: [{
        taskArn: id, startedBy: fixture.deploymentRun, lastStatus: "STOPPED", taskDefinitionArn: fixture.migrationDefinition,
        containers: [{ name: "migration", imageDigest: fixture.wrongMigrationImage ? fixture.oldDigest : fixture.digest, exitCode: fixture.migrationExit ?? 0 }]
      }]});
    } else if (id === fixture.oldTask || id === currentTask) {
      const live = state.count > 0 && id === currentTask;
      const old = id === fixture.oldTask;
      trace((old ? "old" : "new") + ":describe:" + Number(live));
      print({failures: [], tasks: [{
        taskArn: id, taskDefinitionArn: old ? fixture.oldDefinition : fixture.definition,
        lastStatus: live ? "RUNNING" : "STOPPED", healthStatus: "HEALTHY",
        containers: [{
          name: "web", imageDigest: old ? fixture.oldDigest : fixture.digest, healthStatus: "HEALTHY",
          lastStatus: live ? "RUNNING" : "STOPPED", exitCode: fixture.oldExit ?? 0
        }, { name: "cloudflared", lastStatus: live ? "RUNNING" : "STOPPED" }]
      }]});
    } else process.exit(98);
    break;
  case "describe-task-definition": {
    id = get("--task-definition");
    const migration = id === fixture.migrationDefinition;
    const old = id === fixture.oldDefinition;
    if (!old && !migration && id !== fixture.definition) process.exit(98);
    trace(migration ? "migration:definition" : "web:definition");
    const spec = old ? fixture.oldSpec : read(migration ? "registered-migration.json" : "registered-web.json");
    const container = spec.containerDefinitions[0];
    // keep image and arn unchanged while exercising execution drift
    if (migration && fixture.wrongMigrationCommand) container.command = ["fixture-no-op"];
    if (migration && fixture.wrongMigrationDatabase) container.secrets[0].valueFrom += "-wrong";
    // reproduce ecs reversing the migration environment in its readback
    if (migration) {
      container.environment.reverse();
      if (fixture.wrongMigrationEnvironment === "value") container.environment[0].value = "drift";
      if (fixture.wrongMigrationEnvironment === "duplicate") container.environment.push(container.environment[0]);
    }
    if (!migration && fixture.wrongWebConfig) container.environment[0].value = "wrong";
    const {tags, ...definition} = spec;
    print({tags: tags ?? [], taskDefinition: {
      ...definition, taskDefinitionArn: id, status: "ACTIVE", revision: 9,
      compatibilities: ["FARGATE"], requiresAttributes: [], registeredBy: "fixture",
      enableFaultInjection: false, volumes: [],
      containerDefinitions: definition.containerDefinitions.map((entry) => ({
        cpu: 0, mountPoints: [], portMappings: [], volumesFrom: [], systemControls: [], ...entry
      }))
    }});
    break;
  }
  case "update-service":
    state.count = Number(get("--desired-count"));
    trace("update:" + state.count);
    // the candidate and its unsettled observation must exist before submission
    if (state.count === 1) {
      state.definition = get("--task-definition");
      const evidence = read("activation-receipt.json");
      if (evidence.webDefinition !== state.definition || evidence.observation !== "unknown") process.exit(97);
    }
    fs.writeFileSync(path.join(dir, "state.json"), JSON.stringify(state));
    // simulate a response lost after ecs accepts the new revision
    if (state.count === 1 && fixture.activationFailure === "update") process.exit(73);
    break;
  case "wait":
    trace("wait:" + (args[2] === "tasks-stopped" ? get("--tasks").split("/").pop() : "stable"));
    if (state.definition === fixture.definition && fixture.activationFailure === "waiter") process.exit(74);
    break;
  case "register-task-definition": {
    const request = get("--cli-input-json").slice("file://".length);
    const kind = request.includes("migration-task") ? "migration" : "web";
    trace("register:" + kind);
    fs.copyFileSync(request, path.join(dir, "registered-" + kind + ".json"));
    process.stdout.write(kind === "migration" ? fixture.migrationDefinition : fixture.definition);
    break;
  }
  case "run-task":
    trace("migration:run:" + state.count);
    if (get("--task-definition") !== fixture.migrationDefinition || get("--started-by") !== fixture.deploymentRun) process.exit(98);
    print({failures: [], tasks: [{taskArn: fixture.migrationTask}]});
    break;
  case "get-log-events":
    // surface scheduler loss separately from healthy ecs status
    print({events: [fixture.schedulerLost ? "lost" : "active"].map((phase) => ({
      message: JSON.stringify({component: "ferry_scheduler", phase})
    }))});
    break;
  default:
    process.exit(99);
}
`, { mode: 0o700 });
  fs.writeFileSync(
    path.join(bin, "curl"),
    `#!/bin/bash
case "$(jq -r .definition "$DEPLOY_DIR/state.json")" in
  "${definition}") served="$GITHUB_SHA" ;;
  *) served="$FIXTURE_PREVIOUS" ;;
esac
printf '<meta name="ferry-fyi-release" content="%s">\\n' "$served"
`,
    { mode: 0o700 }
  );
  fs.writeFileSync(path.join(bin, "node"), `#!/bin/bash
set -euo pipefail
if [[ "$1" == scripts/prepare-rust-deployment.mjs ]]; then exec "${process.execPath}" "$@"; fi
test "$1" = scripts/smoke-public-contracts.mjs
# model a failed public smoke after the web revision starts
if [[ "$FIXTURE_SMOKE_FAILURE" == true ]]; then exit 75; fi
test "$6" = --output
printf '{"outcome":"passed"}\\n' > "$7"
`, { mode: 0o700 });
  fs.writeFileSync(path.join(bin, "git"), "#!/bin/bash\nexit 0\n", { mode: 0o700 });
  // model a named immutable artifact scoped to the same repository and run
  fs.writeFileSync(path.join(bin, "gh"), `#!/bin/bash
set -euo pipefail
test "$1 $2 $3 $4 $5 $6" = "run download fixture --repo fixture/repo --name"
test "$7" = "deployed-public-contracts-$GITHUB_SHA-1"
test "$8" = --dir
printf '%s\\n' "$7" >> "$DEPLOY_DIR/artifact-trace"
test -n "$FIXTURE_PREVIOUS_ATTEMPT"
cp "$FIXTURE_PREVIOUS_ATTEMPT/deployment-receipt.json" "$9/"
`, { mode: 0o700 });
  // retain provider traces across separate migrate and deploy invocations
  const run = (phase: string) => spawnSync(
    "bash",
    ["scripts/deploy-rust-production.sh", phase],
    {
      encoding: "utf8",
      env: {
        ...process.env,
        BASH_ENV: "/dev/null",
        BASE_URL: "https://ferry.fyi",
        DEPLOY_DIR: directory,
        ECS_CLUSTER: "fixture",
        FIXTURE_PREVIOUS: previousRelease,
        FIXTURE_PREVIOUS_ATTEMPT: options.previousAttempt ?? "",
        FIXTURE_SMOKE_FAILURE: String(options.activationFailure === "smoke"),
        GITHUB_REF: "refs/heads/production",
        GITHUB_REPOSITORY: "fixture/repo",
        GITHUB_RUN_ID: "fixture",
        GITHUB_RUN_ATTEMPT: options.attempt ?? "1",
        GITHUB_SHA: release,
        MIGRATION_IMAGE: image,
        PATH: bin + path.delimiter + process.env.PATH,
        WEB_IMAGE: requestedImage,
        WEB_SERVICE: "fixture",
        WEB_TASK_DEFINITION_FAMILY: "fixture"
      }
    }
  );
  // read effects in execution order
  const trace = () => fs.existsSync(path.join(directory, "trace"))
    ? fs.readFileSync(path.join(directory, "trace"), "utf8").trim().split("\n")
    : [];
  // prepare from the live synthetic task before applying any fault injection
  const prepared = run("prepare");
  if (!options.previousAttempt) expect(prepared.status, prepared.stderr).toBe(0);
  fs.writeFileSync(path.join(directory, "trace"), "");
  const read = (file: string) => JSON.parse(fs.readFileSync(path.join(directory, file), "utf8"));
  write("fixture.json", { ...read("fixture.json"), ...options });
  return { directory, oldDefinition, prepared, run, trace, read, write };
};

describe("Rust production drain and migration", () => {
  // verify shutdown and zero before migration and observe both again at activation
  it("drains the owner and accepts reordered ECS environment entries before running the migration", () => {
    const fixture = rolloutFixture();
    expect(fixture.run("migrate").status).toBe(0);
    const beforeDeploy = fixture.trace();
    expect(beforeDeploy.slice(0, beforeDeploy.indexOf("migration:run:0") + 1)).toEqual([
      "service:1", "tasks:1", "old:describe:1", "update:0", "wait:stable",
      "wait:old-owner", "old:describe:0", "service:0", "tasks:0",
      "register:migration", "register:web", "migration:definition", "web:definition",
      "old:describe:0", "service:0", "tasks:0", "migration:run:0"
    ]);
    expect(beforeDeploy).not.toContain("update:1");
    const result = fixture.run("deploy");
    expect(result.status, result.stderr).toBe(0);
    const deployTrace = fixture.trace().slice(beforeDeploy.length);
    expect(deployTrace).toEqual([
      "migration:describe", "migration:definition", "web:definition", "old:describe:0", "service:0", "tasks:0", "update:1", "wait:stable"
    ]);
    expect(fixture.run("verify").status).toBe(0);
    expect(fixture.read("activation-receipt.json")).toMatchObject({
      webDefinition: definition,
      webTask: task,
      observation: "verified"
    });
  });

  // reject the wrong live owner before stopping it
  it("refuses a changed owner without starting a migration", () => {
    const fixture = rolloutFixture({ changedOwner: true });
    expect(fixture.run("migrate").status).not.toBe(0);
    expect(fixture.trace()).not.toContain("update:0");
    expect(fixture.trace()).not.toContain("migration:run:0");
  });

  // hold the zero boundary when old shutdown is ambiguous
  it("refuses a nonzero old web exit without starting a migration", () => {
    const fixture = rolloutFixture({ oldExit: 143 });
    expect(fixture.run("migrate").status).not.toBe(0);
    expect(fixture.trace()).toContain("update:0");
    expect(fixture.trace()).not.toContain("migration:run:0");
  });

  // a matching image cannot authorize changed migration runtime configuration
  it.each([
    { wrongMigrationCommand: true },
    { wrongMigrationDatabase: true },
    { wrongMigrationEnvironment: "value" as const },
    { wrongMigrationEnvironment: "duplicate" as const }
  ])(
    "refuses to run a same-image migration with changed configuration %j",
    (options) => {
      const fixture = rolloutFixture(options);
      const result = fixture.run("migrate");
      expect(result.status).not.toBe(0);
      expect(result.stderr).toMatch(/(?:Could not verify registered task configuration for|Registered task configuration differs from preparation for) fixture-migration:3/);
      expect(fixture.trace()).toContain("migration:definition");
      expect(fixture.trace()).not.toContain("migration:run:0");
    }
  );

  // an edited request cannot redefine the prepared configuration
  it("rejects a modified request before the serving owner is stopped", () => {
    const fixture = rolloutFixture();
    const file = "migration-task.json";
    const request = fixture.read(file);
    request.containerDefinitions[0].entryPoint = ["fixture-no-op"];
    fixture.write(file, request);
    expect(fixture.run("migrate").status).not.toBe(0);
    expect(fixture.trace()).not.toContain("update:0");
    expect(fixture.trace()).not.toContain("migration:run:0");
  });

  // a failed later json document cannot lend authority to a partial hash
  it.each(["web-task.json", "migration-task.json"])(
    "rejects a partial hash from %s before changing the serving service",
    (file) => {
      const fixture = rolloutFixture();
      const entry = { name: "FIXTURE_DUPLICATE", value: "fixture" };
      const invalid = { containerDefinitions: [{ environment: [entry, entry] }] };
      fs.appendFileSync(path.join(fixture.directory, file), "\n" + JSON.stringify(invalid) + "\n");
      const result = fixture.run("migrate");
      expect(result.status).not.toBe(0);
      expect(result.stderr).toContain("duplicate task environment names");
      expect(fixture.trace().filter((line) => /^(update|register|migration:run):/.test(line))).toEqual([]);
      expect(fixture.read("state.json").count).toBe(1);
    }
  );

  // recheck the actual registered web settings before candidate activation
  it("refuses same-image web configuration drift after migration", () => {
    const fixture = rolloutFixture();
    expect(fixture.run("migrate").status).toBe(0);
    fixture.write("fixture.json", { ...fixture.read("fixture.json"), wrongWebConfig: true });
    expect(fixture.run("deploy").status).not.toBe(0);
    expect(fixture.trace()).not.toContain("update:1");
    expect(fs.existsSync(path.join(fixture.directory, "activation-receipt.json"))).toBe(false);
  });

  // failed or wrong-image migration tasks cannot resume activation
  it.each([{ migrationExit: 1 }, { wrongMigrationImage: true }])(
    "holds the service at zero after a failed migration proof %j",
    (options) => {
      const fixture = rolloutFixture(options);
      expect(fixture.run("migrate").status).not.toBe(0);
      expect(fixture.run("deploy").status).not.toBe(0);
      expect(fixture.run("migrate").status).not.toBe(0);
      expect(fixture.trace().filter((line) => line === "migration:run:0")).toHaveLength(1);
      expect(fixture.trace()).not.toContain("update:1");
      expect(fs.existsSync(path.join(fixture.directory, "deployment-receipt.json"))).toBe(false);
    }
  );

  // ensure both proofs are required immediately before activation
  it.each(["drain-receipt.json", "migration-receipt.json"])(
    "refuses missing or tampered proof %s",
    (proof) => {
      const fixture = rolloutFixture();
      expect(fixture.run("migrate").status).toBe(0);
      const file = path.join(fixture.directory, proof);
      const valid = JSON.parse(fs.readFileSync(file, "utf8"));
      fs.rmSync(file);
      expect(fixture.run("deploy").status).not.toBe(0);
      fixture.write(proof, { ...valid, deploymentRun: "other-run" });
      expect(fixture.run("deploy").status).not.toBe(0);
      expect(fixture.trace()).not.toContain("update:1");
    }
  );

  // repeat the checks without starting a second migration task
  it("reuses the same successful migration only while the old boundary still matches", () => {
    const fixture = rolloutFixture();
    expect(fixture.run("migrate").status).toBe(0);
    expect(fixture.run("migrate").status).toBe(0);
    fixture.write("state.json", { count: 1, definition: fixture.oldDefinition });
    expect(fixture.run("migrate").status).not.toBe(0);
    expect(fixture.run("deploy").status).not.toBe(0);
    expect(fixture.trace().filter((line) => line === "migration:run:0")).toHaveLength(1);
    expect(fixture.trace()).not.toContain("update:1");
  });

  // fail closed if the original migration submission cannot be recovered
  it("holds an attempt whose run-task result is missing without resubmitting it", () => {
    const fixture = rolloutFixture();
    expect(fixture.run("migrate").status).toBe(0);
    for (const file of ["migration-run.json", "migration-receipt.json"]) {
      fs.rmSync(path.join(fixture.directory, file));
    }
    expect(fixture.run("migrate").status).not.toBe(0);
    expect(fixture.run("deploy").status).not.toBe(0);
    expect(fixture.trace().filter((line) => line === "migration:run:0")).toHaveLength(1);
    expect(fixture.trace()).not.toContain("update:1");
  });

  // recheck migration success through ecs even when the local proof matches
  it("refuses activation when the actual migration digest differs from the retained proof", () => {
    const fixture = rolloutFixture();
    expect(fixture.run("migrate").status).toBe(0);
    const state = JSON.parse(fs.readFileSync(path.join(fixture.directory, "fixture.json"), "utf8"));
    fixture.write("fixture.json", { ...state, wrongMigrationImage: true });
    expect(fixture.run("deploy").status).not.toBe(0);
    expect(fixture.trace()).not.toContain("update:1");
  });

  // retain the intended revision when ecs accepts activation but evidence fails
  it.each(["update", "waiter", "smoke"] as const)(
    "records an unknown activation when the %s step fails after submission",
    (activationFailure) => {
      const fixture = rolloutFixture({ activationFailure });
      expect(fixture.run("migrate").status).toBe(0);
      const deployed = fixture.run("deploy");
      // a smoke failure happens after a successful service update and waiter
      if (activationFailure === "smoke") {
        expect(deployed.status).toBe(0);
        const verified = fixture.run("verify");
        expect(verified.status, verified.stderr).toBe(75);
      } else {
        expect(deployed.status).not.toBe(0);
      }
      expect(fixture.read("state.json")).toEqual({ count: 1, definition });
      expect(fixture.read("activation-receipt.json")).toMatchObject({
        deploymentRun: "github-fixture-1",
        release,
        webDefinition: definition,
        webImage: image,
        observation: "unknown"
      });
      expect(fs.existsSync(path.join(fixture.directory, "deployment-receipt.json"))).toBe(false);
      expect(fixture.run("deploy").status).not.toBe(0);
      expect(fixture.trace().filter((line) => line === "update:1")).toHaveLength(1);
    }
  );

  // reject an unverified activation even if the rerun rebuilds its image
  it.each([false, true])("holds an unverified healthy candidate on a rerun after rebuild=%s", (rebuiltImage) => {
    const first = rolloutFixture({ activationFailure: "smoke" });
    expect(first.run("migrate").status).toBe(0);
    expect(first.run("deploy").status).toBe(0);
    expect(first.run("verify").status).toBe(75);
    expect(first.read("activation-receipt.json").observation).toBe("unknown");
    const retry = rolloutFixture({ previousAttempt: first.directory, attempt: "2", rebuiltImage });
    expect(retry.prepared.status).not.toBe(0);
    expect(retry.prepared.stderr).toContain(rebuiltImage ? "uses a different image" : "lacks matching verified evidence");
    expect(retry.prepared.stderr).toContain("Hold deployment and OTA");
    expect(retry.read("state.json")).toEqual({ count: 1, definition });
    expect(retry.run("migrate").status).not.toBe(0);
    expect(retry.run("deploy").status).not.toBe(0);
    expect(retry.run("verify").status).not.toBe(0);
    expect(retry.trace().filter((line) => /^(update|register|migration:run):/.test(line))).toEqual([]);
    expect(fs.existsSync(path.join(retry.directory, "deployment-receipt.json"))).toBe(false);
  });

  // reobserve custody without draining a previously verified owner
  // allow the full subprocess sequence on shared ci runners
  it("rechecks a qualified owner in place on an exact-image rerun", () => {
    const first = rolloutFixture();
    expect(first.run("migrate").status).toBe(0);
    expect(first.run("deploy").status).toBe(0);
    expect(first.run("verify").status).toBe(0);
    const fixture = rolloutFixture({ previousAttempt: first.directory, attempt: "2" });
    expect(fixture.prepared.status, fixture.prepared.stderr).toBe(0);
    expect(fixture.run("migrate").status).toBe(0);
    const result = fixture.run("deploy");
    expect(result.status, result.stderr).toBe(0);
    expect(result.stdout).toContain("still serving; skipping replacement");
    const verified = fixture.run("verify");
    expect(verified.status, verified.stderr).toBe(0);
    expect(fixture.read("deployment-receipt.json")).toMatchObject({
      oldOwner: "already-active",
      deploymentRun: "github-fixture-2",
      priorVerifiedAttempt: 1,
      image
    });
    expect(fixture.trace().filter((line) => /^(update|register|migration:run):/.test(line))).toEqual([]);

    // reject different build or network identity despite an earlier verified attempt
    const rebuilt = rolloutFixture({ previousAttempt: first.directory, attempt: "2", rebuiltImage: true });
    expect(rebuilt.prepared.status).not.toBe(0);
    expect(rebuilt.prepared.stderr).toContain("uses a different image");
    const changed = rolloutFixture({ previousAttempt: first.directory, attempt: "2", changedNetwork: true });
    expect(changed.prepared.status).not.toBe(0);
    expect(changed.prepared.stderr).toContain("lacks matching verified evidence");

    // the previously verified task still needs active scheduler evidence
    fixture.write("fixture.json", { ...fixture.read("fixture.json"), schedulerLost: true });
    fs.rmSync(path.join(fixture.directory, "deployment-receipt.json"));
    expect(fixture.run("verify").status).not.toBe(0);
    expect(fs.existsSync(path.join(fixture.directory, "deployment-receipt.json"))).toBe(false);
  }, 30_000);
});

// run only the prepare gate inside a synthetic repository with stubbed providers
const prepareFixture = (
  migrate: boolean,
  receipt?: (previous: string, trees: Record<string, string>) => unknown
) => {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), "rust-prepare-"));
  temporaryDirectories.push(directory);
  const repository = path.join(directory, "repository");
  const git = (...args: string[]) =>
    spawnSync("git", args, { cwd: repository, encoding: "utf8" }).stdout.trim();
  fs.mkdirSync(path.join(repository, "server/migrations"), { recursive: true });
  fs.mkdirSync(path.join(repository, "detector-runtime"));
  fs.mkdirSync(path.join(repository, "migration-runtime"));
  fs.mkdirSync(path.join(repository, "scripts"));
  fs.writeFileSync(path.join(repository, "server/migrations/0001.js"), "1\n");
  fs.writeFileSync(path.join(repository, "detector-runtime/app.py"), "1\n");
  fs.writeFileSync(
    path.join(repository, "migration-runtime/verify.mjs"),
    "1\n"
  );
  fs.writeFileSync(path.join(repository, "README.md"), "fixture\n");
  spawnSync("git", ["init", "-q", repository]);
  const commit = () => {
    git("add", "-A");
    git(
      "-c",
      "user.name=fixture",
      "-c",
      "user.email=fixture@example.test",
      "-c",
      "commit.gpgsign=false",
      "commit",
      "-qm",
      "fixture"
    );
    return git("rev-parse", "HEAD");
  };
  const previous = commit();
  fs.writeFileSync(path.join(repository, "README.md"), "changed\n");
  // model a reviewed schema change after the serving release
  if (migrate) {
    fs.writeFileSync(path.join(repository, "server/migrations/0002.js"), "2\n");
  }
  if (receipt) {
    // the staged tree is what the next commit records
    git("add", "-A");
    const trees = Object.fromEntries(
      ["server/migrations", "migration-runtime", "detector-runtime"].map(
        (tree) => [tree, git("write-tree", `--prefix=${tree}/`)]
      )
    );
    fs.writeFileSync(path.join(repository, "docs-review.md"), "review\n");
    fs.writeFileSync(
      path.join(repository, "scripts/rust-compatibility-receipt.json"),
      JSON.stringify(receipt(previous, trees))
    );
  }
  const release = commit();
  const bin = path.join(directory, "bin");
  fs.mkdirSync(bin);
  // the first provider read after the gate proves admission without any mutation
  fs.writeFileSync(
    path.join(bin, "aws"),
    '#!/bin/bash\ntouch "$DEPLOY_DIR/admitted"\nexit 99\n',
    { mode: 0o700 }
  );
  fs.writeFileSync(
    path.join(bin, "curl"),
    '#!/bin/bash\nprintf \'<meta name="ferry-fyi-release" content="%s">\\n\' "$FIXTURE_PREVIOUS"\n',
    { mode: 0o700 }
  );
  const deployDirectory = path.join(directory, "deploy");
  spawnSync(
    "bash",
    [path.resolve("scripts/deploy-rust-production.sh"), "prepare"],
    {
      cwd: repository,
      encoding: "utf8",
      env: {
        ...process.env,
        BASH_ENV: "/dev/null",
        BASE_URL: "https://ferry.fyi",
        DEPLOY_DIR: deployDirectory,
        ECS_CLUSTER: "fixture",
        FIXTURE_PREVIOUS: previous,
        GITHUB_REF: "refs/heads/production",
        GITHUB_RUN_ID: "fixture",
        GITHUB_RUN_ATTEMPT: "1",
        GITHUB_SHA: release,
        MIGRATION_IMAGE: image,
        PATH: bin + path.delimiter + process.env.PATH,
        WEB_IMAGE: image,
        WEB_SERVICE: "fixture",
        WEB_TASK_DEFINITION_FAMILY: "fixture",
      },
    }
  );
  return fs.existsSync(path.join(deployDirectory, "admitted"));
};

describe("Rust production compatibility gate", () => {
  // routine releases pass without any receipt
  it("admits releases without schema or detector changes", () => {
    expect(prepareFixture(false)).toBe(true);
  });

  // unreviewed schema changes never reach a provider call
  it("refuses schema changes without a receipt", () => {
    expect(prepareFixture(true)).toBe(false);
  });

  // a receipt admits only its exact serving release and trees
  it("admits only the exact reviewed change set", () => {
    const review = "docs-review.md";
    expect(
      prepareFixture(true, (previousRelease, trees) => ({
        previousRelease,
        review,
        trees,
      }))
    ).toBe(true);
    expect(
      prepareFixture(true, (_previous, trees) => ({
        previousRelease: "c".repeat(40),
        review,
        trees,
      }))
    ).toBe(false);
    expect(
      prepareFixture(true, (previousRelease, trees) => ({
        previousRelease,
        review,
        trees: { ...trees, "server/migrations": "d".repeat(40) },
      }))
    ).toBe(false);
    expect(
      prepareFixture(true, (previousRelease, trees) => ({
        previousRelease,
        review: "missing-review.md",
        trees,
      }))
    ).toBe(false);
  });
});
