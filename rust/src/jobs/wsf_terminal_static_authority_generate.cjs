#!/usr/bin/env node
"use strict";

const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");

const ROOT = path.resolve(__dirname, "../../..");
const DATA = path.join(ROOT, "shared/data/terminals.json");
const MODEL = path.join(ROOT, "server/models/Terminal.ts");
const OUTPUT = path.join(__dirname, "wsf_terminal_static_authority_data.rs");
const TERMINAL_REQUIRED_KEYS = [
  "abbreviation",
  "aliases",
  "name",
  "popularity",
  "slug",
  "vesselWatchUrl",
];
const TERMINAL_OPTIONAL_KEYS = ["location"];
const LOCATION_KEYS = ["latitude", "longitude", "link", "address"];
const ADDRESS_KEYS = ["line1", "line2", "city", "state", "zip"];

// identify only ordinary JSON objects, never null, arrays, or class instances
const isRecord = (value) =>
  typeof value === "object" &&
  value !== null &&
  !Array.isArray(value) &&
  Object.getPrototypeOf(value) === Object.prototype;

// require the exact supported own-key schema without silently dropping fields
const validateKeys = (value, required, optional, label) => {
  const allowed = new Set([...required, ...optional]);
  // every observed own field must have an explicit Rust representation
  for (const key of Object.keys(value)) {
    if (!allowed.has(key))
      throw new Error(`${label} has unsupported field ${key}`);
  }
  // required fields cannot be inherited or absent
  for (const key of required) {
    if (!Object.hasOwn(value, key))
      throw new Error(`${label} is missing required field ${key}`);
  }
};

// accept one exact JSON string and reject non-string placeholders
const validateString = (value, label) => {
  if (typeof value !== "string") throw new Error(`${label} must be a string`);
};

// accept only finite JSON numbers that Rust can compare without NaN semantics
const validateNumber = (value, label) => {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`${label} must be a finite number`);
  }
};

// validate the complete configured location replacement and nested address
const validateLocation = (location, label) => {
  if (!isRecord(location))
    throw new Error(`${label} must be a non-null object`);
  validateKeys(location, LOCATION_KEYS, [], label);
  validateNumber(location.latitude, `${label}.latitude`);
  validateNumber(location.longitude, `${label}.longitude`);
  validateString(location.link, `${label}.link`);
  if (!isRecord(location.address))
    throw new Error(`${label}.address must be an object`);
  validateKeys(location.address, ADDRESS_KEYS, [], `${label}.address`);
  // four configured address fields are required nonnullable strings
  for (const field of ["city", "line1", "state", "zip"]) {
    validateString(location.address[field], `${label}.address.${field}`);
  }
  // source line2 is the one explicitly nullable configured address field
  if (
    location.address.line2 !== null &&
    typeof location.address.line2 !== "string"
  ) {
    throw new Error(`${label}.address.line2 must be a string or null`);
  }
  // the public wire emits these exact source insertion orders
  if (Object.keys(location).join("|") !== LOCATION_KEYS.join("|")) {
    throw new Error(`${label} has unsupported location field order`);
  }
  if (Object.keys(location.address).join("|") !== ADDRESS_KEYS.join("|")) {
    throw new Error(`${label}.address has unsupported address field order`);
  }
};

// validate one terminal before any field is projected into generated Rust
const validateTerminal = (id, terminal) => {
  if (!/^[1-9][0-9]*$/.test(id))
    throw new Error(`terminal ID ${id} is not canonical`);
  if (!isRecord(terminal)) throw new Error(`terminal ${id} must be an object`);
  validateKeys(
    terminal,
    TERMINAL_REQUIRED_KEYS,
    TERMINAL_OPTIONAL_KEYS,
    `terminal ${id}`
  );
  validateString(terminal.abbreviation, `terminal ${id}.abbreviation`);
  validateString(terminal.name, `terminal ${id}.name`);
  validateString(terminal.slug, `terminal ${id}.slug`);
  validateString(terminal.vesselWatchUrl, `terminal ${id}.vesselWatchUrl`);
  validateNumber(terminal.popularity, `terminal ${id}.popularity`);
  if (!Array.isArray(terminal.aliases))
    throw new Error(`terminal ${id}.aliases must be an array`);
  // every alias is independently escaped into generated Rust
  for (const [index, alias] of terminal.aliases.entries()) {
    validateString(alias, `terminal ${id}.aliases[${index}]`);
  }
  // absent location preserves provider data; present null is an unsupported assignment
  if (Object.hasOwn(terminal, "location"))
    validateLocation(terminal.location, `terminal ${id}.location`);
};

