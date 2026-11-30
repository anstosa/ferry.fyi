#!/usr/bin/env node

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from "typescript";

const ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../.."
);
const OUTPUT = "rust/src/contract/generated_shared_scalars.rs";

// exact shared declarations currently lacking a generated scalar owner
export const SHARED_SCALAR_BINDINGS = Object.freeze([
  { path: "shared/lib/arrays.ts", name: "Order", kind: "string-enum" },
  {
    path: "shared/lib/projectedTiming.ts",
    name: "EARLY_DEPARTURE_TOLERANCE_SECONDS",
    kind: "number",
  },
  {
    path: "shared/lib/ssrCachePolicy.ts",
    name: "SAILING_DAY_ZONE",
    kind: "string",
  },
  {
    path: "shared/lib/ssrCachePolicy.ts",
    name: "SAILING_DAY_BOUNDARY_HOUR",
    kind: "hour",
  },
  {
    path: "shared/lib/ssrRefreshWindow.ts",
    name: "SSR_REFRESH_WINDOW_ZONE",
    kind: "string",
  },
  {
    path: "shared/lib/ssrRefreshWindow.ts",
    name: "SSR_REFRESH_WINDOW_HOURS",
    kind: "hours",
  },
  {
    path: "shared/lib/tidalCancellationRisk.ts",
    name: "TidalCancellationRisk",
    kind: "required-primitive-interface",
  },
  {
    path: "shared/contracts/fares.ts",
    name: "WsdotFareLineItemResponse",
    kind: "required-primitive-interface",
  },
  {
    path: "shared/contracts/fares.ts",
    name: "WsdotFareTotalResponse",
    kind: "fare-total-interface",
  },
  {
    path: "shared/contracts/fares.ts",
    name: "FareSourceValidation",
    kind: "fare-validation-union",
  },
  {
    path: "shared/contracts/fares.ts",
    name: "WsdotFareEndpointCapability",
    kind: "fare-endpoint",
  },
  {
    path: "shared/contracts/fares.ts",
    name: "WsdotFareCapabilityMetadata",
    kind: "fare-metadata",
  },
  {
    path: "shared/contracts/fares.ts",
    name: "WSDOT_FARE_API_CAPABILITIES",
    kind: "fare-capabilities-value",
  },
  {
    path: "shared/contracts/fares.ts",
    name: "WSDOT_FARE_SERVER_ENV_KEYS",
    kind: "fare-env-keys",
  },
]);

