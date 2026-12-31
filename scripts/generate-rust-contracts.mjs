#!/usr/bin/env node

import crypto from "node:crypto";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";

import ts from "typescript";

import {
  ACCOUNT_EMAIL_VERIFICATION_SCHEMA_FILE,
  accountEmailVerificationSchemaInitializer,
} from "./public-api-schema-authority.mjs";

const REPOSITORY_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  ".."
);
const DEFAULT_PUBLIC_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/publicApiOperations.ts"
);
const DEFAULT_BACKEND_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/backendOperations.ts"
);
const DEFAULT_SHARED_API_SOURCE = path.join(
  REPOSITORY_ROOT,
  "shared/contracts/api.ts"
);
const DEFAULT_OUTPUT = path.join(
  REPOSITORY_ROOT,
  "rust/src/contract/generated.rs"
);

const PUBLIC_REQUIRED_FIELDS = new Set([
  "advertiseInLlms",
  "auth",
  "cache",
  "documentInDataSources",
  "freshness",
  "includeInOpenApi",
  "method",
  "operationId",
  "path",
  "rate",
  "responseClass",
  "summary",
]);
const PUBLIC_JSON_FIELDS = [
  "requestExample",
  "requestSchema",
  "responseExample",
  "responseSchema",
];
const PUBLIC_OPTIONAL_FIELDS = new Set([
  "featureGate",
  "errorStatuses",
  ...PUBLIC_JSON_FIELDS,
]);
const BACKEND_HTTP_FIELDS = new Set([
  "auth",
  "body",
  "effectEvidence",
  "effectIds",
  "effectScope",
  "environment",
  "handlerChain",
  "id",
  "implicitHead",
  "inputType",
  "methods",
  "order",
  "outputType",
  "path",
  "policy",
  "source",
  "status",
  "surface",
]);

const RUST_VARIANTS = {
  auth: new Map([
    ["bearer", "Bearer"],
    ["public", "Public"],
    ["sensitive-id", "SensitiveId"],
  ]),
  cache: new Map([
    ["live-no-store", "LiveNoStore"],
    ["private-no-store", "PrivateNoStore"],
  ]),
  featureGate: new Map([["leaderboards", "Leaderboards"]]),
  method: new Map([
    ["DELETE", "Delete"],
    ["GET", "Get"],
    ["HEAD", "Head"],
    ["POST", "Post"],
  ]),
  rate: new Map([
    ["anonymous-read", "AnonymousRead"],
    ["authenticated", "Authenticated"],
    ["paid-provider", "PaidProvider"],
    ["sensitive-lookup", "SensitiveLookup"],
    ["upstream-refresh", "UpstreamRefresh"],
  ]),
  responseClass: new Map([
    ["collection", "Collection"],
    ["resource", "Resource"],
    ["status", "Status"],
  ]),
};

// report a stable generation error
class GenerationError extends Error {
  constructor(message) {
    super(message);
    this.name = "GenerationError";
  }
}

