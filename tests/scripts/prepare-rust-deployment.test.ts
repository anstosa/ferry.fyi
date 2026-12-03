import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { afterEach, describe, expect, test } from "vitest";

import {
  OUTPUT_FILENAMES,
  prepareRustDeployment,
} from "../../scripts/prepare-rust-deployment.mjs";

const repositoryRoot = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const temporaryRoots: string[] = [];
const ecrRepository =
  "333401878534.dkr.ecr.us-west-2.amazonaws.com/ferry-fyi-prod";
const otherEcrRepository = "333401878534.dkr.ecr.us-west-2.amazonaws.com/other";
const servingTaskDefinitionArn =
  "arn:aws:ecs:us-west-2:333401878534:task-definition/ferry-fyi-prod-web-rust-active:7";
const databaseSecretReference =
  "arn:aws:secretsmanager:us-west-2:333401878534:secret:production/database";
const firebaseShim = [
  "export FIREBASE_SERVICE_ACCOUNT=\"$(/usr/local/bin/node -e 'process.stdout.write(process.env.FIREBASE_SERVICE_ACCOUNT)')\";",
  "exec /app/bin/ferry-server --serve-production-environment-scheduler",
].join("\n");

// create one immutable ECR fixture image
const image = (digit: string): string =>
  `${ecrRepository}@sha256:${digit.repeat(64)}`;

// build one completed production service fixture
const serviceFixture = () => ({
  failures: [],
  services: [
    {
      clusterArn: "arn:aws:ecs:us-west-2:333401878534:cluster/ferry-fyi-prod",
      deploymentConfiguration: {
        deploymentCircuitBreaker: { enable: true, rollback: false },
        maximumPercent: 100,
        minimumHealthyPercent: 0,
      },
      deployments: [
        {
          desiredCount: 1,
          pendingCount: 0,
          rolloutState: "COMPLETED",
          runningCount: 1,
          status: "PRIMARY",
          taskDefinition: servingTaskDefinitionArn,
        },
      ],
      desiredCount: 1,
      launchType: "FARGATE",
      pendingCount: 0,
      runningCount: 1,
      schedulingStrategy: "REPLICA",
      serviceArn:
        "arn:aws:ecs:us-west-2:333401878534:service/ferry-fyi-prod/web",
      serviceName: "web",
      status: "ACTIVE",
      taskDefinition: servingTaskDefinitionArn,
    },
  ],
});

