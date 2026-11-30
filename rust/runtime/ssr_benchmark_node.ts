/** Current Node document runtime for a controlled fixed-page comparison. */

import { readFileSync } from "node:fs";
import https from "node:https";
import { createRequire } from "node:module";
import path from "node:path";

import express from "express";
import type { PublicSsrRendererArtifact } from "shared/contracts/ssrRenderer";

import { createStaticRouter } from "~/controllers/static";
import { SsrArtifacts } from "~/ssr/artifacts";
import { createSsrRuntime } from "~/ssr/composition";

const start = async (): Promise<void> => {
  const release = process.env.FERRY_BENCHMARK_RELEASE;
  const cert = process.env.FERRY_BENCHMARK_CERT;
  const key = process.env.FERRY_BENCHMARK_KEY;
  // Read only the explicitly built disposable release and disposable TLS key.
  if (!release || !cert || !key) {
    throw new Error("missing fixed-page benchmark configuration");
  }
  const clientDirectory = path.join(release, "client");
  const rendererPath = path.join(release, "ssr", "entry-server.mjs");
  const artifacts = new SsrArtifacts({ clientDirectory, rendererPath });
  // Node 24 loads the pure ESM file directly; register-esbuild stays on the server sources.
  const renderer = createRequire(__filename)(
    rendererPath
  ) as PublicSsrRendererArtifact;
  const documentRuntime = await createSsrRuntime({
    artifacts: {
      getRenderer: () => Promise.resolve(renderer),
      getTemplate: () => artifacts.getTemplate(),
    },
    telemetry: () => undefined,
  });
  const app = express();
  app.disable("x-powered-by");
  app.use(
    createStaticRouter(clientDirectory, {
      browserDependencies: { documentRuntime },
    })
  );
  const server = https.createServer(
    {
      cert: readFileSync(cert),
      key: readFileSync(key),
    },
    app
  );
  server.listen(0, "127.0.0.1", () => {
    const address = server.address();
    // Reject an unexpected listener rather than publishing a different address.
    if (typeof address !== "object" || address === null) {
      throw new Error("expected an IP listener");
    }
    process.stdout.write(`listening 127.0.0.1:${address.port}\n`);
  });
  // Retire the benchmark-only listener and all of its keep-alive clients.
  for (const signal of ["SIGINT", "SIGTERM"] as const) {
    process.once(signal, () => {
      server.closeAllConnections();
      server.close((error) => process.exit(error ? 1 : 0));
    });
  }
};

start().catch(() => {
  process.stderr.write("Node fixed SSR benchmark startup failed\n");
  process.exit(1);
});
