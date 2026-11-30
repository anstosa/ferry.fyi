import { readFile } from "node:fs/promises";
import path from "node:path";

import { Router } from "express";

import { createCameraDetectionDebuggerPageRouter } from "~/controllers/api/cameraDetectionDebugger";
import {
  createStaticPolicyRouter,
  createStaticRouter,
} from "~/controllers/static";
import { db, dbInit } from "~/lib/db";
import { getOpenaiCameraDiagnosticsService } from "~/lib/openaiCameraDiagnosticRuntime";
import {
  attachProcessSignalHandlers,
  createServerLifecycle,
} from "~/lib/serverLifecycle";
import { initializeWsfSeed } from "~/lib/wsf";
import { createSsrRuntime } from "~/ssr/composition";

import {
  createReadinessController,
  shouldRunScheduler,
} from "./lib/serverRuntime";
import {
  createApp,
  serverBackgroundRegistry,
  startScheduler,
  startWsfCacheRefreshJobs,
} from "./server";

const repoRoot = path.resolve(__dirname, "..");
const clientDirectory = path.join(repoRoot, "client");

/** Starts one Express/Vite development process for API, HTML, and assets. */
const startDevelopmentServer = async (): Promise<void> => {
  const { createServer: createViteServer } = await import("vite");
  const vite = await createViteServer({
    appType: "custom",
    configFile: path.join(clientDirectory, "vite.config.ts"),
    server: { middlewareMode: true },
  });
  const rawTemplate = await readFile(
    path.join(clientDirectory, "index.html"),
    "utf8"
  );
  const documentRuntime = async (absoluteUrl: string) => {
    const url = new URL(absoluteUrl);
    try {
      const runtime = await createSsrRuntime({
        artifacts: {
          getRenderer: () =>
            vite.ssrLoadModule("/entry-server.tsx") as Promise<never>,
          getTemplate: () =>
            vite.transformIndexHtml(
              `${url.pathname}${url.search}`,
              rawTemplate
            ),
        },
        config: { cacheEnabled: false, enabled: true },
      });
      return await runtime(absoluteUrl);
    } catch (error) {
      vite.ssrFixStacktrace(error as Error);
      throw error;
    }
  };

  await dbInit;
  initializeWsfSeed();
  const diagnostics = await getOpenaiCameraDiagnosticsService();
  // an unavailable optional local root must not take down development
  await diagnostics.initialize().catch(() => undefined);
  const readiness = createReadinessController({
    probe: async () => await db.query("SELECT 1"),
  });
  readiness.markInitialized();
  // compose development routes
  const publicRouter = Router();
  publicRouter.use(
    createStaticPolicyRouter(clientDirectory, {
      llmsPath: path.join(clientDirectory, "static", "llms.txt"),
    })
  );
  publicRouter.use(
    "/dev/camera-detection",
    createCameraDetectionDebuggerPageRouter()
  );
  const app = createApp({
    publicMiddleware: publicRouter,
    readiness,
    staticHandler: createStaticRouter(clientDirectory, {
      browserDependencies: { documentRuntime },
      llmsPath: path.join(clientDirectory, "static", "llms.txt"),
      serveStaticAssets: false,
    }),
    webMiddleware: vite.middlewares,
  });
  const port = Number(process.env.PORT ?? 4040);
  const server = app.listen(port, () => {
    // eslint-disable-next-line no-console
    console.info(`Development server started on port ${port}`);
  });
  attachProcessSignalHandlers(
    createServerLifecycle({
      background: serverBackgroundRegistry,
      closeDatabase: async () => await db.close(),
      closeDevelopmentServer: async () => {
        // release private ownership only after tracked diagnostic work settles
        await diagnostics.close();
        await vite.close();
      },
      exit: (code) => process.exit(code),
      readiness,
      restart: () => process.kill(process.pid, "SIGUSR2"),
      server,
    })
  );
  if (shouldRunScheduler()) {
    startScheduler();
  } else {
    startWsfCacheRefreshJobs();
  }
};

startDevelopmentServer().catch((error: Error) => {
  // eslint-disable-next-line no-console
  console.error(`Development server startup failed: ${error.message}`);
  process.exit(1);
});