// unwrap syntax that preserves a value
function unwrapExpression(node) {
  let current = node;
  // remove type-only wrappers
  while (
    ts.isAsExpression(current) ||
    ts.isSatisfiesExpression(current) ||
    ts.isParenthesizedExpression(current) ||
    ts.isTypeAssertionExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

// reject erased top-level types
function assertConcreteType(checker, node, label) {
  const type = checker.getTypeAtLocation(node);
  // fail on compiler widening
  if (type.flags & (ts.TypeFlags.Any | ts.TypeFlags.Unknown)) {
    throw new GenerationError(`${label}: any or unknown is not generatable`);
  }
}

// return a static property name
function propertyName(node, label) {
  // accept identifier keys
  if (ts.isIdentifier(node) || ts.isStringLiteral(node)) {
    return node.text;
  }
  throw new GenerationError(
    `${label}: computed property names are unsupported`
  );
}

// evaluate a closed literal expression
function evaluateLiteral(checker, input, label) {
  assertConcreteType(checker, input, label);
  const node = unwrapExpression(input);
  // statically read schema objects from the exact imported account contract
  if (/^publicApiOperations\[\d+\]\.(?:request|response)Schema$/u.test(label)) {
    const initializer = accountEmailVerificationSchemaInitializer(
      checker,
      node
    );
    // leave unrecognized references to the closed literal rejection
    if (initializer) return evaluateLiteral(checker, initializer, label);
  }
  // read scalar literals
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
    return node.text;
  }
  // read numeric literals
  if (ts.isNumericLiteral(node)) {
    const value = Number(node.text);
    // reject non-finite literals
    if (!Number.isFinite(value)) {
      throw new GenerationError(`${label}: non-finite numbers are unsupported`);
    }
    return value;
  }
  // read keyword literals
  if (node.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (node.kind === ts.SyntaxKind.FalseKeyword) return false;
  if (node.kind === ts.SyntaxKind.NullKeyword) return null;
  // read negative numeric literals
  if (
    ts.isPrefixUnaryExpression(node) &&
    node.operator === ts.SyntaxKind.MinusToken &&
    ts.isNumericLiteral(node.operand)
  ) {
    return -Number(node.operand.text);
  }
  // read literal arrays
  if (ts.isArrayLiteralExpression(node)) {
    return node.elements.map((element, index) =>
      evaluateLiteral(checker, element, `${label}[${index}]`)
    );
  }
  // read literal objects
  if (ts.isObjectLiteralExpression(node)) {
    const result = {};
    // reject non-property object members
    for (const member of node.properties) {
      if (!ts.isPropertyAssignment(member)) {
        throw new GenerationError(
          `${label}: spreads, methods, and shorthand properties are unsupported`
        );
      }
      const key = propertyName(member.name, label);
      // reject duplicate keys
      if (Object.hasOwn(result, key)) {
        throw new GenerationError(`${label}: duplicate property ${key}`);
      }
      result[key] = evaluateLiteral(
        checker,
        member.initializer,
        `${label}.${key}`
      );
    }
    return result;
  }
  throw new GenerationError(
    `${label}: unsupported ${ts.SyntaxKind[node.kind]}; use a closed literal`
  );
}

// find one exported variable declaration
function exportedVariable(sourceFile, name) {
  // inspect top-level declarations
  for (const statement of sourceFile.statements) {
    if (!ts.isVariableStatement(statement)) continue;
    const exported = statement.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    );
    if (!exported) continue;
    // inspect declaration list
    for (const declaration of statement.declarationList.declarations) {
      if (ts.isIdentifier(declaration.name) && declaration.name.text === name) {
        // require an initializer
        if (!declaration.initializer) {
          throw new GenerationError(
            `${name}: exported variable has no initializer`
          );
        }
        return declaration;
      }
    }
  }
  throw new GenerationError(`${sourceFile.fileName}: missing export ${name}`);
}

// find one exported interface declaration
function exportedInterface(sourceFile, name) {
  // inspect top-level declarations
  for (const statement of sourceFile.statements) {
    if (!ts.isInterfaceDeclaration(statement) || statement.name.text !== name) {
      continue;
    }
    const exported = statement.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    );
    // accept only exported authority
    if (exported) return statement;
  }
  throw new GenerationError(`${sourceFile.fileName}: missing export ${name}`);
}

// require a literal array export
function exportedArray(sourceFile, name) {
  const declaration = exportedVariable(sourceFile, name);
  const node = unwrapExpression(declaration.initializer);
  // reject computed arrays
  if (!ts.isArrayLiteralExpression(node)) {
    throw new GenerationError(`${name}: expected a literal array`);
  }
  return { declaration, node };
}

