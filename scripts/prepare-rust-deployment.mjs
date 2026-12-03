#!/usr/bin/env node

import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { pathToFileURL } from "node:url";

export const OUTPUT_FILENAMES = Object.freeze({
  migrationTask: "migration-task.json",
  recovery: "recovery.json",
  webTask: "web-task.json",
});

const REGISTER_TASK_DEFINITION_FIELDS = Object.freeze([
  "containerDefinitions",
  "cpu",
  "enableFaultInjection",
  "ephemeralStorage",
  "executionRoleArn",
  "family",
  "inferenceAccelerators",
  "ipcMode",
  "memory",
  "networkMode",
  "pidMode",
  "placementConstraints",
  "proxyConfiguration",
  "requiresCompatibilities",
  "runtimePlatform",
  "tags",
  "taskRoleArn",
  "volumes",
]);

const EXPECTED_HEALTH_CHECK = Object.freeze({
  command: Object.freeze([
    "CMD",
    "/app/bin/ferry-server",
    "--probe-ready",
    "127.0.0.1:4040",
  ]),
  interval: 10,
  retries: 6,
  startPeriod: 60,
  timeout: 5,
});

const DIRECT_SCHEDULER_COMMAND = Object.freeze([
  "/app/bin/ferry-server",
  "--serve-production-environment-scheduler",
]);

const SCHEDULER_EXEC =
  "exec /app/bin/ferry-server --serve-production-environment-scheduler";

const REQUIRED_WEB_ENVIRONMENT = Object.freeze({
  FERRY_RUST_SCHEDULER_LANE: "covered-jobs-v9",
  FERRY_RUST_SCHEDULER_QUARANTINE: "acknowledged",
  PROCESS_ROLE: "web",
  RUN_SCHEDULER: "false",
});

// stop on the first unsafe input without echoing it
function invariant(condition, message) {
  // reject every unmet deployment invariant
  if (!condition) {
    throw new Error(message);
  }
}

