"use strict";

/* global Buffer, process */

const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const { createRequire } = require("node:module");
const vm = require("node:vm");

const NODE = "/witness/node";
const ORACLE = "/fixture/oracle.cjs";
const MODULES = "/fixture/node_modules";
const SOURCE = "/fixture/server/lib/wsf/tidalCancellations.ts";
const TEST_SOURCE = "/fixture/tests/server/tidal-cancellations.test.ts";
const NODE_VERSION = "v24.16.0";
const NODE_HASH = "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd";
const SOURCE_HASH = "f4f396431edb8e811233ab95a47e591a5e50cfe3f18d0a1e35888dba3faf8112";
const TEST_SOURCE_HASH = "f27b5c0dc4579ba2b55dc7eeed41884e39c4fde0739401b8b7608449356b987d";
const MAX_TRANSCRIPT_BYTES = 1_048_576;
const NAME = /^[a-z][a-z0-9_]*$/;
const HEX = /^(?:[0-9a-f]{2})*$/;
const requireFromFixture = createRequire(ORACLE);

const packagePins = Object.freeze([
  Object.freeze({
    entry: `${MODULES}/typescript/lib/typescript.js`,
    entryHash: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    name: "typescript",
    packageFile: `${MODULES}/typescript/package.json`,
    packageHash: "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    version: "6.0.3"
  }),
  Object.freeze({
    entry: `${MODULES}/jsdom/lib/api.js`,
    entryHash: "bcf577e0fe48db5b9b6a917228f8be8e62d83696b87eb6711d705d28772adba7",
    name: "jsdom",
    packageFile: `${MODULES}/jsdom/package.json`,
    packageHash: "d05b7f08c60feb43d726447adf6f8eaec18913a8f0fe8cbd7e3af06f7c8510ba",
    version: "30.1.3"
  }),
  Object.freeze({
    entry: `${MODULES}/luxon/build/node/luxon.js`,
    entryHash: "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    name: "luxon",
    packageFile: `${MODULES}/luxon/package.json`,
    packageHash: "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    version: "3.7.2"
  })
]);

const numberBuffer = new ArrayBuffer(8);
const numberView = new DataView(numberBuffer);
const openedWindows = [];
const observedDocuments = [];

// hash one exact fixture before it can affect the witness
function pinnedFile(filename, expected) {
  const bytes = fs.readFileSync(filename);
  assert.equal(createHash("sha256").update(bytes).digest("hex"), expected, filename);
  return bytes;
}

// load one exact installed package after its version and entry bytes are pinned
function pinnedPackage(pin) {
  const packageBytes = pinnedFile(pin.packageFile, pin.packageHash);
  assert.equal(JSON.parse(packageBytes.toString("utf8")).version, pin.version, pin.name);
  pinnedFile(pin.entry, pin.entryHash);
  assert.equal(requireFromFixture.resolve(pin.name), pin.entry, pin.name);
  return requireFromFixture(pin.name);
}

// encode arbitrary dom strings without delimiter ambiguity
function utf8Hex(input) {
  return Buffer.from(input, "utf8").toString("hex");
}

// distinguish an absent dom attribute from a present empty string
function attributeHex(element, name) {
  const value = element.getAttribute(name);
  return value === null ? "-" : utf8Hex(value);
}

// encode one ecmascript number as big-endian binary64
function binary64(value) {
  // canonicalize all nan payloads
  if (Number.isNaN(value)) {
    return "nan";
  }
  numberView.setFloat64(0, value, false);
  return numberView.getBigUint64(0, false).toString(16).padStart(16, "0");
}

// spell epoch seconds with the actual ecmascript number conversion
function epochText(value) {
  // retain negative zero if an input ever reaches the epoch boundary
  if (Object.is(value, -0)) {
    return "-0";
  }
  return String(value);
}

const ts = pinnedPackage(packagePins[0]);
const { JSDOM } = pinnedPackage(packagePins[1]);
const { DateTime, Settings } = pinnedPackage(packagePins[2]);

// retain the exact parsed document used by the application slice
class ObservedJSDOM extends JSDOM {
  // parse with installed jsdom and retain only this fixture window
  constructor(html) {
    super(html);
    openedWindows.push(this.window);
    observedDocuments.push(this.window.document);
  }
}

