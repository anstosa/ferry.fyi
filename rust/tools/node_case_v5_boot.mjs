import assert from "node:assert/strict";
import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import process from "node:process";

const WITNESS_PATH = "tests/scripts/backend-job-eligibility.check.mjs";
const CONTRACT_PATH = "shared/contracts/backendOperations.ts";
const WITNESS_SHA =
  "0f19c222b9fd84adb68d74149825d724578281923e3ebc0be5cc4bcdfc0f980f";
const V2_SHA =
  "4f6c57bbad28dc6e64804203bfca82ab9916398cffe44890b4e644dcf2b1ec19";
const V4_SHA =
  "4ebc43ec60beaaee11dcee82a84ac0c318d3b7568cc0e3cf4fc701021a459c84";
const V4_MANIFEST =
  "p2-81c72475dc15240da8d12aac6cb79a29443b83bbbc633ffb3477f72cd3a4f7f6";
const BRIDGE = Symbol.for("ferry-fyi.node-case-v5-boot");
let runSequence = 0;

// hash exact source bytes
const sha256 = (value) => createHash("sha256").update(value).digest("hex");

// replace one exact source fragment
function replaceOnce(source, before, after) {
  const parts = source.split(before);
  assert.equal(parts.length, 2, before);
  return parts.join(after);
}

// construct the installed successor while keeping explicit historic inputs
function successorSource(predecessor, contractSha, manifestVersion) {
  let source = replaceOnce(
    predecessor,
    `const V2_SHA="${V2_SHA}";
const V3_SHA="${V4_SHA}";
const V3_MANIFEST="${V4_MANIFEST}";`,
    `const V2_SHA="${V2_SHA}";
const V4_SHA="${V4_SHA}";
const CURRENT_SHA="${contractSha}";
const CURRENT_MANIFEST="${manifestVersion}";`
  );
  source = source.replaceAll("V3_MANIFEST", "CURRENT_MANIFEST");
  source = replaceOnce(
    source,
    'assert.equal(contract.format,"ferry-fyi-backend-operations-v4");',
    'assert.equal(contract.format,"ferry-fyi-backend-operations-v5");'
  );
  source = replaceOnce(
    source,
    `// exercise the current frozen red input explicitly
if(args.has("--expect-red")){
  const source=readFileSync(DEFAULT_INPUT,"utf8");
  assert.equal(sha(source),V2_SHA);
  const red=rejection(()=>validateContract(parseContract(source),profiles));
  console.log(JSON.stringify({schema:"ferry-p2-operations-v3-canonical-test-v1",mode:"expected-red",input_sha256:V2_SHA,rejection:red,profiles:32,no_effects:true}));
}else{
  const source=args.has("--stdin")?await readStdin():readFileSync(DEFAULT_INPUT,"utf8");
  assert.equal(sha(source),V3_SHA);
  const contract=parseContract(source);
  const result=validateContract(contract,profiles);`,
    `// exercise the exact historical v2 red input explicitly
if(args.has("--expect-red")){
  const source=readFileSync(DEFAULT_INPUT,"utf8");
  assert.equal(sha(source),V2_SHA);
  const red=rejection(()=>validateContract(parseContract(source),profiles));
  console.log(JSON.stringify({schema:"ferry-p2-operations-v5-canonical-test-v1",mode:"expected-v2-red",input_sha256:V2_SHA,rejection:red,profiles:32,no_effects:true}));
}else{
  const source=args.has("--stdin")?await readStdin():readFileSync(DEFAULT_INPUT,"utf8");
  assert.equal(sha(source),CURRENT_SHA);
  const contract=parseContract(source);
  const result=validateContract(contract,profiles);`
  );
  source = replaceOnce(
    source,
    `  const frozen=readFileSync(DEFAULT_INPUT,"utf8");
  assert.equal(sha(frozen),args.has("--stdin")?V2_SHA:V3_SHA);
  const frozenRed=args.has("--stdin")?rejection(()=>validateContract(parseContract(frozen),profiles)):null;
  console.log(JSON.stringify({schema:"ferry-p2-operations-v3-canonical-test-v1",mode:args.has("--stdin")?"detached-transition":"canonical",input_sha256:V3_SHA,frozen_v2_sha256:args.has("--stdin")?V2_SHA:null,frozen_v2_rejection:frozenRed,...result,selector_excluded_rows:30,google_keys:GOOGLE_KEYS,seed_sources:SEED_SOURCES,deferred_cadence:DEFERRED_CADENCE,mutations:{equal_count_wrong_ids:equalCountWrongIds,missing_google_guard:missingGoogleGuard,missing_selector_field:missingSelectorField},node_env_controls:2,raw_presence_controls:2,source_pins:PINS,execution_model:"selected declarations in an inert vm",no_effects:true}));`,
    `  const frozen=readFileSync(DEFAULT_INPUT,"utf8");
  const frozenSha=sha(frozen);
  assert.ok(args.has("--stdin")?[V4_SHA,CURRENT_SHA].includes(frozenSha):frozenSha===CURRENT_SHA);
  const frozenV4Rejection=args.has("--stdin")&&frozenSha===V4_SHA
    ? rejection(()=>validateContract(parseContract(frozen),profiles))
    : null;
  console.log(JSON.stringify({schema:"ferry-p2-operations-v5-canonical-test-v1",mode:args.has("--stdin")?"detached-transition-or-current":"canonical",input_sha256:CURRENT_SHA,frozen_sha256:frozenSha,frozen_v4_rejection:frozenV4Rejection,...result,selector_excluded_rows:30,google_keys:GOOGLE_KEYS,seed_sources:SEED_SOURCES,deferred_cadence:DEFERRED_CADENCE,mutations:{equal_count_wrong_ids:equalCountWrongIds,missing_google_guard:missingGoogleGuard,missing_selector_field:missingSelectorField},node_env_controls:2,raw_presence_controls:2,source_pins:PINS,execution_model:"selected declarations in an inert vm",no_effects:true}));`
  );
  assert.doesNotMatch(source, /\bV3_(?:SHA|MANIFEST)\b/u);
  return source;
}