// require exact object keys
function assertObjectFields(value, required, optional, label) {
  const keys = Object.keys(value);
  // reject unexpected keys
  for (const key of keys) {
    if (!required.has(key) && !optional.has(key)) {
      throw new GenerationError(`${label}: unclassified field ${key}`);
    }
  }
  // reject missing keys
  for (const key of required) {
    if (!Object.hasOwn(value, key)) {
      throw new GenerationError(`${label}: missing required field ${key}`);
    }
  }
}

// require a boolean field
function booleanValue(value, label) {
  // reject non-boolean values
  if (typeof value !== "boolean") {
    throw new GenerationError(`${label}: expected a boolean literal`);
  }
  return value;
}

// require a string field
function stringValue(value, label) {
  // reject non-string values
  if (typeof value !== "string") {
    throw new GenerationError(`${label}: expected a string literal`);
  }
  return value;
}

// require a string array field
function stringArray(value, label) {
  // reject non-array values
  if (!Array.isArray(value)) {
    throw new GenerationError(`${label}: expected a string literal array`);
  }
  // validate every element
  value.forEach((entry, index) => stringValue(entry, `${label}[${index}]`));
  return value;
}

// validate a mapped string literal
function mappedVariant(group, value, label) {
  const variant = RUST_VARIANTS[group].get(value);
  // reject unmapped literals
  if (!variant) {
    throw new GenerationError(
      `${label}: unmapped ${group} literal ${JSON.stringify(value)}`
    );
  }
  return variant;
}

// validate one canonical route template
function assertRoutePattern(value, label) {
  // require origin-form patterns without queries
  if (!value.startsWith("/") || value.includes("?") || value.includes("#")) {
    throw new GenerationError(`${label}: expected an absolute path-only route`);
  }
  const parameters = new Set();
  // inspect every non-root segment
  for (const segment of value.split("/").slice(1)) {
    if (segment.length === 0) {
      throw new GenerationError(
        `${label}: empty route segments are unsupported`
      );
    }
    const hasBrace = segment.includes("{") || segment.includes("}");
    // require whole-segment parameters
    if (hasBrace) {
      if (!/^\{[A-Za-z][A-Za-z0-9]*\}$/.test(segment)) {
        throw new GenerationError(
          `${label}: malformed parameter segment ${segment}`
        );
      }
      const parameter = segment.slice(1, -1);
      // reject duplicate parameter names
      if (parameters.has(parameter)) {
        throw new GenerationError(`${label}: duplicate parameter ${parameter}`);
      }
      parameters.add(parameter);
    }
  }
}

// validate unicode for rust source
function assertValidUnicode(value, label) {
  // inspect utf-16 code units
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    // validate high surrogate pairs
    if (code >= 0xd800 && code <= 0xdbff) {
      const next = value.charCodeAt(index + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) {
        throw new GenerationError(`${label}: unpaired high surrogate`);
      }
      index += 1;
    } else if (code >= 0xdc00 && code <= 0xdfff) {
      throw new GenerationError(`${label}: unpaired low surrogate`);
    }
  }
}

// encode a rust string literal
function rustString(value, label) {
  assertValidUnicode(value, label);
  return JSON.stringify(value).replace(
    /\\u([0-9a-fA-F]{4})/g,
    (_match, digits) => `\\u{${digits}}`
  );
}