// build one acknowledged Rust task fixture
const taskFixture = () => ({
  tags: [{ key: "application", value: "ferry-fyi" }],
  taskDefinition: {
    compatibilities: ["EC2", "FARGATE"],
    containerDefinitions: [
      {
        command: ["/bin/sh", "-ec", firebaseShim],
        environment: [
          { name: "PORT", value: "4040" },
          { name: "NODE_ENV", value: "production" },
          { name: "RUN_SCHEDULER", value: "false" },
          { name: "PROCESS_ROLE", value: "web" },
          {
            name: "FERRY_RUST_SCHEDULER_LANE",
            value: "covered-jobs-v9",
          },
          {
            name: "FERRY_RUST_SCHEDULER_QUARANTINE",
            value: "acknowledged",
          },
        ],
        essential: true,
        healthCheck: {
          command: [
            "CMD",
            "/app/bin/ferry-server",
            "--probe-ready",
            "127.0.0.1:4040",
          ],
          interval: 10,
          retries: 6,
          startPeriod: 60,
          timeout: 5,
        },
        image: image("a"),
        logConfiguration: {
          logDriver: "awslogs",
          options: {
            "awslogs-group": "/ecs/ferry-fyi-prod-web",
            "awslogs-region": "us-west-2",
            "awslogs-stream-prefix": "ecs",
          },
        },
        name: "web",
        portMappings: [
          { containerPort: 4040, hostPort: 4040, protocol: "tcp" },
        ],
        secrets: [
          { name: "DATABASE_URL", valueFrom: databaseSecretReference },
          {
            name: "FIREBASE_SERVICE_ACCOUNT",
            valueFrom:
              "arn:aws:secretsmanager:us-west-2:333401878534:secret:production/firebase",
          },
        ],
        stopTimeout: 30,
      },
      {
        command: ["tunnel", "--no-autoupdate", "run"],
        dependsOn: [{ condition: "HEALTHY", containerName: "web" }],
        essential: true,
        image: "cloudflare/cloudflared:2026.11.1",
        name: "cloudflared",
        secrets: [
          {
            name: "TUNNEL_TOKEN",
            valueFrom:
              "arn:aws:secretsmanager:us-west-2:333401878534:secret:production/tunnel",
          },
        ],
      },
    ],
    cpu: "1024",
    enableFaultInjection: false,
    ephemeralStorage: { sizeInGiB: 30 },
    executionRoleArn:
      "arn:aws:iam::333401878534:role/ferry-fyi-prod-ecs-execution",
    family: "ferry-fyi-prod-web-rust-active",
    memory: "2048",
    networkMode: "awsvpc",
    registeredAt: "2026-12-02T23:00:00Z",
    registeredBy: "arn:aws:iam::333401878534:role/operator",
    requiresAttributes: [{ name: "ecs.capability.logging-driver.awslogs" }],
    requiresCompatibilities: ["FARGATE"],
    revision: 7,
    runtimePlatform: {
      cpuArchitecture: "ARM64",
      operatingSystemFamily: "LINUX",
    },
    status: "ACTIVE",
    taskDefinitionArn: servingTaskDefinitionArn,
    taskRoleArn: "arn:aws:iam::333401878534:role/ferry-fyi-prod-web",
    volumes: [],
  },
});

// prepare one valid fixture result
const prepareFixture = () =>
  prepareRustDeployment({
    family: "ferry-fyi-prod-web",
    migrationImage: image("c"),
    preparedAt: "2026-12-03T01:00:00.000Z",
    serviceDocument: serviceFixture(),
    taskDocument: taskFixture(),
    webImage: image("b"),
  });

// remove every disposable CLI directory
afterEach(() => {
  // clean only test-owned temporary directories
  for (const root of temporaryRoots.splice(0)) {
    rmSync(root, { force: true, recursive: true });
  }
});