// validate the complete canonical record before generation, trace, or check mode
const validateCatalog = (terminals) => {
  if (!isRecord(terminals))
    throw new Error("terminal catalog must be an object");
  // integer-like keys retain the Object.values source order
  for (const [id, terminal] of Object.entries(terminals))
    validateTerminal(id, terminal);
  return terminals;
};

// escape every Unicode scalar into valid Rust syntax without JSON escape assumptions
const rustString = (value) => {
  validateString(value, "Rust string input");
  let output = '"';
  // walk UTF-16 deliberately so lone surrogates fail closed
  for (let index = 0; index < value.length; index += 1) {
    const first = value.charCodeAt(index);
    let codePoint = first;
    // combine one valid surrogate pair into its scalar
    if (first >= 0xd800 && first <= 0xdbff) {
      const second = value.charCodeAt(index + 1);
      if (!(second >= 0xdc00 && second <= 0xdfff))
        throw new Error("unpaired high surrogate");
      codePoint = 0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00);
      index += 1;
    } else if (first >= 0xdc00 && first <= 0xdfff) {
      throw new Error("unpaired low surrogate");
    }
    // printable ASCII stays readable; all other scalars use Rust Unicode escapes
    if (codePoint === 0x22) output += '\\"';
    else if (codePoint === 0x5c) output += "\\\\";
    else if (codePoint >= 0x20 && codePoint <= 0x7e)
      output += String.fromCodePoint(codePoint);
    else output += `\\u{${codePoint.toString(16)}}`;
  }
  return `${output}"`;
};

// preserve JSON null separately from a present address string
const rustOption = (value) =>
  value === null ? "None" : `Some(${rustString(value)})`;

// emit a complete location replacement instead of merging its nested address
const rustLocation = (location) => {
  // only true absence reaches this branch because present null was rejected
  if (location === undefined) return "None";
  const address = location.address;
  return `Some(GeneratedTerminalLocation {
            latitude: ${location.latitude},
            longitude: ${location.longitude},
            link: ${rustString(location.link)},
            line_one: ${rustOption(address.line1)},
            line_two: ${rustOption(address.line2)},
            city: ${rustOption(address.city)},
            state: ${rustOption(address.state)},
            zip: ${rustOption(address.zip)},
        })`;
};

// return one raw source digest for durable held-artifact provenance
const digest = (bytes) =>
  crypto.createHash("sha256").update(bytes).digest("hex");

// derive the held Rust table from validated JavaScript insertion order
const generate = (terminals, provenance) => {
  validateCatalog(terminals);
  const rows = [];
  // Object.entries retains the same integer-key ordering used by values()
  for (const [id, terminal] of Object.entries(terminals)) {
    const aliasValues = terminal.aliases.map(rustString);
    const inlineAliases = `aliases: &[${aliasValues.join(", ")}],`;
    // match rustfmt's default array width for byte-exact checks
    const aliases =
      inlineAliases.length <= 60
        ? inlineAliases
        : `aliases: &[\n${aliasValues.map((alias) => `            ${alias},`).join("\n")}\n        ],`;
    rows.push(`    GeneratedTerminalOverride {
        id: ${rustString(id)},
        abbreviation: ${rustString(terminal.abbreviation)},
        ${aliases}
        name: ${rustString(terminal.name)},
        popularity: ${terminal.popularity},
        slug: ${rustString(terminal.slug)},
        vessel_watch_url: ${rustString(terminal.vesselWatchUrl)},
        location: ${rustLocation(terminal.location)},
    },`);
  }
  return `// @generated by wsf_terminal_static_authority_generate.cjs; do not edit
// source-sha256 shared/data/terminals.json: ${provenance.data}
// source-sha256 server/models/Terminal.ts: ${provenance.model}
const GENERATED_TERMINAL_OVERRIDES: &[GeneratedTerminalOverride] = &[
${rows.join("\n")}
];
`;
};