// validate canonical public operations
function readPublicOperations(checker, sourceFile) {
  const { node } = exportedArray(sourceFile, "publicApiOperations");
  const operations = node.elements.map((element, index) => {
    const label = `publicApiOperations[${index}]`;
    const value = evaluateLiteral(checker, element, label);
    // require object rows
    if (!value || Array.isArray(value) || typeof value !== "object") {
      throw new GenerationError(`${label}: expected an object`);
    }
    assertObjectFields(
      value,
      PUBLIC_REQUIRED_FIELDS,
      PUBLIC_OPTIONAL_FIELDS,
      label
    );
    booleanValue(value.advertiseInLlms, `${label}.advertiseInLlms`);
    booleanValue(value.documentInDataSources, `${label}.documentInDataSources`);
    booleanValue(value.includeInOpenApi, `${label}.includeInOpenApi`);
    stringValue(value.freshness, `${label}.freshness`);
    stringValue(value.operationId, `${label}.operationId`);
    stringValue(value.path, `${label}.path`);
    stringValue(value.summary, `${label}.summary`);
    mappedVariant("auth", value.auth, `${label}.auth`);
    mappedVariant("cache", value.cache, `${label}.cache`);
    mappedVariant("method", value.method, `${label}.method`);
    mappedVariant("rate", value.rate, `${label}.rate`);
    mappedVariant(
      "responseClass",
      value.responseClass,
      `${label}.responseClass`
    );
    // validate optional gates
    if (value.featureGate !== undefined) {
      mappedVariant("featureGate", value.featureGate, `${label}.featureGate`);
    }
    // validate optional json objects
    for (const key of PUBLIC_JSON_FIELDS) {
      const object = value[key];
      // accept only an absent field or a literal object
      if (
        object !== undefined &&
        (!object || Array.isArray(object) || typeof object !== "object")
      ) {
        throw new GenerationError(`${label}.${key}: expected a json object`);
      }
    }
    const statuses = value.errorStatuses;
    // keep only unique individual HTTP error statuses
    if (
      statuses !== undefined &&
      (!Array.isArray(statuses) ||
        statuses.some(
          (status) => !Number.isInteger(status) || status < 400 || status > 599
        ) ||
        new Set(statuses).size !== statuses.length)
    ) {
      throw new GenerationError(
        `${label}.errorStatuses: expected unique HTTP error status integers`
      );
    }
    assertRoutePattern(value.path, `${label}.path`);
    return value;
  });
  const identities = new Set();
  const operationIds = new Set();
  // reject ambiguous public rows
  for (const operation of operations) {
    const identity = `${operation.method} ${operation.path}`;
    if (identities.has(identity)) {
      throw new GenerationError(`publicApiOperations: duplicate ${identity}`);
    }
    if (operationIds.has(operation.operationId)) {
      throw new GenerationError(
        `publicApiOperations: duplicate operationId ${operation.operationId}`
      );
    }
    identities.add(identity);
    operationIds.add(operation.operationId);
  }
  return operations;
}

// prove the backend alias preserves identity
function assertBackendAlias(checker, publicFile, backendFile) {
  const publicDeclaration = exportedVariable(publicFile, "publicApiOperations");
  const backendDeclaration = exportedVariable(
    backendFile,
    "backendPublicApiOperations"
  );
  const initializer = unwrapExpression(backendDeclaration.initializer);
  // require a direct identifier alias
  if (!ts.isIdentifier(initializer)) {
    throw new GenerationError(
      "backendPublicApiOperations: must directly alias publicApiOperations"
    );
  }
  const publicSymbol = checker.getSymbolAtLocation(publicDeclaration.name);
  let backendSymbol = checker.getSymbolAtLocation(initializer);
  // resolve the imported alias
  if (backendSymbol?.flags & ts.SymbolFlags.Alias) {
    backendSymbol = checker.getAliasedSymbol(backendSymbol);
  }
  if (!publicSymbol || !backendSymbol || publicSymbol !== backendSymbol) {
    throw new GenerationError(
      "backendPublicApiOperations: alias does not resolve to canonical publicApiOperations"
    );
  }
}