describe("Rust production deployment preparation", () => {
  // clone the serving task while replacing only its stable family and image
  test("builds a registerable web task from the exact serving task", () => {
    const taskDocument = taskFixture();
    const prepared = prepareRustDeployment({
      family: "ferry-fyi-prod-web",
      migrationImage: image("c"),
      preparedAt: "2026-12-03T01:00:00.000Z",
      serviceDocument: serviceFixture(),
      taskDocument,
      webImage: image("b"),
    });
    const sourceWeb = taskDocument.taskDefinition.containerDefinitions[0];
    const targetWeb = prepared.webTask.containerDefinitions[0];

    expect(prepared.webTask.family).toBe("ferry-fyi-prod-web");
    expect(targetWeb.image).toBe(image("b"));
    expect(targetWeb.command).toEqual(sourceWeb.command);
    expect(targetWeb.environment).toEqual(sourceWeb.environment);
    expect(targetWeb.secrets).toEqual(sourceWeb.secrets);
    expect(prepared.webTask.containerDefinitions[1]).toEqual(
      taskDocument.taskDefinition.containerDefinitions[1]
    );
    expect(prepared.webTask.tags).toEqual(taskDocument.tags);
    expect(prepared.webTask).not.toHaveProperty("taskDefinitionArn");
    expect(prepared.webTask).not.toHaveProperty("revision");
    expect(prepared.webTask).not.toHaveProperty("status");
    expect(prepared.webTask).not.toHaveProperty("compatibilities");
    expect(prepared.webTask).not.toHaveProperty("registeredAt");
  });

  // isolate migrations from the web runtime and task role
  test("builds a dedicated minimal one-shot migration task", () => {
    const prepared = prepareFixture();
    const migration = prepared.migrationTask.containerDefinitions[0];

    expect(prepared.migrationTask.family).toBe("ferry-fyi-prod-web-migration");
    expect(prepared.migrationTask.runtimePlatform).toEqual({
      cpuArchitecture: "ARM64",
      operatingSystemFamily: "LINUX",
    });
    expect(prepared.migrationTask.requiresCompatibilities).toEqual(["FARGATE"]);
    expect(prepared.migrationTask).not.toHaveProperty("taskRoleArn");
    expect(prepared.migrationTask).not.toHaveProperty("volumes");
    expect(prepared.migrationTask.containerDefinitions).toHaveLength(1);
    expect(migration).toEqual({
      environment: [
        { name: "NODE_ENV", value: "production" },
        { name: "PGSSLMODE", value: "require" },
      ],
      essential: true,
      image: image("c"),
      logConfiguration:
        taskFixture().taskDefinition.containerDefinitions[0].logConfiguration,
      name: "migration",
      secrets: [{ name: "DATABASE_URL", valueFrom: databaseSecretReference }],
    });
    expect(migration).not.toHaveProperty("command");
    expect(migration).not.toHaveProperty("healthCheck");
    expect(migration).not.toHaveProperty("portMappings");
    expect(migration).not.toHaveProperty("dependsOn");
  });

  // reject a legacy Node server command even with a native-looking image
  test("rejects a legacy task", () => {
    const taskDocument = taskFixture();
    taskDocument.taskDefinition.containerDefinitions[0].command = [
      "node",
      "dist/server.js",
    ];

    expect(() =>
      prepareRustDeployment({
        family: "ferry-fyi-prod-web",
        migrationImage: image("c"),
        preparedAt: "2026-12-03T01:00:00.000Z",
        serviceDocument: serviceFixture(),
        taskDocument,
        webImage: image("b"),
      })
    ).toThrow("approved native scheduler command");
  });

  // reject both concurrent deployments and rolling overlap settings
  test("rejects overlapping service configuration", () => {
    const concurrentService = serviceFixture();
    concurrentService.services[0].deployments.push({
      desiredCount: 1,
      pendingCount: 1,
      rolloutState: "IN_PROGRESS",
      runningCount: 0,
      status: "ACTIVE",
      taskDefinition:
        "arn:aws:ecs:us-west-2:333401878534:task-definition/other:1",
    });
    const rollingService = serviceFixture();
    rollingService.services[0].deploymentConfiguration.maximumPercent = 200;

    expect(() =>
      prepareRustDeployment({
        family: "ferry-fyi-prod-web",
        migrationImage: image("c"),
        preparedAt: "2026-12-03T01:00:00.000Z",
        serviceDocument: concurrentService,
        taskDocument: taskFixture(),
        webImage: image("b"),
      })
    ).toThrow("exactly one non-overlapping deployment");
    expect(() =>
      prepareRustDeployment({
        family: "ferry-fyi-prod-web",
        migrationImage: image("c"),
        preparedAt: "2026-12-03T01:00:00.000Z",
        serviceDocument: rollingService,
        taskDocument: taskFixture(),
        webImage: image("b"),
      })
    ).toThrow("approved 100/0 deployment configuration");
  });

  // reject missing readiness, tunnel ordering, and scheduler acknowledgement
  test("rejects missing readiness, tunnel, or acknowledgement", () => {
    const noReadiness = taskFixture();
    delete noReadiness.taskDefinition.containerDefinitions[0].healthCheck;
    const noTunnel = taskFixture();
    noTunnel.taskDefinition.containerDefinitions.pop();
    const noAcknowledgement = taskFixture();
    const acknowledgedEnvironment =
      noAcknowledgement.taskDefinition.containerDefinitions[0].environment;
    noAcknowledgement.taskDefinition.containerDefinitions[0].environment =
      acknowledgedEnvironment.filter(
        // remove only the quarantine acknowledgement
        ({ name }) => name !== "FERRY_RUST_SCHEDULER_QUARANTINE"
      );

    expect(() =>
      prepareRustDeployment({
        family: "ferry-fyi-prod-web",
        migrationImage: image("c"),
        preparedAt: "2026-12-03T01:00:00.000Z",
        serviceDocument: serviceFixture(),
        taskDocument: noReadiness,
        webImage: image("b"),
      })
    ).toThrow("native readiness check");
    expect(() =>
      prepareRustDeployment({
        family: "ferry-fyi-prod-web",
        migrationImage: image("c"),
        preparedAt: "2026-12-03T01:00:00.000Z",
        serviceDocument: serviceFixture(),
        taskDocument: noTunnel,
        webImage: image("b"),
      })
    ).toThrow("exactly web and cloudflared");
    expect(() =>
      prepareRustDeployment({
        family: "ferry-fyi-prod-web",
        migrationImage: image("c"),
        preparedAt: "2026-12-03T01:00:00.000Z",
        serviceDocument: serviceFixture(),
        taskDocument: noAcknowledgement,
        webImage: image("b"),
      })
    ).toThrow("FERRY_RUST_SCHEDULER_QUARANTINE");
  });

  // reject mutable, malformed, and cross-repository images
  test("rejects invalid image references", () => {
    const mutableSource = taskFixture();
    mutableSource.taskDefinition.containerDefinitions[0].image = `${ecrRepository}:latest`;
    const invalidInputs = [
      {
        migrationImage: image("c"),
        taskDocument: mutableSource,
        webImage: image("b"),
      },
      {
        migrationImage: image("c"),
        taskDocument: taskFixture(),
        webImage: `${ecrRepository}:production`,
      },
      {
        migrationImage: `${otherEcrRepository}@sha256:${"d".repeat(64)}`,
        taskDocument: taskFixture(),
        webImage: image("b"),
      },
    ];

    // exercise each unsafe image boundary
    for (const invalid of invalidInputs) {
      expect(() =>
        prepareRustDeployment({
          family: "ferry-fyi-prod-web",
          migrationImage: invalid.migrationImage,
          preparedAt: "2026-12-03T01:00:00.000Z",
          serviceDocument: serviceFixture(),
          taskDocument: invalid.taskDocument,
          webImage: invalid.webImage,
        })
      ).toThrow(/digest-pinned ECR image|same ECR repository/u);
    }
  });

  // write only the three named workflow artifacts with redacted evidence
  test("CLI writes exact output filenames without sensitive recovery data", () => {
    const root = mkdtempSync(path.join(tmpdir(), "prepare-rust-deployment-"));
    temporaryRoots.push(root);
    const servicePath = path.join(root, "service.json");
    const taskPath = path.join(root, "task.json");
    const outputDir = path.join(root, "output");
    writeFileSync(servicePath, JSON.stringify(serviceFixture()));
    writeFileSync(taskPath, JSON.stringify(taskFixture()));

    const stdout = execFileSync(
      process.execPath,
      [
        "scripts/prepare-rust-deployment.mjs",
        "--service",
        servicePath,
        "--task",
        taskPath,
        "--web-image",
        image("b"),
        "--migration-image",
        image("c"),
        "--family",
        "ferry-fyi-prod-web",
        "--output-dir",
        outputDir,
      ],
      { cwd: repositoryRoot, encoding: "utf8" }
    );
    const outputs = JSON.parse(stdout);
    const recovery = readFileSync(
      path.join(outputDir, OUTPUT_FILENAMES.recovery),
      "utf8"
    );

    expect(path.basename(outputs.webTask)).toBe("web-task.json");
    expect(path.basename(outputs.migrationTask)).toBe("migration-task.json");
    expect(path.basename(outputs.recovery)).toBe("recovery.json");
    expect(JSON.parse(recovery).targetMigrationFamily).toBe(
      "ferry-fyi-prod-web-migration"
    );
    expect(recovery).not.toContain(databaseSecretReference);
    expect(recovery).not.toContain("FIREBASE_SERVICE_ACCOUNT");
    expect(recovery).not.toContain("RUN_SCHEDULER");
    expect(recovery).not.toContain(firebaseShim);
  });
});
