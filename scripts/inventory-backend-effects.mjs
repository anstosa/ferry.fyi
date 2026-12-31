/* global console, process */
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const FORMAT_VERSION = 1;
const DEFAULT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  ".."
);
const GENERATED_PATHS = {
  effects: "docs/backend-inventory/effects.json",
  markdown: "docs/backend-inventory/persistence-effects.md",
  persistence: "docs/backend-inventory/persistence.json",
  currentPersistence: "docs/backend-inventory/persistence-current.json",
  schemaComparison: "docs/backend-inventory/schema-comparison.json",
};
const MIGRATION_DIRECTORY = "server/migrations";
// match the direct candidates of sequelize-cli 6.6.5 and umzug 2.3.0
const MIGRATION_FILENAME = /^(?!.*\.d\.ts$).*\.(cjs|js|cts|ts)$/u;
const MODEL_DIRECTORY = "server/models";
const SERVER_DIRECTORY = "server";
const LEDGER_PATH = "server/contracts/backendEffects.ts";
const OPERATION_LEDGER_PATH = "shared/contracts/backendOperations.ts";
const REVIEWED_SOURCE_HASHES_PATH =
  "tests/fixtures/backend-effects/reviewed-source-hashes.json";
const P1_OBSERVED_SCHEMA_PATH =
  "tests/fixtures/backend-effects/observed-schema.json";
const P1_OBSERVED_SCHEMA_SHA256 =
  "550d81d171a9196eb633239dd5a21e77131e1b67041a0373fc63b652f0454abc";
// hashJson of ordered path and raw hashes for the 61 migrations captured with scripts/capture-schema-baseline.cjs
const P1_MIGRATION_INPUTS_SHA256 =
  "97bedb6a51c008cad6691a6af1d84767b7f46e9fdfb06126b7dff7e54055b248";
const HISTORICAL_PERSISTENCE_SHA256 =
  "3c66ee4697b5a0c5aa6d25c17798cc9e3b568b0ab8abfa3d784fe7099b309a65";
const NOTIFICATION_EXTENSION_PATH =
  "tests/fixtures/backend-effects/notification-schema-extension.json";
const NOTIFICATION_QUARANTINE_PATH =
  "tests/fixtures/backend-effects/notification-target-quarantine-schema.json";
const TICKET_EMAIL_NOTICE_SCHEMA_PATH =
  "tests/fixtures/backend-effects/ticket-email-notice-schema-extension.json";

const DB_READ_METHODS = new Set([
  "count",
  "findAll",
  "findAndCountAll",
  "findByPk",
  "findOne",
  "max",
  "min",
  "sum",
]);
const DB_WRITE_METHODS = new Set([
  "bulkCreate",
  "create",
  "decrement",
  "destroy",
  "findOrCreate",
  "increment",
  "save",
  "truncate",
  "update",
  "upsert",
]);
const FS_MODULES = new Set([
  "fs",
  "fs/promises",
  "node:fs",
  "node:fs/promises",
]);
const PROCESS_MODULES = new Set(["child_process", "node:child_process"]);
const PROCESS_RUNTIME_MODULES = new Set(["node:process", "process"]);
const NATIVE_HTTP_MODULES = new Set([
  "http",
  "https",
  "node:http",
  "node:https"
]);
const OUTBOUND_HTTP_MODULES = new Set([...NATIVE_HTTP_MODULES, "undici"]);
const WORKER_MODULES = new Set(["worker_threads", "node:worker_threads"]);
const TIMER_MODULES = new Set([
  "node-schedule",
  "node:timers",
  "node:timers/promises",
  "timers",
  "timers/promises",
]);
const FS_METHODS = new Set([
  "access",
  "accessSync",
  "appendFile",
  "appendFileSync",
  "chmod",
  "chmodSync",
  "chown",
  "chownSync",
  "close",
  "closeSync",
  "cp",
  "cpSync",
  "copyFile",
  "copyFileSync",
  "createReadStream",
  "createWriteStream",
  "fdatasync",
  "fdatasyncSync",
  "existsSync",
  "fchmod",
  "fchmodSync",
  "fchown",
  "fchownSync",
  "fstat",
  "fstatSync",
  "fsync",
  "fsyncSync",
  "ftruncate",
  "ftruncateSync",
  "futimes",
  "futimesSync",
  "link",
  "linkSync",
  "lstat",
  "lstatSync",
  "mkdir",
  "mkdirSync",
  "mkdtemp",
  "mkdtempSync",
  "open",
  "openSync",
  "opendir",
  "opendirSync",
  "read",
  "readFile",
  "readFileSync",
  "readSync",
  "readlink",
  "readlinkSync",
  "readdir",
  "readdirSync",
  "readv",
  "readvSync",
  "realpath",
  "realpathSync",
  "rename",
  "renameSync",
  "rm",
  "rmSync",
  "rmdir",
  "rmdirSync",
  "stat",
  "statSync",
  "symlink",
  "symlinkSync",
  "truncate",
  "truncateSync",
  "unlink",
  "unlinkSync",
  "utimes",
  "utimesSync",
  "watch",
  "watchFile",
  "unwatchFile",
  "write",
  "writeFile",
  "writeFileSync",
  "writeSync",
  "writev",
  "writevSync",
]);
const FILE_HANDLE_METHODS = new Set([
  "appendFile",
  "chmod",
  "chown",
  "close",
  "createReadStream",
  "createWriteStream",
  "datasync",
  "read",
  "readFile",
  "readLines",
  "readableWebStream",
  "readv",
  "stat",
  "sync",
  "truncate",
  "utimes",
  "write",
  "writeFile",
  "writev",
]);
const PROCESS_METHODS = new Set([
  "exec",
  "execFile",
  "execFileSync",
  "execSync",
  "fork",
  "spawn",
  "spawnSync",
]);
const OUTBOUND_HTTP_METHODS = new Set([
  "connect",
  "fetch",
  "get",
  "pipeline",
  "request",
  "stream",
]);
const PROCESS_RUNTIME_METHODS = new Set(["exit", "kill"]);
const TIMER_METHODS = new Set([
  "clearImmediate",
  "clearInterval",
  "clearTimeout",
  "setImmediate",
  "setInterval",
  "setTimeout",
  "scheduleJob",
]);
const TELEMETRY_METHODS = new Set([
  "captureException",
  "captureMessage",
  "debug",
  "error",
  "fatal",
  "info",
  "log",
  "metric",
  "recordException",
  "trace",
  "warn",
]);
const CACHE_METHODS = new Set(["delete", "get", "purge", "set"]);
const PROVIDER_MODULE_PREFIXES = ["@aws-sdk/", "firebase-admin", "openai"];

// hashes canonical json
function hashJson(value) {
  return crypto
    .createHash("sha256")
    .update(stableStringify(value))
    .digest("hex");
}

// sorts object keys recursively
function canonicalize(value) {
  // preserve array order
  if (Array.isArray(value)) {
    return value.map(canonicalize);
  }
  // sort plain objects
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value)
        .sort(([left], [right]) => left.localeCompare(right))
        .map(([key, child]) => [key, canonicalize(child)])
    );
  }
  return value;
}

// renders canonical json
function stableStringify(value) {
  return `${JSON.stringify(canonicalize(value), null, 2)}\n`;
}

// converts absolute paths to repository paths
function relativePath(root, absolutePath) {
  return path.relative(root, absolutePath).split(path.sep).join("/");
}

// rejects linked ancestors and requires one exact repository path kind
function requireRepositoryPath(root, relative, kind) {
  const normalized = path.normalize(relative);
  // keep every inspected component inside the supplied repository root
  if (
    path.isAbsolute(relative) ||
    normalized === ".." ||
    normalized.startsWith(`..${path.sep}`)
  ) {
    throw new Error(`Unsupported backend inventory path: ${relative}`);
  }
  const components = normalized.split(path.sep).filter(Boolean);
  let current = path.resolve(root);
  // inspect each component without following a link
  for (const [index, component] of components.entries()) {
    current = path.join(current, component);
    const repositoryPath = relativePath(root, current);
    const status = fs.lstatSync(current);
    // never let a source or evidence identity redirect elsewhere
    if (status.isSymbolicLink()) {
      throw new Error(
        `Unsupported backend inventory symlink: ${repositoryPath}`
      );
    }
    const final = index === components.length - 1;
    // every ancestor must be a real directory
    if (!final && !status.isDirectory()) {
      throw new Error(
        `Unsupported backend inventory non-directory ancestor: ${repositoryPath}`
      );
    }
    // require the requested final path identity
    if (
      final &&
      ((kind === "directory" && !status.isDirectory()) ||
        (kind === "file" && !status.isFile()))
    ) {
      throw new Error(
        `Unsupported backend inventory non-regular ${kind}: ${repositoryPath}`
      );
    }
  }
  return path.join(root, normalized);
}

// reads an explicit source or receipt only after checking every path component
function readRepositoryFile(root, relative, encoding) {
  return fs.readFileSync(
    requireRepositoryPath(root, relative, "file"),
    encoding
  );
}

// walks source files without a file allowlist
function walkFiles(root, directory, predicate) {
  const files = [];
  requireRepositoryPath(root, relativePath(root, directory), "directory");
  // visit every directory entry
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    const entryPath = path.join(directory, entry.name);
    const repositoryPath = relativePath(root, entryPath);
    const status = fs.lstatSync(entryPath);
    // links are membership changes even when their names have no source extension
    if (status.isSymbolicLink()) {
      throw new Error(
        `Unsupported backend inventory symlink: ${repositoryPath}`
      );
    }
    // recurse into directories
    if (status.isDirectory()) {
      files.push(...walkFiles(root, entryPath, predicate));
      continue;
    }
    // retain only real regular files that match the requested source family
    if (status.isFile() && predicate(entryPath)) {
      files.push(entryPath);
      continue;
    }
    // reject every fifo, socket, or device before any source walk can skip it
    if (!status.isFile()) {
      throw new Error(
        `Unsupported backend inventory non-regular source: ${repositoryPath}`
      );
    }
  }
  return files.sort((left, right) => left.localeCompare(right));
}