// identify plain JSON objects
function isRecord(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

// clone JSON-shaped AWS data without retaining references
function clone(value) {
  return globalThis.structuredClone(value);
}

// compare small exact string arrays
function arraysEqual(left, right) {
  return (
    Array.isArray(left) &&
    left.length === right.length &&
    left.every((value, index) => value === right[index])
  );
}

// extract one successful describe-services result
function readService(serviceDocument) {
  invariant(isRecord(serviceDocument), "service input must be a JSON object");
  invariant(
    Array.isArray(serviceDocument.failures) &&
      serviceDocument.failures.length === 0,
    "service input must contain no ECS failures"
  );
  invariant(
    Array.isArray(serviceDocument.services) &&
      serviceDocument.services.length === 1,
    "service input must contain exactly one ECS service"
  );
  invariant(
    isRecord(serviceDocument.services[0]),
    "service input must contain one valid ECS service"
  );
  return serviceDocument.services[0];
}

// extract one active describe-task-definition result
function readTaskDefinition(taskDocument) {
  invariant(isRecord(taskDocument), "task input must be a JSON object");
  invariant(
    isRecord(taskDocument.taskDefinition),
    "task input must contain one ECS task definition"
  );
  return taskDocument.taskDefinition;
}

// parse and constrain an immutable private ECR image reference
function readEcrImage(image, label) {
  invariant(typeof image === "string", `${label} must be a string`);
  const match = image.match(
    /^(\d{12}\.dkr\.ecr\.[a-z0-9-]+\.amazonaws\.com\/[a-z0-9][a-z0-9._/-]*)@(sha256:[a-f0-9]{64})$/u
  );
  invariant(match !== null, `${label} must be a digest-pinned ECR image`);
  return { digest: match[2], image, repository: match[1] };
}

// require a stable ECS family name
function validateFamily(family) {
  invariant(
    typeof family === "string" && /^[A-Za-z0-9_-]{1,255}$/u.test(family),
    "family must be a valid stable ECS task family"
  );
}

// validate the non-overlapping production service state
function validateService(service, taskDefinitionArn) {
  invariant(service.status === "ACTIVE", "ECS service must be ACTIVE");
  invariant(
    service.schedulingStrategy === "REPLICA",
    "ECS service must use the REPLICA scheduling strategy"
  );
  invariant(service.launchType === "FARGATE", "ECS service must use Fargate");
  invariant(
    service.taskDefinition === taskDefinitionArn,
    "ECS service must serve the supplied task definition ARN"
  );
  invariant(
    service.desiredCount === 1 &&
      service.runningCount === 1 &&
      service.pendingCount === 0,
    "ECS service must have one desired and running task with none pending"
  );
  invariant(
    Array.isArray(service.deployments) && service.deployments.length === 1,
    "ECS service must have exactly one non-overlapping deployment"
  );
  const deployment = service.deployments[0];
  invariant(
    isRecord(deployment) &&
      deployment.status === "PRIMARY" &&
      deployment.rolloutState === "COMPLETED",
    "ECS service deployment must be the completed PRIMARY deployment"
  );
  invariant(
    deployment.taskDefinition === taskDefinitionArn,
    "PRIMARY deployment must serve the supplied task definition ARN"
  );
  invariant(
    deployment.desiredCount === 1 &&
      deployment.runningCount === 1 &&
      deployment.pendingCount === 0,
    "PRIMARY deployment must have one desired and running task with none pending"
  );
  const configuration = service.deploymentConfiguration;
  invariant(
    isRecord(configuration) &&
      configuration.maximumPercent === 100 &&
      configuration.minimumHealthyPercent === 0,
    "ECS service must use the approved 100/0 deployment configuration"
  );
  const circuitBreaker = configuration.deploymentCircuitBreaker;
  invariant(
    isRecord(circuitBreaker) &&
      circuitBreaker.enable === true &&
      circuitBreaker.rollback === false,
    "ECS deployment circuit breaker must be enabled with rollback disabled"
  );
}

// validate one ARM64 Linux Fargate task
function validateTaskPlatform(taskDefinition) {
  invariant(
    taskDefinition.status === "ACTIVE",
    "source task definition must be ACTIVE"
  );
  invariant(
    typeof taskDefinition.taskDefinitionArn === "string" &&
      taskDefinition.taskDefinitionArn.length > 0,
    "source task definition must have an ARN"
  );
  invariant(
    taskDefinition.networkMode === "awsvpc",
    "source task definition must use awsvpc networking"
  );
  invariant(
    arraysEqual(taskDefinition.requiresCompatibilities, ["FARGATE"]),
    "source task definition must require only Fargate"
  );
  invariant(
    isRecord(taskDefinition.runtimePlatform) &&
      taskDefinition.runtimePlatform.cpuArchitecture === "ARM64" &&
      taskDefinition.runtimePlatform.operatingSystemFamily === "LINUX",
    "source task definition must target ARM64 Linux"
  );
  invariant(
    typeof taskDefinition.cpu === "string" &&
      typeof taskDefinition.memory === "string",
    "source task definition must declare Fargate CPU and memory"
  );
  invariant(
    typeof taskDefinition.executionRoleArn === "string" &&
      taskDefinition.executionRoleArn.length > 0,
    "source task definition must have an execution role"
  );
}

// map unique ECS name-value entries
function readNamedValues(values, label) {
  invariant(Array.isArray(values), `${label} must be an array`);
  const result = new Map();
  // validate every named ECS value once
  for (const entry of values) {
    invariant(
      isRecord(entry) &&
        typeof entry.name === "string" &&
        typeof entry.value === "string",
      `${label} must contain only string name-value entries`
    );
    invariant(!result.has(entry.name), `${label} names must be unique`);
    result.set(entry.name, entry.value);
  }
  return result;
}

// map unique ECS secret entries without exposing references
function readSecrets(secrets) {
  invariant(Array.isArray(secrets), "web secrets must be an array");
  const result = new Map();
  // validate every secret reference once
  for (const secret of secrets) {
    invariant(
      isRecord(secret) &&
        typeof secret.name === "string" &&
        typeof secret.valueFrom === "string" &&
        secret.valueFrom.length > 0,
      "web secrets must contain valid name and reference entries"
    );
    invariant(!result.has(secret.name), "web secret names must be unique");
    result.set(secret.name, secret);
  }
  return result;
}

// recognize only the direct scheduler or current Firebase compatibility shim
function validateSchedulerCommand(command) {
  // accept the native argv form
  if (arraysEqual(command, DIRECT_SCHEDULER_COMMAND)) {
    return "native-direct";
  }
  invariant(
    Array.isArray(command) &&
      command.length === 3 &&
      command[0] === "/bin/sh" &&
      command[1] === "-ec" &&
      typeof command[2] === "string",
    "web command must use the approved native scheduler command"
  );
  const script = command[2].trimEnd();
  invariant(
    script.endsWith(SCHEDULER_EXEC),
    "Firebase compatibility shim must end with the exact native scheduler exec"
  );
  const shim = script.slice(0, -SCHEDULER_EXEC.length);
  invariant(
    /FIREBASE_SERVICE_ACCOUNT/u.test(shim) &&
      /(?:^|[^A-Za-z0-9_])(?:\/usr\/local\/bin\/)?node(?:\s|$)/u.test(shim) &&
      /\bexport\b/u.test(shim),
    "web shell command must be the Firebase credential compatibility shim"
  );
  return "firebase-credential-shim";
}

// require the exact native readiness contract
function validateHealthCheck(healthCheck) {
  invariant(
    isRecord(healthCheck),
    "web must define the native readiness check"
  );
  invariant(
    arraysEqual(healthCheck.command, EXPECTED_HEALTH_CHECK.command) &&
      healthCheck.interval === EXPECTED_HEALTH_CHECK.interval &&
      healthCheck.timeout === EXPECTED_HEALTH_CHECK.timeout &&
      healthCheck.retries === EXPECTED_HEALTH_CHECK.retries &&
      healthCheck.startPeriod === EXPECTED_HEALTH_CHECK.startPeriod &&
      Object.keys(healthCheck).length ===
        Object.keys(EXPECTED_HEALTH_CHECK).length,
    "web must use the exact native readiness check"
  );
}

// validate the web and tunnel container boundary
function validateContainers(taskDefinition) {
  invariant(
    Array.isArray(taskDefinition.containerDefinitions) &&
      taskDefinition.containerDefinitions.length === 2,
    "source task definition must contain exactly web and cloudflared"
  );
  const byName = new Map();
  // index each required container once
  for (const container of taskDefinition.containerDefinitions) {
    invariant(
      isRecord(container) && typeof container.name === "string",
      "source task definition contains an invalid container"
    );
    invariant(!byName.has(container.name), "container names must be unique");
    byName.set(container.name, container);
  }
  invariant(
    byName.size === 2 && byName.has("web") && byName.has("cloudflared"),
    "source task definition must contain exactly web and cloudflared"
  );
  const web = byName.get("web");
  const cloudflared = byName.get("cloudflared");
  invariant(
    web.essential === true && cloudflared.essential === true,
    "web and cloudflared must both be essential"
  );
  validateHealthCheck(web.healthCheck);
  invariant(
    Array.isArray(cloudflared.dependsOn) &&
      cloudflared.dependsOn.length === 1 &&
      cloudflared.dependsOn[0]?.containerName === "web" &&
      cloudflared.dependsOn[0]?.condition === "HEALTHY" &&
      Object.keys(cloudflared.dependsOn[0]).length === 2,
    "cloudflared must depend on web becoming HEALTHY"
  );
  const runtimeProfile = validateSchedulerCommand(web.command);
  const environment = readNamedValues(web.environment, "web environment");
  // enforce every scheduler ownership acknowledgement
  for (const [name, value] of Object.entries(REQUIRED_WEB_ENVIRONMENT)) {
    invariant(
      environment.get(name) === value,
      `web environment must contain the approved ${name} value`
    );
  }
  const secrets = readSecrets(web.secrets);
  invariant(
    secrets.has("DATABASE_URL"),
    "web must contain the DATABASE_URL secret reference"
  );
  invariant(
    isRecord(web.logConfiguration),
    "web must contain a log configuration"
  );
  return {
    cloudflared,
    databaseSecret: secrets.get("DATABASE_URL"),
    runtimeProfile,
    web,
  };
}

// project only register-task-definition request fields
function buildWebTask(taskDocument, taskDefinition, family, webImage) {
  const request = {};
  // preserve every supported current request field
  for (const field of REGISTER_TASK_DEFINITION_FIELDS) {
    // defer fields that must be replaced or sourced from the wrapper
    if (
      field === "family" ||
      field === "containerDefinitions" ||
      field === "tags"
    ) {
      continue;
    }
    // omit absent optional request fields
    if (Object.hasOwn(taskDefinition, field)) {
      request[field] = clone(taskDefinition[field]);
    }
  }
  request.family = family;
  request.containerDefinitions = clone(taskDefinition.containerDefinitions);
  const web = request.containerDefinitions.find(
    // locate the already validated web container
    (container) => container.name === "web"
  );
  web.image = webImage;
  // preserve task-definition tags when describe included them
  if (Object.hasOwn(taskDocument, "tags")) {
    invariant(Array.isArray(taskDocument.tags), "task tags must be an array");
    request.tags = clone(taskDocument.tags);
  }
  invariant(
    Object.keys(request).every((field) =>
      REGISTER_TASK_DEFINITION_FIELDS.includes(field)
    ),
    "web task contains a non-registerable field"
  );
  return request;
}

// build an isolated one-shot migration registration request
function buildMigrationTask(
  taskDefinition,
  migrationFamily,
  migrationImage,
  web,
  databaseSecret
) {
  const request = {
    containerDefinitions: [
      {
        environment: [
          { name: "NODE_ENV", value: "production" },
          { name: "PGSSLMODE", value: "require" },
        ],
        essential: true,
        image: migrationImage,
        logConfiguration: clone(web.logConfiguration),
        name: "migration",
        secrets: [clone(databaseSecret)],
      },
    ],
    cpu: taskDefinition.cpu,
    executionRoleArn: taskDefinition.executionRoleArn,
    family: migrationFamily,
    memory: taskDefinition.memory,
    networkMode: "awsvpc",
    requiresCompatibilities: ["FARGATE"],
    runtimePlatform: clone(taskDefinition.runtimePlatform),
  };
  // preserve configured Fargate scratch storage without copying mounts
  if (Object.hasOwn(taskDefinition, "ephemeralStorage")) {
    request.ephemeralStorage = clone(taskDefinition.ephemeralStorage);
  }
  return request;
}

// prepare deterministic registration requests and redacted recovery evidence
export function prepareRustDeployment({
  family,
  migrationImage,
  preparedAt,
  serviceDocument,
  taskDocument,
  webImage,
}) {
  validateFamily(family);
  invariant(
    typeof preparedAt === "string" && !Number.isNaN(Date.parse(preparedAt)),
    "preparedAt must be an ISO timestamp"
  );
  const service = readService(serviceDocument);
  const taskDefinition = readTaskDefinition(taskDocument);
  validateTaskPlatform(taskDefinition);
  validateService(service, taskDefinition.taskDefinitionArn);
  const { databaseSecret, runtimeProfile, web } =
    validateContainers(taskDefinition);
  const servingImage = readEcrImage(web.image, "serving web image");
  const targetWebImage = readEcrImage(webImage, "target web image");
  const targetMigrationImage = readEcrImage(
    migrationImage,
    "target migration image"
  );
  invariant(
    servingImage.repository === targetWebImage.repository &&
      servingImage.repository === targetMigrationImage.repository,
    "serving, web, and migration images must use the same ECR repository"
  );
  const migrationFamily = `${family}-migration`;
  validateFamily(migrationFamily);
  const webTask = buildWebTask(
    taskDocument,
    taskDefinition,
    family,
    targetWebImage.image
  );
  const migrationTask = buildMigrationTask(
    taskDefinition,
    migrationFamily,
    targetMigrationImage.image,
    web,
    databaseSecret
  );
  const recovery = {
    artifacts: clone(OUTPUT_FILENAMES),
    preparedAt,
    runtimeProfile,
    schemaVersion: 1,
    serviceArn: service.serviceArn,
    serviceName: service.serviceName,
    servingTaskDefinitionArn: taskDefinition.taskDefinitionArn,
    servingWebImage: servingImage.image,
    targetFamily: family,
    targetMigrationFamily: migrationFamily,
    targetMigrationImage: targetMigrationImage.image,
    targetWebImage: targetWebImage.image,
    validatedChecks: [
      "active-singleton-service",
      "completed-primary-deployment",
      "non-overlapping-100-0-deployment",
      "arm64-linux-fargate",
      "native-readiness-and-healthy-tunnel",
      "acknowledged-rust-scheduler",
      "digest-pinned-single-repository-images",
      "isolated-migration-task",
    ],
  };
  return { migrationTask, recovery, webTask };
}

// parse the fixed workflow command interface
export function parseArguments(argv) {
  const required = new Set([
    "--family",
    "--migration-image",
    "--output-dir",
    "--service",
    "--task",
    "--web-image",
  ]);
  const parsed = {};
  invariant(argv.length % 2 === 0, "arguments must be flag-value pairs");
  // consume every supported flag exactly once
  for (let index = 0; index < argv.length; index += 2) {
    const flag = argv[index];
    const value = argv[index + 1];
    invariant(required.has(flag), "unknown deployment preparation argument");
    invariant(
      !Object.hasOwn(parsed, flag),
      "deployment arguments must be unique"
    );
    invariant(
      typeof value === "string" && value.length > 0 && !value.startsWith("--"),
      "deployment arguments must have values"
    );
    parsed[flag] = value;
  }
  invariant(
    required.size === Object.keys(parsed).length,
    "all deployment preparation arguments are required"
  );
  return {
    family: parsed["--family"],
    migrationImage: parsed["--migration-image"],
    outputDir: parsed["--output-dir"],
    servicePath: parsed["--service"],
    taskPath: parsed["--task"],
    webImage: parsed["--web-image"],
  };
}

// read one JSON input without reflecting its contents
function readJson(filePath, label) {
  try {
    return JSON.parse(fs.readFileSync(filePath, "utf8"));
  } catch {
    throw new Error(`${label} must be readable valid JSON`);
  }
}

// write all prepared artifacts under the requested runner directory
function writeArtifacts(outputDir, prepared) {
  fs.mkdirSync(outputDir, { recursive: true, mode: 0o700 });
  const outputs = {
    migrationTask: path.join(outputDir, OUTPUT_FILENAMES.migrationTask),
    recovery: path.join(outputDir, OUTPUT_FILENAMES.recovery),
    webTask: path.join(outputDir, OUTPUT_FILENAMES.webTask),
  };
  const documents = {
    migrationTask: prepared.migrationTask,
    recovery: prepared.recovery,
    webTask: prepared.webTask,
  };
  // write only validated JSON documents with restricted permissions
  for (const name of Object.keys(outputs)) {
    fs.writeFileSync(
      outputs[name],
      `${JSON.stringify(documents[name], null, 2)}\n`,
      {
        mode: 0o600,
      }
    );
  }
  return outputs;
}

// execute the local file-to-file preparation command
export function main(argv = process.argv.slice(2)) {
  const options = parseArguments(argv);
  const prepared = prepareRustDeployment({
    family: options.family,
    migrationImage: options.migrationImage,
    preparedAt: new Date().toISOString(),
    serviceDocument: readJson(options.servicePath, "service input"),
    taskDocument: readJson(options.taskPath, "task input"),
    webImage: options.webImage,
  });
  const outputs = writeArtifacts(options.outputDir, prepared);
  process.stdout.write(
    `${JSON.stringify({
      migrationTask: outputs.migrationTask,
      recovery: outputs.recovery,
      webTask: outputs.webTask,
    })}\n`
  );
}

// run only for direct CLI invocation
if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href
) {
  try {
    main();
  } catch (error) {
    const message = error instanceof Error ? error.message : "unknown error";
    process.stderr.write(`prepare-rust-deployment: ${message}\n`);
    process.exitCode = 1;
  }
}
