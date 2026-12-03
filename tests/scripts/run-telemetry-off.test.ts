import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { afterEach, describe, expect, it } from "vitest";

import { clientBuildEnvDefines } from "../../client/vite.shared";
import {
  createTelemetryOffEnvironment,
  TELEMETRY_ENV_KEYS,
} from "../../scripts/run-telemetry-off.mjs";

const repoRoot = path.resolve(__dirname, "../..");
const runner = path.join(repoRoot, "scripts/run-telemetry-off.mjs");
const androidHelper = path.join(repoRoot, "scripts/with-android-env.sh");
const temporaryDirectories: string[] = [];
const telemetrySentinels = {
  ...Object.fromEntries(
    TELEMETRY_ENV_KEYS.map((key) => [key, `sentinel-${key}`])
  ),
  SENTRY_DSN: "https://public@example.ingest.sentry.test/123",
};
const printTelemetryState = `process.stdout.write(JSON.stringify(Object.fromEntries(${JSON.stringify(
  TELEMETRY_ENV_KEYS
)}.map((key) => [key, process.env[key]]))))`;

// remove every disposable environment fixture after its test
afterEach(() => {
  // remove each fixture without touching repository environment files
  for (const directory of temporaryDirectories.splice(0)) {
    fs.rmSync(directory, { force: true, recursive: true });
  }
});

/** Run the command-line wrapper and parse its environment-only test output. */
const runEnvironmentProbe = (
  command: string,
  arguments_: string[],
  options: Parameters<typeof spawnSync>[2] = {}
): Record<string, string> => {
  const result = spawnSync(command, arguments_, {
    cwd: repoRoot,
    encoding: "utf8",
    env: { ...process.env, ...telemetrySentinels },
    ...options,
  });
  expect(result.status, result.stderr).toBe(0);
  return JSON.parse(result.stdout) as Record<string, string>;
};

describe("telemetry-off command runner", () => {
  // override inherited runtime and upload values with exact empty strings
  it("disables every telemetry value in its child process", () => {
    const environment = runEnvironmentProbe(process.execPath, [
      runner,
      "--",
      process.execPath,
      "-e",
      printTelemetryState,
    ]);

    expect(environment).toEqual(
      Object.fromEntries(TELEMETRY_ENV_KEYS.map((key) => [key, ""]))
    );
  });

  // prove a helper-loaded env file cannot override the inner runner
  it("wins after the Android helper loads a disposable env file", () => {
    const directory = fs.mkdtempSync(
      path.join(os.tmpdir(), "ferry-telemetry-off-")
    );
    temporaryDirectories.push(directory);
    fs.writeFileSync(
      path.join(directory, ".envrc"),
      `${TELEMETRY_ENV_KEYS.map((key) => `export ${key}=helper-${key}`).join(
        "\n"
      )}\n`
    );

    const environment = runEnvironmentProbe(
      androidHelper,
      [
        process.execPath,
        runner,
        "--",
        process.execPath,
        "-e",
        printTelemetryState,
      ],
      { cwd: directory }
    );

    expect(environment).toEqual(
      Object.fromEntries(TELEMETRY_ENV_KEYS.map((key) => [key, ""]))
    );
  });

  // keep explicit empty values when a descendant loads a dotenv file
  it("wins over a disposable dotenv file loaded by the child", () => {
    const directory = fs.mkdtempSync(
      path.join(os.tmpdir(), "ferry-telemetry-dotenv-")
    );
    temporaryDirectories.push(directory);
    const dotenv = path.join(directory, ".env");
    fs.writeFileSync(
      dotenv,
      `${TELEMETRY_ENV_KEYS.map((key) => `${key}=dotenv-${key}`).join("\n")}\n`
    );

    const environment = runEnvironmentProbe(process.execPath, [
      runner,
      "--",
      process.execPath,
      `--env-file=${dotenv}`,
      "-e",
      printTelemetryState,
    ]);

    expect(environment).toEqual(
      Object.fromEntries(TELEMETRY_ENV_KEYS.map((key) => [key, ""]))
    );
  });

  // keep browser build definitions aligned with the runner contract
  it("compiles empty browser telemetry values from the sanitized environment", () => {
    const originalValues = Object.fromEntries(
      TELEMETRY_ENV_KEYS.map((key) => [key, process.env[key]])
    );
    const sanitized = createTelemetryOffEnvironment({
      ...process.env,
      ...telemetrySentinels,
    });
    expect(sanitized.TELEMETRY_GUARD_SENTRY_HOST).toBe(
      "example.ingest.sentry.test"
    );
    try {
      // apply the same exact values a runner child receives
      for (const key of TELEMETRY_ENV_KEYS) {
        process.env[key] = sanitized[key];
      }
      const defines = clientBuildEnvDefines();
      expect(defines["process.env.SENTRY_DSN"]).toBe('""');
      expect(defines["process.env.GOOGLE_ANALYTICS"]).toBe('""');
      expect(defines["process.env.GTM_CONTAINER_ID"]).toBe('""');
    } finally {
      // restore the test runner environment exactly
      for (const key of TELEMETRY_ENV_KEYS) {
        const value = originalValues[key];
        // restore absent values without converting them to the string undefined
        if (value === undefined) {
          delete process.env[key];
        } else {
          process.env[key] = value;
        }
      }
    }
  });

  // reject ambiguous invocations instead of accidentally running a flag as a command
  it("requires an explicit command separator", () => {
    const result = spawnSync(process.execPath, [runner, process.execPath], {
      cwd: repoRoot,
      encoding: "utf8",
    });

    expect(result.status).toBe(1);
    expect(result.stderr).toContain("Usage:");
  });

  // preserve a failed command's exit status
  it("propagates a nonzero child exit", () => {
    const result = spawnSync(process.execPath, [
      runner,
      "--",
      process.execPath,
      "-e",
      "process.exit(23)",
    ]);
    expect(result.status).toBe(23);
  });

  // preserve signal termination instead of reporting success
  it("propagates a child termination signal", () => {
    const result = spawnSync(process.execPath, [
      runner,
      "--",
      process.execPath,
      "-e",
      "process.kill(process.pid, 'SIGTERM')",
    ]);
    expect(result.signal).toBe("SIGTERM");
    expect(result.status).toBeNull();
  });
});