// unwraps type-only expression wrappers
function unwrapExpression(node) {
  let current = node;
  // strip wrappers emitted in data declarations
  while (
    ts.isAsExpression(current) ||
    ts.isParenthesizedExpression(current) ||
    ts.isSatisfiesExpression(current) ||
    ts.isTypeAssertionExpression(current)
  ) {
    current = current.expression;
  }
  return current;
}

// evaluates data-only literals
function evaluateLiteral(node, sourceFile) {
  const value = unwrapExpression(node);
  // decode primitives
  if (ts.isStringLiteralLike(value) || ts.isNumericLiteral(value)) {
    return ts.isNumericLiteral(value) ? Number(value.text) : value.text;
  }
  // decode keywords
  if (value.kind === ts.SyntaxKind.TrueKeyword) return true;
  if (value.kind === ts.SyntaxKind.FalseKeyword) return false;
  if (value.kind === ts.SyntaxKind.NullKeyword) return null;
  // decode arrays
  if (ts.isArrayLiteralExpression(value)) {
    return value.elements.map((element) =>
      evaluateLiteral(element, sourceFile)
    );
  }
  // decode objects
  if (ts.isObjectLiteralExpression(value)) {
    const result = {};
    // decode every property
    for (const property of value.properties) {
      // require explicit data properties
      if (!ts.isPropertyAssignment(property)) {
        throw new Error(
          `Unsupported ledger property at ${sourceFile.fileName}:${sourceFile.getLineAndCharacterOfPosition(property.getStart()).line + 1}`
        );
      }
      const name =
        ts.isIdentifier(property.name) || ts.isStringLiteralLike(property.name)
          ? property.name.text
          : undefined;
      // require static keys
      if (!name) {
        throw new Error(`Unsupported ledger key in ${sourceFile.fileName}`);
      }
      result[name] = evaluateLiteral(property.initializer, sourceFile);
    }
    return result;
  }
  throw new Error(
    `Unsupported non-data ledger expression '${value.getText(sourceFile)}'`
  );
}