// parse one pinned typescript file without executing its imports
function sourceFile(filename, expected) {
  const source = pinnedFile(filename, expected).toString("utf8");
  return ts.createSourceFile(filename, source, ts.ScriptTarget.Latest, true);
}

// select exact unique top-level declarations by stable identifier
function declarationSlice(document, names) {
  const wanted = new Set(names);
  const blocks = new Map();
  // inspect every top-level statement once
  for (const statement of document.statements) {
    const declarations = ts.isVariableStatement(statement)
      ? statement.declarationList.declarations
      : [];
    const identifier = declarations.length === 1 ? declarations[0].name : statement.name;
    // retain only one exact requested identifier
    if (identifier && ts.isIdentifier(identifier) && wanted.has(identifier.text)) {
      assert.equal(blocks.has(identifier.text), false, identifier.text);
      blocks.set(identifier.text, statement.getText(document));
    }
  }
  // preserve the reviewed dependency order
  return names.map((name) => {
    assert.equal(blocks.has(name), true, name);
    return blocks.get(name);
  }).join("\n");
}

// read one exact checked-in literal without evaluating its test module
function sourceLiteral(document, name) {
  const matches = [];
  // inspect top-level variable declarations only
  for (const statement of document.statements) {
    // ignore imports and non-variable test declarations
    if (!ts.isVariableStatement(statement)) {
      continue;
    }
    // retain every syntactic match so ambiguity fails closed
    for (const declaration of statement.declarationList.declarations) {
      // match the exact fixture identifier
      if (declaration.name.getText(document) === name) {
        matches.push(declaration);
      }
    }
  }
  assert.equal(matches.length, 1, name);
  const initializer = matches[0].initializer;
  assert.ok(ts.isNoSubstitutionTemplateLiteral(initializer) || ts.isStringLiteral(initializer));
  return initializer.text;
}

// compile only the pure parser declarations with controlled bindings
function compileParser(document) {
  const names = [
    "COUPEVILLE_TERMINAL_ID",
    "PORT_TOWNSEND_TERMINAL_ID",
    "PACIFIC_ZONE",
    "normalizeText",
    "parseVesselLegend",
    "parseCancellationDate",
    "parseCancellationTime",
    "parseCancellationCell",
    "parseTidalCancellations"
  ];
  const code = `${declarationSlice(document, names)}\n` +
    "globalThis.__oracle_exports__ = { parseTidalCancellations };\n";
  const transpiled = ts.transpileModule(code, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022
    },
    fileName: SOURCE,
    reportDiagnostics: true
  });
  assert.deepEqual(transpiled.diagnostics, []);
  const context = vm.createContext({
    DateTime,
    JSDOM: ObservedJSDOM,
    exports: {},
    module: { exports: {} }
  }, {
    codeGeneration: { strings: false, wasm: false }
  });
  vm.runInContext(transpiled.outputText, context, {
    filename: "/pinned/tidal-cancellations.js",
    timeout: 2_500
  });
  assert.equal(typeof context.__oracle_exports__.parseTidalCancellations, "function");
  return context.__oracle_exports__.parseTidalCancellations;
}

// add one immutable named document fixture in stable order
function addCase(cases, names, name, nowMs, html) {
  assert.match(name, NAME);
  assert.equal(names.has(name), false, name);
  assert.equal(Number.isSafeInteger(nowMs), true, name);
  const year = new Date(nowMs).getUTCFullYear();
  assert.equal(year >= 2024 && year <= 2026, true, name);
  names.add(name);
  cases.push(Object.freeze({ html, name, nowMs }));
}

