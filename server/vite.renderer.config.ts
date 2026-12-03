import { createHash } from "node:crypto";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { defineConfig } from "vite";

import { BACKEND_OPERATIONS_MANIFEST_VERSION } from "../shared/contracts/backendOperations";
import { PUBLIC_SSR_RENDERER_ARTIFACT_VERSION } from "../shared/contracts/ssrRenderer";
import { SSR_RENDERER_PROTOCOL_VERSION } from "./ssr/renderer/protocol";

const configDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(configDir, "..");
const processFile = "renderer-process.mjs";
const processImports = new Set(["node:events", "node:path"]);

// build the process entry separately so it cannot depend on application chunks
export default defineConfig({
  root: repoRoot,
  plugins: [
    {
      name: "ferry-renderer-process-release",
      // bind the independent process entry to its reviewed imports and protocol versions
      generateBundle(_options, bundle) {
        const process = bundle[processFile];
        // no server chunks or provider and filesystem modules belong in this wrapper
        if (
          process?.type !== "chunk" ||
          process.dynamicImports.length !== 0 ||
          process.imports.some((name) => !processImports.has(name))
        ) {
          this.error("Renderer process entry is not a standalone bundle");
        }
        this.emitFile({
          type: "asset",
          fileName: "renderer-process.json",
          source: JSON.stringify({
            artifactVersion: PUBLIC_SSR_RENDERER_ARTIFACT_VERSION,
            operationManifestVersion: BACKEND_OPERATIONS_MANIFEST_VERSION,
            processSha256: createHash("sha256")
              .update(process.code)
              .digest("hex"),
            protocolVersion: SSR_RENDERER_PROTOCOL_VERSION,
          }),
        });
      },
    },
  ],
  resolve: {
    alias: { shared: path.resolve(repoRoot, "shared") },
    preserveSymlinks: true,
  },
  build: {
    emptyOutDir: false,
    minify: true,
    outDir: path.resolve(repoRoot, "dist/server"),
    sourcemap: false,
    ssr: true,
    target: "node24",
    rollupOptions: {
      input: path.resolve(configDir, "ssr/renderer/process.ts"),
      output: {
        entryFileNames: processFile,
        format: "es",
      },
    },
  },
});
