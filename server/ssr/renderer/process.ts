import path from "node:path";

import { BACKEND_OPERATIONS_MANIFEST_VERSION } from "shared/contracts/backendOperations";

import { runSsrRendererProcess } from "./rendererProcess";

/** Loads exactly one explicit renderer artifact and owns process stdio. */
const main = async (): Promise<void> => {
  const [
    rendererPath,
    buildIdentity,
    operationManifestVersion,
    ...extraArguments
  ] = process.argv.slice(2);
  // the supervisor must supply one immutable artifact and both expected identities
  if (
    !rendererPath ||
    !buildIdentity ||
    operationManifestVersion !== BACKEND_OPERATIONS_MANIFEST_VERSION ||
    extraArguments.length !== 0 ||
    !path.isAbsolute(rendererPath)
  ) {
    throw new Error("Invalid SSR renderer artifact path or startup identities");
  }
  const renderer = (await import(rendererPath)) as unknown;
  await runSsrRendererProcess({
    buildIdentity,
    input: process.stdin,
    operationManifestVersion,
    output: process.stdout,
    renderer: renderer as never,
  });
};

// keep stdout protocol-only and expose no exception or request detail on stderr
main().catch(() => {
  process.stderr.write("SSR renderer process failed\n");
  process.exitCode = 1;
});