// read public effect bindings
function readEffectReferences(checker, backendFile, operations) {
  const { node } = exportedArray(
    backendFile,
    "backendPublicApiEffectReferences"
  );
  const effects = new Map();
  // evaluate each effect row
  node.elements.forEach((element, index) => {
    const label = `backendPublicApiEffectReferences[${index}]`;
    const value = evaluateLiteral(checker, element, label);
    assertObjectFields(
      value,
      new Set(["effectIds", "operationId"]),
      new Set(),
      label
    );
    stringValue(value.operationId, `${label}.operationId`);
    stringArray(value.effectIds, `${label}.effectIds`);
    // reject duplicate bindings
    if (effects.has(value.operationId)) {
      throw new GenerationError(`${label}: duplicate ${value.operationId}`);
    }
    effects.set(value.operationId, value.effectIds);
  });
  // require one binding per public row
  for (const operation of operations) {
    if (!effects.has(operation.operationId)) {
      throw new GenerationError(
        `backendPublicApiEffectReferences: missing ${operation.operationId}`
      );
    }
  }
  // reject orphaned bindings
  for (const operationId of effects.keys()) {
    if (
      !operations.some((operation) => operation.operationId === operationId)
    ) {
      throw new GenerationError(
        `backendPublicApiEffectReferences: unknown ${operationId}`
      );
    }
  }
  return effects;
}

// read inventoried health operations
function readHealthOperations(checker, backendFile) {
  const { node } = exportedArray(backendFile, "backendHttpOperations");
  const health = [];
  // inspect each backend row
  node.elements.forEach((element, index) => {
    const unwrapped = unwrapExpression(element);
    // require object rows
    if (!ts.isObjectLiteralExpression(unwrapped)) {
      throw new GenerationError(
        `backendHttpOperations[${index}]: expected an object`
      );
    }
    const surfaceProperty = unwrapped.properties.find(
      (property) =>
        ts.isPropertyAssignment(property) &&
        propertyName(property.name, `backendHttpOperations[${index}]`) ===
          "surface"
    );
    // require a surface discriminator
    if (!surfaceProperty || !ts.isPropertyAssignment(surfaceProperty)) {
      throw new GenerationError(
        `backendHttpOperations[${index}]: missing surface discriminator`
      );
    }
    const surface = evaluateLiteral(
      checker,
      surfaceProperty.initializer,
      `backendHttpOperations[${index}].surface`
    );
    if (surface !== "health") return;
    const label = `backendHttpOperations[${index}]`;
    const value = evaluateLiteral(checker, element, label);
    assertObjectFields(value, BACKEND_HTTP_FIELDS, new Set(), label);
    stringValue(value.auth, `${label}.auth`);
    stringArray(value.effectIds, `${label}.effectIds`);
    stringValue(value.id, `${label}.id`);
    booleanValue(value.implicitHead, `${label}.implicitHead`);
    stringArray(value.methods, `${label}.methods`);
    stringValue(value.path, `${label}.path`);
    stringArray(value.policy, `${label}.policy`);
    assertRoutePattern(value.path, `${label}.path`);
    // validate health methods
    for (const method of value.methods) {
      mappedVariant("method", method, `${label}.methods`);
    }
    health.push(value);
  });
  // require unique health routes
  const identities = new Set();
  for (const operation of health) {
    for (const method of operation.methods) {
      const identity = `${method} ${operation.path}`;
      if (identities.has(identity)) {
        throw new GenerationError(
          `backendHttpOperations: duplicate ${identity}`
        );
      }
      identities.add(identity);
    }
  }
  // keep the executable slice honest
  if (!identities.has("GET /healthz") || !identities.has("GET /readyz")) {
    throw new GenerationError(
      "backendHttpOperations: health slice requires canonical GET /healthz and GET /readyz"
    );
  }
  return health;
}

// read a string constant
function readStringConstant(checker, sourceFile, name) {
  const declaration = exportedVariable(sourceFile, name);
  const value = evaluateLiteral(checker, declaration.initializer, name);
  // reject non-string constants
  if (typeof value !== "string") {
    throw new GenerationError(`${name}: expected a string literal`);
  }
  return value;
}