// replace only process, console and file reads for one in-memory run
function isolatedSource(source) {
  let transformed = replaceOnce(
    source,
    'import console from "node:console";',
    'const console=globalThis[Symbol.for("ferry-fyi.node-case-v5-boot")].console;'
  );
  transformed = replaceOnce(
    transformed,
    'import {readFileSync} from "node:fs";',
    'const {readFileSync}=globalThis[Symbol.for("ferry-fyi.node-case-v5-boot")];'
  );
  transformed = replaceOnce(
    transformed,
    'import process from "node:process";',
    'const process=globalThis[Symbol.for("ferry-fyi.node-case-v5-boot")].process;'
  );
  return transformed;
}

// execute the reviewed witness without a subprocess or application import
async function runWitness(root, source, contractText, label) {
  const messages = [];
  const processFacade = Object.freeze({
    argv: [process.execPath, path.join(root, WITNESS_PATH)],
    env: Object.freeze({}),
    permission: process.permission,
    version: process.version,
  });
  // overlay only the candidate contract while retaining pinned source reads
  const read = (file, options) => {
    const target = path.resolve(root, file);
    // return the supplied contract at its canonical identity
    if (target === path.resolve(root, CONTRACT_PATH)) {
      return options === "utf8" ? contractText : Buffer.from(contractText);
    }
    const relative = path.relative(root, target);
    assert.ok(relative && !relative.startsWith(".."), file);
    return readFileSync(target, options);
  };
  assert.equal(globalThis[BRIDGE], undefined);
  globalThis[BRIDGE] = {
    console: Object.freeze({
      // capture the witness's single serialized report
      log(value) {
        messages.push(String(value));
      },
    }),
    process: processFacade,
    readFileSync: read,
  };
  try {
    const payload = Buffer.from(isolatedSource(source)).toString("base64");
    runSequence += 1;
    await import(
      `data:text/javascript;base64,${payload}#${label}-${runSequence}`
    );
  } finally {
    delete globalThis[BRIDGE];
  }
  assert.equal(messages.length, 1);
  return JSON.parse(messages[0]);
}

// compare the full behavioral witness apart from rebased identities
function comparable(result) {
  const behavior = { ...result };
  // exclude only deliberately rebound identity fields
  for (const key of [
    "schema",
    "mode",
    "input_sha256",
    "frozen_sha256",
    "frozen_v2_sha256",
    "frozen_v2_rejection",
    "frozen_v4_rejection",
  ]) {
    delete behavior[key];
  }
  return behavior;
}

// verify current and successor witnesses through the same inert matrix
export async function verifyV5Boot(root, contractText, nextManifestVersion) {
  const resolvedRoot = path.resolve(root);
  assert.equal(resolvedRoot, process.cwd());
  assert.match(nextManifestVersion, /^p2-[0-9a-f]{64}$/u);
  assert.equal(process.version, "v24.16.0");
  const witness = readFileSync(path.join(resolvedRoot, WITNESS_PATH), "utf8");
  const v4Contract = readFileSync(
    path.join(resolvedRoot, CONTRACT_PATH),
    "utf8"
  );
  assert.equal(sha256(witness), WITNESS_SHA);
  assert.equal(sha256(v4Contract), V4_SHA);
  const current = await runWitness(
    resolvedRoot,
    witness,
    v4Contract,
    "current-v4"
  );
  assert.equal(current.schema, "ferry-p2-operations-v3-canonical-test-v1");
  assert.equal(current.mode, "canonical");
  assert.equal(current.input_sha256, V4_SHA);
  const contractSha = sha256(contractText);
  const successor = successorSource(witness, contractSha, nextManifestVersion);
  const candidate = await runWitness(
    resolvedRoot,
    successor,
    contractText,
    `candidate-${contractSha}`
  );
  assert.equal(candidate.schema, "ferry-p2-operations-v5-canonical-test-v1");
  assert.equal(candidate.mode, "canonical");
  assert.equal(candidate.input_sha256, contractSha);
  assert.equal(candidate.frozen_sha256, contractSha);
  assert.deepEqual(comparable(candidate), comparable(current));
  assert.deepEqual(candidate.mutations, current.mutations);
  return {
    outputs: { [WITNESS_PATH]: successor },
    evidence: {
      currentWitnessSha256: WITNESS_SHA,
      currentContractSha256: V4_SHA,
      currentManifestVersion: V4_MANIFEST,
      candidateWitnessSha256: sha256(successor),
      candidateContractSha256: contractSha,
      candidateManifestVersion: nextManifestVersion,
      profiles: candidate.profiles,
      bootRows: candidate.bootRows,
      excludedRows: candidate.excludedRows,
      scheduledRows: candidate.schedules,
      productionOnlyRows: candidate.productionOnlyRows,
      allEntrypointRows: candidate.allEntrypointRows,
      googleGuardRows: candidate.googleGuardRows,
      mutations: candidate.mutations,
      executionModel: candidate.execution_model,
      noEffects: candidate.no_effects,
      historicModes:
        "--expect-red requires the exact v2 contract; --stdin accepts the exact v5 candidate while the named canonical contract is either exact v4 predecessor or exact v5 current",
    },
  };
}
