import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { URL } from "node:url";

import { generateCameraDiagnosticsContractSource } from "./generate-schedule-contract.mjs";

const canonical = fs.readFileSync(
  new URL("../../shared/contracts/openaiCameraDiagnostics.ts", import.meta.url),
  "utf8"
);

// copy only inert contract declarations into private temporary storage
function generateFixture(t, source = canonical) {
  const scratch = fs.mkdtempSync("/dev/shm/ferry-camera-diagnostics-contract-");
  t.after(() => fs.rmSync(scratch, { recursive: true }));
  const cameraDiagnosticsPath = path.join(
    scratch,
    "openaiCameraDiagnostics.ts"
  );
  fs.writeFileSync(cameraDiagnosticsPath, source);
  return generateCameraDiagnosticsContractSource({ cameraDiagnosticsPath });
}

test("camera diagnostics generation is deterministic and covers the full data graph", (t) => {
  const output = generateFixture(t);
  assert.equal(output, generateFixture(t));
  assert.equal(
    output,
    fs.readFileSync(
      new URL(
        "../src/contract/generated_camera_diagnostics.rs",
        import.meta.url
      ),
      "utf8"
    )
  );
  assert.match(
    output,
    /canonical wire order: left, top, right, bottom\npub type OpenaiCameraPixelBounds = \[TsNumber; 4\];/
  );
  assert.match(
    output,
    /pub source_bounds: OpenaiCameraPixelBounds,\s+pub packed_bounds: OpenaiCameraPixelBounds,/
  );
  assert.match(output, /pub completed_at: Option<TsNumber>,/);
  assert.match(
    output,
    /pub sections: Option<Vec<OpenaiCameraPreparedSection>>,/
  );
  assert.match(
    output,
    /pub struct OpenaiDiagnosticRun \{\s+pub run_id: String,[^}]+pub state_json: Option<String>,/
  );
  assert.match(output, /Self::OutcomeUnknown => "outcome_unknown"/);
});

test("camera pixel bounds reject reordering widening optional slots and nonexported aliases", (t) => {
  const start = canonical.indexOf("export type OpenaiCameraPixelBounds");
  const end = canonical.indexOf("];", start) + 2;
  // vary type-correct tuples and arrays that would otherwise silently change positions
  for (const replacement of [
    "[top: number, left: number, right: number, bottom: number]",
    "[left: number, top: number, right: number, bottom?: number]",
    "[left: number, top: number, right: number, ...bottom: number[]]",
    "[left: number, top: number, right: string, bottom: number]",
    "number[]",
  ]) {
    assert.throws(
      () =>
        generateFixture(
          t,
          `${canonical.slice(0, start)}export type OpenaiCameraPixelBounds = ${replacement};${canonical.slice(end)}`
        ),
      /expected exact numeric slots \[left, top, right, bottom\]/
    );
  }
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace(
          "export type OpenaiCameraPixelBounds",
          "type OpenaiCameraPixelBounds"
        )
      ),
    /required export OpenaiCameraPixelBounds is missing/
  );
});

test("camera diagnostics retains inherited changes and rejects unknown runtime exports", (t) => {
  const output = generateFixture(
    t,
    canonical.replace(
      "completedAt: number | null;",
      "completedAt?: number | null;"
    )
  );
  assert.equal(
    output.match(/pub completed_at: Option<Option<TsNumber>>,/g)?.length,
    2
  );
  assert.throws(
    () =>
      generateFixture(
        t,
        canonical.replace(" extends OpenaiDiagnosticRunSummary", "")
      ),
    /expected exact inheritance from OpenaiDiagnosticRunSummary/
  );
  assert.throws(
    () =>
      generateFixture(t, `${canonical}\nexport const userAction = () => true;`),
    /unclassified export userAction/
  );
});