// validate the required shared wsf status interface
function readWsfStatus(sourceFile) {
  const declaration = exportedInterface(sourceFile, "WSFStatus");
  const fields = new Map();
  // inspect every declared property
  for (const member of declaration.members) {
    if (!ts.isPropertySignature(member) || !member.type) {
      throw new GenerationError(
        "WSFStatus: methods and untyped properties are unsupported"
      );
    }
    const name = propertyName(member.name, "WSFStatus");
    // reject duplicate properties
    if (fields.has(name)) {
      throw new GenerationError(`WSFStatus: duplicate property ${name}`);
    }
    // require exact boolean properties
    if (member.type.kind !== ts.SyntaxKind.BooleanKeyword) {
      throw new GenerationError(`WSFStatus.${name}: expected boolean`);
    }
    fields.set(name, member.questionToken !== undefined);
  }
  const expected = new Map([
    ["coreReady", true],
    ["offline", false],
    ["warming", true],
  ]);
  // require exact names and optionality
  for (const [name, optional] of expected) {
    if (fields.get(name) !== optional) {
      throw new GenerationError(
        `WSFStatus.${name}: expected ${optional ? "optional" : "required"} boolean`
      );
    }
  }
  // reject unclassified properties
  for (const name of fields.keys()) {
    if (!expected.has(name)) {
      throw new GenerationError(`WSFStatus: unclassified field ${name}`);
    }
  }
}

// format a static string slice
function rustStringSlice(values, label) {
  return `&[${values
    .map((value, index) => rustString(value, `${label}[${index}]`))
    .join(", ")}]`;
}

// render one public operation
function renderPublicOperation(operation, effectIds, index) {
  const featureGate =
    operation.featureGate === undefined
      ? "None"
      : `Some(FeatureGate::${mappedVariant(
          "featureGate",
          operation.featureGate,
          `publicApiOperations[${index}].featureGate`
        )})`;
  // retain the complete optional JSON metadata in the runtime carrier
  const renderJsonField = (key) =>
    operation[key] === undefined
      ? "None"
      : `Some(${rustString(JSON.stringify(operation[key]), `publicApiOperations[${index}].${key}`)})`;
  return `    PublicApiOperation {
        advertise_in_llms: ${operation.advertiseInLlms},
        auth: AuthClass::${mappedVariant("auth", operation.auth, "auth")},
        cache: CacheClass::${mappedVariant("cache", operation.cache, "cache")},
        document_in_data_sources: ${operation.documentInDataSources},
        effect_ids: ${rustStringSlice(effectIds, "effectIds")},
        feature_gate: ${featureGate},
        freshness: ${rustString(operation.freshness, "freshness")},
        include_in_open_api: ${operation.includeInOpenApi},
        method: HttpMethod::${mappedVariant("method", operation.method, "method")},
        operation_id: ${rustString(operation.operationId, "operationId")},
        path: ${rustString(operation.path, "path")},
        rate: RateClass::${mappedVariant("rate", operation.rate, "rate")},
        request_example_json: ${renderJsonField("requestExample")},
        request_schema_json: ${renderJsonField("requestSchema")},
        response_class: ResponseClass::${mappedVariant(
          "responseClass",
          operation.responseClass,
          "responseClass"
        )},
        response_example_json: ${renderJsonField("responseExample")},
        response_schema_json: ${renderJsonField("responseSchema")},
        error_statuses: ${operation.errorStatuses === undefined ? "None" : `Some(&[${operation.errorStatuses.join(", ")}])`},
        summary: ${rustString(operation.summary, "summary")},
    }`;
}

// render one health operation
function renderHealthOperation(operation) {
  const methods = operation.methods
    .map(
      (method) =>
        `HttpMethod::${mappedVariant("method", method, "health method")}`
    )
    .join(", ");
  return `    HealthOperation {
        auth: ${rustString(operation.auth, "health auth")},
        effect_ids: ${rustStringSlice(operation.effectIds, "health effectIds")},
        id: ${rustString(operation.id, "health id")},
        implicit_head: ${operation.implicitHead},
        methods: &[${methods}],
        path: ${rustString(operation.path, "health path")},
        policy: ${rustStringSlice(operation.policy, "health policy")},
    }`;
}