// construct all reviewed html and calendar boundaries
function buildCases(checkedIn) {
  const cases = [];
  const names = new Set();
  addCase(cases, names, "checked_in", Date.UTC(2026, 0, 15), checkedIn);
  addCase(cases, names, "malformed_rows", Date.UTC(2025, 0, 15), `<!doctype html>
<!-- skipped comment --><template><span>detached template text</span></template>
<div class="leftnavbox"><h4>Undated</h4><table>
  <tr class="addcancelcontent"><td>03/05</td><td><span><div><div class="am">6:30</div></div></span></td></tr>
</table></div>
<div class="leftnavbox"><h4>March 2025</h4><table>
  <tr class="addcancelcontent"><td>not a date</td><td><span><div><div class="am">6:30</div></div></span></td></tr>
  <tr class="addcancelcontentseparator"><td>02/30</td><td><span><div><div class="am">6:30</div></div></span></td></tr>
  <tr class="addcancelcontent"><td>Wed 03/05</td><td>
    <span><div><div class="am">6:3</div><span>1</span></div></span>
    <span><div><div class="pm">bad</div><span>2</span></div></span>
    <span><div><div class="am">12:00</div></div></span>
    <section><span><div><div class="pm">1:00</div><span>9</span></div></span></section>
  </td></tr>
</table></div>`);
  addCase(cases, names, "dst_gap_and_fold", Date.UTC(2024, 6, 1), `<div class="leftnavbox"><h4>Pacific 2024</h4><table>
  <tr class="addcancelcontent"><td>Sun 03/10</td><td><span><div><div class="am">2:30</div><span>1</span></div></span></td></tr>
  <tr class="addcancelcontentseparator"><td>Sun 11/03</td><td><span><div><div class="am">1:30</div><span>2</span></div></span></td></tr>
</table></div>`);
  addCase(cases, names, "luxon_rollover", Date.UTC(2025, 0, 15), `<div class="leftnavbox"><h4>January 2025</h4><table>
  <tr class="addcancelcontent"><td>Fri 01/31</td><td>
    <span><div><div class="am">24:00</div><span>24</span></div></span>
    <span><div><div class="am">25:99</div><span>25</span></div></span>
    <span><div><div class="am">99:99</div><span>99</span></div></span>
    <span><div><div class="pm">13:00</div><span>13</span></div></span>
  </td></tr>
</table></div>`);
  addCase(cases, names, "stable_equal_time", Date.UTC(2026, 5, 1), `<div class="leftnavbox"><h4>June 2026</h4><table>
  <tr class="addcancelcontent"><td>06/26</td><td>
    <span><div><div class="am">6:30</div><span>1</span></div></span>
    <span><div><div class="am">6:30</div><span>2</span></div></span>
  </td><td><span><div><div class="am">6:30</div><span>3</span></div></span></td></tr>
</table></div>`);
  addCase(cases, names, "selector_base_casing", Date.UTC(2025, 3, 1), `<!DOCTYPE HTML><base HREF="https://example.invalid/fleet/root/">
<div class="leftnavbox"><h4>April 2025</h4><table>
  <tr class="addcancelcontent"><td>04/05</td><td>
    <span><div><div class="am">1:00</div><span>1</span></div></span>
    <span><div><div class="am">2:00</div><span>2</span></div></span>
    <span><div><div class="am">3:00</div><span>3</span></div></span>
    <span><div><div class="am">4:00</div><span>4</span></div></span>
    <span><div><div class="am">5:00</div><span>5</span></div></span>
    <span><div><div class="am">6:00</div><span>6</span></div></span>
  </td></tr>
  <tr class="ADDCANCELCONTENT"><td>04/06</td><td><span><div><div class="am">7:00</div></div></span></td></tr>
</table></div>
<div class="LEFTNAVBOX"><h4>April 2025</h4><table><tr class="addcancelcontent"><td>04/07</td></tr></table></div>
<table>
  <tr><td>1</td><td><a id="prefixhylVesselOne" href="../detail?vessel_id=101"> Relative One </a></td></tr>
  <tr><td>2</td><td><a ID="prefixhylVesselTwo" HREF="?vessel_id=202">Upper Attributes</a></td></tr>
  <tr><td>3</td><td><a id="prefixhylVesselThree" href="?VESSEL_ID=303">Upper Query Value</a></td></tr>
  <tr><td>4</td><td><a id="prefixHylVesselFour" href="?vessel_id=404">Upper Id Value</a></td></tr>
  <tr><td></td><td><a id="prefixhylVesselBlank" href="?vessel_id=505">Blank Position</a></td></tr>
</table>
<a id="prefixhylVesselNoRow" href="?vessel_id=606">No Row</a>
<a id="" class="" href=""></a>`);
  addCase(cases, names, "legend_object_keys", Date.UTC(2026, 5, 1), `<div class="leftnavbox"><h4>June 2026</h4><table>
  <tr class="addcancelcontent"><td>06/26</td><td>
    <span><div><div class="am">1:00</div><span>7</span></div></span>
    <span><div><div class="am">2:00</div><span>__proto__</span></div></span>
    <span><div><div class="am">3:00</div><span>constructor</span></div></span>
    <span><div><div class="am">4:00</div><span>toString</span></div></span>
  </td></tr>
</table></div>
<table>
  <tr><td>7</td><td><a id="xhylVessel7a" href="https://example.invalid/?vessel_id=701">First Seven</a></td></tr>
  <tr><td>7</td><td><a id="xhylVessel7b" href="https://example.invalid/?vessel_id=702">Second Seven</a></td></tr>
  <tr><td>__proto__</td><td><a id="xhylVesselProtoA" href="https://example.invalid/?vessel_id=801">First Proto</a></td></tr>
  <tr><td>__proto__</td><td><a id="xhylVesselProtoB" href="https://example.invalid/?vessel_id=802">Second Proto</a></td></tr>
</table>`);
  addCase(cases, names, "numeric_positions", Date.UTC(2025, 4, 1), `<div class="leftnavbox"><h4>May 2025</h4><table>
  <tr class="addcancelcontent"><td>05/12</td><td>
    <span><div><div class="am">1:00</div></div></span>
    <span><div><div class="am">2:00</div><span>NaN</span></div></span>
    <span><div><div class="am">3:00</div><span>Infinity</span></div></span>
    <span><div><div class="am">4:00</div><span>-Infinity</span></div></span>
    <span><div><div class="am">5:00</div><span>-0</span></div></span>
  </td></tr>
</table></div>`);
  assert.equal(cases.length, 8);
  return cases;
}