// reject drift from Terminal.save's top-level Object.assign contract
const verifyModel = (model) => {
  // both the import and exact top-level assignment are required
  if (
    !model.includes(
      'import TERMINAL_DATA_OVERRIDES from "shared/data/terminals.json"'
    ) ||
    !model.includes("Object.assign(this, TERMINAL_DATA_OVERRIDES[index])")
  ) {
    throw new Error("Terminal.save override contract changed");
  }
};

// summarize validated canonical inputs without provider response data
const trace = (terminals) => {
  validateCatalog(terminals);
  const values = Object.values(terminals);
  return JSON.stringify([
    "terminal-static-authority",
    {
      ids: Object.keys(terminals),
      locations: values.filter((terminal) =>
        Object.hasOwn(terminal, "location")
      ).length,
      aliases: values.reduce(
        (count, terminal) => count + terminal.aliases.length,
        0
      ),
      slugs: values.map((terminal) => terminal.slug),
    },
  ]);
};

// require one adversarial fixture to reject with the named schema fragment
const rejects = (fixture, fragment) => {
  let error;
  // validation failure is successful for an adversarial fixture
  try {
    validateCatalog(fixture);
  } catch (source) {
    error = source;
  }
  if (!(error instanceof Error) || !error.message.includes(fragment)) {
    throw new Error(`fixture did not reject with ${fragment}`);
  }
};

// prove unknown fields, nullish distinction, nested shape, types, and escapes fail closed
const selfTest = () => {
  const base = {
    abbreviation: "T",
    aliases: ["t"],
    name: "Terminal",
    popularity: 0.5,
    slug: "terminal",
    vesselWatchUrl: "https://fixture.test",
  };
  validateCatalog({ 1: { ...base } });
  rejects({ 1: { ...base, extra: true } }, "unsupported field extra");
  rejects({ 1: { ...base, location: null } }, "must be a non-null object");
  const location = {
    latitude: 1,
    longitude: 2,
    link: "https://fixture.test/location",
    address: {
      line1: "Line",
      line2: null,
      city: "City",
      state: "WA",
      zip: "00000",
    },
  };
  validateCatalog({ 1: { ...base, location } });
  rejects(
    { 1: { ...base, location: { address: location.address, ...location } } },
    "unsupported location field order"
  );
  rejects(
    { 1: { ...base, location: { ...location, extra: true } } },
    "unsupported field extra"
  );
  rejects(
    {
      1: {
        ...base,
        location: {
          ...location,
          address: { ...location.address, extra: "lost" },
        },
      },
    },
    "unsupported field extra"
  );
  const { zip: _missingZip, ...addressWithoutZip } = location.address;
  rejects(
    {
      1: {
        ...base,
        location: { ...location, address: addressWithoutZip },
      },
    },
    "missing required field zip"
  );
  rejects(
    {
      1: {
        ...base,
        location: { ...location, address: { ...location.address, line2: 7 } },
      },
    },
    "line2 must be a string or null"
  );
  // Unicode, control characters, quotes, and backslashes must use valid Rust escapes
  if (rustString('A\n"\\é😀') !== '"A\\u{a}\\"\\\\\\u{e9}\\u{1f600}"') {
    throw new Error("Rust string escaping regression");
  }
  let surrogateError;
  // a lone UTF-16 surrogate cannot become a Rust Unicode scalar
  try {
    rustString("\ud800");
  } catch (source) {
    surrogateError = source;
  }
  if (!(surrogateError instanceof Error))
    throw new Error("unpaired surrogate was accepted");
};

const dataBytes = fs.readFileSync(DATA);
const modelBytes = fs.readFileSync(MODEL);
const terminals = JSON.parse(dataBytes.toString("utf8"));
const model = modelBytes.toString("utf8");
const provenance = { data: digest(dataBytes), model: digest(modelBytes) };
verifyModel(model);
selfTest();
const generated = generate(terminals, provenance);
const mode = process.argv[2];
// --write is the only mode that mutates the held generated artifact
if (mode === "--write") fs.writeFileSync(OUTPUT, generated, "utf8");
else if (mode === "--check") {
  // provenance participates in exact text equality, so either source drift rejects
  if (fs.readFileSync(OUTPUT, "utf8") !== generated)
    throw new Error("held terminal data is stale");
} else if (mode === "--trace") process.stdout.write(`${trace(terminals)}\n`);
else if (mode === "--self-test")
  process.stdout.write("terminal static generator self-test passed\n");
else if (mode === undefined) process.stdout.write(generated);
else throw new Error(`unsupported mode ${mode}`);