// hash canonical source bytes
function sourceHash(filePath) {
  return crypto
    .createHash("sha256")
    .update(fs.readFileSync(filePath))
    .digest("hex");
}

// format compiler diagnostics
function diagnosticText(diagnostic) {
  const message = ts.flattenDiagnosticMessageText(diagnostic.messageText, "\n");
  // include the source location when present
  if (diagnostic.file && diagnostic.start !== undefined) {
    const position = diagnostic.file.getLineAndCharacterOfPosition(
      diagnostic.start
    );
    return `${diagnostic.file.fileName}:${position.line + 1}:${position.character + 1}: ${message}`;
  }
  return message;
}

// build a compiler-checked source model
function createCompiler(publicPath, backendPath, sharedApiPath) {
  const options = {
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    noEmit: true,
    strict: true,
    target: ts.ScriptTarget.ES2022,
  };
  const program = ts.createProgram(
    [publicPath, backendPath, sharedApiPath],
    options
  );
  const diagnostics = ts.getPreEmitDiagnostics(program);
  // fail closed on compiler errors
  if (diagnostics.length > 0) {
    throw new GenerationError(
      `typescript compiler rejected canonical contracts:\n${diagnostics
        .map(diagnosticText)
        .join("\n")}`
    );
  }
  const publicFile = program.getSourceFile(publicPath);
  const backendFile = program.getSourceFile(backendPath);
  const sharedApiFile = program.getSourceFile(sharedApiPath);
  // require every root
  if (!publicFile || !backendFile || !sharedApiFile) {
    throw new GenerationError(
      "typescript compiler did not load all canonical roots"
    );
  }
  return {
    backendFile,
    checker: program.getTypeChecker(),
    publicFile,
    sharedApiFile,
  };
}

// normalize generated rust through the pinned formatter
function formatRustSource(source) {
  const result = spawnSync(
    "rustfmt",
    ["--edition", "2024", "--emit", "stdout"],
    {
      encoding: "utf8",
      input: source,
      maxBuffer: 4 * 1024 * 1024,
    }
  );
  // fail when the formatter cannot run
  if (result.error) {
    throw new GenerationError(`rustfmt failed: ${result.error.message}`);
  }
  // fail when the formatter rejects output
  if (result.status !== 0) {
    throw new GenerationError(
      `rustfmt rejected generated output: ${result.stderr.trim()}`
    );
  }
  return result.stdout;
}

