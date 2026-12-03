#!/usr/bin/env node

import { spawn } from "node:child_process";
import process from "node:process";
import { fileURLToPath } from "node:url";

export const TELEMETRY_ENV_KEYS = Object.freeze([
  "SENTRY_DSN",
  "SENTRY_AUTH_TOKEN",
  "GOOGLE_ANALYTICS",
  "GTM_CONTAINER_ID",
]);

/** retain only the configured Sentry hostname for browser request guards */
const getSentryHostname = (dsn) => {
  // preserve only the hostname needed by the browser egress guard
  if (!dsn) {
    return "";
  }
  try {
    return new URL(dsn).hostname.toLowerCase();
  } catch {
    return "";
  }
};

/** Return a child environment with every telemetry and upload setting disabled. */
export const createTelemetryOffEnvironment = (environment = process.env) => {
  const childEnvironment = {
    ...environment,
    TELEMETRY_GUARD_SENTRY_HOST: getSentryHostname(environment.SENTRY_DSN),
  };
  // override values after callers or environment helpers load local configuration
  for (const key of TELEMETRY_ENV_KEYS) {
    childEnvironment[key] = "";
  }
  return childEnvironment;
};

/** Parse the separator-delimited child command without invoking a shell. */
export const parseTelemetryOffCommand = (arguments_) => {
  // require the separator so command flags cannot be mistaken for runner flags
  if (arguments_[0] !== "--" || arguments_.length < 2) {
    throw new Error(
      "Usage: node scripts/run-telemetry-off.mjs -- <command> [arguments...]"
    );
  }
  return {
    arguments: arguments_.slice(2),
    command: arguments_[1],
  };
};

/** Run one child command with inherited stdio and the telemetry-off environment. */
export const runTelemetryOff = async (
  arguments_,
  { environment = process.env, spawnCommand = spawn } = {}
) => {
  const { arguments: commandArguments, command } =
    parseTelemetryOffCommand(arguments_);
  const exit = await new Promise((resolve, reject) => {
    const child = spawnCommand(command, commandArguments, {
      env: createTelemetryOffEnvironment(environment),
      stdio: "inherit",
    });
    child.once("error", reject);
    child.once("exit", (code, signal) => resolve({ code, signal }));
  });
  // preserve signal termination for callers such as CI and Android helpers
  if (exit.signal) {
    process.kill(process.pid, exit.signal);
    return 1;
  }
  return exit.code ?? 1;
};

// execute only when invoked as the command-line runner
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = await runTelemetryOff(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(
      `${error instanceof Error ? error.message : String(error)}\n`
    );
    process.exitCode = 1;
  }
}
