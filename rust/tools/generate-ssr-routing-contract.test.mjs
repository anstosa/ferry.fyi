import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  SSR_ROUTING_BINDINGS,
  generateSsrRoutingContractSource,
} from "./generate-ssr-routing-contract.mjs";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const GENERATED = path.resolve(
  process.env.FERRY_SSR_ROUTING_GENERATED ??
    path.join(ROOT, "rust/src/contract/generated_ssr_routing.rs")
);
const RUSTC = "/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin/rustc";
const temporaryRoots = [];

// replace one exact authoritative source in memory
function mutate(sourcePath, replacement) {
  return generateSsrRoutingContractSource({
    root: ROOT,
    readFile: (filename) => {
      const text = fs.readFileSync(filename, "utf8");
      return filename === path.join(ROOT, sourcePath)
        ? replacement(text)
        : text;
    },
  });
}

// compile and execute the checked-in generated module and its focused Rust tests
function runRustTests() {
  const root = fs.mkdtempSync(path.join("/dev/shm", "ferry-ssr-routing-"));
  temporaryRoots.push(root);
  const binary = path.join(root, "generated-ssr-routing-tests");
  const compiled = spawnSync(
    RUSTC,
    ["--edition=2024", "-D", "warnings", "--test", GENERATED, "-o", binary],
    { encoding: "utf8" }
  );
  // surface exact compiler diagnostics
  if (compiled.status !== 0) {
    throw new Error(compiled.stderr || compiled.stdout);
  }
  const executed = spawnSync(binary, ["--quiet"], { encoding: "utf8" });
  // surface exact generated-contract test failures
  if (executed.status !== 0) {
    throw new Error(executed.stderr || executed.stdout);
  }
}

// remove only bounded compiler outputs from private memory
test.after(() => {
  // clean every temporary root even after a failed assertion
  for (const root of temporaryRoots) {
    fs.rmSync(root, { force: true, recursive: true });
  }
});

// every selected source binding has deterministic concrete Rust ownership
test("generates all canonical and re-exported SSR routing bindings", () => {
  const generated = generateSsrRoutingContractSource();
  assert.equal(generated, fs.readFileSync(GENERATED, "utf8"));
  assert.equal(SSR_ROUTING_BINDINGS.length, 15);
  // prove each exact inventory id is present in generated evidence
  for (const binding of SSR_ROUTING_BINDINGS) {
    assert.ok(
      generated.includes(`// Source binding: ${binding.path}#${binding.name}`)
    );
  }
  assert.match(generated, /pub enum PublicSsrRouteId \{/u);
  assert.match(generated, /Self::UnknownPublicPath => "unknown-public-path"/u);
  assert.match(generated, /Self::FareMode => "fareMode"/u);
  assert.match(generated, /pub terminal_slug: Option<String>/u);
  assert.match(generated, /pub allowed_query: Vec<PublicSsrQueryName>/u);
  assert.match(generated, /pub browser_mount: Option<bool>/u);
  assert.match(generated, /pub redirect_to: Option<String>/u);
  assert.match(generated, /pub view: Option<PublicSsrView>/u);
  assert.doesNotMatch(generated, /_JSON\b|serde_json|Value/u);
});

// the four snapshot aliases reuse canonical declarations rather than duplicating them
test("binds snapshot aliases to one canonical Rust type declaration", () => {
  const generated = generateSsrRoutingContractSource();
  const aliases = SSR_ROUTING_BINDINGS.filter(
    ({ kind }) => kind === "canonical-reexport"
  );
  assert.equal(aliases.length, 4);
  // prove each alias points at its same-name canonical source symbol
  for (const alias of aliases) {
    assert.equal(alias.canonicalPath, "shared/contracts/ssrRouting.ts");
    assert.match(
      generated,
      new RegExp(
        `// Canonical source: shared/contracts/ssrRouting\\.ts#${alias.name}`,
        "u"
      )
    );
    const declarations = generated.match(
      new RegExp(`pub (?:enum|struct) ${alias.rustSymbol} \\{`, "gu")
    );
    assert.equal(declarations?.length, 1);
  }
});

// unsupported canonical source drift cannot silently widen or erase the contract
test("rejects unsupported union, record, and interface mutations", () => {
  assert.throws(
    () =>
      mutate("shared/contracts/ssrRouting.ts", (text) =>
        text.replace('"redirect" | "not-found"', '"redirect" | 404')
      ),
    /expected only string literals/u
  );
  assert.throws(
    () =>
      mutate("shared/contracts/ssrRouting.ts", (text) =>
        text.replace("Partial<\n  Record<", "Required<\n  Record<")
      ),
    /expected Partial(?:<Record| with 1 type arguments)/u
  );
  assert.throws(
    () =>
      mutate("shared/contracts/ssrRouting.ts", (text) =>
        text.replace("browserMount?: boolean;", "browserMount?: unknown;")
      ),
    /unsupported route-definition field type/u
  );
});

// compiler diagnostics and default-library aliases are mandatory authority
test("rejects invalid declarations and local utility shadows", () => {
  assert.throws(
    () =>
      mutate("shared/contracts/ssrRouting.ts", (text) =>
        text.replace(
          "/** Route policy types intentionally contain no runtime or library dependencies. */",
          '/** Route policy types intentionally contain no runtime or library dependencies. */\nexport type PublicSsrRouteKind = "duplicate";'
        )
      ),
    /Duplicate identifier 'PublicSsrRouteKind'/u
  );
  assert.throws(
    () =>
      mutate(
        "shared/contracts/ssrRouting.ts",
        (text) => `type Partial<T> = T;\n${text}`
      ),
    /expected TypeScript default-library Partial/u
  );
  assert.throws(
    () =>
      mutate(
        "shared/contracts/ssrRouting.ts",
        (text) =>
          `type Record<K extends PropertyKey, V> = { [P in K]: V };\n${text}`
      ),
    /expected TypeScript default-library Record/u
  );
});

// a same-name export from another module does not satisfy canonical alias authority
test("rejects re-export authority drift", () => {
  const canonical = `export type {
  PublicSsrRouteDefinition,
  PublicSsrRouteId,
  PublicSsrRouteParams,
  PublicSsrSourceKey,
} from "./ssrRouting";`;
  assert.throws(
    () =>
      mutate("shared/contracts/ssr.ts", (text) =>
        text.replace(canonical, canonical.replace("./ssrRouting", "./routes"))
      ),
    /has no exported member|expected one direct \.\/ssrRouting re-export/u
  );
});

// source optionality is represented directly instead of hidden by a fallback carrier
test("tracks route-definition requiredness exactly", () => {
  const generated = mutate("shared/contracts/ssrRouting.ts", (text) =>
    text.replace("browserMount?: boolean;", "browserMount: boolean;")
  );
  assert.match(generated, /pub browser_mount: bool,/u);
  assert.doesNotMatch(generated, /pub browser_mount: Option<bool>,/u);
});

// strict Rust compilation proves every generated carrier and focused assertion
test("generated SSR routing Rust compiles and passes", () => {
  runRustTests();
});
