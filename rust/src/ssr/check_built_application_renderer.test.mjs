import assert from "node:assert/strict";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { test } from "node:test";

import { buildCheckedApplicationRenderer } from "./check_built_application_renderer.mjs";

// prove that a later hook cannot change the checked output before receipt
test("rejects a same-size rewrite after checking the AppRoot renderer graph", async () => {
  const scratch = mkdtempSync("/dev/shm/ferry-app-renderer-");
  const builder = path.join(scratch, "builder-input");
  mkdirSync(builder);
  const output = path.join(builder, "built-renderer");
  let rewritten = false;
  try {
    await assert.rejects(
      buildCheckedApplicationRenderer(output, [
        {
          name: "fixture-rewrite-after-renderer-graph",
          // change one byte without weakening the size check
          writeBundle() {
            const artifact = path.join(output, "entry-server.mjs");
            const code = readFileSync(artifact);
            code[0] ^= 1;
            writeFileSync(artifact, code);
            rewritten = true;
          },
        },
      ]),
      /written renderer differs from checked chunk/u
    );
    assert.ok(rewritten);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});