// project the already-parsed dom without consulting parser results
function projectDocument(document) {
  const rows = [];
  let nextId = 0;
  // traverse only attached document children in preorder
  function visit(node, parentId) {
    // skip comments and doctypes without allocating an id
    if (node.nodeType === node.COMMENT_NODE || node.nodeType === node.DOCUMENT_TYPE_NODE) {
      return;
    }
    // emit each attached element and its raw attributes
    if (node.nodeType === node.ELEMENT_NODE) {
      nextId += 1;
      const id = nextId;
      const rawHref = node.getAttribute("href");
      const resolvedHref = rawHref !== null && typeof node.href === "string"
        ? utf8Hex(node.href)
        : "-";
      rows.push([
        "E",
        id,
        parentId,
        utf8Hex(node.namespaceURI ?? ""),
        utf8Hex(node.localName ?? ""),
        attributeHex(node, "id"),
        attributeHex(node, "class"),
        rawHref === null ? "-" : utf8Hex(rawHref),
        resolvedHref
      ].join("\t"));
      // visit ordinary child nodes but never template.content
      for (const child of node.childNodes) {
        visit(child, id);
      }
      return;
    }
    // emit attached text including whitespace and present empty strings
    if (node.nodeType === node.TEXT_NODE) {
      nextId += 1;
      rows.push(["T", nextId, parentId, utf8Hex(node.data)].join("\t"));
      return;
    }
    // retain descendants of the implicit document node only
    if (node.nodeType === node.DOCUMENT_NODE) {
      for (const child of node.childNodes) {
        visit(child, 0);
      }
    }
  }
  visit(document, 0);
  return rows;
}

// serialize the parser's actual result object without normalizing values
function projectResults(results) {
  // preserve the stable parser order one result at a time
  return results.map((result) => {
    const vesselId = Object.hasOwn(result, "vesselId") ? utf8Hex(result.vesselId) : "-";
    const vesselName = Object.hasOwn(result, "vesselName") ? utf8Hex(result.vesselName) : "-";
    const position = Object.hasOwn(result, "vesselPosition")
      ? binary64(result.vesselPosition)
      : "-";
    return [
      "R",
      result.arrivalId,
      result.departureId,
      epochText(result.departureTime),
      vesselId,
      vesselName,
      position
    ].join("\t");
  });
}