// generate deterministic rust source
export function generateContractSource({
  backendPath = DEFAULT_BACKEND_SOURCE,
  publicPath = DEFAULT_PUBLIC_SOURCE,
  sharedApiPath = DEFAULT_SHARED_API_SOURCE,
} = {}) {
  const resolvedPublicPath = path.resolve(publicPath);
  const resolvedBackendPath = path.resolve(backendPath);
  const resolvedSharedApiPath = path.resolve(sharedApiPath);
  const { backendFile, checker, publicFile, sharedApiFile } = createCompiler(
    resolvedPublicPath,
    resolvedBackendPath,
    resolvedSharedApiPath
  );
  readWsfStatus(sharedApiFile);
  const operations = readPublicOperations(checker, publicFile);
  assertBackendAlias(checker, publicFile, backendFile);
  const effects = readEffectReferences(checker, backendFile, operations);
  const health = readHealthOperations(checker, backendFile);
  const formatVersion = readStringConstant(
    checker,
    backendFile,
    "BACKEND_OPERATIONS_FORMAT_VERSION"
  );
  const semanticHash = readStringConstant(
    checker,
    backendFile,
    "BACKEND_OPERATIONS_SEMANTIC_HASH"
  );
  const manifestVersion = readStringConstant(
    checker,
    backendFile,
    "BACKEND_OPERATIONS_MANIFEST_VERSION"
  );
  // validate canonical version binding
  if (!/^[0-9a-f]{64}$/.test(semanticHash)) {
    throw new GenerationError(
      "BACKEND_OPERATIONS_SEMANTIC_HASH: expected lowercase sha256"
    );
  }
  if (manifestVersion !== `p2-${semanticHash}`) {
    throw new GenerationError(
      "BACKEND_OPERATIONS_MANIFEST_VERSION: must bind the semantic hash"
    );
  }
  const publicRows = operations
    .map((operation, index) =>
      renderPublicOperation(
        operation,
        effects.get(operation.operationId),
        index
      )
    )
    .join(",\n");
  const healthRows = health.map(renderHealthOperation).join(",\n");
  const source = `// @generated by scripts/generate-rust-contracts.mjs; do not edit.

use super::{
    AuthClass, CacheClass, ContractSourceProvenance, FeatureGate, HealthOperation, HttpMethod,
    PublicApiOperation, RateClass, ResponseClass,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfStatus {
    pub core_ready: Option<bool>,
    pub offline: bool,
    pub warming: Option<bool>,
}

pub const SOURCE_PROVENANCE: ContractSourceProvenance = ContractSourceProvenance {
    backend_operations_format_version: ${rustString(formatVersion, "format version")},
    backend_operations_manifest_version: ${rustString(manifestVersion, "manifest version")},
    backend_operations_semantic_hash: ${rustString(semanticHash, "semantic hash")},
    backend_source_sha256: ${rustString(sourceHash(resolvedBackendPath), "backend hash")},
    public_source_sha256: ${rustString(sourceHash(resolvedPublicPath), "public hash")},
    public_schema_source_sha256: ${rustString(sourceHash(path.join(path.dirname(resolvedPublicPath), ACCOUNT_EMAIL_VERIFICATION_SCHEMA_FILE)), "public schema hash")},
    shared_api_source_sha256: ${rustString(sourceHash(resolvedSharedApiPath), "shared api hash")},
};

pub const PUBLIC_API_OPERATIONS: &[PublicApiOperation] = &[
${publicRows},
];

pub const HEALTH_OPERATIONS: &[HealthOperation] = &[
${healthRows},
];
`;
  return formatRustSource(source);
}

// parse the narrow command surface
function parseMode(argv) {
  // default to verification
  if (argv.length === 0) return "check";
  // accept one explicit mode
  if (
    argv.length === 1 &&
    ["--check", "--stdout", "--write"].includes(argv[0])
  ) {
    return argv[0].slice(2);
  }
  throw new GenerationError(
    "usage: node scripts/generate-rust-contracts.mjs [--check|--stdout|--write]"
  );
}

// run the generator command
function main(argv) {
  const mode = parseMode(argv);
  const source = generateContractSource();
  // print without mutation
  if (mode === "stdout") {
    process.stdout.write(source);
    return;
  }
  // write the generated file atomically
  if (mode === "write") {
    fs.mkdirSync(path.dirname(DEFAULT_OUTPUT), { recursive: true });
    const temporary = `${DEFAULT_OUTPUT}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source);
    fs.renameSync(temporary, DEFAULT_OUTPUT);
    process.stdout.write(
      `wrote ${path.relative(REPOSITORY_ROOT, DEFAULT_OUTPUT)}\n`
    );
    return;
  }
  // reject missing or stale output
  if (
    !fs.existsSync(DEFAULT_OUTPUT) ||
    fs.readFileSync(DEFAULT_OUTPUT, "utf8") !== source
  ) {
    throw new GenerationError(
      "rust contract output is stale; run scripts/generate-rust-contracts.mjs --write"
    );
  }
  process.stdout.write("rust contract output is current\n");
}

const isEntrypoint =
  process.argv[1] !== undefined &&
  pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url;
// execute only as a command
if (isEntrypoint) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    process.stderr.write(`generate-rust-contracts: ${message}\n`);
    process.exitCode = 1;
  }
}
