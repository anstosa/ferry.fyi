import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, realpathSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { build } from "vite";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const entry = "entry-server.mjs";

// inspect resolved source paths rather than string matches in minified code
function sourceKind(id) {
  // allow only the bundler's own pathless runtime
  if (id === "\0rolldown/runtime.js") {
    return "bundler";
  }
  const name = id.replace(/^\0/u, "").split("?", 1)[0];
  assert.ok(path.isAbsolute(name), "unexpected renderer module ID");
  const relative = path.relative(root, realpathSync(name));
  const kind = relative.split(path.sep, 1)[0];
  assert.ok(
    ["client", "shared", "node_modules"].includes(kind),
    `renderer includes an unapproved project source: ${relative}`
  );
  return kind;
}

// build into fresh scratch and bind the emitted file to the checked graph
export async function buildCheckedApplicationRenderer(
  outDir,
  trailingPlugins = []
) {
  assert.match(
    outDir ?? "",
    /^\/dev\/shm\/ferry-app-renderer-[\w-]+\/builder-input\/built-renderer$/u
  );
  assert.equal(realpathSync(path.dirname(outDir)), path.dirname(outDir));
  mkdirSync(outDir, { mode: 0o700 });

  let receipt;
  await build({
    configFile: path.join(root, "client/vite.ssr.config.ts"),
    configLoader: "runner",
    envDir: false,
    logLevel: "warn",
    build: { outDir, emptyOutDir: false },
    plugins: [
      {
        name: "check-isolated-application-renderer-graph",
        // inspect exactly one renderer chunk and capture the code it describes
        generateBundle(_options, bundle) {
          assert.equal(receipt, undefined);
          const chunks = Object.values(bundle).filter(
            (file) => file.type === "chunk"
          );
          assert.deepEqual(
            chunks.map((chunk) => chunk.fileName),
            [entry]
          );
          const [chunk] = chunks;
          assert.equal(
            chunk.facadeModuleId,
            path.join(root, "client/entry-server.tsx")
          );
          assert.deepEqual([...chunk.imports].sort(), [
            "node:module",
            "node:stream",
          ]);
          assert.ok(chunk.dynamicImports.every((name) => name === entry));
          const sources = { bundler: 0, client: 0, shared: 0, node_modules: 0 };
          // check every bundled module including package proxy paths
          for (const id of Object.keys(chunk.modules)) {
            sources[sourceKind(id)] += 1;
          }
          assert.ok(sources.client > 0 && sources.shared > 0);
          const bytes = Buffer.byteLength(chunk.code);
          assert.ok(bytes > 0 && bytes <= 8 * 1024 * 1024);
          receipt = {
            artifact: entry,
            bytes,
            sha256: createHash("sha256").update(chunk.code).digest("hex"),
            sources,
          };
        },
      },
      ...trailingPlugins,
    ],
  });

  // refuse any later hook that rewrites the renderer before adoption
  assert.ok(receipt);
  const artifact = path.join(outDir, entry);
  const written = statSync(artifact);
  assert.ok(written.isFile());
  assert.equal(
    written.size,
    receipt.bytes,
    "written renderer differs from checked chunk"
  );
  const sha256 = createHash("sha256")
    .update(readFileSync(artifact))
    .digest("hex");
  assert.equal(
    sha256,
    receipt.sha256,
    "written renderer differs from checked chunk"
  );
  return receipt;
}

// report exactly one verified receipt only when invoked as the builder
if (path.resolve(process.argv[1] ?? "") === fileURLToPath(import.meta.url)) {
  const [outDir, ...extra] = process.argv.slice(2);
  assert.equal(extra.length, 0);
  console.log(JSON.stringify(await buildCheckedApplicationRenderer(outDir)));
}