// execute every case with one independent frozen luxon clock
function execute(parseTidalCancellations, cases) {
  const rows = [];
  // run cases sequentially so global luxon settings cannot overlap
  for (const testCase of cases) {
    const before = observedDocuments.length;
    // expose one immutable clock function to this luxon parse
    Settings.now = function fixtureNow() {
      return testCase.nowMs;
    };
    Settings.resetCaches();
    const results = parseTidalCancellations(testCase.html);
    assert.equal(observedDocuments.length, before + 1, testCase.name);
    const document = observedDocuments[before];
    rows.push([
      "D",
      testCase.name,
      document.doctype === null ? "0" : "1",
      testCase.nowMs
    ].join("\t"));
    rows.push(...projectDocument(document));
    rows.push(...projectResults(results));
    rows.push("X");
  }
  return `${rows.join("\n")}\n`;
}

// reject malformed or ambiguous transcript fields before publication
function validateTranscript(transcript, expectedDocuments) {
  const lines = transcript.trimEnd().split("\n");
  let documents = 0;
  let elements = 0;
  let texts = 0;
  let results = 0;
  let open = false;
  // validate every emitted row and document boundary
  for (const line of lines) {
    const fields = line.split("\t");
    // validate one document header
    if (fields[0] === "D") {
      assert.equal(open, false);
      assert.equal(fields.length, 4);
      assert.match(fields[1], NAME);
      assert.match(fields[2], /^[01]$/);
      assert.match(fields[3], /^[0-9]+$/);
      documents += 1;
      open = true;
      continue;
    }
    // validate one element projection
    if (fields[0] === "E") {
      assert.equal(open, true);
      assert.equal(fields.length, 9);
      assert.match(fields[1], /^[1-9][0-9]*$/);
      assert.match(fields[2], /^(?:0|[1-9][0-9]*)$/);
      // validate all encoded string or absence fields
      for (const value of fields.slice(3)) {
        assert.ok(value === "-" || HEX.test(value), line);
      }
      elements += 1;
      continue;
    }
    // validate one text projection
    if (fields[0] === "T") {
      assert.equal(open, true);
      assert.equal(fields.length, 4);
      assert.match(fields[1], /^[1-9][0-9]*$/);
      assert.match(fields[2], /^(?:0|[1-9][0-9]*)$/);
      assert.match(fields[3], HEX);
      texts += 1;
      continue;
    }
    // validate one parser result
    if (fields[0] === "R") {
      assert.equal(open, true);
      assert.equal(fields.length, 7);
      assert.match(fields[1], /^[0-9]+$/);
      assert.match(fields[2], /^[0-9]+$/);
      assert.match(fields[3], /^(?:-0|-?[0-9]+(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?|NaN|Infinity|-Infinity)$/i);
      assert.ok(fields[4] === "-" || HEX.test(fields[4]), line);
      assert.ok(fields[5] === "-" || HEX.test(fields[5]), line);
      assert.match(fields[6], /^(?:-|nan|[0-9a-f]{16})$/);
      results += 1;
      continue;
    }
    assert.equal(line, "X");
    assert.equal(fields.length, 1);
    assert.equal(open, true);
    open = false;
  }
  assert.equal(open, false);
  assert.equal(documents, expectedDocuments);
  assert.equal(Buffer.byteLength(transcript) <= MAX_TRANSCRIPT_BYTES, true);
  return Object.freeze({ documents, elements, results, rows: lines.length, texts });
}

// publish one deterministic pinned node transcript
function main() {
  assert.equal(process.execPath, NODE);
  assert.deepEqual(process.argv, [NODE, ORACLE]);
  assert.equal(process.version, NODE_VERSION);
  assert.equal(process.env.TZ, "UTC");
  pinnedFile(NODE, NODE_HASH);
  const applicationSource = sourceFile(SOURCE, SOURCE_HASH);
  const testSource = sourceFile(TEST_SOURCE, TEST_SOURCE_HASH);
  const checkedIn = sourceLiteral(testSource, "fixtureHtml");
  const parseTidalCancellations = compileParser(applicationSource);
  const cases = buildCases(checkedIn);
  const originalNow = Settings.now;
  let transcript;
  try {
    transcript = execute(parseTidalCancellations, cases);
    const repeated = execute(parseTidalCancellations, cases);
    assert.equal(repeated, transcript);
  } finally {
    Settings.now = originalNow;
    Settings.resetCaches();
    // close every retained fixture window
    for (const window of openedWindows) {
      window.close();
    }
  }
  const counts = validateTranscript(transcript, cases.length);
  assert.equal(counts.documents, 8);
  assert.equal(counts.results, 28);
  process.stdout.write(transcript);
}

main();