// hash exact canonical source bytes for generated identity
function sha256(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// fail closed instead of inventing a rust carrier for an unsupported declaration
function requireShape(condition, binding, detail) {
  if (!condition) {
    throw new Error(`${binding.path}#${binding.name}: ${detail}`);
  }
}

// parse the original compiler AST without evaluating executable shared code
function sourceFile(sourcePath, text) {
  const source = ts.createSourceFile(
    sourcePath,
    text,
    ts.ScriptTarget.ES2022,
    true,
    ts.ScriptKind.TS
  );
  if (source.parseDiagnostics.length !== 0) {
    throw new Error(`invalid TypeScript syntax in ${sourcePath}`);
  }
  return source;
}

// recognize only explicit exported declarations from the canonical source
function exported(statement) {
  return (
    statement.modifiers?.some(
      (modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword
    ) ?? false
  );
}

// obtain one exact named exported enum, interface, or const declaration
function findDeclaration(source, binding) {
  const matches = [];
  // inspect every top-level declaration without importing or running the module
  for (const statement of source.statements) {
    if (!exported(statement)) continue;
    if (
      (ts.isEnumDeclaration(statement) ||
        ts.isInterfaceDeclaration(statement) ||
        ts.isTypeAliasDeclaration(statement)) &&
      statement.name.text === binding.name
    ) {
      matches.push(statement);
    } else if (ts.isVariableStatement(statement)) {
      for (const declaration of statement.declarationList.declarations) {
        if (
          ts.isIdentifier(declaration.name) &&
          declaration.name.text === binding.name
        ) {
          requireShape(
            (statement.declarationList.flags & ts.NodeFlags.Const) !== 0,
            binding,
            "expected const declaration"
          );
          matches.push(declaration);
        }
      }
    }
  }
  requireShape(
    matches.length === 1,
    binding,
    "expected exactly one exported declaration"
  );
  return matches[0];
}

// rust string literal subset represents only canonical ASCII scalar values
function rustString(value, binding) {
  requireShape(
    typeof value === "string" && /^[\x20-\x7e]*$/.test(value),
    binding,
    "unsupported string literal encoding"
  );
  return JSON.stringify(value);
}

// evaluate the closed integral literal expression domain without executing code
function integralExpression(node, binding) {
  if (ts.isNumericLiteral(node)) {
    const number = Number(node.text);
    requireShape(
      Number.isSafeInteger(number) && number >= 0,
      binding,
      "expected nonnegative safe integer"
    );
    return number;
  }
  if (ts.isParenthesizedExpression(node))
    return integralExpression(node.expression, binding);
  if (
    ts.isBinaryExpression(node) &&
    node.operatorToken.kind === ts.SyntaxKind.AsteriskToken
  ) {
    const value =
      integralExpression(node.left, binding) *
      integralExpression(node.right, binding);
    requireShape(
      Number.isSafeInteger(value),
      binding,
      "integer multiplication is out of range"
    );
    return value;
  }
  throw new Error(
    `${binding.path}#${binding.name}: unsupported numeric expression`
  );
}

// render a string enum while preserving the exact TypeScript literal values
function renderEnum(declaration, binding) {
  requireShape(
    ts.isEnumDeclaration(declaration) && declaration.members.length > 0,
    binding,
    "expected string enum"
  );
  const variants = declaration.members.map((member) => {
    requireShape(
      ts.isIdentifier(member.name) &&
        member.initializer &&
        ts.isStringLiteral(member.initializer),
      binding,
      "expected named string literal member"
    );
    const name =
      member.name.text[0].toUpperCase() +
      member.name.text.slice(1).toLowerCase();
    requireShape(
      /^[A-Z][A-Za-z0-9]*$/.test(name),
      binding,
      "unsupported enum member name"
    );
    return { name, literal: rustString(member.initializer.text, binding) };
  });
  requireShape(
    new Set(variants.map(({ name }) => name)).size === variants.length &&
      new Set(variants.map(({ literal }) => literal)).size === variants.length,
    binding,
    "ambiguous enum representation"
  );
  return [
    "#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]",
    `pub enum ${binding.name} {`,
    ...variants.map(({ name }) => `    ${name},`),
    "}",
    "",
    `impl ${binding.name} {`,
    "    /// Return the canonical TypeScript literal.",
    "    pub const fn as_str(self) -> &'static str {",
    "        match self {",
    ...variants.map(
      ({ name, literal }) => `            Self::${name} => ${literal},`
    ),
    "        }",
    "    }",
    "}",
  ];
}

// map only explicitly supported scalar and required nullable primitive field domains
function primitiveType(node, binding) {
  if (node.kind === ts.SyntaxKind.StringKeyword) return "String";
  if (node.kind === ts.SyntaxKind.NumberKeyword) return "f64";
  if (node.kind === ts.SyntaxKind.BooleanKeyword) return "bool";
  if (ts.isUnionTypeNode(node) && node.types.length === 2) {
    const nonNull = node.types.filter(
      (part) =>
        !(
          ts.isLiteralTypeNode(part) &&
          part.literal.kind === ts.SyntaxKind.NullKeyword
        )
    );
    if (nonNull.length === 1)
      return `Option<${primitiveType(nonNull[0], binding)}>`;
  }
  throw new Error(
    `${binding.path}#${binding.name}: unsupported primitive field type`
  );
}

// preserve acronym boundaries in source-owned Rust field identifiers
function rustField(name) {
  return name
    .replace(/([A-Z])([A-Z][a-z])/g, "$1_$2")
    .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
    .toLowerCase();
}

// preserve required-field semantics; a nullable field is not an optional key
function renderInterface(declaration, binding) {
  requireShape(
    ts.isInterfaceDeclaration(declaration) &&
      !declaration.heritageClauses?.length &&
      !declaration.typeParameters?.length,
    binding,
    "expected concrete interface"
  );
  const fields = declaration.members.map((member) => {
    requireShape(
      ts.isPropertySignature(member) &&
        ts.isIdentifier(member.name) &&
        member.type &&
        !member.questionToken,
      binding,
      "expected required primitive property"
    );
    const name = rustField(member.name.text);
    requireShape(
      /^[a-z][a-z0-9_]*$/.test(name),
      binding,
      "unsupported rust property name"
    );
    return [name, primitiveType(member.type, binding)];
  });
  requireShape(
    new Set(fields.map(([name]) => name)).size === fields.length,
    binding,
    "ambiguous rust property name"
  );
  return [
    "#[derive(Clone, Debug, PartialEq)]",
    `pub struct ${binding.name} {`,
    ...fields.map(([name, type]) => `    pub ${name}: ${type},`),
    "}",
  ];
}

// retain the exact raw fare total's string and numeric literal alternatives
function renderFareTotal(declaration, binding) {
  requireShape(
    ts.isInterfaceDeclaration(declaration) &&
      !declaration.heritageClauses?.length &&
      !declaration.typeParameters?.length,
    binding,
    "expected concrete fare total interface"
  );
  const members = new Map();
  for (const member of declaration.members) {
    requireShape(
      ts.isPropertySignature(member) &&
        ts.isIdentifier(member.name) &&
        member.type &&
        !member.questionToken &&
        !members.has(member.name.text),
      binding,
      "expected unique required fare total field"
    );
    members.set(member.name.text, member.type);
  }
  requireShape(
    members.size === 4 &&
      members.get("Amount")?.kind === ts.SyntaxKind.NumberKeyword &&
      members.get("BriefDescription")?.kind === ts.SyntaxKind.StringKeyword &&
      members.get("Description")?.kind === ts.SyntaxKind.StringKeyword,
    binding,
    "changed fare total field domain"
  );
  const union = members.get("TotalType");
  requireShape(
    union && ts.isUnionTypeNode(union),
    binding,
    "expected fare total literal union"
  );
  const values = union.types.map((part) => {
    requireShape(
      ts.isLiteralTypeNode(part),
      binding,
      "expected fare total literal"
    );
    if (ts.isStringLiteral(part.literal))
      return {
        name: part.literal.text,
        value: rustString(part.literal.text, binding),
        kind: "text",
      };
    const value = integralExpression(part.literal, binding);
    return { name: `Number${value}`, value, kind: "number" };
  });
  requireShape(
    values.map(({ name }) => name).join(",") ===
      "Depart,Either,Return,Total,Number1,Number2,Number3,Number4",
    binding,
    "changed fare total literal domain requires review"
  );
  return [
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub enum WsdotFareTotalType {",
    ...values.map(({ name }) => `    ${name},`),
    "}",
    "",
    "impl WsdotFareTotalType {",
    "    /// Preserve the text form without coercing numeric source values.",
    "    pub const fn as_text(self) -> Option<&'static str> {",
    "        match self {",
    ...values
      .filter(({ kind }) => kind === "text")
      .map(({ name, value }) => `            Self::${name} => Some(${value}),`),
    "            _ => None,",
    "        }",
    "    }",
    "",
    "    /// Preserve the numeric form without coercing text source values.",
    "    pub const fn as_number(self) -> Option<u8> {",
    "        match self {",
    ...values
      .filter(({ kind }) => kind === "number")
      .map(({ name, value }) => `            Self::${name} => Some(${value}),`),
    "            _ => None,",
    "        }",
    "    }",
    "}",
    "",
    "#[derive(Clone, Debug, PartialEq)]",
    `pub struct ${binding.name} {`,
    "    pub amount: f64,",
    "    pub brief_description: String,",
    "    pub description: String,",
    "    pub total_type: WsdotFareTotalType,",
    "}",
  ];
}

// preserve the generic source validation's discriminated success and error cases
function renderFareValidation(declaration, binding) {
  requireShape(
    ts.isTypeAliasDeclaration(declaration) &&
      declaration.typeParameters?.length === 1 &&
      declaration.typeParameters[0].name.text === "T" &&
      !declaration.typeParameters[0].constraint &&
      !declaration.typeParameters[0].default &&
      ts.isUnionTypeNode(declaration.type) &&
      declaration.type.types.length === 2,
    binding,
    "expected generic two-case fare validation union"
  );
  const cases = new Map();
  for (const branch of declaration.type.types) {
    requireShape(
      ts.isTypeLiteralNode(branch) && branch.members.length === 2,
      binding,
      "expected two required validation fields"
    );
    const fields = new Map();
    for (const member of branch.members) {
      requireShape(
        ts.isPropertySignature(member) &&
          ts.isIdentifier(member.name) &&
          member.type &&
          !member.questionToken &&
          !fields.has(member.name.text),
        binding,
        "expected unique validation field"
      );
      fields.set(member.name.text, member.type);
    }
    const ok = fields.get("ok");
    requireShape(
      ok &&
        ts.isLiteralTypeNode(ok) &&
        [ts.SyntaxKind.FalseKeyword, ts.SyntaxKind.TrueKeyword].includes(
          ok.literal.kind
        ),
      binding,
      "expected exact boolean discriminant"
    );
    const success = ok.literal.kind === ts.SyntaxKind.TrueKeyword;
    requireShape(
      !cases.has(success),
      binding,
      "duplicated validation discriminant"
    );
    const value = fields.get(success ? "value" : "errors");
    requireShape(
      value &&
        (success
          ? ts.isTypeReferenceNode(value) &&
            ts.isIdentifier(value.typeName) &&
            value.typeName.text === "T" &&
            !value.typeArguments?.length
          : ts.isArrayTypeNode(value) &&
            value.elementType.kind === ts.SyntaxKind.StringKeyword),
      binding,
      "changed validation payload domain"
    );
    cases.set(success, true);
  }
  return [
    "#[derive(Clone, Debug, PartialEq)]",
    `pub enum ${binding.name}<T> {`,
    "    Invalid { errors: Vec<String> },",
    "    Valid { value: T },",
    "}",
  ];
}

// extract the exact required property types of one closed source object
function requiredTypeFields(node, binding, expected) {
  requireShape(
    node &&
      (ts.isTypeLiteralNode(node) ||
        (ts.isInterfaceDeclaration(node) &&
          !node.heritageClauses?.length &&
          !node.typeParameters?.length)),
    binding,
    "expected source object type"
  );
  const fields = new Map();
  for (const member of node.members) {
    requireShape(
      ts.isPropertySignature(member) &&
        ts.isIdentifier(member.name) &&
        member.type &&
        !member.questionToken &&
        !fields.has(member.name.text),
      binding,
      "expected unique required object property"
    );
    fields.set(member.name.text, member.type);
  }
  requireShape(
    fields.size === expected.length &&
      expected.every((name) => fields.has(name)),
    binding,
    "changed source object properties"
  );
  return fields;
}

// require the exact source literal rather than a broad string type
function requireStringType(node, value, binding) {
  requireShape(
    node &&
      ts.isLiteralTypeNode(node) &&
      ts.isStringLiteral(node.literal) &&
      node.literal.text === value,
    binding,
    "changed literal type requires review"
  );
}

// require an exact canonical named type reference without generic substitution
function requireTypeReference(node, value, binding) {
  requireShape(
    node &&
      ts.isTypeReferenceNode(node) &&
      ts.isIdentifier(node.typeName) &&
      node.typeName.text === value &&
      !node.typeArguments?.length,
    binding,
    "changed named reference requires review"
  );
}

// render the declared provider capability without embedding any credential value
function renderFareEndpoint(declaration, binding) {
  const fields = requiredTypeFields(declaration, binding, [
    "pathTemplate",
    "requiresApiAccessCode",
    "response",
  ]);
  requireShape(
    fields.get("pathTemplate").kind === ts.SyntaxKind.StringKeyword &&
      fields.get("requiresApiAccessCode").kind === ts.SyntaxKind.BooleanKeyword,
    binding,
    "changed endpoint primitive domain"
  );
  const response = fields.get("response");
  requireShape(
    ts.isUnionTypeNode(response) && response.types.length === 3,
    binding,
    "changed endpoint response domain"
  );
  for (const [index, value] of [
    "date",
    "fare-line-items",
    "fare-totals",
  ].entries())
    requireStringType(response.types[index], value, binding);
  return [
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub enum WsdotFareEndpointResponse {",
    "    Date,",
    "    FareLineItems,",
    "    FareTotals,",
    "}",
    "",
    "impl WsdotFareEndpointResponse {",
    "    /// Return the exact source response category.",
    "    pub const fn as_str(self) -> &'static str {",
    "        match self {",
    '            Self::Date => "date",',
    '            Self::FareLineItems => "fare-line-items",',
    '            Self::FareTotals => "fare-totals",',
    "        }",
    "    }",
    "}",
    "",
    "#[derive(Clone, Debug, Eq, PartialEq)]",
    "pub struct WsdotFareEndpointCapability<'a> {",
    "    pub path_template: Cow<'a, str>,",
    "    pub requires_api_access_code: bool,",
    "    pub response: WsdotFareEndpointResponse,",
    "}",
  ];
}

// materialize the exact reviewed single-literal type domain
function renderSingleLiteralType(name, variant, literal, binding) {
  return [
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    `pub enum ${name} {`,
    `    ${variant},`,
    "}",
    "",
    `impl ${name} {`,
    "    /// Return the canonical metadata literal.",
    "    pub const fn as_str(self) -> &'static str {",
    "        match self {",
    `            Self::${variant} => ${rustString(literal, binding)},`,
    "        }",
    "    }",
    "}",
    "",
  ];
}

// render the complete nested capability metadata with closed literal subdomains
function renderFareMetadata(declaration, binding) {
  const fields = requiredTypeFields(declaration, binding, [
    "credential",
    "endpoints",
    "source",
  ]);
  const credential = requiredTypeFields(fields.get("credential"), binding, [
    "environmentKey",
    "exposure",
    "queryParameter",
  ]);
  requireStringType(credential.get("environmentKey"), "WSDOT_API_KEY", binding);
  requireStringType(credential.get("exposure"), "server-only", binding);
  requireStringType(credential.get("queryParameter"), "apiaccesscode", binding);
  requireStringType(fields.get("source"), "wsdot-fares-rest", binding);
  const endpoints = requiredTypeFields(fields.get("endpoints"), binding, [
    "cacheFlushDate",
    "fareLineItems",
    "fareTotals",
  ]);
  for (const type of endpoints.values())
    requireTypeReference(type, "WsdotFareEndpointCapability", binding);
  return [
    ...renderSingleLiteralType(
      "WsdotFareEnvironmentKey",
      "WsdotApiKey",
      "WSDOT_API_KEY",
      binding
    ),
    ...renderSingleLiteralType(
      "WsdotFareCredentialExposure",
      "ServerOnly",
      "server-only",
      binding
    ),
    ...renderSingleLiteralType(
      "WsdotFareQueryParameter",
      "ApiAccessCode",
      "apiaccesscode",
      binding
    ),
    ...renderSingleLiteralType(
      "WsdotFareCapabilitySource",
      "WsdotFaresRest",
      "wsdot-fares-rest",
      binding
    ),
    "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
    "pub struct WsdotFareCredential {",
    "    pub environment_key: WsdotFareEnvironmentKey,",
    "    pub exposure: WsdotFareCredentialExposure,",
    "    pub query_parameter: WsdotFareQueryParameter,",
    "}",
    "",
    "#[derive(Clone, Debug, Eq, PartialEq)]",
    "pub struct WsdotFareEndpoints<'a> {",
    "    pub cache_flush_date: WsdotFareEndpointCapability<'a>,",
    "    pub fare_line_items: WsdotFareEndpointCapability<'a>,",
    "    pub fare_totals: WsdotFareEndpointCapability<'a>,",
    "}",
    "",
    "#[derive(Clone, Debug, Eq, PartialEq)]",
    "pub struct WsdotFareCapabilityMetadata<'a> {",
    "    pub credential: WsdotFareCredential,",
    "    pub endpoints: WsdotFareEndpoints<'a>,",
    "    pub source: WsdotFareCapabilitySource,",
    "}",
  ];
}

// inspect only direct literal properties of a canonical const object
function literalObjectFields(node, binding, expected) {
  requireShape(
    node && ts.isObjectLiteralExpression(node),
    binding,
    "expected direct object literal"
  );
  const fields = new Map();
  for (const member of node.properties) {
    requireShape(
      ts.isPropertyAssignment(member) &&
        ts.isIdentifier(member.name) &&
        !fields.has(member.name.text),
      binding,
      "expected unique literal object property"
    );
    fields.set(member.name.text, member.initializer);
  }
  requireShape(
    fields.size === expected.length &&
      expected.every((name) => fields.has(name)),
    binding,
    "changed capability literal properties"
  );
  return fields;
}

// verify one source string constant without evaluating executable initializers
function requireStringValue(node, value, binding) {
  requireShape(
    node && ts.isStringLiteral(node) && node.text === value,
    binding,
    "changed capability literal value requires review"
  );
}

// emit the actual canonical endpoint capability constant with borrowed source strings
function renderFareCapabilitiesValue(declaration, binding) {
  requireShape(
    ts.isVariableDeclaration(declaration) && declaration.initializer,
    binding,
    "expected capability const"
  );
  requireTypeReference(
    declaration.type,
    "WsdotFareCapabilityMetadata",
    binding
  );
  const fields = literalObjectFields(declaration.initializer, binding, [
    "credential",
    "endpoints",
    "source",
  ]);
  const credential = literalObjectFields(fields.get("credential"), binding, [
    "environmentKey",
    "exposure",
    "queryParameter",
  ]);
  requireStringValue(
    credential.get("environmentKey"),
    "WSDOT_API_KEY",
    binding
  );
  requireStringValue(credential.get("exposure"), "server-only", binding);
  requireStringValue(
    credential.get("queryParameter"),
    "apiaccesscode",
    binding
  );
  requireStringValue(fields.get("source"), "wsdot-fares-rest", binding);
  const endpoints = literalObjectFields(fields.get("endpoints"), binding, [
    "cacheFlushDate",
    "fareLineItems",
    "fareTotals",
  ]);
  const lines = [
    "pub const WSDOT_FARE_API_CAPABILITIES: WsdotFareCapabilityMetadata<'static> =",
    "    WsdotFareCapabilityMetadata {",
    "        credential: WsdotFareCredential {",
    "            environment_key: WsdotFareEnvironmentKey::WsdotApiKey,",
    "            exposure: WsdotFareCredentialExposure::ServerOnly,",
    "            query_parameter: WsdotFareQueryParameter::ApiAccessCode,",
    "        },",
    "        endpoints: WsdotFareEndpoints {",
  ];
  for (const [name, literal, variant, requires] of [
    ["cacheFlushDate", "date", "Date", false],
    ["fareLineItems", "fare-line-items", "FareLineItems", true],
    ["fareTotals", "fare-totals", "FareTotals", true],
  ]) {
    const endpoint = literalObjectFields(endpoints.get(name), binding, [
      "pathTemplate",
      "requiresApiAccessCode",
      "response",
    ]);
    requireStringValue(endpoint.get("response"), literal, binding);
    const template = endpoint.get("pathTemplate");
    requireShape(
      ts.isStringLiteral(template) &&
        template.text.startsWith("/ferries/api/fares/rest/"),
      binding,
      "expected canonical fare endpoint path"
    );
    requireShape(
      endpoint.get("requiresApiAccessCode").kind ===
        (requires ? ts.SyntaxKind.TrueKeyword : ts.SyntaxKind.FalseKeyword),
      binding,
      "changed credential requirement requires review"
    );
    const string = rustString(template.text, binding);
    const inline = `                path_template: Cow::Borrowed(${string}),`;
    lines.push(`            ${rustField(name)}: WsdotFareEndpointCapability {`);
    // preserve rustfmt's line layout for long literal paths
    if (inline.length <= 100) lines.push(inline);
    else
      lines.push(
        "                path_template: Cow::Borrowed(",
        `                    ${string},`,
        "                ),"
      );
    lines.push(
      `                requires_api_access_code: ${requires},`,
      `                response: WsdotFareEndpointResponse::${variant},`,
      "            },"
    );
  }
  return [
    ...lines,
    "        },",
    "        source: WsdotFareCapabilitySource::WsdotFaresRest,",
    "    };",
  ];
}

// emit only the exact reviewed credential configuration key, never a secret value
function renderFareEnvironmentKeys(declaration, binding) {
  requireShape(
    ts.isVariableDeclaration(declaration) &&
      declaration.initializer &&
      ts.isAsExpression(declaration.initializer) &&
      declaration.initializer.type.getText() === "const" &&
      ts.isArrayLiteralExpression(declaration.initializer.expression) &&
      declaration.initializer.expression.elements.length === 1,
    binding,
    "expected exact environment key tuple"
  );
  requireStringValue(
    declaration.initializer.expression.elements[0],
    "WSDOT_API_KEY",
    binding
  );
  return [
    "pub const WSDOT_FARE_SERVER_ENV_KEYS: [WsdotFareEnvironmentKey; 1] =",
    "    [WsdotFareEnvironmentKey::WsdotApiKey];",
  ];
}

// emit one exact constant with its field-specific reviewed Rust scalar domain
function renderConstant(declaration, binding) {
  requireShape(
    ts.isVariableDeclaration(declaration) && declaration.initializer,
    binding,
    "expected const initializer"
  );
  const node = declaration.initializer;
  if (binding.kind === "string") {
    requireShape(
      ts.isStringLiteral(node),
      binding,
      "expected exact string literal"
    );
    return [
      `pub const ${binding.name}: &str = ${rustString(node.text, binding)};`,
    ];
  }
  if (binding.kind === "hours") {
    requireShape(
      ts.isAsExpression(node) &&
        node.type.getText() === "const" &&
        ts.isArrayLiteralExpression(node.expression),
      binding,
      "expected const tuple literal"
    );
    const hours = node.expression.elements.map((element) =>
      integralExpression(element, binding)
    );
    requireShape(
      hours.length > 0 && hours.every((hour) => hour < 24),
      binding,
      "expected local clock hours"
    );
    return [
      `pub const ${binding.name}: [u8; ${hours.length}] = [${hours.join(", ")}];`,
    ];
  }
  const number = integralExpression(node, binding);
  if (binding.kind === "hour") {
    requireShape(number < 24, binding, "expected local clock hour");
    return [`pub const ${binding.name}: u8 = ${number};`];
  }
  requireShape(binding.kind === "number", binding, "unknown scalar mapping");
  return [`pub const ${binding.name}: f64 = ${number}.0;`];
}

// generate deterministic declarations only from their exact canonical TypeScript AST
export function generateSharedScalarContractSource({
  root = ROOT,
  readFile = (filename) => fs.readFileSync(filename, "utf8"),
} = {}) {
  const lines = [
    "// @generated by rust/tools/generate-shared-scalar-contract.mjs; do not edit.",
    "",
    "extern crate alloc;",
    "use alloc::{borrow::Cow, string::String, vec::Vec};",
    "",
  ];
  const sources = new Map();
  const identities = new Set();
  // read each exact canonical source once and pin its bytes
  for (const binding of SHARED_SCALAR_BINDINGS) {
    if (!sources.has(binding.path)) {
      const text = readFile(path.join(root, binding.path));
      const identity = path
        .basename(binding.path, ".ts")
        .replace(/([a-z0-9])([A-Z])/g, "$1_$2")
        .toUpperCase();
      requireShape(
        !identities.has(identity),
        binding,
        "duplicate source identity"
      );
      identities.add(identity);
      sources.set(binding.path, sourceFile(binding.path, text));
      lines.push(
        `pub const ${identity}_SOURCE_SHA256: &str =`,
        `    "${sha256(text)}";`,
        ""
      );
    }
  }
  // emit each explicitly selected binding using its narrow AST mapping
  for (const binding of SHARED_SCALAR_BINDINGS) {
    const declaration = findDeclaration(sources.get(binding.path), binding);
    lines.push(`// Source binding: ${binding.path}#${binding.name}`);
    if (binding.kind === "string-enum")
      lines.push(...renderEnum(declaration, binding));
    else if (binding.kind === "required-primitive-interface")
      lines.push(...renderInterface(declaration, binding));
    else if (binding.kind === "fare-total-interface")
      lines.push(...renderFareTotal(declaration, binding));
    else if (binding.kind === "fare-validation-union")
      lines.push(...renderFareValidation(declaration, binding));
    else if (binding.kind === "fare-endpoint")
      lines.push(...renderFareEndpoint(declaration, binding));
    else if (binding.kind === "fare-metadata")
      lines.push(...renderFareMetadata(declaration, binding));
    else if (binding.kind === "fare-capabilities-value")
      lines.push(...renderFareCapabilitiesValue(declaration, binding));
    else if (binding.kind === "fare-env-keys")
      lines.push(...renderFareEnvironmentKeys(declaration, binding));
    else lines.push(...renderConstant(declaration, binding));
    lines.push("");
  }
  lines.push(
    "#[cfg(test)]",
    '#[path = "generated_shared_scalars_tests.rs"]',
    "mod tests;",
    ""
  );
  return lines.join("\n");
}

// compare or atomically regenerate only the intended generated source file
function main(args) {
  const mode = args[0] ?? "--check";
  if (args.length > 1 || !["--check", "--stdout", "--write"].includes(mode))
    throw new Error(
      "usage: generate-shared-scalar-contract.mjs [--check|--stdout|--write]"
    );
  const source = generateSharedScalarContractSource();
  const destination = path.join(ROOT, OUTPUT);
  if (mode === "--stdout") {
    process.stdout.write(source);
    return;
  }
  if (mode === "--check") {
    if (fs.readFileSync(destination, "utf8") !== source)
      throw new Error("shared scalar contract output is stale");
  } else {
    const temporary = `${destination}.${process.pid}.tmp`;
    fs.writeFileSync(temporary, source, { flag: "wx" });
    fs.renameSync(temporary, destination);
  }
  process.stdout.write(
    `shared scalar contract ${mode === "--check" ? "is current" : "generated"}\n`
  );
}

// importing the pure generator never writes repository state
if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 1;
  }
}