// loads the canonical data-only ledger through the compiler AST
function loadLedger(root) {
  const ledgerFile = requireRepositoryPath(root, LEDGER_PATH, "file");
  const sourceText = fs.readFileSync(ledgerFile, "utf8");
  const sourceFile = ts.createSourceFile(
    ledgerFile,
    sourceText,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
  let initializer;
  // find the single exported ledger declaration
  for (const statement of sourceFile.statements) {
    // inspect variable statements only
    if (!ts.isVariableStatement(statement)) continue;
    // inspect each declaration
    for (const declaration of statement.declarationList.declarations) {
      // select the canonical ledger
      if (
        ts.isIdentifier(declaration.name) &&
        declaration.name.text === "backendEffectInventory"
      ) {
        initializer = declaration.initializer;
      }
    }
  }
  // fail closed when the authority is missing
  if (!initializer) {
    throw new Error(`Missing backendEffectInventory in ${LEDGER_PATH}`);
  }
  return evaluateLiteral(initializer, sourceFile);
}

// loads literal operation rows without importing application code
function loadOperationEffects(root) {
  const operationFile = requireRepositoryPath(
    root,
    OPERATION_LEDGER_PATH,
    "file"
  );
  const sourceText = fs.readFileSync(operationFile, "utf8");
  const sourceFile = ts.createSourceFile(
    operationFile,
    sourceText,
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TS
  );
  const requested = new Set([
    "backendHttpOperations",
    "backendJobDefinitions",
    "backendPublicApiEffectReferences",
    "backendRouteGuards",
  ]);
  const operations = [];
  let manifestVersion;
  // inspect every exported variable statement
  for (const statement of sourceFile.statements) {
    if (!ts.isVariableStatement(statement)) continue;
    // inspect every variable declaration
    for (const declaration of statement.declarationList.declarations) {
      // capture the content-addressed join version
      if (
        ts.isIdentifier(declaration.name) &&
        declaration.name.text === "BACKEND_OPERATIONS_MANIFEST_VERSION" &&
        declaration.initializer
      ) {
        manifestVersion = evaluateLiteral(declaration.initializer, sourceFile);
        continue;
      }
      if (
        !ts.isIdentifier(declaration.name) ||
        !requested.has(declaration.name.text) ||
        !declaration.initializer
      )
        continue;
      const rows = evaluateLiteral(declaration.initializer, sourceFile);
      // record each data-only operation row
      for (const row of rows) {
        operations.push({
          effectIds: row.effectIds,
          id: row.id ?? row.operationId,
          kind:
            declaration.name.text === "backendJobDefinitions"
              ? "job"
              : declaration.name.text === "backendRouteGuards"
                ? "route-guard"
                : "http",
        });
      }
      requested.delete(declaration.name.text);
    }
  }
  // fail closed when either canonical collection is absent
  if (requested.size > 0) {
    throw new Error(
      `Missing operation collections: ${[...requested].join(", ")}`
    );
  }
  // require the versioned operation authority
  if (!manifestVersion) {
    throw new Error("Missing BACKEND_OPERATIONS_MANIFEST_VERSION");
  }
  return {
    manifestVersion,
    operations: operations.sort((left, right) =>
      left.id.localeCompare(right.id)
    ),
  };
}

// returns an enclosing stable symbol name
function enclosingSymbol(node, sourceFile) {
  let current = node;
  // climb to a named declaration or callback assignment
  while (current && current !== sourceFile) {
    if (
      (ts.isFunctionDeclaration(current) ||
        ts.isClassDeclaration(current) ||
        ts.isMethodDeclaration(current)) &&
      current.name
    ) {
      return current.name.getText(sourceFile);
    }
    if (
      (ts.isArrowFunction(current) || ts.isFunctionExpression(current)) &&
      current.parent
    ) {
      const parent = current.parent;
      // use variable or property names
      if (ts.isVariableDeclaration(parent) && ts.isIdentifier(parent.name))
        return parent.name.text;
      if (ts.isPropertyAssignment(parent))
        return parent.name.getText(sourceFile).replace(/["']/g, "");
      if (ts.isCallExpression(parent)) {
        const callbackName =
          calledName(parent) ?? parent.expression.getText(sourceFile);
        let outer = parent.parent;
        // find the owning named function
        while (outer && outer !== sourceFile) {
          if (
            (ts.isFunctionDeclaration(outer) ||
              ts.isMethodDeclaration(outer)) &&
            outer.name
          ) {
            return `${outer.name.getText(sourceFile)} > ${callbackName} callback`;
          }
          if (
            (ts.isArrowFunction(outer) || ts.isFunctionExpression(outer)) &&
            ts.isVariableDeclaration(outer.parent) &&
            ts.isIdentifier(outer.parent.name)
          ) {
            return `${outer.parent.name.text} > ${callbackName} callback`;
          }
          outer = outer.parent;
        }
        return `${callbackName} callback`;
      }
    }
    current = current.parent;
  }
  return "<module>";
}

// records one normalized effect site
function addSite(sites, root, sourceFile, node, kind, detail) {
  const location = sourceFile.getLineAndCharacterOfPosition(
    node.getStart(sourceFile)
  );
  sites.push({
    column: location.character + 1,
    detail,
    kind,
    line: location.line + 1,
    path: relativePath(root, sourceFile.fileName),
    symbol: enclosingSymbol(node, sourceFile),
  });
}

// returns an invoked member name
function calledName(call) {
  const expression = call.expression;
  // decode property calls
  if (ts.isPropertyAccessExpression(expression)) return expression.name.text;
  // decode string-keyed element calls
  if (
    ts.isElementAccessExpression(expression) &&
    expression.argumentExpression &&
    ts.isStringLiteral(expression.argumentExpression)
  ) {
    return expression.argumentExpression.text;
  }
  // decode direct calls
  if (ts.isIdentifier(expression)) return expression.text;
  return undefined;
}

// creates one module provenance registry
function createImportRegistry() {
  return { named: new Map(), namespaces: new Set() };
}

// returns a static require or import module name
function loadedModuleName(node) {
  let current = node ? unwrapExpression(node) : undefined;
  // unwrap awaited dynamic imports
  while (current && ts.isAwaitExpression(current)) {
    current = unwrapExpression(current.expression);
  }
  // require or dynamic import guard
  if (
    !current ||
    !ts.isCallExpression(current) ||
    current.arguments.length !== 1 ||
    !ts.isStringLiteral(current.arguments[0])
  ) {
    return undefined;
  }
  // accept static module loaders only
  if (
    (ts.isIdentifier(current.expression) &&
      current.expression.text === "require") ||
    current.expression.kind === ts.SyntaxKind.ImportKeyword
  ) {
    return current.arguments[0].text;
  }
  return undefined;
}

// records local bindings with their original exported names
function captureBindingName(name, registry) {
  // destructure named exports with alias provenance
  if (ts.isObjectBindingPattern(name)) {
    // retain every direct destructured export
    for (const element of name.elements) {
      // ignore rest and nested patterns without a stable export name
      if (element.dotDotDotToken || !ts.isIdentifier(element.name)) continue;
      const importedName = element.propertyName
        ? element.propertyName.getText().replace(/["']/g, "")
        : element.name.text;
      registry.named.set(element.name.text, importedName);
    }
    return;
  }
  // a whole-module binding is namespace-like
  if (ts.isIdentifier(name)) registry.namespaces.add(name.text);
}

// records one static import clause
function captureImportClause(clause, registry) {
  // default imports expose the module namespace for Node built-ins
  if (clause.name) registry.namespaces.add(clause.name.text);
  // no named binding guard
  if (!clause.namedBindings) return;
  // retain namespace imports
  if (ts.isNamespaceImport(clause.namedBindings)) {
    registry.namespaces.add(clause.namedBindings.name.text);
    return;
  }
  // retain imported-to-local alias provenance
  for (const element of clause.namedBindings.elements) {
    registry.named.set(
      element.name.text,
      element.propertyName?.text ?? element.name.text
    );
  }
}

// returns the original imported method for a call expression
function importedMethodName(expression, registry) {
  // direct named import or alias
  if (ts.isIdentifier(expression)) return registry.named.get(expression.text);
  const expressionText = expression.getText();
  const rootIdentifier = expressionText.split(/[.[]/, 1)[0];
  // namespace member guard
  if (
    !registry.namespaces.has(rootIdentifier) &&
    !registry.named.has(rootIdentifier)
  ) {
    return undefined;
  }
  // retain property members
  if (ts.isPropertyAccessExpression(expression)) return expression.name.text;
  // retain string-keyed members
  if (
    ts.isElementAccessExpression(expression) &&
    expression.argumentExpression &&
    ts.isStringLiteral(expression.argumentExpression)
  ) {
    return expression.argumentExpression.text;
  }
  return undefined;
}

// checks a call against one provenance-aware method family
function isImportedMethod(call, registry, methods) {
  const importedName = importedMethodName(call.expression, registry);
  return Boolean(importedName && methods.has(importedName));
}

// returns a process lifecycle method with globalThis support
function runtimeProcessMethodName(expression, registry) {
  const expressionText = expression.getText();
  // resolve explicit global process access
  if (/^globalThis\.process(?:\.|\[)/.test(expressionText)) {
    if (ts.isPropertyAccessExpression(expression)) return expression.name.text;
    // resolve string-keyed global process access
    if (
      ts.isElementAccessExpression(expression) &&
      expression.argumentExpression &&
      ts.isStringLiteral(expression.argumentExpression)
    ) {
      return expression.argumentExpression.text;
    }
  }
  return importedMethodName(expression, registry);
}

// checks direct global or imported outbound transport references
function isDirectTransportReference(node, aliases, registry) {
  const value = unwrapExpression(node);
  // resolve global and local aliases
  if (ts.isIdentifier(value)) return aliases.has(value.text);
  // resolve globalThis fetch
  if (value.getText() === "globalThis.fetch") return true;
  const importedName = importedMethodName(value, registry);
  return Boolean(importedName && OUTBOUND_HTTP_METHODS.has(importedName));
}

// checks whether an expression can evaluate to a transport function
function containsTransportReference(node, aliases, registry) {
  const value = unwrapExpression(node);
  // direct transport guard
  if (isDirectTransportReference(value, aliases, registry)) return true;
  // function bodies are not transport values
  if (ts.isArrowFunction(value) || ts.isFunctionExpression(value)) return false;
  // a bound transport remains a transport
  if (
    ts.isCallExpression(value) &&
    ts.isPropertyAccessExpression(value.expression) &&
    value.expression.name.text === "bind"
  ) {
    return containsTransportReference(
      value.expression.expression,
      aliases,
      registry
    );
  }
  // transport calls return responses rather than transports
  if (ts.isCallExpression(value) || ts.isNewExpression(value)) return false;
  let found = false;
  // conservatively inspect composite expressions
  ts.forEachChild(value, (child) => {
    // stop after the first transport reference
    if (!found) found = containsTransportReference(child, aliases, registry);
  });
  return found;
}

// collects every identifier introduced by a binding pattern
function bindingIdentifiers(name) {
  const identifiers = [];
  // retain direct identifiers
  if (ts.isIdentifier(name)) return [name.text];
  // retain nested destructured identifiers
  if (ts.isObjectBindingPattern(name) || ts.isArrayBindingPattern(name)) {
    for (const element of name.elements) {
      // skip omitted array elements
      if (!ts.isBindingElement(element)) continue;
      identifiers.push(...bindingIdentifiers(element.name));
    }
  }
  return identifiers;
}

// checks a direct fetch function type without traversing object members
function isFetchFunctionType(node, sourceFile) {
  // missing type guard
  if (!node) return false;
  // unwrap parenthesized types
  if (ts.isParenthesizedTypeNode(node))
    return isFetchFunctionType(node.type, sourceFile);
  // accept direct type queries only
  if (ts.isTypeQueryNode(node))
    return node.exprName.getText(sourceFile) === "fetch";
  // inspect only union and intersection alternatives
  if (ts.isUnionTypeNode(node) || ts.isIntersectionTypeNode(node))
    return node.types.some((type) => isFetchFunctionType(type, sourceFile));
  return false;
}

// captures global fetch aliases and typed injected transports
function captureTransportProvenance(sourceFile, aliases, registry) {
  let changed = true;
  // converge alias chains independent of declaration order
  while (changed) {
    const before = aliases.size;
    const visit = (node) => {
      // capture typed transport parameters
      if (ts.isParameter(node) && isFetchFunctionType(node.type, sourceFile)) {
        for (const identifier of bindingIdentifiers(node.name))
          aliases.add(identifier);
      }
      // capture defaulted destructured bindings
      if (
        ts.isBindingElement(node) &&
        node.initializer &&
        containsTransportReference(node.initializer, aliases, registry)
      ) {
        for (const identifier of bindingIdentifiers(node.name))
          aliases.add(identifier);
      }
      // capture initialized aliases and composite transport choices
      if (
        ts.isVariableDeclaration(node) &&
        node.initializer &&
        containsTransportReference(node.initializer, aliases, registry)
      ) {
        for (const identifier of bindingIdentifiers(node.name))
          aliases.add(identifier);
      }
      // capture later direct alias assignments
      if (
        ts.isBinaryExpression(node) &&
        node.operatorToken.kind === ts.SyntaxKind.EqualsToken &&
        ts.isIdentifier(node.left) &&
        containsTransportReference(node.right, aliases, registry)
      ) {
        aliases.add(node.left.text);
      }
      ts.forEachChild(node, visit);
    };
    visit(sourceFile);
    changed = aliases.size !== before;
  }
}

// checks whether an assignment targets process exitCode
function isProcessExitCodeTarget(node, registry) {
  const target = unwrapExpression(node);
  const targetText = target.getText();
  // resolve explicit global process access
  if (targetText === "globalThis.process.exitCode") return true;
  // require a property assignment through a proven process root
  if (!ts.isPropertyAccessExpression(target)) return false;
  const rootIdentifier = target.expression.getText().split(/[.[]/, 1)[0];
  return (
    target.name.text === "exitCode" && registry.namespaces.has(rootIdentifier)
  );
}

// returns one call behind awaited or typed wrappers
function assignedCall(node) {
  let current = node;
  // unwrap await and type wrappers
  while (current && ts.isAwaitExpression(current)) current = current.expression;
  current = current ? unwrapExpression(current) : undefined;
  // require one direct call
  if (!current || !ts.isCallExpression(current)) return undefined;
  return current;
}

// bind lexical names without resolving dependencies or reading their types
function requestSymbolChecker(sourceFile) {
  const options = { noLib: true, noResolve: true, types: [] };
  const host = ts.createCompilerHost(options);
  host.getSourceFile = (file) =>
    file === sourceFile.fileName ? sourceFile : undefined;
  return ts.createProgram([sourceFile.fileName], options, host).getTypeChecker();
}

// recognize a named native request import without following an alias export
function isNativeRequestImport(binding) {
  // require the imported name, even when its local name differs
  if (!binding || !ts.isImportSpecifier(binding)) return false;
  const clause = binding.parent.parent;
  const imported = clause.parent.moduleSpecifier;
  return (
    !binding.isTypeOnly &&
    !clause.isTypeOnly &&
    (binding.propertyName ?? binding.name).text === "request" &&
    ts.isStringLiteral(imported) &&
    NATIVE_HTTP_MODULES.has(imported.text)
  );
}

// distinguish native request handoff and teardown from unrelated instance methods
function requestLifecycleKind(call, checker) {
  const access = call.expression;
  // require an actual direct call on a local request variable
  if (
    !checker ||
    !ts.isPropertyAccessExpression(access) ||
    !ts.isIdentifier(access.expression) ||
    !["end", "destroy"].includes(access.name.text)
  ) return undefined;
  const declaration = checker.getSymbolAtLocation(access.expression)?.valueDeclaration;
  // only a const keeps its original request identity
  if (
    !declaration ||
    !ts.isVariableDeclaration(declaration) ||
    !ts.isVariableDeclarationList(declaration.parent) ||
    !(declaration.parent.flags & ts.NodeFlags.Const)
  ) return undefined;
  const start = assignedCall(declaration.initializer);
  // reject a same-named local function or a request from another module
  if (!start || !ts.isIdentifier(start.expression)) return undefined;
  const binding = checker.getSymbolAtLocation(start.expression)?.declarations?.[0];
  // keep a transport write distinct from aborting a connection
  if (!isNativeRequestImport(binding)) return undefined;
  return access.name.text === "end" ? "transport-write" : "transport-close";
}

// captures aliases, destructuring, and filesystem handles
function captureVariableProvenance(sourceFile, registries, fileHandles) {
  const registryList = [
    registries.filesystem,
    registries.outbound,
    registries.process,
    registries.provider,
    registries.runtimeProcess,
    registries.timer,
    registries.worker,
  ];
  // visit every declaration once
  const visit = (node) => {
    // inspect initialized variable declarations
    if (ts.isVariableDeclaration(node) && node.initializer) {
      const moduleName = loadedModuleName(node.initializer);
      const moduleRegistry = moduleName
        ? registries.forModule(moduleName)
        : undefined;
      // capture require and dynamic-import bindings
      if (moduleRegistry) captureBindingName(node.name, moduleRegistry);

      const initializer = unwrapExpression(node.initializer);
      // capture aliases and namespace destructuring
      for (const registry of registryList) {
        // ignore the registry selector helper
        if (!registry || typeof registry !== "object" || !registry.named)
          continue;
        // retain namespace aliases and destructuring
        if (
          ts.isIdentifier(initializer) &&
          registry.namespaces.has(initializer.text)
        ) {
          captureBindingName(node.name, registry);
        } else if (ts.isIdentifier(node.name)) {
          const importedName = importedMethodName(initializer, registry);
          // retain a method alias only
          if (importedName) registry.named.set(node.name.text, importedName);
        }
      }

      // retain aliases of globalThis.process and its lifecycle methods
      if (ts.isIdentifier(node.name)) {
        const initializerText = initializer.getText(sourceFile);
        // capture a global process namespace alias
        if (initializerText === "globalThis.process") {
          registries.runtimeProcess.namespaces.add(node.name.text);
        }
        const runtimeMethod = runtimeProcessMethodName(
          initializer,
          registries.runtimeProcess
        );
        // capture a global process method alias
        if (runtimeMethod && PROCESS_RUNTIME_METHODS.has(runtimeMethod)) {
          registries.runtimeProcess.named.set(node.name.text, runtimeMethod);
        }
      }

      const call = assignedCall(node.initializer);
      // capture file handles returned by open
      if (
        call &&
        ts.isIdentifier(node.name) &&
        isImportedMethod(call, registries.filesystem, new Set(["open"]))
      ) {
        fileHandles.add(node.name.text);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sourceFile);
}

// checks whether an expression originates from an imported module
function hasImportedRoot(expression, registry) {
  const expressionText = expression.getText();
  const rootIdentifier = expressionText.split(/[.[]/, 1)[0];
  return (
    registry.namespaces.has(rootIdentifier) ||
    registry.named.has(rootIdentifier)
  );
}

// checks whether a receiver is a Sequelize model or instance
function isDatabaseReceiver(expressionText, importedModels, method) {
  const receiver = expressionText.replace(/\.[A-Za-z0-9_]+$/, "");
  const root = receiver.split(/[.[]/, 1)[0];
  // accept imported model classes and injected model handles
  if (
    importedModels.has(root) ||
    /(?:^|\.)(?:model|sequelize)$/.test(receiver) ||
    /^(?:db|this\.model)/.test(receiver)
  ) {
    return true;
  }
  // instance methods are accepted except known non-database builders
  if (
    ["decrement", "destroy", "increment", "save", "update"].includes(method)
  ) {
    return (
      !/(?:hash|digest|searchParams|headers|signature|hmac|crypto|response)$/i.test(
        receiver
      ) && !/(?:createHash|createHmac)\(/.test(receiver)
    );
  }
  return false;
}

// finds static backend effect sites
function discoverEffectSites(root) {
  const sites = [];
  const sourceFiles = walkFiles(
    root,
    path.join(root, SERVER_DIRECTORY),
    (file) => /\.(?:c|m)?tsx?$/.test(file)
  );
  // scan every backend TypeScript source
  for (const file of sourceFiles) {
    const sourceText = fs.readFileSync(file, "utf8");
    const sourceFile = ts.createSourceFile(
      file,
      sourceText,
      ts.ScriptTarget.Latest,
      true
    );
    const filesystemBindings = createImportRegistry();
    const importedModels = new Set();
    const outboundBindings = createImportRegistry();
    const processBindings = createImportRegistry();
    const providerBindings = createImportRegistry();
    const runtimeProcessBindings = createImportRegistry();
    const timerBindings = createImportRegistry();
    const workerBindings = createImportRegistry();
    const fileHandles = new Set();
    const transportAliases = new Set(["fetch"]);
    let requestChecker;
    runtimeProcessBindings.namespaces.add("process");
    const registries = {
      filesystem: filesystemBindings,
      outbound: outboundBindings,
      process: processBindings,
      provider: providerBindings,
      runtimeProcess: runtimeProcessBindings,
      timer: timerBindings,
      worker: workerBindings,
      // resolve only reviewed effect-bearing modules
      forModule(moduleName) {
        // resolve filesystem modules
        if (FS_MODULES.has(moduleName)) return filesystemBindings;
        // resolve process modules
        if (PROCESS_MODULES.has(moduleName)) return processBindings;
        // resolve process runtime modules
        if (PROCESS_RUNTIME_MODULES.has(moduleName))
          return runtimeProcessBindings;
        // resolve outbound http modules
        if (OUTBOUND_HTTP_MODULES.has(moduleName)) return outboundBindings;
        // resolve worker modules
        if (WORKER_MODULES.has(moduleName)) return workerBindings;
        // resolve timer modules
        if (TIMER_MODULES.has(moduleName)) return timerBindings;
        // resolve external sdk modules
        if (
          PROVIDER_MODULE_PREFIXES.some(
            (prefix) => moduleName === prefix || moduleName.startsWith(prefix)
          )
        ) {
          return providerBindings;
        }
        return undefined;
      },
    };
    // capture imported effect APIs
    for (const statement of sourceFile.statements) {
      // inspect imports with a static module
      if (
        !ts.isImportDeclaration(statement) ||
        !ts.isStringLiteral(statement.moduleSpecifier)
      )
        continue;
      const moduleName = statement.moduleSpecifier.text;
      const clause = statement.importClause;
      // ignore type-only imports
      if (!clause || clause.isTypeOnly) continue;
      // capture repository model imports
      if (
        /(?:^~\/models\/|\/models\/|^\.\.?\/.*models\/)/.test(moduleName) &&
        clause.namedBindings &&
        ts.isNamedImports(clause.namedBindings)
      ) {
        for (const element of clause.namedBindings.elements)
          importedModels.add(element.name.text);
      }
      const target = registries.forModule(moduleName);
      // skip imports outside effect APIs
      if (!target) continue;
      captureImportClause(clause, target);
      // only native request imports need lexical handle provenance
      if (
        clause.namedBindings &&
        ts.isNamedImports(clause.namedBindings) &&
        clause.namedBindings.elements.some(isNativeRequestImport)
      ) requestChecker ??= requestSymbolChecker(sourceFile);
    }
    captureVariableProvenance(sourceFile, registries, fileHandles);
    captureTransportProvenance(sourceFile, transportAliases, outboundBindings);
    // inspect calls and constructors recursively
    const visit = (node) => {
      // inspect function calls
      if (ts.isCallExpression(node)) {
        const name = calledName(node);
        const expressionText = node.expression.getText(sourceFile);
        const knownInjectedTransport =
          /(?:^|\.)(?:fetchHtml|fetchImpl|fetchImplementation)$/.test(
            expressionText
          ) || /^(?:firebaseMessaging|s3Client)\.send$/.test(expressionText);
        const outboundMethod = importedMethodName(
          node.expression,
          outboundBindings
        );
        const lifecycleKind = requestLifecycleKind(node, requestChecker);
        // classify global, aliased, and imported network calls
        if (
          !knownInjectedTransport &&
          ((ts.isIdentifier(node.expression) &&
            transportAliases.has(node.expression.text)) ||
            node.expression.getText(sourceFile) === "globalThis.fetch" ||
            Boolean(
              outboundMethod && OUTBOUND_HTTP_METHODS.has(outboundMethod)
            ))
        ) {
          addSite(
            sites,
            root,
            sourceFile,
            node,
            "external-fetch",
            expressionText
          );
        }
        // retain native request handoff and teardown as separate transport effects
        if (lifecycleKind) {
          addSite(sites, root, sourceFile, node, lifecycleKind, expressionText);
        }
        // classify database methods
        if (
          name &&
          DB_READ_METHODS.has(name) &&
          isDatabaseReceiver(expressionText, importedModels, name)
        ) {
          addSite(sites, root, sourceFile, node, "db-read", expressionText);
        }
        if (
          !lifecycleKind &&
          name &&
          DB_WRITE_METHODS.has(name) &&
          isDatabaseReceiver(expressionText, importedModels, name)
        ) {
          addSite(sites, root, sourceFile, node, "db-write", expressionText);
        }
        if (name === "query")
          addSite(sites, root, sourceFile, node, "raw-sql", expressionText);
        if (name === "transaction")
          addSite(
            sites,
            root,
            sourceFile,
            node,
            "db-transaction",
            expressionText
          );
        // classify imported filesystem calls
        if (isImportedMethod(node, filesystemBindings, FS_METHODS)) {
          addSite(sites, root, sourceFile, node, "filesystem", expressionText);
        }
        // classify methods on a proven filesystem handle
        if (
          name &&
          FILE_HANDLE_METHODS.has(name) &&
          ts.isPropertyAccessExpression(node.expression) &&
          ts.isIdentifier(node.expression.expression) &&
          fileHandles.has(node.expression.expression.text)
        ) {
          addSite(sites, root, sourceFile, node, "filesystem", expressionText);
        }
        // classify imported process calls
        if (isImportedMethod(node, processBindings, PROCESS_METHODS)) {
          addSite(sites, root, sourceFile, node, "process", expressionText);
        }
        // classify provider SDK calls through imported roots
        if (hasImportedRoot(node.expression, providerBindings))
          addSite(
            sites,
            root,
            sourceFile,
            node,
            "external-sdk",
            expressionText
          );
        // classify injected transports and known SDK handles
        if (knownInjectedTransport) {
          addSite(
            sites,
            root,
            sourceFile,
            node,
            "provider-call",
            expressionText
          );
        }
        const runtimeProcessMethod = runtimeProcessMethodName(
          node.expression,
          runtimeProcessBindings
        );
        // classify process exit and terminating signals
        if (
          runtimeProcessMethod === "exit" ||
          (runtimeProcessMethod === "kill" &&
            !(
              node.arguments[1] &&
              ts.isNumericLiteral(unwrapExpression(node.arguments[1])) &&
              unwrapExpression(node.arguments[1]).text === "0"
            ))
        ) {
          addSite(
            sites,
            root,
            sourceFile,
            node,
            "process-termination",
            expressionText
          );
        }
        // classify signal zero as a read-only process probe
        if (
          runtimeProcessMethod === "kill" &&
          node.arguments[1] &&
          ts.isNumericLiteral(unwrapExpression(node.arguments[1])) &&
          unwrapExpression(node.arguments[1]).text === "0"
        ) {
          addSite(
            sites,
            root,
            sourceFile,
            node,
            "process-signal-probe",
            expressionText
          );
        }
        // fail closed when a direct transport function escapes through a call
        if (
          !knownInjectedTransport &&
          !outboundMethod &&
          !(
            ts.isIdentifier(node.expression) &&
            transportAliases.has(node.expression.text)
          ) &&
          node.arguments.some((argument) =>
            isDirectTransportReference(
              argument,
              new Set(["fetch"]),
              outboundBindings
            )
          )
        ) {
          addSite(
            sites,
            root,
            sourceFile,
            node,
            "transport-escape",
            expressionText
          );
        }
        // classify runtime scheduling primitives
        if (
          (name && TIMER_METHODS.has(name)) ||
          isImportedMethod(node, timerBindings, TIMER_METHODS)
        ) {
          addSite(sites, root, sourceFile, node, "timer", expressionText);
        }
        // classify telemetry sinks
        if (
          name &&
          TELEMETRY_METHODS.has(name) &&
          (/^(?:console|logger|Sentry)\./.test(expressionText) ||
            /(?:Telemetry|telemetry)/.test(expressionText))
        ) {
          addSite(sites, root, sourceFile, node, "telemetry", expressionText);
        }
        // classify known cache containers only
        if (
          name &&
          CACHE_METHODS.has(name) &&
          /(?:cache|Cache|cached|inFlight|Refreshes|sentLifecycleEvents)/.test(
            expressionText
          )
        ) {
          addSite(sites, root, sourceFile, node, "cache", expressionText);
        }
      }
      // classify process exitCode assignments
      if (
        ts.isBinaryExpression(node) &&
        node.operatorToken.kind === ts.SyntaxKind.EqualsToken &&
        isProcessExitCodeTarget(node.left, runtimeProcessBindings)
      ) {
        addSite(
          sites,
          root,
          sourceFile,
          node,
          "process-termination",
          node.left.getText(sourceFile)
        );
      }
      // fail closed when a transport returns from the current scope
      if (
        ts.isReturnStatement(node) &&
        node.expression &&
        isDirectTransportReference(
          node.expression,
          transportAliases,
          outboundBindings
        )
      ) {
        addSite(
          sites,
          root,
          sourceFile,
          node,
          "transport-escape",
          node.expression.getText(sourceFile)
        );
      }
      // classify worker construction
      if (
        ts.isNewExpression(node) &&
        importedMethodName(node.expression, workerBindings) === "Worker"
      ) {
        addSite(
          sites,
          root,
          sourceFile,
          node,
          "worker",
          node.expression.getText(sourceFile)
        );
      }
      // classify provider SDK construction
      if (
        ts.isNewExpression(node) &&
        hasImportedRoot(node.expression, providerBindings)
      ) {
        addSite(
          sites,
          root,
          sourceFile,
          node,
          "external-sdk",
          node.expression.getText(sourceFile)
        );
      }
      ts.forEachChild(node, visit);
    };
    visit(sourceFile);
  }
  return sites.sort(
    (left, right) =>
      left.path.localeCompare(right.path) ||
      left.line - right.line ||
      left.column - right.column ||
      left.kind.localeCompare(right.kind)
  );
}

// expands reviewed bindings into stable lookup keys
function bindingKeys(item) {
  const keys = [];
  // expand each bound symbol and kind
  for (const binding of item.sourceBindings) {
    for (const symbol of binding.symbols) {
      for (const kind of binding.kinds)
        keys.push(`${binding.path}#${symbol}#${kind}`);
    }
  }
  return keys;
}

// hashes every backend and shared TypeScript source file
function hashReviewedSources(root) {
  const paths = [];
  // include effect-free and newly added source files
  for (const directory of [SERVER_DIRECTORY, "shared"]) {
    const absoluteDirectory = path.join(root, directory);
    // skip an absent optional tree in bounded fixtures
    if (!fs.existsSync(absoluteDirectory)) continue;
    paths.push(
      ...walkFiles(root, absoluteDirectory, (file) =>
        /\.(?:c|m)?tsx?$/.test(file)
      ).map((file) => relativePath(root, file))
    );
  }
  return [...new Set(paths)]
    .sort((left, right) => left.localeCompare(right))
    .map((sourcePath) => {
      const content = fs.readFileSync(path.join(root, sourcePath));
      return {
        hash: crypto.createHash("sha256").update(content).digest("hex"),
        path: sourcePath,
      };
    });
}

// compares bound sources with the independently reviewed hash fixture
function reviewSourceHashes(root, currentHashes) {
  const fixture = JSON.parse(
    readRepositoryFile(root, REVIEWED_SOURCE_HASHES_PATH, "utf8")
  );
  const reviewedByPath = new Map(
    fixture.sourceHashes.map((entry) => [entry.path, entry.hash])
  );
  const currentByPath = new Map(
    currentHashes.map((entry) => [entry.path, entry.hash])
  );
  const changed = [];
  const missing = [];
  const stale = [];
  // compare every current reviewed source
  for (const entry of currentHashes) {
    // report newly bound source files
    if (!reviewedByPath.has(entry.path)) {
      missing.push(entry.path);
      continue;
    }
    // report changed source bytes
    if (reviewedByPath.get(entry.path) !== entry.hash) changed.push(entry.path);
  }
  // report fixture rows no longer bound by the ledger
  for (const sourcePath of reviewedByPath.keys()) {
    if (!currentByPath.has(sourcePath)) stale.push(sourcePath);
  }
  return {
    authority: REVIEWED_SOURCE_HASHES_PATH,
    changed: changed.sort(),
    exclusions: [],
    missing: missing.sort(),
    scope: ["server/**/*.{ts,tsx,mts,cts}", "shared/**/*.{ts,tsx,mts,cts}"],
    stale: stale.sort(),
    status:
      changed.length === 0 && missing.length === 0 && stale.length === 0
        ? "reviewed"
        : "review-required",
  };
}

// reconciles discovered sites with the reviewed ledger
function reconcileEffects(root, ledger) {
  const sites = discoverEffectSites(root);
  const classifications = new Map();
  // index effect bindings
  for (const effect of ledger.effects) {
    for (const key of bindingKeys(effect)) {
      const classification = classifications.get(key) ?? { effectIds: [] };
      // reject duplicate rows within one effect
      if (classification.effectIds.includes(effect.id)) {
        throw new Error(`Duplicate effect binding ${effect.id}:${key}`);
      }
      // reject effect/exclusion overlap
      if (classification.exclusionId) {
        throw new Error(`Effect binding overlaps exclusion ${key}`);
      }
      classification.effectIds.push(effect.id);
      classifications.set(key, classification);
    }
  }
  // index explicit no-effect exclusions
  for (const exclusion of ledger.exclusions) {
    for (const key of bindingKeys(exclusion)) {
      // reject ambiguous classification
      if (classifications.has(key))
        throw new Error(`Duplicate exclusion binding ${key}`);
      classifications.set(key, { exclusionId: exclusion.id });
    }
  }
  const classifiedSites = sites.map((site) => {
    const key = `${site.path}#${site.symbol}#${site.kind}`;
    return { ...site, ...(classifications.get(key) ?? { unclassified: true }) };
  });
  const unclassified = classifiedSites.filter((site) => site.unclassified);
  const discoveredKeys = new Set(
    sites.map((site) => `${site.path}#${site.symbol}#${site.kind}`)
  );
  const staleBindings = [...classifications.keys()]
    .filter((key) => !discoveredKeys.has(key))
    .sort();
  return { classifiedSites, staleBindings, unclassified };
}

// returns a static expression description
function expressionText(node, sourceFile) {
  return node ? node.getText(sourceFile).replace(/\s+/g, " ").trim() : null;
}

// extracts selected static object properties
function describeObject(node, sourceFile) {
  const value = unwrapExpression(node);
  // preserve unresolved expressions as source evidence
  if (!ts.isObjectLiteralExpression(value))
    return { expression: expressionText(node, sourceFile) };
  const result = {};
  // describe every explicit property
  for (const property of value.properties) {
    // preserve spreads and methods as unresolved source evidence
    if (!ts.isPropertyAssignment(property)) {
      result[`unresolved:${property.getStart(sourceFile)}`] = expressionText(
        property,
        sourceFile
      );
      continue;
    }
    const name = property.name.getText(sourceFile).replace(/["']/g, "");
    result[name] = expressionText(property.initializer, sourceFile);
  }
  return result;
}

// selects the actual loader's flat migration sequence
function migrationFiles(root) {
  const directory = requireRepositoryPath(
    root,
    MIGRATION_DIRECTORY,
    "directory"
  );
  const entries = fs
    .readdirSync(directory, { withFileTypes: true })
    .filter(({ name }) => MIGRATION_FILENAME.test(name));
  // the historical inputs are regular files, not alternate module resolution paths
  for (const entry of entries) {
    const status = fs.lstatSync(path.join(directory, entry.name));
    // refuse links and matching directory or device names before reading
    if (!status.isFile()) {
      throw new Error(
        `P1 observed schema migration inputs mismatch: non-regular migration ${entry.name}`
      );
    }
  }
  return entries.map(({ name }) => path.join(directory, name)).sort();
}

// extracts migration calls and SQL objects
function inventoryMigrations(root) {
  const files = migrationFiles(root);
  const migrations = [];
  const sourceTypes = new Set();
  let createTableCalls = 0;
  // parse every historical migration in filename order
  for (const file of files) {
    const sourceBytes = fs.readFileSync(file);
    const sourceText = sourceBytes.toString("utf8");
    const sourceFile = ts.createSourceFile(
      file,
      sourceText,
      ts.ScriptTarget.Latest,
      true
    );
    const operations = [];
    const rawSql = [];
    const transactions = [];
    const locks = [];
    const triggers = [];
    const functions = [];
    const createTables = [];
    const indexes = [];
    const constraints = [];
    const columnChanges = [];
    const visit = (node) => {
      // inspect schema calls
      if (
        ts.isCallExpression(node) &&
        ts.isPropertyAccessExpression(node.expression)
      ) {
        const method = node.expression.name.text;
        const receiver = node.expression.expression.getText(sourceFile);
        const line =
          sourceFile.getLineAndCharacterOfPosition(node.getStart()).line + 1;
        // inventory query interface operations
        if (
          receiver === "queryInterface" ||
          receiver === "queryInterface.sequelize"
        ) {
          const args = node.arguments.map((argument) =>
            expressionText(argument, sourceFile)
          );
          operations.push({ args, line, method, receiver });
          // count source create calls without claiming live relations
          if (method === "createTable") {
            createTableCalls += 1;
            const columns = [];
            const attributes = node.arguments[1]
              ? unwrapExpression(node.arguments[1])
              : undefined;
            // extract every literal create-table column
            if (attributes && ts.isObjectLiteralExpression(attributes)) {
              for (const property of attributes.properties) {
                // preserve explicit columns only
                if (ts.isPropertyAssignment(property)) {
                  columns.push({
                    definition: describeObject(
                      property.initializer,
                      sourceFile
                    ),
                    name: property.name
                      .getText(sourceFile)
                      .replace(/["']/g, ""),
                  });
                }
              }
            }
            createTables.push({
              columns,
              line,
              options: args[2] ?? null,
              table: args[0] ?? null,
            });
          }
          // extract index definitions
          if (method === "addIndex") {
            indexes.push({
              fields: args[1] ?? null,
              line,
              options: args[2] ?? null,
              table: args[0] ?? null,
            });
          }
          // extract constraint definitions
          if (method === "addConstraint") {
            constraints.push({
              definition: node.arguments[1]
                ? describeObject(node.arguments[1], sourceFile)
                : null,
              line,
              table: args[0] ?? null,
            });
          }
          // extract column history operations
          if (
            [
              "addColumn",
              "changeColumn",
              "removeColumn",
              "renameColumn",
            ].includes(method)
          ) {
            columnChanges.push({ args, line, method });
          }
          // capture raw SQL features
          if (method === "query" && node.arguments[0]) {
            const sql = expressionText(node.arguments[0], sourceFile);
            rawSql.push({
              line,
              sha256: crypto
                .createHash("sha256")
                .update(sql ?? "")
                .digest("hex"),
              sql,
            });
            // extract declared functions
            for (const match of (sql ?? "").matchAll(
              /CREATE\s+(?:OR\s+REPLACE\s+)?FUNCTION\s+([A-Za-z0-9_]+)/gi
            )) {
              functions.push({ line, name: match[1] });
            }
            // extract declared triggers
            for (const match of (sql ?? "").matchAll(
              /CREATE\s+TRIGGER\s+([A-Za-z0-9_]+)/gi
            )) {
              triggers.push({ line, name: match[1] });
            }
            // extract lock constructs
            for (const pattern of [
              "FOR UPDATE",
              "SKIP LOCKED",
              "LOCK TABLE",
              "pg_advisory",
            ]) {
              if ((sql ?? "").toUpperCase().includes(pattern.toUpperCase()))
                locks.push({ line, pattern });
            }
          }
          // inventory explicit migration transactions
          if (method === "transaction") transactions.push({ line, receiver });
        }
      }
      // collect Sequelize data types
      if (
        ts.isPropertyAccessExpression(node) &&
        node.expression.getText(sourceFile) === "Sequelize"
      ) {
        const name = node.name.text;
        // accept only data type constants
        if (/^[A-Z][A-Z0-9_]*$/.test(name) && name !== "Op")
          sourceTypes.add(name);
      }
      ts.forEachChild(node, visit);
    };
    visit(sourceFile);
    migrations.push({
      functions: functions.sort((left, right) =>
        left.name.localeCompare(right.name)
      ),
      columnChanges,
      constraints,
      createTables,
      indexes,
      operations,
      path: relativePath(root, file),
      rawSql,
      sha256: crypto.createHash("sha256").update(sourceBytes).digest("hex"),
      transactions,
      triggers: triggers.sort((left, right) =>
        left.name.localeCompare(right.name)
      ),
      locks,
    });
  }
  const order = migrations.map((migration) => migration.path);
  return {
    count: migrations.length,
    createTableCallCount: createTableCalls,
    dataTypes: [...sourceTypes].sort(),
    migrations,
    orderHash: crypto
      .createHash("sha256")
      .update(`${order.join("\n")}\n`)
      .digest("hex"),
  };
}

// extracts Sequelize model mappings
function inventoryModels(root) {
  const directory = path.join(root, MODEL_DIRECTORY);
  const files = walkFiles(root, directory, (file) => /\.tsx?$/.test(file));
  const models = [];
  const dataTypes = new Set();
  // parse every model/support source
  for (const file of files) {
    const sourceText = fs.readFileSync(file, "utf8");
    const sourceFile = ts.createSourceFile(
      file,
      sourceText,
      ts.ScriptTarget.Latest,
      true,
      ts.ScriptKind.TS
    );
    const mappings = [];
    const visit = (node) => {
      // collect model DataTypes and UUIDV4 defaults
      if (
        ts.isPropertyAccessExpression(node) &&
        ["DataTypes", "Sequelize"].includes(
          node.expression.getText(sourceFile)
        ) &&
        /^[A-Z][A-Z0-9_]*$/.test(node.name.text)
      ) {
        dataTypes.add(node.name.text);
      }
      // find Model.init calls
      if (
        ts.isCallExpression(node) &&
        ts.isPropertyAccessExpression(node.expression) &&
        node.expression.name.text === "init"
      ) {
        const model = node.expression.expression.getText(sourceFile);
        const attributes = node.arguments[0];
        const options = node.arguments[1];
        const columns = [];
        // extract static attribute declarations
        if (
          attributes &&
          ts.isObjectLiteralExpression(unwrapExpression(attributes))
        ) {
          for (const property of unwrapExpression(attributes).properties) {
            // collect property assignments only
            if (ts.isPropertyAssignment(property)) {
              columns.push({
                definition: expressionText(property.initializer, sourceFile),
                name: property.name.getText(sourceFile).replace(/["']/g, ""),
              });
            }
          }
        }
        let tableName = null;
        // extract the configured table name
        if (
          options &&
          ts.isObjectLiteralExpression(unwrapExpression(options))
        ) {
          const tableProperty = unwrapExpression(options).properties.find(
            (property) =>
              ts.isPropertyAssignment(property) &&
              property.name.getText(sourceFile) === "tableName"
          );
          if (tableProperty && ts.isPropertyAssignment(tableProperty)) {
            tableName =
              expressionText(tableProperty.initializer, sourceFile)?.replace(
                /^['"]|['"]$/g,
                ""
              ) ?? null;
          }
        }
        mappings.push({ columns, model, tableName });
      }
      ts.forEachChild(node, visit);
    };
    visit(sourceFile);
    models.push({
      mappings,
      path: relativePath(root, file),
      sha256: crypto.createHash("sha256").update(sourceText).digest("hex"),
    });
  }
  return { count: models.length, dataTypes: [...dataTypes].sort(), models };
}

// discovers PostgreSQL custom-type syntax without silently supporting it
function inventoryCustomTypes(root) {
  const files = [
    ...migrationFiles(root),
    ...walkFiles(root, path.join(root, MODEL_DIRECTORY), (file) =>
      /\.tsx?$/.test(file)
    ),
  ];
  const discovered = [];
  // inspect every schema/model source
  for (const file of files) {
    const sourceText = fs.readFileSync(file, "utf8");
    const patterns = [
      ["ENUM", /\b(?:Sequelize|DataTypes)\.ENUM\b|\bCREATE\s+TYPE\b/gi],
      ["RANGE", /\b(?:Sequelize|DataTypes)\.RANGE\b/gi],
      ["CITEXT", /\bCITEXT\b/gi],
    ];
    // record every unsupported construct occurrence
    for (const [kind, pattern] of patterns) {
      for (const match of sourceText.matchAll(pattern)) {
        discovered.push({
          kind,
          line: sourceText.slice(0, match.index).split(/\r?\n/).length,
          path: relativePath(root, file),
        });
      }
    }
  }
  return discovered;
}

// inventories application SQL, transaction, and lock sites
function inventoryApplicationPersistence(root) {
  const sites = discoverEffectSites(root).filter((site) =>
    ["db-read", "db-transaction", "db-write", "raw-sql"].includes(site.kind)
  );
  const lockSites = [];
  const files = walkFiles(root, path.join(root, SERVER_DIRECTORY), (file) =>
    /\.(?:c|m)?tsx?$/.test(file)
  );
  // inspect syntax for SQL and Sequelize lock constructs
  for (const file of files) {
    const sourceText = fs.readFileSync(file, "utf8");
    const sourceFile = ts.createSourceFile(
      file,
      sourceText,
      ts.ScriptTarget.Latest,
      true
    );
    const record = (node, pattern) => {
      const line =
        sourceFile.getLineAndCharacterOfPosition(node.getStart()).line + 1;
      const site = { line, path: relativePath(root, file), pattern };
      // deduplicate overlapping AST evidence
      if (
        !lockSites.some(
          (candidate) =>
            candidate.line === site.line &&
            candidate.path === site.path &&
            candidate.pattern === site.pattern
        )
      ) {
        lockSites.push(site);
      }
    };
    const visit = (node) => {
      // inspect executable raw SQL calls
      if (
        ts.isCallExpression(node) &&
        calledName(node) === "query" &&
        node.arguments[0]
      ) {
        const sql = expressionText(node.arguments[0], sourceFile) ?? "";
        // record every raw SQL lock primitive
        for (const pattern of [
          "FOR UPDATE",
          "SKIP LOCKED",
          "LOCK TABLE",
          "pg_advisory",
        ]) {
          if (sql.toUpperCase().includes(pattern.toUpperCase())) {
            record(node, pattern);
          }
        }
      }
      // inspect Sequelize lock options
      if (
        ts.isPropertyAssignment(node) &&
        node.name.getText(sourceFile).replace(/["']/g, "") === "lock"
      ) {
        record(node, "Sequelize lock option");
      }
      // inspect Sequelize skip-locked options
      if (
        ts.isPropertyAssignment(node) &&
        node.name.getText(sourceFile).replace(/["']/g, "") === "skipLocked" &&
        node.initializer.kind === ts.SyntaxKind.TrueKeyword
      ) {
        record(node, "Sequelize skipLocked");
      }
      ts.forEachChild(node, visit);
    };
    visit(sourceFile);
  }
  lockSites.sort(
    (left, right) =>
      left.path.localeCompare(right.path) ||
      left.line - right.line ||
      left.pattern.localeCompare(right.pattern)
  );
  return { lockSites, sites };
}

// loads only the accepted historical schema observation
function readObservedSchema(root) {
  const bytes = readRepositoryFile(root, P1_OBSERVED_SCHEMA_PATH);
  const digest = crypto.createHash("sha256").update(bytes).digest("hex");
  // refuse a replacement before decoding or publishing any evidence
  if (digest !== P1_OBSERVED_SCHEMA_SHA256) {
    throw new Error(
      `P1 observed schema receipt hash mismatch: ${P1_OBSERVED_SCHEMA_PATH}`
    );
  }
  return JSON.parse(bytes.toString("utf8"));
}

// builds the source persistence report
function buildPersistenceReport(root) {
  const observedBaseline = readObservedSchema(root);
  const migrations = inventoryMigrations(root);
  const migrationInputs = migrations.migrations.map(({ path, sha256 }) => ({
    path,
    sha256
  }));
  const historical = migrationInputs.slice(0, observedBaseline.migrationCount);
  const notificationExtension = JSON.parse(
    readRepositoryFile(root, NOTIFICATION_EXTENSION_PATH, "utf8")
  );
  const notificationQuarantine = JSON.parse(
    readRepositoryFile(root, NOTIFICATION_QUARANTINE_PATH, "utf8")
  );
  const ticketEmailNotice = JSON.parse(
    readRepositoryFile(root, TICKET_EMAIL_NOTICE_SCHEMA_PATH, "utf8")
  );
  // never present the historical schema as evidence for other migration inputs
  if (
    hashJson(historical) !== P1_MIGRATION_INPUTS_SHA256 ||
    historical.at(-1)?.path !==
      `${MIGRATION_DIRECTORY}/${notificationExtension.historicalMigration}` ||
    hashJson(migrationInputs.slice(historical.length)) !==
      hashJson([
        notificationExtension.migration,
        notificationExtension.retirement.migration,
        notificationExtension.admission.migration,
        notificationQuarantine.migration,
        ticketEmailNotice.migration
      ]) ||
    migrations.count !== ticketEmailNotice.migrationCount ||
    ticketEmailNotice.migrationCount !== notificationQuarantine.migrationCount + 1 ||
    ticketEmailNotice.relationCount !== notificationQuarantine.relationCount ||
    notificationQuarantine.migrationCount !== notificationExtension.admission.migrationCount + 1 ||
    notificationQuarantine.relationCount !== notificationExtension.admission.relationCount ||
    observedBaseline.postgresMajor !== notificationExtension.postgresMajor
  ) {
    throw new Error(
      "P1 observed schema migration inputs mismatch: require a reviewed schema baseline for the changed migration set"
    );
  }
  const models = inventoryModels(root);
  const application = inventoryApplicationPersistence(root);
  const customTypes = inventoryCustomTypes(root);
  const dbSource = readRepositoryFile(root, "server/lib/db.ts", "utf8");
  const poolMax = /max:\s*(\d+)/.exec(dbSource)?.[1] ?? null;
  return {
    application,
    customTypes: {
      discovered: customTypes,
      status: customTypes.length === 0 ? "none-found" : "unsupported-found",
      unsupported: ["ENUM", "CREATE TYPE", "range", "citext"],
    },
    databaseConfiguration: {
      evidence: "server/lib/db.ts:10-28",
      poolMax: poolMax === null ? null : Number(poolMax),
      ssl: "production uses rejectUnauthorized=false; non-production disables SSL",
    },
    formatVersion: FORMAT_VERSION,
    migrations,
    models,
    sourceDataTypes: [
      ...new Set([...migrations.dataTypes, ...models.dataTypes]),
    ].sort(),
    observedBaseline: {
      algorithm: observedBaseline.algorithm,
      migrationCount: observedBaseline.migrationCount,
      postgresMajor: observedBaseline.postgresMajor,
      provenance: observedBaseline.provenance,
      relationCount: observedBaseline.publicRelationCount,
      schemaFingerprint: observedBaseline.schemaFingerprint,
      source: P1_OBSERVED_SCHEMA_PATH,
      status: observedBaseline.status,
      warning:
        "P1 observed runtime schema evidence; not the source createTable call count",
    },
    observedNotificationExtension: {
      ...notificationExtension,
      quarantine: { ...notificationQuarantine, source: NOTIFICATION_QUARANTINE_PATH },
      source: NOTIFICATION_EXTENSION_PATH
    },
    observedTicketEmailNoticeExtension: {
      ...ticketEmailNotice,
      source: TICKET_EMAIL_NOTICE_SCHEMA_PATH
    },
    queryPlans: {
      fixtures: [],
      runtimeValidation:
        "pending root-authorized disposable PostgreSQL 16 capsule",
      status: "absent",
    },
    sourceRoot: ".",
  };
}

// builds the reviewed effect report
function buildEffectsReport(root, ledger, operationLedger) {
  const reconciliation = reconcileEffects(root, ledger);
  const reviewedSourceHashes = hashReviewedSources(root);
  const sourceReview = reviewSourceHashes(root, reviewedSourceHashes);
  const operations = operationLedger.operations;
  const effectIds = new Set(ledger.effects.map((effect) => effect.id));
  const missingEffectIds = [];
  const reverseJoin = new Map(ledger.effects.map((effect) => [effect.id, []]));
  // validate every operation declaration and build the reverse join
  for (const operation of operations) {
    // require an explicit list, including deliberate empties
    if (!Array.isArray(operation.effectIds)) {
      throw new Error(`Operation ${operation.id} does not declare effectIds`);
    }
    // validate every referenced effect
    for (const effectId of operation.effectIds) {
      if (!effectIds.has(effectId))
        missingEffectIds.push(`${operation.id}:${effectId}`);
      else reverseJoin.get(effectId).push(operation.id);
    }
  }
  const reverseJoinMismatches = [];
  // compare the independently persisted reverse relation
  for (const effect of ledger.effects) {
    const expected = [...new Set(reverseJoin.get(effect.id))].sort();
    const actual = [...effect.operationIds].sort();
    if (JSON.stringify(expected) !== JSON.stringify(actual)) {
      reverseJoinMismatches.push({ actual, effectId: effect.id, expected });
    }
  }
  const content = {
    effects: ledger.effects,
    exclusions: ledger.exclusions,
    formatVersion: ledger.formatVersion,
    operationJoin: {
      authority: "shared/contracts/backendOperations.ts",
      cardinality: "many-to-many",
      manifestVersion: operationLedger.manifestVersion,
      missingEffectIds,
      operationCount: operations.length,
      reverseJoinMismatches,
      validation:
        "every operation declares effectIds or an explicit empty list; every referenced effect ID exists",
    },
    reviewedSourceHashes,
    scan: reconciliation,
    sourceReview,
  };
  return { ...content, contentHash: hashJson(content) };
}

// describes the reviewed p2 schema projection without claiming a runtime result
function buildSchemaComparison(persistence, persistenceBytes) {
  const baseline = persistence.observedBaseline;
  const fixturePrimaryKey = "p1_fixture_identity_pkey";
  const removeExactlyFromP1 = [
    { kind: "table", name: "public.p1_fixture_identity" },
    { kind: "index", name: `public.${fixturePrimaryKey}` },
  ];
  return {
    formatVersion: "ferry-fyi-p2-schema-comparison-v1",
    status: "runtime-validation-pending",
    runtimeAuthorized: false,
    persistenceInventory: {
      path: GENERATED_PATHS.persistence,
      sha256: crypto
        .createHash("sha256")
        .update(persistenceBytes)
        .digest("hex"),
    },
    historicalP1: {
      fullRelationCount: baseline.relationCount,
      fullSchemaFingerprint: baseline.schemaFingerprint,
      readOnly: true,
      receipt: { path: baseline.source, sha256: P1_OBSERVED_SCHEMA_SHA256 },
    },
    projection: {
      exactOnly: true,
      payloadSections: ["columns", "constraints", "indexes", "triggers"],
      removeExactlyFromP1,
      requiredP1FixtureMetadata: {
        columns: ["marker"],
        constraints: [fixturePrimaryKey],
        indexes: [fixturePrimaryKey],
        triggers: [],
      },
    },
    freshP2: {
      expectedApplicationRelationCount:
        baseline.relationCount - removeExactlyFromP1.length,
      expectedMigrationCount: persistence.migrations.count,
      migrationInputsSha256: P1_MIGRATION_INPUTS_SHA256,
      fixtureMetadata: "forbidden",
      postgresMajor: baseline.postgresMajor,
    },
    comparison: "exact-canonical-application-payload-equality",
    comparisonPolicy: {
      fingerprintAlgorithm:
        "sorted public columns, constraints, indexes, and non-internal triggers encoded as canonical JSON then SHA-256",
      path: ".omx/performance/backend/rust-rewrite-20261113/p2/runtime/runtime-validation-plan.json",
      jsonPointer: "/database/schema",
      stableJsonSha256:
        "45ba07fe688915b7a664be8a7aefdd5eb1e23fdf4ac4df1dadfafd05ae8f3cee",
    },
    runtimeCheckOrder: [
      "read-only-verify-full-p1-fingerprint-and-count",
      "verify-and-remove-exact-p1-fixture-metadata",
      "require-fresh-p2-count-and-no-fixture-metadata",
      "compare-exact-canonical-application-payloads",
    ],
  };
}

// renders the human review summary
function renderMarkdown(persistence, effects, schemaComparison) {
  const unclassifiedCount = effects.scan.unclassified.length;
  const { freshP2, historicalP1, projection } = schemaComparison;
  const [fixtureTable, fixtureIndex] = projection.removeExactlyFromP1;
  return (
    `# Backend persistence and effect inventory\n\n` +
    `Generated by \`scripts/inventory-backend-effects.mjs\`. The JSON artifacts are canonical review evidence; line numbers are evidence only, never IDs.\n\n` +
    `## Persistence\n\n` +
    `- migration files: ${persistence.migrations.count}\n` +
    `- migration order hash: \`${persistence.migrations.orderHash}\`\n` +
    `- source \`createTable\` calls: ${persistence.migrations.createTableCallCount}\n` +
    `- model/support files: ${persistence.models.count}\n` +
    `- source data types/default kinds: ${persistence.sourceDataTypes.join(", ")}\n` +
    `- custom PostgreSQL types: none found; ENUM, CREATE TYPE, range, and citext remain unsupported until explicitly mapped\n` +
    `- pool/TLS: max ${persistence.databaseConfiguration.poolMax}; ${persistence.databaseConfiguration.ssl}\n\n` +
    `The historical P1 fingerprint \`${historicalP1.fullSchemaFingerprint}\` covers ${historicalP1.fullRelationCount} relations, including the harness-created \`${fixtureTable.name}\` table and its \`${fixtureIndex.name}\` primary-key index. The ${persistence.migrations.createTableCallCount} source \`createTable\` calls are not a runtime relation count.\n\n` +
    `The historical migration-only target is ${freshP2.expectedApplicationRelationCount} application relations. Do not compare a fresh schema to the full P1 fingerprint. See [schema-comparison.json](schema-comparison.json) for the historical comparison policy. The current ${persistence.migrations.count}-migration schema has ${persistence.observedTicketEmailNoticeExtension.relationCount} public relations on disposable PostgreSQL ${persistence.observedNotificationExtension.postgresMajor}. See [persistence-current.json](persistence-current.json) for the current inventory and observed schema extensions.\n\n` +
    `## Query plans\n\n` +
    `No captured PostgreSQL EXPLAIN plans are included in this source inventory. Static SQL and seed inputs do not substitute for plan capture in a separately authorized disposable PostgreSQL 16 capsule.\n\n` +
    `## Effects\n\n` +
    `- reviewed effects: ${effects.effects.length}\n` +
    `- explicit no-effect exclusions: ${effects.exclusions.length}\n` +
    `- joined operations: ${effects.operationJoin.operationCount} at \`${effects.operationJoin.manifestVersion}\`\n` +
    `- reviewed source files hashed: ${effects.reviewedSourceHashes.length}\n` +
    `- reviewed source status: ${effects.sourceReview.status}\n` +
    `- discovered sites: ${effects.scan.classifiedSites.length}\n` +
    `- unclassified sites: ${unclassifiedCount}\n` +
    `- content hash: \`${effects.contentHash}\`\n\n` +
    `The scheduler-owner lock controls initiation only. DB fencing does not retract external calls, provider acceptance is not delivery, and no effect has a generic exactly-once guarantee. Unknown outcomes retain the effect-specific quarantine/manual-reconciliation rule in the ledger.\n\n` +
    `## Runtime validation\n\n` +
    `1. run \`rust/runtime/schema_smoke.py\` on marked disposable PostgreSQL ${freshP2.postgresMajor}. It verifies the ${freshP2.expectedMigrationCount}-migration historical prefix before applying and checking the exact notification and ticket-email schema extensions;\n` +
    `2. round-trip JSONB, UUID, bigint, double, timestamp, and date-only values;\n` +
    `3. exercise constraints, triggers, rollback, CTE/ON CONFLICT, DB time, table/row/advisory locks, and SKIP LOCKED concurrency;\n` +
    `4. capture named EXPLAIN (FORMAT JSON) fixtures with query counts and representative statistics; and\n` +
    `5. execute \`supporter-stale-token-rejection-v1\` with two competing reconcile claims and prove the stale token cannot change the successor projection or lease; and\n` +
    `6. validate pool saturation, timeout/cancel, broken-connection recovery, drain, and current TLS modes.\n`
  );
}

// writes or compares one generated artifact
function writeOrCheck(root, relative, content, check) {
  const target = path.join(root, relative);
  // compare generated bytes in check mode
  if (check) {
    const existing = fs.existsSync(target)
      ? fs.readFileSync(target, "utf8")
      : null;
    if (existing !== content)
      throw new Error(`Generated artifact is stale: ${relative}`);
    return;
  }
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, content);
}

// parses bounded command arguments
function parseArguments(argv) {
  const options = {
    check: false,
    discover: false,
    json: false,
    root: DEFAULT_ROOT,
  };
  // consume each argument
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index];
    if (argument === "--check") options.check = true;
    else if (argument === "--discover-effects") options.discover = true;
    else if (argument === "--json") options.json = true;
    else if (argument === "--root") options.root = path.resolve(argv[++index]);
    else if (argument !== "--write")
      throw new Error(`Unknown argument: ${argument}`);
  }
  return options;
}

// removes reconciliation-only fields from discovery output
function withoutClassification(site) {
  const result = { ...site };
  delete result.effectIds;
  delete result.exclusionId;
  delete result.unclassified;
  return result;
}

// runs the static inventory
function main() {
  const options = parseArguments(process.argv.slice(2));
  const ledger = loadLedger(options.root);
  const operations = loadOperationEffects(options.root);
  const persistence = buildPersistenceReport(options.root);
  const effects = buildEffectsReport(options.root, ledger, operations);
  // support classification bootstrap without weakening normal gates
  if (options.discover) {
    console.log(
      stableStringify(effects.scan.classifiedSites.map(withoutClassification))
    );
    return;
  }
  // fail on unclassified or stale semantic bindings
  if (effects.scan.unclassified.length > 0) {
    const keys = [
      ...new Set(
        effects.scan.unclassified.map(
          (site) => `${site.path}#${site.symbol}#${site.kind}`
        )
      ),
    ];
    throw new Error(
      `Unclassified backend effect bindings:\n${keys.join("\n")}`
    );
  }
  if (effects.scan.staleBindings.length > 0) {
    throw new Error(
      `Stale backend effect bindings:\n${effects.scan.staleBindings.join("\n")}`
    );
  }
  // fail before writes when reviewed source bytes changed
  if (effects.sourceReview.status !== "reviewed") {
    const changes = [
      ...effects.sourceReview.changed.map(
        (sourcePath) => `changed:${sourcePath}`
      ),
      ...effects.sourceReview.missing.map(
        (sourcePath) => `missing:${sourcePath}`
      ),
      ...effects.sourceReview.stale.map((sourcePath) => `stale:${sourcePath}`),
    ];
    throw new Error(
      `Unreviewed backend effect source changes:\n${changes.join("\n")}`
    );
  }
  // fail on a broken many-to-many operation join
  if (effects.operationJoin.missingEffectIds.length > 0) {
    throw new Error(
      `Unknown operation effect IDs:\n${effects.operationJoin.missingEffectIds.join("\n")}`
    );
  }
  if (effects.operationJoin.reverseJoinMismatches.length > 0) {
    throw new Error(
      `Stale effect operationIds:\n${stableStringify(effects.operationJoin.reverseJoinMismatches)}`
    );
  }
  // fail until every custom type receives an explicit mapping
  if (persistence.customTypes.status !== "none-found") {
    throw new Error(
      `Unsupported PostgreSQL custom types:\n${stableStringify(persistence.customTypes.discovered)}`
    );
  }
  const persistenceBytes = stableStringify(persistence);
  const historicalPersistenceBytes = readRepositoryFile(
    DEFAULT_ROOT, GENERATED_PATHS.persistence, "utf8"
  );
  // retain the historical evidence consumed by prior execution profiles
  if (
    crypto.createHash("sha256").update(historicalPersistenceBytes).digest("hex") !==
    HISTORICAL_PERSISTENCE_SHA256
  ) {
    throw new Error("Historical persistence inventory hash mismatch");
  }
  const schemaComparison = buildSchemaComparison(
    JSON.parse(historicalPersistenceBytes), historicalPersistenceBytes
  );
  const markdown = renderMarkdown(persistence, effects, schemaComparison);
  writeOrCheck(
    options.root,
    GENERATED_PATHS.persistence,
    historicalPersistenceBytes,
    options.check
  );
  writeOrCheck(
    options.root,
    GENERATED_PATHS.currentPersistence,
    persistenceBytes,
    options.check
  );
  writeOrCheck(
    options.root,
    GENERATED_PATHS.effects,
    stableStringify(effects),
    options.check
  );
  writeOrCheck(options.root, GENERATED_PATHS.markdown, markdown, options.check);
  writeOrCheck(
    options.root,
    GENERATED_PATHS.schemaComparison,
    stableStringify(schemaComparison),
    options.check
  );
  // emit a bounded machine-readable receipt
  if (options.json) {
    console.log(
      stableStringify({
        effectsHash: effects.contentHash,
        effectSiteCount: effects.scan.classifiedSites.length,
        migrationCount: persistence.migrations.count,
        migrationOrderHash: persistence.migrations.orderHash,
        modelFileCount: persistence.models.count,
      })
    );
  }
}

// report actionable failures
try {
  main();
} catch (error) {
  console.error(error instanceof Error ? error.message : error);
  process.exitCode = 1;
}
